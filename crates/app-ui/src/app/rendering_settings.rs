use crate::task::Task;

use super::FileBrowser;
use crate::config::RenderingGpuPreference;
use crate::model::Message;
use crate::startup_rendering::{self, StartupRenderingBackend, StartupRenderingEnvironment};

impl FileBrowser {
    /// 启动时试出来能用什么画。
    pub(crate) fn startup_rendering_backend(&self) -> StartupRenderingBackend {
        self.startup_rendering_environment.backend()
    }

    /// 没放视频的窗口用什么画。
    pub(crate) fn interface_rendering(&self) -> tondo_ui::Rendering {
        match self.user_config.gpu_acceleration {
            true => self.startup_rendering_backend().gpu_if_usable(),
            false => tondo_ui::Rendering::Cpu,
        }
    }

    pub(super) fn toggle_gpu_acceleration(&mut self) -> Task<Message> {
        self.user_config.gpu_acceleration = !self.user_config.gpu_acceleration;
        self.persist_user_preferences_command()
    }

    #[cfg(test)]
    pub(crate) fn start_rendering_with(&mut self, environment: StartupRenderingEnvironment) {
        self.startup_rendering_environment = environment;
    }

    pub(super) fn select_rendering_gpu_preference(
        &mut self,
        preference: RenderingGpuPreference,
    ) -> Task<Message> {
        if self.rendering_gpu_preference == preference {
            return Task::none();
        }

        self.rendering_gpu_preference = preference;
        self.user_config.rendering_gpu_preference = preference;
        self.pending_renderer_restart_environment =
            Some(StartupRenderingEnvironment::without_display_probe(
                preference,
                self.startup_rendering_environment.backend(),
            ));
        self.restart_notice_visible = true;
        self.persist_app_config_command()
    }

    /// 重启自己：改过渲染显卡就带上新的渲染环境，否则（字体）照原样重启。
    pub(super) fn restart_to_apply_settings(&mut self) -> Task<Message> {
        let environment = self
            .pending_renderer_restart_environment
            .as_ref()
            .unwrap_or(&self.startup_rendering_environment);

        match startup_rendering::restart_current_process(environment) {
            Ok(()) => Task::none(),
            Err(error) => {
                self.show_global_error(error);
                Task::none()
            }
        }
    }

    pub(super) fn dismiss_restart_notice(&mut self) -> Task<Message> {
        self.restart_notice_visible = false;
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use crate::app::FileBrowser;
    use crate::config::{self, RenderingGpuPreference};
    use crate::startup_rendering::StartupRenderingBackend;

    #[test]
    fn selecting_gpu_preference_records_restart_environment() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());

        drop(browser.select_rendering_gpu_preference(RenderingGpuPreference::HighPerformanceGpu));

        assert_eq!(
            browser.rendering_gpu_preference,
            RenderingGpuPreference::HighPerformanceGpu
        );
        assert!(browser.restart_notice_visible);
        assert_eq!(
            browser
                .pending_renderer_restart_environment
                .as_ref()
                .expect("pending renderer environment")
                .backend(),
            StartupRenderingBackend::Gl
        );
    }
}
