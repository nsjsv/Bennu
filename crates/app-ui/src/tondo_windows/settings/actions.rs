//! 「动作」：动作文件夹里有哪些动作、各自做什么、绑了什么键（点开进编辑页）；从模板新建；读到了哪些
//! Dolphin 服务菜单；用不了的文件和原因。服务菜单是 Dolphin 的文件，这里只列出来。

use std::path::{Path, PathBuf};

use bennu_theme::icons::IconSymbol;
use tondo_ui::{button, Element};

use super::chrome::page;
use crate::actions::editor::ActionTemplate;
use crate::actions::{action_folder, ActionId};
use crate::app::actions::{ActionMessage, EditorMessage};
use crate::app::FileBrowser;
use crate::model::Message;
use crate::shortcuts::ShortcutTarget;
use crate::tondo_windows::app::WindowsApp;
use crate::tondo_windows::page::{described_group, group, label_row, link, trailing_setting, Note};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ActionsPage {
    folder: String,
    /// 每个动作：编号、名字、下面那行（文件名 · 对哪些项 · 步骤 · 键）。
    actions: Vec<(ActionId, String, String)>,
    /// 服务菜单：名字和下面那行。
    service_menus: Vec<(String, String)>,
    /// 用不了的文件：标题、原因，能用文本编辑器打开的给路径。
    problems: Vec<(String, String, Option<PathBuf>)>,
}

impl ActionsPage {
    pub(super) fn of(browser: &FileBrowser) -> Self {
        let library = &browser.action_library;
        let actions = library
            .definitions()
            .iter()
            .map(|definition| {
                let steps = definition
                    .steps
                    .iter()
                    .map(|step| step.label())
                    .collect::<Vec<_>>()
                    .join(" → ");
                let mut details = vec![
                    file_name(&definition.file),
                    definition.types.describe(),
                    steps,
                ];
                details.extend(key_labels(browser, definition.id.clone()));
                (
                    definition.id.clone(),
                    definition.name.clone(),
                    details.join(" · "),
                )
            })
            .collect();
        let mut menus = library.service_menus().to_vec();
        menus.sort_by(|left, right| left.name.cmp(&right.name));
        let service_menus = menus
            .iter()
            .map(|action| {
                let mut details = vec![file_name(&action.file), action.types.describe()];
                details.extend(key_labels(browser, action.id()));
                (action.name.clone(), details.join(" · "))
            })
            .collect();
        let problems = library
            .problems()
            .iter()
            .map(|problem| {
                let name = file_name(&problem.file);
                let title = match problem.line {
                    Some(line) => tr!("%1, line %2", name, line),
                    None => name,
                };
                // 写错的文件不能用表单打开（读不出来），给「打开文件」，用文本编辑器改。
                let openable = problem
                    .file
                    .extension()
                    .is_some_and(|extension| extension == "toml" || extension == "desktop");
                (
                    title,
                    problem.reason.clone(),
                    openable.then(|| problem.file.clone()),
                )
            })
            .collect();
        Self {
            folder: action_folder().display().to_string(),
            actions,
            service_menus,
            problems,
        }
    }

    pub(super) fn view(&self, app: &WindowsApp) -> Element<WindowsApp> {
        let chevron = || app.symbol(IconSymbol::ChevronRight);
        let mut rows = Vec::new();
        if self.actions.is_empty() {
            rows.push(label_row(
                tr!("No actions yet"),
                Some(Note::Hint(tr!("Start from one of the templates below."))),
            ));
        }
        rows.extend(self.actions.iter().map(|(id, name, details)| {
            let id = id.clone();
            link(
                name.clone(),
                Some(Note::Hint(details.clone())),
                chevron(),
                move |app: &mut WindowsApp| {
                    app.send(editor(EditorMessage::Open(id.clone())));
                },
            )
        }));
        let mut groups = vec![
            described_group(
                tr!("Actions"),
                tr!(
                    "An action shows up in the context menu of the items it fits, and can have a shortcut. Each one is a .toml file in %1: edit it here or as text, changes take effect as soon as it is saved.",
                    self.folder
                ),
                rows,
            ),
            group(
                Some(tr!("New Action")),
                ActionTemplate::ALL
                    .into_iter()
                    .map(|template| {
                        link(
                            template.label(),
                            None,
                            chevron(),
                            move |app: &mut WindowsApp| {
                                app.send(editor(EditorMessage::New(template)));
                            },
                        )
                    })
                    .collect(),
            ),
        ];
        if !self.service_menus.is_empty() {
            groups.push(described_group(
                tr!("Dolphin Service Menus"),
                tr!(
                    "Read from kio/servicemenus in the data folders, by the same rules as Dolphin. Ones turned off in Dolphin's settings are left out. They can have shortcuts too."
                ),
                self.service_menus
                    .iter()
                    .map(|(name, details)| {
                        label_row(name.clone(), Some(Note::Hint(details.clone())))
                    })
                    .collect(),
            ));
        }
        if !self.problems.is_empty() {
            let rows = self.problems.iter().map(|(title, reason, file)| {
                let note = Some(Note::Error(reason.clone()));
                match file {
                    Some(file) => {
                        let file = file.clone();
                        trailing_setting(
                            title.clone(),
                            note,
                            button(tr!("Open the File")).on_press(move |app: &mut WindowsApp| {
                                app.send(Message::Action(ActionMessage::FileOpenRequested(
                                    file.clone(),
                                )));
                            }),
                        )
                    }
                    None => label_row(title.clone(), note),
                }
            });
            groups.push(described_group(
                tr!("Not Used"),
                tr!("These files are skipped until they are fixed."),
                rows.collect(),
            ));
        }
        groups.push(group(
            None,
            vec![link(
                tr!("Open the Actions Folder"),
                None,
                app.symbol(IconSymbol::ArrowUpRight),
                |app: &mut WindowsApp| {
                    app.send(Message::Action(ActionMessage::FolderOpenRequested));
                },
            )],
        ));
        page(app, groups)
    }
}

pub(super) fn editor(message: EditorMessage) -> Message {
    Message::Action(ActionMessage::Editor(message))
}

/// 绑了键时是「键 / 键」。
fn key_labels(browser: &FileBrowser, id: ActionId) -> Option<String> {
    let keys = browser
        .keymap()
        .keys(ShortcutTarget::Action(id))
        .iter()
        .map(|key| key.display_label())
        .collect::<Vec<_>>();
    (!keys.is_empty()).then(|| keys.join(" / "))
}

pub(super) fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}
