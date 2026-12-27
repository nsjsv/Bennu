//! 侧栏的「标签」一组：勾选过的标签按名字分层排成树，最下面「所有标签」去列着全部的那一页（[`super::tag_column`]）。点一行
//! 看带着这一支标签的文件和文件夹，正用着的几行垫着底。拖到别的标签上成为它的下级，文件拖上来给它们打上。点小标题收起整组，右边新建。
//! 新建、改名就地打字。

use std::iter;

use bennu_sidebar::TagTreeRow;
use bennu_theme::icons::IconSymbol;
use bennu_tondo::sidebar_tags::tag_entry;
use file_core::{Tag, TagColor};
use file_search::{TagFilter, TagFilters};
use tondo_ui::{
    container, dots, fill, icon_button, menu_dot, menu_dots, menu_item, nav_entry, paragraph, row,
    separator, text_input, tooltip, Align, Edges, Element, MenuItem, TextSize, Tone,
};

use super::super::view::RAIL_INSET;
use super::super::MainShell;
use super::{Entry, Place, Side};
use crate::app::tags::{branch_of, row_filter, TagMessage, TagNaming, TagNamingTarget, TagSurface};
use crate::app::FileBrowser;
use crate::model::search::TagsView;
use crate::model::{FileDropTarget, Message, SettingsCategory};
use crate::tags::{color_buttons, TagColorLook, COLOR_BUTTON};
use crate::tondo_theme::tag_dot;

/// 就地画的几行和标签行对齐（逻辑像素）：离左边、右边多远，圆点那一格多宽，下一层往里缩多少。
const INSET: f32 = 16.0;
const RIGHT: f32 = 8.0;
const MARK: f32 = 20.0;
const LEVEL_INDENT: f32 = 16.0;
/// 一簇最多几个点。
const CLUSTER_DOTS: usize = 3;

pub(super) fn tags(shell: &MainShell, sidebar: Side) -> Side {
    let browser = &shell.browser;
    let folded = browser.user_config().sidebar_tags_folded;
    let sidebar = sidebar
        .section(tr!("Tags"), iter::empty::<Entry>())
        .section_folds(!folded, |shell: &mut MainShell| {
            send(shell, TagMessage::SidebarSectionToggled);
        })
        .section_action(new_tag(shell, TagSurface::Sidebar))
        .nests(can_nest, nest);
    if folded {
        return sidebar;
    }
    let search = browser.active_search();
    let rows = TagRows {
        shell,
        surface: TagSurface::Sidebar,
        width: browser.sidebar_width_when_shown - 2.0 * RAIL_INSET,
        // 旁边开着全部标签那一列时在那里挑，这里不跟着亮。
        searched: search
            .filter(|search| search.tags_view() != Some(TagsView::All))
            .map(|search| &search.filters.tags),
    };
    let symbol = shell.pictures.symbol(IconSymbol::Tag);
    let all = nav_entry(tr!("All tags"), symbol, Some(Place::AllTags)).fixed();
    rows.add_to(sidebar, browser.tag_tree.listed())
        .section_entries([all])
}

/// 小标题右边的「+」：在最上层就地新建一个。
pub(super) fn new_tag(shell: &MainShell, surface: TagSurface) -> Element<MainShell> {
    let plus = icon_button(shell.pictures.symbol(IconSymbol::Plus));
    let plus = plus.on_press(move |shell: &mut MainShell| {
        let target = TagNamingTarget::New { under: None };
        send(shell, TagMessage::NamingStarted(surface, target));
    });
    tooltip(plus, tr!("New Tag")).into()
}

/// 画各行时都要看的：侧栏的一组、「所有标签」那一列都用它。
pub(super) struct TagRows<'a> {
    pub(super) shell: &'a MainShell,
    pub(super) surface: TagSurface,
    /// 一行多宽（逻辑像素）。
    pub(super) width: f32,
    /// 正按标签看着时，用着哪几个。
    pub(super) searched: Option<&'a TagFilters>,
}

impl TagRows<'_> {
    /// 依次加上各行；正在最上层新建时，打名字的那一行在最前面。
    pub(super) fn add_to<'t>(
        &self,
        mut sidebar: Side,
        rows: impl Iterator<Item = &'t TagTreeRow>,
    ) -> Side {
        let naming = self.shell.browser.tag_naming_on(self.surface);
        if let Some(naming) = naming {
            if naming.target == (TagNamingTarget::New { under: None }) {
                sidebar = self.naming_rows(sidebar, naming, 0, &[]);
            }
        }
        rows.fold(sidebar, |sidebar, tag| self.add(sidebar, tag, naming))
    }

    /// 加上 `tag` 这一行。正给它改名时换成打名字的，正在它下面新建时接着一行打名字的。
    fn add(&self, sidebar: Side, tag: &TagTreeRow, naming: Option<&TagNaming>) -> Side {
        let Some(naming) = naming else {
            return sidebar.section_entries([self.entry(tag)]);
        };
        match &naming.target {
            TagNamingTarget::Rename(branch) if branch.name.key() == tag.key => {
                self.naming_rows(sidebar, naming, tag.depth, &tag.colors)
            }
            TagNamingTarget::New { under: Some(above) } if above.key() == tag.key => {
                let sidebar = sidebar.section_entries([self.entry(tag)]);
                self.naming_rows(sidebar, naming, tag.depth + 1, &[])
            }
            TagNamingTarget::Rename(_) | TagNamingTarget::New { .. } => {
                sidebar.section_entries([self.entry(tag)])
            }
        }
    }

    fn entry(&self, tag: &TagTreeRow) -> Entry {
        let browser = &self.shell.browser;
        let filter = row_filter(tag);
        let place = Place::Tag {
            filter: filter.clone(),
            key: tag.key.clone(),
        };
        let files = browser.known_tags.files(&filter);
        let entry = tag_entry(tag, files, Some(place), |shell: &mut MainShell, key| {
            send(shell, TagMessage::FoldToggled(key));
        });
        entry.picked(self.searched.is_some_and(|tags| tags.wants(&filter)))
    }

    /// 就地打名字：圆点、输入框；新建的下面一排颜色，名字不行时再下面说为什么。`worn` 是改名的那个现在的颜色。
    fn naming_rows(
        &self,
        mut sidebar: Side,
        naming: &TagNaming,
        depth: usize,
        worn: &[TagColor],
    ) -> Side {
        let picked = match &naming.target {
            TagNamingTarget::New { .. } => Some(naming.color(&self.shell.browser.all_tags)),
            TagNamingTarget::Rename(_) => None,
        };
        let cluster = worn.iter().copied().chain(picked).take(CLUSTER_DOTS);
        let cluster = container(dots(cluster.map(tag_dot).collect()))
            .center()
            .width(MARK);
        let field = name_field(naming).width(fill());
        let field = row![cluster, field].gap(4.0).align(Align::Center);
        sidebar = sidebar.section_row(drawn_row(level_left(depth), field.width(fill())));
        if let Some(picked) = picked {
            sidebar = sidebar.section_row(colors_across(
                self.width,
                depth,
                &TagColor::ALL,
                Some(picked),
                TagMessage::NamingColorPicked,
            ));
        }
        if let Some(error) = &naming.error {
            let error = paragraph(error.clone())
                .size(TextSize::Caption)
                .tone(Tone::Danger)
                .width(fill());
            sidebar = sidebar.section_row(drawn_row(level_left(depth), error));
        }
        sidebar
    }
}

fn name_field(naming: &TagNaming) -> tondo_ui::TextInput<MainShell> {
    let target = naming.target.clone();
    text_input(naming.input.as_str())
        .placeholder(tr!("Tag name"))
        .invalid(naming.error.is_some())
        .focused(true)
        .select_on_focus(0..naming.input.len())
        .on_change(|shell: &mut MainShell, input| {
            send(shell, TagMessage::NamingInputChanged(input));
        })
        .on_submit(|shell: &mut MainShell| send(shell, TagMessage::NamingSubmitted))
        .on_cancel(|shell: &mut MainShell| send(shell, TagMessage::NamingCanceled))
        .on_focus(move |shell: &mut MainShell, focused| {
            if !focused {
                send(shell, TagMessage::NamingLeft(target.clone()));
            }
        })
}

/// 一排颜色：第一个和 `depth` 层标签行的圆点上下对齐，一行只有 `width` 宽、放不下时一起收紧，一个都不切掉。
fn colors_across(
    width: f32,
    depth: usize,
    colors: &[TagColor],
    picked: Option<TagColor>,
    on_pick: fn(TagColor) -> TagMessage,
) -> Element<MainShell> {
    let first = level_left(depth) + MARK / 2.0;
    let room = width - RIGHT - first;
    // 第一个从它的正中算起。
    let each = (room / (colors.len() as f32 - 0.5)).clamp(MARK / 2.0, COLOR_BUTTON);
    let colors = color_buttons(colors, picked, each, move |shell: &mut MainShell, color| {
        send(shell, on_pick(color));
    });
    drawn_row(first - each / 2.0, colors)
}

/// `depth` 层标签行的圆点那一格从哪里起。
fn level_left(depth: usize) -> f32 {
    INSET + LEVEL_INDENT * depth as f32
}

/// 自己画的一行，内容从 `left` 起。
fn drawn_row(left: f32, content: impl Into<Element<MainShell>>) -> Element<MainShell> {
    row![content.into()]
        .align(Align::Center)
        .padding(Edges {
            left,
            right: RIGHT,
            ..Edges::ZERO
        })
        .width(fill())
        .height(fill())
        .into()
}

/// 只看着一个标签时，它的那一行。
pub(super) fn place_of(browser: &FileBrowser, tags: &TagFilters) -> Option<Place> {
    let only = tags.only()?;
    let mut rows = browser.tag_tree.rows().iter();
    let row = rows.find(|row| row_filter(row).same_tag(only))?;
    Some(Place::Tag {
        filter: row_filter(row),
        key: row.key.clone(),
    })
}

/// 文件拖到 `filter` 那一行上打的标签：同名有几种颜色时是第一种；只因为有下层才列着的，用它第一个下层的颜色。放下前刚好
/// 没了（索引推来新的）的照样打上，颜色是没记颜色的那种。
pub(super) fn dropped_onto(browser: &FileBrowser, filter: &TagFilter) -> FileDropTarget {
    let branch = branch_of(filter);
    let held = browser.all_tags.iter().find(|tag| branch.holds(tag));
    FileDropTarget::Tag(Tag {
        color: held.map_or(TagColor::default(), |tag| tag.color),
        name: branch.name,
    })
}

pub(super) fn can_nest(
    shell: &MainShell,
    dragged: &Option<Place>,
    above: Option<&Option<Place>>,
) -> bool {
    let Some(Place::Tag { filter, .. }) = dragged else {
        return false;
    };
    let above = match above {
        None => None,
        Some(Some(Place::Tag { filter, .. })) => Some(branch_of(filter).name),
        Some(_) => return false,
    };
    shell
        .browser
        .tag_can_go_under(&branch_of(filter), above.as_ref())
}

pub(super) fn nest(shell: &mut MainShell, dragged: Option<Place>, above: Option<Option<Place>>) {
    let name = |place: Option<Place>| match place {
        Some(Place::Tag { filter, .. }) => branch_of(&filter),
        _ => unreachable!("只有标签放得进标签（`can_nest`）"),
    };
    let message = TagMessage::Nested {
        branch: name(dragged),
        above: above.map(|above| name(above).name),
    };
    send(shell, message);
}

/// 在一个标签上按右键：换颜色、改名、新建子标签、放不放进右键菜单那一排、列不列在侧栏、删除。打名字的框在 `surface` 出来。
pub(super) fn tag_menu(
    shell: &MainShell,
    filter: &TagFilter,
    surface: TagSurface,
) -> Vec<MenuItem<MainShell>> {
    let browser = &shell.browser;
    let branch = branch_of(filter);
    let key = branch.name.key();
    let changes_files = browser.whole_tags_can_change();
    let namesakes = browser.all_tags.iter();
    let namesakes = namesakes.filter(|tag| branch.holds(tag) && tag.name.key() == key);
    // 同名的几种颜色排成一行时说不清换的、放进菜单的是哪一个，到设置里一个个来。
    let lone = match namesakes.collect::<Vec<_>>()[..] {
        [tag] => Some(tag),
        _ => None,
    };
    let entry =
        |label: String, symbol: IconSymbol| menu_item(label).icon(shell.pictures.symbol(symbol));
    // 改文件的几样，索引关着时不给点。
    let changing = |item: MenuItem<MainShell>, message: TagMessage| match changes_files {
        true => item.on_press(sends(message)),
        false => item,
    };
    let mut items = Vec::new();
    match lone {
        Some(tag) if changes_files => {
            let dots = TagColor::ALL.map(|color| {
                let recolored = sends(TagMessage::Recolored(branch.clone(), color));
                menu_dot(tag_dot(color), color.label(), recolored).checked(color == tag.color)
            });
            items.extend([menu_dots(tr!("Color"), dots.into()), separator()]);
        }
        Some(_) | None => {}
    }
    if !changes_files {
        items.push(menu_item(tr!("Changing tags needs the search index")));
    }
    let named = |target| TagMessage::NamingStarted(surface, target);
    items.push(changing(
        entry(tr!("Rename..."), IconSymbol::Pencil),
        named(TagNamingTarget::Rename(branch.clone())),
    ));
    let below = TagNamingTarget::New {
        under: Some(branch.name.clone()),
    };
    items.push(entry(tr!("New Tag Below..."), IconSymbol::Plus).on_press(sends(named(below))));
    items.push(separator());
    items.extend(lone.map(|tag| {
        let (label, symbol) = match browser.user_config().tag_list.is_favorite(tag) {
            true => (tr!("Take out of the context menu"), IconSymbol::StarSolid),
            false => (tr!("Show in the context menu"), IconSymbol::Star),
        };
        entry(label, symbol).on_press(sends(TagMessage::FavoriteToggled(tag.clone())))
    }));
    // 下层跟着最上层走，只有最上层能挑。
    if branch.name.above().is_none() {
        let shown = browser.user_config().tag_list.shown_in_sidebar(&key);
        let (label, symbol) = match shown {
            true => (tr!("Hide from Sidebar"), IconSymbol::EyeOff),
            false => (tr!("Show in Sidebar"), IconSymbol::Eye),
        };
        let toggled = TagMessage::ShownInSidebar(key, !shown);
        items.push(entry(label, symbol).on_press(sends(toggled)));
    }
    items.push(separator());
    items.push(changing(
        entry(tr!("Delete..."), IconSymbol::Trash),
        TagMessage::DeletionRequested(surface, branch),
    ));
    items.push(separator());
    items.push(
        entry(tr!("Tag settings..."), IconSymbol::Settings).on_press(|shell: &mut MainShell| {
            shell.dispatch(Message::SettingsOpened);
            shell.dispatch(Message::SettingsCategorySelected(SettingsCategory::Tags));
        }),
    );
    items
}

fn sends(message: TagMessage) -> impl Fn(&mut MainShell) + 'static {
    move |shell: &mut MainShell| send(shell, message.clone())
}

pub(super) fn send(shell: &mut MainShell, message: TagMessage) {
    shell.dispatch(Message::Tags(message));
}
