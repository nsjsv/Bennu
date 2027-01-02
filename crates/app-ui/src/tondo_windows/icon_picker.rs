//! 「选择图标」窗口：上面搜索框和类别，中间一格一格的图标，按类别分组，下面「浏览图片…」、取消、选择。单击选中，双击、
//! 回车、「选择」才用它。

use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Duration;

use bennu_theme::icons::IconSymbol;
use file_core::ChosenIcon;
use tondo_ui::{
    blank, button, column, container, delayed, fill, grid, paragraph, progress_ring, row, select,
    space, swap, text, Align, Edges, Element, Length, Selection, TextSize, Tone,
};

use super::app::{close_button, header_row, InputField, SideWindow, WindowsApp, CLOSE_INSET};
use super::page::{Item, Note, ROW_INSET, SHEET_INSET};
use crate::app::icon_picker::{IconPicker, IconPickerMessage, PickableIcons};
use crate::icon_catalog::{IconCatalog, IconCategory, ShownIcons};
use crate::model::{Message, WindowControlSide};

/// 开多大、最小多大（放大前的逻辑像素）。
pub(super) const DEFAULT_SIZE: (u32, u32) = (680, 600);
pub(super) const MIN_SIZE: (u32, u32) = (460, 400);

const ICON: f32 = 48.0;
const PADDING: f32 = 10.0;
const NAME_GAP: f32 = 8.0;
const NAME_LINES: NonZeroUsize = NonZeroUsize::new(2).expect("不是零");
/// 名字那几行一共多高（小字的行高 17）：每格一样高，短名字下面空着。
const NAME_HEIGHT: f32 = 17.0 * NAME_LINES.get() as f32;
const CELL: (f32, f32) = (108.0, 2.0 * PADDING + ICON + NAME_GAP + NAME_HEIGHT);
const CATEGORY_WIDTH: f32 = 160.0;
/// 列图标多半一眨眼就好，过了这么久还没好才转圈。
const PATIENCE: Duration = Duration::from_millis(300);

pub(super) fn view(picker: &IconPicker, app: &WindowsApp) -> Element<WindowsApp> {
    let shown = match &picker.icons {
        PickableIcons::Listing => {
            centered(delayed(progress_ring(None).size(28.0), PATIENCE)).key("在列")
        }
        PickableIcons::Failed(reason) => centered(
            column![
                Note::Error(tr!("Could not list the icons")).view(),
                Note::Error(reason.clone()).view(),
            ]
            .gap(4.0),
        )
        .key("列不出"),
        PickableIcons::Listed(_) if picker.shown.order.is_empty() => blank(
            app.symbol(IconSymbol::Search),
            tr!("No icons found"),
            Vec::new(),
        )
        .key("没有"),
        PickableIcons::Listed(catalog) => icons(picker, catalog).key("图标"),
    };
    let content = container(swap(shown).crossfading())
        .padding(Edges {
            left: SHEET_INSET - ROW_INSET,
            right: SHEET_INSET - ROW_INSET - tondo_ui::SCROLL_GUTTER,
            ..Edges::ZERO
        })
        .width(fill())
        .height(fill());
    container(column![
        header(app),
        tools(picker, app),
        content,
        footer(picker),
    ])
    .background(Tone::Sheet)
    .width(fill())
    .height(fill())
    .into()
}

fn centered(content: impl Into<Item>) -> Item {
    container(content.into())
        .center()
        .width(fill())
        .height(fill())
        .into()
}

fn header(app: &WindowsApp) -> Item {
    let title: Item = text(tr!("Choose an Icon")).size(TextSize::Headline).into();
    match app.snapshot.close_side {
        WindowControlSide::Right => {
            header_row(title, vec![close_button()], SHEET_INSET, CLOSE_INSET)
        }
        WindowControlSide::Left => header_row(
            row![close_button(), title]
                .gap(4.0)
                .align(Align::Center)
                .into(),
            Vec::new(),
            CLOSE_INSET,
            CLOSE_INSET,
        ),
    }
}

/// 搜索框，和有图标的那些类别。
fn tools(picker: &IconPicker, app: &WindowsApp) -> Item {
    let search = app
        .input(
            InputField::IconSearch,
            &picker.query,
            tr!("Search icons"),
            |query| send(IconPickerMessage::QueryChanged(query)),
            chosen(picker),
        )
        .icon(app.symbol(IconSymbol::Search))
        .clearable(tr!("Clear search text"));
    let categories: Vec<IconCategory> = match &picker.icons {
        PickableIcons::Listed(catalog) => catalog.categories.iter().copied().collect(),
        PickableIcons::Listing | PickableIcons::Failed(_) => Vec::new(),
    };
    let names = std::iter::once(tr!("All")).chain(categories.iter().map(|each| each.label()));
    let at = categories
        .iter()
        .position(|category| Some(*category) == picker.category);
    let category = select(names, at.map_or(0, |at| at + 1))
        .on_select(move |app: &mut WindowsApp, index| {
            let category = index.checked_sub(1).map(|at| categories[at]);
            app.send(send(IconPickerMessage::CategoryChosen(category)));
        })
        .width(CATEGORY_WIDTH);
    let category = container(category).named(tr!("Category"));
    row![search, category]
        .gap(8.0)
        .align(Align::Center)
        .padding(Edges {
            left: SHEET_INSET,
            right: SHEET_INSET,
            top: 0.0,
            bottom: 12.0,
        })
        .width(fill())
        .into()
}

fn icons(picker: &IconPicker, catalog: &Arc<IconCatalog>) -> Item {
    let shown = Arc::clone(&picker.shown);
    let at = {
        let (catalog, shown) = (Arc::clone(catalog), Arc::clone(&shown));
        move |item: usize| icon_at(&catalog, &shown, item).clone()
    };
    let cells = {
        let (catalog, shown) = (Arc::clone(catalog), Arc::clone(&shown));
        move |app: &WindowsApp, item: usize| {
            let icon = &catalog.icons[shown.order[item] as usize];
            cell(app, &icon.icon, &icon.label)
        }
    };
    let picked = at.clone();
    let groups = shown.groups.iter();
    let (keys, places) = (Arc::clone(&shown), Arc::clone(&shown));
    grid(shown.order.len(), CELL, cells)
        .groups(groups.map(|(category, count)| (category.label(), *count)))
        .order(
            move |item| keys.order[item],
            // 筛出来的还照清单里的先后。
            move |icon| places.order.binary_search(icon).ok(),
        )
        .from_top((&picker.query, picker.category))
        .selection(picker.selected_at.map(Selection::only).unwrap_or_default())
        .on_select(move |app: &mut WindowsApp, selection| {
            let icon = selection.cursor().map(&picked);
            app.send(send(IconPickerMessage::Selected(icon)));
        })
        .on_activate(move |app: &mut WindowsApp, item| {
            app.send(send(IconPickerMessage::Chosen(at(item))));
        })
        .width(fill())
        .height(fill())
        .into()
}

fn icon_at<'a>(catalog: &'a IconCatalog, shown: &ShownIcons, item: usize) -> &'a ChosenIcon {
    &catalog.icons[shown.order[item] as usize].icon
}

fn cell(app: &WindowsApp, icon: &ChosenIcon, label: &str) -> Item {
    let name = paragraph(label)
        .max_lines(NAME_LINES)
        .align(Align::Center)
        .width(Length::Hug)
        .size(TextSize::Caption);
    column![app.icon_to_choose(icon, ICON), name]
        .gap(NAME_GAP)
        .padding(PADDING)
        .align(Align::Center)
        .width(CELL.0)
        // 占满这一格：几行的名字挨在一起时，图标照样在一条线上。
        .height(fill())
        .into()
}

/// 用选中的那个。筛掉了看不见的不算：看不见的不能一按回车就写进去。
fn chosen(picker: &IconPicker) -> Option<Message> {
    let selected = picker
        .selected
        .clone()
        .filter(|_| picker.selected_at.is_some());
    selected.map(|icon| send(IconPickerMessage::Chosen(icon)))
}

fn footer(picker: &IconPicker) -> Item {
    let browse = button(tr!("Browse Pictures...")).on_press(|app: &mut WindowsApp| {
        app.send(send(IconPickerMessage::PictureRequested));
    });
    let failure = picker
        .failure
        .clone()
        .map(|reason| Note::Error(reason).view());
    let note = container(tondo_ui::come_and_go(failure)).width(fill());
    let cancel = button(tr!("Cancel"))
        .plain()
        .on_press(|app: &mut WindowsApp| {
            app.send(Message::SideWindowClosed(SideWindow::IconPicker));
        });
    let mut choose = button(tr!("Select")).primary();
    if let Some(message) = chosen(picker) {
        choose = choose.on_press(move |app: &mut WindowsApp| app.send(message.clone()));
    }
    row![
        browse,
        space(12, 0),
        note,
        space(12, 0),
        cancel,
        space(8, 0),
        choose
    ]
    .align(Align::Center)
    .padding(Edges {
        left: SHEET_INSET,
        right: SHEET_INSET,
        top: 12.0,
        bottom: 20.0,
    })
    .width(fill())
    .into()
}

fn send(message: IconPickerMessage) -> Message {
    Message::IconPicker(message)
}

#[cfg(test)]
#[path = "icon_picker_tests.rs"]
mod tests;
