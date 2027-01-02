//! 地址栏：平时是一段段的路径，点哪段去哪；改字时是输入框。

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::path::{Path, PathBuf};

use bennu_preview::entry_icons::EntryIcon;
use bennu_theme::address_bar::{breadcrumb_segments, BreadcrumbSegment, BreadcrumbSegmentKind};
use bennu_theme::icons::IconSymbol;
use bennu_theme::measured_text::format_middle_ellipsized_text;
use desktop_linux::NetworkNeighborhood;
use file_core::tag_levels;
use file_search::{SearchScope, TagFilter, TagFilters};
use tondo_ui::{
    arrow_choices, container, fill, gestures, icon, item, menu_item, row, scroll_across, squeeze,
    suggestions, swap, text, text_input, tooltip, with_pointer, Align, Corner, Edges, Element,
    MenuItem, PointerShape, Tone,
};

use super::files::dropped_into;
use super::tag_bar::tag_mark;
use super::MainShell;
use crate::app::admin_folders::AdminFolderMessage;
use crate::app::crumb_folders::ListedFolders;
use crate::app::network_neighborhood::{neighborhood_label, NetworkNeighborhoodMessage};
use crate::app::tags::TagMessage;
use crate::folder_tree::FolderNode;
use crate::model::search::TagsView;
use crate::model::{BrowserLocation, BrowserPaneId, FileDropTarget, Message};
use crate::search_filter_labels::tags_label;

const HEIGHT: f32 = 32.0;
const ICON: f32 = 16.0;
/// 有名字的段最窄缩到多宽（逻辑像素，连左右的空）。
const CRUMB_FLOOR: f32 = 58.0;
/// 段和段之间的箭头多大。
const ARROW: f32 = 14.0;
/// 点开箭头最多列多少个文件夹，名字最多写几个字。
const MOST_FOLDERS: usize = 300;
const FOLDER_MAX_CHARS: usize = 48;

/// 地址栏：一段段的路径，点哪段去哪；点空白处（或 Ctrl+L）改成输入框，打路径回车去。打的时候下面列出能补全的
/// 路径：上下键挑、Tab 补上，点一条直接去。
pub(super) fn address(shell: &MainShell) -> Element<MainShell> {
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
            .placeholder(tr!("Go to a path; ~ is your home folder"))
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
                    shell.dispatch(Message::AddressInputBlurred(pane));
                }
            })
            .width(fill());
        let rows = session
            .suggestions
            .iter()
            .map(|path| path.to_string_lossy());
        // 点的是画出来的那份；建议在这之间换了的话状态机认不出它，不去。
        let shown = session.suggestions.clone();
        let field = swap(Element::from(field).key(true)).crossfading();
        return suggestions(field, rows)
            .chosen(session.suggestion_selection)
            .on_pick(move |shell: &mut MainShell, row| {
                let path = shown[row].clone();
                shell.dispatch(Message::AddressSuggestionSelected(pane, path));
            })
            .into();
    }
    // 改地址、改完了：输入框和路径一个淡掉一个淡入。
    let path = swap(address_path(shell, pane).key(false)).crossfading();
    suggestions(path, Vec::<String>::new()).into()
}

/// 排着的各段，段和段之间一个箭头。放不下时有名字的段按各自能缩的同比例缩，名字从中间省掉，最窄缩到 [`CRUMB_FLOOR`]；
/// 缩到底还放不下就横着滚（滚轮上下转也是）。
#[derive(Default)]
struct Crumbs {
    parts: Vec<Element<MainShell>>,
    /// 各项最窄缩到多宽；`None` 不缩。
    floors: Vec<Option<f32>>,
}

impl Crumbs {
    fn push(&mut self, part: impl Into<Element<MainShell>>, floor: Option<f32>) {
        self.parts.push(part.into());
        self.floors.push(floor);
    }

    fn chevron(&mut self, shell: &MainShell) {
        let chevron = icon(shell.pictures.symbol(IconSymbol::ChevronRight))
            .size(ARROW)
            .tone(Tone::Faint);
        self.push(chevron, None);
    }

    /// 最前面说这是哪种地方的图标；有名字的跟着名字。
    fn lead(&mut self, shell: &MainShell, symbol: IconSymbol, tone: Tone, name: Option<String>) {
        let mark = icon(shell.pictures.symbol(symbol)).size(ICON).tone(tone);
        let lead = match name {
            Some(name) => row![mark, text(name)].gap(8.0).align(Align::Center),
            None => row![mark],
        };
        self.push(padded(lead), None);
    }

    /// 路径的各段。主目录画成小房子，不缩。文件拖到哪段上就放进哪个文件夹。
    fn directory(&mut self, shell: &MainShell, pane: BrowserPaneId, directory: &Path) {
        let mut before: Option<PathBuf> = None;
        for segment in breadcrumb_segments(directory, &shell.browser.home_dir) {
            if let Some(parent) = before.replace(segment.target.clone()) {
                let arrow = folders_beside(pane, parent, segment.target.clone());
                self.push(arrow, None);
            }
            let at_home = matches!(segment.kind, BreadcrumbSegmentKind::Home);
            let (target, opened) = (segment.target.clone(), segment.target.clone());
            let pressed = item(padded(segment_label(shell, &segment)))
                .on_press(move |shell: &mut MainShell| {
                    shell.dispatch(Message::BreadcrumbSegmentPressed(pane, target.clone()));
                })
                // 中键和条目上的文件夹一样：在新标签里开（按着 Ctrl、Shift 是分屏）。
                .on_middle_press(move |shell: &mut MainShell| {
                    shell.dispatch(Message::OpenDirectoryFromMiddleClick(pane, opened.clone()));
                });
            let segment = dropped_into(pressed, FileDropTarget::Directory(segment.target));
            match at_home {
                // 只有一个小房子，没有字：提示也是读屏软件念的名字。
                true => self.push(tooltip(segment, tr!("Home")), None),
                false => self.push(segment, Some(CRUMB_FLOOR)),
            }
        }
    }

    /// 「● 旅行」「工作 › ● 发票」：点上面哪层看哪层。「所有标签」那一页最前面写着它；几个标签一起找时写成一句。
    fn tags(&mut self, shell: &MainShell, view: TagsView, tags: &TagFilters) {
        let label = tags_label(tags);
        match view {
            TagsView::All => {
                self.lead(shell, IconSymbol::Tag, Tone::Text, Some(tr!("All tags")));
                if label.is_some() {
                    self.chevron(shell);
                }
            }
            TagsView::One => {}
        }
        let Some(only) = tags.only() else {
            if let Some(label) = label {
                self.push(padded(text(label).elide_middle()), Some(CRUMB_FLOOR));
            }
            return;
        };
        let above = tag_levels(&only.name).filter(|(scope, _)| scope.len() < only.name.len());
        for (scope, level) in above {
            let filter = TagFilter {
                name: scope.to_owned(),
                color: None,
            };
            let level = padded(text(level.to_owned()).elide_middle());
            let pressed = item(level).on_press(move |shell: &mut MainShell| {
                let filter = filter.clone();
                shell.dispatch(Message::Tags(match view {
                    TagsView::One => TagMessage::SidebarTagOpened(filter),
                    TagsView::All => TagMessage::PageTagPicked(filter),
                }));
            });
            self.push(pressed, Some(CRUMB_FLOOR));
            self.chevron(shell);
        }
        let mark = tag_mark(shell, only, ICON);
        let (_, name) = tag_levels(&only.name).last().expect("名字至少有一层");
        let here = row![mark, text(name.to_owned()).elide_middle()]
            .gap(8.0)
            .align(Align::Center);
        self.push(padded(here), Some(CRUMB_FLOOR));
    }

    /// 「局域网 › 电脑」：在一台电脑里时点「局域网」回到整个局域网。
    fn network(&mut self, shell: &MainShell, place: &NetworkNeighborhood) {
        let whole = NetworkNeighborhood::whole_network();
        if *place == whole {
            let name = neighborhood_label(&whole);
            return self.lead(shell, IconSymbol::Network, Tone::Text, Some(name));
        }
        let mark = icon(shell.pictures.symbol(IconSymbol::Network)).size(ICON);
        let name = row![mark, text(neighborhood_label(&whole))]
            .gap(8.0)
            .align(Align::Center);
        let back = item(padded(name)).on_press(move |shell: &mut MainShell| {
            let shown = NetworkNeighborhoodMessage::Shown(whole.clone());
            shell.dispatch(Message::NetworkNeighborhood(shown));
        });
        self.push(back, None);
        self.chevron(shell);
        let host = text(neighborhood_label(place)).elide_middle();
        self.push(padded(host), Some(CRUMB_FLOOR));
    }

    /// 「管理员 › / › root › …」：点哪一级就以管理员身份去哪一级。
    fn administrator(&mut self, shell: &MainShell, directory: &Path) {
        let name = Some(tr!("Administrator"));
        self.lead(shell, IconSymbol::Lock, Tone::Danger, name);
        let mut levels: Vec<&Path> = directory.ancestors().collect();
        levels.reverse();
        for level in levels {
            self.chevron(shell);
            let name = level.file_name().map_or_else(
                || "/".to_owned(),
                |name| name.to_string_lossy().into_owned(),
            );
            let label = padded(text(name).elide_middle());
            if level == directory {
                self.push(label, Some(CRUMB_FLOOR));
                continue;
            }
            let opened = level.to_path_buf();
            let pressed = item(label).on_press(move |shell: &mut MainShell| {
                let opened = AdminFolderMessage::Opened(opened.clone());
                shell.dispatch(Message::AdminFolder(opened));
            });
            self.push(pressed, Some(CRUMB_FLOOR));
        }
    }
}

/// 路径里两段中间的箭头：点开列着左边那段（`parent`）里的文件夹，打着勾的是右边那段 `here`，点一个就去。
fn folders_beside(pane: BrowserPaneId, parent: PathBuf, here: PathBuf) -> Element<MainShell> {
    let name = match parent.file_name() {
        Some(name) => name.to_string_lossy().into_owned(),
        None => parent.to_string_lossy().into_owned(),
    };
    let opened = parent.clone();
    let inside = here.clone();
    let listed = move |shell: &MainShell| match shell.browser.crumb_folders(&parent) {
        ListedFolders::Reading => vec![menu_item(tr!("Reading the folder..."))],
        ListedFolders::Unreadable => vec![menu_item(tr!("Could not read this folder"))],
        ListedFolders::Folders(folders) => folders_listed(pane, &parent, folders, &here),
    };
    let around = Edges::symmetric(8.0, 1.0);
    let arrow = arrow_choices(ARROW, around, listed).on_open(move |shell: &mut MainShell| {
        let opened = Message::CrumbFoldersOpened(opened.clone(), inside.clone());
        shell.dispatch(opened);
    });
    tooltip(arrow, tr!("Folders in “%1”", name)).into()
}

/// 太多时只列 `here` 前后的 [`MOST_FOLDERS`] 个，前面、后面没列的各说还有几个，点了去 `parent` 里看全的。
fn folders_listed(
    pane: BrowserPaneId,
    parent: &Path,
    folders: &[FolderNode],
    here: &Path,
) -> Vec<MenuItem<MainShell>> {
    let at = folders.iter().position(|folder| folder.path == here);
    let listed = listed_around(at.unwrap_or(0), folders.len());
    let go = |path: PathBuf| {
        move |shell: &mut MainShell| {
            shell.dispatch(Message::BreadcrumbSegmentPressed(pane, path.clone()));
        }
    };
    let rows = folders[listed.clone()].iter().map(|folder| {
        let name = format_middle_ellipsized_text(&folder.name, FOLDER_MAX_CHARS);
        menu_item(name)
            .checked(folder.path == here)
            .on_press(go(folder.path.clone()))
    });
    let unlisted = |left: usize| {
        (left > 0).then(|| menu_item(tr!("and %1 more", left)).on_press(go(parent.into())))
    };
    let before = unlisted(listed.start).into_iter();
    let after = unlisted(folders.len() - listed.end);
    before.chain(rows).chain(after).collect()
}

/// 一共 `count` 个，第 `at` 个前后列哪些。
fn listed_around(at: usize, count: usize) -> Range<usize> {
    let last_start = count.saturating_sub(MOST_FOLDERS);
    let start = at.saturating_sub(MOST_FOLDERS / 2).min(last_start);
    start..count.min(start + MOST_FOLDERS)
}

fn padded(content: impl Into<Element<MainShell>>) -> Element<MainShell> {
    container(content)
        .padding(Edges::symmetric(6.0, 8.0))
        .corner(Corner::Control)
        .into()
}

fn segment_label(shell: &MainShell, segment: &BreadcrumbSegment) -> Element<MainShell> {
    let browser = &shell.browser;
    match &segment.kind {
        BreadcrumbSegmentKind::Home => icon(shell.pictures.symbol(IconSymbol::House))
            .size(16.0)
            .into(),
        BreadcrumbSegmentKind::Root | BreadcrumbSegmentKind::Name(_) => {
            let name = text(segment.display_text()).elide_middle();
            // 设了样式的文件夹前面带一个小的线条文件夹（颜色、小图标）。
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
    }
}

/// 地址栏平时的样子：看着的地方在哪。搜索结果是搜的那个文件夹，前面一个放大镜，点一段退出搜索去那里。点空白处改成
/// 输入框。
fn address_path(shell: &MainShell, pane: BrowserPaneId) -> Element<MainShell> {
    let tab = shell.browser.tab();
    let mut crumbs = Crumbs::default();
    let mut key = DefaultHasher::new();
    match &tab.location {
        BrowserLocation::Directory(directory) => {
            let shown = tab.shown_directory_from(directory);
            crumbs.directory(shell, pane, shown);
            shown.hash(&mut key);
        }
        BrowserLocation::Search(search) => match (search.tags_view(), search.root.query_scope()) {
            (Some(view), _) => {
                let tags = &search.filters.tags;
                crumbs.tags(shell, view, tags);
                tags_label(tags).hash(&mut key);
            }
            (None, SearchScope::Global) => {
                let everywhere = Some(tr!("All indexed locations"));
                crumbs.lead(shell, IconSymbol::Search, Tone::Text, everywhere);
            }
            (None, SearchScope::Directory(directory)) => {
                crumbs.lead(shell, IconSymbol::Search, Tone::Text, None);
                crumbs.directory(shell, pane, &directory);
                directory.hash(&mut key);
            }
        },
        BrowserLocation::Trash => {
            crumbs.lead(shell, IconSymbol::Trash, Tone::Text, Some(tr!("Trash")));
        }
        BrowserLocation::Network(place) => crumbs.network(shell, place),
        BrowserLocation::Administrator(directory) => {
            crumbs.administrator(shell, directory);
            directory.hash(&mut key);
        }
    }
    // 换了地方滑到最右，露出现在在的那一段。
    let line = scroll_across(squeeze(crumbs.parts, crumbs.floors).gap(2.0)).end_on(key.finish());
    let line = container(line)
        .width(fill())
        .height(HEIGHT)
        .align_y(Align::Center);
    let line = gestures(line).on_press(move |shell: &mut MainShell, _, _| {
        shell.dispatch(Message::AddressEditingRequested(pane));
    });
    // 点空白处是去改字，指针和输入框里一样。
    with_pointer(PointerShape::Text, line).into()
}

#[cfg(test)]
#[path = "address_tests.rs"]
mod tests;
