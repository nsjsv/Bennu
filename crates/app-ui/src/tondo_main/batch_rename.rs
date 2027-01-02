//! 批量重命名：上面一列规则（拖着换先后，勾掉的不算，点一条在下面改它），下面预览每一项改成什么（变了的那段
//! 亮着，有问题的写原因；拖着换顺序，点新名字只改这一项）。框按内容高，窗口矮时只有预览变矮，按钮一直在。

use std::fmt;

use bennu_theme::icons::IconSymbol;
use tondo::FontWeight;
use tondo_ui::{
    button, checkbox, chip, column, container, details, fill, gathering, icon, icon_button, item,
    menu_button, menu_item, reorder, rich_text, row, select, space, span, text, text_area,
    text_input, tooltip, wrap, Align, Column, Corner, Edges, Element, Icon, Length, MenuItem,
    Select, TextInput, TextSize, Tone,
};

use super::dialogs::{actions, error, hint};
use super::MainShell;
use crate::batch_rename_labels::{diff_name_display, rule_summary, PREVIEW_NAME_MAX_CHARS};
use crate::drag_grip::drag_grip;
use crate::formatting::format_middle_ellipsized_text;
use crate::model::{
    BatchRenameCaseRule, BatchRenameExtensionMode, BatchRenameInsertMode, BatchRenameInsertRule,
    BatchRenameMessage, BatchRenamePreviewStatus, BatchRenameRandomMode, BatchRenameRemoveClass,
    BatchRenameRemoveMode, BatchRenameRemoveRule, BatchRenameReplaceRule, BatchRenameReplaceScope,
    BatchRenameRule, BatchRenameRuleKind, BatchRenameRuleParams, BatchRenameSequenceRule,
    BatchRenameSliceMode, BatchRenameSliceRule, BatchRenameSortMode, BatchRenameState,
    BatchRenameTemplateToken, Message, ShownBatchRename,
};

pub(super) const WIDTH: f32 = 720.0;
/// 规则一行、预览一行多高，预览各列、排序下拉框多宽（逻辑像素）。两列名字分框里多出来的宽。
const RULE_HEIGHT: f32 = 36.0;
const PREVIEW_ROW_HEIGHT: f32 = 34.0;
const INDEX_WIDTH: f32 = 44.0;
const NAME_WIDTH: f32 = 240.0;
const STATUS_WIDTH: f32 = 120.0;
const SORT_WIDTH: f32 = 200.0;
const MENU_ICON: f32 = 14.0;
const CHARACTER_CLASSES: [BatchRenameRemoveClass; 7] = [
    BatchRenameRemoveClass::Lowercase,
    BatchRenameRemoveClass::Uppercase,
    BatchRenameRemoveClass::Digits,
    BatchRenameRemoveClass::Symbols,
    BatchRenameRemoveClass::Brackets,
    BatchRenameRemoveClass::Whitespace,
    BatchRenameRemoveClass::Hanzi,
];

pub(super) fn batch_rename(shell: &MainShell, state: &BatchRenameState) -> Element<MainShell> {
    let mut asked = vec![
        Element::from(
            column![
                text(tr!("Batch Rename")).size(TextSize::Title),
                text(tr!("%1 items", state.draft.count()))
                    .size(TextSize::Caption)
                    .tone(Tone::Muted),
            ]
            .gap(4.0),
        ),
        rules(shell, state),
    ];
    asked.extend(
        state
            .selected_rule()
            .map(|rule| rule_editor(rule, state.rule_trouble(rule.id)).key("规则")),
    );
    let mut apply = button(tr!("Apply")).primary();
    if state.can_apply() {
        apply = apply.on_press(|shell: &mut MainShell| {
            shell.dispatch(send(BatchRenameMessage::Apply));
        });
    }
    let cancel = button(tr!("Cancel"))
        .plain()
        .on_press(|shell: &mut MainShell| shell.dispatch(send(BatchRenameMessage::Cancel)));
    column![
        gathering(asked).gap(16.0),
        preview(state),
        space(0, 4),
        actions(vec![cancel.into(), apply.into()]),
    ]
    .gap(16.0)
    .into()
}

fn rules(shell: &MainShell, state: &BatchRenameState) -> Element<MainShell> {
    let add = menu_button(
        menu_face(
            Some(shell.pictures.symbol(IconSymbol::Plus)),
            tr!("Add rule"),
        ),
        |_: &MainShell| {
            BatchRenameRuleKind::ALL
                .into_iter()
                .map(|kind| {
                    menu_item(kind.label()).on_press(move |shell: &mut MainShell| {
                        shell.dispatch(send(BatchRenameMessage::AddRuleSelected(kind)));
                    })
                })
                .collect()
        },
    );
    let list: Element<MainShell> = match state.draft.rules.is_empty() {
        true => hint(tr!("No rules yet. Add a rule to rename files.")),
        false => reorder(
            state
                .draft
                .rules
                .iter()
                .map(|rule| rule_row(shell, state, rule))
                .collect(),
        )
        .gap(2.0)
        .on_move(|shell: &mut MainShell, from, to| {
            shell.dispatch(send(BatchRenameMessage::RuleReordered(from, to)));
        })
        .into(),
    };
    column![
        row![heading(tr!("Rules")), space(fill(), 0), add].align(Align::Center),
        list,
    ]
    .gap(8.0)
    .into()
}

/// 规则一行：拖的把手、算不算它、概要（点了在下面改它）、删掉。点开的那条垫一层强调色的淡底，勾掉的淡下去，写错了的
/// 标红。
fn rule_row(
    shell: &MainShell,
    state: &BatchRenameState,
    rule: &BatchRenameRule,
) -> Element<MainShell> {
    let id = rule.id;
    let selected = state.selected_rule == Some(id);
    let tone = match (rule.enabled, state.rule_trouble(id), selected) {
        (false, _, _) => Tone::Faint,
        (true, Some(_), _) => Tone::Danger,
        (true, None, true) => Tone::OnAccentSoft,
        (true, None, false) => Tone::Text,
    };
    let line = row![
        drag_grip(shell.pictures.symbol(IconSymbol::GripVertical), 16.0),
        container(checkbox(String::new(), rule.enabled).on_toggle(
            move |shell: &mut MainShell, _| {
                shell.dispatch(send(BatchRenameMessage::RuleEnabledToggled(id)));
            }
        ))
        .named(rule_summary(rule)),
        item(
            container(text(rule_summary(rule)).tone(tone))
                .padding(Edges {
                    top: 4.0,
                    bottom: 4.0,
                    left: 6.0,
                    right: 6.0,
                })
                .width(fill()),
        )
        .on_press(move |shell: &mut MainShell| {
            shell.dispatch(send(BatchRenameMessage::RuleSelected(id)));
        }),
        tooltip(
            icon_button(shell.pictures.symbol(IconSymbol::Close)).on_press(
                move |shell: &mut MainShell| {
                    shell.dispatch(send(BatchRenameMessage::RuleRemoved(id)));
                }
            ),
            tr!("Remove This Rule"),
        ),
    ]
    .gap(8.0)
    .align(Align::Center);
    let line = match selected {
        true => container(line)
            .background(Tone::AccentSoft)
            .corner(Corner::Control),
        false => container(line),
    };
    line.padding(Edges {
        left: 8.0,
        right: 2.0,
        ..Edges::ZERO
    })
    .align_y(Align::Center)
    .height(RULE_HEIGHT)
    .width(fill())
    .into()
}

/// 点开的那条规则的各项，写错了的在下面说错在哪儿。
fn rule_editor(rule: &BatchRenameRule, trouble: Option<&str>) -> Element<MainShell> {
    let id = rule.id;
    let mut fields = match &rule.params {
        BatchRenameRuleParams::Template(params) => vec![row![
            first_field(id, tr!("New name"), &params.template, move |value| {
                BatchRenameMessage::TemplateChanged(id, value)
            }),
            tokens(id),
        ]
        .gap(8.0)
        .align(Align::End)
        .into()],
        BatchRenameRuleParams::Replace(params) => replace_fields(id, params),
        BatchRenameRuleParams::Insert(params) => insert_fields(id, params),
        BatchRenameRuleParams::Slice(params) => slice_fields(id, params),
        BatchRenameRuleParams::Remove(params) => remove_fields(id, params),
        BatchRenameRuleParams::Case(params) => {
            vec![
                choose(BatchRenameCaseRule::options(), *params, move |value| {
                    BatchRenameMessage::CaseSelected(id, value)
                })
                .into(),
            ]
        }
        BatchRenameRuleParams::Sequence(params) => sequence_fields(id, params),
        BatchRenameRuleParams::Random(params) => vec![
            row![
                choose(
                    BatchRenameRandomMode::options(),
                    params.mode,
                    move |value| { BatchRenameMessage::RandomModeSelected(id, value) }
                ),
                field(tr!("Length"), &params.length_input, move |value| {
                    BatchRenameMessage::RandomLengthChanged(id, value)
                }),
            ]
            .gap(8.0)
            .align(Align::End)
            .into(),
            field(tr!("Alphabet"), &params.alphabet, move |value| {
                BatchRenameMessage::RandomAlphabetChanged(id, value)
            }),
        ],
        BatchRenameRuleParams::Extension(params) => {
            let mode = choose(
                BatchRenameExtensionMode::options(),
                params.mode,
                move |value| BatchRenameMessage::ExtensionModeSelected(id, value),
            );
            match params.mode {
                BatchRenameExtensionMode::Replace => vec![row![
                    mode,
                    first_field(
                        id,
                        tr!("New extension"),
                        &params.replacement,
                        move |value| { BatchRenameMessage::ExtensionReplacementChanged(id, value) }
                    ),
                ]
                .gap(8.0)
                .align(Align::End)
                .into()],
                BatchRenameExtensionMode::Preserve
                | BatchRenameExtensionMode::Remove
                | BatchRenameExtensionMode::Lowercase
                | BatchRenameExtensionMode::Uppercase => vec![mode.into()],
            }
        }
        BatchRenameRuleParams::Regex(params) => vec![row![
            first_field(id, tr!("Pattern"), &params.pattern, move |value| {
                BatchRenameMessage::RegexPatternChanged(id, value)
            }),
            field(tr!("Replacement"), &params.replacement, move |value| {
                BatchRenameMessage::RegexReplacementChanged(id, value)
            }),
        ]
        .gap(8.0)
        .into()],
        // 一行一个名字，照预览的顺序给。
        BatchRenameRuleParams::List(params) => {
            let names = text_area(params.names.as_str())
                .rows(4)
                .autofocus()
                .on_change(move |shell: &mut MainShell, names| {
                    shell.dispatch(send(BatchRenameMessage::ListNamesChanged(id, names)));
                });
            vec![labeled(tr!("Names"), Element::from(names).key(id))]
        }
    };
    fields.extend(trouble.map(|words| error(words.to_owned())));
    let kind = rule.params.kind().label();
    // 下拉框自己没有写名字，读屏软件念这条规则是哪一种。
    column![
        heading(kind.clone()),
        container(gathering(fields).gap(10.0)).named(kind),
    ]
    .gap(8.0)
    .into()
}

fn replace_fields(id: u64, params: &BatchRenameReplaceRule) -> Vec<Element<MainShell>> {
    let mut fields = vec![
        choose(
            BatchRenameReplaceScope::options(),
            params.scope,
            move |value| BatchRenameMessage::ReplaceScopeSelected(id, value),
        )
        .into(),
        row![
            first_field(id, tr!("Find"), &params.find, move |value| {
                BatchRenameMessage::ReplaceFindChanged(id, value)
            }),
            field(tr!("With"), &params.replacement, move |value| {
                BatchRenameMessage::ReplaceWithChanged(id, value)
            }),
        ]
        .gap(8.0)
        .into(),
    ];
    if params.scope == BatchRenameReplaceScope::Range {
        fields.push(
            row![
                field(
                    tr!("Range start"),
                    &params.range_start_input,
                    move |value| { BatchRenameMessage::ReplaceRangeStartChanged(id, value) }
                ),
                field(
                    tr!("Range length"),
                    &params.range_length_input,
                    move |value| { BatchRenameMessage::ReplaceRangeLengthChanged(id, value) }
                ),
            ]
            .gap(8.0)
            .into(),
        );
    }
    fields.push(toggle(tr!("Ignore case"), params.ignore_case, move |on| {
        BatchRenameMessage::ReplaceIgnoreCaseToggled(id, on)
    }));
    fields
}

fn insert_fields(id: u64, params: &BatchRenameInsertRule) -> Vec<Element<MainShell>> {
    let mut line = vec![first_field(id, tr!("Text"), &params.text, move |value| {
        BatchRenameMessage::InsertTextChanged(id, value)
    })];
    match params.mode {
        BatchRenameInsertMode::Position => {
            line.push(field(
                tr!("Position"),
                &params.position_input,
                move |value| BatchRenameMessage::InsertPositionChanged(id, value),
            ));
        }
        BatchRenameInsertMode::AfterAnchor => {
            line.push(field(tr!("After text"), &params.anchor, move |value| {
                BatchRenameMessage::InsertAnchorChanged(id, value)
            }));
        }
        BatchRenameInsertMode::Before | BatchRenameInsertMode::After => {}
    }
    let mut fields = vec![
        choose(
            BatchRenameInsertMode::options(),
            params.mode,
            move |value| BatchRenameMessage::InsertModeSelected(id, value),
        )
        .into(),
        row(line).gap(8.0).into(),
    ];
    // 插在最前面时扩展名碍不着。
    if params.mode != BatchRenameInsertMode::Before {
        fields.push(toggle(
            tr!("Ignore extension"),
            params.ignore_extension,
            move |on| BatchRenameMessage::InsertIgnoreExtensionToggled(id, on),
        ));
    }
    fields
}

fn slice_fields(id: u64, params: &BatchRenameSliceRule) -> Vec<Element<MainShell>> {
    let from = match params.mode {
        BatchRenameSliceMode::Position => {
            first_field(id, tr!("Start"), &params.start_input, move |value| {
                BatchRenameMessage::SliceStartChanged(id, value)
            })
        }
        BatchRenameSliceMode::AfterAnchor => {
            first_field(id, tr!("After text"), &params.anchor, move |value| {
                BatchRenameMessage::SliceAnchorChanged(id, value)
            })
        }
    };
    vec![
        choose(BatchRenameSliceMode::options(), params.mode, move |value| {
            BatchRenameMessage::SliceModeSelected(id, value)
        })
        .into(),
        row![
            from,
            field(tr!("Length"), &params.length_input, move |value| {
                BatchRenameMessage::SliceLengthChanged(id, value)
            }),
        ]
        .gap(8.0)
        .into(),
    ]
}

fn remove_fields(id: u64, params: &BatchRenameRemoveRule) -> Vec<Element<MainShell>> {
    let mode = choose(
        BatchRenameRemoveMode::options(),
        params.mode,
        move |value| BatchRenameMessage::RemoveModeSelected(id, value),
    )
    .into();
    match params.mode {
        BatchRenameRemoveMode::TextAndRange => vec![
            mode,
            first_field(id, tr!("Text"), &params.text, move |value| {
                BatchRenameMessage::RemoveTextChanged(id, value)
            }),
            row![
                field(tr!("Start"), &params.start_input, move |value| {
                    BatchRenameMessage::RemoveStartChanged(id, value)
                }),
                field(tr!("Length"), &params.length_input, move |value| {
                    BatchRenameMessage::RemoveLengthChanged(id, value)
                }),
            ]
            .gap(8.0)
            .into(),
        ],
        BatchRenameRemoveMode::CharacterClasses => vec![
            mode,
            wrap(
                CHARACTER_CLASSES
                    .into_iter()
                    .map(|class| {
                        chip(class.to_string(), params.classes.contains(&class))
                            .on_toggle(move |shell: &mut MainShell, on| {
                                shell.dispatch(send(BatchRenameMessage::RemoveClassToggled(
                                    id, class, on,
                                )));
                            })
                            .into()
                    })
                    .collect(),
            )
            .gap(6.0)
            .into(),
        ],
    }
}

fn sequence_fields(id: u64, params: &BatchRenameSequenceRule) -> Vec<Element<MainShell>> {
    vec![
        row![
            first_field(id, tr!("Prefix"), &params.prefix, move |value| {
                BatchRenameMessage::SequencePrefixChanged(id, value)
            }),
            field(tr!("Start"), &params.start_input, move |value| {
                BatchRenameMessage::SequenceStartChanged(id, value)
            }),
            field(tr!("Step"), &params.step_input, move |value| {
                BatchRenameMessage::SequenceStepChanged(id, value)
            }),
            field(tr!("Padding"), &params.padding_input, move |value| {
                BatchRenameMessage::SequencePaddingChanged(id, value)
            }),
        ]
        .gap(8.0)
        .into(),
        row![
            toggle(
                tr!("Original stem"),
                params.include_original_stem,
                move |on| { BatchRenameMessage::SequenceIncludeOriginalToggled(id, on) }
            ),
            toggle(tr!("Extension"), params.preserve_extension, move |on| {
                BatchRenameMessage::SequencePreserveExtensionToggled(id, on)
            }),
        ]
        .gap(16.0)
        .into(),
    ]
}

/// 模板旁边的「占位符」菜单：选一个接在模板后面。
fn tokens(id: u64) -> Element<MainShell> {
    menu_button(menu_face(None, tr!("Tokens")), move |_: &MainShell| {
        BatchRenameTemplateToken::ALL
            .into_iter()
            .map(|token| {
                menu_item(token.label()).on_press(move |shell: &mut MainShell| {
                    shell.dispatch(send(BatchRenameMessage::TemplateTokenSelected(id, token)));
                })
            })
            .collect::<Vec<MenuItem<MainShell>>>()
    })
    .into()
}

/// 预览：标题一行带排序，下面一行一项，列头钉在上面；只生成看得见的那几行，几万项也一样快。按住一行拖着换顺序。
fn preview(state: &BatchRenameState) -> Element<MainShell> {
    let columns = vec![
        Column::new("#", INDEX_WIDTH).align(Align::End),
        Column::new(tr!("Original name"), NAME_WIDTH).grow(),
        Column::new(tr!("New name"), NAME_WIDTH).grow(),
        Column::new(tr!("Status"), STATUS_WIDTH),
    ];
    let rows = details(
        state.draft.count(),
        PREVIEW_ROW_HEIGHT,
        columns,
        preview_cell,
    )
    .on_move(|shell: &mut MainShell, from, to| {
        shell.dispatch(send(BatchRenameMessage::PreviewReordered(from, to)));
    })
    .height(Length::Shrink);
    let sort = choose(
        BatchRenameSortMode::options(),
        state.draft.sort.mode,
        BatchRenameMessage::SortModeSelected,
    )
    .width(SORT_WIDTH);
    // 整块让出来：框放不下时按钮先排好，预览拿剩下的地方。
    column![
        row![
            heading(tr!("Preview")),
            space(fill(), 0),
            heading(tr!("Sort order")),
            container(sort).named(tr!("Sort order")),
        ]
        .gap(8.0)
        .align(Align::Center),
        rows,
    ]
    .gap(8.0)
    .height(Length::Shrink)
    .into()
}

/// 预览第 `row` 行第 `column` 格：序号、原名、新名（点了只改这一项，改着时是输入框）、状态。
fn preview_cell(shell: &MainShell, row: usize, column: usize) -> Element<MainShell> {
    // 框关上、缩回去的那一会儿状态已经清掉了：这时才露出来的行（正好变了窗口大小）空着。
    let Some(state) = shell.browser.batch_rename.as_ref() else {
        return space(0, 0).into();
    };
    let shown = state.shown(row);
    match column {
        0 => text((row + 1).to_string())
            .size(TextSize::Caption)
            .tone(Tone::Muted)
            .into(),
        1 => text(format_middle_ellipsized_text(
            shown.original_name,
            PREVIEW_NAME_MAX_CHARS,
        ))
        .into(),
        2 => match shown.editing {
            Some(input) => text_input(input)
                .placeholder(tr!("New name"))
                .focused(true)
                .select_on_focus(0..input.len())
                .on_change(|shell: &mut MainShell, name| {
                    shell.dispatch(send(BatchRenameMessage::PreviewNameChanged(name)));
                })
                .on_submit(|shell: &mut MainShell| {
                    shell.dispatch(send(BatchRenameMessage::PreviewNameEditCommitted));
                })
                // 要着焦点时只在焦点走了（Esc、点了别处）才调：改的字已经记下了，收起来就是。
                .on_focus(|shell: &mut MainShell, _| {
                    shell.dispatch(send(BatchRenameMessage::PreviewNameEditCommitted));
                })
                .into(),
            None => item(
                container(new_name(&shown))
                    .align_y(Align::Center)
                    .width(fill())
                    .height(fill()),
            )
            .on_press(move |shell: &mut MainShell| {
                shell.dispatch(send(BatchRenameMessage::PreviewNameEditStarted(row)));
            })
            .into(),
        },
        3 => {
            let tone = match shown.status {
                BatchRenamePreviewStatus::Ready => Tone::Text,
                BatchRenamePreviewStatus::Unchanged => Tone::Muted,
                BatchRenamePreviewStatus::DuplicateTarget
                | BatchRenamePreviewStatus::ExistingTarget
                | BatchRenamePreviewStatus::InvalidName(_)
                | BatchRenamePreviewStatus::RuleError => Tone::Danger,
            };
            text(shown.status.label())
                .size(TextSize::Caption)
                .tone(tone)
                .into()
        }
        _ => unreachable!("预览只有四列"),
    }
}

/// 新名字：和原名一样的开头、结尾淡一点，变了的那段亮、粗一点。
fn new_name(shown: &ShownBatchRename<'_>) -> tondo_ui::Text {
    rich_text(
        diff_name_display(
            shown.original_name,
            shown.target_name,
            PREVIEW_NAME_MAX_CHARS,
        )
        .into_iter()
        .map(|(segment, changed)| match changed {
            true => span(segment).tone(Tone::Text).weight(FontWeight::Semibold),
            false => span(segment).tone(Tone::Muted),
        }),
    )
}

/// 一格：上面灰色小字写是什么，下面输入框。
fn field(
    label: String,
    value: &str,
    changed: impl Fn(String) -> BatchRenameMessage + 'static,
) -> Element<MainShell> {
    labeled(label, input(value, changed).into())
}

/// 规则 `id` 最先要填的那一栏：加了、点开这条规则，光标就在里面。
fn first_field(
    id: u64,
    label: String,
    value: &str,
    changed: impl Fn(String) -> BatchRenameMessage + 'static,
) -> Element<MainShell> {
    let input = input(value, changed).autofocus();
    labeled(label, Element::from(input).key(id))
}

fn input(
    value: &str,
    changed: impl Fn(String) -> BatchRenameMessage + 'static,
) -> TextInput<MainShell> {
    text_input(value).on_change(move |shell: &mut MainShell, value| {
        shell.dispatch(send(changed(value)));
    })
}

fn labeled(label: String, input: Element<MainShell>) -> Element<MainShell> {
    column![heading(label.clone()), container(input).named(label)]
        .gap(4.0)
        .width(fill())
        .into()
}

fn toggle(
    label: String,
    on: bool,
    toggled: impl Fn(bool) -> BatchRenameMessage + 'static,
) -> Element<MainShell> {
    checkbox(label, on)
        .on_toggle(move |shell: &mut MainShell, on| shell.dispatch(send(toggled(on))))
        .into()
}

/// 下拉框选一项，占满宽。
fn choose<T: Copy + PartialEq + fmt::Display + 'static>(
    options: Vec<T>,
    current: T,
    chosen: impl Fn(T) -> BatchRenameMessage + 'static,
) -> Select<MainShell> {
    let at = options
        .iter()
        .position(|option| *option == current)
        .expect("现在选的那项在选项里");
    select(options.iter().map(ToString::to_string), at)
        .on_select(move |shell: &mut MainShell, index| {
            shell.dispatch(send(chosen(options[index])));
        })
        .width(fill())
}

/// 弹菜单的按钮的样子：（图标、）字、往下的小箭头。
fn menu_face(symbol: Option<Icon>, label: String) -> Element<MainShell> {
    let mut parts: Vec<Element<MainShell>> = Vec::new();
    parts.extend(symbol.map(|symbol| icon(symbol).size(MENU_ICON).into()));
    parts.push(text(label).size(TextSize::Caption).into());
    parts.push(
        icon(Icon::ChevronDown)
            .size(MENU_ICON - 2.0)
            .tone(Tone::Muted)
            .into(),
    );
    container(row(parts).gap(5.0).align(Align::Center).padding(Edges {
        top: 6.0,
        bottom: 6.0,
        left: 10.0,
        right: 10.0,
    }))
    .background(Tone::High)
    .corner(Corner::Control)
    .into()
}

fn heading(label: String) -> tondo_ui::Text {
    text(label).size(TextSize::Caption).tone(Tone::Muted)
}

fn send(message: BatchRenameMessage) -> Message {
    Message::BatchRename(message)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use file_core::{DirectoryEntry, EntryMetadata, FileKind};
    use tondo::{InputEvent, Key, KeyInput, Modifiers};
    use tondo_ui::{Button, List, MAIN_WINDOW};

    use super::super::test_window::{Window, SIZE};
    use super::*;
    use crate::model::BrowserViewMode;

    /// 往焦点所在的地方打一个字母。
    fn write(window: &mut Window, letter: &str, ctrl: bool) {
        window.send(InputEvent::Key(KeyInput {
            key: Key::Other,
            text: Some(letter.into()),
            modifiers: Modifiers {
                ctrl,
                ..Modifiers::default()
            },
        }));
    }

    fn choose_all(window: &mut Window) {
        window.key(Key::Down);
        write(window, "a", true);
    }

    /// 一打开就有一条替换，光标在「查找」里；再加一条（名单是多行的那种框，也是）、点回前一条，都接着就能打字。
    #[test]
    fn a_rule_can_be_typed_into_right_away() {
        let entries = ["a.txt", "b.txt"].map(|name| {
            let path = Path::new("/files").join(name);
            DirectoryEntry::new(path, FileKind::File, EntryMetadata::default(), false)
        });
        let mut window = Window::showing(BrowserViewMode::List, entries.to_vec());
        choose_all(&mut window);
        window.run(send(BatchRenameMessage::OpenSelected));
        window.frame();
        write(&mut window, "a", false);
        window.run(send(BatchRenameMessage::AddRuleSelected(
            BatchRenameRuleKind::Insert,
        )));
        window.frame();
        write(&mut window, "b", false);
        let opened = |window: &Window| window.browser().batch_rename.clone().expect("开着");
        let first = opened(&window).draft.rules[0].id;
        window.run(send(BatchRenameMessage::RuleSelected(first)));
        window.frame();
        write(&mut window, "c", false);
        window.run(send(BatchRenameMessage::AddRuleSelected(
            BatchRenameRuleKind::List,
        )));
        window.frame();
        write(&mut window, "d", false);

        let rules = opened(&window).draft.rules;
        let [BatchRenameRuleParams::Replace(replace), BatchRenameRuleParams::Insert(insert), BatchRenameRuleParams::List(list)] =
            [&rules[0].params, &rules[1].params, &rules[2].params]
        else {
            panic!("先是替换，再是插入、名单");
        };
        assert_eq!((replace.find.as_str(), insert.text.as_str()), ("ac", "b"));
        assert_eq!(list.names, "d");
    }

    /// 选了多少个、名单贴了多少行都一样：预览和名单在框里自己滚，下面的按钮一直在窗口里点得到。
    #[test]
    fn the_buttons_stay_in_the_window_however_many_files_are_renamed() {
        let entries: Vec<DirectoryEntry> = (0..500)
            .map(|index| {
                let path = format!("/files/{index:03}.txt").into();
                DirectoryEntry::new(path, FileKind::File, EntryMetadata::default(), false)
            })
            .collect();
        let mut window = Window::showing(BrowserViewMode::List, entries);
        choose_all(&mut window);
        window.run(send(BatchRenameMessage::OpenSelected));
        window.run(send(BatchRenameMessage::AddRuleSelected(
            BatchRenameRuleKind::List,
        )));
        let rule = window.browser().batch_rename.as_ref().expect("开着");
        let rule = rule.selected_rule().expect("刚加的那条").id;
        let names = (0..500).map(|index| format!("{index}\n")).collect();
        window.run(send(BatchRenameMessage::ListNamesChanged(rule, names)));

        let preview = window.runtime.bounds_of::<List<MainShell>>(MAIN_WINDOW);
        let preview = preview.first().expect("预览在");
        let buttons = window.runtime.bounds_of::<Button<MainShell>>(MAIN_WINDOW);
        let apply = buttons.last().expect("按钮在");
        assert!(
            preview.height > 0 && preview.bottom() <= apply.y,
            "{preview:?} {apply:?}"
        );
        assert!(apply.bottom() < SIZE.height as i32, "{apply:?}");
    }
}
