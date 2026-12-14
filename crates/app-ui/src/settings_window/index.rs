//! 「索引」：总开关、状态、出过的问题、索引哪些位置、排除哪些位置、变化最多的文件夹、索引不索引文件
//! 内容。关着索引时只有总开关。关之前先弹框说清楚少了什么。

use std::path::PathBuf;

use bennu_theme::icons::IconSymbol;
use file_search::config::MAX_EXTRACT_BYTES;
use file_search::{SearchPathConfigurationPhase, SearchRootAvailability};
use tondo::FontWeight;
use tondo_ui::{
    button, column, dialog, icon_button, paragraph, row, space, switch, text, Element, Tone,
};

use super::app::{InputField, SettingsApp};
use super::index_status::{issues, Issue, StatusCard};
use super::page::{
    described_group, group, inset, notice, page, setting, trailing_setting, wide_setting, Note,
};
use crate::app::FileBrowser;
use crate::formatting::{format_file_size, format_middle_ellipsized_text};
use crate::model::{IndexPower, Message, SearchPathEntryKind};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct IndexPage {
    on: bool,
    switch_note: Option<Note>,
    /// 在问要不要关索引。
    pub(super) confirming_off: bool,
    /// 开着时才有下面这些。
    details: Option<Details>,
}

#[derive(Clone, Debug, PartialEq)]
struct Details {
    status: StatusCard,
    issues: Vec<Issue>,
    indexed: Locations,
    excluded: Locations,
    busiest: Busiest,
    /// 读到了索引配置时：内容索引开着没有。
    contents: Option<bool>,
}

/// 一组位置：在读、出了什么事的说明，一个个位置，添加的框。
#[derive(Clone, Debug, PartialEq)]
struct Locations {
    notices: Vec<Note>,
    /// 每个位置和它下面那行状态。
    paths: Vec<(PathBuf, String)>,
    /// 读到配置以后才有添加的框：（框里的字，选目录的对话框开着）。
    input: Option<(String, bool)>,
    /// 配置失败了可以再试一次。
    retry: bool,
}

/// 变化最多的文件夹：在读、读不到时只有一句话。
#[derive(Clone, Debug, PartialEq)]
enum Busiest {
    Message(String),
    /// 组说明（从什么时候算起），几个文件夹。
    Read(String, Vec<Busy>),
}

#[derive(Clone, Debug, PartialEq)]
struct Busy {
    path: PathBuf,
    changes: u64,
}

impl IndexPage {
    pub(super) fn of(browser: &FileBrowser) -> Self {
        let service = &browser.search_service;
        let (on, switch_note) = match &service.power {
            IndexPower::On | IndexPower::ConfirmingTurnOff => (true, None),
            IndexPower::TurningOff => (
                false,
                Some(Note::Hint(tr!(
                    "Stopping the index service and deleting the index..."
                ))),
            ),
            IndexPower::Off {
                turn_off_failure: None,
            } => (
                false,
                Some(Note::Hint(tr!(
                    "Search only looks in the current folder and its subfolders."
                ))),
            ),
            IndexPower::Off {
                turn_off_failure: Some(error),
            } => (
                false,
                Some(Note::Error(tr!(
                    "Indexing is off, but turning it off did not finish: %1",
                    error
                ))),
            ),
        };
        let details = (!service.is_off()).then(|| Details {
            status: StatusCard::of(service, &browser.home_dir),
            issues: issues(service),
            indexed: indexed_locations(browser),
            excluded: excluded_locations(browser),
            busiest: busiest(browser),
            contents: service
                .path_settings
                .confirmed
                .is_some()
                .then_some(service.path_settings.draft.content_indexing_enabled),
        });
        Self {
            on,
            switch_note,
            confirming_off: service.power == IndexPower::ConfirmingTurnOff,
            details,
        }
    }

    pub(super) fn view(&self, app: &SettingsApp) -> Element<SettingsApp> {
        let switch_row = setting(
            tr!("Enable Indexing"),
            self.switch_note.clone(),
            switch(String::new(), self.on).on_toggle(|app: &mut SettingsApp, _| {
                app.send(Message::SearchIndexSwitchPressed);
            }),
        );
        let Some(details) = &self.details else {
            return page(vec![group(None, vec![switch_row])]);
        };
        let mut groups = vec![group(
            None,
            vec![switch_row, inset(details.status.view(app))],
        )];
        if !details.issues.is_empty() {
            groups.push(group(
                Some(tr!("Issue history")),
                details
                    .issues
                    .iter()
                    .map(|issue| inset(issue.view()))
                    .collect(),
            ));
        }
        groups.push(group(
            Some(tr!("Indexed locations")),
            details.indexed.view(app, SearchPathEntryKind::CustomRoot),
        ));
        groups.push(group(
            Some(tr!("Excluded locations")),
            details.excluded.view(app, SearchPathEntryKind::Exclusion),
        ));
        groups.push(busiest_group(&details.busiest));
        let contents = match details.contents {
            None => notice(Note::Hint(tr!("Loading index settings..."))),
            Some(enabled) => setting(
                tr!("Index File Contents"),
                Some(Note::Hint(tr!(
                    "Maximum content extraction: %1",
                    format_file_size(MAX_EXTRACT_BYTES)
                ))),
                switch(String::new(), enabled).on_toggle(|app: &mut SettingsApp, _| {
                    app.send(Message::SearchContentIndexingToggled);
                }),
            ),
        };
        groups.push(group(Some(tr!("Content indexing")), vec![contents]));
        page(groups)
    }
}

/// 关之前说清楚少了什么，免得关了以后当成出错来报。一直在描述里，开关由 `open` 管（关的时候还要缩回去）。
pub(super) fn turn_off_dialog(open: bool) -> Element<SettingsApp> {
    let cancel = |app: &mut SettingsApp| app.send(Message::SearchIndexTurnOffCanceled);
    let confirm = |app: &mut SettingsApp| app.send(Message::SearchIndexTurnOffConfirmed);
    let content = column![
        text(tr!("Turn Off Indexing?"))
            .size(17.0)
            .weight(FontWeight::Medium),
        paragraph(tr!(
            "The background index service stops and won't start again, and the index built so far is deleted.\n\nWhile indexing is off:\n• Search only looks in the current folder and its subfolders\n• The Super Box, smart folders and “All indexed locations” find nothing\n• The sidebar no longer lists tags, and opening a tag finds no files\n\nTurning it back on builds the index from scratch."
        ))
        .tone(Tone::Muted)
        .width(tondo_ui::fill()),
        space(0, 4),
        row![
            space(tondo_ui::fill(), 0),
            button(tr!("Cancel")).plain().on_press(cancel),
            button(tr!("Turn Off Indexing")).danger().on_press(confirm),
        ]
        .gap(8.0),
    ]
    .gap(10.0);
    dialog(open, content)
        .width(460.0)
        .on_dismiss(cancel)
        .on_confirm(confirm)
        .into()
}

impl Locations {
    fn view(&self, app: &SettingsApp, kind: SearchPathEntryKind) -> Vec<Element<SettingsApp>> {
        let mut rows: Vec<Element<SettingsApp>> = Vec::new();
        for note in &self.notices {
            rows.push(match (note, self.retry) {
                (Note::Error(_), true) => trailing_setting(
                    String::new(),
                    Some(note.clone()),
                    button(tr!("Retry")).on_press(|app: &mut SettingsApp| {
                        app.send(Message::SearchPathConfigurationRetryPressed);
                    }),
                ),
                _ => notice(note.clone()),
            });
        }
        rows.extend(self.paths.iter().map(|(path, status)| {
            let removed = path.clone();
            trailing_setting(
                format_middle_ellipsized_text(&path.to_string_lossy(), 72),
                Some(Note::Hint(status.clone())),
                tondo_ui::tooltip(
                    icon_button(app.symbol(IconSymbol::Trash)).on_press(
                        move |app: &mut SettingsApp| {
                            app.send(Message::SearchPathEntryRemoved(kind, removed.clone()));
                        },
                    ),
                    tr!("Remove location"),
                ),
            )
        }));
        if let Some((draft, picking)) = &self.input {
            let input = app.input(
                InputField::SearchPath(kind),
                draft,
                tr!("Absolute path"),
                move |value| Message::SearchPathInputChanged(kind, value),
                Some(Message::SearchPathInputCommitted(kind)),
            );
            let mut chooser = icon_button(app.symbol(IconSymbol::FolderOpen));
            if !picking {
                chooser = chooser.on_press(move |app: &mut SettingsApp| {
                    app.send(Message::SearchPathDirectoryChooserPressed(kind));
                });
            }
            rows.push(wide_setting(
                tr!("Add a location"),
                None,
                app.entry(
                    input,
                    !draft.is_empty(),
                    Message::SearchPathInputCommitted(kind),
                    vec![tondo_ui::tooltip(chooser, tr!("Choose directory")).into()],
                ),
            ));
        }
        rows
    }
}

fn indexed_locations(browser: &FileBrowser) -> Locations {
    let settings = &browser.search_service.path_settings;
    if settings.confirmed.is_none() {
        return Locations::loading(tr!("Loading indexed locations..."));
    }
    let (mut notices, retry) = configuration_state(browser);
    let paths = settings
        .draft
        .custom_roots
        .iter()
        .map(|path| (path.clone(), configured_root_status(browser, path)))
        .collect::<Vec<_>>();
    if paths.is_empty() {
        notices.push(Note::Hint(tr!(
            "Home is indexed by default. Add another location here."
        )));
    }
    notices.extend(picker_failure(browser, SearchPathEntryKind::CustomRoot));
    Locations {
        notices,
        paths,
        input: Some((
            settings.custom_root_input.clone(),
            settings.picker_in_flight.is_some(),
        )),
        retry,
    }
}

fn excluded_locations(browser: &FileBrowser) -> Locations {
    let settings = &browser.search_service.path_settings;
    if settings.confirmed.is_none() {
        return Locations::loading(tr!("Loading excluded locations..."));
    }
    let paths = settings
        .draft
        .exclusions
        .iter()
        .map(|path| (path.clone(), tr!("Excluded")))
        .collect::<Vec<_>>();
    let mut notices = Vec::new();
    if paths.is_empty() {
        notices.push(Note::Hint(tr!("No additional locations are excluded.")));
    }
    notices.extend(picker_failure(browser, SearchPathEntryKind::Exclusion));
    Locations {
        notices,
        paths,
        input: Some((
            settings.exclusion_input.clone(),
            settings.picker_in_flight.is_some(),
        )),
        retry: false,
    }
}

impl Locations {
    fn loading(words: String) -> Self {
        Self {
            notices: vec![Note::Hint(words)],
            paths: Vec::new(),
            input: None,
            retry: false,
        }
    }
}

fn picker_failure(browser: &FileBrowser, kind: SearchPathEntryKind) -> Option<Note> {
    browser
        .search_service
        .path_settings
        .picker_failure
        .as_ref()
        .filter(|(failed_kind, _)| *failed_kind == kind)
        .map(|(_, message)| Note::Error(message.clone()))
}

/// 在应用、应用失败了（能再试），都没有就没话说。服务给的原话只作详情，外层一句译文。
fn configuration_state(browser: &FileBrowser) -> (Vec<Note>, bool) {
    let settings = &browser.search_service.path_settings;
    let applying = || (vec![Note::Hint(tr!("Applying index settings..."))], false);
    let failed = |detail: &str| {
        (
            vec![Note::Error(tr!(
                "Could not apply index settings: %1",
                detail
            ))],
            true,
        )
    };
    if settings.apply_in_flight {
        return applying();
    }
    if let Some(message) = settings.failure.as_ref() {
        return failed(message);
    }
    let phase = browser
        .search_service
        .confirmed_status
        .as_ref()
        .and_then(|service| service.index_status.as_ref())
        .map(|index| &index.path_configuration.phase);
    match phase {
        None | Some(SearchPathConfigurationPhase::Ready) => (Vec::new(), false),
        Some(SearchPathConfigurationPhase::Applying) => applying(),
        Some(SearchPathConfigurationPhase::Failed { message }) => failed(message),
    }
}

fn configured_root_status(browser: &FileBrowser, path: &std::path::Path) -> String {
    let Some(root) = browser
        .search_service
        .confirmed_status
        .as_ref()
        .and_then(|service| service.index_status.as_ref())
        .and_then(|index| {
            index
                .path_configuration
                .roots
                .iter()
                .find(|root| root.path == path)
        })
    else {
        return tr!("Waiting for status");
    };
    match &root.availability {
        SearchRootAvailability::Available => tr!("Available"),
        SearchRootAvailability::Unavailable { message } => tr!("Unavailable: %1", message),
        SearchRootAvailability::MountChanged { message } => tr!("Storage changed: %1", message),
    }
}

/// 服务这次启动以来文件变化交给索引处理最多的文件夹，帮用户看出哪些一直在写的值得排除。
fn busiest(browser: &FileBrowser) -> Busiest {
    match &browser.search_service.busiest_directories {
        None => Busiest::Message(tr!("Loading busiest folders...")),
        Some(Err(detail)) => {
            Busiest::Message(tr!("Could not read the busiest folders: %1", detail))
        }
        Some(Ok(busiest)) => {
            let since =
                std::time::UNIX_EPOCH + std::time::Duration::from_secs(busiest.since_unix_seconds);
            let path_settings = &browser.search_service.path_settings;
            let folders = busiest
                .directories
                .iter()
                .filter(|busy| path_settings.offers_busy_folder(&busy.path))
                .map(|busy| Busy {
                    path: busy.path.clone(),
                    changes: busy.changes,
                })
                .collect();
            let description = tr!(
                "Changes the index handled since %1. Excluding folders you never search saves this work.",
                crate::formatting::format_system_time(since)
            );
            Busiest::Read(description, folders)
        }
    }
}

fn busiest_group(busiest: &Busiest) -> Element<SettingsApp> {
    let (description, folders) = match busiest {
        Busiest::Message(words) => {
            return group(
                Some(tr!("Busiest folders")),
                vec![notice(Note::Hint(words.clone()))],
            );
        }
        Busiest::Read(description, folders) => (description, folders),
    };
    let mut rows = Vec::new();
    if folders.is_empty() {
        rows.push(notice(Note::Hint(tr!("No changes yet"))));
    }
    rows.extend(folders.iter().map(|busy| {
        let excluded = busy.path.clone();
        trailing_setting(
            format_middle_ellipsized_text(&busy.path.to_string_lossy(), 72),
            Some(Note::Hint(tr!("%1 changes", busy.changes))),
            button(tr!("Exclude")).on_press(move |app: &mut SettingsApp| {
                app.send(Message::BusyFolderExcluded(excluded.clone()));
            }),
        )
    }));
    described_group(tr!("Busiest folders"), description.clone(), rows)
}
