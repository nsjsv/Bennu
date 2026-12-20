use std::cell::Cell;
use std::rc::Rc;

use crate::pointer_motion::PointerMotion;
use iced::advanced::Shell;
use iced::{mouse, Event, Point};

/// 指针最后所在的位置（窗口坐标），由窗口根部的 [`track_pointer`] 静默写入。
///
/// 位置是输入状态，不是应用状态：大多数时候只在按下、悬停重算时读一次。若每次
/// 移动都发消息，iced 每条消息都要重建所有窗口的界面并重画（高回报率鼠标每秒
/// 三百多次），所以只写这里，不打扰 update。
#[derive(Debug, Clone, Default)]
pub struct PointerPosition {
    position: Rc<Cell<Option<Point>>>,
    /// 最后一次真移动的时刻（全屏控件「停多久才藏」读它）。
    motion: PointerMotion,
}

impl PointerPosition {
    pub fn get(&self) -> Option<Point> {
        self.position.get()
    }

    pub fn set(&self, position: Option<Point>) {
        self.position.set(position);
    }

    pub fn motion(&self) -> PointerMotion {
        self.motion.clone()
    }
}

/// 跟着指针走时还没发出去的最新位置：每帧最多发一次。
///
/// 高回报率鼠标每秒上千次移动，而 iced 每条消息都要重建所有窗口的界面，逐次发会让主线程
/// 跟不上、越拖越卡；屏幕一帧只画一次，中间的位置没人看得见。下一帧的重画、或者先到的
/// 按下、松开、按键，都先把攒着的位置发出去，拖动的终点和先后不变。
#[derive(Debug, Default)]
pub struct HeldMove(Option<Point>);

impl HeldMove {
    /// 换成最新的位置，并要下一帧来把它发出去。
    pub fn hold<Message>(&mut self, position: Point, shell: &mut Shell<'_, Message>) {
        self.0 = Some(position);
        shell.request_redraw();
    }

    pub fn take(&mut self) -> Option<Point> {
        self.0.take()
    }

    /// 处理 `event` 之前该发出去的位置：移动只会换掉它，别的事件都要它先走。
    pub fn due_before(&mut self, event: &Event) -> Option<Point> {
        match event {
            Event::Mouse(mouse::Event::CursorMoved { .. }) => None,
            _ => self.take(),
        }
    }
}

#[cfg(test)]
mod tests {


}
