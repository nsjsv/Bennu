//! 标签条：记下指针压着哪个标签（没选中的标签悬停才出 ×，把地方让给名字）；竖着滚滚轮切标签页；
//! 标签放不下时标签条左右滚动，切到的标签在视野外就滚过去露出来。

use bennu_theme::smooth_scroll::is_gesture_end;
use iced::mouse::ScrollDelta;
use iced::widget::scrollable::AbsoluteOffset;
use crate::task::Task;

use super::super::smooth_scroll::smooth_scroll_id;
use super::super::FileBrowser;
use crate::model::{BrowserPaneId, Message, ScrollbarRegion, TabStripScroll};

/// 一个窗格标签条的滚动：报上来的位置，和上次按哪份排法把哪个标签露出来。
#[derive(Debug, Clone, Copy, Default)]
pub(in crate::app) struct TabStripState {
    scroll: Option<TabStripScroll>,
    /// 标签 id 和当时的内容宽度：标签开关动画里内容宽度在变，跟着再露一次；用户自己左右滚
    /// 不改内容宽度，不拽回来。
    revealed: Option<(usize, f32)>,
}

/// 滚轮攒够这么多才切一页：鼠标滚轮一格（一行）正好一页，触控板要滑一小段，不至于一抹就跳到头。
const TAB_WHEEL_STEP: f32 = 50.0;

impl FileBrowser {
    pub(crate) fn hovered_tab(&self) -> Option<(BrowserPaneId, usize)> {
        self.hovered_tab
    }

    /// 拖着标签时换位置；平时只记下悬停。
    pub(in crate::app) fn tab_pointer_entered(
        &mut self,
        pane_id: BrowserPaneId,
        tab_id: usize,
    ) -> Task<Message> {
        self.hovered_tab = Some((pane_id, tab_id));
        self.reorder_dragged_tab(pane_id, tab_id)
    }

    /// 迟到的旧标签离开不清掉新标签的悬停。
    pub(in crate::app) fn tab_pointer_left(
        &mut self,
        pane_id: BrowserPaneId,
        tab_id: usize,
    ) -> Task<Message> {
        if self.hovered_tab == Some((pane_id, tab_id)) {
            self.hovered_tab = None;
        }
        Task::none()
    }

    pub(in crate::app) fn accept_tab_strip_scroll(
        &mut self,
        pane_id: BrowserPaneId,
        scroll: TabStripScroll,
    ) -> Task<Message> {
        self.tab_strips.entry(pane_id).or_default().scroll = Some(scroll);
        Task::none()
    }

    /// 活动标签变了（点、键盘、滚轮、新开、关掉别的……）就把它露出来；没变不动，用户自己滚开
    /// 去看别的标签时不拽回来。入口太多，在 update 出口比一次。报上来的排法和现在的标签数对不上
    /// （刚新开、刚关掉，还没重新报），等下一次报再露。
    pub(in crate::app) fn reveal_active_tabs(&mut self) -> Task<Message> {
        let panes = &self.panes;
        self.tab_strips
            .retain(|pane_id, _| panes.iter().any(|pane| pane.id == *pane_id));
        let mut reveals = Vec::new();
        for pane in panes {
            let strip = self.tab_strips.entry(pane.id).or_default();
            let Some(scroll) = strip
                .scroll
                .filter(|scroll| scroll.tab_count == pane.tabs.len())
            else {
                continue;
            };
            let revealing = (pane.active_tab_id, scroll.content_width);
            if strip.revealed == Some(revealing) {
                continue;
            }
            strip.revealed = Some(revealing);
            let Some(index) = pane
                .tabs
                .iter()
                .position(|tab| tab.id == pane.active_tab_id)
            else {
                continue;
            };
            if let Some(offset_x) = scroll.offset_revealing(index) {
                reveals.push(crate::task::Task::iced(iced::widget::operation::scroll_to(
                    smooth_scroll_id(&ScrollbarRegion::TabStrip(pane.id)),
                    AbsoluteOffset {
                        x: Some(offset_x),
                        y: None,
                    },
                )));
            }
        }
        Task::batch(reveals)
    }

    /// 往上滚切到左边的标签页，往下滚切到右边；到头就停，不像 Ctrl+Tab 那样绕回另一头。
    pub(in crate::app) fn switch_tab_by_wheel(
        &mut self,
        pane_id: BrowserPaneId,
        delta: ScrollDelta,
    ) -> Task<Message> {
        if is_gesture_end(delta) {
            self.tab_wheel_travel = 0.0;
            return Task::none();
        }
        let travel = match delta {
            ScrollDelta::Lines { y, .. } => y * TAB_WHEEL_STEP,
            ScrollDelta::Pixels { y, .. } => y,
        };
        // 反方向从头攒，不先抵掉上一回剩下的。
        if travel * self.tab_wheel_travel < 0.0 {
            self.tab_wheel_travel = 0.0;
        }
        self.tab_wheel_travel += travel;
        let steps = (self.tab_wheel_travel / TAB_WHEEL_STEP).trunc();
        if steps == 0.0 {
            return Task::none();
        }
        self.tab_wheel_travel -= steps * TAB_WHEEL_STEP;

        self.activate_pane(pane_id);
        let open_tabs = self.open_tab_ids();
        let Some(active) = open_tabs
            .iter()
            .position(|id| *id == self.pane().active_tab_id)
        else {
            return Task::none();
        };
        let target = (active as f32 - steps).clamp(0.0, (open_tabs.len() - 1) as f32) as usize;
        self.select_tab(open_tabs[target])
    }
}

#[cfg(test)]
#[path = "strip_tests.rs"]
mod tests;
