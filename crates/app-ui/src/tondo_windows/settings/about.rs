//! 「关于」：程序图标、名字、版本，许可证，仓库链接、日志、复制排错信息；日志是它下面的二级页。

use bennu_theme::icons::IconSymbol;
use semver::Version;
use tondo_ui::{
    column, container, paragraph, swap, switch, text, Align, Edges, Element, TextSize, Tone,
};

use super::chrome::page;
use crate::app::updates::{UpdateCheck, UpdateMessage};
use crate::app::FileBrowser;
use crate::formatting::format_system_time;
use crate::model::{ApplicationLogLevel, Message, SettingsSubpage};
use crate::tondo_windows::app::WindowsApp;
use crate::tondo_windows::page::{
    dependent, group, inset, link, notice, setting, trailing_setting, Choices, Note,
};

/// 品牌名，不翻译。
const APP_DISPLAY_NAME: &str = "Bennu";

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AboutPage {
    newer_release: Option<Version>,
    /// 「检查更新」下面那行小字；还没查过时没有。
    check: Option<Note>,
    checks_itself: bool,
    /// 刚复制过排错信息：说明换成「复制好了」。
    copied: bool,
}

impl AboutPage {
    pub(super) fn of(browser: &FileBrowser) -> Self {
        let updates = &browser.user_config().updates;
        let newer_release = browser.newer_release().cloned();
        let last_checked = updates.last_check.as_ref().map(|last| {
            let time = format_system_time(last.at);
            Note::Hint(match newer_release {
                Some(_) => tr!("Last checked: %1", time),
                None => tr!("Last checked: %1. No newer version.", time),
            })
        });
        Self {
            check: match &browser.update_check {
                UpdateCheck::Idle => last_checked,
                UpdateCheck::Running => Some(Note::Hint(tr!("Checking..."))),
                UpdateCheck::Failed(reason) => {
                    Some(Note::Error(tr!("Could not check for updates: %1", reason)))
                }
            },
            newer_release,
            checks_itself: updates.automatic,
            copied: browser.troubleshooting_info_copied,
        }
    }

    /// 「更新」一组：有新版本时最上面一行说是哪一版。
    fn updates(&self, app: &WindowsApp) -> Element<WindowsApp> {
        let update = |message: UpdateMessage| {
            move |app: &mut WindowsApp| app.send(Message::Update(message.clone()))
        };
        let newer = self.newer_release.as_ref().map(|version| {
            link(
                tr!("Version %1 is available", version),
                Some(Note::Hint(tr!(
                    "See what is new and get it in your browser."
                ))),
                app.symbol(IconSymbol::ArrowUpRight),
                update(UpdateMessage::ReleasePageRequested(version.clone())),
            )
        });
        let check = link(
            tr!("Check for Updates"),
            self.check.clone(),
            app.symbol(IconSymbol::Refresh),
            update(UpdateMessage::CheckRequested),
        );
        let toggle = update(UpdateMessage::AutomaticToggled);
        let automatic = trailing_setting(
            tr!("Check for updates automatically"),
            Some(Note::Hint(tr!(
                "Once a day. Only reads the latest version number from GitHub."
            ))),
            switch(String::new(), self.checks_itself)
                .on_toggle(move |app: &mut WindowsApp, _| toggle(app)),
        );
        let rows = newer.into_iter().chain([check, automatic]).collect();
        group(Some(tr!("Updates")), rows)
    }

    pub(super) fn view(&self, app: &WindowsApp) -> Element<WindowsApp> {
        let identity = column![
            app.app_icon(crate::app_icon::DISPLAY_ICON_SIZE),
            text(APP_DISPLAY_NAME).size(TextSize::Display),
            text(tr!("Version %1", env!("CARGO_PKG_VERSION")))
                .size(TextSize::Caption)
                .tone(Tone::Muted),
        ]
        .gap(6.0)
        .align(Align::Center)
        .width(tondo_ui::fill());
        let troubleshooting = match self.copied {
            true => tr!("Copied. Paste it into your bug report."),
            false => tr!(
                "Version, system and how the window is drawn, for bug reports. No file names or paths."
            ),
        };
        page(app, vec![
            container(identity)
                .padding(Edges {
                    top: 8.0,
                    bottom: 4.0,
                    ..Edges::ZERO
                })
                .width(tondo_ui::fill())
                .into(),
            self.updates(app),
            group(
                Some(tr!("License")),
                vec![
                    notice(Note::Hint(tr!(
                        "Bennu is free software released under the GNU General Public License, version 3 or later."
                    ))),
                    // 内置图标的许可证随安装包装在 /usr/share/licenses/bennu/ 下。
                    notice(Note::Hint(tr!(
                        "File and folder icons come from Material Icon Theme (MIT License). Interface icons and the monochrome file icons come from Lucide (ISC License)."
                    ))),
                ],
            ),
            group(
                None,
                vec![
                    link(
                        tr!("GitHub repository"),
                        Some(Note::Hint(tr!(
                            "Report issues or browse the source code in your browser."
                        ))),
                        app.symbol(IconSymbol::ArrowUpRight),
                        |app: &mut WindowsApp| app.send(Message::AboutRepositoryLinkPressed),
                    ),
                    link(
                        tr!("Logs"),
                        None,
                        app.symbol(IconSymbol::ChevronRight),
                        |app: &mut WindowsApp| {
                            app.send(Message::SettingsSubpageOpened(SettingsSubpage::Logs));
                        },
                    ),
                    link(
                        tr!("Copy Troubleshooting Info"),
                        Some(Note::Hint(troubleshooting)),
                        app.symbol(IconSymbol::Copy),
                        |app: &mut WindowsApp| {
                            app.send(Message::TroubleshootingInfoCopyRequested);
                        },
                    ),
                ],
            ),
        ])
    }
}

/// 「日志」二级页：按级别筛的日志，每条一段。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LogsPage {
    level: ApplicationLogLevel,
    levels: Choices<ApplicationLogLevel>,
    notices: Vec<Note>,
    /// 每条：时间 · 级别 · 来源，和内容。
    entries: Vec<(String, String)>,
}

impl LogsPage {
    pub(super) fn of(browser: &FileBrowser) -> Self {
        let logs = &browser.application_logs;
        let mut notices = Vec::new();
        notices.extend(logs.journald_warning.clone().map(Note::Hint));
        notices.extend(logs.load_error.clone().map(Note::Error));
        if logs.is_loading() {
            notices.push(Note::Hint(tr!("Loading logs...")));
        }
        let entries: Vec<(String, String)> = logs
            .visible_entries()
            .map(|entry| {
                let metadata = format!(
                    "{}  ·  {}  ·  {}",
                    format_system_time(entry.timestamp),
                    entry.level.label(),
                    entry.source.label()
                );
                (metadata, entry.message.clone())
            })
            .collect();
        if entries.is_empty() && !logs.is_loading() && logs.load_error.is_none() {
            notices.push(Note::Hint(tr!("No logs for this level.")));
        }
        Self {
            level: logs.threshold,
            levels: Choices::new(
                ApplicationLogLevel::ALL,
                |level| level.label(),
                &logs.threshold,
            ),
            notices,
            entries,
        }
    }

    pub(super) fn view(&self, app: &WindowsApp) -> Element<WindowsApp> {
        let mut rows: Vec<Element<WindowsApp>> = self.notices.iter().cloned().map(notice).collect();
        let entries = self.entries.iter().enumerate();
        let entries = entries.map(|(index, (metadata, message))| {
            let entry = inset(
                column![
                    text(metadata.clone())
                        .size(TextSize::Caption)
                        .tone(Tone::Muted),
                    paragraph(message.clone()).width(tondo_ui::fill()),
                ]
                .gap(3.0)
                .padding(Edges {
                    top: 8.0,
                    bottom: 8.0,
                    ..Edges::ZERO
                })
                .width(tondo_ui::fill()),
            );
            match index {
                0 => entry,
                _ => dependent(entry),
            }
        });
        if !self.entries.is_empty() {
            // 两百条一条条来去又乱又重：换级别时整列一起淡过去。
            let entries = Element::from(column(entries.collect()).gap(2.0)).key(self.level);
            rows.push(Element::from(swap(entries)).key("日志"));
        }
        page(
            app,
            vec![
                group(
                    None,
                    vec![setting(
                        tr!("Display level"),
                        None,
                        self.levels
                            .segmented(Message::ApplicationLogThresholdSelected),
                    )],
                ),
                group(None, rows),
            ],
        )
    }
}
