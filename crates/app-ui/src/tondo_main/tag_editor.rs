//! 「标签…」小浮窗：从工具栏下面弹出来，盖着下面的文件，点一下马上写进去，列表里跟着变。上面是选中的几样现在有的标签，
//! 一个输入框打字就找，下面列着能点的；没有叫这个名字的，最后一行是新建它，再下面能换它的颜色。
//!
//! 输入框一直拿着键盘；它不用的上下键由状态机接着挪高亮。

use std::rc::Rc;

use bennu_theme::icons::IconSymbol;
use file_core::TagColor;
use tondo::FontWeight;
use tondo_ui::{
    container, dots, fill, gathering, icon, item, list, popover, row, space, tag, text, text_input,
    wrap, Align, Edges, Element, Selection, TextSize, Tone,
};

use super::MainShell;
use crate::app::asks::path_name;
use crate::app::tags::{
    SelectionTags, TagEditorMessage, TagEditorRow, TagEditorState, TagMessage, TagPresence,
};
use crate::app::Modal;
use crate::model::Message;
use crate::tags::{color_buttons, COLOR_BUTTON};
use crate::tondo_theme::tag_dot;

/// 尺寸（逻辑像素）。列表一直这么高：打字时行变多变少，浮窗不跟着一跳一跳。
const WIDTH: f32 = 320.0;
const ROW_HEIGHT: f32 = 32.0;
const LIST_HEIGHT: f32 = 7.0 * ROW_HEIGHT;
const ROW_INSET: f32 = 8.0;
/// 圆点占多宽、行尾的勾多大。
const DOT_ROOM: f32 = 16.0;
const MARK: f32 = 16.0;

/// 工具栏下面一条看不见、不占高的：浮窗从它下面弹出来。在外面按了、Esc 是收起。
pub(super) fn tag_editor(shell: &MainShell) -> Element<MainShell> {
    let panel = match shell.browser.modal() {
        Some(Modal::TagEditor(editor)) => Some(panel(editor)),
        _ => None,
    };
    let anchor = popover(space(WIDTH, 0), panel)
        .on_dismiss(|shell: &mut MainShell| shell.dispatch(Message::DismissFloating));
    row![space(fill(), 0), anchor, space(fill(), 0)]
        .width(fill())
        .into()
}

fn panel(editor: &TagEditorState) -> Element<MainShell> {
    let about = match &*editor.targets {
        [single] => path_name(single),
        targets => tr!("%1 items", targets.len()),
    };
    let heading = row![
        text(tr!("Tags")).weight(FontWeight::Semibold),
        text(about)
            .size(TextSize::Caption)
            .tone(Tone::Muted)
            .elide_middle()
            .width(fill()),
    ]
    .gap(8.0)
    .align(Align::Center)
    .width(fill());
    let mut parts: Vec<Element<MainShell>> = vec![heading.into()];
    let shown = editor.shown();
    if shown.is_some_and(SelectionTags::none_can_hold_tags) {
        let reason = text(tr!("This location can't store tags")).tone(Tone::Danger);
        parts.push(Element::from(reason).key("存不了"));
    } else {
        let worn = shown.filter(|shown| !shown.counts.is_empty());
        parts.extend(worn.map(|shown| worn_tags(shown).key("现有的")));
        parts.push(field(editor));
        let problem = editor.input_error.clone();
        parts.extend(problem.map(|problem| {
            let problem = text(problem).size(TextSize::Caption).tone(Tone::Danger);
            Element::from(problem).key("出错")
        }));
        parts.push(choices(editor));
        let new_color = editor.new_color();
        parts.extend(new_color.map(|color| {
            let colors = color_buttons(
                &TagColor::ALL,
                Some(color),
                COLOR_BUTTON,
                |shell: &mut MainShell, color| {
                    send(shell, TagEditorMessage::ColorPicked(color));
                },
            );
            colors.key("颜色")
        }));
    }
    container(gathering(parts).gap(8.0)).width(WIDTH).into()
}

/// 选中的几样现在有的，点 × 去掉；不是每一样都有的写上几分之几。
fn worn_tags(shown: &SelectionTags) -> Element<MainShell> {
    let worn = shown.counts.iter().map(|(worn, items)| {
        let label = match *items == shown.items {
            true => worn.name.as_str().to_owned(),
            false => format!("{}  {items}/{}", worn.name.as_str(), shown.items),
        };
        let removed = worn.clone();
        let block = tag(label)
            .dot(tag_dot(worn.color))
            .on_remove(move |shell: &mut MainShell| {
                send(shell, TagEditorMessage::TagRemoved(removed.clone()));
            });
        Element::from(block).key(worn.identity())
    });
    wrap(worn.collect()).gap(6.0).into()
}

fn field(editor: &TagEditorState) -> Element<MainShell> {
    text_input(editor.input.as_str())
        .placeholder(tr!("Search or create a tag"))
        .invalid(editor.input_error.is_some())
        .focused(true)
        .on_change(|shell: &mut MainShell, input| {
            send(shell, TagEditorMessage::InputChanged(input));
        })
        .on_submit(|shell: &mut MainShell| send(shell, TagEditorMessage::HighlightedPressed))
        .on_cancel(|shell: &mut MainShell| shell.dispatch(Message::DismissFloating))
        .width(fill())
        .into()
}

fn choices(editor: &TagEditorState) -> Element<MainShell> {
    let rows: Rc<[(TagEditorRow, TagPresence)]> = editor
        .rows()
        .iter()
        .map(|row| {
            let presence = match (row, editor.shown()) {
                (TagEditorRow::Known(tag), Some(shown)) => shown.presence(tag),
                (TagEditorRow::Known(_), None) | (TagEditorRow::New(_), _) => TagPresence::None,
            };
            (row.clone(), presence)
        })
        .collect();
    let highlighted = match rows.is_empty() {
        true => Selection::default(),
        false => Selection::only(editor.highlighted),
    };
    let (drawn, keys, places) = (Rc::clone(&rows), Rc::clone(&rows), rows);
    list(drawn.len(), ROW_HEIGHT, move |shell: &MainShell, index| {
        let (row, presence) = &drawn[index];
        choice(shell, row, *presence)
    })
    .order(
        move |index| keys[index].0.clone(),
        move |row| places.iter().position(|(placed, _)| placed == row),
    )
    .selection(highlighted)
    .height(LIST_HEIGHT)
    .into()
}

/// 一行：圆点、名字，选中的都有的右边打勾，只有一部分有的画横。
fn choice(shell: &MainShell, row: &TagEditorRow, presence: TagPresence) -> Element<MainShell> {
    let (tag, label) = match row {
        TagEditorRow::Known(tag) => (tag, tag.name.as_str().to_owned()),
        TagEditorRow::New(tag) => (tag, tr!("Create “%1”", tag.name.as_str())),
    };
    let dot = container(dots(vec![tag_dot(tag.color)]))
        .center()
        .width(DOT_ROOM)
        .height(fill());
    let mut line = vec![dot.into(), text(label).width(fill()).into()];
    let mark = match presence {
        TagPresence::All => Some(IconSymbol::Check),
        TagPresence::Some => Some(IconSymbol::Minus),
        TagPresence::None => None,
    };
    line.extend(mark.map(|mark| icon(shell.pictures.symbol(mark)).size(MARK).into()));
    let pressed = row.clone();
    let line = tondo_ui::row(line)
        .gap(8.0)
        .align(Align::Center)
        .padding(Edges::symmetric(0.0, ROW_INSET))
        .width(fill())
        .height(fill());
    item(line)
        .on_press(move |shell: &mut MainShell| {
            send(shell, TagEditorMessage::RowPressed(pressed.clone()));
        })
        .into()
}

fn send(shell: &mut MainShell, message: TagEditorMessage) {
    shell.dispatch(Message::Tags(TagMessage::Editor(message)));
}
