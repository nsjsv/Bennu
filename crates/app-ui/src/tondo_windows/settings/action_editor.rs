//! 「动作」下的编辑页：名字、对哪些项、步骤、通知、快捷键，最下面一条不随页面滚的保存栏。
//! 表单的规则在 `crate::actions::editor`；这里只把草稿画出来，改动原样交回去。

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use bennu_theme::icons::IconSymbol;
use file_core::{ArchiveExtractionPlacement, EntryNameKind};
use tondo_ui::{
    button, checkbox, column, container, icon_button, paragraph, reorder, reveal, row, space,
    tooltip, wrap, Align, Edges, Element, Tone,
};

use super::actions::{editor, file_name};
use super::chrome::page;
use super::shortcuts::KeyRow;
use super::snapshot::Page;
use crate::actions::editor::{
    ActionEditor, DraftEdit, EditTarget, EditorStatus, NoticeChoice, StepDraft, StepKind,
    StepOption, TypeCategory,
};
use crate::actions::{TemplateItem, TrashScope};
use crate::app::actions::{ActionMessage, EditorMessage};
use crate::app::FileBrowser;
use crate::drag_grip::drag_grip;
use crate::model::{ConvertibleMediaKind, Message};
use crate::shortcuts::ShortcutTarget;
use crate::tondo_windows::app::{InputField, WindowsApp};
use crate::tondo_windows::page::{
    dependent, described_group, entry, group, inset, label_row, link, notice, setting,
    trailing_setting, unfolding, wide_setting, Choices, Note, ROW_INSET,
};

fn edit(edit: DraftEdit) -> Message {
    editor(EditorMessage::Edit(edit))
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EditorPage {
    name: (String, Option<String>),
    file: Option<String>,
    categories: Vec<(TypeCategory, String, bool)>,
    other_types: (String, Note),
    steps_mistake: Option<String>,
    steps: Vec<StepCard>,
    notice: Choices<NoticeChoice>,
    notice_explanation: String,
    /// 自己写的通知：标题、正文和各自下面那句话。
    custom_notice: Option<[(String, Note); 2]>,
    /// 存过才有文件名、才能绑键。
    shortcut: Option<KeyRow>,
    /// 已经有文件时：文件在哪，有没有没存的修改（有就不能复制）。
    saved_file: Option<(PathBuf, bool)>,
    bar: SaveBar,
}

/// 一步：种类，整步的错；这种步骤的值。
#[derive(Clone, Debug, PartialEq)]
struct StepCard {
    kind: Choices<StepKind>,
    mistake: Option<String>,
    value: Option<StepValue>,
}

#[derive(Clone, Debug, PartialEq)]
enum StepValue {
    Choice(String, Choices<StepOption>),
    Text {
        title: String,
        text: String,
        placeholder: &'static str,
        note: Note,
    },
}

/// 保存栏：现在怎么样、要用户选的事、能不能存。
#[derive(Clone, Debug, PartialEq)]
struct SaveBar {
    status: String,
    problem: bool,
    leaving: bool,
    reload: bool,
    save_anyway: bool,
    can_save: bool,
}

impl EditorPage {
    pub(super) fn of(browser: &FileBrowser, editor: &ActionEditor) -> Self {
        let draft = &editor.draft;
        // 预览用主窗口当前标签页的焦点项。
        let focused = browser.tab().selected.as_ref().map(|path| TemplateItem {
            path: path.clone(),
            kind: match browser.entry_acts_as_directory(path) {
                true => EntryNameKind::Directory,
                false => EntryNameKind::File,
            },
        });
        let other = draft.types.other();
        let notice = &draft.notice;
        let custom_notice = (notice.choice() == NoticeChoice::Custom).then(|| {
            let note = |mistake: Option<&str>| match mistake {
                Some(mistake) => Note::Error(mistake.to_owned()),
                None => Note::Hint(tr!(
                    "You can use %1",
                    "{action} {count} {name} {dir} {failed}"
                )),
            };
            [
                (
                    notice.title().text().to_owned(),
                    note(notice.title().mistake()),
                ),
                (
                    notice.body().text().to_owned(),
                    note(notice.body().mistake()),
                ),
            ]
        });
        Self {
            name: (draft.name.clone(), draft.name_mistake()),
            file: editor.file().map(file_name),
            categories: TypeCategory::ALL
                .map(|category| (category, category.label(), draft.types.contains(category)))
                .to_vec(),
            other_types: (
                other.text().to_owned(),
                match other.mistake() {
                    Some(mistake) => Note::Error(mistake.to_owned()),
                    None => Note::Hint(tr!(
                        "MIME types separated by spaces, for example image/png or text/*"
                    )),
                },
            ),
            steps_mistake: draft.steps_mistake(),
            steps: draft
                .steps
                .iter()
                .enumerate()
                .map(|(index, step)| StepCard::of(editor, index, step, focused.as_ref()))
                .collect(),
            notice: Choices::new(NoticeChoice::ALL, |choice| choice.label(), &notice.choice()),
            notice_explanation: match notice.choice() {
                NoticeChoice::Standard => tr!(
                    "Like other tasks: “… finished” only when the window is in the background. A failure always says why."
                ),
                NoticeChoice::Custom => tr!(
                    "Your own title and text, shown even when the window is in front. A failure always says why."
                ),
                NoticeChoice::Silent => {
                    tr!("Nothing pops up, not even on failure; see the task panel.")
                }
            },
            custom_notice,
            shortcut: editor
                .action_id()
                .map(|id| KeyRow::of(browser, ShortcutTarget::Action(id.clone()))),
            saved_file: editor
                .file()
                .map(|path| (path.to_path_buf(), editor.has_unsaved_changes())),
            bar: SaveBar::of(editor),
        }
    }

    pub(super) fn view(&self, app: &WindowsApp) -> Element<WindowsApp> {
        let mut groups = vec![self.name_group(app), self.types_group(app)];
        groups.push(self.steps_group(app));
        groups.push(self.notice_group(app));
        groups.push(group(
            Some(tr!("Shortcut")),
            vec![match &self.shortcut {
                Some(keys) => keys.view(app),
                None => label_row(
                    tr!("Save the action first, then give it a shortcut here."),
                    None,
                ),
            }],
        ));
        if let Some((path, unsaved)) = &self.saved_file {
            groups.push(file_group(app, path, *unsaved));
        }
        column![page(app, groups), self.bar.view()]
            .height(tondo_ui::fill())
            .into()
    }

    fn name_group(&self, app: &WindowsApp) -> Element<WindowsApp> {
        let (name, mistake) = &self.name;
        let input = app
            .input(
                InputField::ActionName,
                name,
                tr!("Shown in the context menu"),
                |name| edit(DraftEdit::Name(name)),
                None,
            )
            .invalid(mistake.is_some());
        let file = match &self.file {
            Some(file) => setting(
                tr!("File"),
                None,
                tondo_ui::text(file.clone()).tone(Tone::Muted),
            ),
            None => label_row(
                tr!("File"),
                Some(Note::Hint(tr!(
                    "Made in the actions folder when you save, named after the action"
                ))),
            ),
        };
        group(
            None,
            vec![
                setting(tr!("Name"), mistake.clone().map(Note::Error), input),
                file,
            ],
        )
    }

    fn types_group(&self, app: &WindowsApp) -> Element<WindowsApp> {
        let categories = wrap(
            self.categories
                .iter()
                .map(|(category, label, chosen)| {
                    let category = *category;
                    checkbox(label.clone(), *chosen)
                        .on_toggle(move |app: &mut WindowsApp, chosen| {
                            app.send(edit(DraftEdit::Category(category, chosen)));
                        })
                        .into()
                })
                .collect(),
        )
        .gap(18.0)
        .line_gap(10.0);
        let (text, note) = &self.other_types;
        let input = app
            .input(
                InputField::ActionOtherTypes,
                text,
                "image/png".to_owned(),
                |text| edit(DraftEdit::OtherTypes(text)),
                None,
            )
            .invalid(matches!(note, Note::Error(_)));
        described_group(
            tr!("Shown For"),
            tr!(
                "Choose nothing to show it for all files and folders. With several items selected, each one has to fit."
            ),
            vec![
                inset(
                    container(categories).padding(Edges {
                        top: 6.0,
                        bottom: 6.0,
                        ..Edges::ZERO
                    }),
                ),
                setting(tr!("Other Types"), Some(note.clone()), input),
            ],
        )
    }

    /// 一步一项；最后是「添加一步」。
    fn steps_group(&self, app: &WindowsApp) -> Element<WindowsApp> {
        let mut rows: Vec<Element<WindowsApp>> = self
            .steps_mistake
            .clone()
            .map(|mistake| notice(Note::Error(mistake)))
            .into_iter()
            .collect();
        // 按住一步拖着换顺序：先在自己手里挪好，松手的那一帧就是新顺序，不等主窗口交回来。
        let steps = self
            .steps
            .iter()
            .enumerate()
            .map(|(index, step)| step.view(app, index))
            .collect();
        rows.push(
            reorder(steps)
                .gap(5.0)
                .divided(ROW_INSET)
                .on_move(|app: &mut WindowsApp, from, to| {
                    app.adjust(|page| {
                        if let Page::ActionEditor(page) = page {
                            let moved = page.steps.remove(from);
                            page.steps.insert(to, moved);
                        }
                    });
                    app.typing_moved(InputField::StepText(from), InputField::StepText(to));
                    app.send(edit(DraftEdit::StepMoved { from, to }));
                })
                .into(),
        );
        rows.push(link(
            tr!("Add a Step"),
            None,
            app.symbol(IconSymbol::Plus),
            |app: &mut WindowsApp| app.send(edit(DraftEdit::StepAdded)),
        ));
        described_group(
            tr!("Steps"),
            tr!("They run from top to bottom; each step works on what the step before made."),
            rows,
        )
    }

    /// 选了自己写通知，下面展开标题、正文两行。
    fn notice_group(&self, app: &WindowsApp) -> Element<WindowsApp> {
        let custom = self
            .custom_notice
            .as_ref()
            .map(|[(title, title_note), (body, body_note)]| {
                let title_input = app
                    .input(
                        InputField::NoticeTitle,
                        title,
                        "{action}".to_owned(),
                        |text| edit(DraftEdit::NoticeTitle(text)),
                        None,
                    )
                    .invalid(matches!(title_note, Note::Error(_)));
                let body_input = app
                    .input(
                        InputField::NoticeBody,
                        body,
                        "{count} → {dir}".to_owned(),
                        |text| edit(DraftEdit::NoticeBody(text)),
                        None,
                    )
                    .invalid(matches!(body_note, Note::Error(_)));
                column![
                    dependent(setting(tr!("Title"), Some(title_note.clone()), title_input)),
                    dependent(setting(
                        tr!("Body Text"),
                        Some(body_note.clone()),
                        body_input,
                    )),
                ]
                .gap(2.0)
                .width(tondo_ui::fill())
                .into()
            });
        let choice = setting(
            tr!("When It Finishes"),
            Some(Note::Hint(self.notice_explanation.clone())),
            self.notice
                .dropdown(|choice| edit(DraftEdit::Notice(choice))),
        );
        group(Some(tr!("Notification")), vec![unfolding(choice, custom)])
    }
}

/// 已经有文件时：复制、打开文件、移到回收站。
fn file_group(app: &WindowsApp, path: &Path, unsaved: bool) -> Element<WindowsApp> {
    let duplicate = match unsaved {
        true => label_row(
            tr!("Duplicate This Action"),
            Some(Note::Hint(tr!("Save or discard the changes first."))),
        ),
        false => link(
            tr!("Duplicate This Action"),
            None,
            app.symbol(IconSymbol::Copy),
            |app: &mut WindowsApp| app.send(editor(EditorMessage::Duplicate)),
        ),
    };
    let file = path.to_path_buf();
    group(
        None,
        vec![
            duplicate,
            link(
                tr!("Open the File"),
                Some(Note::Hint(tr!(
                    "Edit it as text in your default editor; changes are picked up as soon as it is saved."
                ))),
                app.symbol(IconSymbol::ArrowUpRight),
                move |app: &mut WindowsApp| {
                    app.send(Message::Action(ActionMessage::FileOpenRequested(file.clone())));
                },
            ),
            link(
                tr!("Move to Trash"),
                Some(Note::Hint(tr!("Ctrl+Z in the main window brings it back."))),
                app.symbol(IconSymbol::Trash),
                |app: &mut WindowsApp| app.send(editor(EditorMessage::Delete)),
            ),
        ],
    )
}

impl StepCard {
    fn of(
        editor: &ActionEditor,
        index: usize,
        step: &StepDraft,
        focused: Option<&TemplateItem>,
    ) -> Self {
        Self {
            kind: Choices::new(StepKind::ALL, |kind| kind.label(), &step.kind()),
            // 输入框自己的错写在框下面；这里只写「移到回收站要在最后」这种整步的错。
            mistake: step
                .text_field_mistake()
                .is_none()
                .then(|| editor.draft.step_mistake(index))
                .flatten(),
            value: StepValue::of(editor, step, focused),
        }
    }

    /// 第一行是「第几步」、种类、删除和拖的把手；下面是这种步骤的值。整步按住（不在控件上）就能拖。
    fn view(&self, app: &WindowsApp, index: usize) -> Element<WindowsApp> {
        let remove =
            icon_button(app.symbol(IconSymbol::Trash)).on_press(move |app: &mut WindowsApp| {
                app.send(edit(DraftEdit::StepRemoved(index)));
            });
        // 把手放最右边：放左边的话「第几步」要往右让，和下面这一步的值对不齐。
        let controls = row![
            container(
                self.kind
                    .dropdown(move |kind| edit(DraftEdit::StepKind(index, kind)))
            )
            .width(200.0),
            tooltip(remove, tr!("Remove This Step")),
            drag_grip(app.symbol(IconSymbol::GripVertical), 14.0),
        ]
        .gap(4.0)
        .align(Align::Center);
        let mut parts = vec![trailing_setting(
            tr!("Step %1", index + 1),
            self.mistake.clone().map(Note::Error),
            controls,
        )];
        match &self.value {
            Some(StepValue::Choice(title, choices)) => parts.push(setting(
                title.clone(),
                None,
                choices.dropdown(move |option| edit(DraftEdit::StepOption(index, option))),
            )),
            Some(StepValue::Text {
                title,
                text,
                placeholder,
                note,
            }) => parts.push(wide_setting(
                title.clone(),
                Some(note.clone()),
                app.input(
                    InputField::StepText(index),
                    text,
                    (*placeholder).to_owned(),
                    move |text| edit(DraftEdit::StepText(index, text)),
                    None,
                )
                .invalid(matches!(note, Note::Error(_))),
            )),
            None => {}
        }
        entry(parts)
    }
}

impl StepValue {
    /// 这种步骤的值：下拉框，或者文件夹、命令的输入框。复制路径没有值。
    fn of(editor: &ActionEditor, step: &StepDraft, focused: Option<&TemplateItem>) -> Option<Self> {
        let choice = |title: String,
                      values: Vec<StepOption>,
                      label: fn(&StepOption) -> String,
                      chosen: StepOption| {
            Some(StepValue::Choice(
                title,
                Choices::new(values, label, &chosen),
            ))
        };
        match step {
            StepDraft::Convert(format) => choice(
                tr!("Format"),
                crate::actions::CONVERT_FORMATS
                    .iter()
                    .map(|format| StepOption::Format(*format))
                    .collect(),
                option_label,
                StepOption::Format(*format),
            ),
            StepDraft::Compress(format) => choice(
                tr!("Format"),
                crate::actions::COMPRESS_FORMATS
                    .map(StepOption::Archive)
                    .to_vec(),
                option_label,
                StepOption::Archive(*format),
            ),
            StepDraft::Extract(placement) => choice(
                tr!("Where"),
                vec![
                    StepOption::Placement(ArchiveExtractionPlacement::Smart),
                    StepOption::Placement(ArchiveExtractionPlacement::ArchiveFolder),
                ],
                option_label,
                StepOption::Placement(*placement),
            ),
            StepDraft::Trash(scope) => choice(
                tr!("What"),
                vec![
                    StepOption::Scope(TrashScope::Current),
                    StepOption::Scope(TrashScope::Selected),
                ],
                option_label,
                StepOption::Scope(*scope),
            ),
            StepDraft::CopyTo(folder) | StepDraft::MoveTo(folder) => {
                let preview = folder.value().zip(focused).map(|(template, item)| {
                    tr!(
                        "For %1: %2",
                        file_name(&item.path),
                        template.resolve(item, &editor.run_values).display()
                    )
                });
                Some(StepValue::Text {
                    title: tr!("Folder"),
                    text: folder.text().to_owned(),
                    placeholder: "{dir}/…",
                    note: field_note(
                        folder.mistake(),
                        preview,
                        "{dir} {name} {stem} {ext} {date}",
                    ),
                })
            }
            StepDraft::Run(command) => {
                let preview = command.value().zip(focused).map(|(template, item)| {
                    match template.invocations(std::slice::from_ref(item), &editor.run_values) {
                        Ok(invocations) => Ok(tr!(
                            "For %1: %2",
                            file_name(&item.path),
                            invocations
                                .first()
                                .map(|words| shell_line(words))
                                .unwrap_or_default()
                        )),
                        Err(refused) => Err(refused.reason()),
                    }
                });
                let (preview, refused) = match preview {
                    Some(Ok(line)) => (Some(line), None),
                    Some(Err(reason)) => (None, Some(reason)),
                    None => (None, None),
                };
                let mistake = command.mistake().map(str::to_owned).or(refused);
                Some(StepValue::Text {
                    title: tr!("Command"),
                    text: command.text().to_owned(),
                    placeholder: "ffmpeg -i {file} …",
                    note: field_note(
                        mistake.as_deref(),
                        preview,
                        "{file} {files} {name} {stem} {ext} {dir} {date}",
                    ),
                })
            }
            StepDraft::CopyPaths => None,
        }
    }
}

/// 下拉框里一项的名字。格式名后面写上它能转哪类文件：`m4a（视频、音频）`。
fn option_label(option: &StepOption) -> String {
    match option {
        StepOption::Format(format) => {
            let sources = [
                (ConvertibleMediaKind::Image, tr!("Images")),
                (ConvertibleMediaKind::Video, tr!("Video")),
                (ConvertibleMediaKind::Audio, tr!("Audio")),
            ]
            .into_iter()
            .filter(|(kind, _)| format.target_for(*kind).is_some())
            .map(|(_, label)| label)
            .reduce(|joined, label| tr!("%1, %2", joined, label))
            .unwrap_or_default();
            tr!("%1 (%2)", format.name(), sources)
        }
        StepOption::Archive(format) => format.extension().to_owned(),
        StepOption::Placement(ArchiveExtractionPlacement::Smart) => tr!("Smart Extract Here"),
        StepOption::Placement(ArchiveExtractionPlacement::ArchiveFolder) => {
            tr!("Extract to Archive Folder")
        }
        StepOption::Scope(TrashScope::Current) => tr!("Last step's output"),
        StepOption::Scope(TrashScope::Selected) => tr!("Starting selection"),
    }
}

/// 输入框下面一行：有错时是错；没错时是展开后的样子（有焦点项时）和能用的变量。
fn field_note(mistake: Option<&str>, preview: Option<String>, variables: &str) -> Note {
    if let Some(mistake) = mistake {
        return Note::Error(mistake.to_owned());
    }
    let variables = tr!("You can use %1", variables);
    Note::Hint(match preview {
        Some(preview) => format!("{preview}\n{variables}"),
        None => variables,
    })
}

/// 预览里的一行命令：按 shell 的写法给需要的参数加上单引号。只为显示，执行时不经过 shell。
fn shell_line(words: &[OsString]) -> String {
    words
        .iter()
        .map(|word| {
            let word = word.to_string_lossy();
            let plain = !word.is_empty()
                && word.chars().all(|character| {
                    character.is_alphanumeric() || "-_./=:,+@%~".contains(character)
                });
            if plain {
                word.into_owned()
            } else {
                format!("'{}'", word.replace('\'', "'\\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl SaveBar {
    fn of(editor: &ActionEditor) -> Self {
        let mut bar = Self {
            status: String::new(),
            problem: false,
            leaving: editor.leaving.is_some(),
            reload: false,
            save_anyway: false,
            can_save: editor.can_save(),
        };
        if bar.leaving {
            bar.status = tr!("The changes are not saved. Discard them?");
            return bar;
        }
        bar.status = match &editor.status {
            EditorStatus::Changed { found } => {
                bar.reload = found.is_some();
                bar.save_anyway = true;
                bar.problem = true;
                match found {
                    Some(_) => tr!("The file was changed somewhere else, so it was not saved."),
                    None => tr!("The file was deleted somewhere else, so it was not saved."),
                }
            }
            EditorStatus::Failed(reason) => {
                bar.problem = true;
                tr!("Could not save: %1", reason)
            }
            EditorStatus::Saving { .. } => tr!("Saving…"),
            EditorStatus::Saved => tr!("Saved. It takes effect right away."),
            EditorStatus::Editing if !editor.draft.is_complete() => {
                tr!("Fix the marked fields to save.")
            }
            EditorStatus::Editing
                if editor.has_unsaved_changes() || matches!(editor.target, EditTarget::New) =>
            {
                tr!("Not saved yet.")
            }
            EditorStatus::Editing => String::new(),
        };
        bar
    }

    /// 页面最下面的一条，不随页面滚动：现在的状态、要用户选的事，和「保存」。
    fn view(&self) -> Element<WindowsApp> {
        let tone = match self.problem {
            true => Tone::Danger,
            false => Tone::Muted,
        };
        let status = paragraph(self.status.clone())
            .tone(tone)
            .width(tondo_ui::fill());
        let send =
            |message: EditorMessage| move |app: &mut WindowsApp| app.send(editor(message.clone()));
        // 要用户选的几个按钮从「保存」左边撑出来，选完收回去。
        let asked = |asked: bool, answer: tondo_ui::Button<WindowsApp>, message| {
            let answer = asked.then(|| answer.on_press(send(message)).into());
            reveal(answer).gap(10.0)
        };
        let keep = button(tr!("Keep Editing")).plain();
        let discard = button(tr!("Discard Changes")).danger();
        let (reload, save_anyway) = (button(tr!("Reload")), button(tr!("Save Anyway")));
        let mut save = button(tr!("Save")).primary();
        if self.can_save {
            save = save.on_press(send(EditorMessage::Save));
        }
        let line = row![
            status,
            asked(self.leaving, keep, EditorMessage::LeaveCanceled),
            asked(self.leaving, discard, EditorMessage::LeaveConfirmed),
            asked(self.reload, reload, EditorMessage::Reload),
            asked(self.save_anyway, save_anyway, EditorMessage::SaveAnyway),
            space(10, 0),
            save,
        ];
        container(line.align(Align::Center))
            .padding(Edges {
                left: crate::tondo_windows::page::SHEET_INSET,
                right: crate::tondo_windows::page::SHEET_INSET,
                top: 12.0,
                bottom: 14.0,
            })
            .background(Tone::Sheet)
            .width(tondo_ui::fill())
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preview_quotes_only_what_needs_it() {
        let words = ["ffmpeg", "-i", "/home/me/会议 1.mp4", "it's", ""].map(OsString::from);
        assert_eq!(
            shell_line(&words),
            "ffmpeg -i '/home/me/会议 1.mp4' 'it'\\''s' ''"
        );
    }
}
