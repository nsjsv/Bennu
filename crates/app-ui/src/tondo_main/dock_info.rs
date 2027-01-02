//! 停靠栏里的信息面板：选中一项是名字和一列「标签 值」，多选是个数和大小，没选是当前文件夹；字都是状态机算好的
//! 那一份（`InfoPanelState::rows`）。值能拖着选、复制。右键在栏的菜单后面多一段「显示哪些信息」。

use bennu_theme::icons::IconSymbol;
use tondo::FontWeight;
use tondo_ui::{
    blank, container, context_menu, fill, paragraph, row, scroll, separator, swap, text, Element,
    MenuItem, TextSize, Tone,
};

use super::dock::dock_menu;
use super::MainShell;
use crate::app::info_panel::InfoPanelMessage;
use crate::app::main_window_preview::PANEL_CONTENT_PADDING;
use crate::formatting::format_middle_ellipsized_text;
use crate::info_panel::info_field_label;
use crate::info_panel::InfoField;
use crate::model::Message;
use crate::tags::tag_blocks;
use crate::view::InfoValue;

/// 标签那一列多宽；值在右边，长了折行。名字太长时从中间省略到这么多字。
const LABEL_WIDTH: f32 = 84.0;
const TITLE_MAX_CHARS: usize = 64;
const ROW_GAP: f32 = 8.0;

pub(super) fn info(shell: &MainShell) -> Element<MainShell> {
    let rows = shell.browser.info_panel.rows();
    let shown = match rows.title() {
        None => {
            let symbol = shell.pictures.symbol(IconSymbol::Info);
            blank(symbol, tr!("Select an item to see its details"), Vec::new()).key(false)
        }
        Some(name) => {
            let title = format_middle_ellipsized_text(name, TITLE_MAX_CHARS);
            let mut lines = vec![text(title).weight(FontWeight::Semibold).into()];
            // 按行的编号认：前面多出、少掉一行时，没变的值里选着的字还选着。
            lines.extend(rows.values().iter().map(|value| {
                Element::from(
                    row![
                        text(value.label.clone())
                            .size(TextSize::Caption)
                            .tone(Tone::Muted)
                            .width(LABEL_WIDTH),
                        match &value.value {
                            InfoValue::Text(words) =>
                                Element::from(paragraph(words.clone()).width(fill())),
                            InfoValue::Tags(tags) => tag_blocks(tags),
                        },
                    ]
                    .gap(ROW_GAP)
                    .width(fill()),
                )
                .key(value.key)
            }));
            let lines = tondo_ui::column(lines).gap(6.0).width(fill());
            let lines = container(lines)
                .padding(PANEL_CONTENT_PADDING)
                .width(fill());
            Element::from(scroll(lines)).key(true)
        }
    };
    context_menu(swap(shown).crossfading(), info_menu).into()
}

fn info_menu(shell: &MainShell) -> Vec<MenuItem<MainShell>> {
    let info = &shell.browser.user_config().info_panel;
    let mut items = dock_menu(shell);
    items.push(separator());
    items.extend(InfoField::ALL.into_iter().map(|field: InfoField| {
        tondo_ui::menu_item(info_field_label(field))
            .checked(info.shows(field))
            .on_press(move |shell: &mut MainShell| {
                shell.dispatch(Message::InfoPanel(InfoPanelMessage::FieldToggled(field)));
            })
    }));
    items
}
