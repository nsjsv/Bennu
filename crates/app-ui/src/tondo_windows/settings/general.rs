//! 「常规」：语言、启动、终端、显卡。

use bennu_tondo::GpuUse;
use desktop_linux::TerminalChoice;
use tondo_ui::{switch, text};

use super::chrome::page;
use crate::app::FileBrowser;
use crate::config::{
    LaunchWindowPolicy, RenderingGpuPreference, StartupLocationPolicy, UiLanguageSetting,
};
use crate::model::Message;
use crate::tondo_windows::app::{InputField, WindowsApp};
use crate::tondo_windows::page::{
    dependent, group, setting, trailing_setting, unfolding, Choices, Note,
};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GeneralPage {
    language: Choices<UiLanguageSetting>,
    startup: Choices<StartupLocationPolicy>,
    /// 选了自定义目录时：主窗口那边输入框里的字、校验出的问题。
    custom_directory: Option<(String, Option<String>)>,
    launch: Choices<LaunchWindowPolicy>,
    terminal: Choices<TerminalChoice>,
    shell: Choices<String>,
    /// 「显卡加速」；这台机器上没有能用的显卡时是 `None`。
    gpu_use: Option<Choices<GpuUse>>,
    gpu: RenderingGpuPreference,
}

impl GeneralPage {
    pub(super) fn of(browser: &FileBrowser) -> Self {
        let config = browser.user_config();
        let custom_directory =
            (config.startup_location_policy == StartupLocationPolicy::CustomDirectory).then(|| {
                (
                    browser.startup_custom_directory_input.clone(),
                    browser.startup_custom_directory_error.clone(),
                )
            });
        Self {
            language: Choices::new(
                [
                    UiLanguageSetting::System,
                    UiLanguageSetting::English,
                    UiLanguageSetting::Chinese,
                ],
                |setting| language_label(*setting),
                &config.language_setting,
            ),
            startup: Choices::new(
                [
                    StartupLocationPolicy::Home,
                    StartupLocationPolicy::CustomDirectory,
                    StartupLocationPolicy::PreviousSession,
                ],
                |policy| startup_label(*policy),
                &config.startup_location_policy,
            ),
            custom_directory,
            launch: Choices::new(
                [
                    LaunchWindowPolicy::MergeIntoExisting,
                    LaunchWindowPolicy::OpenNewWindow,
                ],
                |policy| launch_label(*policy),
                &config.launch_window_policy,
            ),
            terminal: terminal_choices(browser),
            shell: shell_choices(&config.terminal_shell),
            gpu_use: browser.startup_rendering_backend().gpu_works().then(|| {
                Choices::new(
                    GpuUse::ALL,
                    |choice| gpu_use_label(*choice),
                    &config.gpu_use,
                )
            }),
            gpu: browser.rendering_gpu_preference,
        }
    }

    pub(super) fn view(&self, app: &WindowsApp) -> tondo_ui::Element<WindowsApp> {
        // 选了「自定义文件夹」，下面展开一行填它。
        let custom_directory = self.custom_directory.as_ref().map(|(draft, error)| {
            dependent(setting(
                tr!("Custom Startup Directory"),
                error.clone().map(Note::Error),
                app.input(
                    InputField::StartupDirectory,
                    draft,
                    tr!("Directory"),
                    Message::StartupCustomDirectoryInputChanged,
                    Some(Message::StartupCustomDirectoryCommitted),
                ),
            ))
        });
        let startup = vec![
            setting(
                tr!("Language"),
                None,
                self.language.dropdown(Message::LanguageSettingSelected),
            ),
            unfolding(
                setting(
                    tr!("Startup location"),
                    None,
                    self.startup
                        .dropdown(Message::StartupLocationPolicySelected),
                ),
                custom_directory,
            ),
            setting(
                tr!("Launch behavior"),
                None,
                self.launch.dropdown(Message::LaunchWindowPolicySelected),
            ),
        ];
        let discrete = self.gpu == RenderingGpuPreference::HighPerformanceGpu;
        let other_gpu = match self.gpu {
            RenderingGpuPreference::DisplayGpu => RenderingGpuPreference::HighPerformanceGpu,
            RenderingGpuPreference::HighPerformanceGpu => RenderingGpuPreference::DisplayGpu,
        };
        page(
            app,
            vec![
                group(None, startup),
                group(
                    Some(tr!("Terminal")),
                    vec![
                        setting(
                            tr!("Terminal"),
                            None,
                            self.terminal.dropdown(Message::TerminalEmulatorSelected),
                        ),
                        setting(
                            tr!("Shell"),
                            None,
                            self.shell.dropdown(Message::TerminalShellSelected),
                        ),
                    ],
                ),
                group(
                    Some(tr!("Graphics")),
                    vec![
                        self.gpu_use_row(),
                        trailing_setting(
                            tr!("Discrete GPU"),
                            None,
                            switch(String::new(), discrete).on_toggle(
                                move |app: &mut WindowsApp, _| {
                                    app.send(Message::RenderingGpuPreferenceSelected(other_gpu));
                                },
                            ),
                        ),
                    ],
                ),
            ],
        )
    }

    fn gpu_use_row(&self) -> tondo_ui::Element<WindowsApp> {
        let (note, choice) = match &self.gpu_use {
            Some(choices) => (
                tr!("Smart: only while a lot is moving"),
                choices.segmented(Message::GpuUseSelected),
            ),
            None => (
                tr!("No graphics card here can draw the interface"),
                text(tr!("Off")).into(),
            ),
        };
        setting(tr!("GPU acceleration"), Some(Note::Hint(note)), choice)
    }
}

fn gpu_use_label(choice: GpuUse) -> String {
    match choice {
        GpuUse::Smart => tr!("Smart"),
        GpuUse::Always => tr!("Always"),
        GpuUse::Off => tr!("Off"),
    }
}

/// 语言名用它自己的写法，不随界面语言翻译。
fn language_label(setting: UiLanguageSetting) -> String {
    match setting {
        UiLanguageSetting::System => tr!("Auto"),
        UiLanguageSetting::English => "English".to_owned(),
        UiLanguageSetting::Chinese => "中文".to_owned(),
    }
}

fn startup_label(policy: StartupLocationPolicy) -> String {
    match policy {
        StartupLocationPolicy::Home => tr!("Home directory"),
        StartupLocationPolicy::CustomDirectory => tr!("Custom directory"),
        StartupLocationPolicy::PreviousSession => tr!("Previous state"),
    }
}

fn launch_label(policy: LaunchWindowPolicy) -> String {
    match policy {
        LaunchWindowPolicy::MergeIntoExisting => tr!("Use the open window"),
        LaunchWindowPolicy::OpenNewWindow => tr!("Open a new window"),
    }
}

/// 自动，加上装了的终端；配置里的终端按装了的那个认（`.desktop` 名字换过写法的也认得）。
fn terminal_choices(browser: &FileBrowser) -> Choices<TerminalChoice> {
    let installed = &browser.installed_terminals;
    let selected = match &browser.terminal_emulator {
        TerminalChoice::Automatic => TerminalChoice::Automatic,
        TerminalChoice::DesktopEntry(desktop_id) => desktop_linux::resolve_terminal_id(
            desktop_id,
            installed
                .iter()
                .map(|terminal| terminal.desktop_id.as_str()),
        )
        .map_or_else(
            || browser.terminal_emulator.clone(),
            |found| TerminalChoice::DesktopEntry(found.to_owned()),
        ),
    };
    let values = std::iter::once(TerminalChoice::Automatic).chain(
        installed
            .iter()
            .map(|terminal| TerminalChoice::DesktopEntry(terminal.desktop_id.clone())),
    );
    Choices::new(
        values,
        |choice| match choice {
            TerminalChoice::Automatic => tr!("Auto"),
            TerminalChoice::DesktopEntry(desktop_id) => installed
                .iter()
                .find(|terminal| &terminal.desktop_id == desktop_id)
                .map_or_else(
                    || choice.config_value().to_owned(),
                    |terminal| terminal.name.clone(),
                ),
        },
        &selected,
    )
}

/// 系统默认，加上装了的 shell；显示文件名。
fn shell_choices(selected: &str) -> Choices<String> {
    let values = std::iter::once(String::new()).chain(
        crate::terminal_panel::session::available_shells()
            .iter()
            .cloned(),
    );
    Choices::new(
        values,
        |shell| match shell.is_empty() {
            true => tr!("System default"),
            false => std::path::Path::new(shell)
                .file_name()
                .map_or_else(|| shell.clone(), |name| name.to_string_lossy().into_owned()),
        },
        &selected.to_owned(),
    )
}
