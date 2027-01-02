//! 测试里开着的一个 Tondo 窗口：不连显示服务器，按主窗口交来的快照画出来、点一点，看送回主窗口的消息。

use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use tondo::accesskit::Role;
use tondo::{
    Application, Axis, Canvas, Damage, FrameContext, InputEvent, Key, KeyInput, Modifiers,
    PointerButton, ScrollDelta, Size, WindowId, WindowRequests,
};
use tondo_ui::readable::check_readable;

use super::app::{SideWindow, WindowsApp};
use super::{Link, TondoWindows, WindowsSnapshot};
use crate::app::FileBrowser;
use crate::model::Message;

/// 小窗口在主程序的运行时上起后台活：测试里主窗口要开它们时先进来。
pub(crate) fn executor() -> &'static tokio::runtime::Runtime {
    static EXECUTOR: LazyLock<tokio::runtime::Runtime> =
        LazyLock::new(|| tokio::runtime::Runtime::new().expect("测试里建得起运行时"));
    &EXECUTOR
}

pub(super) struct Opened {
    pub(super) runtime: tondo_ui::Runtime<WindowsApp>,
    messages: mpsc::UnboundedReceiver<Message>,
    link: Arc<Mutex<Link>>,
    pub(super) canvas: Canvas,
    now: Instant,
    pub(super) window: WindowId,
}

impl Opened {
    /// 开 `snapshot` 里的 `window` 那一个窗口，`width × height` 大，画到不再动。
    pub(super) fn of(
        snapshot: WindowsSnapshot,
        window: SideWindow,
        (width, height): (u32, u32),
    ) -> Self {
        let (sender, messages) = mpsc::unbounded_channel();
        let link = Arc::new(Mutex::new(Link::default()));
        let app = WindowsApp::new(
            snapshot,
            sender,
            Arc::clone(&link),
            executor().handle().clone(),
        );
        let mut runtime = tondo_ui::Runtime::new(app);
        let window = window.id();
        runtime.configure(window, Size { width, height }, 1.0);
        let mut opened = Self {
            runtime,
            messages,
            link,
            canvas: Canvas::new(width, height),
            now: Instant::now(),
            window,
        };
        opened.settle();
        // 一开始的大小（窗口管理器头一回给的）不是测试要看的。
        opened.sent();
        opened
    }

    /// 主窗口那边拿着的界面线程：在这边要做的事，它那边的 [`Self::runtime`] 醒来就收到。
    pub(super) fn thread(&self, browser: &FileBrowser) -> TondoWindows {
        TondoWindows {
            link: Arc::clone(&self.link),
            shown: WindowsSnapshot::of(browser).expect("窗口开着"),
            messages: Arc::default(),
            generation: 0,
        }
    }

    /// 主窗口交来新的一份快照。
    pub(super) fn show(&mut self, browser: &FileBrowser) {
        self.hand_over(browser);
        self.settle();
    }

    /// 收了新的快照，还没画。
    pub(super) fn hand_over(&mut self, browser: &FileBrowser) {
        let snapshot = WindowsSnapshot::of(browser).expect("窗口还开着");
        let link = self.link.lock().expect("没有别的线程");
        let handle = link.handle.as_ref().expect("窗口开着就有句柄");
        handle.update(move |app| app.show(snapshot));
        drop(link);
        self.runtime.woken();
    }

    /// 画一帧，自己记着走到了什么时候。
    pub(super) fn frame(&mut self) {
        let context = FrameContext {
            now: self.now,
            previous_frame: Duration::ZERO,
        };
        let mut damage = Damage::default();
        self.runtime
            .paint(self.window, context, &mut self.canvas, &mut damage);
        check_readable(self.runtime.accessibility_tree(self.window));
        self.now += Duration::from_micros(16_667);
    }

    /// 像平台那样一帧帧画，直到不再要帧（出现的动画走完）。
    pub(super) fn settle(&mut self) {
        self.now = self.now.max(Instant::now());
        for _ in 0..240 {
            self.frame();
            if !self.runtime.wants_frame(self.window) {
                return;
            }
        }
    }

    /// 换成按 `scale` 放大的 `width × height`（放大前的逻辑像素），画到不再动。
    pub(super) fn resize(&mut self, (width, height): (u32, u32), scale: f64) {
        let physical = |logical: u32| (f64::from(logical) * scale).round() as u32;
        let size = Size {
            width: physical(width),
            height: physical(height),
        };
        self.runtime.configure(self.window, size, scale);
        self.canvas = Canvas::new(size.width, size.height);
        self.settle();
    }

    pub(super) fn send(&mut self, event: InputEvent) {
        self.runtime
            .input(self.window, event, &mut WindowRequests::default());
        self.settle();
    }

    pub(super) fn press(&mut self, (x, y): (f64, f64)) {
        self.send(InputEvent::PointerMoved { x, y });
        self.send(InputEvent::PointerPressed {
            x,
            y,
            button: PointerButton::Primary,
        });
    }

    pub(super) fn release(&mut self, (x, y): (f64, f64)) {
        self.send(InputEvent::PointerReleased {
            x,
            y,
            button: PointerButton::Primary,
        });
    }

    /// 只把滚动交进去，不画。
    pub(super) fn scroll(&mut self, (x, y): (f64, f64), delta: ScrollDelta, axis: Axis) {
        let event = InputEvent::Scroll { x, y, axis, delta };
        self.runtime
            .input(self.window, event, &mut WindowRequests::default());
    }

    pub(super) fn click(&mut self, spot: (f64, f64)) {
        self.press(spot);
        self.release(spot);
    }

    pub(super) fn key(&mut self, key: Key, text: Option<&str>, modifiers: Modifiers) {
        self.send(InputEvent::Key(KeyInput {
            key,
            text: text.map(str::to_owned),
            modifiers,
        }));
    }

    /// 打一串字（输入框得先点上）。
    pub(super) fn type_text(&mut self, words: &str) {
        for each in words.chars() {
            let each = each.to_string();
            self.key(Key::Other, Some(&each), Modifiers::default());
        }
    }

    /// 读屏软件那边这种角色的控件，从上到下、从左到右，各自的中心。
    pub(super) fn spots(&mut self, role: Role) -> Vec<(f64, f64)> {
        let tree = self.runtime.accessibility_tree(self.window);
        let mut spots: Vec<(f64, f64)> = tree
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == role)
            .filter_map(|(_, node)| node.bounds())
            .map(|rect| ((rect.x0 + rect.x1) / 2.0, (rect.y0 + rect.y1) / 2.0))
            .collect();
        spots.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.total_cmp(&b.0)));
        spots
    }

    /// 这几种角色的控件叫什么名字，没名字的不算。
    pub(super) fn named(&mut self, roles: &[Role]) -> Vec<String> {
        let tree = self.runtime.accessibility_tree(self.window);
        tree.nodes
            .iter()
            .filter(|(_, node)| roles.contains(&node.role()))
            .filter_map(|(_, node)| node.label())
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect()
    }

    /// 写着 `words` 的那段字（或那个按钮）的中心。
    pub(super) fn words(&mut self, words: &str) -> (f64, f64) {
        self.find(words)
            .unwrap_or_else(|| panic!("窗口里有「{words}」"))
    }

    /// 窗口里有没有写着 `words` 的东西，有的话它的中心。
    pub(super) fn find(&mut self, words: &str) -> Option<(f64, f64)> {
        let tree = self.runtime.accessibility_tree(self.window);
        tree.nodes
            .iter()
            .find(|(_, node)| node.label() == Some(words))
            .and_then(|(_, node)| node.bounds())
            .map(|rect| ((rect.x0 + rect.x1) / 2.0, (rect.y0 + rect.y1) / 2.0))
    }

    pub(super) fn sent(&mut self) -> Vec<Message> {
        std::iter::from_fn(|| self.messages.try_recv().ok()).collect()
    }
}

/// 调样子用：预乘过的颜色盖在一块从蓝到橙的底上（像合成器模糊后的桌面），存成图片。
pub(crate) fn save(canvas: &Canvas, path: &std::path::Path) {
    let (width, height) = (canvas.width(), canvas.height());
    let mut rgb = Vec::with_capacity((width * height * 3) as usize);
    for y in 0..height {
        for x in 0..width {
            let [r, g, b, a] = canvas.rgba_at(x, y);
            let behind = [
                40 + (180 * x / width) as u8,
                90,
                200 - (150 * y / height) as u8,
            ];
            let keep = 255 - u32::from(a);
            for (channel, under) in [r, g, b].into_iter().zip(behind) {
                rgb.push((u32::from(channel) + u32::from(under) * keep / 255) as u8);
            }
        }
    }
    image::save_buffer(path, &rgb, width, height, image::ColorType::Rgb8).expect("写得了图片");
}

/// 调样子时图片存到哪：`TONDO_SHOTS` 指的目录，默认 /tmp/tondo-shots。
pub(crate) fn shots_dir() -> std::path::PathBuf {
    let dir = std::env::var_os("TONDO_SHOTS")
        .map_or_else(|| std::path::PathBuf::from("/tmp/tondo-shots"), Into::into);
    std::fs::create_dir_all(&dir).expect("建得了目录");
    dir
}
