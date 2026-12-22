//! 内容区顶上的工具栏：用户排的那几项（按钮、地址栏、搜索框……），右边窗口按钮；拖空白处挪窗口。

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use bennu_preview::entry_icons::EntryIcon;
use bennu_theme::address_bar::{breadcrumb_segments, BreadcrumbSegment, BreadcrumbSegmentKind};
use bennu_theme::icons::IconSymbol;
use bennu_theme::window_controls::{WindowControlKind, WindowControlSide};
use tondo_ui::{
    container, context_menu, drag_window, fill, gestures, icon, icon_button, item, menu_item,
    overflow_row, picture_button, row, scroll_across, space, squeeze, suggestions, swap, text,
    text_input, tooltip, window_button, with_pointer, Align, Corner, Edges, Element, MenuItem,
    PointerShape, TextSize, Tone, WindowButton, Yields,
};

use super::files::dropped_into;
use super::toolbar_editing::editing_strip;
use super::MainShell;
use crate::app::toolbar::{ToolbarButtonState, ToolbarMessage, ToolbarPress, ACTION_ICON};
use crate::app::toolbar_icons::ToolbarGlyph;
use crate::model::{BrowserLocation, BrowserPaneId, FileDropTarget, Message};
use crate::shortcuts::KeyPress;
use crate::toolbar::{RowItems, ToolbarBar, ToolbarItem};
use crate::view::keyboard_status::keyboard_status;

pub(super) const HEADER_HEIGHT: f32 = 52.0;
const SECOND_ROW_HEIGHT: f32 = 40.0;
const SEARCH_WIDTH: f32 = 220.0;
const INSET: f32 = 12.0;
const ADDRESS_HEIGHT: f32 = 32.0;
/// 「更多」的图标四周空多少：和图标按钮一样大。
const MORE_PADDING: f32 = 8.0;
/// 地址栏最窄缩到多宽，再窄就开始收按钮。
const ADDRESS_LEAST: f32 = 200.0;
/// 路径栏有名字的段最窄缩到多宽（逻辑像素，连左右的空），和 iced 版一样。
const CRUMB_FLOOR: f32 = 58.0;

/// `start`、`end` 是排在用户那几项前后的（窗口按钮、设置），侧栏藏起来时它们挪到这里。
pub(super) fn toolbar(
    shell: &MainShell,
    start: Vec<Element<MainShell>>,
    end: Vec<Element<MainShell>>,
) -> Element<MainShell> {
    let top = shell.browser.top_toolbar();
    let mut rows = top
        .rows
        .iter()
        .enumerate()
        .map(|(at, row_items)| strip(shell, ToolbarBar::Top, at, &top.slots, row_items));
    let mut first = start;
    first.push(rows.next().unwrap_or_else(|| space(fill(), 0).into()));
    first.extend(end);
    let mut bars = vec![Element::from(
        row(first)
            .gap(8.0)
            .align(Align::Center)
            .height(HEADER_HEIGHT),
    )];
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
    let browser = &shell.browser;
    if let Some(editing) = &browser.toolbar_editing {
        // 一条栏最多两行，再加编辑时那条空行。
        let strip = u8::try_from(at).expect("一条栏只有几行");
        return editing_strip(shell, editing, bar, strip, slots, row_items);
    }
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
    let more =
        container(icon(shell.pictures.symbol(IconSymbol::ChevronsRight))).padding(MORE_PADDING);
    overflow_row(elements, more, move |shell: &MainShell, folded| {
        folded
            .iter()
            .map(|index| folded_item(shell, &items[*index]))
            .collect()
    })
    .gap(4.0)
    .into()
}

/// 放不下时各项怎么让：地址栏先缩，再从末尾起收按钮，最后才裁文字；搜索框不动。有地址栏时剩下的宽都归它，弹性空白
/// 不占。
fn yields(item: &ToolbarItem, addressed: bool) -> Yields {
    match item {
        ToolbarItem::AddressBar => Yields::Rest(ADDRESS_LEAST),
        ToolbarItem::FlexibleSpace if !addressed => Yields::Rest(0.0),
        ToolbarItem::SelectionSummary | ToolbarItem::KeyboardStatus => Yields::Narrows,
        ToolbarItem::FlexibleSpace | ToolbarItem::SearchBox | ToolbarItem::Separator => {
            Yields::Never
        }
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
    let symbol = match press.icon {
        ToolbarGlyph::Symbol(symbol) => symbol,
        // 菜单里只有单色的图标。
        ToolbarGlyph::Picture(_) => ACTION_ICON,
    };
    let mut row = menu_item(press.name).icon(shell.pictures.symbol(symbol));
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
            let value = browser
                .active_search()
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
                .width(SEARCH_WIDTH);
            recent_searches(shell, field.into())
        }
        ToolbarItem::Separator => space(8, 0).into(),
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

/// 能按的一项：开着的画成按下去的样子，这一刻做不了的不接按。
fn pressable(shell: &MainShell, press: ToolbarPress, keys: Option<String>) -> Element<MainShell> {
    let symbol = |symbol| icon_button(shell.pictures.symbol(symbol));
    let mut pressed = match press.icon {
        ToolbarGlyph::Symbol(glyph) => symbol(glyph),
        // 用户换上的图片：解好以前先画动作的图标。
        ToolbarGlyph::Picture(handle) => shell
            .picture(&handle)
            .map_or_else(|| symbol(ACTION_ICON), picture_button),
    };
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

/// 地址栏：一段段的路径，点哪段去哪；点空白处（或 Ctrl+L）改成输入框，打路径回车去。打的时候下面列出能补全的
/// 路径：上下键挑、Tab 补上，点一条直接去。
fn address(shell: &MainShell) -> Element<MainShell> {
    let browser = &shell.browser;
    let pane = browser.active_pane_id();
    let editing = browser
        .pane_view(pane)
        .expect("活动窗格一直在")
        .address_editing;
    if let Some(session) = editing {
        let requests = browser
            .address_editing
            .as_ref()
            .map_or(0, |editing| editing.select_all_requests);
        let mut field = text_input(session.draft.as_str()).select_all_requests(requests);
        if requests > 0 {
            field = field.select_on_focus(0..session.draft.len());
        }
        let field = field
            .focused(true)
            .on_change(move |shell: &mut MainShell, draft| {
                shell.dispatch(Message::AddressDraftChanged(pane, draft));
            })
            .on_submit(move |shell: &mut MainShell| {
                shell.dispatch(Message::AddressEditingSubmitted(pane));
            })
            // Esc、点到别处都是不改了。
            .on_focus(move |shell: &mut MainShell, focused| {
                if !focused {
                    shell.dispatch(Message::AddressInputFocusChecked(pane, false));
                }
            })
            .width(fill());
        let rows = session
            .suggestions
            .iter()
            .map(|path| path.to_string_lossy());
        // 点的是画出来的那份；建议在这之间换了的话状态机认不出它，不去。
        let shown = session.suggestions.clone();
        return suggestions(swap(Element::from(field).key(true)), rows)
            .chosen(session.suggestion_selection)
            .on_pick(move |shell: &mut MainShell, row| {
                let path = shown[row].clone();
                shell.dispatch(Message::AddressSuggestionSelected(pane, path));
            })
            .into();
    }
    // 改完、不改了：输入框盖在路径上淡掉。
    let path = address_path(shell, pane);
    suggestions(swap(path.key(false)), Vec::<String>::new()).into()
}

/// 地址栏平时的样子：一段段的路径。
fn address_path(shell: &MainShell, pane: BrowserPaneId) -> Element<MainShell> {
    let browser = &shell.browser;
    let directory = match &browser.tab().location {
        BrowserLocation::Directory(directory) => directory,
        BrowserLocation::Trash => return text(tr!("Trash")).into(),
        BrowserLocation::Search(_)
        | BrowserLocation::Network(_)
        | BrowserLocation::Administrator(_) => return space(fill(), 0).into(),
    };
    let chevron = || {
        icon(shell.pictures.symbol(IconSymbol::ChevronRight))
            .size(14.0)
            .tone(Tone::Faint)
    };
    // 和 iced 版一样：放不下时有名字的段按各自能缩的同比例缩，名字从中间省掉，最窄缩到 `CRUMB_FLOOR`；缩到底还放不下
    // 就横着滚（滚轮上下转也是），换了文件夹滑到最右，露出现在在的那一段。主目录画成小房子，不缩。文件拖到哪段上就
    // 放进哪个文件夹；点段和段之外的空白处改成输入框。
    let crumb = |segment: BreadcrumbSegment| -> Element<MainShell> {
        let label: Element<MainShell> = match &segment.kind {
            BreadcrumbSegmentKind::Home => icon(shell.pictures.symbol(IconSymbol::House))
                .size(16.0)
                .into(),
            BreadcrumbSegmentKind::Root | BreadcrumbSegmentKind::Name(_) => {
                let name = text(segment.display_text()).elide_middle();
                // 和 iced 版一样：设了样式的文件夹前面带一个小的线条文件夹（颜色、小图标）。
                match browser.folder_styles.get(&segment.target) {
                    Some(style) => row![
                        shell.pictures.styled_entry_icon(
                            EntryIcon::Monochrome(IconSymbol::Folder),
                            Some(style),
                            browser.is_dark(),
                            16.0,
                        ),
                        name
                    ]
                    .gap(4.0)
                    .align(Align::Center)
                    .into(),
                    None => name.into(),
                }
            }
        };
        let label = container(label)
            .padding(Edges::symmetric(6.0, 8.0))
            .corner(Corner::Control);
        let (target, opened) = (segment.target.clone(), segment.target.clone());
        let pressed = item(label)
            .on_press(move |shell: &mut MainShell| {
                shell.dispatch(Message::BreadcrumbSegmentPressed(pane, target.clone()));
            })
            // 中键和条目上的文件夹一样：在新标签里开（按着 Ctrl、Shift 是分屏）。
            .on_middle_press(move |shell: &mut MainShell| {
                shell.dispatch(Message::OpenDirectoryFromMiddleClick(pane, opened.clone()));
            });
        dropped_into(pressed, FileDropTarget::Directory(segment.target)).into()
    };
    let mut parts: Vec<Element<MainShell>> = Vec::new();
    let mut floors = Vec::new();
    for segment in breadcrumb_segments(directory, &browser.home_dir) {
        if !parts.is_empty() {
            parts.push(chevron().into());
            floors.push(None);
        }
        floors.push(match segment.kind {
            BreadcrumbSegmentKind::Home => None,
            BreadcrumbSegmentKind::Root | BreadcrumbSegmentKind::Name(_) => Some(CRUMB_FLOOR),
        });
        parts.push(crumb(segment));
    }
    let mut key = DefaultHasher::new();
    directory.hash(&mut key);
    let crumbs = scroll_across(squeeze(parts, floors).gap(2.0)).end_on(key.finish());
    let crumbs = container(crumbs)
        .width(fill())
        .height(ADDRESS_HEIGHT)
        .align_y(Align::Center);
    let crumbs = gestures(crumbs).on_press(move |shell: &mut MainShell, _, _| {
        shell.dispatch(Message::AddressEditingRequested(pane));
    });
    // 点空白处是去改字，指针和输入框里一样。
    with_pointer(PointerShape::Text, crumbs).into()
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

/// 打开设置窗口。
pub(super) fn settings_button(shell: &MainShell) -> Element<MainShell> {
    tooltip(
        icon_button(shell.pictures.symbol(IconSymbol::Settings))
            .on_press(|shell: &mut MainShell| shell.dispatch(Message::SettingsOpened)),
        tr!("Settings"),
    )
    .into()
}

#[cfg(test)]
#[path = "toolbar_tests.rs"]
mod tests;
