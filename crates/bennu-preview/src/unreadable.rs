//! 预览打不开时对用户说的话。坏了的、改了后缀冒充的只说一句，解码器、外部工具的原话写进日志：用户看不懂，也做不了什么；
//! 别的原因（太大、读不到）照实说。

use std::fmt::Display;
use std::path::Path;

use bennu_localization::tr;
use file_core::ExternalTool;
use sandboxed_decoding::DecodeError;

use crate::preview_panel::tool_required_explanation;

/// 照后缀该是哪一种。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaSort {
    Image,
    Video,
    Audio,
    Pdf,
    Database,
    Font,
}

impl MediaSort {
    /// `path` 坏了，或者根本不是这一种；`reported` 是读它的程序的原话。
    pub fn broken(self, path: &Path, reported: impl Display) -> String {
        tracing::warn!(target: "app_ui::preview", ?path, %reported, sort = ?self, "preview source is unreadable");
        let name = name(path);
        match self {
            Self::Image => tr!(
                "“%1” cannot be opened: it is damaged, or not an image",
                name
            ),
            Self::Video => tr!("“%1” cannot be opened: it is damaged, or not a video", name),
            Self::Audio => tr!(
                "“%1” cannot be opened: it is damaged, or not an audio file",
                name
            ),
            Self::Pdf => tr!("“%1” cannot be opened: it is damaged, or not a PDF", name),
            Self::Database => tr!(
                "“%1” cannot be opened: it is damaged, or not a database",
                name
            ),
            Self::Font => tr!("“%1” cannot be opened: it is damaged, or not a font", name),
        }
    }

    /// 交给解码进程的没解出来。
    pub(crate) fn not_decoded(self, path: &Path, error: &DecodeError) -> String {
        match error {
            DecodeError::Failed(_) | DecodeError::Crashed(_) => self.broken(path, error),
            DecodeError::TooLarge => tr!("“%1” is too large to preview", name(path)),
            DecodeError::TimedOut => tr!("“%1” takes too long to open", name(path)),
            DecodeError::VersionMismatch => tr!("Bennu was updated. Restart it to show previews."),
            DecodeError::FfmpegMissing => tool_required_explanation(ExternalTool::Ffmpeg),
            DecodeError::Open(reason) => tr!("Could not open this file: %1", reason),
            DecodeError::Unavailable(reason) | DecodeError::Protocol(reason) => {
                tr!("Previews are not working right now: %1", reason)
            }
        }
    }
}

fn name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 解码器说的英文、带着的路径都不给用户看，只说是哪个文件、怎么了。
    #[test]
    fn a_broken_file_is_named_without_what_the_decoder_said() {
        let path = Path::new("/home/user/photos/cat.jpg");
        let failed = DecodeError::Failed("unexpected marker 0xfe at 12".to_owned());
        assert_eq!(
            MediaSort::Image.not_decoded(path, &failed),
            "“cat.jpg” cannot be opened: it is damaged, or not an image"
        );
        assert_eq!(
            MediaSort::Image.not_decoded(path, &DecodeError::TooLarge),
            "“cat.jpg” is too large to preview"
        );
    }
}
