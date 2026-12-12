//! Tondo 的控件层。
//!
//! 应用是一个普通的结构体，状态就是它的字段。`view` 描述界面长什么样，控件旁边直接写
//! 「点了做什么」（一个改状态的方法或闭包），不用另外定义消息。框架留着上一次的控件树，
//! 状态变了重新生成描述、和上次比较，只动变了的控件；哪里要重画也是框架自己算。

mod element;
mod runtime;
mod selection;
mod theme;
mod tree;
mod units;
mod widget;
mod widgets {
    pub mod button;
    pub mod choice;
    pub mod dialog;
    pub mod icon;
    pub mod item;
    mod jelly;
    pub mod layout;
    pub mod lazy;
    pub mod list;
    pub mod menu;
    pub mod nav;
    pub mod picture;
    mod press;
    pub mod ring;
    pub mod scroll;
    mod scroller;
    pub mod segmented;
    pub mod select;
    pub mod slider;
    pub mod split;
    pub mod text;
    pub mod text_block;
    pub mod text_input;
    pub mod toast;
    pub mod tooltip;
    pub mod window;
}

pub use element::{Element, Key};
pub use runtime::Runtime;
pub use selection::Selection;
pub use theme::{Palette, Radii, Theme, Tint, Tone};
pub use tondo::PopupSide;
pub use tree::NodeId;
pub use units::{fill, share, Align, Axis, Constraints, Edges, Extent, Frame, Length};
pub use widget::{
    newer, Anchor, Animation, Change, Children, Event, EventCx, Layer, LayoutCx, Overflow, PaintCx,
    Shared, Slot, Status, Widget,
};
pub use widgets::button::{button, Button, ButtonStyle};
pub use widgets::choice::{checkbox, chip, radio, switch, Choice};
pub use widgets::dialog::{dialog, Dialog};
pub use widgets::icon::{icon, icon_button, Icon, IconButton, IconView};
pub use widgets::item::{item, Item};
pub use widgets::layout::{
    column, container, layers, masonry, row, space, wrap, Container, Flow, Masonry, Space, Stack,
};
pub use widgets::lazy::{lazy, Lazy};
pub use widgets::list::{details, grid, list, Branch, Column, Fold, List, SortOrder};
pub use widgets::menu::{context_menu, menu_item, separator, ContextMenu, MenuItem};
pub use widgets::nav::{nav, Nav};
pub use widgets::picture::{image, svg, Fit, Picture};

pub use tondo::{Image, Svg};
pub use widgets::ring::{progress_ring, ProgressRing};
pub use widgets::scroll::{scroll, Scroll};
pub use widgets::segmented::{segmented, Segmented};
pub use widgets::select::{select, Select};
pub use widgets::slider::{progress, slider, Progress, Slider};
pub use widgets::split::{split, Split};
pub use widgets::text::{rich_text, span, text, Span, Text};
pub use widgets::text_block::{paragraph, TextBlock};
pub use widgets::text_input::{text_area, text_input, TextInput};
pub use widgets::toast::{toast, Toast};
pub use widgets::tooltip::{tooltip, Tooltip};
pub use widgets::window::{drag_window, DragWindow};

use std::time::Instant;

use tondo::{Backdrop, KeyInput};

/// 一个应用。
pub trait App: Sized + 'static {
    /// 界面现在长什么样。状态改了框架会再调它，所以它只描述、不改状态。
    fn view(&self) -> Element<Self>;

    fn theme(&self) -> Theme {
        Theme::default()
    }

    fn backdrop(&self) -> Backdrop {
        Backdrop::Opaque
    }

    /// 还要不要开着：返回假时框架关窗口（自己画的关闭按钮里把状态设成假）。
    fn keep_open(&self) -> bool {
        true
    }

    /// 没有控件用掉的按键（快捷键、列表里上下选）。返回用掉没有；用掉了框架重新生成描述，
    /// 没用掉的 Tab 换焦点。
    fn shortcut(&mut self, _key: &KeyInput) -> bool {
        false
    }

    /// 应用自己有随时间变的状态（模拟的复制进度、计时）时返回真：这期间框架每帧先调
    /// [`App::tick`]，再重新生成描述。
    fn ticking(&self) -> bool {
        false
    }

    /// 把随时间变的状态推进到 `now`（按帧的时间）。
    fn tick(&mut self, _now: Instant) {}
}

/// 竖着排一组控件：`column![text("标题"), button("确定")]`。
#[macro_export]
macro_rules! column {
    ($($child:expr),* $(,)?) => {
        $crate::column(vec![$($crate::Element::from($child)),*])
    };
}

/// 横着排一组控件。
#[macro_export]
macro_rules! row {
    ($($child:expr),* $(,)?) => {
        $crate::row(vec![$($crate::Element::from($child)),*])
    };
}

/// 从左往右排，放不下折行。
#[macro_export]
macro_rules! wrap {
    ($($child:expr),* $(,)?) => {
        $crate::wrap(vec![$($crate::Element::from($child)),*])
    };
}

/// 叠在一起，后面的盖在前面的上面。
#[macro_export]
macro_rules! layers {
    ($($child:expr),* $(,)?) => {
        $crate::layers(vec![$($crate::Element::from($child)),*])
    };
}

/// 写应用常用的都在这里：`use tondo_ui::prelude::*;`。
pub mod prelude {
    pub use crate::{
        button, checkbox, chip, column, container, drag_window, fill, icon, icon_button, item,
        layers, lazy, list, masonry, nav, progress, radio, row, scroll, segmented, select, share,
        slider, space, switch, text, text_input, toast, tooltip, wrap, Align, App, ButtonStyle,
        Edges, Element, Icon, Length, Theme, Tone,
    };
    pub use tondo::FontWeight;
}
