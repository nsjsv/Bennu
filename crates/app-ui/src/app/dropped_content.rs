//! 别的程序拖进来的图片、文字、网址存成新文件：名字按界面语言起，名字被占用时续编号，从不覆盖
//! 已有的。网址只写一个链接文件，不去访问它。

use std::path::PathBuf;

use crate::task::Task;
use desktop_linux::{web_link_desktop_entry, DroppedContent};

use super::FileBrowser;
use crate::commands::create_clipboard_file_command;
use crate::model::{FileDropTarget, Message, TabDropDestination};

impl FileBrowser {
    pub(in crate::app) fn save_dropped_content(
        &mut self,
        target: Option<FileDropTarget>,
        content: DroppedContent,
    ) -> Task<Message> {
        let directory = match target {
            Some(FileDropTarget::Directory(directory)) => directory,
            Some(FileDropTarget::Tab(tab)) if self.tab_file_drop_target_is_selectable(&tab) => {
                match tab.destination {
                    TabDropDestination::Directory(directory) => directory,
                    TabDropDestination::Trash => return Task::none(),
                }
            }
            Some(FileDropTarget::AdministratorDirectory(_)) => {
                self.show_global_error(tr!(
                    "Dropped content can't be saved into a folder opened as administrator."
                ));
                return Task::none();
            }
            // 回收站、LocalSend、终端、收藏夹、工具栏按钮不是存新文件的地方。
            _ => return Task::none(),
        };
        Task::batch(
            dropped_files(content)
                .into_iter()
                .map(|(name, bytes)| create_clipboard_file_command(directory.join(name), bytes)),
        )
    }
}

/// 要写的文件：名字和内容。
pub(crate) fn dropped_files(content: DroppedContent) -> Vec<(PathBuf, Vec<u8>)> {
    match content {
        DroppedContent::Image { bytes, extension } => vec![(
            PathBuf::from(format!("{}.{extension}", tr!("Dropped Image"))),
            bytes,
        )],
        DroppedContent::NamedFile { name, bytes } => vec![(safe_file_name(&name), bytes)],
        DroppedContent::Text(text) => vec![(
            PathBuf::from(format!("{}.txt", tr!("Dropped Text"))),
            text.into_bytes(),
        )],
        DroppedContent::WebLinks(links) => links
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

/// 链接文件叫网站的名字（`example.com`）。
fn link_name(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(ToOwned::to_owned))
        .unwrap_or_else(|| tr!("Link"))
}

/// 别的程序起的名字只取最后一段，去掉路径分隔和控制字符；什么都不剩时叫「拖进来的文件」。
fn safe_file_name(name: &str) -> PathBuf {
    let cleaned = name
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|character| !character.is_control())
        .collect::<String>();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        PathBuf::from(tr!("Dropped File"))
    } else {
        PathBuf::from(cleaned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_of_content_gets_a_file_named_for_it() {
        let files = dropped_files(DroppedContent::Image {
            bytes: vec![1],
            extension: "png",
        });
        assert_eq!(files[0].0, PathBuf::from("Dropped Image.png"));

        let files = dropped_files(DroppedContent::Text("hello".to_owned()));
        assert_eq!(
            files[0],
            (PathBuf::from("Dropped Text.txt"), b"hello".to_vec())
        );

        let files = dropped_files(DroppedContent::WebLinks(vec![
            "https://example.com/a".to_owned(),
            "https://example.org/".to_owned(),
        ]));
        assert_eq!(files[0].0, PathBuf::from("example.com.desktop"));
        assert_eq!(files[1].0, PathBuf::from("example.org.desktop"));
        assert_eq!(
            desktop_linux::web_link_of_desktop_entry(&String::from_utf8_lossy(&files[0].1))
                .as_deref(),
            Some("https://example.com/a")
        );
    }

    #[test]
    fn names_from_other_programs_cannot_escape_the_folder() {
        for (offered, saved) in [
            ("../../etc/passwd", "passwd"),
            ("photo.jpg", "photo.jpg"),
            ("..", "Dropped File"),
            ("a\nb.png", "ab.png"),
        ] {
            let files = dropped_files(DroppedContent::NamedFile {
                name: offered.to_owned(),
                bytes: Vec::new(),
            });
            assert_eq!(files[0].0, PathBuf::from(saved), "{offered}");
        }
    }
}
