//! 内容区顶上的工具栏：用户排的那几项（按钮、地址栏、搜索框……），右边窗口按钮；拖空白处挪窗口。

use std::rc::Rc;

use bennu_theme::icons::IconSymbol;
use bennu_theme::window_controls::{WindowControlKind, WindowControlSide};
use tondo_ui::{
    container, context_menu, drag_window, fill, icon, icon_button, layers, menu_item, overflow_row,
    row, see_through, space, stretch, suggestions, swap, text, text_input, tooltip, window_button,
    Align, Corner, Edges, Element, IconButton, MenuItem, Stretch, TextSize, Tone, WindowButton,
    Yields, BUTTON_ICON,
};

use super::address::address;
use super::files::dropped_into;
use super::toolbar_editing::editing_strip;
use super::MainShell;
use crate::app::toolbar::{ToolbarButtonState, ToolbarMessage, ToolbarPress};
use crate::app::toolbar::{
    HEADER_HEIGHT, SEARCHING_INPUT_WIDTH, SEARCH_INPUT_WIDTH, SECOND_ROW_HEIGHT,
};
use crate::app::toolbar_icons::ToolbarGlyph;
use crate::model::Message;
use crate::shortcuts::KeyPress;
use crate::toolbar::{RowItems, ToolbarBar, ToolbarItem};
use crate::update_dot::update_dot;
use crate::view::keyboard_status;

const INSET: f32 = 12.0;
/// 「更多」多大：和图标按钮一样。
const MORE_SIDE: f32 = 36.0;
/// 顶上各项之间空多少；底部条的挨得近一些。
const TOP_GAP: f32 = 6.0;
const BOTTOM_GAP: f32 = 4.0;
/// 分隔那条细线多高。
const SEPARATOR_HEIGHT: f32 = 20.0;
/// 地址栏最窄缩到多宽，再窄就开始收按钮。
const ADDRESS_LEAST: f32 = 200.0;

/// `room` 是最前面让出来的地方（侧栏藏起来时窗口按钮、设置压在那里），`end` 是排在用户那几项后面的窗口按钮。
pub(super) fn toolbar(
    shell: &MainShell,
    room: Stretch<MainShell>,
    end: Vec<Element<MainShell>>,
) -> Element<MainShell> {
    let top = shell.browser.top_toolbar();
    let mut rows = top
        .rows
        .iter()
        .enumerate()
        .map(|(at, row_items)| strip(shell, ToolbarBar::Top, at, &top.slots, row_items));
    let mut first = vec![rows.next().unwrap_or_else(|| space(fill(), 0).into())];
    first.extend(end);
    let mut bars = vec![Element::from(row![
        room,
        row(first)
            .gap(8.0)
            .align(Align::Center)
            .height(HEADER_HEIGHT),
    ])];
    bars.extend(rows.map(|each| container(each).height(SECOND_ROW_HEIGHT).into()));
    with_toolbar_menu(
        shell,
        drag_window(tondo_ui::column(bars).padding(Edges {
            left: INSET,
            right: INSET,
            ..Edges::ZERO
        }))
        .into(),
    )
}

/// 右键一条栏：只有「自定义工具栏…」，移除只在编辑时拖出栏外。编辑时右键是给栏上的项换图标，空白处没有菜单。
pub(super) fn with_toolbar_menu(shell: &MainShell, bar: Element<MainShell>) -> Element<MainShell> {
    if shell.browser.toolbar_editing.is_some() {
        return bar;
    }
    context_menu(bar, |shell: &MainShell| {
        vec![menu_item(tr!("Customize Toolbars…"))
            .icon(shell.pictures.symbol(IconSymbol::Pencil))
            .on_press(|shell: &mut MainShell| {
                shell.dispatch(Message::Toolbar(ToolbarMessage::CustomizeRequested));
            })]
    })
    .into()
}

/// 一条栏里的第 `at` 行：这一行里、这一刻有的那几项（顶部、底部一样）。摆工具栏时换成能拖着摆的那一行。
pub(super) fn strip(
    shell: &MainShell,
    bar: ToolbarBar,
    at: usize,
    slots: &[(Option<usize>, ToolbarItem)],
    row_items: &RowItems,
) -> Element<MainShell> {
    let shown = match &shell.browser.toolbar_editing {
        Some(editing) => {
            // 一条栏最多两行，再加编辑时那条空行。
            let strip = u8::try_from(at).expect("一条栏只有几行");
            editing_strip(shell, editing, bar, strip, slots, row_items).key("摆")
        }
        None => items_strip(shell, bar, slots, row_items).key("用"),
    };
    swap(shown).into()
}

/// 平时的一行：点得动的各项，放不下的收进「更多」。
fn items_strip(
    shell: &MainShell,
    bar: ToolbarBar,
    slots: &[(Option<usize>, ToolbarItem)],
    row_items: &RowItems,
) -> Element<MainShell> {
    let browser = &shell.browser;
    let items: Rc<[ToolbarItem]> = slots
        .iter()
        .enumerate()
        .filter(|(position, (_, item))| {
            row_items.holds(*position) && browser.toolbar_item_present(item)
        })
        .map(|(_, (_, item))| item.clone())
        .collect();
    let addressed = items.contains(&ToolbarItem::AddressBar);
    let elements = items
        .iter()
        .map(|item| (item_element(shell, item), yields(item, addressed)))
        .collect();
    let more = container(icon(shell.pictures.symbol(IconSymbol::ChevronsRight)))
        .center()
        .width(MORE_SIDE)
        .height(MORE_SIDE);
    overflow_row(elements, more, move |shell: &MainShell, folded| {
        folded
            .iter()
            .map(|index| folded_item(shell, &items[*index]))
            .collect()
    })
    .gap(gap(bar))
    .into()
}

/// 一行里各项之间空多少（逻辑像素）。
pub(super) fn gap(bar: ToolbarBar) -> f32 {
    match bar {
        ToolbarBar::Top => TOP_GAP,
        ToolbarBar::Bottom => BOTTOM_GAP,
    }
}

/// 放不下时各项怎么让：地址栏、搜索框先缩，再从末尾起收按钮，最后才裁文字。有地址栏时剩下的宽都归它，弹性空白
/// 不占。
pub(super) fn yields(item: &ToolbarItem, addressed: bool) -> Yields {
    match item {
        ToolbarItem::AddressBar => Yields::Rest(ADDRESS_LEAST),
        ToolbarItem::FlexibleSpace if !addressed => Yields::Rest(0.0),
        ToolbarItem::SelectionSummary | ToolbarItem::KeyboardStatus => Yields::Narrows,
        ToolbarItem::SearchBox => Yields::Shrinks(SEARCH_INPUT_WIDTH),
        ToolbarItem::FlexibleSpace | ToolbarItem::Separator => Yields::Never,
        ToolbarItem::Button(_)
        | ToolbarItem::TerminalDrawer
        | ToolbarItem::LocalSend
        | ToolbarItem::LocalSendDevice(_) => Yields::Folds,
    }
}

/// 这一项的快捷键（好几个取第一个）。
fn item_keys(shell: &MainShell, item: &ToolbarItem) -> Option<String> {
    let ToolbarItem::Button(target) = item else {
        return None;
    };
    let keys = shell.browser.keymap().keys(target.clone());
    keys.first().map(KeyPress::display_label)
}

/// 收进「更多」的一项在菜单里：图标、名字、快捷键，开着的打勾，这一刻做不了的变灰。
fn folded_item(shell: &MainShell, item: &ToolbarItem) -> MenuItem<MainShell> {
    let press = shell
        .browser
        .toolbar_press(item)
        .expect("收进去的都是能按的");
    // 菜单里只有单色的图标。
    let mut row = menu_item(press.name).icon(shell.pictures.symbol(press.icon.symbol));
    if let Some(keys) = item_keys(shell, item) {
        row = row.shortcut(keys);
    }
    let message = press.message;
    let run = move |shell: &mut MainShell| shell.dispatch(message.clone());
    match press.state {
        ToolbarButtonState::Ready => row.on_press(run),
        ToolbarButtonState::Lit => row.checked(true).on_press(run),
        ToolbarButtonState::Unavailable => row,
    }
}

pub(super) fn item_element(shell: &MainShell, item: &ToolbarItem) -> Element<MainShell> {
    let browser = &shell.browser;
    if let Some(press) = browser.toolbar_press(item) {
        let pressed = pressable(shell, press, item_keys(shell, item));
        return match browser.toolbar_item_drop_target(item) {
            Some(target) => dropped_into(pressed, target).lit(Corner::Control).into(),
            None => pressed,
        };
    }
    match item {
        ToolbarItem::AddressBar => address(shell),
        ToolbarItem::SearchBox => {
            let search = browser.open_search();
            let value = search
                .map(|search| search.input.as_str())
                .unwrap_or_default();
            let field = text_input(value)
                .icon(shell.pictures.symbol(IconSymbol::Search))
                .placeholder(tr!("Search"))
                .clearable(tr!("Clear search text"))
                .focused(shell.search_focused)
                .on_focus(|shell: &mut MainShell, focused| {
                    shell.search_focused = focused;
                    shell.dispatch(Message::SearchInputFocusChanged(focused));
                })
                .select_on_focus(0..value.len())
                .select_all_requests(shell.search_requests)
                .on_change(|shell: &mut MainShell, value| {
                    shell.dispatch(Message::SearchInputChanged(value));
                })
                .on_submit(|shell: &mut MainShell| shell.dispatch(Message::SearchSubmitted))
                .on_cancel(|shell: &mut MainShell| shell.dispatch(Message::SearchWorkspaceClosed))
                .width(fill());
            let width = match shell.search_focused || browser.shows_search_filters() {
                true => SEARCHING_INPUT_WIDTH,
                false => SEARCH_INPUT_WIDTH,
            };
            let field = browser
                .search_box_is_out()
                .then(|| recent_searches(shell, field.into()));
            stretch(field, width).into()
        }
        ToolbarItem::Separator => container(space(1.0, SEPARATOR_HEIGHT))
            .background(Tone::Faint)
            .into(),
        // 多宽由这一排给（[`yields`]）。
        ToolbarItem::FlexibleSpace => space(0, 0).into(),
        ToolbarItem::SelectionSummary => super::bottom_bar::selection_summary(shell),
        // 平时没有要说的，不占地方。
        ToolbarItem::KeyboardStatus => match keyboard_status(browser) {
            Some(status) => text(status)
                .size(TextSize::Caption)
                .tone(Tone::Muted)
                .into(),
            None => space(0, 0).into(),
        },
        ToolbarItem::Button(_)
        | ToolbarItem::TerminalDrawer
        | ToolbarItem::LocalSend
        | ToolbarItem::LocalSendDevice(_) => space(0, 0).into(),
    }
}

pub(super) fn glyph_button(shell: &MainShell, glyph: &ToolbarGlyph) -> IconButton<MainShell> {
    let button = icon_button(shell.pictures.symbol(glyph.symbol));
    match glyph.chosen {
        Some(_) => button.picture(glyph_face(shell, glyph, Tone::Text, BUTTON_ICON)),
        None => button,
    }
}

/// 按钮上画的，不带按钮：换过图标的画换上的，画不出来画原来的图标。
pub(super) fn glyph_face(
    shell: &MainShell,
    glyph: &ToolbarGlyph,
    tone: Tone,
    size: f32,
) -> Element<MainShell> {
    let symbol = || {
        let symbol = shell.pictures.symbol(glyph.symbol);
        icon(symbol).size(size).tone(tone).into()
    };
    match &glyph.chosen {
        Some(chosen) => shell.pictures.chosen_icon(chosen, size, symbol),
        None => symbol(),
    }
}

/// 能按的一项：开着的画成按下去的样子，这一刻做不了的不接按。
fn pressable(shell: &MainShell, press: ToolbarPress, keys: Option<String>) -> Element<MainShell> {
    let mut pressed = glyph_button(shell, &press.icon);
    match press.state {
        ToolbarButtonState::Ready => {}
        ToolbarButtonState::Lit => pressed = pressed.toggled(true),
        ToolbarButtonState::Unavailable => {
            return tooltip(pressed, press.name)
                .keys(keys.unwrap_or_default())
                .into();
        }
    }
    let message = press.message;
    tooltip(
        pressed.on_press(move |shell: &mut MainShell| shell.dispatch(message.clone())),
        press.name,
    )
    .keys(keys.unwrap_or_default())
    .into()
}

/// 搜索框拿着焦点时下面列出最近搜过的词：点一条再搜它，右边的叉从记录里拿掉，末尾一条全清掉。
fn recent_searches(shell: &MainShell, field: Element<MainShell>) -> Element<MainShell> {
    let browser = &shell.browser;
    let history = &browser.user_config().search_history;
    let shown =
        shell.window_state.active && browser.search_history_interaction.popup_is_visible(history);
    let keywords: Vec<String> = if shown {
        history.entries().to_vec()
    } else {
        Vec::new()
    };
    let removed = keywords.clone();
    let list = suggestions(field, keywords.clone()).on_pick(move |shell: &mut MainShell, row| {
        shell.dispatch(Message::SearchHistoryKeywordSelected(keywords[row].clone()));
    });
    if !shown {
        return list.into();
    }
    list.on_remove(
        tr!("Remove from search history"),
        move |shell: &mut MainShell, row| {
            shell.dispatch(Message::SearchHistoryKeywordRemoved(removed[row].clone()));
        },
    )
    .footer(tr!("Clear search history"), |shell: &mut MainShell| {
        shell.dispatch(Message::SearchHistoryCleared);
    })
    .into()
}

/// 用户放在 `side` 这边的窗口按钮（设置里能挪、能藏）。只照用户的设置放：平铺的合成器不报能最小化，放上的
/// 按钮也不能因此没了（2026-12-21 用户：「最小化按钮不见了」）。
pub(super) fn window_controls(
    shell: &MainShell,
    side: WindowControlSide,
) -> Vec<Element<MainShell>> {
    window_controls_for(shell, side, shell.window_state)
}

/// 某个窗口的窗口按钮：照这个窗口最新的状态（主窗口、预览窗口各有一份）。
pub(super) fn window_controls_for(
    shell: &MainShell,
    side: WindowControlSide,
    state: tondo_ui::WindowState,
) -> Vec<Element<MainShell>> {
    shell
        .browser
        .user_config()
        .window_controls
        .placements_on(side)
        .filter(|placement| placement.visibility().is_visible())
        .map(|placement| {
            let kind = placement.kind();
            let button = match kind {
                WindowControlKind::Minimize => WindowButton::Minimize,
                WindowControlKind::MaximizeRestore if state.maximized => WindowButton::Restore,
                WindowControlKind::MaximizeRestore => WindowButton::Maximize,
                WindowControlKind::Close => WindowButton::Close,
            };
            tooltip(window_button(button), kind.label()).into()
        })
        .collect()
}

/// 打开设置窗口。有没看过的新版本时角上一个小圆点，提示里说是哪一版。
pub(super) fn settings_button(shell: &MainShell) -> Element<MainShell> {
    let unseen = shell.browser.unseen_release();
    let hint = unseen.map_or_else(
        || tr!("Settings"),
        |version| tr!("Settings (version %1 is available)", version),
    );
    let button = tooltip(
        icon_button(shell.pictures.symbol(IconSymbol::Settings))
            .on_press(|shell: &mut MainShell| shell.dispatch(Message::SettingsOpened)),
        hint,
    );
    // 在齿轮的右上方，不压着它的线；点到圆点也是点按钮。
    let dot = container(update_dot(unseen.is_some())).padding(5.0);
    layers(vec![button.into(), see_through(dot)])
        .align(Align::End)
        .align_y(Align::Start)
        .into()
}

#[cfg(test)]
#[path = "toolbar_tests.rs"]
mod tests;
