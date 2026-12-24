//! 无系统标题栏窗口的窗口管理（选择窗与预览窗共用）：窗口按钮、边缘缩放，以及
//! 各窗口的最大化状态。窗口自己画顶栏以后，这些就是
//! “每个窗口都有”的事，不属于某个功能模块。

use std::collections::{HashMap, HashSet};

use bennu_ui_types::{window, Size};

use crate::PickerDaemon;

#[derive(Debug, Default)]
pub(crate) struct WindowFrames {
    maximized: HashSet<window::Id>,
    /// 各窗口没最大化时的大小（关窗时记下，下次照这个开）。
    restored_sizes: HashMap<window::Id, Size>,
}

impl WindowFrames {
    /// 窗口关了：迟到的最大化观测不能让它复活。
    pub(crate) fn forget(&mut self, window: window::Id) {
        self.maximized.remove(&window);
        self.restored_sizes.remove(&window);
    }

    /// 窗口改了大小：最大化着的不算（下次打开不该是满屏的）。
    pub(crate) fn observe_size(&mut self, window: window::Id, size: Size) {
        if !self.maximized.contains(&window) {
            self.restored_sizes.insert(window, size);
        }
    }

    pub(crate) fn restored_size(&self, window: window::Id) -> Option<Size> {
        self.restored_sizes.get(&window).copied()
    }

    fn observe(&mut self, window: window::Id, maximized: bool) {
        if maximized {
            self.maximized.insert(window);
        } else {
            self.maximized.remove(&window);
        }
    }
}

pub(crate) fn accept_maximize_observed(
    daemon: &mut PickerDaemon,
    window: window::Id,
    maximized: bool,
) {
    // 只接受仍然开着的窗口：关窗后的迟到回信直接丢。
    if daemon.windows.contains_key(&window) || daemon.preview.is_preview_window(window) {
        daemon.frames.observe(window, maximized);
    }
}
