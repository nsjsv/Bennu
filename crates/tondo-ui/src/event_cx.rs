//! 处理事件时控件拿到的上下文（[`EventCx`]），和控件处理完要框架做的事。

use std::time::{Duration, Instant};

use tondo::{
    CaretBlink, Drag, DragImage, Modifiers, Rect, TextSystem, Transfer, TransferKinds,
    WindowAction, WindowRequests, WindowState,
};

use crate::theme::Theme;
use crate::tree::{NodeId, Tree};
use crate::widget::Change;

/// 处理事件时控件拿到的：改应用状态、要求重画、抓住指针、要焦点、定时、对窗口的请求。
pub struct EventCx<'a, S: 'static> {
    pub(crate) app: &'a mut S,
    pub(crate) text: &'a mut TextSystem,
    pub(crate) theme: &'a Theme,
    pub(crate) tree: &'a Tree<S>,
    pub(crate) node: NodeId,
    pub(crate) focused: Option<NodeId>,
    pub(crate) scale: f32,
    pub(crate) modifiers: Modifiers,
    pub(crate) pointer_at: Option<(f64, f64)>,
    pub(crate) drag_at: Option<(f64, f64)>,
    pub(crate) double_click: Duration,
    pub(crate) caret_blink: CaretBlink,
    pub(crate) window_state: WindowState,
    pub(crate) now: Instant,
    pub(crate) outcome: Outcome,
}

/// 控件处理完一个事件以后要框架做的事。
#[derive(Default)]
pub(crate) struct Outcome {
    pub(crate) app_changed: bool,
    pub(crate) change: Change,
    pub(crate) capture: bool,
    pub(crate) carry: bool,
    pub(crate) wake: Option<Instant>,
    pub(crate) close_menus: bool,
    /// 要关这个窗口（[`EventCx::close_window`]）。
    pub(crate) close_window: bool,
    /// 菜单里点了交回开菜单的控件的一项（[`crate::widget::Event::Command`]）。
    pub(crate) owner_command: Option<u32>,
    pub(crate) window: WindowRequests,
    /// 拖出去时跟着指针的图照哪个节点做；没有就是处理事件的这个控件。
    pub(crate) drag_look: Option<NodeId>,
    /// 这一下按不动键盘焦点（[`EventCx::keep_focus`]）。
    pub(crate) keep_focus: bool,
    /// 排完版以后把光标滚到看得见（[`EventCx::reveal_caret`]）。
    pub(crate) reveal_caret: bool,
    /// 外面最近的滚动区滚多少（[`EventCx::scroll_by`]）。
    pub(crate) scroll_by: Option<f64>,
}

impl<S: 'static> EventCx<'_, S> {
    /// 键盘焦点在第几个子控件那一支里；在自己身上、在别处时没有。
    pub(crate) fn focused_child(&self) -> Option<usize> {
        let path = self.tree.path_to(self.focused?);
        let own = path.iter().position(|id| *id == self.node)?;
        let branch = path.get(own + 1)?;
        let children = self.tree.children(self.node).iter();
        children.into_iter().position(|child| child == branch)
    }

    /// 现在按着的 Ctrl、Shift 这些：点的时候看它决定是加选还是连选。
    pub fn modifiers(&self) -> Modifiers {
        self.modifiers
    }

    /// 指针现在停在哪（和 `PointerMoved` 报的同一套坐标）。在不动的指针底下冒出来的控件（换了视图、进了文件夹）只
    /// 收到 `Hovered(true)`，按它看停在自己的哪一处。
    pub fn pointer_at(&self) -> Option<(f64, f64)> {
        self.pointer_at
    }

    /// 拖进窗口里来的东西现在停在哪（窗口坐标，物理像素）；没有拖着东西进来、已经放下或拖走了是 `None`。
    /// 拖着停在边上自己滚的控件醒来时按它看还滚不滚。
    pub fn drag_at(&self) -> Option<(f64, f64)> {
        self.drag_at
    }

    /// 看应用状态（不改）：拖出去时取要拖的东西。
    pub fn app(&self) -> &S {
        self.app
    }

    /// 改应用状态；改完框架会重新生成描述。
    pub fn update<T>(&mut self, change: impl FnOnce(&mut S) -> T) -> T {
        self.outcome.app_changed = true;
        change(self.app)
    }

    /// 控件自己的样子变了（状态在控件里，不在应用里）。
    pub fn invalidate(&mut self, change: Change) {
        self.outcome.change |= change;
    }

    /// 这一下按不动键盘焦点：拿着焦点的控件收不到 [`crate::widget::Event::PressedElsewhere`]。滚动条用：拖着看一眼别处，回来
    /// 接着打字。
    pub(crate) fn keep_focus(&mut self) {
        self.outcome.keep_focus = true;
    }

    /// 按下以后一直到松开，指针事件都给我。
    pub fn capture_pointer(&mut self) {
        self.outcome.capture = true;
    }

    /// 按住拖着的是要放到别处的东西（编辑工具栏时从面板拖起一项）：一直到松开，指针经过的控件另外收到
    /// [`crate::widget::Event::CarryOver`]，换了接的，原来那个收到离开。和 [`EventCx::capture_pointer`] 一起用。
    pub fn carry(&mut self) {
        self.outcome.carry = true;
    }

    pub fn request_focus(&mut self) {
        self.outcome.change |= Change::FOCUS;
    }

    /// 有焦点的话交出去（输入框里按 Esc）。
    pub fn release_focus(&mut self) {
        self.outcome.change |= Change::BLUR;
    }

    /// 过 `delay` 以后给我一个 [`crate::widget::Event::Wake`]（悬停提示等半秒再出来）。每个控件只记一个，
    /// 再定一次就换成新的时间。到点之前窗口照样空闲，不为它画帧。
    pub fn wake_after(&mut self, delay: Duration) {
        self.outcome.wake = Some(self.now + delay);
    }

    /// 放进剪贴板（复制、剪切）。
    pub fn copy(&mut self, transfer: Transfer) {
        self.outcome.window.copy = Some(transfer);
    }

    /// 读剪贴板里 `wanted` 这几种里的一种；读到了给我一个 [`crate::widget::Event::Pasted`]。
    pub fn paste(&mut self, wanted: TransferKinds) {
        self.outcome.window.paste = Some(wanted);
    }

    /// 选好的字放进主选区（别处中键粘贴）：选完时给（拖着选完松开、Shift 加方向键、全选），拖的半路不给。
    /// 空的不放：不选了主选区照旧留着。
    pub fn select_primary(&mut self, text: &str) {
        if !text.is_empty() {
            self.outcome.window.primary = Some(text.to_owned());
        }
    }

    /// 读主选区（中键粘贴）里 `wanted` 这几种里的一种；读到了给我一个 [`crate::widget::Event::Pasted`]。
    pub fn paste_primary(&mut self, wanted: TransferKinds) {
        self.outcome.window.paste_primary = Some(wanted);
    }

    /// 把这些东西拖出去。只在按下指针以后的移动事件里有用。跟着指针走的图框架照这个控件此刻的
    /// 样子做。
    pub fn start_drag(&mut self, transfer: Transfer) {
        self.outcome.window.drag = Some(Drag {
            transfer,
            image: None,
        });
    }

    /// 同 [`Self::start_drag`]，跟着指针的图用自己画的 `image`（编辑器里拖出去的那几个字）。
    pub(crate) fn start_drag_image(&mut self, transfer: Transfer, image: DragImage) {
        self.outcome.window.drag = Some(Drag {
            transfer,
            image: Some(image),
        });
    }

    /// 同 [`Self::start_drag`]，跟着指针的图照 `look`（自己的子孙：列表里按住的那一格）做。
    pub(crate) fn start_drag_showing(&mut self, look: NodeId, transfer: Transfer) {
        self.start_drag(transfer);
        self.outcome.drag_look = Some(look);
    }

    /// 处理 [`crate::widget::Event::DragOver`] 时：拖着的东西能放在这里，放下时要 `wanted` 这几种里的一种。
    pub fn accept_drop(&mut self, wanted: TransferKinds) {
        self.outcome.window.accept_drop = Some(wanted);
    }

    /// 把 `command` 交给开这块菜单的控件（菜单里点了它自己带的一项）。
    pub(crate) fn command_owner(&mut self, command: u32) {
        self.outcome.owner_command = Some(command);
    }

    /// 收起所有开着的菜单（点了菜单里的一项以后）。
    pub fn close_menus(&mut self) {
        self.outcome.close_menus = true;
    }

    /// 关这个控件所在的窗口（自己画的关闭按钮）：和窗口管理器的关闭一样交给 [`crate::App::close`]。
    pub fn close_window(&mut self) {
        self.outcome.close_window = true;
    }

    /// 按住标题栏拖窗口：交给窗口管理器拖。只在按着指针时有用。
    pub fn begin_window_move(&mut self) {
        self.outcome.window.window = Some(WindowAction::Move);
    }

    /// 系统设置里两下隔多久以内算连着点（双击、三击）。
    pub fn double_click(&self) -> Duration {
        self.double_click
    }

    /// 排字：改了字的控件当场重排，不留到下一帧（输入法随时会问光标在哪）。
    pub fn text(&mut self) -> &mut TextSystem {
        self.text
    }

    /// 系统设置里输入框的光标怎么闪。
    pub fn caret_blink(&self) -> CaretBlink {
        self.caret_blink
    }

    /// 窗口管理器给这个窗口的状态（最大化、全屏、能做什么）。
    pub fn window_state(&self) -> WindowState {
        self.window_state
    }

    /// 最大化了就还原，没有就最大化（双击标题栏、标题栏的按钮）。
    pub fn toggle_maximized(&mut self) {
        self.outcome.window.window = Some(match self.window_state.maximized {
            true => WindowAction::Unmaximize,
            false => WindowAction::Maximize,
        });
    }

    pub fn minimize_window(&mut self) {
        self.outcome.window.window = Some(WindowAction::Minimize);
    }

    /// 在窗口里 `(x, y)` 处弹出窗口管理器的窗口菜单（右键标题栏）。只在按下指针的事件里有用。
    pub fn show_window_menu(&mut self, x: f64, y: f64) {
        self.outcome.window.window = Some(WindowAction::ShowMenu { x, y });
    }

    pub fn bounds(&self) -> Rect {
        self.tree.bounds(self.node)
    }

    /// 现在的主题（控件自己画拖出去的图时取颜色）。
    pub(crate) fn theme(&self) -> &Theme {
        self.theme
    }

    /// 窗口多大（物理像素）：拖到窗口外面就交给拖放。
    pub(crate) fn window(&self) -> Rect {
        self.tree.window_rect()
    }

    /// 自己在窗口里露出来的那一块：范围被滚动区这些祖先裁剩下的（物理像素）。编辑器翻页按它翻多远。
    pub fn visible(&self) -> Rect {
        let mut area = self.bounds();
        let mut node = self.node;
        while let Some(parent) = self.tree.parent(node) {
            area = area.intersect(self.tree.bounds(parent));
            node = parent;
        }
        area
    }

    /// 外面最近的滚动区往下滚 `distance` 逻辑像素（往上是负的）：拖着选字到了边上自动滚。
    pub fn scroll_by(&mut self, distance: f64) {
        self.outcome.scroll_by = Some(distance);
    }

    /// 排完版以后把光标（[`crate::Widget::text_cursor`]）滚到看得见：打字、挪光标挪到了滚动区外面。排完版才知道
    /// 光标在哪（刚打的字可能折到了下一行），所以留到那时。
    pub fn reveal_caret(&mut self) {
        self.outcome.reveal_caret = true;
    }

    /// 自己开着的弹出菜单在自己所在的面上占的那块（合成器摆好以后才知道，放不下时它会翻到另一边）：
    /// 菜单靠它看指针是不是在往子菜单那边走。
    pub fn popup_area(&self) -> Option<Rect> {
        self.tree.popup_area(self.node)
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// 事件到的时间（触控板滑动按它算速度）。
    pub fn now(&self) -> Instant {
        self.now
    }
}
