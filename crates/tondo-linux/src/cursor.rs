//! 指针形状换成光标的名字（CSS 的那套）：Wayland 交给合成器（cursor-shape-v1），没有时和 X11 一样按名字在光标
//! 主题里找，老主题只有老名字（`left_ptr`、`hand2`），在 [`CursorIcon::alt_names`] 里。[`PointerShape::Hidden`] 没有
//! 名字：不显示光标，两边各自处理（Wayland 交一个空的光标面，X11 用一个全透明的光标）。

pub(crate) use smithay_client_toolkit::seat::pointer::CursorIcon;
use tondo::PointerShape;

/// 光标的名字；[`PointerShape::Hidden`] 是 `None`（不显示）。
pub(crate) fn cursor_icon(shape: PointerShape) -> Option<CursorIcon> {
    let icon = match shape {
        PointerShape::Default => CursorIcon::Default,
        PointerShape::Pointer | PointerShape::Link => CursorIcon::Pointer,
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
        PointerShape::Hidden => return None,
    };
    Some(icon)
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
        let icons: Vec<_> = shapes
            .iter()
            .map(|shape| cursor_icon(*shape).expect("看得见的形状都有名字"))
            .collect();
        for (index, icon) in icons.iter().enumerate() {
            assert!(
                !icons[..index].contains(icon),
                "{:?} 和前面的重了",
                shapes[index]
            );
        }
        // 只认老名字的光标主题（X11 上常见）也找得到最常用的几个。
        for shape in [Default, Pointer, Text, Wait, Grab, ColumnResize] {
            let icon = cursor_icon(shape).expect("看得见的形状都有名字");
            assert!(!icon.alt_names().is_empty(), "{shape:?}");
        }
        assert_eq!(cursor_icon(Hidden), None, "藏起来的没有名字");
    }
}
