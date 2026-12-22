//! 滚动区报给状态机时带的动静。报告过「在动」之后一定还会报告一次「停下」：状态机按它决定什么时候
//! 开始做费时的事（缩略图），滚动中一闪而过的格子不做。

/// 报告时滚动区在动还是停下了。第一次见到的滚动区算停下（刚打开的目录不用等）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollMotion {
    Moving,
    Resting,
}
