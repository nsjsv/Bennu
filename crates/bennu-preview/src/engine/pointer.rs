//! 预览画面上宿主要把指针的哪些移动作为消息交过来。
//!
//! 每条消息都要重建、重画所有窗口。大多数时候指针移动什么都不改变，宿主只记位置和时刻；只有底部
//! 控制条要按指针在不在底部那一条显隐、全屏时藏着的控件要动一下就出现，才需要消息。

use bennu_theme::pointer_motion::PointerMotion;


impl super::PreviewEngine {
    /// 宿主窗口根部的指针记录器写入这里，全屏控件到点时按它顺延（见 `video_fullscreen_idle_elapsed`）。
    pub fn share_pointer_motion(&mut self, motion: PointerMotion) {
        self.pointer_motion = motion;
    }

    pub(super) fn last_pointer_motion(&self) -> Option<std::time::Instant> {
        self.pointer_motion.last()
    }

}
