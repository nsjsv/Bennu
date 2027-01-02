//! 「右键菜单」：挑一个菜单，照它弹出来的样子列出来，直接在上面改。最上面是那排横按钮（文件、空白处的菜单才有）：把下面的
//! 一项往上拖进来，或者点它的图钉；横着拖换先后，拖出去拿掉。下面各项拖着换顺序，眼睛开关显示不显示，组（收着几项的那种）
//! 点开在它下面展开成员。最下面恢复默认（先问一声）。

use bennu_theme::icons::IconSymbol;
use tondo_ui::{
    button, carry_area, checkbox, column, come_and_go, container, icon, icon_button, layers,
    menu_button_grid, pull_grid, reorder, row, rule, space, swap, switch, text, tooltip, unfold,
    Align, Corner, Edges, Element, Icon, Landing, Pull, Reorder, TextSize, Tone,
};

use super::chrome::page;
use super::snapshot::Page;
use crate::app::FileBrowser;
use crate::drag_grip::drag_grip;
use crate::model::{
    ContextMenuSettingsPage, ContextMenuSettingsRow, FileAreaMenuItem, MenuButtons, Message,
    SettingsReset, CONTEXT_MENU_SETTINGS_PAGES,
};
use crate::tondo_windows::app::{LiftedButton, WindowsApp};
use crate::tondo_windows::page::{group, inset, setting, trailing_setting, Choices, Note};

/// 菜单多宽、一项多高、菜单底下的影子多软（逻辑像素，影子和弹出的菜单一样）。
const MENU_WIDTH: f32 = 360.0;
const ITEM_HEIGHT: f32 = 38.0;
const MENU_SHADOW: f32 = 12.0;
/// 组的成员往里缩多少。
const MEMBER_INDENT: f32 = 24.0;
/// 菜单四周留多少；横按钮那一排两头再留多少，头一个图标和下面各行的把手竖着对齐。
const PANEL_PADDING: f32 = 6.0;
const STRIP_INSET: f32 = 2.0;
/// 横按钮一行多宽；图标多大、离格子的顶多远。
const STRIP_WIDTH: f32 = MENU_WIDTH - 2.0 * (PANEL_PADDING + STRIP_INSET);
const BUTTON_ICON: f32 = 18.0;
const BUTTON_PADDING: f32 = 8.0;
/// 右键能展开的，图标右下角的小箭头多大。
const BUTTON_MARK: f32 = 8.0;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ContextMenusPage {
    menu: ContextMenuSettingsPage,
    menus: Choices<ContextMenuSettingsPage>,
    /// 最上面那排横按钮；没有这一排的菜单没有。
    buttons: Option<MenuButtons>,
    faces: ButtonFaces,
    rows: Vec<MenuRow>,
    /// 点开的组和它的成员。
    expanded: Option<(FileAreaMenuItem, Vec<MenuRow>)>,
}

/// 横按钮长什么样。
#[derive(Clone, Debug, PartialEq)]
struct ButtonFaces {
    /// 图标下面写不写名字。
    named: bool,
    /// 右键能展开的那几项。
    unfolding: Vec<FileAreaMenuItem>,
}

#[derive(Clone, Debug, PartialEq)]
struct MenuRow {
    row: ContextMenuSettingsRow,
    /// 搜索类型筛选那页本身是勾选的菜单：各项现在勾着没有。
    checked: Option<bool>,
}

/// 列出来的是哪一串：菜单的一级行，还是点开的那一组的成员。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowList {
    TopLevel,
    Members,
}

impl ContextMenusPage {
    pub(super) fn of(browser: &FileBrowser) -> Self {
        let menu = browser.context_menu_settings_page;
        let preferences = &browser.user_config().context_menus;
        let checked = entry_types_checked(browser, menu);
        let rows = preferences
            .settings_rows(menu)
            .into_iter()
            .enumerate()
            .map(|(index, row)| MenuRow {
                checked: checked
                    .as_ref()
                    .and_then(|checked| checked.get(index).copied()),
                row,
            })
            .collect();
        let expanded = browser.context_menu_preview_expansion.map(|anchor| {
            let members = preferences
                .settings_member_rows(menu, anchor)
                .into_iter()
                .map(|row| MenuRow { row, checked: None })
                .collect();
            (anchor, members)
        });
        Self {
            menu,
            menus: Choices::new(CONTEXT_MENU_SETTINGS_PAGES, |menu| menu.label(), &menu),
            buttons: preferences.buttons(menu).cloned(),
            faces: ButtonFaces {
                named: preferences.button_names,
                unfolding: preferences.unfolding_buttons(menu),
            },
            rows,
            expanded,
        }
    }

    pub(super) fn menu(&self) -> ContextMenuSettingsPage {
        self.menu
    }

    pub(super) fn view(&self, app: &WindowsApp) -> Element<WindowsApp> {
        let menu = self.menu;
        let mut top = vec![setting(
            tr!("Menu"),
            None,
            self.menus
                .dropdown(Message::ContextMenuSettingsPageSelected),
        )];
        let mut preview: Vec<Element<WindowsApp>> = Vec::new();
        let mut parts: Vec<Element<WindowsApp>> = Vec::new();
        if let Some(buttons) = &self.buttons {
            top.push(trailing_setting(
                tr!("Show names under the buttons"),
                None,
                switch(String::new(), self.faces.named).on_toggle(|app: &mut WindowsApp, named| {
                    app.send(Message::ContextMenuButtonNamesToggled(named));
                }),
            ));
            preview.push(self.button_strip(app, buttons));
            preview.push(container(rule()).padding(Edges::symmetric(4.0, 8.0)).into());
            parts.push(
                Note::Hint(tr!(
                    "Drag an item to the top to make it a button. Drag a button out to remove it."
                ))
                .view(),
            );
        }
        preview.push(self.list(app, RowList::TopLevel).into());
        parts.push(panel(column(preview).width(tondo_ui::fill()).into()));
        let reset = button(tr!("Restore defaults")).on_press(move |app: &mut WindowsApp| {
            app.send(Message::SettingsResetRequested(SettingsReset::ContextMenu(
                menu,
            )));
        });
        let edited = swap(Element::from(column(parts).gap(12.0)).key(menu));
        page(
            app,
            vec![group(None, top), inset(column![edited, reset].gap(16.0))],
        )
    }

    /// 最上面的横按钮，照菜单里的样子排。正拖着一项经过时，排成松手以后的样子。
    fn button_strip(&self, app: &WindowsApp, buttons: &MenuButtons) -> Element<WindowsApp> {
        let menu = self.menu;
        let named = self.faces.named;
        let shown = match landing(app, buttons, named) {
            Some(landed) => landed,
            None => buttons.clone(),
        };
        let cells = shown.items().iter();
        let cells = cells.map(|item| self.faces.of(app, *item).key(*item));
        let grid = menu_button_grid(named, shown.items().len(), STRIP_WIDTH);
        let (items, before) = (shown.items().to_vec(), buttons.clone());
        let strip = pull_grid(cells.collect(), grid).on_pull(
            {
                let (faces, items) = (self.faces.clone(), items.clone());
                move |app: &WindowsApp, slot| faces.of(app, items[slot])
            },
            move |app: &mut WindowsApp, slot, pull| {
                let item = items[slot];
                let landed = landing(app, &before, named);
                match pull {
                    Pull::At(..) => app.lift_menu_button(item),
                    Pull::Back => app.lifted_button = None,
                    Pull::Dropped => {
                        app.lifted_button = None;
                        // 拖出去在哪松手都是拿掉。
                        let left = landed.clone().unwrap_or_else(|| before.without(item));
                        if left != before {
                            app.set_menu_buttons(menu, left);
                        }
                    }
                }
                match landed {
                    Some(_) => Landing::Refused,
                    None => Landing::Taken,
                }
            },
        );
        let hint = shown.items().is_empty().then(|| {
            text(tr!("Drag an item up here"))
                .size(TextSize::Caption)
                .tone(Tone::Muted)
                .into()
        });
        let empty = container(come_and_go(hint))
            .center()
            .width(tondo_ui::fill())
            .height(ITEM_HEIGHT);
        let strip = container(strip).padding(Edges::symmetric(0.0, STRIP_INSET));
        carry_area(
            layers(vec![empty.into(), strip.into()]).width(tondo_ui::fill()),
            |app: &mut WindowsApp, over| {
                if let Some(lifted) = &mut app.lifted_button {
                    lifted.over = over;
                }
            },
        )
    }

    fn rows_of(&self, list: RowList) -> &[MenuRow] {
        match (list, &self.expanded) {
            (RowList::TopLevel, _) => &self.rows,
            (RowList::Members, Some((_, members))) => members,
            (RowList::Members, None) => &[],
        }
    }

    /// 成员没有的时候：组刚收起来，还在往回缩的那一下松的手。
    fn rows_of_mut(&mut self, list: RowList) -> Option<&mut Vec<MenuRow>> {
        match list {
            RowList::TopLevel => Some(&mut self.rows),
            RowList::Members => self.expanded.as_mut().map(|(_, members)| members),
        }
    }

    /// 拖着换先后的一串；有横按钮的菜单里，往上拖出去就是要放成按钮。
    fn list(&self, app: &WindowsApp, list: RowList) -> Reorder<WindowsApp> {
        let menu = self.menu;
        let rows = self.rows_of(list);
        let shown = rows
            .iter()
            .map(|each| self.item(app, each, list).key(each.row.label.as_str()));
        let entries: Vec<usize> = rows.iter().map(|each| each.row.entry_index).collect();
        let shown = reorder(shown.collect()).on_move(move |app: &mut WindowsApp, from, to| {
            // 先在自己手里挪好，松手的那一帧就是新顺序，不等主窗口交回来。
            app.adjust(|page| {
                let Page::ContextMenus(page) = page else {
                    return;
                };
                if let Some(rows) = page.rows_of_mut(list) {
                    let moved = rows.remove(from);
                    rows.insert(to, moved);
                }
            });
            app.send(Message::ContextMenuSettingsItemMoved {
                page: menu,
                from: entries[from],
                to: entries[to],
            });
        });
        let Some(buttons) = self.buttons.clone() else {
            return shown;
        };
        let named = self.faces.named;
        let liftable: Vec<Option<FileAreaMenuItem>> =
            rows.iter().map(|each| each.row.button).collect();
        let faces: Vec<MenuRow> = rows.to_vec();
        shown.on_pull(
            move |app: &WindowsApp, index| row_face(app, &faces[index]).into(),
            move |app: &mut WindowsApp, index, pull| {
                let Some(item) = liftable[index] else {
                    return Landing::Refused;
                };
                match pull {
                    Pull::At(..) => app.lift_menu_button(item),
                    Pull::Back => app.lifted_button = None,
                    Pull::Dropped => {
                        let landed = landing(app, &buttons, named);
                        app.lifted_button = None;
                        if let Some(landed) = landed {
                            app.set_menu_buttons(menu, landed);
                        }
                    }
                }
                let lands = app.lifted_button.as_ref();
                match lands.is_some_and(|lifted| lifted.over.is_some()) {
                    true => Landing::Taken,
                    false => Landing::Refused,
                }
            },
        )
    }

    /// 菜单里的一项，照菜单里的样子：拖的把手、图标或勾选框、名字，组的 ›，图钉（放成横按钮），最右边眼睛。组点开了
    /// 成员在下面展开。
    fn item(&self, app: &WindowsApp, each: &MenuRow, list: RowList) -> Element<WindowsApp> {
        let entry = &each.row;
        let menu = self.menu;
        let open = entry.group_anchor.is_some()
            && self.expanded.as_ref().map(|(anchor, _)| *anchor) == entry.group_anchor;
        let mut parts: Vec<Element<WindowsApp>> = vec![row_face(app, each).into()];
        if let Some(anchor) = entry.group_anchor {
            let (chevron, says) = match open {
                true => (Icon::ChevronDown, tr!("Hide what is inside")),
                false => (Icon::ChevronRight, tr!("Show what is inside")),
            };
            let chevron = icon_button(chevron).on_press(move |app: &mut WindowsApp| {
                app.send(Message::ContextMenuPreviewExpansionChanged(
                    (!open).then_some(anchor),
                ));
            });
            parts.push(tooltip(chevron, says).into());
        }
        if let (Some(item), Some(buttons)) = (entry.button, &self.buttons) {
            parts.push(pin(app, menu, buttons, item));
        }
        let (eye, says) = match entry.visible {
            true if entry.locked => (IconSymbol::Eye, tr!("Always in the menu")),
            true => (IconSymbol::Eye, tr!("Hide from the menu")),
            false => (IconSymbol::EyeOff, tr!("Show in the menu")),
        };
        let mut eye = icon_button(app.symbol(eye));
        if !entry.locked {
            let index = entry.entry_index;
            eye = eye.on_press(move |app: &mut WindowsApp| {
                app.send(Message::ContextMenuSettingsItemToggled { page: menu, index });
            });
        }
        parts.push(tooltip(eye, says).into());
        let line = container(row(parts).align(Align::Center))
            .padding(Edges {
                left: 10.0,
                right: 2.0,
                ..Edges::ZERO
            })
            .align_y(Align::Center)
            .height(ITEM_HEIGHT)
            .width(tondo_ui::fill());
        // 点开了成员的组亮着，和真菜单里开着子菜单的那一行一样。
        let line = match open {
            true => line.background(Tone::High).corner(Corner::Inner),
            false => line,
        };
        if list == RowList::Members || entry.group_anchor.is_none() {
            return line.into();
        }
        let members = open.then(|| {
            container(self.list(app, RowList::Members))
                .padding(Edges {
                    left: MEMBER_INDENT,
                    ..Edges::ZERO
                })
                .into()
        });
        column![line, unfold(members)]
            .width(tondo_ui::fill())
            .into()
    }
}

impl WindowsApp {
    /// 横按钮改成这几个：先在自己手里改好，松手的那一帧就是新的，不等主窗口交回来。
    fn set_menu_buttons(&mut self, menu: ContextMenuSettingsPage, buttons: MenuButtons) {
        self.adjust(|page| {
            if let Page::ContextMenus(page) = page {
                page.buttons = Some(buttons.clone());
            }
        });
        self.send(Message::ContextMenuButtonsChanged {
            page: menu,
            buttons,
        });
    }

    /// 把一项从下面拖了起来。拖的是点开的组时收起来：跟着指针走的只有它那一行。
    fn lift_menu_button(&mut self, item: FileAreaMenuItem) {
        if self.lifted_button.is_some() {
            return;
        }
        self.lifted_button = Some(LiftedButton { item, over: None });
        let mut folds = false;
        self.adjust(|page| {
            if let Page::ContextMenus(page) = page {
                folds = page
                    .expanded
                    .take_if(|(anchor, _)| *anchor == item)
                    .is_some();
            }
        });
        if folds {
            self.send(Message::ContextMenuPreviewExpansionChanged(None));
        }
    }
}

/// 拖着的一项这时松手，横按钮会变成哪几个；没拖到那一排上时没有。
fn landing(app: &WindowsApp, buttons: &MenuButtons, named: bool) -> Option<MenuButtons> {
    let lifted = app.lifted_button.as_ref()?;
    let (x, y) = lifted.over?;
    let count = buttons.with(lifted.item, 0).items().len();
    let grid = menu_button_grid(named, count, STRIP_WIDTH);
    Some(buttons.with(lifted.item, grid.slot_at(x - STRIP_INSET, y)))
}

impl ButtonFaces {
    /// 一格横按钮，照菜单里的样子：图标在上，名字在下（能不写），右键能展开的图标旁边有个小箭头。
    fn of(&self, app: &WindowsApp, item: FileAreaMenuItem) -> Element<WindowsApp> {
        let name = self.named.then(|| {
            let name = text(item.button_name().unwrap_or_else(|| item.label()))
                .size(TextSize::Caption)
                .tone(Tone::Muted)
                .align(Align::Center)
                .width(tondo_ui::fill());
            container(name).padding(Edges::symmetric(0.0, 4.0)).into()
        });
        let mark: Element<WindowsApp> = match self.unfolding.contains(&item) {
            true => icon(Icon::ChevronDown)
                .size(BUTTON_MARK)
                .tone(Tone::Muted)
                .into(),
            false => space(BUTTON_MARK, BUTTON_MARK).into(),
        };
        // 左边空出一样宽，图标还在正中。
        let sign = row(vec![
            space(BUTTON_MARK, BUTTON_MARK).into(),
            icon(app.symbol(item.icon())).size(BUTTON_ICON).into(),
            mark,
        ])
        .align(Align::End);
        let face = column![sign, unfold(name).gap(3.0)]
            .align(Align::Center)
            .width(tondo_ui::fill());
        let face = container(face)
            .padding(Edges::symmetric(BUTTON_PADDING, 0.0))
            .width(tondo_ui::fill());
        tooltip(face, item.label()).into()
    }
}

/// 一项的把手、图标（或勾选框）、名字：拖出这一列时跟着指针走的就是这些。藏起来的整行淡下去。
fn row_face(app: &WindowsApp, each: &MenuRow) -> tondo_ui::Stack<WindowsApp> {
    let entry = &each.row;
    let tone = match entry.visible {
        true => Tone::Text,
        false => Tone::Faint,
    };
    let sign = match each.checked {
        Some(checked) => checkbox(String::new(), checked).into(),
        None => icon(app.symbol(entry.icon)).size(16.0).tone(tone).into(),
    };
    row(vec![
        drag_grip(app.symbol(IconSymbol::GripVertical), 18.0),
        sign,
        text(entry.label.clone())
            .tone(tone)
            .width(tondo_ui::fill())
            .into(),
    ])
    .gap(10.0)
    .align(Align::Center)
    .width(tondo_ui::fill())
}

/// 图钉：不方便拖的，点一下放到最上面当横按钮、再点拿掉。
fn pin(
    app: &WindowsApp,
    menu: ContextMenuSettingsPage,
    buttons: &MenuButtons,
    item: FileAreaMenuItem,
) -> Element<WindowsApp> {
    let pinned = buttons.contains(item);
    let pin = icon_button(app.symbol(IconSymbol::Pin)).toggled(pinned);
    let (after, hint) = match pinned {
        true => (buttons.without(item), tr!("Take off the top")),
        false => (
            buttons.with(item, buttons.items().len()),
            tr!("Put on top as a button"),
        ),
    };
    let pin = pin.on_press(move |app: &mut WindowsApp| app.set_menu_buttons(menu, after.clone()));
    tooltip(pin, hint).into()
}

/// 弹出菜单那样的一块：浮层的底色和一圈软影子，不描边（「面扁平，不勾边」）。
fn panel(content: Element<WindowsApp>) -> Element<WindowsApp> {
    container(content)
        .padding(Edges::all(PANEL_PADDING))
        .background(Tone::Popover)
        .shadow(MENU_SHADOW)
        .corner(Corner::Popover)
        .width(MENU_WIDTH)
        .into()
}

/// 搜索类型筛选菜单本体是勾选行：要每项现在的勾选（有搜索开着时）。
fn entry_types_checked(browser: &FileBrowser, menu: ContextMenuSettingsPage) -> Option<Vec<bool>> {
    if menu != ContextMenuSettingsPage::SearchEntryTypes {
        return None;
    }
    let selected = &browser.active_search()?.filters.selected_entry_types;
    Some(
        browser
            .user_config()
            .context_menus
            .search_entry_types
            .entries
            .iter()
            .map(|entry| selected.contains(&entry.item))
            .collect(),
    )
}
