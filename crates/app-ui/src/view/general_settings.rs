//! 设置「通用」分类页：语言、启动、终端，以及复制校验与显卡这类全程序的开关。

use std::fmt;

use desktop_linux::{InstalledTerminal, TerminalChoice};
use iced::Element;

use crate::app::FileBrowser;
use crate::config::{LaunchWindowPolicy, StartupLocationPolicy, UiLanguageSetting};
use crate::model::Message;
use bennu_theme::controls::dropdown;

use super::rendering_settings::rendering_gpu_preference_row;
use super::settings_group::{
    dropdown_row, path_entry_row, settings_card, settings_group, EntryRow, RowNote, SettingsRow,
};

/// 下拉框只按选的是哪个终端比较，名字只用来显示。
#[derive(Debug, Clone)]
struct TerminalEmulatorPickOption {
    choice: TerminalChoice,
    label: String,
}

impl PartialEq for TerminalEmulatorPickOption {
    fn eq(&self, other: &Self) -> bool {
        self.choice == other.choice
    }
}

impl fmt::Display for TerminalEmulatorPickOption {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.label)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TerminalShellPickOption(String);

impl fmt::Display for TerminalShellPickOption {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() {
            return formatter.write_str(&tr!("System default"));
        }
        formatter.write_str(
            std::path::Path::new(&self.0)
                .file_name()
                .map(|name| name.to_string_lossy())
                .unwrap_or_else(|| self.0.as_str().into())
                .as_ref(),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LanguageSettingPickOption(UiLanguageSetting);

impl fmt::Display for LanguageSettingPickOption {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&language_setting_label(self.0))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StartupLocationPickOption(StartupLocationPolicy);

impl fmt::Display for StartupLocationPickOption {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&startup_location_label(self.0))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LaunchWindowPickOption(LaunchWindowPolicy);

impl fmt::Display for LaunchWindowPickOption {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&launch_window_label(self.0))
    }
}

pub(super) fn general_settings_sections(browser: &FileBrowser) -> Vec<Element<'_, Message>> {
    let mut startup_rows = vec![language_setting_row(browser), startup_location_row(browser)];
    if browser.user_config().startup_location_policy == StartupLocationPolicy::CustomDirectory {
        startup_rows.push(startup_custom_directory_row(browser));
    }
    startup_rows.push(launch_window_row(browser));
    vec![
        settings_card(startup_rows),
        settings_group(
            tr!("Terminal"),
            None,
            vec![
                terminal_emulator_row(&browser.terminal_emulator, &browser.installed_terminals),
                terminal_shell_row(browser.user_config().terminal_shell.clone()),
            ],
        ),
        settings_card(vec![rendering_gpu_preference_row(
            browser.rendering_gpu_preference,
        )]),
    ]
}

/// 语言名用它自己的写法，不随界面语言翻译。
fn language_setting_label(setting: UiLanguageSetting) -> String {
    match setting {
        UiLanguageSetting::System => tr!("Auto"),
        UiLanguageSetting::English => "English".to_owned(),
        UiLanguageSetting::Chinese => "中文".to_owned(),
    }
}

fn startup_location_label(policy: StartupLocationPolicy) -> String {
    match policy {
        StartupLocationPolicy::Home => tr!("Home directory"),
        StartupLocationPolicy::CustomDirectory => tr!("Custom directory"),
        StartupLocationPolicy::PreviousSession => tr!("Previous state"),
    }
}

fn launch_window_label(policy: LaunchWindowPolicy) -> String {
    match policy {
        LaunchWindowPolicy::MergeIntoExisting => tr!("Use the open window"),
        LaunchWindowPolicy::OpenNewWindow => tr!("Open a new window"),
    }
}

fn language_setting_row(browser: &FileBrowser) -> SettingsRow<'static> {
    let options = [
        UiLanguageSetting::System,
        UiLanguageSetting::English,
        UiLanguageSetting::Chinese,
    ]
    .map(LanguageSettingPickOption);
    dropdown_row(
        tr!("Language"),
        None,
        dropdown(
            options,
            Some(LanguageSettingPickOption(
                browser.user_config().language_setting,
            )),
            |selected| Message::LanguageSettingSelected(selected.0),
        ),
    )
}

fn startup_location_row(browser: &FileBrowser) -> SettingsRow<'static> {
    let options = [
        StartupLocationPolicy::Home,
        StartupLocationPolicy::CustomDirectory,
        StartupLocationPolicy::PreviousSession,
    ]
    .map(StartupLocationPickOption);
    dropdown_row(
        tr!("Startup location"),
        None,
        dropdown(
            options,
            Some(StartupLocationPickOption(
                browser.user_config().startup_location_policy,
            )),
            |selected| Message::StartupLocationPolicySelected(selected.0),
        ),
    )
}

fn launch_window_row(browser: &FileBrowser) -> SettingsRow<'static> {
    let options = [
        LaunchWindowPolicy::MergeIntoExisting,
        LaunchWindowPolicy::OpenNewWindow,
    ]
    .map(LaunchWindowPickOption);
    dropdown_row(
        tr!("Launch behavior"),
        None,
        dropdown(
            options,
            Some(LaunchWindowPickOption(
                browser.user_config().launch_window_policy,
            )),
            |selected| Message::LaunchWindowPolicySelected(selected.0),
        ),
    )
}

/// 终端名用它自己的 `.desktop` 里写的；只有「自动」是界面文案。
fn terminal_emulator_row(
    selected: &TerminalChoice,
    installed: &[InstalledTerminal],
) -> SettingsRow<'static> {
    let mut options = vec![TerminalEmulatorPickOption {
        choice: TerminalChoice::Automatic,
        label: tr!("Auto"),
    }];
    options.extend(installed.iter().map(|terminal| TerminalEmulatorPickOption {
        choice: TerminalChoice::DesktopEntry(terminal.desktop_id.clone()),
        label: terminal.name.clone(),
    }));
    // 存的终端改了 desktop ID（反向域名 ↔ 短名）时选中装着的同一个程序，和起终端时认的是同一个。
    // 卸载了、或列表还没读完，也要能显示选中态。
    let installed_id = match selected {
        TerminalChoice::Automatic => None,
        TerminalChoice::DesktopEntry(desktop_id) => desktop_linux::resolve_terminal_id(
            desktop_id,
            installed
                .iter()
                .map(|terminal| terminal.desktop_id.as_str()),
        ),
    };
    let selected = options
        .iter()
        .find(|option| match (&option.choice, installed_id) {
            (TerminalChoice::DesktopEntry(desktop_id), Some(installed_id)) => {
                desktop_id == installed_id
            }
            (choice, _) => choice == selected,
        })
        .cloned()
        .unwrap_or_else(|| TerminalEmulatorPickOption {
            choice: selected.clone(),
            label: selected.config_value().to_owned(),
        });
    if !options.contains(&selected) {
        options.push(selected.clone());
    }
    dropdown_row(
        tr!("Terminal"),
        None,
        dropdown(options, Some(selected), |selected| {
            Message::TerminalEmulatorSelected(selected.choice)
        }),
    )
}

fn terminal_shell_row(selected: String) -> SettingsRow<'static> {
    let mut shells = vec![String::new()];
    shells.extend(
        crate::terminal_panel::session::available_shells()
            .iter()
            .cloned(),
    );
    // 手写进配置文件的路径不在 /etc/shells 里也要能显示选中态。
    if !selected.is_empty() && !shells.contains(&selected) {
        shells.push(selected.clone());
    }
    let options: Vec<TerminalShellPickOption> =
        shells.into_iter().map(TerminalShellPickOption).collect();
    dropdown_row(
        tr!("Shell"),
        None,
        dropdown(
            options,
            Some(TerminalShellPickOption(selected)),
            |selected| Message::TerminalShellSelected(selected.0),
        ),
    )
}

fn startup_custom_directory_row(browser: &FileBrowser) -> SettingsRow<'_> {
    path_entry_row(EntryRow {
        title: tr!("Custom Startup Directory"),
        saved: browser
            .user_config()
            .startup_custom_directory
            .to_string_lossy()
            .into_owned(),
        draft: &browser.startup_custom_directory_input,
        placeholder: tr!("Directory"),
        on_input: Box::new(Message::StartupCustomDirectoryInputChanged),
        submit: Message::StartupCustomDirectoryCommitted,
        note: browser
            .startup_custom_directory_error
            .clone()
            .map(RowNote::Error),
        unit: None,
        trailing: Vec::new(),
    })
}
