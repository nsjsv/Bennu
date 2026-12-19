//! 设置「关于」里的「复制诊断信息」：一段纯文本，报问题时贴上来，看得出程序跑在什么环境、画面是谁画的。
//!
//! 只放版本和环境，不放路径、文件名、用户名。标签固定用英文：给开发者看，各语言用户贴出来的格式一样。
//! 渲染器问的是渲染器本身（显卡初始化失败会悄悄退回软件渲染，启动探针的结果看不出来）。

use iced::window;
use crate::task::{Task, UiTask};
use iced_runtime::system;

use super::FileBrowser;
use crate::model::Message;
use crate::ui_request::ClipboardTarget;

const UNKNOWN: &str = "unknown";

/// 点按钮那一刻从程序状态取的部分。
#[derive(Debug, Clone)]
pub(crate) struct AppSummary {
    pub(crate) startup_backend: &'static str,
    pub(crate) gpu_preference: &'static str,
    pub(crate) interface_scale: f32,
    pub(crate) theme_mode: &'static str,
    pub(crate) color_scheme: &'static str,
    pub(crate) language_setting: &'static str,
}

/// 从系统读的部分；读不到的项是 `None`，写成 unknown。
#[derive(Debug, Clone, Default)]
pub(crate) struct SystemSummary {
    pub(crate) distribution: Option<String>,
    pub(crate) kernel: Option<String>,
    pub(crate) desktop: Option<String>,
    pub(crate) display_protocol: Option<&'static str>,
    pub(crate) locale: Option<String>,
}

impl SystemSummary {
    fn read() -> Self {
        let distribution = ["/etc/os-release", "/usr/lib/os-release"]
            .into_iter()
            .find_map(|path| std::fs::read_to_string(path).ok())
            .and_then(|os_release| pretty_name(&os_release));
        let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease")
            .ok()
            .and_then(|release| non_empty(release.trim()));
        let variable = |key: &str| std::env::var(key).ok().and_then(|value| non_empty(&value));
        // 与窗口库选后端的规则一致：有 Wayland 显示就用 Wayland。
        let display_protocol = if variable("WAYLAND_DISPLAY").is_some() {
            Some("wayland")
        } else if variable("DISPLAY").is_some() {
            Some("x11")
        } else {
            None
        };
        Self {
            distribution,
            kernel,
            desktop: variable("XDG_CURRENT_DESKTOP"),
            display_protocol,
            locale: ["LC_ALL", "LC_MESSAGES", "LANG"]
                .into_iter()
                .find_map(variable),
        }
    }
}

/// os-release 的 `PRETTY_NAME`，没有时用 `NAME`。
pub(crate) fn pretty_name(os_release: &str) -> Option<String> {
    let value = |wanted: &str| {
        os_release.lines().find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == wanted)
                .then(|| non_empty(value.trim().trim_matches(['"', '\''])))
                .flatten()
        })
    };
    value("PRETTY_NAME").or_else(|| value("NAME"))
}

fn non_empty(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_owned())
}

pub(crate) fn troubleshooting_text(
    app: &AppSummary,
    renderer: &system::Information,
    window_scale: f32,
    system: &SystemSummary,
) -> String {
    let known = |value: &Option<String>| value.clone().unwrap_or_else(|| UNKNOWN.to_owned());
    let renderer_backend = non_empty(&renderer.graphics_backend);
    let renderer_adapter = non_empty(&renderer.graphics_adapter);
    [
        format!("Bennu {}", env!("CARGO_PKG_VERSION")),
        format!(
            "System: {}, kernel {}",
            known(&system.distribution),
            known(&system.kernel)
        ),
        format!(
            "Desktop: {}, {}",
            known(&system.desktop),
            system.display_protocol.unwrap_or(UNKNOWN)
        ),
        format!(
            "Renderer: {}, {}",
            known(&renderer_backend),
            known(&renderer_adapter)
        ),
        format!(
            "Startup probe: {}, GPU preference: {}",
            app.startup_backend, app.gpu_preference
        ),
        format!(
            "Scale: window {window_scale:.2}, interface {:.2}",
            app.interface_scale
        ),
        format!(
            "Theme: {}, color scheme {}",
            app.theme_mode, app.color_scheme
        ),
        format!(
            "Language: {} ({})",
            app.language_setting,
            known(&system.locale)
        ),
    ]
    .join("\n")
}

impl FileBrowser {
    /// 先问主窗口的缩放，再问渲染器，两样都到了再拼文字。
    pub(super) fn copy_troubleshooting_info(&self) -> Task<Message> {
        let app = self.troubleshooting_app_summary();
        crate::task::Task::iced(window::scale_factor(self.main_window).then(move |window_scale| {
            let app = app.clone();
            system::information().map(move |renderer| {
                Message::TroubleshootingInfoGathered(troubleshooting_text(
                    &app,
                    &renderer,
                    window_scale,
                    &SystemSummary::read(),
                ))
            })
        }))
    }

    pub(super) fn finish_troubleshooting_info_copy(&mut self, text: String) -> Task<Message> {
        self.troubleshooting_info_copied = true;
        Task::write_clipboard(ClipboardTarget::Standard, text)
    }

    fn troubleshooting_app_summary(&self) -> AppSummary {
        let config = self.user_config();
        AppSummary {
            startup_backend: self.startup_rendering_environment.backend().name(),
            gpu_preference: self
                .startup_rendering_environment
                .preference()
                .config_value(),
            interface_scale: self.interface_scale(),
            theme_mode: config.theme_mode.config_value(),
            color_scheme: config.color_scheme.config_value(),
            language_setting: config.language_setting.config_value(),
        }
    }
}

#[cfg(test)]
#[path = "troubleshooting_info_tests.rs"]
mod tests;
