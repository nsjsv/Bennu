//! 右键菜单和改名小框（与主程序同一套菜单样子）：盖住整个窗口的一层，菜单放在指针处、靠窗口右下边时
//! 往里挪；点菜单外面收起。

use bennu_theme::context_menu::{
    menu_frame, section_divider, CONTEXT_MENU_ICON_SIZE, CONTEXT_MENU_ITEM_HEIGHT,
    CONTEXT_MENU_ITEM_SPACING, CONTEXT_MENU_PADDING, SECTION_DIVIDER_HEIGHT,
};
use bennu_theme::controls::{suggested_button, text_field};
use bennu_theme::icons::{themed_icon, IconSymbol, IconTone};
use bennu_theme::styles::{context_menu_item_button_style, context_menu_style};
use iced::widget::{button, container, mouse_area, opaque, responsive, row, Column};
use iced::{Alignment, Element, Length, Padding};

use crate::picker_session::context_menu::{MenuItem, RenameDraft};
use crate::picker_session::marquee::AreaPoint;
use crate::picker_session::{PickerSession, SessionMessage};

use super::readable_label;

const MENU_WIDTH: f32 = 220.0;
/// 改名小框大约这么大（名字框 + 按钮，下面可能一行原因）：靠窗口边时往里挪用。
const RENAME_BOX_SIZE: (f32, f32) = (320.0, 84.0);
/// 离窗口边至少留这么多。
const EDGE_MARGIN: f32 = 8.0;

/// 开着菜单或改名框时盖在窗口上的那一层。
pub(super) fn context_layer(session: &PickerSession) -> Option<Element<'static, SessionMessage>> {
    if let Some(draft) = session.rename_draft() {
        let draft = draft.clone();
        let input = super::rename_input_id(session.request_path());
        return Some(layer(
            draft.at,
            RENAME_BOX_SIZE,
            move || rename_box(&draft, input.clone()),
            SessionMessage::RenameCancelled,
        ));
    }
    let menu = session.context_menu()?;
    let items: Vec<MenuItem> = session.context_menu_items();
    if items.is_empty() {
        return None;
    }
    let size = (MENU_WIDTH, menu_height(&items));
    Some(layer(
        menu.at,
        size,
        move || menu_box(&items),
        SessionMessage::ContextMenuDismissed,
    ))
}

/// 一整层：点空白处 `dismiss`；内容放在 `at`，放不下时往左上挪。
fn layer(
    at: AreaPoint,
    (width, height): (f32, f32),
    content: impl Fn() -> Element<'static, SessionMessage> + 'static,
    dismiss: SessionMessage,
) -> Element<'static, SessionMessage> {
    responsive(move |window| {
        let left =
            at.x.min(window.width - width - EDGE_MARGIN)
                .max(EDGE_MARGIN);
        let top =
            at.y.min(window.height - height - EDGE_MARGIN)
                .max(EDGE_MARGIN);
        mouse_area(
            container(opaque(content()))
                .padding(Padding {
                    top,
                    left,
                    ..Padding::ZERO
                })
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .on_press(dismiss.clone())
        .on_right_press(dismiss.clone())
        .into()
    })
    .into()
}

fn menu_height(items: &[MenuItem]) -> f32 {
    let rows = items.len() as f32;
    let dividers = items
        .windows(2)
        .filter(|pair| pair[0].section != pair[1].section)
        .count() as f32;
    CONTEXT_MENU_PADDING * 2.0
        + rows * CONTEXT_MENU_ITEM_HEIGHT
        + dividers * SECTION_DIVIDER_HEIGHT
        + (rows + dividers - 1.0).max(0.0) * CONTEXT_MENU_ITEM_SPACING
}

fn menu_box(items: &[MenuItem]) -> Element<'static, SessionMessage> {
    let mut rows = Column::new();
    for (index, item) in items.iter().enumerate() {
        if index > 0 && items[index - 1].section != item.section {
            rows = rows.push(section_divider());
        }
        rows = rows.push(menu_row(item));
    }
    menu_frame(rows, MENU_WIDTH)
}

fn menu_row(item: &MenuItem) -> Element<'static, SessionMessage> {
    let mut content = row![
        themed_icon(item.icon, IconTone::Normal, CONTEXT_MENU_ICON_SIZE),
        readable_label(item.label.clone()).width(Length::Fill),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .width(Length::Fill);
    if item.checked {
        content = content.push(themed_icon(
            IconSymbol::Check,
            IconTone::Normal,
            CONTEXT_MENU_ICON_SIZE,
        ));
    }
    button(content)
        .on_press(SessionMessage::ContextActionChosen(item.action))
        .width(Length::Fill)
        .height(Length::Fixed(CONTEXT_MENU_ITEM_HEIGHT))
        .style(context_menu_item_button_style())
        .into()
}

fn rename_box(draft: &RenameDraft, input: iced::widget::Id) -> Element<'static, SessionMessage> {
    let field = text_field(&bennu_localization::tr!("Rename"), &draft.name)
        .id(input)
        .on_input(SessionMessage::RenameNameChanged)
        .on_submit(SessionMessage::RenameSubmitted)
        .width(Length::Fill);
    let mut confirm = suggested_button(readable_label(bennu_localization::tr!("Rename")));
    if !draft.renaming {
        confirm = confirm.on_press(SessionMessage::RenameSubmitted);
    }
    let mut content = Column::new()
        .spacing(6)
        .push(row![field, confirm].spacing(8).align_y(Alignment::Center));
    if let Some(problem) = &draft.problem {
        content = content.push(
            readable_label(problem.clone()).style(|theme: &iced::Theme| {
                iced::widget::text::Style {
                    color: Some(bennu_theme::ui_colors(theme).error),
                }
            }),
        );
    }
    container(content)
        .padding(10)
        .width(Length::Fixed(RENAME_BOX_SIZE.0))
        .style(context_menu_style)
        .into()
}
