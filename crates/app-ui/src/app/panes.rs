use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bennu_ui_types::{Point, Rectangle};

use super::FileBrowser;
use crate::model::{
    displayed_address_directory, AddressEditingSession, BrowserLocation, BrowserPane,
    BrowserPaneId, BrowserPaneLayout, BrowserTab, BrowserViewMode, DirectoryCollectionPhase,
    DirectoryEntrySnapshot, ExpandedDirectory, SelectedPaths, SplitAxis, SplitRegion,
};
use crate::thumbnail_cache::ColumnViewport;

/// 拉着的标签离窗格区的边多近（占整个宽、高的几成）才算停在边上。
const SPLIT_EDGE: f32 = 0.25;
/// 分屏时另一边最上面这么高是它的标签条。
const TAB_STRIP_HEIGHT: f32 = 40.0;

#[derive(Clone, Copy)]
pub(crate) struct BrowserPaneView<'a> {
    pub(crate) id: BrowserPaneId,
    pub(crate) location: &'a BrowserLocation,
    pub(crate) entries: &'a DirectoryEntrySnapshot,
    pub(crate) listing_source: Option<&'a crate::model::ListingSource>,
    pub(crate) selected_paths: &'a SelectedPaths,
    pub(crate) deepest_open_column_directory: Option<&'a PathBuf>,
    pub(crate) expanded_directories: &'a HashMap<PathBuf, ExpandedDirectory>,
    pub(crate) column_viewports: &'a HashMap<PathBuf, ColumnViewport>,
    pub(crate) list_viewport: Option<ColumnViewport>,
    pub(crate) list_rows: &'a crate::transfer_placeholder_view::ListRowCache,
    pub(crate) selection_summary: &'a crate::selection_summary::SelectionSummaryCache,
    pub(crate) root_groups: &'a crate::root_groups::RootGroupsCache,
    pub(crate) view_mode: BrowserViewMode,
    pub(crate) tabs: &'a [BrowserTab],
    pub(crate) active_tab_id: usize,
    pub(crate) address_editing: Option<&'a AddressEditingSession>,
    pub(crate) directory_collection_phase: DirectoryCollectionPhase,
}

impl<'a> BrowserPaneView<'a> {
    /// 正在看的真实目录；回收站没有。
    pub(crate) fn current_directory(&self) -> Option<&'a Path> {
        self.location.directory()
    }

    /// 现在这个标签是标签条上的第几个。
    pub(crate) fn active_tab_index(&self) -> usize {
        self.tabs
            .iter()
            .position(|tab| tab.id == self.active_tab_id)
            .expect("窗格的活动标签在它的标签里")
    }

    /// 地址栏面包屑与路径补全依据的目录；回收站不是目录，没有。
    pub(crate) fn address_bar_directory(&self) -> Option<&'a Path> {
        let current_directory = self.current_directory()?;
        Some(displayed_address_directory(
            current_directory,
            self.view_mode,
            self.deepest_open_column_directory,
        ))
    }
}

impl FileBrowser {
    pub(crate) fn active_pane_id(&self) -> BrowserPaneId {
        self.pane_layout.active()
    }

    pub(crate) fn active_tab_id(&self) -> usize {
        self.pane().active_tab_id
    }

    /// 活动窗格。`pane_layout.active()` 必指向 `panes` 里的一项，是布局的
    /// 不变量（创建、拆分、合并、会话恢复各自保证一次）。
    pub(crate) fn pane(&self) -> &BrowserPane {
        let active = self.active_pane_id();
        self.panes
            .iter()
            .find(|pane| pane.id == active)
            .expect("the active pane exists")
    }

    pub(crate) fn pane_mut(&mut self) -> &mut BrowserPane {
        let active = self.active_pane_id();
        self.panes
            .iter_mut()
            .find(|pane| pane.id == active)
            .expect("the active pane exists")
    }

    /// 活动窗格的活动标签：浏览状态唯一的那份。
    pub(crate) fn tab(&self) -> &BrowserTab {
        self.pane().tab()
    }

    /// 窗格 `pane_id` 现在的标签（分屏时不一定是活动窗格的）。
    pub(crate) fn pane_tab(&self, pane_id: BrowserPaneId) -> &BrowserTab {
        self.pane_by_id(pane_id)
            .expect("画的、交回来的窗格都是现在有的")
            .tab()
    }

    pub(crate) fn tab_mut(&mut self) -> &mut BrowserTab {
        self.pane_mut().tab_mut()
    }

    /// 窗格区的窗口 y 起点：内容顶栏（工具栏）下方。
    pub(super) fn main_panes_area_top(&self) -> f32 {
        self.main_toolbar_height()
    }

    /// 内容栏宽度：侧栏右边整段（工具栏、窗格、预览面板、终端抽屉都在这一栏里）。
    pub(crate) fn main_content_width(&self) -> f32 {
        self.main_window_width - self.sidebar_layout_width()
    }

    pub(crate) fn pane_view(&self, pane_id: BrowserPaneId) -> Option<BrowserPaneView<'_>> {
        let pane = self.pane_by_id(pane_id)?;
        let tab = pane.tab();
        let address_editing = self
            .address_editing
            .as_ref()
            .filter(|editing| editing.pane_id == pane_id)
            .map(|editing| &editing.session);
        // hover、重命名、文件拖拽和标签动画只属于活动窗格的交互，其它窗格静态呈现。
        Some(BrowserPaneView {
            id: pane_id,
            location: &tab.location,
            entries: &tab.entries,
            listing_source: tab.listing_source.as_ref(),
            selected_paths: &tab.selected_paths,
            deepest_open_column_directory: tab.deepest_open_column_directory.as_ref(),
            expanded_directories: &tab.expanded_directories,
            column_viewports: &pane.column_viewports,
            list_viewport: pane.list_viewport,
            list_rows: &pane.list_rows,
            selection_summary: &pane.selection_summary,
            root_groups: &tab.root_groups,
            view_mode: tab.view_mode(),
            tabs: &pane.tabs,
            active_tab_id: pane.active_tab_id,
            address_editing,
            directory_collection_phase: tab.directory_collection_phase,
        })
    }

    pub(super) fn pane_by_id(&self, pane_id: BrowserPaneId) -> Option<&BrowserPane> {
        self.panes.iter().find(|pane| pane.id == pane_id)
    }

    pub(super) fn pane_by_id_mut(&mut self, pane_id: BrowserPaneId) -> Option<&mut BrowserPane> {
        self.panes.iter_mut().find(|pane| pane.id == pane_id)
    }

    pub(crate) fn pane_content_width_for(&self, pane_id: BrowserPaneId) -> f32 {
        let content_width = self.split_content_width();
        match self.pane_layout {
            BrowserPaneLayout::Split {
                axis: SplitAxis::Horizontal,
                ..
            } => self.pane_layout.pane_extent(pane_id, content_width),
            BrowserPaneLayout::Single { .. } | BrowserPaneLayout::Split { .. } => content_width,
        }
    }

    pub(super) fn activate_pane(&mut self, pane_id: BrowserPaneId) {
        if pane_id == self.active_pane_id() || self.pane_by_id(pane_id).is_none() {
            return;
        }

        self.cancel_address_editing();
        self.pane_layout = self.pane_layout.with_active(pane_id);
        self.reset_active_pane_context();
    }

    pub(super) fn new_pane_id(&mut self) -> BrowserPaneId {
        let pane_id = BrowserPaneId(self.next_pane_id);
        self.next_pane_id += 1;
        pane_id
    }

    /// 所有窗格合起来在主窗口里的哪。
    pub(super) fn panes_area(&self) -> Rectangle {
        let top = self.main_panes_area_top();
        Rectangle {
            x: self.sidebar_layout_width(),
            y: top,
            width: self.split_content_width(),
            height: self.main_window_height - top - self.bottom_drawer_height(),
        }
    }

    /// 窗格在最左边，挨着侧栏（侧栏藏着时挨着窗口的边）。
    pub(crate) fn pane_is_leftmost(&self, pane_id: BrowserPaneId) -> bool {
        match self.pane_layout {
            BrowserPaneLayout::Split {
                axis: SplitAxis::Horizontal,
                first,
                ..
            } => pane_id == first,
            BrowserPaneLayout::Single { .. } | BrowserPaneLayout::Split { .. } => true,
        }
    }

    /// 窗格在最上面，挨着顶栏；不是的上面是分界线。
    pub(crate) fn pane_is_topmost(&self, pane_id: BrowserPaneId) -> bool {
        match self.pane_layout {
            BrowserPaneLayout::Split {
                axis: SplitAxis::Vertical,
                first,
                ..
            } => pane_id == first,
            BrowserPaneLayout::Single { .. } | BrowserPaneLayout::Split { .. } => true,
        }
    }

    /// 从 `source` 拉出来的标签停在主窗口的 `position` 时，松手分到哪一边。没分屏时停在四边（中间不分）；分着时停在
    /// 另一个窗格上是挪过去，停在和分界线垂直的两边上是换个方向分。
    pub(super) fn pulled_tab_lands_at(
        &self,
        source: BrowserPaneId,
        position: Point,
    ) -> Option<SplitRegion> {
        let area = self.panes_area();
        if !area.contains(position) {
            return None;
        }
        let (x, y) = (position.x - area.x, position.y - area.y);
        let sides = [
            (SplitRegion::Left, x / area.width),
            (SplitRegion::Right, 1.0 - x / area.width),
            (SplitRegion::Top, y / area.height),
            (SplitRegion::Bottom, 1.0 - y / area.height),
        ];
        let (nearest, distance) = sides
            .into_iter()
            .min_by(|(_, a), (_, b)| a.total_cmp(b))
            .expect("四边");
        match self.pane_layout {
            BrowserPaneLayout::Single { .. } => (distance < SPLIT_EDGE).then_some(nearest),
            BrowserPaneLayout::Split {
                axis,
                first,
                first_portion,
                ..
            } => {
                // 标签条那么高的一条不算上边：停在另一边的标签条上是挪过去。
                let on_tabs = y < TAB_STRIP_HEIGHT;
                if nearest.axis() != axis && distance < SPLIT_EDGE && !on_tabs {
                    return Some(nearest);
                }
                let (along, before, after) = match axis {
                    SplitAxis::Horizontal => {
                        (x / area.width, SplitRegion::Left, SplitRegion::Right)
                    }
                    SplitAxis::Vertical => (y / area.height, SplitRegion::Top, SplitRegion::Bottom),
                };
                let over_first = along < f32::from(first_portion) / 1000.0;
                let home = over_first == (source == first);
                (!home).then_some(if over_first { before } else { after })
            }
        }
    }

    /// 拉着的标签松手会占的那一块；停在分不了的地方、拉着时把它关了（标签条不再报它松手）就没有。
    pub(crate) fn pulled_tab_landing(&self) -> Option<Rectangle> {
        let pulled = self.pulled_tab.as_ref()?;
        let mut tabs = self.pane_view(pulled.source_pane_id)?.tabs.iter();
        tabs.find(|tab| tab.id == pulled.tab_id)?;
        let region = pulled.lands?;
        let area = self.panes_area();
        let first = match self.pane_layout {
            BrowserPaneLayout::Split {
                axis,
                first_portion,
                ..
            } if axis == region.axis() => f32::from(first_portion) / 1000.0,
            BrowserPaneLayout::Split { .. } | BrowserPaneLayout::Single { .. } => 0.5,
        };
        let (start, share) = match region.places_dragged_first() {
            true => (0.0, first),
            false => (first, 1.0 - first),
        };
        Some(match region.axis() {
            SplitAxis::Horizontal => Rectangle {
                x: area.x + area.width * start,
                width: area.width * share,
                ..area
            },
            SplitAxis::Vertical => Rectangle {
                y: area.y + area.height * start,
                height: area.height * share,
                ..area
            },
        })
    }

    /// 活动窗格换了（切换、拆分、合并、恢复会话）之后，清掉只属于上一个
    /// 窗格的交互状态。浏览状态不需要搬运：它本来就只在各窗格自己手里。
    pub(super) fn reset_active_pane_context(&mut self) {
        self.hovered_entry = None;
        self.cursor_paste_directory = None;
        self.clear_column_interaction_context();
        self.pending_keyboard_column_focus = None;
        self.move_gallery_session();
        self.follow_terminal_panel_directory();
    }

    /// 窗格区实际宽度。右侧停靠区与窗格同排挤占宽度：网格列数、分屏、
    /// 多栏都按这个宽度排，漏减停靠区会让最右侧内容排到它底下被盖住（#2）。
    pub(super) fn split_content_width(&self) -> f32 {
        (self.main_content_width() - self.right_dock_layout_width()).max(1.0)
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn open_preview_panel_narrows_the_pane_width_it_sits_beside() {
        // #2：网格列数按窗格宽度排；面板开着却没扣掉，最右边几列就排到面板底下被盖住。
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        browser.main_window_width = 1_200.0;
        browser.sidebar_width_when_shown = 180.0;
        assert_eq!(
            browser.pane_content_width_for(BrowserPaneId::PRIMARY),
            1_020.0
        );

        browser.right_dock.toggle_visible();
        let panel_width = browser.right_dock_effective_width();
        assert!(panel_width > 0.0);
        assert_eq!(
            browser.pane_content_width_for(BrowserPaneId::PRIMARY),
            1_020.0 - panel_width
        );

        browser.pane_layout = BrowserPaneLayout::Split {
            axis: SplitAxis::Horizontal,
            first: BrowserPaneId::PRIMARY,
            second: BrowserPaneId(1),
            active: BrowserPaneId::PRIMARY,
            first_portion: 500,
        };
        let split_total = browser.pane_content_width_for(BrowserPaneId::PRIMARY)
            + browser.pane_content_width_for(BrowserPaneId(1));
        assert!(split_total <= 1_020.0 - panel_width + 0.5);
    }
}
