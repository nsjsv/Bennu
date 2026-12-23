//! 「右键菜单」：挑一个菜单，照它弹出来的样子列出各项；拖着换顺序，眼睛开关显示不显示，组（文件条目
//! 菜单里收着几项的那种）点开看它的成员，像子菜单那样从旁边出来。最下面恢复默认（先问一声）。

use bennu_theme::icons::IconSymbol;
use tondo_ui::{
    button, checkbox, column, container, icon, icon_button, reorder, reveal, row, swap, text,
    Align, Corner, Edges, Element, Tone,
};

use super::chrome::page;
use super::snapshot::Page;
use crate::app::FileBrowser;
use crate::model::{
    ContextMenuSettingsPage, ContextMenuSettingsRow, FileAreaMenuItem, Message, SettingsReset,
    CONTEXT_MENU_SETTINGS_PAGES,
};
use crate::tondo_windows::app::WindowsApp;
use crate::tondo_windows::page::{group, inset, setting, Choices};

/// 菜单多宽、一项多高、菜单底下的影子多软（逻辑像素，影子和弹出的菜单一样）。
const MENU_WIDTH: f32 = 300.0;
const ITEM_HEIGHT: f32 = 38.0;
const MENU_SHADOW: f32 = 12.0;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ContextMenusPage {
    menu: ContextMenuSettingsPage,
    menus: Choices<ContextMenuSettingsPage>,
    rows: Vec<MenuRow>,
    /// 点开的组和它的成员。
    expanded: Option<(FileAreaMenuItem, Vec<MenuRow>)>,
}

#[derive(Clone, Debug, PartialEq)]
struct MenuRow {
    row: ContextMenuSettingsRow,
    /// 搜索类型筛选那页本身是勾选的菜单：各项现在勾着没有。
    checked: Option<bool>,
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
        let expanded = browser
            .context_menu_preview_expansion
            .filter(|_| menu == ContextMenuSettingsPage::FileEntry)
            .map(|anchor| {
                let members = preferences
                    .file_entry_settings_member_rows(anchor)
                    .into_iter()
                    .map(|row| MenuRow { row, checked: None })
                    .collect();
                (anchor, members)
            });
        Self {
            menu,
            menus: Choices::new(CONTEXT_MENU_SETTINGS_PAGES, |menu| menu.label(), &menu),
            rows,
            expanded,
        }
    }

    /// 菜单项用到的图标。
    pub(super) fn symbols(&self) -> impl Iterator<Item = IconSymbol> + '_ {
        let members = self.expanded.iter().flat_map(|(_, members)| members);
        self.rows.iter().chain(members).map(|each| each.row.icon)
    }

    pub(super) fn view(&self, app: &WindowsApp) -> Element<WindowsApp> {
        let menu = self.menu;
        let items = self
            .rows
            .iter()
            .map(|each| self.item(app, each, true))
            .collect();
        let list = reorder(items).on_move(move |app: &mut WindowsApp, from, to| {
            // 先在自己手里挪好，松手的那一帧就是新顺序，不等主窗口交回来。
            app.adjust(|page| {
                if let Page::ContextMenus(page) = page {
                    let moved = page.rows.remove(from);
                    page.rows.insert(to, moved);
                }
            });
            app.send(Message::ContextMenuSettingsItemMoved {
                page: menu,
                from,
                to,
            });
        });
        // 成员那块像子菜单：从旁边滑出来，第一项和点开的那一行对齐；收起时照原样滑回去。
        let members = self.expanded.as_ref().map(|(anchor, members)| {
            let row = self
                .rows
                .iter()
                .position(|each| each.row.group_anchor == Some(*anchor))
                .unwrap_or_default();
            let items = members.iter().map(|each| self.item(app, each, false));
            container(panel(column(items.collect()).into()))
                .padding(Edges {
                    top: row as f32 * ITEM_HEIGHT,
                    ..Edges::ZERO
                })
                .into()
        });
        let panels = row![panel(list.into()), reveal(members).gap(8.0)].align(Align::Start);
        let panels = swap(Element::from(panels).key(menu));
        let reset = button(tr!("Restore defaults")).on_press(move |app: &mut WindowsApp| {
            app.send(Message::SettingsResetRequested(SettingsReset::ContextMenu(
                menu,
            )));
        });
        page(
            app,
            vec![
                group(
                    None,
                    vec![setting(
                        tr!("Menu"),
                        None,
                        self.menus
                            .dropdown(Message::ContextMenuSettingsPageSelected),
                    )],
                ),
                inset(column![panels, reset].gap(16.0)),
            ],
        )
    }

    /// 菜单里的一项，照菜单里的样子：（拖的把手）图标或勾选框、名字，组的 ›，最右边眼睛。藏起来的整行淡下去。
    fn item(&self, app: &WindowsApp, each: &MenuRow, draggable: bool) -> Element<WindowsApp> {
        let entry = &each.row;
        let menu = self.menu;
        let tone = match entry.visible {
            true => Tone::Text,
            false => Tone::Faint,
        };
        let mut parts: Vec<Element<WindowsApp>> = Vec::new();
        if draggable {
            parts.push(
                icon(app.symbol(IconSymbol::GripVertical))
                    .size(14.0)
                    .tone(Tone::Faint)
                    .into(),
            );
        }
        parts.push(match each.checked {
            Some(checked) => checkbox(String::new(), checked).into(),
            None => icon(app.symbol(entry.icon)).size(16.0).tone(tone).into(),
        });
        parts.push(
            text(entry.label.clone())
                .tone(tone)
                .width(tondo_ui::fill())
                .into(),
        );
        let open = entry.group_anchor.is_some_and(|anchor| {
            self.expanded
                .as_ref()
                .is_some_and(|(expanded, _)| *expanded == anchor)
        });
        if let Some(anchor) = entry.group_anchor {
            parts.push(
                icon_button(app.symbol(IconSymbol::ChevronRight))
                    .on_press(move |app: &mut WindowsApp| {
                        app.send(Message::ContextMenuPreviewExpansionChanged(
                            (!open).then_some(anchor),
                        ));
                    })
                    .into(),
            );
        }
        let eye = match entry.visible {
            true => IconSymbol::Eye,
            false => IconSymbol::EyeOff,
        };
        let mut eye = icon_button(app.symbol(eye));
        if !entry.locked {
            let index = entry.entry_index;
            eye = eye.on_press(move |app: &mut WindowsApp| {
                app.send(Message::ContextMenuSettingsItemToggled { page: menu, index });
            });
        }
        parts.push(eye.into());
        let line = row(parts).gap(10.0).align(Align::Center);
        // 点开了成员的组亮着，和真菜单里开着子菜单的那一行一样。
        let line = match open {
            true => container(line).background(Tone::High).corner(Corner::Inner),
            false => container(line),
        };
        line.padding(Edges {
            left: 10.0,
            right: 2.0,
            ..Edges::ZERO
        })
        .align_y(Align::Center)
        .height(ITEM_HEIGHT)
        .width(tondo_ui::fill())
        .into()
    }
}

/// 弹出菜单那样的一块：浮层的底色和一圈软影子，不描边（「面扁平，不勾边」）。
fn panel(content: Element<WindowsApp>) -> Element<WindowsApp> {
    container(content)
        .padding(Edges::all(6.0))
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
