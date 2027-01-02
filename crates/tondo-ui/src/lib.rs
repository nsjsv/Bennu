//! Tondo 的控件层。
//!
//! 应用是一个普通的结构体，状态就是它的字段。`view` 描述界面长什么样，控件旁边直接写
//! 「点了做什么」（一个改状态的方法或闭包），不用另外定义消息。框架留着上一次的控件树，
//! 状态变了重新生成描述、和上次比较，只动变了的控件；哪里要重画也是框架自己算。

mod element;
mod event_cx;
pub mod glide;
mod glow;
mod handle;
pub mod highlight;
mod labels;
pub mod markdown;
#[cfg(feature = "test-support")]
pub mod readable;
mod runtime;
mod scaled_picture;
mod selection;
pub mod subscription;
pub mod task;
mod theme;
mod tree;
mod units;
mod widget;
mod widgets {
    pub(crate) mod appear;
    pub(crate) mod arrow;
    pub mod between;
    pub mod blank;
    pub mod button;
    pub(crate) mod caret_breath;
    pub mod carry;
    pub mod checkerboard;
    pub mod choice;
    mod chosen_block;
    mod comings;
    pub(crate) mod content;
    pub mod context_menu;
    pub mod delayed;
    pub mod dialog;
    pub mod dock;
    mod dock_cell;
    mod dock_cells;
    pub mod dots;
    pub mod drop_area;
    pub mod edit_menu;
    pub mod faded;
    pub mod fitted;
    pub mod flow;
    pub mod fluid;
    pub mod gathering;
    pub mod gestures;
    mod glass;
    pub mod hover_caption;
    pub mod hover_overlay;
    pub mod icon;
    pub mod in_place;
    pub mod item;
    pub(crate) mod jelly;
    pub mod key_capture;
    pub mod landing_area;
    pub mod layout;
    pub mod lazy;
    pub mod list;
    pub mod menu;
    pub mod menu_button;
    pub mod menu_item;
    pub mod morph;
    pub mod nav;
    pub mod option_card;
    pub mod overflow_row;
    pub mod pages;
    mod panel;
    pub mod picture;
    pub mod pile;
    pub mod pocket;
    pub mod pointer;
    pub mod popover;
    pub(crate) mod press;
    pub mod pull_grid;
    pub(crate) mod pulled_tab;
    pub mod records;
    pub mod reorder;
    pub mod reorder_bar;
    pub mod reorder_row;
    pub mod reveal;
    pub mod ring;
    pub mod scroll;
    pub mod scroll_across;
    pub mod scroll_bar;
    pub(crate) mod scroll_rail;
    pub(crate) mod scroller;
    pub mod segmented;
    pub mod select;
    pub(crate) mod selection_edges;
    pub mod share_line;
    pub mod shortcuts;
    mod slide;
    pub mod slider;
    pub(crate) mod slider_hint;
    mod sliding;
    pub mod split;
    pub mod split_button;
    pub mod spotlight;
    pub mod squeeze;
    pub mod stage;
    pub mod stretch;
    pub mod strip;
    pub mod suggestions;
    pub mod swap;
    pub mod tag;
    pub mod tag_strip;
    pub mod text;
    pub mod text_block;
    pub mod text_input;
    mod thumb;
    pub mod toast;
    pub mod tooltip;
    mod type_ahead;
    pub mod unfold;
    pub mod video;
    pub mod window;
    pub mod zoom_image;
}

pub use element::{Element, Key};
pub use glow::{Parking, Spot, HOVER_LAYER};
pub use handle::Handle;
pub use labels::Labels;
pub use markdown::{markdown, marked_markdown};
pub use runtime::{FrameStats, Runtime};
pub use scaled_picture::{ScaledPicture, WHOLE};
pub use selection::Selection;
pub use subscription::Subscription;
pub use task::Task;
pub use theme::{
    Corner, Grounds, Palette, Radii, TextSize, TextSizes, Theme, Tint, Tone, CONTROL_HEIGHT,
};
pub use tondo::accesskit;
pub use tondo::{
    Activation, ClipboardWrite, DragOrigin, Parent, PointerShape, PopupSide, Rendering,
    SystemSettings, Tray, TrayEvent, TrayItem, Window, WindowId, WindowState, MAIN_WINDOW,
};

/// 键盘上按的键（接键的控件交给应用的，如 [`Gestures::on_key`]）。和描述里认控件的 [`Key`] 不是一回事。
pub mod keyboard {
    pub use tondo::{Key, KeyInput, Modifiers};
}
pub use tree::NodeId;
pub use units::{fill, share, Align, Axis, Constraints, Edges, Extent, Frame, Length};
pub use widget::{
    newer, AccessCx, Anchor, Animation, Change, Children, Edge, Event, EventCx, Layer, LayoutCx,
    Overflow, PaintCx, PointerReach, Pressed, Shared, Slot, Status, Widget,
};
pub use widgets::between::{between, Between};
pub use widgets::blank::{blank, blank_line};
pub use widgets::button::{button, Button, ButtonStyle};
pub use widgets::carry::{carry_area, see_through};
pub use widgets::checkerboard::{checkerboard, Checkerboard};
pub use widgets::choice::{checkbox, chip, mixed_chip, radio, switch, Choice, Dot};
pub use widgets::context_menu::{context_menu, ContextMenu};
pub use widgets::delayed::{delayed, Delayed};
pub use widgets::dialog::{dialog, Dialog};
pub use widgets::dock::{dock, Dock, DockDrop};
pub use widgets::dots::{dots, Dots};
pub use widgets::drop_area::{drop_area, DropArea};
pub use widgets::edit_menu::{EditCommand, EditMenu, Editing};
pub use widgets::fitted::{fitted, Fitted};
pub use widgets::flow::{wrap, Flow};
pub use widgets::fluid::{fluid, Fluid};
pub use widgets::gathering::{gathering, Gathering};
pub use widgets::gestures::{gestures, Gestures, KeyAction, Wheel};
pub use widgets::hover_caption::{hover_caption, HoverCaption};
pub use widgets::hover_overlay::{hover_overlay, HoverOverlay, HOVER_OVERLAY_IDLE};
pub use widgets::icon::{icon, icon_button, Icon, IconButton, IconView, BUTTON_ICON};
pub use widgets::in_place::{in_place, InPlace};
pub use widgets::item::{item, Item};
pub use widgets::key_capture::{key_capture, KeyCapture};
pub use widgets::landing_area::{landing_area, LandingArea};
pub use widgets::layout::{
    card_grid, column, container, layers, row, rule, space, CardGrid, Container, Rule, Space, Stack,
};
pub use widgets::lazy::{lazy, Lazy};
pub use widgets::list::{
    columnar, details, filmstrip, grid, list, wall, Branch, Column, Fold, List, ListPlace,
    ScrollMotion, Settled, SortOrder, Unfolded,
};
pub use widgets::menu::button_row::menu_button_grid;
pub use widgets::menu_button::{arrow_choices, choice_button, menu_button, MenuButton};
pub use widgets::menu_item::{
    menu_buttons, menu_dot, menu_dots, menu_item, row_button, separator, MenuDot, MenuItem,
    RowButton,
};
pub use widgets::morph::{morph, morph_tag, Morph};
pub use widgets::nav::{nav, nav_entry, sizes as nav_sizes, Nav, NavEntry, NavMark, Presence};
pub use widgets::option_card::{option_card, OptionCard};
pub use widgets::overflow_row::{choice_row, drop_row, overflow_row, OverflowRow, Yields};
pub use widgets::pages::{pages, Pages};
pub use widgets::picture::{image, svg, Fit, Picture};
pub use widgets::pile::{pile, Pile};
pub use widgets::pocket::{pocket, Photo, MOST_PHOTOS};

pub use tondo::{Image, Resample, Svg, VideoFrame};
pub use widgets::faded::{faded, Faded};
pub use widgets::pointer::{with_pointer, WithPointer};
pub use widgets::records::{records, Records};
pub use widgets::pull_grid::{pull_grid, CellGrid, PullGrid};
pub use widgets::reorder::{reorder, Reorder};
pub use widgets::reorder_bar::{reorder_bar, BarEnd, BarSlot, ReorderBar, ReorderBarElement};
pub use widgets::reorder_row::{reorder_row, Landing, Pull, ReorderRow};
pub use widgets::reveal::{reveal, Reveal};
pub use widgets::ring::{progress_ring, ProgressRing};
pub use widgets::scroll::{scroll, Scroll};
pub use widgets::scroll_across::{scroll_across, ScrollAcross};
pub use widgets::scroll_bar::{scroll_bar, ScrollBar};
/// 滚动区右边留给滚动条的那一条多宽（逻辑像素）：里面的东西要和外面的左右对称时扣掉它。
pub const SCROLL_GUTTER: f32 = widgets::scroller::GUTTER;
pub use widgets::popover::{popover, Popover};
pub use widgets::segmented::{segmented, Segmented};
pub use widgets::select::{select, Select};
pub use widgets::share_line::share_line;
pub use widgets::shortcuts::{shortcuts, Shortcuts};
pub use widgets::slider::{progress, slider, Progress, Slider};
pub use widgets::split::{split, Split};
pub use widgets::split_button::{split_button, SplitButton};
pub use widgets::spotlight::{spotlight, Spotlight};
pub use widgets::squeeze::{squeeze, Squeeze};
pub use widgets::stage::stage;
pub use widgets::stretch::{stretch, Stretch};
pub use widgets::strip::{strip, Strip};
pub use widgets::suggestions::{suggestions, Suggestions};
pub use widgets::swap::{awaiting, come_and_go, swap, Swap};
pub use widgets::tag::{tag, Tag};
pub use widgets::tag_strip::{tag_strip, TagStrip};
pub use widgets::text::{awaited, rich_text, span, text, Span, Text};
pub use widgets::text_block::{paragraph, rich_paragraph, TextBlock};
pub use widgets::text_input::{folded_input, password_input, text_area, text_input, TextInput};
pub use widgets::toast::{toast, Toast};
pub use widgets::tooltip::{tooltip, Tooltip};
pub use widgets::unfold::{unfold, Unfold};
pub use widgets::video::{video, Video};
pub use widgets::window::{drag_window, window_button, DragWindow, WindowButton};
pub use widgets::zoom_image::{zoom_image, ZoomImage};

/// 应用要读的是哪个剪贴板（[`App::clipboard_read`]）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardRead {
    /// Ctrl+C、Ctrl+V 那一个。
    Clipboard,
    /// 主选区：选中的字，中键粘贴的那一个。
    Primary,
    /// Ctrl+V 那一个里的原样字节：这几个 MIME 里排在最前面、对方也给了的那一种。读到了交给
    /// [`App::pasted_format`]。
    Format(&'static [&'static str]),
}

use std::time::Instant;

use tondo::{KeyInput, Modifiers, PointerButton};

/// 一个应用。
pub trait App: Sized + 'static {
    /// 现在开着哪些窗口（[`Window`]：编号、标题、大小、窗口底）。开关窗口就是改状态，这里报的跟着变；
    /// 一个都不报、也没有托盘图标（[`App::tray`]）了程序退出。默认一个 [`MAIN_WINDOW`]。
    fn windows(&self) -> Vec<Window> {
        vec![Window::new(MAIN_WINDOW, "")]
    }

    /// 窗口 `window` 里现在长什么样。状态改了框架会再调它（每个窗口都调：别的窗口可能也看这份状态），
    /// 所以它只描述、不改状态。几个窗口共用一份状态，回调里要分窗口的就把编号捕获进去。
    fn view(&self, window: WindowId) -> Element<Self>;

    fn theme(&self) -> Theme {
        Theme::default()
    }

    /// 界面整体放大几倍（应用自己的「界面字号」设置）：字、图标、间距一起放大，窗口的大小（[`Window`] 里写的是
    /// 不放大时的）也跟着放大。变了所有窗口重排、整面重画。默认 1。
    fn zoom(&self) -> f32 {
        1.0
    }

    /// 应用自己的「动画」设置：返回假时所有动画直接到位，不弹、不滑、不淡（不喜欢动画的用户）。系统设置里开着
    /// 「少动画」时不管这里都直接到位。默认真。
    fn animations(&self) -> bool {
        true
    }

    /// 窗口 `window` 用什么画：变了框架给它换上新的画布、整面重画。默认 CPU。
    fn rendering(&self, _window: WindowId) -> Rendering {
        Rendering::Cpu
    }

    /// 要关窗口 `window`：窗口管理器的关闭（标题栏的叉、快捷键），或者自己画的关闭按钮
    /// （[`EventCx::close_window`]）。有几个窗口的程序把它从状态里去掉（[`App::windows`] 不再报它）、
    /// 返回真；要拦着不关（还没存）也返回真。默认返回假：退出整个程序。
    fn close(&mut self, _window: WindowId) -> bool {
        false
    }

    /// 在窗口 `window` 上按下了 `button`（不管哪个控件接了，菜单开着时那一下只收菜单、不算）：点窗口任何地方
    /// 都要做的事（收起提示条、关掉跟着别处走的窗口）在这里做。返回真框架重新生成描述。
    fn pressed(&mut self, _window: WindowId, _button: PointerButton) -> bool {
        false
    }

    /// 窗口 `window` 里没有控件用掉的按键（快捷键、列表里上下选）。返回用掉没有；用掉了框架重新
    /// 生成描述，没用掉的 Tab 换焦点。
    fn shortcut(&mut self, _window: WindowId, _key: &KeyInput) -> bool {
        false
    }

    /// 按着的修饰键（Ctrl、Shift、Alt）变了，在窗口 `window` 上：状态里要看的（拖放时按着 Ctrl 是复制、
    /// 按着 Alt 菜单里多几项）记下来。返回真框架重新生成描述。
    fn modifiers(&mut self, _window: WindowId, _modifiers: Modifiers) -> bool {
        false
    }

    /// 拖着的东西进了窗口 `window`：有哪几种、谁拖的；走了、放下了是 `None`。要把放得进的地方提前亮出来的记下来，
    /// 框架接着重新描述。在窗口里挪不再说。
    fn dragged_in(&mut self, _window: WindowId, _dragged: Option<(tondo::TransferKinds, DragOrigin)>) {}

    /// 应用自己有随时间变的状态（模拟的复制进度、计时）时返回真：这期间框架每帧先调
    /// [`App::tick`]，再重新生成描述。
    fn ticking(&self) -> bool {
        false
    }

    /// 把随时间变的状态推进到 `now`（按帧的时间）。
    fn tick(&mut self, _now: Instant) {}

    /// 框架开始跑时调一次，给一个能带到别的线程去的句柄：存进状态里，后台活干完了用它把结果交回界面
    /// （[`Handle::update`]）。
    fn started(&mut self, _handle: Handle<Self>) {}

    /// 窗口 `window` 画帧的统计：接连画的一阵停下了报一次，画得久的一阵里每半秒也报一次（刷新率、
    /// 平均、1% low、最慢一帧花了多久）。要显示的（演示程序的状态栏）存下来、返回真，框架重新描述；
    /// 只为把它显示出来多画的那一阵不再报。
    fn frame_stats(&mut self, _window: WindowId, _stats: FrameStats) -> bool {
        false
    }

    /// 托盘里要不要有图标、什么样（[`Tray`]）：开关就是改状态，这里报的跟着变。默认没有。
    fn tray(&self) -> Option<Tray> {
        None
    }

    /// 窗口都关了还在后台做事（关窗口时没做完的复制、移动）：一个窗口都不报时程序也先不退，做完了再退。
    fn background_work(&self) -> bool {
        false
    }

    /// 托盘那边点了图标、点了菜单里的一项；框架接着重新描述。
    fn tray_event(&mut self, _event: TrayEvent) {}

    /// 要开的别的程序（「打开方式」、用默认程序打开），各一个编号：开程序就是把它记进状态，这里报着。框架向
    /// 窗口管理器要激活令牌，到了交给 [`App::launch_token`]，应用这时才真的开、不再报它。
    fn launches(&self) -> Vec<u64> {
        Vec::new()
    }

    /// 应用自己要放进剪贴板的（复制路径、复制收到的文字）：框架每处理完一件事取一次，取走的就不再报。
    /// 控件处理输入时要复制的（输入框里的 Ctrl+C）不经这里。
    fn clipboard_writes(&mut self) -> Vec<ClipboardWrite> {
        Vec::new()
    }

    /// 应用自己要读剪贴板里的字（终端右键菜单里的「粘贴」）：窗口 `window` 要读哪一个，框架每处理完一件事问一次，
    /// 读到了交给 [`App::pasted`]。控件处理输入时要读的（输入框里的 Ctrl+V）不经这里。
    fn clipboard_read(&mut self, _window: WindowId) -> Option<ClipboardRead> {
        None
    }

    /// 要不要把键盘交给这个窗口里标着 [`Element::keyboard_target`] 的控件（内容刚出现、盖着它的条刚关掉）。
    /// 答了「要」应用就不再报；窗口里还没有这样的控件就等它出来，等的时候用户点了别处就算了。
    fn take_keyboard(&mut self, _window: WindowId) -> bool {
        false
    }

    /// 应用要在窗口 `window` 里从键盘打开右键菜单时返回一次真（自己定哪个键打开它），框架每处理完一件事问
    /// 一次：拿着焦点的控件外面包着的右键菜单对着选中的那一项弹出。
    fn keyboard_menu(&mut self, _window: WindowId) -> bool {
        false
    }

    /// 应用把按下的键换成了另一个（字母当方向键用）时给一次换成的那个，框架每处理完一件事问一次：交给拿着焦点的
    /// 控件，它没用掉就算了，不再问 [`App::shortcut`]。
    fn key_instead(&mut self, _window: WindowId) -> Option<tondo::KeyInput> {
        None
    }

    /// 应用要读的剪贴板（[`App::clipboard_read`]）读到了；里面不是字时是 `None`。框架接着重新描述。
    fn pasted(&mut self, _window: WindowId, _text: Option<String>) {}

    /// 按格式名读的剪贴板（[`ClipboardRead::Format`]）读到了：格式名和字节；剪贴板里一种都没有是
    /// `Ok(None)`。框架接着重新描述。
    fn pasted_format(
        &mut self,
        _window: WindowId,
        _read: Result<Option<(String, Vec<u8>)>, String>,
    ) {
    }

    /// 编号 `id` 的令牌到了（要不到是 `None`，照样开）：放进新程序的环境变量 `XDG_ACTIVATION_TOKEN` 和
    /// `DESKTOP_STARTUP_ID`，它的窗口凭它拿到焦点。框架接着重新描述。
    fn launch_token(&mut self, _id: u64, _token: Option<String>) {}

    /// 框架自己画的字（输入框、能选的字的右键菜单），按界面语言给。默认英文。
    fn labels(&self) -> Labels {
        Labels::default()
    }

    /// 系统设置读到了、变了。少动画、字体缩放、双击间隔框架自己照办；深浅、强调色、高对比由应用照它换配色
    /// （[`App::theme`]），框架接着重新描述。没有设置门户时不调。
    fn system_settings(&mut self, _settings: SystemSettings) {}

    /// 窗口 `window` 的大小变了（放大前的逻辑像素，和 [`Window`] 里写的同一种单位）：窗口管理器给的、用户拖的。
    /// 要记住窗口大小的存下来；是不是用户拖的看 [`App::window_state`]（平铺、最大化时是布局定的），它在大小
    /// 之前到。框架接着重新描述。
    fn resized(&mut self, _window: WindowId, _size: (u32, u32)) {}

    /// 窗口 `window` 在哪块屏幕上（刚放上去、挪了屏幕、屏幕变了、整体放大变了）。缩放里含整体放大：物理像素除以它，和
    /// [`App::resized`] 是同一种单位。按屏幕定大小的存下来。
    fn screen(&mut self, _window: WindowId, _screen: tondo::Screen) {}

    /// 窗口管理器改了窗口 `window` 的状态（最大化、全屏、是不是现在用着的、能做什么）。自己画标题栏的
    /// 存下来，照它换「最大化 / 还原」、不显示做不了的按钮、没在用时画淡一点；框架接着重新描述。
    fn window_state(&mut self, _window: WindowId, _state: WindowState) {}

    /// 要导出的窗口 `window`（[`tondo::Window::export`]）导出了：别的连接（另一个界面线程）拿 `parent`
    /// 当父窗口。框架接着重新描述。
    fn exported(&mut self, _window: WindowId, _parent: tondo::Parent) {}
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
        button, card_grid, checkbox, chip, column, container, drag_window, fill, icon, icon_button,
        item, layers, lazy, list, nav, progress, radio, row, scroll, segmented, select, share,
        slider, space, switch, text, text_input, toast, tooltip, wrap, Align, App, ButtonStyle,
        Corner, Edges, Element, Icon, Length, TextSize, Theme, Tone,
    };
    pub use tondo::FontWeight;
}
