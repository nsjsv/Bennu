//! 快捷设置那一行：内置的三个和用户存的预设并排，放不下换行；下面一行管选中的预设
//! （改名、覆盖、删除，删错了能撤销）。

use tondo_ui::{
    button, chip, gathering, row, space, text, text_input, wrap, Align, Element, TextSize, Tone,
};

use super::convert::{dispatching, edit, muted};
use super::dialogs::error;
use super::MainShell;
use crate::model::{
    ConvertEdit, ConvertScene, ConvertState, Message, PresetEdit, PresetNameProblem, PresetNaming,
    PresetPanel, CONVERT_SCENES,
};

const CHIP_GAP: f32 = 6.0;

pub(super) fn quick_settings(state: &ConvertState) -> Element<MainShell> {
    let mut lines = vec![chips(state)];
    lines.extend(panel(state));
    gathering(lines).gap(CHIP_GAP).into()
}

fn preset_edit(change: PresetEdit) -> Message {
    edit(ConvertEdit::Preset(change))
}

/// 快捷设置可能一个都没选上（自己改过选项），所以是一排能点的小块，不是分段。场景和预设要按编码器
/// 挑格式，探测完之前点不了。
fn chips(state: &ConvertState) -> Element<MainShell> {
    let ready = state.probed_encoders().is_some();
    let active = state.active_scene();
    let scenes = CONVERT_SCENES.into_iter().map(|scene| {
        let mut choice = chip(scene_label(scene), active == Some(scene));
        if ready {
            choice = choice.on_select(dispatching(edit(ConvertEdit::Scene(scene))));
        }
        Element::from(choice).key(("场景", scene_label(scene)))
    });
    let saved = state.presets.iter().enumerate().map(|(index, preset)| {
        let mut choice = chip(preset.name.clone(), state.matches_preset(index));
        if ready {
            choice = choice.on_select(dispatching(preset_edit(PresetEdit::Apply(index))));
        }
        Element::from(choice).key(("预设", preset.name.clone()))
    });
    let mut save = button(tr!("Save as preset")).plain();
    if ready {
        save = save.on_press(dispatching(preset_edit(PresetEdit::NameRequested(
            PresetNaming::New,
        ))));
    }
    let all = scenes
        .chain(saved)
        .chain([Element::from(save).key("存为预设")])
        .collect();
    wrap(all).gap(CHIP_GAP).line_gap(CHIP_GAP).into()
}

fn scene_label(scene: ConvertScene) -> String {
    match scene {
        ConvertScene::MostCompatible => tr!("Most compatible"),
        ConvertScene::ForWeb => tr!("For the web"),
        ConvertScene::Smallest => tr!("Smallest size"),
    }
}

fn panel(state: &ConvertState) -> Option<Element<MainShell>> {
    let action = |label: String, change: PresetEdit| -> Element<MainShell> {
        button(label)
            .plain()
            .on_press(dispatching(preset_edit(change)))
            .into()
    };
    Some(match &state.preset_panel {
        PresetPanel::Idle => return None,
        &PresetPanel::Chosen(index) => {
            let mut overwrite = button(tr!("Overwrite with current settings")).plain();
            if !state.matches_preset(index) {
                overwrite =
                    overwrite.on_press(dispatching(preset_edit(PresetEdit::Overwrite(index))));
            }
            let name = text(state.presets[index].name.as_str())
                .size(TextSize::Caption)
                .tone(Tone::Muted);
            let line = row![
                name,
                space(tondo_ui::fill(), 0),
                action(
                    tr!("Rename"),
                    PresetEdit::NameRequested(PresetNaming::Rename(index))
                ),
                overwrite,
                action(tr!("Delete"), PresetEdit::Delete(index)),
            ]
            .gap(CHIP_GAP)
            .align(Align::Center);
            Element::from(line).key("选中的预设")
        }
        PresetPanel::Naming { naming, name } => {
            let problem = state.preset_name_problem(*naming, name);
            let typed = text_input(name)
                .placeholder(tr!("Preset name"))
                .autofocus()
                .on_change(|shell: &mut MainShell, typed| {
                    shell.dispatch(preset_edit(PresetEdit::NameTyped(typed)));
                })
                .on_submit(dispatching(preset_edit(PresetEdit::NameConfirmed)))
                .on_cancel(dispatching(preset_edit(PresetEdit::NamingCanceled)))
                .width(tondo_ui::fill());
            let mut save = button(tr!("Save")).primary();
            if problem.is_none() {
                save = save.on_press(dispatching(preset_edit(PresetEdit::NameConfirmed)));
            }
            let line = row![
                typed,
                action(tr!("Cancel"), PresetEdit::NamingCanceled),
                save
            ]
            .gap(CHIP_GAP)
            .align(Align::Center);
            let mut lines = vec![Element::from(line)];
            if problem == Some(PresetNameProblem::Taken) {
                lines.push(error(tr!("A preset with this name already exists.")));
            }
            Element::from(gathering(lines).gap(CHIP_GAP)).key("起名")
        }
        PresetPanel::Deleted { preset, .. } => {
            let line = row![
                muted(tr!("Deleted “%1”", preset.name)),
                space(tondo_ui::fill(), 0),
                action(tr!("Undo"), PresetEdit::UndoDelete),
            ]
            .gap(CHIP_GAP)
            .align(Align::Center);
            Element::from(line).key("删掉的预设")
        }
    })
}
