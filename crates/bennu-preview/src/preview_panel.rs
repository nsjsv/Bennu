//! 缺工具时怎么说。

use bennu_localization::tr;
use file_core::ExternalTool;

/// 缺工具时的说明（有安装命令就带上）；预览和属性窗口的「详细信息」共用。
pub(crate) fn tool_required_explanation(tool: ExternalTool) -> String {
    match (tool, tool.install_command()) {
        (ExternalTool::Ffmpeg, Some(command)) => {
            tr!(
                "Audio, video and some image previews need ffmpeg. Install it with:\n%1",
                command
            )
        }
        (ExternalTool::Ffmpeg, None) => tr!(
            "Audio, video and some image previews need ffmpeg. Install it with your system's package manager."
        ),
        (ExternalTool::SevenZip, Some(command)) => {
            tr!(
                "Zip, 7z and rar archives need 7-Zip. Install it with:\n%1",
                command
            )
        }
        (ExternalTool::SevenZip, None) => tr!(
            "Zip, 7z and rar archives need 7-Zip. Install it with your system's package manager."
        ),
        (ExternalTool::Xz | ExternalTool::Zstd, Some(command)) => {
            tr!("This needs %1. Install it with:\n%2", tool.to_string(), command)
        }
        (ExternalTool::Xz | ExternalTool::Zstd, None) => tr!(
            "This needs %1. Install it with your system's package manager.",
            tool.to_string()
        ),
    }
}
