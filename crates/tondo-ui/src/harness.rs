//! 测试用的窗口：按帧推、发输入，每一帧都核对控件层的两条不变量：
//! 1. 一帧里变了的像素全都落在报给合成器的区域里；
//! 2. 按区域画出来的画面，和此刻整窗从头画的一模一样。
//!
//! 弹出面还要排成一串（见 [`check_stacking`]）。

use std::collections::HashMap;
use std::time::{Duration, Instant};

use tondo::{
    Application, Axis, Canvas, Damage, FrameContext, InputEvent, PointerButton, Rect, ScrollDelta,
    Size, WindowRequests,
};

use super::Runtime;
use crate::App;

const SETTLE_FRAMES: usize = 240;

pub(super) struct Harness<A: App> {
    pub(super) runtime: Runtime<A>,
    canvas: Canvas,
    /// 每块弹出面自己的画布。
    popups: HashMap<u64, Canvas>,
    /// 指针在哪个面上：`None` 是窗口。
    pointer_surface: Option<u64>,
    pub(super) now: Instant,
    frames: usize,
}

impl<A: App> Harness<A> {
    pub(super) fn new(app: A, width: u32, height: u32) -> Self {
        let mut runtime = Runtime::new(app);
        runtime.configure(Size { width, height }, 1.0);
        Self {
            runtime,
            canvas: Canvas::new(width, height),
            popups: HashMap::new(),
            pointer_surface: None,
            now: Instant::now(),
            frames: 0,
        }
    }

    pub(super) fn send(&mut self, event: InputEvent) {
        self.request(event);
    }

    /// 发一个输入，拿回应用要窗口做的事（复制、粘贴、拖放）。
    pub(super) fn request(&mut self, event: InputEvent) -> WindowRequests {
        self.runtime.test_clock = Some(self.now);
        let mut requests = WindowRequests::default();
        self.runtime.input(event, &mut requests);
        requests
    }

    /// 指针移到 `surface` 面（`None` 是窗口）上的 `(x, y)`。像合成器那样：换了面先报离开原来的，
    /// 再报进了哪个面。
    pub(super) fn point_at(&mut self, surface: Option<u64>, x: f64, y: f64) {
        if surface != self.pointer_surface {
            self.pointer_surface = surface;
            self.send(InputEvent::PointerLeft);
            self.send(InputEvent::PointerSurface(surface));
        }
        self.send(InputEvent::PointerMoved { x, y });
    }

    pub(super) fn click(&mut self, x: f64, y: f64) {
        self.send(InputEvent::PointerMoved { x, y });
        self.send(InputEvent::PointerPressed {
            x,
            y,
            button: PointerButton::Primary,
        });
        self.send(InputEvent::PointerReleased {
            x,
            y,
            button: PointerButton::Primary,
        });
    }

    pub(super) fn settle(&mut self) {
        for _ in 0..SETTLE_FRAMES {
            if !self.runtime.wants_frame() {
                return;
            }
            self.frame();
        }
        let runtime = &self.runtime;
        panic!(
            "{SETTLE_FRAMES} 帧以后还在要帧：描述过期 {}，整窗重画 {}，要重排 {}，有变化 {}，在动 {}",
            runtime.view_stale,
            runtime.full_repaint,
            runtime.tree.needs_layout(),
            runtime.tree.has_damage(),
            runtime.tree.is_animating()
        );
    }

    /// 画一帧：窗口，再画每块弹出面（像平台那样：新的、换了大小的弹出面给一块新画布）。窗口和
    /// 每块弹出面都核对两条不变量。返回窗口报的变化区域。
    pub(super) fn frame(&mut self) -> Damage {
        let before = self.canvas.pixels().to_vec();
        let mut damage = Damage::default();
        let frame = FrameContext {
            now: self.now,
            previous_frame: Duration::ZERO,
        };
        self.runtime.paint(frame, &mut self.canvas, &mut damage);
        self.now += Duration::from_micros(16_667);
        self.frames += 1;
        let mut reference = Canvas::new(self.canvas.width(), self.canvas.height());
        self.runtime.paint_all(&mut reference);
        check(
            self.frames,
            "窗口",
            &before,
            &self.canvas,
            &damage,
            &reference,
        );
        let popups = self.runtime.popups();
        check_stacking(self.frames, &popups);
        self.popups
            .retain(|id, _| popups.iter().any(|popup| popup.id == *id));
        for popup in popups {
            if !self.popups.contains_key(&popup.id) {
                self.place(&popup);
            }
            let size = popup.size;
            let canvas = self
                .popups
                .entry(popup.id)
                .or_insert_with(|| Canvas::new(size.width, size.height));
            if (canvas.width(), canvas.height()) != (size.width, size.height) {
                *canvas = Canvas::new(size.width, size.height);
            }
            let before = canvas.pixels().to_vec();
            let mut popup_damage = Damage::default();
            self.runtime
                .paint_popup(popup.id, canvas, &mut popup_damage);
            let mut reference = Canvas::new(size.width, size.height);
            self.runtime.paint_all_popup(popup.id, &mut reference);
            check(
                self.frames,
                "弹出面",
                &before,
                canvas,
                &popup_damage,
                &reference,
            );
        }
        damage
    }

    /// 像四周都放得下的合成器那样摆新的弹出面：往下弹的贴着锚点底边，往旁边弹的贴着锚点右边。
    fn place(&mut self, popup: &tondo::Popup) {
        let anchor = popup.anchor;
        let (x, y) = match popup.side {
            tondo::PopupSide::Below => (anchor.x, anchor.bottom()),
            tondo::PopupSide::Beside => (anchor.right(), anchor.y),
        };
        self.send(InputEvent::PopupPlaced {
            id: popup.id,
            x: x + popup.offset.0,
            y: y + popup.offset.1,
        });
    }

    /// 弹出面上的一个像素。
    pub(super) fn popup_pixel(&self, id: u64, x: i32, y: i32) -> [u8; 4] {
        let canvas = &self.popups[&id];
        let index = (y as usize * canvas.width() as usize + x as usize) * 4;
        canvas.pixels()[index..index + 4]
            .try_into()
            .expect("四个字节")
    }

    /// 窗口里某一点下面最深的那个节点的范围。
    pub(super) fn bounds_at(&self, x: f64, y: f64) -> Rect {
        let path = self.runtime.tree.hit(crate::tree::Surface::Window, x, y);
        self.runtime.tree.bounds(*path.last().expect("点在窗口里"))
    }
}

impl<A: App> Harness<A> {
    pub(super) fn frames(&mut self, count: usize) {
        for _ in 0..count {
            self.frame();
        }
    }

    /// 像平台那样等到应用要的时间再画一帧（中间不画）。
    pub(super) fn wait_for_wakeup(&mut self) {
        let at = self.runtime.next_wakeup().expect("有定时");
        self.now = self.now.max(at);
        self.frame();
    }

    /// 窗口改了大小：画布跟着换（之后第一帧整窗重画）。
    pub(super) fn resize(&mut self, width: u32, height: u32) {
        self.canvas = Canvas::new(width, height);
    }

    pub(super) fn wheel(&mut self, x: f64, y: f64, steps: f64) {
        self.send(InputEvent::Scroll {
            x,
            y,
            axis: Axis::Vertical,
            delta: ScrollDelta::Steps(steps),
        });
    }

    /// 画布上某个像素（预乘的 RGBA）。
    pub(super) fn pixel(&self, x: i32, y: i32) -> [u8; 4] {
        let index = (y as usize * self.canvas.width() as usize + x as usize) * 4;
        self.canvas.pixels()[index..index + 4]
            .try_into()
            .expect("四个字节")
    }

    /// 上一帧真正重画了的区域（不含挪像素的那块）。
    pub(super) fn repainted(&self) -> &Damage {
        &self.runtime.repainted
    }
}

/// 弹出面排成一串，每块挂在前一块上：抓着输入的弹出面只能叠在最上面一块上、只能从最上面一块
/// 收，不这样合成器会断开连接。收起中的还在淡出时开新的菜单，也得先把它们收掉。
fn check_stacking(frame: usize, popups: &[tondo::Popup]) {
    for (index, popup) in popups.iter().enumerate() {
        let below = index.checked_sub(1).map(|below| popups[below].id);
        assert_eq!(
            popup.parent, below,
            "第 {frame} 帧：弹出面没排成一串：{popups:?}"
        );
    }
}

/// 一个面的一帧：变了的像素都报了，按区域画出来的和整面从头画的一样。
fn check(
    frame: usize,
    surface: &str,
    before: &[u8],
    canvas: &Canvas,
    damage: &Damage,
    reference: &Canvas,
) {
    let width = canvas.width();
    let pixels = |bytes: &[u8]| bytes.as_chunks::<4>().0.to_vec();
    for (index, (old, new)) in pixels(before)
        .iter()
        .zip(pixels(canvas.pixels()).iter())
        .enumerate()
    {
        if old != new {
            let (x, y) = (
                (index as u32 % width) as f64 + 0.5,
                (index as u32 / width) as f64 + 0.5,
            );
            assert!(
                damage.rects().iter().any(|rect| rect.contains(x, y)),
                "第 {frame} 帧{surface}：({x}, {y}) 变了却没报，报的是 {:?}",
                damage.rects()
            );
        }
    }
    if let Some(index) = pixels(canvas.pixels())
        .iter()
        .zip(pixels(reference.pixels()).iter())
        .position(|(got, wanted)| got != wanted)
    {
        panic!(
            "第 {frame} 帧{surface}：像素 ({}, {}) 和整面重画不一样",
            index as u32 % width,
            index as u32 / width
        );
    }
}
