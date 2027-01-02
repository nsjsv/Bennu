//! 「预览」：预览窗口什么时候自己关、哪些后缀按什么预览、预览多大的文件、文件夹预览展开几层、远程位置要不要缩略图。

use tondo_ui::{
    button, column, container, row, space, switch, tag, text, wrap, Align, Edges, Element, Icon,
    TextSize, Tone,
};

use super::chrome::page;
use crate::app::FileBrowser;
use crate::config::{PreviewAutoClose, PreviewFileSizeKind, PreviewSizeLimitKind};
use crate::model::{Message, SettingsReset};
use crate::tondo_windows::app::{InputField, WindowsApp};
use crate::tondo_windows::page::{
    group, inset, link, notice, setting, trailing_setting, unfolding, Note,
};

/// 收着时每类露出几个后缀，余下的只说个数。
const COLLAPSED_EXTENSIONS: usize = 4;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PreviewPage {
    auto_close: PreviewAutoClose,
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
                    title: limit_title(*kind),
                    saved: bennu_localization::format_file_size_exact(saved),
                    draft: browser.preview_size_limit_inputs[index].clone(),
                    note,
                }
            })
            .collect();
        Self {
            auto_close: config.preview_auto_close,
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

    pub(super) fn view(&self, app: &WindowsApp) -> Element<WindowsApp> {
        let types = self
            .kinds
            .iter()
            .enumerate()
            .map(|(index, kind)| {
                let editor = kind.expanded.then(|| extension_editor(app, index, kind));
                unfolding(kind_row(index, kind), editor)
            })
            .collect();
        let mut limits: Vec<Element<WindowsApp>> = self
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
        page(
            app,
            vec![
                group(
                    Some(tr!("Preview window")),
                    auto_close_rows(self.auto_close),
                ),
                group(Some(tr!("File types")), types),
                group(Some(tr!("Size limits")), limits),
                group(
                    Some(tr!("Network")),
                    vec![trailing_setting(
                        tr!("Remote List Thumbnails"),
                        Some(Note::Hint(tr!(
                        "When enabled, images and videos on remote locations may use more data."
                    ))),
                        switch(String::new(), self.remote_thumbnails).on_toggle(
                            |app: &mut WindowsApp, _| {
                                app.send(Message::NetworkListThumbnailDownloadsToggled);
                            },
                        ),
                    )],
                ),
            ],
        )
    }
}

/// 预览窗口什么时候自己关。没了焦点就关时，换文件要先回主窗口，那时已经关了：「切换文件」单独开关看不出区别，
/// 那时它是灰的。
fn auto_close_rows(auto_close: PreviewAutoClose) -> Vec<Element<WindowsApp>> {
    let PreviewAutoClose {
        on_focus_loss,
        on_file_switch,
    } = auto_close;
    let focus_loss = switch(String::new(), on_focus_loss).on_toggle(
        move |app: &mut WindowsApp, on_focus_loss| {
            app.send(Message::PreviewAutoCloseSelected(PreviewAutoClose {
                on_focus_loss,
                on_file_switch,
            }));
        },
    );
    let file_switch = switch(String::new(), on_file_switch);
    let file_switch = match on_focus_loss {
        true => file_switch,
        false => file_switch.on_toggle(move |app: &mut WindowsApp, on_file_switch| {
            app.send(Message::PreviewAutoCloseSelected(PreviewAutoClose {
                on_focus_loss,
                on_file_switch,
            }));
        }),
    };
    vec![
        trailing_setting(
            tr!("Close when it loses focus"),
            Some(Note::Hint(tr!(
                "Turn off if moving the mouse away closes the preview"
            ))),
            focus_loss,
        ),
        trailing_setting(
            tr!("Close when another file is selected"),
            None,
            file_switch,
        ),
    ]
}

pub(super) fn kind_title(kind: PreviewFileSizeKind) -> String {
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

pub(super) fn limit_title(kind: PreviewSizeLimitKind) -> String {
    match kind {
        PreviewSizeLimitKind::Image => tr!("Max Image Preview"),
        PreviewSizeLimitKind::Document => tr!("Max Document Preview"),
        PreviewSizeLimitKind::Sqlite => tr!("Max SQLite Preview"),
    }
}

/// 一类：名字，下面一行是前几个后缀和还有几个；点开、收起。
fn kind_row(index: usize, kind: &ExtensionKind) -> Element<WindowsApp> {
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
        move |app: &mut WindowsApp| app.send(Message::PreviewExtensionExpandToggled(index)),
    )
}

/// 展开的那一类：添加的框、恢复默认（先问一声），下面每个后缀一枚能删的小块。
fn extension_editor(app: &WindowsApp, index: usize, kind: &ExtensionKind) -> Element<WindowsApp> {
    let input = container(app.input(
        InputField::PreviewExtension(index),
        &kind.input,
        "txt".to_owned(),
        move |value| Message::PreviewExtensionInputChanged(index, value),
        Some(Message::PreviewExtensionInputCommitted(index)),
    ))
    .width(160.0);
    let add = button(tr!("Add")).on_press(move |app: &mut WindowsApp| {
        app.send(Message::PreviewExtensionInputCommitted(index));
    });
    let reset = button(tr!("Reset"))
        .plain()
        .on_press(move |app: &mut WindowsApp| {
            let reset = SettingsReset::PreviewExtensions(index);
            app.send(Message::SettingsResetRequested(reset));
        });
    let mut parts: Vec<Element<WindowsApp>> = vec![inset(
        row![input, add, space(tondo_ui::fill(), 0), reset]
            .gap(8.0)
            .align(Align::Center)
            .width(tondo_ui::fill()),
    )];
    parts.extend(kind.error.clone().map(|error| notice(Note::Error(error))));
    if !kind.extensions.is_empty() {
        parts.push(inset(
            // 按后缀认：删掉一个，后面的从原来的地方滑过来。
            wrap(
                kind.extensions
                    .iter()
                    .map(|extension| {
                        let removed = extension.clone();
                        Element::from(tag(extension.as_str()).on_remove(
                            move |app: &mut WindowsApp| {
                                app.send(Message::PreviewExtensionRemoved(index, removed.clone()));
                            },
                        ))
                        .key(extension)
                    })
                    .collect(),
            )
            .gap(6.0),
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

/// 改了回车才生效的一个数；后面可以跟个单位。
fn limit_row(
    app: &WindowsApp,
    limit: &Limit,
    field: InputField,
    placeholder: &str,
    changed: impl Fn(String) -> Message + 'static,
    submit: Message,
    unit: Option<String>,
) -> Element<WindowsApp> {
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
