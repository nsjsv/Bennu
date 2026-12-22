//! `view` 返回的描述：一个控件加它的子控件，可以带 key。

use std::hash::{DefaultHasher, Hash, Hasher};

use crate::widget::Widget;

/// 在兄弟里认出同一个控件用的 key（列表里按文件、按 id 对上，不按位置）。
pub type Key = u64;

pub struct Element<S: 'static> {
    pub(crate) widget: Box<dyn Widget<S>>,
    pub(crate) children: Vec<Element<S>>,
    pub(crate) key: Option<Key>,
    pub(crate) keyboard_target: bool,
}

impl<S: 'static> Element<S> {
    pub fn new(widget: impl Widget<S>) -> Self {
        Self {
            widget: Box::new(widget),
            children: Vec::new(),
            key: None,
            keyboard_target: false,
        }
    }

    pub fn with_children(widget: impl Widget<S>, children: Vec<Element<S>>) -> Self {
        Self {
            widget: Box::new(widget),
            children,
            key: None,
            keyboard_target: false,
        }
    }

    /// 给它一个 key：兄弟换了顺序，控件跟着 key 走，悬停、动画不串到别的上面。
    pub fn key(mut self, key: impl Hash) -> Self {
        self.key = Some(hash_key(&key));
        self
    }

    /// 应用要把键盘交给内容时（[`crate::App::take_keyboard`]）给它。
    pub fn keyboard_target(mut self) -> Self {
        self.keyboard_target = true;
        self
    }
}

pub(crate) fn hash_key(key: &impl Hash) -> Key {
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish()
}

/// 给控件类型写上「能直接当元素用」（`column![text("…"), button("…")]` 里不用再包一层）。
/// 不能写成对所有控件一概成立：下游可以让 `Element<它的应用>` 自己也实现 `Widget`，两条就冲突了。
#[macro_export]
macro_rules! into_element {
    ($widget:ty) => {
        impl<S: 'static> From<$widget> for $crate::Element<S> {
            fn from(widget: $widget) -> Self {
                $crate::Element::new(widget)
            }
        }
    };
    (generic $widget:ident) => {
        impl<S: 'static> From<$widget<S>> for $crate::Element<S> {
            fn from(widget: $widget<S>) -> Self {
                $crate::Element::new(widget)
            }
        }
    };
}
