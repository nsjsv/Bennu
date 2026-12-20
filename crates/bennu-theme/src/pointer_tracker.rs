use std::cell::Cell;
use std::rc::Rc;

use crate::pointer_motion::PointerMotion;
use bennu_ui_types::Point;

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

