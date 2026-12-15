//! 「预览」：哪些后缀按什么预览、预览多大的文件、文件夹预览展开几层、远程位置要不要缩略图。

use tondo_ui::{
    button, column, container, icon, item, row, space, switch, text, wrap, Align, Corner, Edges,
    Element, Icon, TextSize, Tone,
};

use super::app::{InputField, SettingsApp};
use super::page::{entry, group, inset, link, notice, page, setting, Note};
use crate::app::FileBrowser;
use crate::config::{PreviewFileSizeKind, PreviewSizeLimitKind};
use crate::model::Message;

/// 收着时每类露出几个后缀，余下的只说个数。
const COLLAPSED_EXTENSIONS: usize = 4;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PreviewPage {
    kinds: Vec<ExtensionKind>,
    limits: Vec<Limit>,
    expand_levels: Limit,
    remote_thumbnails: bool,
}

/// 一类文件按哪些后缀预览：展开时能添、能删、能恢复默认。
#[derive(Clone, Debug, PartialEq)]
struct ExtensionKind {
    title: String,
    extensions: Vec<String>,
    expanded: bool,
    input: String,
    error: Option<String>,
    /// 点过一次「恢复默认」，等第二次确认。
    confirming_reset: bool,
}

/// 改了要回车才生效的一个数（大小上限、展开几层）。
#[derive(Clone, Debug, PartialEq)]
struct Limit {
    title: String,
    saved: String,
    draft: String,
    note: Option<Note>,
}

impl PreviewPage {
    pub(super) fn of(browser: &FileBrowser) -> Self {
        let config = browser.user_config();
        let kinds = PreviewFileSizeKind::ALL
            .iter()
            .enumerate()
            .map(|(index, kind)| ExtensionKind {
                title: kind_title(*kind),
                extensions: config.preview_extension_rules.list(*kind).to_vec(),
                expanded: browser.preview_extension_expanded[index],
                input: browser.preview_extension_inputs[index].clone(),
                error: browser.preview_extension_input_errors[index].clone(),
                confirming_reset: browser.preview_extension_reset_confirmation == Some(index),
            })
            .collect();
        let limits = PreviewSizeLimitKind::ALL
            .iter()
            .enumerate()
            .map(|(index, kind)| {
                let saved = config.preview_size_limits.limit(*kind);
                let note = match &browser.preview_size_limit_errors[index] {
                    Some(error) => Some(Note::Error(error.clone())),
                    None if saved == 0 => Some(Note::Hint(tr!(
                        "Size is unlimited: previewing very large files may use a lot of memory."
                    ))),
                    None => None,
                };
                Limit {
                    title: match kind {
                        PreviewSizeLimitKind::Image => tr!("Max Image Preview"),
                        PreviewSizeLimitKind::Document => tr!("Max Document Preview"),
                        PreviewSizeLimitKind::Sqlite => tr!("Max SQLite Preview"),
                    },
                    saved: bennu_localization::format_file_size_exact(saved),
                    draft: browser.preview_size_limit_inputs[index].clone(),
                    note,
                }
            })
            .collect();
        Self {
            kinds,
            limits,
            expand_levels: Limit {
                title: tr!("Preview Expand Levels"),
                saved: config.preview_directory_expand_levels.to_string(),
                draft: browser.preview_directory_expand_levels_input.clone(),
                note: browser
                    .preview_directory_expand_levels_error
                    .clone()
                    .map(Note::Error),
            },
            remote_thumbnails: browser.remote_list_thumbnail_downloads_enabled(),
        }
    }

    pub(super) fn view(&self, app: &SettingsApp) -> Element<SettingsApp> {
        let mut types = Vec::new();
        for (index, kind) in self.kinds.iter().enumerate() {
            types.push(match kind.expanded {
                true => entry(vec![
                    kind_row(index, kind),
                    extension_editor(app, index, kind),
                ]),
                false => kind_row(index, kind),
            });
        }
        let mut limits: Vec<Element<SettingsApp>> = self
            .limits
            .iter()
            .enumerate()
            .map(|(index, limit)| {
                limit_row(
                    app,
                    limit,
                    InputField::PreviewSizeLimit(index),
                    "0",
                    move |value| Message::PreviewSizeLimitInputChanged(index, value),
                    Message::PreviewSizeLimitInputCommitted(index),
                    None,
                )
            })
            .collect();
        limits.push(limit_row(
            app,
            &self.expand_levels,
            InputField::PreviewExpandLevels,
            "1",
            Message::PreviewDirectoryExpandLevelsInputChanged,
            Message::PreviewDirectoryExpandLevelsInputCommitted,
            Some(tr!("levels")),
        ));
        page(vec![
            group(Some(tr!("File types")), types),
            group(Some(tr!("Size limits")), limits),
            group(
                Some(tr!("Network")),
                vec![setting(
                    tr!("Remote List Thumbnails"),
                    Some(Note::Hint(tr!(
                        "When enabled, images and videos on remote locations may use more data."
                    ))),
                    switch(String::new(), self.remote_thumbnails).on_toggle(
                        |app: &mut SettingsApp, _| {
                            app.send(Message::NetworkListThumbnailDownloadsToggled);
                        },
                    ),
                )],
            ),
        ])
    }
}

fn kind_title(kind: PreviewFileSizeKind) -> String {
    match kind {
        PreviewFileSizeKind::Text => tr!("Extra Text Extensions"),
        PreviewFileSizeKind::Image => tr!("Extra Image Extensions"),
        PreviewFileSizeKind::Video => tr!("Extra Video Extensions"),
        PreviewFileSizeKind::Audio => tr!("Extra Audio Extensions"),
        PreviewFileSizeKind::Archive => tr!("Archive Preview Extensions"),
        PreviewFileSizeKind::Document => tr!("Document Preview Extensions"),
        PreviewFileSizeKind::Sqlite => tr!("SQLite Preview Extensions"),
    }
}

/// 一类：名字，下面一行是前几个后缀和还有几个；点开、收起。
fn kind_row(index: usize, kind: &ExtensionKind) -> Element<SettingsApp> {
    let shown = kind
        .extensions
        .iter()
        .take(COLLAPSED_EXTENSIONS)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join("  ");
    let summary = match kind.extensions.len().saturating_sub(COLLAPSED_EXTENSIONS) {
        0 => shown,
        more => format!("{shown}  +{more}"),
    };
    let sign = match kind.expanded {
        true => Icon::ChevronDown,
        false => Icon::ChevronRight,
    };
    link(
        kind.title.clone(),
        (!summary.is_empty()).then_some(Note::Hint(summary)),
        sign,
        move |app: &mut SettingsApp| app.send(Message::PreviewExtensionExpandToggled(index)),
    )
}

/// 展开的那一类：添加的框、恢复默认（点两次），下面每个后缀一枚能删的小块。
fn extension_editor(app: &SettingsApp, index: usize, kind: &ExtensionKind) -> Element<SettingsApp> {
    let input = container(app.input(
        InputField::PreviewExtension(index),
        &kind.input,
        "txt".to_owned(),
        move |value| Message::PreviewExtensionInputChanged(index, value),
        Some(Message::PreviewExtensionInputCommitted(index)),
    ))
    .width(160.0);
    let add = button(tr!("Add")).on_press(move |app: &mut SettingsApp| {
        app.send(Message::PreviewExtensionInputCommitted(index));
    });
    let reset =
        match kind.confirming_reset {
            true => button(tr!("Click Again to Reset")).danger().on_press(
                move |app: &mut SettingsApp| {
                    app.send(Message::PreviewExtensionResetConfirmed(index));
                },
            ),
            false => button(tr!("Reset"))
                .plain()
                .on_press(move |app: &mut SettingsApp| {
                    app.send(Message::PreviewExtensionResetRequested(index));
                }),
        };
    let mut parts: Vec<Element<SettingsApp>> = vec![inset(
        row![input, add, space(tondo_ui::fill(), 0), reset]
            .gap(8.0)
            .align(Align::Center)
            .width(tondo_ui::fill()),
    )];
    parts.extend(kind.error.clone().map(|error| notice(Note::Error(error))));
    if !kind.extensions.is_empty() {
        parts.push(inset(
            wrap(
                kind.extensions
                    .iter()
                    .map(|extension| extension_chip(index, extension))
                    .collect(),
            )
            .gap(6.0)
            .line_gap(6.0),
        ));
    }
    container(column(parts).gap(10.0).width(tondo_ui::fill()))
        .padding(Edges {
            top: 4.0,
            bottom: 14.0,
            ..Edges::ZERO
        })
        .width(tondo_ui::fill())
        .into()
}

/// 一个后缀：字和后面一个 ×，点 × 删掉。
fn extension_chip(index: usize, extension: &str) -> Element<SettingsApp> {
    let removed = extension.to_owned();
    container(
        row![
            text(extension.to_owned()).size(TextSize::Caption),
            item(icon(Icon::Close).size(12.0).tone(Tone::Muted)).on_press(
                move |app: &mut SettingsApp| {
                    app.send(Message::PreviewExtensionRemoved(index, removed.clone()));
                }
            ),
        ]
        .gap(4.0)
        .align(Align::Center),
    )
    .padding(Edges {
        left: 10.0,
        right: 6.0,
        top: 4.0,
        bottom: 4.0,
    })
    .background(Tone::High)
    .corner(Corner::Inner)
    .into()
}

/// 改了回车才生效的一个数；后面可以跟个单位。
fn limit_row(
    app: &SettingsApp,
    limit: &Limit,
    field: InputField,
    placeholder: &str,
    changed: impl Fn(String) -> Message + 'static,
    submit: Message,
    unit: Option<String>,
) -> Element<SettingsApp> {
    let input = app
        .input(
            field,
            &limit.draft,
            placeholder.to_owned(),
            changed,
            Some(submit.clone()),
        )
        .invalid(matches!(limit.note, Some(Note::Error(_))));
    let trailing = unit
        .map(|unit| text(unit).size(TextSize::Caption).tone(Tone::Muted).into())
        .into_iter()
        .collect();
    setting(
        limit.title.clone(),
        limit.note.clone(),
        app.entry(input, limit.saved != limit.draft, submit, trailing),
    )
}
