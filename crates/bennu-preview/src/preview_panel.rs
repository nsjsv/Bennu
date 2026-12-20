//! 预览主面板：按 `PreviewState` 内容分派到各分类型子面板。自 app-ui
//! view/preview_panel.rs 下沉。宿主专属词汇（查看器实例化、Markdown 模式
//! 切换行、SQLite 标签行、拖选结束事件）与七个滚动区域的接线经参数注入；
//! 事件统一以 `PreviewMessage` 表达（宿主 Message 需 `From<PreviewMessage>`）。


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

