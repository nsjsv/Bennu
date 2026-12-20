//! 标签条：记下指针压着哪个标签（没选中的标签悬停才出 ×，把地方让给名字）；竖着滚滚轮切标签页；
//! 标签放不下时标签条左右滚动，切到的标签在视野外就滚过去露出来。

use crate::task::{Task, UiTask};

use super::super::FileBrowser;
use crate::model::{Message, ScrollbarRegion, TabStripScroll};
use crate::ui_request::{ScrollArea, UiRequest};

/// 一个窗格标签条的滚动：报上来的位置，和上次按哪份排法把哪个标签露出来。
#[derive(Debug, Clone, Copy, Default)]
pub(in crate::app) struct TabStripState {
    scroll: Option<TabStripScroll>,
    /// 标签 id 和当时的内容宽度：标签开关动画里内容宽度在变，跟着再露一次；用户自己左右滚
    /// 不改内容宽度，不拽回来。
    revealed: Option<(usize, f32)>,
}

impl FileBrowser {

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
                reveals.push(Task::ui(UiRequest::ScrollTo {
                    area: ScrollArea::Smooth(ScrollbarRegion::TabStrip(pane.id)),
                    x: Some(offset_x),
                    y: None,
                }));
            }
        }
        Task::batch(reveals)
    }

}

#[cfg(test)]
#[path = "strip_tests.rs"]
mod tests;
