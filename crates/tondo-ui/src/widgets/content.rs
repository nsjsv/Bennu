//! 包在别的控件外面、自己不占地方的控件（提示、右键菜单、手势……）装着的那一个。外面排版时问的是包着它的这一层，
//! 答的要是里面那个多大。

use crate::element::Element;
use crate::units::Frame;

/// 新描述带来的内容，交给树以后就空了；多大一建好就记下，不等交给树：外面可能还包着一层，那时就来问。
pub(crate) struct Content<S: 'static> {
    element: Option<Element<S>>,
    frame: Frame,
    pinned: bool,
}

impl<S: 'static> Content<S> {
    pub(crate) fn new(content: impl Into<Element<S>>) -> Self {
        let element = content.into();
        Self {
            frame: element.widget.frame(),
            pinned: element.widget.pinned(),
            element: Some(element),
        }
    }

    pub(crate) fn frame(&self) -> Frame {
        self.frame
    }

    pub(crate) fn pinned(&self) -> bool {
        self.pinned
    }

    /// 交给树。
    pub(crate) fn take(&mut self) -> Element<S> {
        self.element.take().expect("每份新描述都带着内容")
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tondo::PointerShape;

    use super::*;
    use crate::units::fill;
    use crate::{
        awaiting, context_menu, delayed, drag_window, drop_area, gestures, item, menu_button,
        popover, shortcuts, space, suggestions, swap, tooltip, with_pointer,
    };

    /// 占满剩下地方的东西外面包几层，都还占满：答成「按内容」的话，一行里它先把地方吃光，后面的挤成一团。
    #[test]
    fn wrappers_say_how_big_their_content_is_as_soon_as_they_are_built() {
        type Wrap = fn(Element<()>) -> Element<()>;
        let wraps: [(&str, Wrap); 14] = [
            ("手形", |content| {
                with_pointer(PointerShape::Text, content).into()
            }),
            ("放文件", |content| {
                drop_area(content, |_, _| tondo::TransferKinds::NONE, |_, _, _| {}).into()
            }),
            ("能点的", |content| item(content).into()),
            ("拖窗口", |content| drag_window(content).into()),
            ("按键", |content| shortcuts(content, |_| None).into()),
            ("菜单按钮", |content| {
                menu_button(content, |_| Vec::new()).into()
            }),
            ("右键菜单", |content| {
                context_menu(content, |_| Vec::new()).into()
            }),
            ("提示", |content| tooltip(content, "提示").into()),
            ("浮层", |content| popover(content, None).into()),
            ("建议", |content| {
                suggestions(content, Vec::<String>::new()).into()
            }),
            ("手势", |content| gestures(content).into()),
            ("换内容", |content| swap(content).into()),
            ("等着", |content| delayed(content, Duration::ZERO).into()),
            ("没读好", |content| {
                awaiting(content, Duration::ZERO).into()
            }),
        ];
        for (outer, wrap) in wraps {
            for (inner, content) in wraps {
                let wrapped = wrap(content(space(fill(), 0).into()));
                let width = wrapped.widget.frame().width;
                assert_eq!(width, fill(), "{outer}包着{inner}");
            }
        }
    }
}
