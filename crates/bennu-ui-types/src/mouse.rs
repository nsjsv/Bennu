//! 鼠标按钮和滚轮。

/// 哪个键。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Button {
    Left,
    Right,
    Middle,
    Back,
    Forward,
    Other(u16),
}

/// 滚了多少：滚轮按格（`Lines`，高精度滚轮有小数），触控板按逻辑像素（`Pixels`）。正数往下、往右。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScrollDelta {
    Lines { x: f32, y: f32 },
    Pixels { x: f32, y: f32 },
}
