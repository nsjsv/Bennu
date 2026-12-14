//! 指针形状换成光标的名字（CSS 的那套）：Wayland 交给合成器（cursor-shape-v1），没有时和 X11 一样按名字在光标
//! 主题里找，老主题只有老名字（`left_ptr`、`hand2`），在 [`CursorIcon::alt_names`] 里。

pub(crate) use smithay_client_toolkit::seat::pointer::CursorIcon;
use tondo::PointerShape;

pub(crate) fn cursor_icon(shape: PointerShape) -> CursorIcon {
    match shape {
        PointerShape::Default => CursorIcon::Default,
        PointerShape::Pointer => CursorIcon::Pointer,
        PointerShape::Text => CursorIcon::Text,
        PointerShape::VerticalText => CursorIcon::VerticalText,
        PointerShape::ContextMenu => CursorIcon::ContextMenu,
        PointerShape::Help => CursorIcon::Help,
        PointerShape::Progress => CursorIcon::Progress,
        PointerShape::Wait => CursorIcon::Wait,
        PointerShape::Cell => CursorIcon::Cell,
        PointerShape::Crosshair => CursorIcon::Crosshair,
        PointerShape::Alias => CursorIcon::Alias,
        PointerShape::Copy => CursorIcon::Copy,
        PointerShape::Move => CursorIcon::Move,
        PointerShape::NoDrop => CursorIcon::NoDrop,
        PointerShape::NotAllowed => CursorIcon::NotAllowed,
        PointerShape::Grab => CursorIcon::Grab,
        PointerShape::Grabbing => CursorIcon::Grabbing,
        PointerShape::AllScroll => CursorIcon::AllScroll,
        PointerShape::ColumnResize => CursorIcon::ColResize,
        PointerShape::RowResize => CursorIcon::RowResize,
        PointerShape::ResizeNorth => CursorIcon::NResize,
        PointerShape::ResizeEast => CursorIcon::EResize,
        PointerShape::ResizeSouth => CursorIcon::SResize,
        PointerShape::ResizeWest => CursorIcon::WResize,
        PointerShape::ResizeNorthEast => CursorIcon::NeResize,
        PointerShape::ResizeNorthWest => CursorIcon::NwResize,
        PointerShape::ResizeSouthEast => CursorIcon::SeResize,
        PointerShape::ResizeSouthWest => CursorIcon::SwResize,
        PointerShape::ResizeEastWest => CursorIcon::EwResize,
        PointerShape::ResizeNorthSouth => CursorIcon::NsResize,
        PointerShape::ResizeNorthEastSouthWest => CursorIcon::NeswResize,
        PointerShape::ResizeNorthWestSouthEast => CursorIcon::NwseResize,
        PointerShape::ZoomIn => CursorIcon::ZoomIn,
        PointerShape::ZoomOut => CursorIcon::ZoomOut,
    }
}

#[cfg(test)]
mod tests {
    use super::cursor_icon;
    use tondo::PointerShape;

    #[test]
    fn every_shape_has_its_own_cursor_and_an_old_theme_name() {
        use PointerShape::*;
        let shapes = [
            Default,
            Pointer,
            Text,
            VerticalText,
            ContextMenu,
            Help,
            Progress,
            Wait,
            Cell,
            Crosshair,
            Alias,
            Copy,
            Move,
            NoDrop,
            NotAllowed,
            Grab,
            Grabbing,
            AllScroll,
            ColumnResize,
            RowResize,
            ResizeNorth,
            ResizeEast,
            ResizeSouth,
            ResizeWest,
            ResizeNorthEast,
            ResizeNorthWest,
            ResizeSouthEast,
            ResizeSouthWest,
            ResizeEastWest,
            ResizeNorthSouth,
            ResizeNorthEastSouthWest,
            ResizeNorthWestSouthEast,
            ZoomIn,
            ZoomOut,
        ];
        let icons: Vec<_> = shapes.iter().map(|shape| cursor_icon(*shape)).collect();
        for (index, icon) in icons.iter().enumerate() {
            assert!(
                !icons[..index].contains(icon),
                "{:?} 和前面的重了",
                shapes[index]
            );
        }
        // 只认老名字的光标主题（X11 上常见）也找得到最常用的几个。
        for shape in [Default, Pointer, Text, Wait, Grab, ColumnResize] {
            assert!(!cursor_icon(shape).alt_names().is_empty(), "{shape:?}");
        }
    }
}
