//! 「标签」：右键菜单里那一排常用的，全部标签一行一个（同名不同色各一行）。在这里新建、换色、改名、删除、换先后、挑哪些
//! 列在侧栏；改名、换色、删除作用到所有带着它的文件。

use std::sync::Arc;

use bennu_sidebar::{tags_in_order, SidebarOrder};
use bennu_theme::icons::IconSymbol;
use file_core::{Tag, TagColor};
use tondo_ui::{
    column, container, dots, fill, icon_button, item, menu_button, menu_dot, menu_dots, reorder,
    reorder_row, row, space, text, tooltip, Align, Edges, Element, MenuItem, TextSize, Tone,
};

use super::chrome::page;
use super::snapshot::Page;
use crate::app::tags::{TagLine, TagMessage, TagNamingTarget, TagSurface};
use crate::app::FileBrowser;
use crate::drag_grip::drag_grip;
use crate::model::{Message, SettingsCategory};
use crate::tags::{color_buttons, TagColorLook, COLOR_BUTTON};
use crate::tondo_theme::tag_dot;
use crate::tondo_windows::app::{InputField, WindowsApp};
use crate::tondo_windows::page::{
    described_group, entry, inset, link, notice, Item, Note, ROW_INSET,
};

/// 一行多高、把手多大、眼睛那一格多宽（逻辑像素）。
const LINE_HEIGHT: f32 = 44.0;
const GRIP: f32 = 14.0;
const EYE_ROOM: f32 = 36.0;
/// 常用的一个占多宽、圆点多大：圆点和菜单里的一样大，七个摆得下一排。
const FAVORITE_WIDTH: f32 = 64.0;
const FAVORITE_DOT: f32 = 14.0;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TagsPage {
    favorites: Vec<Tag>,
    lines: Arc<[TagLine]>,
    /// 索引关着时改不到文件：改名、换色、删除不给点。
    changes_files: bool,
    naming: Option<Naming>,
}

/// 正在打的名字。
#[derive(Clone, Debug, PartialEq)]
struct Naming {
    target: TagNamingTarget,
    input: String,
    error: Option<String>,
    color: TagColor,
}

impl TagsPage {
    pub(super) fn of(browser: &FileBrowser) -> Self {
        let list = &browser.user_config().tag_list;
        let naming = browser.tag_naming.as_ref();
        let naming = naming.filter(|naming| naming.surface == TagSurface::Settings);
        Self {
            favorites: list.favorites().to_vec(),
            lines: Arc::clone(&browser.tag_lines),
            changes_files: browser.whole_tags_can_change(),
            naming: naming.map(|naming| Naming {
                target: naming.target.clone(),
                input: naming.input.clone(),
                error: naming.error.clone(),
                color: naming.color(&browser.all_tags),
            }),
        }
    }

    /// 正给谁打名字。
    pub(super) fn naming(&self) -> Option<&TagNamingTarget> {
        self.naming.as_ref().map(|naming| &naming.target)
    }

    pub(super) fn view(&self, app: &WindowsApp) -> Element<WindowsApp> {
        let mut all = vec![self.new_tag(app)];
        if !self.changes_files {
            all.push(link(
                tr!("Turn on the search index to rename, recolor or delete tags on files."),
                None,
                app.symbol(IconSymbol::ChevronRight),
                |app: &mut WindowsApp| {
                    app.send(Message::SettingsCategorySelected(SettingsCategory::Index));
                },
            ));
        }
        all.push(self.lines(app));
        page(
            app,
            vec![
                described_group(
                    tr!("Frequently used"),
                    tr!("These are the dots in the context menu. Drag them to change their order."),
                    vec![self.favorites()],
                ),
                described_group(
                    tr!("All tags"),
                    tr!(
                        "Files in locations that aren't indexed, or on drives that aren't connected, keep the tag."
                    ),
                    all,
                ),
            ],
        )
    }

    fn favorites(&self) -> Item {
        if self.favorites.is_empty() {
            let how = tr!("Press the star next to a tag to put it here.");
            return notice(Note::Hint(how));
        }
        // 和菜单里一样是一排圆点，底下写着名字。拿掉是再点一下面那一行的星，这里不另放 ×：七个就挤得名字都看不见。
        let dots = self.favorites.iter().map(|favorite| {
            let name = text(favorite.name.as_str())
                .size(TextSize::Caption)
                .align(Align::Center)
                .width(fill());
            let dot = container(dots(vec![tag_dot(favorite.color)]).size(FAVORITE_DOT))
                .align_x(Align::Center)
                .width(fill());
            let cell = column![dot, name]
                .gap(6.0)
                .padding(Edges::symmetric(8.0, 2.0))
                .width(FAVORITE_WIDTH);
            Element::from(cell).key(favorite.identity())
        });
        let shown = self.favorites.clone();
        let dots =
            reorder_row(dots.collect())
                .gap(4.0)
                .on_move(move |app: &mut WindowsApp, from, to| {
                    let mut shown = shown.clone();
                    let moved = shown.remove(from);
                    shown.insert(to, moved);
                    app.adjust(|page| {
                        if let Page::Tags(page) = page {
                            page.favorites.clone_from(&shown);
                        }
                    });
                    send(app, TagMessage::FavoritesArranged(shown));
                });
        inset(dots)
    }

    /// 最上面一行：「新建标签」，点了换成打名字的框和一排颜色。
    fn new_tag(&self, app: &WindowsApp) -> Item {
        let naming = self.naming.as_ref();
        let naming = naming.filter(|naming| naming.target == TagNamingTarget::New { under: None });
        let Some(naming) = naming else {
            let plus = app.symbol(IconSymbol::Plus);
            let new = link(tr!("New Tag"), None, plus, |app: &mut WindowsApp| {
                let target = TagNamingTarget::New { under: None };
                send(app, TagMessage::NamingStarted(TagSurface::Settings, target));
            });
            return entry(vec![new]).key("新建那行");
        };
        let field = vec![dot(naming.color), name_field(app, naming)];
        let colors = color_buttons(
            &TagColor::ALL,
            Some(naming.color),
            COLOR_BUTTON,
            |app: &mut WindowsApp, color| {
                send(app, TagMessage::NamingColorPicked(color));
            },
        );
        let how = naming.error.clone().map(Note::Error).unwrap_or_else(|| {
            Note::Hint(tr!("Use “/” to put a tag below another: Work/Invoices"))
        });
        entry(vec![
            Item::from(line(field)).key("打名字"),
            inset(row![space(COLOR_BUTTON + 10.0, 0), colors]).key("颜色"),
            notice(how),
        ])
        .key("新建那行")
    }

    /// 一行一个标签，拖着换先后；下层总跟在上层后面。
    fn lines(&self, app: &WindowsApp) -> Item {
        let lines = self.lines.iter();
        let lines = lines.map(|each| self.line(app, each).key(each.tag.identity()));
        let shown: Vec<Tag> = self.lines.iter().map(|each| each.tag.clone()).collect();
        let lines = reorder(lines.collect()).divided(ROW_INSET).on_move(
            move |app: &mut WindowsApp, from, to| {
                let mut dragged = shown.clone();
                let moved = dragged.remove(from);
                dragged.insert(to, moved);
                let arranged = arranged(&dragged);
                app.adjust(|page| {
                    if let Page::Tags(page) = page {
                        let place =
                            |line: &TagLine| arranged.iter().position(|tag| *tag == line.tag);
                        let mut lines = page.lines.to_vec();
                        lines.sort_by_cached_key(place);
                        page.lines = lines.into();
                    }
                });
                send(app, TagMessage::Arranged(arranged));
            },
        );
        Item::from(lines).key("标签")
    }

    /// 把手、颜色（点开换）、名字（点了改）、几个文件、常用的星、侧栏的眼睛、删除。
    fn line(&self, app: &WindowsApp, each: &TagLine) -> Item {
        let naming = self
            .naming
            .as_ref()
            .filter(|naming| naming.target == TagNamingTarget::Rename(each.branch.clone()));
        let grip = drag_grip(app.symbol(IconSymbol::GripVertical), GRIP);
        let mut parts: Vec<Item> = vec![grip, self.color(each)];
        match naming {
            Some(naming) => parts.push(name_field(app, naming).key("打名字")),
            None => {
                parts.push(self.name(each).key("名字"));
                let files = match each.files {
                    0 => String::new(),
                    files => tr!("%1 items", files),
                };
                parts.push(text(files).size(TextSize::Caption).tone(Tone::Muted).into());
                parts.extend(self.controls(app, each));
            }
        }
        let row = Item::from(line(parts)).key("一行");
        let problem = naming.and_then(|naming| naming.error.clone());
        let problem = problem.map(|problem| notice(Note::Error(problem)));
        entry([row].into_iter().chain(problem).collect())
    }

    fn color(&self, each: &TagLine) -> Item {
        if !self.changes_files {
            return dot(each.tag.color);
        }
        let (branch, current) = (each.branch.clone(), each.tag.color);
        let recolor = menu_button(
            dot(current),
            move |_: &WindowsApp| -> Vec<MenuItem<WindowsApp>> {
                let colors = TagColor::ALL.map(|color| {
                    let recolored = TagMessage::Recolored(branch.clone(), color);
                    let pressed = move |app: &mut WindowsApp| send(app, recolored.clone());
                    menu_dot(tag_dot(color), color.label(), pressed).checked(color == current)
                });
                vec![menu_dots(tr!("Color"), colors.into())]
            },
        );
        tooltip(recolor, tr!("Color")).into()
    }

    /// 名字只占字那么宽：后面空着的地方按住能拖。
    fn name(&self, each: &TagLine) -> Item {
        let name = container(text(each.tag.name.as_str())).padding(Edges::symmetric(4.0, 6.0));
        let name: Item = match self.changes_files {
            true => {
                let renamed = TagNamingTarget::Rename(each.branch.clone());
                item(name)
                    .on_press(move |app: &mut WindowsApp| {
                        let naming =
                            TagMessage::NamingStarted(TagSurface::Settings, renamed.clone());
                        send(app, naming);
                    })
                    .into()
            }
            false => name.into(),
        };
        container(name).align_x(Align::Start).width(fill()).into()
    }

    fn controls(&self, app: &WindowsApp, each: &TagLine) -> Vec<Item> {
        let press = |symbol: IconSymbol, says: String, message: TagMessage| -> Item {
            let pressed = icon_button(app.symbol(symbol))
                .on_press(move |app: &mut WindowsApp| send(app, message.clone()));
            tooltip(pressed, says).into()
        };
        let (star, says) = match each.is_favorite {
            true => (IconSymbol::StarSolid, tr!("Take out of the context menu")),
            false => (IconSymbol::Star, tr!("Show in the context menu")),
        };
        let star = press(star, says, TagMessage::FavoriteToggled(each.tag.clone()));
        let eye = match each.in_sidebar {
            None => space(EYE_ROOM, 0).into(),
            Some(shown) => {
                let (eye, says) = match shown {
                    true => (IconSymbol::Eye, tr!("Hide from Sidebar")),
                    false => (IconSymbol::EyeOff, tr!("Show in Sidebar")),
                };
                let toggled = TagMessage::ShownInSidebar(each.tag.name.key(), !shown);
                press(eye, says, toggled)
            }
        };
        let delete = match self.changes_files {
            true => {
                let asked =
                    TagMessage::DeletionRequested(TagSurface::Settings, each.branch.clone());
                press(IconSymbol::Trash, tr!("Delete..."), asked)
            }
            false => tooltip(icon_button(app.symbol(IconSymbol::Trash)), tr!("Delete...")).into(),
        };
        vec![star, eye, delete]
    }
}

/// 拖成 `dragged` 以后真正的先后，和主程序算的一样：拖出上层的当场就回去，不等主程序说。
fn arranged(dragged: &[Tag]) -> Vec<Tag> {
    let mut order = SidebarOrder::default();
    order.arrange_tags(dragged);
    tags_in_order(dragged, &order)
}

fn dot(color: TagColor) -> Item {
    container(dots(vec![tag_dot(color)]))
        .center()
        .width(COLOR_BUTTON)
        .height(COLOR_BUTTON)
        .into()
}

fn name_field(app: &WindowsApp, naming: &Naming) -> Item {
    app.input(
        InputField::TagName(naming.target.clone()),
        &naming.input,
        tr!("Tag name"),
        |input| Message::Tags(TagMessage::NamingInputChanged(input)),
        Some(Message::Tags(TagMessage::NamingSubmitted)),
    )
    .autofocus()
    .select_on_focus(0..naming.input.len())
    .invalid(naming.error.is_some())
    .on_cancel(|app: &mut WindowsApp| send(app, TagMessage::NamingCanceled))
    .into()
}

fn line(parts: Vec<Item>) -> tondo_ui::Container<WindowsApp> {
    let line = row(parts).gap(6.0).align(Align::Center).width(fill());
    container(line)
        .padding(Edges::symmetric(0.0, ROW_INSET))
        .align_y(Align::Center)
        .width(fill())
        .height(LINE_HEIGHT)
}

fn send(app: &mut WindowsApp, message: TagMessage) {
    app.send(Message::Tags(message));
}
