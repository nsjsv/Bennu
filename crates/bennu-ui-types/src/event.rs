//! 一个输入事件有没有被控件用掉。

/// 控件用掉了（`Captured`，比如聚焦的输入框吃掉了 Esc）还是没人要（`Ignored`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Status {
    Ignored,
    Captured,
}

impl Status {
    /// 两个结果合在一起：有一个用掉了就算用掉了。
    pub fn merge(self, other: Self) -> Self {
        match (self, other) {
            (Self::Ignored, Self::Ignored) => Self::Ignored,
            _ => Self::Captured,
        }
    }
}
