//! 摆工具栏：编辑时栏上的各项按住能拖（右键动作、设备换图标），拖着的项要落进来的地方让出一格；文件区、侧栏
//! 压暗，点了没反应，文件区中间一个面板列着能放的项；跟着指针走一个影子。编辑到哪、拖着什么、落在哪都在
//! 状态机里（`app::toolbar_editing`），这里只画、报指针。

use bennu_theme::icons::IconSymbol;
use bennu_theme::window_controls::SidebarStyle;
use bennu_tondo::rail::{rail_margin, RAIL_CORNER};
use tondo_ui::{
    button, column, come_and_go, container, drop_row, fill, gestures, icon, icon_button, image,
    item, layers, pages, paragraph, row, scroll, see_through, space, text, text_input, tooltip,
    wrap, Align, ButtonStyle, Corner, Edges, Element, TextSize, Tone, Yields,
};

use super::tabs::pointer_at;
use super::toolbar::{is_button, item_element, spaced, yields};
use super::MainShell;
use crate::app::toolbar::{ToolbarMessage, ACTION_ICON, TOOLBAR_ICON_SIZE};
use crate::app::toolbar_editing::{
    ToolbarDrag, ToolbarDragOrigin, ToolbarDropTarget, ToolbarEditing, ToolbarEditingMessage,
};
use crate::app::toolbar_icons::ToolbarGlyph;
use crate::app::toolbar_palette::{element_entry, entry_matches, palette_sections, PaletteEntry};
use crate::model::Message;
use crate::toolbar::{
    RowItems, StripEditing, ToolbarBar, ToolbarIcon, ToolbarItem, EDITING_FLEXIBLE_SPACE_MIN_WIDTH,
    EDITING_SEPARATOR_WIDTH, PICKABLE_SYMBOLS,
};
use crate::view::keyboard_status;

/// 面板尽量大（2026-12-07 用户：「窗口可看到的内容太少了」）：一行放得下 7 格，高到文件区放得下为止。
const PALETTE_WIDTH: f32 = 720.0;
const PALETTE_MAX_HEIGHT: f32 = 720.0;
const TILE_WIDTH: f32 = 84.0;
const TILE_ICON_BOX: f32 = 32.0;
/// 名字最多两行（「在新标签页打开」「用选中项新建文件夹」都要两行）。
const TILE_LABEL_HEIGHT: f32 = 32.0;
const TILE_GAP: f32 = 4.0;
/// 栏上一格多高：分隔、弹性空白、拖着的影子照它。
const SLOT_HEIGHT: f32 = 32.0;
const CHOICE_SIZE: f32 = 40.0;
const CHOICE_ICON_SIZE: f32 = 20.0;

/// 编辑时的一行栏：照布局排，拖起的那项不画，拖着的项要落进来的地方留一格；拖着经过时报落在哪。空着的底部条、
/// 下面那条加第二行的空行写一句「拖到这里」。
pub(super) fn editing_strip(
    shell: &MainShell,
    editing: &ToolbarEditing,
    bar: ToolbarBar,
    strip: u8,
    slots: &[(Option<usize>, ToolbarItem)],
    row_items: &RowItems,
) -> Element<MainShell> {
    let browser = &shell.browser;
    let drag = editing.dragging();
    let lifted = drag
        .and_then(ToolbarDrag::lifted_from)
        .filter(|(lifted_bar, _)| *lifted_bar == bar)
        .map(|(_, index)| index);
    let lands_in = row_items.lands_in();
    let strip_editing = StripEditing { lifted };
    let position_without_lifted =
        |index: usize| index - usize::from(lifted.is_some_and(|lifted| lifted < index));
    let mut gap = drag.and_then(|drag| {
        let target = drag
            .target
            .filter(|target| target.bar == bar && target.row == lands_in)?;
        Some((target.index, browser.toolbar_item_drag_width(&drag.item)))
    });
    let mut children: Vec<(Element<MainShell>, Yields)> = Vec::new();
    // 每个子控件是布局里的第几项（让出的空位、提示不是）：拖着经过时按它换算落点。
    let mut shown: Vec<Option<usize>> = Vec::new();
    // 哪些连成一组：让出的空位跟拖着的那一项，拖起来的不占地方，算按钮才不把两边断开。
    let mut buttons: Vec<bool> = Vec::new();
    let gap_joins = drag.is_some_and(|drag| is_button(&drag.item));
    // 各项按布局下标认（让出的空位插进来、拖起的那项变没，别的项还是原来那个节点）。
    for (position, (index, item)) in slots.iter().enumerate() {
        if !row_items.holds(position) || !browser.toolbar_item_present(item) {
            continue;
        }
        if let (Some(index), Some(lifted)) = (*index, lifted) {
            if index == lifted {
                // 拖起的那项不画，但留在树上：按住它的那层还抓着指针，拿掉就收不到后面的拖动和松手。
                let held = carried(
                    see_through(space(0, 0)),
                    ToolbarDragOrigin::Bar { bar, index },
                );
                children.push((Element::from(held).key((false, index)), Yields::Never));
                shown.push(None);
                buttons.push(true);
                continue;
            }
        }
        if let Some((at, width)) = gap {
            if index.is_some_and(|index| position_without_lifted(index) >= at) {
                children.push((landing_slot(width), Yields::Never));
                shown.push(None);
                buttons.push(gap_joins);
                gap = None;
            }
        }
        // 临时叫出来的（不在布局里）按位置认。
        let key = index.map_or((true, position), |index| (false, index));
        children.push((
            placed_item(shell, bar, *index, item).key(key),
            editing_yields(item),
        ));
        shown.push(*index);
        buttons.push(is_button(item));
    }
    if let Some((_, width)) = gap {
        children.push((landing_slot(width), Yields::Never));
        shown.push(None);
        buttons.push(gap_joins);
    } else if shown.iter().all(Option::is_none) {
        let hint = match row_items {
            RowItems::NewRow => Some(tr!("Drop items here to add a second row")),
            RowItems::All | RowItems::Span { .. } if bar == ToolbarBar::Bottom => {
                Some(tr!("Drop items here"))
            }
            RowItems::All | RowItems::Span { .. } => None,
        };
        if let Some(hint) = hint {
            let hint = text(hint)
                .size(TextSize::Caption)
                .tone(Tone::Muted)
                .align(Align::Center)
                .width(fill());
            children.push((hint.into(), Yields::Rest(0.0)));
            shown.push(None);
            buttons.push(false);
        }
    }
    let strip = drop_row(children, move |shell: &mut MainShell, before| {
        // 落点按第几个子控件比：中线在指针左边的有 `before` 个。
        let laid = shown
            .iter()
            .enumerate()
            .filter_map(|(position, index)| index.map(|index| (index, position as f32 + 0.5)));
        let index = strip_editing.drop_index(laid, before as f32);
        editing_message(
            shell,
            ToolbarEditingMessage::DropTargetMoved(ToolbarDropTarget {
                bar,
                strip,
                row: lands_in,
                index,
            }),
        );
    })
    .on_left(move |shell: &mut MainShell| {
        editing_message(shell, ToolbarEditingMessage::DropTargetLeft { bar, strip });
    });
    // 描一圈强调色：一眼看出这条现在能摆。
    container(spaced(strip.height(fill()), bar, buttons))
        .padding(Edges::symmetric(0.0, 4.0))
        .border(Tone::Accent, 1.5)
        .corner(Corner::Control)
        .width(fill())
        .height(fill())
        .into()
}

/// 拖着的项要落进来的地方让出的一格。
fn landing_slot(width: f32) -> Element<MainShell> {
    Element::from(space(width, SLOT_HEIGHT)).key("gap")
}

/// 摆的时候一项都不收；弹性空白画了出来，和地址栏平分剩下的。
fn editing_yields(item: &ToolbarItem) -> Yields {
    match item {
        ToolbarItem::FlexibleSpace => Yields::Rest(EDITING_FLEXIBLE_SPACE_MIN_WIDTH),
        item if is_button(item) => Yields::Never,
        item => yields(item, true),
    }
}

/// 栏上的一项：平时太细的分隔、看不见的弹性空白、空着的键盘状态画出来，其余照常画但按不到，按住拖的是它这一格。
/// 临时叫出来的地址栏、搜索框（不在布局里）拖不了。
fn placed_item(
    shell: &MainShell,
    bar: ToolbarBar,
    index: Option<usize>,
    item: &ToolbarItem,
) -> Element<MainShell> {
    let look = match item {
        ToolbarItem::Separator => separator_mark(),
        ToolbarItem::FlexibleSpace => flexible_space_mark(shell),
        ToolbarItem::KeyboardStatus => {
            text(keyboard_status(&shell.browser).unwrap_or_else(|| tr!("Keyboard Status")))
                .size(TextSize::Caption)
                .tone(Tone::Muted)
                .into()
        }
        other => item_element(shell, other),
    };
    let Some(index) = index else {
        return look;
    };
    carried(see_through(look), ToolbarDragOrigin::Bar { bar, index })
        .on_secondary_press(move |shell: &mut MainShell, _, _| {
            editing_message(
                shell,
                ToolbarEditingMessage::IconChoiceRequested { bar, index },
            );
        })
        .into()
}

/// 按住就从 `origin` 拖起：拖过激活距离才算拖起来，之前松手只是点了一下（状态机按指针量）。
fn carried(
    content: Element<MainShell>,
    origin: ToolbarDragOrigin,
) -> tondo_ui::Gestures<MainShell> {
    gestures(content)
        .carries()
        .in_window()
        .on_press(move |shell: &mut MainShell, x, y| {
            editing_message(shell, ToolbarEditingMessage::DragStarted(origin.clone()));
            pointer_at(shell, x, y);
        })
        .on_drag(pointer_at)
        .on_release(|shell: &mut MainShell| {
            shell.dispatch(Message::PointerDropped);
        })
}

/// 编辑时的分隔：一条圆头灰竖线。
fn separator_mark() -> Element<MainShell> {
    container(
        container(space(2.0, 18.0))
            .background(Tone::Muted)
            .corner(Corner::Round),
    )
    .center()
    .width(EDITING_SEPARATOR_WIDTH)
    .height(SLOT_HEIGHT)
    .into()
}

/// 编辑时的弹性空白：一个细边圆角框，中间一个左右箭头，撑满它分到的宽。
fn flexible_space_mark(shell: &MainShell) -> Element<MainShell> {
    container(
        icon(shell.pictures.symbol(IconSymbol::MoveHorizontal))
            .size(14.0)
            .tone(Tone::Muted),
    )
    .center()
    .border(Tone::Outline, 1.0)
    .corner(Corner::Inner)
    .width(fill())
    .height(SLOT_HEIGHT - 4.0)
    .into()
}

/// 侧栏上面的那一层：编辑时压暗、点了没反应。悬浮的侧栏里的内容从窗口顶上排起，压暗的只有面板那一块。
pub(super) fn dimmed_rail(
    shell: &MainShell,
    rail: Element<MainShell>,
    style: SidebarStyle,
) -> Element<MainShell> {
    let corner = match style {
        SidebarStyle::Embedded => Corner::Square,
        SidebarStyle::Floating => RAIL_CORNER,
    };
    let cover = shell.browser.toolbar_editing.as_ref().map(|_| {
        let panel = container(scrim(corner)).padding(Edges {
            top: rail_margin(style),
            ..Edges::ZERO
        });
        vec![panel.into()]
    });
    covered(rail, cover)
}

/// 文件区上面的那一层：编辑时压暗、点了没反应，中间放面板。
pub(super) fn with_palette(shell: &MainShell, files: Element<MainShell>) -> Element<MainShell> {
    let editing = shell.browser.toolbar_editing.as_ref();
    let cover = editing.map(|editing| {
        let palette = container(palette(shell, editing))
            .center()
            .padding(16.0)
            .width(fill())
            .height(fill());
        vec![scrim(Corner::Square), palette.into()]
    });
    covered(files, cover)
}

fn scrim(corner: Corner) -> Element<MainShell> {
    container(space(fill(), fill()))
        .background(Tone::Scrim)
        .corner(corner)
        .into()
}

/// `cover` 淡入淡出；没有时也占着一层，一直在描述里：下面的列表、侧栏不因为它来去重建（滚动位置、焦点都还在）。
fn covered(
    content: Element<MainShell>,
    cover: Option<Vec<Element<MainShell>>>,
) -> Element<MainShell> {
    let cover = cover.map(|parts| layers(parts).width(fill()).height(fill()).into());
    layers(vec![content, come_and_go(cover).into()])
        .width(fill())
        .height(fill())
        .into()
}

/// 中间的面板：能放的项一组组排着，上面按名字筛；右键动作、设备时换成更改图标页，大小不变。
fn palette(shell: &MainShell, editing: &ToolbarEditing) -> Element<MainShell> {
    let (depth, page) = match &editing.icon_choice {
        Some(item) => (1, icon_chooser(shell, item)),
        None => (0, palette_items(shell, editing)),
    };
    let page = container(page).padding(24.0).width(fill()).height(fill());
    container(pages(depth, Element::from(page).key(depth)))
        .background(Tone::Popover)
        .border(Tone::Outline, 1.0)
        .corner(Corner::Panel)
        .shadow(16.0)
        .width(PALETTE_WIDTH)
        .height(fill())
        .max_height(PALETTE_MAX_HEIGHT)
        .into()
}

fn palette_items(shell: &MainShell, editing: &ToolbarEditing) -> Element<MainShell> {
    let browser = &shell.browser;
    let needle = editing.filter.trim().to_lowercase();
    let layout = &browser.user_config().toolbars;
    let mut groups: Vec<Element<MainShell>> = Vec::new();
    for section in palette_sections(browser) {
        let tiles: Vec<Element<MainShell>> = section
            .entries
            .into_iter()
            .filter(|entry| entry_matches(&entry.label, &needle))
            .map(|entry| {
                let placed = !entry.item.repeatable() && layout.contains(&entry.item);
                palette_tile(shell, entry, placed)
            })
            .collect();
        if tiles.is_empty() {
            continue;
        }
        groups.push(
            column![
                text(section.title)
                    .size(TextSize::Caption)
                    .weight(tondo::FontWeight::Bold)
                    .tone(Tone::Muted),
                wrap(tiles).gap(TILE_GAP).line_gap(TILE_GAP),
            ]
            .gap(6.0)
            .into(),
        );
    }
    let filter = text_input(editing.filter.as_str())
        .icon(shell.pictures.symbol(IconSymbol::Search))
        .placeholder(tr!("Find an item"))
        .on_change(|shell: &mut MainShell, filter| {
            editing_message(shell, ToolbarEditingMessage::FilterChanged(filter));
        })
        // 筛选框吃掉的 Esc 照样一层层退：状态机认的是这个键，照它按下时那样交过去。
        .on_cancel(|shell: &mut MainShell| {
            let escape =
                bennu_ui_types::keyboard::Key::Named(bennu_ui_types::keyboard::key::Named::Escape);
            shell.dispatch(Message::KeyboardKeyPressed {
                key: escape.clone(),
                modified_key: escape,
                modifiers: bennu_ui_types::keyboard::Modifiers::empty(),
            });
        })
        .width(fill());
    // 恢复默认：同一颗按钮两段式，第一次变红待确认，再点一次才恢复。
    let reset = if editing.reset_confirmation {
        button(tr!("Click Again to Reset"))
            .style(ButtonStyle::Danger)
            .on_press(|shell: &mut MainShell| {
                editing_message(shell, ToolbarEditingMessage::ResetConfirmed);
            })
    } else {
        button(tr!("Restore defaults")).on_press(|shell: &mut MainShell| {
            editing_message(shell, ToolbarEditingMessage::ResetRequested);
        })
    };
    let done = button(tr!("Done"))
        .style(ButtonStyle::Primary)
        .on_press(|shell: &mut MainShell| {
            editing_message(shell, ToolbarEditingMessage::Finished);
        });
    column![
        text(tr!("Customize Toolbars")).size(TextSize::Title),
        paragraph(tr!(
            "Drag items onto the bars at the top or bottom; drag one off a bar to remove it. Buttons next to each other join into one group, and a separator between them splits it. Right-click an action or device on a bar to change its icon."
        ))
        .size(TextSize::Caption)
        .tone(Tone::Muted)
        .width(fill()),
        filter,
        scroll(column(groups).gap(14.0).width(fill()))
            .height(fill())
            .flush(),
        row![reset, space(fill(), 0), done].align(Align::Center),
    ]
    .gap(12.0)
    .height(fill())
    .into()
}

/// 一格：上面圆角底槽里放图标，下面名字。已经放进栏的淡掉、拖不起来（分隔、弹性空白总能拖）。
fn palette_tile(shell: &MainShell, entry: PaletteEntry, placed: bool) -> Element<MainShell> {
    let tone = if placed { Tone::Faint } else { Tone::Text };
    // 已经放进栏的底槽也淡下去，不光字、图标是淡的。
    let icon_box = container(glyph(shell, &entry.icon, tone, TOOLBAR_ICON_SIZE))
        .center()
        .background(if placed { Tone::Card } else { Tone::High })
        .corner(Corner::Control)
        .width(TILE_ICON_BOX)
        .height(TILE_ICON_BOX);
    let label = container(
        paragraph(entry.label.clone())
            .size(TextSize::Caption)
            .tone(if placed { Tone::Faint } else { Tone::Text })
            .align(Align::Center)
            .width(fill()),
    )
    .width(fill())
    .height(TILE_LABEL_HEIGHT);
    let tile = container(
        column![icon_box, label]
            .gap(6.0)
            .align(Align::Center)
            .width(fill()),
    )
    .padding(Edges::symmetric(8.0, 4.0))
    .corner(Corner::Row)
    .width(TILE_WIDTH);
    if placed {
        return tooltip(tile, tr!("Already in a toolbar")).into();
    }
    tooltip(
        carried(item(tile).into(), ToolbarDragOrigin::Palette(entry.item)),
        entry.label,
    )
    .into()
}

/// 动作、设备的图标：换过图片的画图片，还没解好先画动作的图标。
fn glyph(shell: &MainShell, glyph: &ToolbarGlyph, tone: Tone, size: f32) -> Element<MainShell> {
    let symbol = |symbol| {
        icon(shell.pictures.symbol(symbol))
            .size(size)
            .tone(tone)
            .into()
    };
    match glyph {
        ToolbarGlyph::Symbol(name) => symbol(*name),
        ToolbarGlyph::Picture(handle) => shell.picture(handle).map_or_else(
            || symbol(ACTION_ICON),
            |picture| image(picture).width(size).height(size).into(),
        ),
    }
}

/// 更改图标页：第一格是默认图标，换过图片时第二格是那张图，后面是能挑的内置图标；用着的那格描一圈强调色。
/// 点一格就换上、回到项目列表。
fn icon_chooser(shell: &MainShell, item: &ToolbarItem) -> Element<MainShell> {
    let browser = &shell.browser;
    let default = browser.custom_icon_default(item);
    let current = browser.user_config().toolbar_icons.get(item);
    let change = |icon: Option<ToolbarIcon>| {
        let item = item.clone();
        move |shell: &mut MainShell| {
            editing_message(
                shell,
                ToolbarEditingMessage::IconChanged {
                    item: item.clone(),
                    icon: icon.clone(),
                },
            );
        }
    };
    let mut choices: Vec<Element<MainShell>> = vec![tooltip(
        choice(shell, &ToolbarGlyph::Symbol(default), current.is_none()).on_press(change(None)),
        tr!("Default Icon"),
    )
    .into()];
    if let Some(ToolbarIcon::Picture(_)) = current {
        choices.push(choice(shell, &browser.toolbar_glyph(item, default), true).into());
    }
    choices.extend(PICKABLE_SYMBOLS.iter().map(|(symbol, _)| {
        let icon = ToolbarIcon::Symbol(*symbol);
        let chosen = current == Some(&icon);
        choice(shell, &ToolbarGlyph::Symbol(*symbol), chosen)
            .on_press(change(Some(icon)))
            .into()
    }));
    let name = browser
        .toolbar_press(item)
        .map(|press| press.name)
        .unwrap_or_default();
    let picture = item.clone();
    column![
        text(tr!("Change Icon")).size(TextSize::Title),
        text(name).size(TextSize::Caption).tone(Tone::Muted),
        scroll(wrap(choices).gap(6.0).line_gap(6.0))
            .height(fill())
            .flush(),
        row![
            button(tr!("Choose Picture…")).on_press(move |shell: &mut MainShell| {
                editing_message(
                    shell,
                    ToolbarEditingMessage::PictureRequested(picture.clone()),
                );
            }),
            space(fill(), 0),
            button(tr!("Cancel")).on_press(|shell: &mut MainShell| {
                editing_message(shell, ToolbarEditingMessage::IconChoiceClosed);
            }),
        ]
        .align(Align::Center),
    ]
    .gap(12.0)
    .height(fill())
    .into()
}

/// 一格：底槽里一个图标；用着的那格描一圈强调色。当前那张图没有 `on_press`，点了没反应。
fn choice(shell: &MainShell, icon: &ToolbarGlyph, chosen: bool) -> tondo_ui::Item<MainShell> {
    let tone = if chosen { Tone::AccentInk } else { Tone::Text };
    let face = container(glyph(shell, icon, tone, CHOICE_ICON_SIZE))
        .center()
        .background(Tone::High)
        .corner(Corner::Row)
        .width(CHOICE_SIZE)
        .height(CHOICE_SIZE);
    let face = if chosen {
        face.border(Tone::Accent, 1.5)
    } else {
        face
    };
    item(face)
}

/// 跟着指针走的那一项：长得像它在栏里的样子，带一层软阴影；从栏上拖起、拖到栏外时右上角一个「−」，表示松手
/// 就移除。指针穿过它：底下的栏才知道拖到了哪。没在拖时是空的。
pub(super) fn drag_ghost(shell: &MainShell) -> Element<MainShell> {
    let browser = &shell.browser;
    let Some(drag) = browser
        .toolbar_editing
        .as_ref()
        .and_then(ToolbarEditing::dragging)
    else {
        return see_through(space(0, 0));
    };
    let body: Element<MainShell> = match browser.toolbar_press(&drag.item) {
        Some(press) => {
            let symbol = match press.icon {
                ToolbarGlyph::Symbol(symbol) => symbol,
                ToolbarGlyph::Picture(_) => ACTION_ICON,
            };
            icon_button(shell.pictures.symbol(symbol)).into()
        }
        None => stand_in(shell, &drag.item),
    };
    let lifted = container(body)
        .background(Tone::Card)
        .corner(Corner::Control)
        .shadow(10.0);
    let removing = drag.target.is_none() && matches!(drag.origin, ToolbarDragOrigin::Bar { .. });
    let ghost: Element<MainShell> = if removing {
        let badge = container(
            icon(shell.pictures.symbol(IconSymbol::Minus))
                .size(10.0)
                .tone(Tone::Window),
        )
        .center()
        .background(Tone::Danger)
        .corner(Corner::Round)
        .width(14.0)
        .height(14.0);
        layers(vec![
            container(lifted)
                .padding(Edges {
                    top: 6.0,
                    right: 6.0,
                    ..Edges::ZERO
                })
                .into(),
            badge.into(),
        ])
        .align(Align::End)
        .align_y(Align::Start)
        .into()
    } else {
        lifted.into()
    };
    // 指针落在它中间偏上。
    let cursor = browser.cursor_or_origin();
    let width = browser
        .toolbar_item_drag_width(&drag.item)
        .max(EDITING_FLEXIBLE_SPACE_MIN_WIDTH);
    see_through(container(ghost).padding(Edges {
        left: (cursor.x - width / 2.0).max(0.0),
        top: (cursor.y - SLOT_HEIGHT / 2.0).max(0.0),
        ..Edges::ZERO
    }))
}

/// 不是按钮的项被拖着时的样子：画成同样大小的框，写上名字。
fn stand_in(shell: &MainShell, item: &ToolbarItem) -> Element<MainShell> {
    let width = match item {
        ToolbarItem::Separator => return separator_mark(),
        ToolbarItem::FlexibleSpace => EDITING_FLEXIBLE_SPACE_MIN_WIDTH * 2.0,
        other => shell.browser.toolbar_item_drag_width(other),
    };
    let entry = element_entry(item.clone());
    container(
        row![
            glyph(shell, &entry.icon, Tone::Muted, TOOLBAR_ICON_SIZE),
            text(entry.label).size(TextSize::Caption).tone(Tone::Muted),
        ]
        .gap(6.0)
        .align(Align::Center),
    )
    .padding(Edges::symmetric(0.0, 10.0))
    .align_y(Align::Center)
    .background(Tone::High)
    .corner(Corner::Control)
    .width(width)
    .height(SLOT_HEIGHT)
    .into()
}

fn editing_message(shell: &mut MainShell, message: ToolbarEditingMessage) {
    shell.dispatch(Message::Toolbar(ToolbarMessage::Editing(message)));
}
