//! 拖进来放下的：本机文件交给文件拖放那条路；图片、文字、网址存成新文件，名字按界面语言起，被占用时续编号，
//! 从不覆盖已有的。网址只写一个链接文件，不去访问它。

use std::path::PathBuf;

use desktop_linux::{web_link, web_link_desktop_entry};
use tondo::{DragOrigin, DropFailure, Dropped, FileAddresses, Transfer};

use super::FileBrowser;
use crate::commands::create_clipboard_file_command;
use crate::model::{FileDropTarget, Message};
use crate::task::Task;

/// 存成新文件的。
#[derive(Debug, PartialEq)]
enum Content {
    /// `mime` 是按内容认出来的格式，`name` 是对方起的文件名。
    Image {
        mime: String,
        bytes: Vec<u8>,
        name: Option<String>,
    },
    Text(String),
    Links(Vec<String>),
}

impl FileBrowser {
    /// 东西放到了 `target` 上。
    pub(in crate::app) fn accept_drop(
        &mut self,
        target: FileDropTarget,
        dropped: Dropped,
        origin: DragOrigin,
    ) -> Task<Message> {
        let content = match dropped {
            Ok(Transfer::Files(addresses)) => {
                return match origin {
                    DragOrigin::ThisApp => self.accept_own_drag(target),
                    DragOrigin::OtherApp => read_addresses(target, addresses),
                }
            }
            Ok(Transfer::Text(text)) => {
                let line = text.trim();
                // 有的程序拖文件、拖网址只给文字。
                if line.starts_with("file:") {
                    return read_addresses(target, vec![line.to_owned()].into());
                }
                match web_link(line) {
                    Some(link) => Content::Links(vec![link]),
                    None => Content::Text(text),
                }
            }
            Ok(Transfer::Links(links)) => match links.iter().map(|link| web_link(link)).collect() {
                Some(links) => Content::Links(links),
                None => {
                    self.show_global_error(cannot_land());
                    return Task::none();
                }
            },
            Ok(Transfer::Image { mime, bytes, name }) => Content::Image { mime, bytes, name },
            Ok(Transfer::Formats(_) | Transfer::OwnFiles(_)) => {
                unreachable!("只用来放出去，读回来的不是它")
            }
            Err(DropFailure::NothingWanted) => {
                self.show_global_error(cannot_land());
                return Task::none();
            }
            Err(DropFailure::TooLarge) => {
                self.show_global_error(tr!("What was dropped is too large to save."));
                return Task::none();
            }
            Err(DropFailure::Unreadable(reason)) => {
                self.show_global_error(tr!("Couldn't read what was dropped: %1", reason));
                return Task::none();
            }
        };
        let Some(target) = self.live_file_drop_target(target) else {
            return Task::none();
        };
        let FileDropTarget::Directory(directory) = target else {
            unreachable!("别的地方只收文件（`FileDropTarget::takes`）：{target:?}");
        };
        Task::batch(
            new_files(content)
                .into_iter()
                .map(|(name, bytes)| create_clipboard_file_command(directory.join(name), bytes)),
        )
    }
}

/// 别的程序给的是一行行地址，几万个要解一阵：后台解好再落下。
fn read_addresses(target: FileDropTarget, addresses: FileAddresses) -> Task<Message> {
    let read = move || desktop_linux::parse_file_uri_list(&addresses.join("\n"));
    Task::perform(
        async move {
            let read = tokio::task::spawn_blocking(read).await;
            read.expect("解地址不会崩")
                .map_err(|error| error.to_string())
        },
        move |read| Message::DroppedPathsRead(target.clone(), read),
    )
}

fn cannot_land() -> String {
    tr!("What was dropped can't be put here.")
}

/// 要写的文件：名字和内容。
fn new_files(content: Content) -> Vec<(PathBuf, Vec<u8>)> {
    match content {
        Content::Image { mime, bytes, name } => {
            let extension = image_extension(&mime);
            // 对方起的名字扩展名常常不对（`photo.php` 拖出来的是 JPEG）：照实际格式换。
            let name = match name {
                Some(name) => safe_file_name(&name).with_extension(extension),
                None => PathBuf::from(format!("{}.{extension}", tr!("Dropped Image"))),
            };
            vec![(name, bytes)]
        }
        Content::Text(text) => vec![(
            PathBuf::from(format!("{}.txt", tr!("Dropped Text"))),
            text.into_bytes(),
        )],
        Content::Links(links) => links
            .into_iter()
            .map(|url| {
                let name = link_name(&url);
                (
                    safe_file_name(&format!("{name}.desktop")),
                    web_link_desktop_entry(&url, &name).into_bytes(),
                )
            })
            .collect(),
    }
}

/// 图片格式的扩展名：`image/` 后面那段，只有 JPEG 平常写三个字母。
fn image_extension(mime: &str) -> &str {
    match mime.strip_prefix("image/").expect("平台按内容认出来的图片") {
        "jpeg" => "jpg",
        extension => extension,
    }
}

/// 链接文件叫网站的名字（`example.com`）。
fn link_name(url: &str) -> String {
    let url = url::Url::parse(url).expect("`web_link` 认过的网址");
    url.host_str().expect("`web_link` 要有主机").to_owned()
}

/// 别的程序起的名字只取最后一段，去掉控制字符；什么都不剩时叫「拖进来的文件」。
fn safe_file_name(name: &str) -> PathBuf {
    let last = name.rsplit('/').next().expect("切开至少有一段");
    let cleaned: String = last
        .chars()
        .filter(|character| !character.is_control())
        .collect();
    match cleaned.trim() {
        "" | "." | ".." => PathBuf::from(tr!("Dropped File")),
        name => PathBuf::from(name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::task_driving_tests::drive;
    use crate::config;

    #[test]
    fn each_kind_of_content_gets_a_file_named_for_it() {
        let image = |mime: &str, name: Option<&str>| {
            let files = new_files(Content::Image {
                mime: mime.to_owned(),
                bytes: vec![1],
                name: name.map(str::to_owned),
            });
            files[0].0.clone()
        };
        assert_eq!(image("image/png", None), PathBuf::from("Dropped Image.png"));
        assert_eq!(
            image("image/jpeg", Some("photo.php")),
            PathBuf::from("photo.jpg")
        );
        // 别的程序起的名字逃不出这个文件夹。
        assert_eq!(
            image("image/png", Some("../../etc/passwd")),
            PathBuf::from("passwd.png")
        );
        assert_eq!(
            image("image/png", Some("..")),
            PathBuf::from("Dropped File.png")
        );

        assert_eq!(
            new_files(Content::Text("hello".to_owned())),
            [(PathBuf::from("Dropped Text.txt"), b"hello".to_vec())]
        );

        let links = new_files(Content::Links(vec![
            "https://example.com/a".to_owned(),
            "https://example.org/".to_owned(),
        ]));
        assert_eq!(links[0].0, PathBuf::from("example.com.desktop"));
        assert_eq!(links[1].0, PathBuf::from("example.org.desktop"));
        let entry = String::from_utf8_lossy(&links[0].1);
        assert_eq!(
            desktop_linux::web_link_of_desktop_entry(&entry).as_deref(),
            Some("https://example.com/a")
        );
    }

    #[tokio::test]
    async fn dropped_content_becomes_new_files_and_never_replaces_one() {
        let folder = tempfile::tempdir().expect("临时目录");
        std::fs::write(folder.path().join("Dropped Text.txt"), "原来的").expect("写原有的文件");
        let (mut browser, _) = FileBrowser::new(config::default_user_config());

        for text in ["一段话", " https://example.com/x \n"] {
            let saving = browser.update(Message::Dropped(
                FileDropTarget::Directory(folder.path().to_path_buf()),
                Ok(Transfer::Text(text.to_owned())),
                DragOrigin::OtherApp,
            ));
            drive(&mut browser, saving).await;
        }

        let read = |name: &str| std::fs::read_to_string(folder.path().join(name));
        assert_eq!(read("Dropped Text.txt").expect("没动"), "原来的");
        let mut names: Vec<_> = std::fs::read_dir(folder.path())
            .expect("读临时目录")
            .map(|entry| entry.expect("读一项").file_name())
            .collect();
        names.sort();
        assert_eq!(names.len(), 3, "{names:?}");
        assert!(read("example.com.desktop")
            .expect("网址存成链接")
            .contains("URL=https://example.com/x"));
    }

    #[test]
    fn a_drop_that_cannot_be_taken_says_so() {
        for failure in [
            DropFailure::NothingWanted,
            DropFailure::TooLarge,
            DropFailure::Unreadable("broken pipe".to_owned()),
        ] {
            let (mut browser, _) = FileBrowser::new(config::default_user_config());
            drop(browser.update(Message::Dropped(
                FileDropTarget::Trash,
                Err(failure),
                DragOrigin::OtherApp,
            )));
            assert!(browser.current_error_notification().is_some());
        }
    }
}
