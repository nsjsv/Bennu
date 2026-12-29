//! 就地改一篇文本：整篇读出来，记着它在盘上是什么编码、怎么换行；存的时候照原样写回去，只有改到的字节变。
//! 编码写回去和原来不是一个样的（认错了、里面有坏字节、UTF-16）不让改：没碰过的地方也会变。
//!
//! 写是先写好一整份再换上去（[`replace_whole_file`]），断电、盘满都不会剩半截的文件。

use std::borrow::Cow;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use bennu_localization::{io_error_text, tr};
use encoding_rs::Encoding;
use file_core::whole_file::{followed_path, replace_whole_file};
use rustix::fs::{access, Access};
use tondo_ui::markdown::ParsedSource;

use crate::formatting::format_file_size;
use crate::text_document::{
    check_file_change, file_stamp, read_full, ByteSource, FileChange, FileStamp, TextDecoding,
    MARKDOWN_RENDER_LIMIT_BYTES,
};
use crate::text_preview_loading::detected_decoding;

/// 读出来等着改的一篇。
#[derive(Debug)]
pub struct EditableText {
    pub path: PathBuf,
    pub text: ParsedSource,
    pub on_disk: OnDisk,
}

/// 它在盘上是什么样子：存的时候照它写，写之前照它看别处改过没有。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnDisk {
    decoding: TextDecoding,
    /// 正文前面的编码标记（BOM）。
    mark: Vec<u8>,
    /// 每个换行都是 `\r\n`：改的时候当 `\n`，写回去再换上。
    carriage_returns: bool,
    stamp: FileStamp,
}

/// 没存成。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveProblem {
    /// 读出来（上次存）以后别处动过它。
    Elsewhere(ChangeElsewhere),
    Failed(String),
}

/// 别处对盘上那份做了什么。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeElsewhere {
    Rewritten,
    /// 挪走了、改名了、删了：这个名字下面没有文件了。
    Gone,
}

/// 整篇读出来，按预览认出的（或者用户选的）编码 `decoding` 解。
pub(crate) async fn read_editable(
    path: PathBuf,
    decoding: TextDecoding,
) -> Result<EditableText, String> {
    blocking(move || read_whole(path, decoding)).await
}

fn read_whole(path: PathBuf, decoding: TextDecoding) -> Result<EditableText, String> {
    // 存不回去的一开始就说，不等人改了半天。
    writable(&path)
        .map_err(|error| tr!("This file can't be changed: %1", io_error_text(&error)))?;
    let file = File::open(&path).map_err(unreadable)?;
    let stamp = file_stamp(&file).map_err(unreadable)?;
    if stamp.len > MARKDOWN_RENDER_LIMIT_BYTES {
        return Err(tr!(
            "Files larger than %1 can't be edited here.",
            format_file_size(MARKDOWN_RENDER_LIMIT_BYTES)
        ));
    }
    let mut bytes = vec![0; stamp.len as usize];
    let read = read_full(&file as &dyn ByteSource, 0, &mut bytes).map_err(unreadable)?;
    bytes.truncate(read);
    let (mark, body) = bytes.split_at((decoding.data_start() as usize).min(read));
    let text = decoding.decode(body);
    let encoding = decoding.encoding();
    if encoded(encoding, &text).ok().as_deref() != Some(body) {
        return Err(tr!(
            "This file can't be edited here: writing it back as %1 would change parts you haven't touched.",
            encoding.name()
        ));
    }
    let returns = text.matches("\r\n").count();
    let carriage_returns = returns > 0 && returns == text.matches('\n').count();
    let text = match carriage_returns {
        true => text.replace("\r\n", "\n"),
        false => text,
    };
    Ok(EditableText {
        path,
        text: ParsedSource::new(text),
        on_disk: OnDisk {
            decoding,
            mark: mark.to_vec(),
            carriage_returns,
            stamp,
        },
    })
}

impl EditableText {
    /// 没在预览里看着、直接要改的。
    pub async fn open(path: PathBuf) -> Result<Self, String> {
        blocking(move || {
            // 管道一打开就等着别人往里写。
            if !std::fs::metadata(&path).map_err(unreadable)?.is_file() {
                return Err(tr!("Only files can be edited."));
            }
            let decoding = detected_decoding(&File::open(&path).map_err(unreadable)?)?;
            read_whole(path, decoding)
        })
        .await
    }

    /// 重新读一遍（别处改过，要看新的）。
    pub async fn read_again(path: PathBuf, before: OnDisk) -> Result<Self, String> {
        read_editable(path, before.decoding).await
    }
}

impl OnDisk {
    /// 读出来（上次存）以后别处动过它没有。
    pub async fn changed_elsewhere(self, path: PathBuf) -> Result<Option<ChangeElsewhere>, String> {
        let look = move || {
            let (change, _) = check_file_change(&path, &self.stamp).map_err(unreadable)?;
            Ok(match change {
                FileChange::Unchanged => None,
                FileChange::Appended { .. } | FileChange::Rewritten => {
                    Some(ChangeElsewhere::Rewritten)
                }
                FileChange::Deleted => Some(ChangeElsewhere::Gone),
            })
        };
        blocking(look).await
    }

    /// 把 `text` 存回去，返回存完在盘上的样子。盘上的不是读出来时那样了就不写。
    pub async fn save(self, path: PathBuf, text: String) -> Result<Self, SaveProblem> {
        let changed = self.clone().changed_elsewhere(path.clone()).await;
        match changed.map_err(SaveProblem::Failed)? {
            None => self.overwrite(path, text).await,
            Some(change) => Err(SaveProblem::Elsewhere(change)),
        }
    }

    /// 存回去，盘上的是什么样都换掉。
    pub async fn overwrite(self, path: PathBuf, text: String) -> Result<Self, SaveProblem> {
        let write = move || {
            let text = match self.carriage_returns {
                true => Cow::Owned(text.replace('\n', "\r\n")),
                false => Cow::Borrowed(text.as_str()),
            };
            let encoding = self.decoding.encoding();
            let body = encoded(encoding, &text).map_err(|character| {
                tr!("“%1” can't be written in %2.", character, encoding.name())
            })?;
            let mut bytes = self.mark.clone();
            bytes.extend_from_slice(&body);
            let unwritten = |error: io::Error| match error.kind() {
                // 文件不在了会新写一个，这里少的是文件夹。
                io::ErrorKind::NotFound => tr!("Could not save: its folder is gone"),
                _ => tr!("Could not save: %1", io_error_text(&error)),
            };
            replace_whole_file(&path, &bytes).map_err(unwritten)?;
            let stamp = File::open(&path)
                .and_then(|file| file_stamp(&file))
                .map_err(unwritten)?;
            Ok(Self { stamp, ..self })
        };
        blocking(write).await.map_err(SaveProblem::Failed)
    }
}

fn unreadable(error: io::Error) -> String {
    tr!("Could not open this file: %1", io_error_text(&error))
}

/// 换一整份上去（[`replace_whole_file`]）要能写它、也能在它旁边放一份新的。
fn writable(path: &Path) -> io::Result<()> {
    let real = followed_path(path)?;
    let folder = real.parent().ok_or(io::ErrorKind::InvalidInput)?;
    access(&real, Access::WRITE_OK)?;
    Ok(access(folder, Access::WRITE_OK | Access::EXEC_OK)?)
}

/// 按 `encoding` 编成字节；写不出来的头一个字交回去。
fn encoded<'a>(encoding: &'static Encoding, text: &'a str) -> Result<Cow<'a, [u8]>, char> {
    let (bytes, _, unwritable) = encoding.encode(text);
    if !unwritable {
        return Ok(bytes);
    }
    let first = text
        .chars()
        .find(|character| encoding.encode(character.encode_utf8(&mut [0; 4])).2);
    Err(first.expect("整段里有写不出来的字，一个个看就找得到"))
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| tr!("Could not open this file: %1", error))?
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use encoding_rs::{GBK, UTF_16LE, UTF_8, WINDOWS_1252};

    use super::*;

    fn written(name: &str, bytes: &[u8]) -> (tempfile::TempDir, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        (folder, path)
    }

    fn opened(path: &Path, encoding: &'static Encoding, mark: u64) -> EditableText {
        read_whole(path.to_owned(), TextDecoding::new(encoding, mark)).unwrap()
    }

    /// 带标记、`\r\n` 换行的，GBK 的：改一个字存回去，别的字节一个没变。
    #[tokio::test]
    async fn saving_changes_only_the_bytes_that_were_edited() {
        let marked = b"\xef\xbb\xbf# One\r\n\r\ntwo  \r\n".to_vec();
        let (_folder, path) = written("a.md", &marked);
        let page = opened(&path, UTF_8, 3);
        assert_eq!(page.text.source(), "# One\n\ntwo  \n");
        let edited = page.text.source().replace("One", "Ones\nmore");
        page.on_disk.save(path.clone(), edited).await.unwrap();
        let wanted = b"\xef\xbb\xbf# Ones\r\nmore\r\n\r\ntwo  \r\n";
        assert_eq!(std::fs::read(&path).unwrap(), wanted);

        let (chinese, _, _) = GBK.encode("# 标题\n\n正文\r\n乱着换行\n");
        let (_folder, path) = written("b.md", &chinese);
        let page = opened(&path, GBK, 0);
        assert!(
            page.text.source().contains("\r\n"),
            "换行不是一个样的照原样留着"
        );
        let edited = page.text.source().replace("正文", "正文多几个字");
        page.on_disk.save(path.clone(), edited).await.unwrap();
        let (wanted, _, _) = GBK.encode("# 标题\n\n正文多几个字\r\n乱着换行\n");
        assert_eq!(std::fs::read(&path).unwrap(), wanted.as_ref());
    }

    #[test]
    fn files_that_would_not_be_written_back_the_same_are_refused() {
        for (bytes, encoding) in [
            (b"broken \xff bytes".as_slice(), UTF_8),
            (b"h\0i\0".as_slice(), UTF_16LE),
        ] {
            let (_folder, path) = written("a.md", bytes);
            assert!(read_whole(path, TextDecoding::new(encoding, 0)).is_err());
        }
    }

    /// 写不进这种编码的字：不存，盘上的还是原来的，说出是哪个字。
    #[tokio::test]
    async fn a_character_the_encoding_lacks_is_named_and_nothing_is_written() {
        let (_folder, path) = written("a.md", b"caf\xe9");
        let page = opened(&path, WINDOWS_1252, 0);
        assert_eq!(page.text.source(), "café");
        let saved = page.on_disk.save(path.clone(), "café 茶".into()).await;
        let Err(SaveProblem::Failed(message)) = saved else {
            panic!("{saved:?}");
        };
        assert!(message.contains('茶'), "{message}");
        assert_eq!(std::fs::read(&path).unwrap(), b"caf\xe9");
    }

    /// 读出来以后别处改了、追加了：不写；说了要盖掉才写。存完再存认自己存的那份。
    #[tokio::test]
    async fn a_file_changed_elsewhere_is_not_overwritten_unless_asked() {
        let (_folder, path) = written("a.md", b"one");
        let page = opened(&path, UTF_8, 0);
        std::fs::write(&path, "one, and more").unwrap();
        let changed = page.on_disk.clone().changed_elsewhere(path.clone()).await;
        assert_eq!(changed, Ok(Some(ChangeElsewhere::Rewritten)));
        let saved = page.on_disk.clone().save(path.clone(), "mine".into()).await;
        assert_eq!(
            saved,
            Err(SaveProblem::Elsewhere(ChangeElsewhere::Rewritten))
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"one, and more");

        let on_disk = page.on_disk.overwrite(path.clone(), "mine".into()).await;
        let on_disk = on_disk.unwrap().save(path.clone(), "mine too".into()).await;
        let changed = on_disk.unwrap().changed_elsewhere(path.clone()).await;
        assert_eq!(changed, Ok(None));
        assert_eq!(std::fs::read(&path).unwrap(), b"mine too");
    }

    /// 改的时候文件被挪走、改名、删了：不悄悄在老地方又写出一个；说了要存才写，字不丢。
    #[tokio::test]
    async fn a_file_that_is_gone_is_written_again_only_when_asked() {
        let (_folder, path) = written("a.md", b"one");
        let page = opened(&path, UTF_8, 0);
        std::fs::remove_file(&path).unwrap();
        let saved = page.on_disk.clone().save(path.clone(), "two".into()).await;
        assert_eq!(saved, Err(SaveProblem::Elsewhere(ChangeElsewhere::Gone)));
        assert!(!path.exists());
        page.on_disk
            .overwrite(path.clone(), "two".into())
            .await
            .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
    }

    /// 管道、文件夹不是能改的东西：马上说，不等着。存的时候文件夹没了，说的是文件夹。
    #[tokio::test]
    async fn only_files_are_edited_and_a_gone_folder_is_named() {
        let (folder, path) = written("a.md", b"one");
        let pipe = folder.path().join("pipe.md");
        rustix::fs::mkfifoat(rustix::fs::CWD, &pipe, 0o600.into()).unwrap();
        for not_a_file in [pipe, folder.path().to_owned()] {
            let refused = EditableText::open(not_a_file).await.unwrap_err();
            assert_eq!(refused, tr!("Only files can be edited."));
        }
        let page = opened(&path, UTF_8, 0);
        std::fs::remove_dir_all(folder.path()).unwrap();
        let saved = page.on_disk.overwrite(path, "two".into()).await;
        let gone = tr!("Could not save: its folder is gone");
        assert_eq!(saved, Err(SaveProblem::Failed(gone)));
    }

    /// 存不回去的一开始就不让改：文件只读，或者放不下新的一份（文件夹不让写）。
    #[test]
    fn a_file_that_could_not_be_saved_is_refused_before_editing() {
        let locked = |path: &Path, mode| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap()
        };
        let (folder, path) = written("a.md", b"one");
        let read = || read_whole(path.clone(), TextDecoding::new(UTF_8, 0));
        assert!(read().is_ok());
        locked(&path, 0o444);
        if std::fs::OpenOptions::new().write(true).open(&path).is_ok() {
            // 以 root 跑时什么都拦不住。
            return;
        }
        assert!(read().is_err());
        locked(&path, 0o644);
        locked(folder.path(), 0o500);
        assert!(read().is_err());
        locked(folder.path(), 0o700);
    }
}
