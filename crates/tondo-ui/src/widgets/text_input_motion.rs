//! 输入框里会动的：光标滑到新位置、呼吸，选中底色两头跟着滑，单行的字横着滚，多行框长高、缩矮，悬停、焦点圈、
//! 警示圈、占位字淡入淡出，回车交了时框闪一下，打字时字淡入、滑开、往下掉（[`super::typing`]）。位置都在字的
//! 坐标里（物理像素，相对整段字的左上角），目标由排好的字定（[`Motion::aim`]）。

use std::ops::Range;
use std::time::Duration;

use tondo::{CaretBlink, Color, Painter, Paragraph, Rect, Spring, SpringParams, TextSystem};

use super::typing::Typing;
use super::{Lines, Shaped};
use crate::widget::{Animation, Change};

pub(super) struct Motion {
    hover: Spring,
    focus: Spring,
    invalid: Spring,
    placeholder: Spring,
    /// 光标的横坐标、顶边。
    caret: [Spring; 2],
    /// 选中的开头、结尾那两道边的横坐标（头一行、末一行上）。
    selection: Option<[Spring; 2]>,
    /// 单行的字往左挪了多少。
    scroll: Spring,
    /// 整个框多高。
    height: Spring,
    breath: Breath,
    /// 呼吸要的下一次定时（开始呼吸、走下一步）：推下一帧时交出去，只交一次，别的动画的帧不把它往后推。
    wake: Option<Duration>,
    /// 回车交了：框亮一下再退。
    flash: Spring,
    typing: Typing,
    /// 位置的目标是按哪套排法定的：字号（含缩放）、折行宽度。换了排法整段字都挪了地方，直接到位，不从旧排法
    /// 里的地方飞过来；`None` 是还没排过。单行框变宽变窄不算：字没挪，光标接着滑（框后面多出个按钮时也是）。
    geometry: Option<(f32, Option<f32>)>,
    /// 画的、排的都照它，不直接读弹簧：弹簧挪了不到一档时不重画，整面重画也得画成一样。
    painted: Look,
}

/// 光标那一道竖线按什么画（物理像素）：字的左上角离框的左上角多远（单行还没往左挪），多宽多高。
#[derive(Clone, Copy, Debug)]
pub(super) struct CaretBox {
    pub(super) origin: (i32, i32),
    pub(super) width: f32,
    pub(super) height: f32,
}

/// 画出来看得出的样子：变了才重画；高度变了还要重排。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Look {
    /// 悬停、焦点、警示、占位字、光标、回车闪的亮度，按 1/255。
    fades: [u8; 6],
    /// 光标横坐标、顶边，选中两头，按 1/8 像素（画在小数像素上）；横着挪按整像素（字画在整像素上）。
    places: [i32; 5],
    height: i32,
}

impl Look {
    /// 光标以外的样子：只有光标变了时只重画它。
    fn without_caret(mut self) -> Look {
        self.fades[4] = 0;
        self.places[..2].fill(0);
        self
    }
}

impl Motion {
    pub(super) fn new(empty: bool) -> Self {
        let place = || Spring::new(0.0, SpringParams::MOTION);
        Self {
            hover: Spring::new(0.0, SpringParams::FADE),
            focus: Spring::new(0.0, SpringParams::FADE),
            invalid: Spring::new(0.0, SpringParams::FADE),
            placeholder: Spring::new(f64::from(u8::from(empty)), SpringParams::FADE),
            caret: [place(), place()],
            selection: None,
            scroll: Spring::new(0.0, SpringParams::MOTION),
            height: Spring::new(0.0, SpringParams::MOTION),
            breath: Breath::new(),
            wake: None,
            flash: Spring::new(0.0, SpringParams::FADE),
            typing: Typing::new(),
            geometry: None,
            painted: Look::default(),
        }
    }

    /// 刚出现就标着警示：圈一开始就在，不淡入。
    pub(super) fn invalid_from_start(&mut self, invalid: bool) {
        self.invalid.jump_to(f64::from(u8::from(invalid)));
        self.painted = self.look();
    }

    pub(super) fn set_invalid(&mut self, invalid: bool) {
        self.invalid.set_target(f64::from(u8::from(invalid)));
    }

    pub(super) fn set_hover(&mut self, inside: bool) {
        self.hover.set_target(f64::from(u8::from(inside)));
    }

    pub(super) fn set_focus(&mut self, focused: bool, blink: CaretBlink) {
        self.focus.set_target(f64::from(u8::from(focused)));
        match focused {
            true => self.wake = self.breath.restart(blink),
            // 光标跟着焦点淡出，不再为它定时。
            false => {
                self.breath.stop();
                self.wake = None;
            }
        }
    }

    /// 打了字、挪了光标：光标先亮着，过一会儿再呼吸。
    pub(super) fn wake_caret(&mut self, blink: CaretBlink) {
        self.wake = self.breath.restart(blink);
    }

    /// 定时到了：开始呼吸、呼吸走一步。
    pub(super) fn breathe(&mut self) {
        self.wake = self.breath.wake();
    }

    /// 回车交了：框亮一下，马上开始退。
    pub(super) fn flash(&mut self) {
        self.flash.jump_to(1.0);
        self.flash.set_target(0.0);
    }

    /// 字从 `old`（拼着的拼音在 `preedit`）改成了 `new`：新字淡入、挪了的滑过去、删掉的往下掉。
    pub(super) fn typed(
        &mut self,
        old: &Paragraph,
        preedit: Option<Range<usize>>,
        new: &Paragraph,
    ) {
        self.typing.typed(old, preedit, new);
    }

    /// 排版时整段重排了（应用改了值、换了字号）：字不从旧排法里的地方动过来。
    pub(super) fn retyped(&mut self) {
        self.typing.land();
    }

    /// 画字，段落的左上角在 `origin`。
    pub(super) fn draw_text(
        &self,
        text: &Paragraph,
        painter: &mut Painter,
        system: &mut TextSystem,
        origin: (i32, i32),
        color: Color,
    ) {
        self.typing.draw(text, painter, system, origin, color);
    }

    /// 照排好的字换目标，从下一帧起滑过去。看不见的（没焦点时的光标、选中、横着挪）、换了排法的直接到位：
    /// 不从看不见的地方、旧排法里的地方飞过来。
    pub(super) fn aim(&mut self, shaped: &Shaped, lines: Lines, focused: bool) {
        let geometry = (shaped.size, shaped.wrap);
        let same_geometry = self.geometry == Some(geometry);
        self.geometry = Some(geometry);
        let caret = shaped.text.caret(shaped.cursor);
        let (x, top) = (caret.x.round(), caret.top.round());
        // 刚选上：两头都从光标正画着的地方出发，往外展开。
        let from = self.caret[0].value();
        let previous = self.selection.take();
        self.selection = shaped.selection.as_ref().map(|range| {
            let mut ends = previous.unwrap_or_else(|| {
                [from, from].map(|from| Spring::new(from, SpringParams::MOTION))
            });
            for (spring, byte) in ends.iter_mut().zip([range.start, range.end]) {
                spring.set_target(f64::from(shaped.text.caret(byte).x.round()));
            }
            ends
        });
        self.caret[0].set_target(f64::from(x));
        self.caret[1].set_target(f64::from(top));
        let scroll = match lines {
            // 光标跑到右边外面就往左挪到刚好露出来，跑到左边外面就挪到刚好在最左；字比框短了就不挪，
            // 删到后面没字时字的末尾贴着右边，框里不空出一截。
            Lines::Single => {
                let widest = (shaped.text.width() + shaped.caret_width - shaped.room).max(0.0);
                (self.scroll.target() as f32)
                    .max(x - shaped.room + shaped.caret_width)
                    .min(x)
                    .min(widest)
                    .max(0.0)
                    .round()
            }
            Lines::Multi { .. } => 0.0,
        };
        self.scroll.set_target(f64::from(scroll));
        self.height.set_target(f64::from(shaped.height(lines)));
        // 打字时占位字快点走开，免得和刚打的字叠着；删空了慢慢回来。
        self.placeholder.retune(match shaped.empty {
            true => SpringParams::FADE,
            false => SpringParams::FADE_OUT,
        });
        self.placeholder
            .set_target(f64::from(u8::from(shaped.empty)));
        if !(focused && same_geometry) {
            let ends = self.selection.iter_mut().flatten();
            land(self.caret.iter_mut().chain(ends).chain([&mut self.scroll]));
        }
        if !same_geometry {
            land([&mut self.height, &mut self.placeholder]);
            self.typing.land();
        }
        // 直接到位的这就画上、排上。
        self.painted = self.look();
    }

    /// 推一帧。只有光标闪了、滑了时只重画光标走过的那一小条（`caret` 是它按什么画，还没排过是 `None`）：闪的
    /// 那十秒里每帧都是这样，整个框重画在 8K 屏上一帧 0.8 毫秒，只画光标那一条 11 微秒（2026-12-15 量）。
    pub(super) fn step(&mut self, seconds: f64, caret: Option<CaretBox>) -> Animation {
        let mut running = false;
        for spring in self.springs() {
            spring.step(seconds);
            running |= !spring.is_settled();
        }
        let wake = self.wake.take();
        let (typing, typed_area) = self.typing.step(seconds);
        running |= typing;
        let (before, look) = (self.painted, self.look());
        self.painted = look;
        let mut animation = Animation {
            running,
            wake,
            ..Animation::IDLE
        };
        let caret_only = look.without_caret() == before.without_caret();
        match (look == before, caret_only, caret) {
            (true, _, _) => {}
            // 有选中时不画光标，它走到哪都看不出。
            (false, true, _) if self.selection.is_some() => {}
            (false, true, Some(caret)) => {
                let [then, now] = [before, look].map(|look| Self::caret_edges_in(look, caret));
                animation.repaint = Some(Rect::from_edges(
                    then[0].min(now[0]).floor() as i32,
                    then[1].min(now[1]).floor() as i32,
                    then[2].max(now[2]).ceil() as i32,
                    then[3].max(now[3]).ceil() as i32,
                ));
            }
            _ => animation.change = Change::PAINT,
        }
        // 字动着的那一块也重画（换到相对框的左上角）。横着挪了的话上面已经整框重画。
        match (typed_area, caret) {
            (None, _) => {}
            (Some(area), Some(caret)) => {
                let area = area.translate(caret.origin.0 - look.places[4], caret.origin.1);
                animation.repaint = Some(animation.repaint.map_or(area, |caret| caret.union(area)));
            }
            (Some(_), None) => animation.change |= Change::PAINT,
        }
        if look.height != before.height {
            animation.change |= Change::LAYOUT;
        }
        animation
    }

    fn springs(&mut self) -> impl Iterator<Item = &mut Spring> {
        [
            &mut self.hover,
            &mut self.focus,
            &mut self.invalid,
            &mut self.placeholder,
            &mut self.scroll,
            &mut self.height,
            &mut self.flash,
        ]
        .into_iter()
        .chain(&mut self.caret)
        .chain(self.selection.iter_mut().flatten())
    }

    fn look(&self) -> Look {
        let fade = |value: f64| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        let eighths = |spring: &Spring| (spring.value() * 8.0).round() as i32;
        let [start, end] = match &self.selection {
            Some([start, end]) => [eighths(start), eighths(end)],
            None => [i32::MIN; 2],
        };
        Look {
            fades: [
                fade(self.hover.value()),
                fade(self.focus.value()),
                fade(self.invalid.value()),
                fade(self.placeholder.value()),
                fade(self.focus.value() * f64::from(self.breath.alpha())),
                fade(self.flash.value()),
            ],
            places: [
                eighths(&self.caret[0]),
                eighths(&self.caret[1]),
                start,
                end,
                self.scroll.value().round() as i32,
            ],
            height: self.height.value().round() as i32,
        }
    }

    pub(super) fn hover(&self) -> f32 {
        self.fade(0)
    }

    pub(super) fn focus(&self) -> f32 {
        self.fade(1)
    }

    pub(super) fn invalid(&self) -> f32 {
        self.fade(2)
    }

    pub(super) fn placeholder(&self) -> f32 {
        self.fade(3)
    }

    /// 光标多亮：跟着焦点淡入淡出，再乘上呼吸到哪了。
    pub(super) fn caret_alpha(&self) -> f32 {
        self.fade(4)
    }

    /// 回车闪的还剩多亮。
    pub(super) fn flash_alpha(&self) -> f32 {
        self.fade(5)
    }

    fn fade(&self, index: usize) -> f32 {
        f32::from(self.painted.fades[index]) / 255.0
    }

    fn place(&self, index: usize) -> f32 {
        self.painted.places[index] as f32 / 8.0
    }

    /// 光标这一帧画成的那一道：左、上、右、下（相对框的左上角）。
    pub(super) fn caret_edges(&self, caret: CaretBox) -> [f32; 4] {
        Self::caret_edges_in(self.painted, caret)
    }

    fn caret_edges_in(look: Look, caret: CaretBox) -> [f32; 4] {
        let eighths = |value: i32| value as f32 / 8.0;
        let left = (caret.origin.0 - look.places[4]) as f32 + eighths(look.places[0]);
        let top = caret.origin.1 as f32 + eighths(look.places[1]);
        [left, top, left + caret.width, top + caret.height]
    }

    pub(super) fn scroll(&self) -> f32 {
        self.painted.places[4] as f32
    }

    /// 字最后要挪到哪：输入法的候选框跟着光标最后停的地方，不跟着它滑。
    pub(super) fn scroll_target(&self) -> f32 {
        self.scroll.target() as f32
    }

    pub(super) fn height(&self) -> f32 {
        self.painted.height as f32
    }

    /// 选中底色每一行的左、上、右、下（字的坐标）：头一行开头那道边、末一行结尾那道边换成正滑到的地方。
    /// 哪道是开头、结尾按离目标近的认，从右往左排的字也对。
    pub(super) fn selection_rows(&self, spans: &[Rect]) -> Vec<[f32; 4]> {
        let mut rows: Vec<[f32; 4]> = spans
            .iter()
            .map(|span| {
                [
                    span.x as f32,
                    span.y as f32,
                    span.right() as f32,
                    span.bottom() as f32,
                ]
            })
            .collect();
        if let Some([start, end]) = &self.selection {
            if let Some(first) = rows.first_mut() {
                slide(first, start.target() as f32, self.place(2));
            }
            if let Some(last) = rows.last_mut() {
                slide(last, end.target() as f32, self.place(3));
            }
        }
        for row in &mut rows {
            if row[0] > row[2] {
                row.swap(0, 2);
            }
        }
        rows
    }
}

/// 一行底色上离 `target` 近的那道边换成正滑到的地方 `at`。
fn slide(row: &mut [f32; 4], target: f32, at: f32) {
    let side = match (row[0] - target).abs() <= (row[2] - target).abs() {
        true => 0,
        false => 2,
    };
    row[side] = at;
}

/// 直接落到目标上，不滑。
fn land<'a>(springs: impl IntoIterator<Item = &'a mut Spring>) {
    for spring in springs {
        spring.jump_to(spring.target());
    }
}

/// 光标呼吸（2026-12-15 用户选的，不硬闪）：打字、挪了以后先亮着停一整轮（看得清停在哪），再在亮和半亮之间慢慢
/// 来回，不完全灭掉；呼吸够系统定的时间还没动静就停在亮着（省电）。呼吸靠定时一小步一小步走，不每帧都推：慢慢
/// 变的亮度一秒三十步看不出一格一格，高刷屏上也不跟着多画几倍。
struct Breath {
    timing: CaretBlink,
    phase: Phase,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    /// 刚动过，亮着停。
    Holding,
    /// 呼吸了多久（秒）。
    Breathing(f64),
    /// 不呼吸了，亮着。
    Resting,
}

/// 呼吸到最暗时多亮。
const DIMMEST: f64 = 0.4;
/// 呼吸一步多久。
const BREATH_STEP: Duration = Duration::from_nanos(1_000_000_000 / 30);

impl Breath {
    fn new() -> Self {
        Self {
            timing: CaretBlink::default(),
            phase: Phase::Resting,
        }
    }

    fn restart(&mut self, timing: CaretBlink) -> Option<Duration> {
        self.timing = timing;
        self.phase = match timing.enabled {
            true => Phase::Holding,
            false => Phase::Resting,
        };
        timing.enabled.then_some(timing.cycle)
    }

    fn stop(&mut self) {
        self.phase = Phase::Resting;
    }

    /// 定时到了：停完了开始呼吸，呼吸着走一步；返回过多久再来。停了以后来的是停之前定的，不管。
    fn wake(&mut self) -> Option<Duration> {
        let step = self.step();
        let elapsed = match self.phase {
            Phase::Holding => 0.0,
            Phase::Breathing(elapsed) => elapsed + step.as_secs_f64(),
            Phase::Resting => return None,
        };
        // 停的那一轮也算在系统定的时间里；呼吸整轮，停下时正好亮着。
        let cycle = self.timing.cycle.as_secs_f64();
        let cycles = ((self.timing.timeout.as_secs_f64() / cycle).round() - 1.0).max(0.0);
        self.phase = match elapsed >= cycles * cycle {
            true => Phase::Resting,
            false => Phase::Breathing(elapsed),
        };
        matches!(self.phase, Phase::Breathing(_)).then_some(step)
    }

    /// 呼吸一步多久：少动画时不渐变，半轮换一次亮、半亮。
    fn step(&self) -> Duration {
        match tondo::reduced_motion() {
            true => self.timing.cycle / 2,
            false => BREATH_STEP,
        }
    }

    fn alpha(&self) -> f32 {
        let Phase::Breathing(elapsed) = self.phase else {
            return 1.0;
        };
        let cycle = self.timing.cycle.as_secs_f64();
        let brightness = match tondo::reduced_motion() {
            true => f64::from(u8::from((elapsed / cycle).fract() < 0.5)),
            false => (1.0 + (elapsed / cycle * std::f64::consts::TAU).cos()) / 2.0,
        };
        (DIMMEST + (1.0 - DIMMEST) * brightness) as f32
    }
}

/// 测试看动画：每样东西这一帧画在哪、最后要到哪（字的坐标，物理像素；淡的是 0..=1）。
#[cfg(test)]
#[derive(Clone, Debug)]
pub(crate) struct Probe {
    /// 光标的横坐标、顶边：（画在哪，要到哪）。
    pub(crate) caret: [(f32, f32); 2],
    /// 选中的开头、结尾那两道边。
    pub(crate) selection: Option<[(f32, f32); 2]>,
    pub(crate) scroll: (f32, f32),
    pub(crate) height: (f32, f32),
    pub(crate) caret_alpha: f32,
    pub(crate) flash: f32,
    pub(crate) typing: super::typing::TypingProbe,
    pub(crate) placeholder: f32,
    pub(crate) invalid: f32,
}

#[cfg(test)]
impl Motion {
    pub(crate) fn probe(&self) -> Probe {
        let target = |spring: &Spring| spring.target() as f32;
        Probe {
            caret: [
                (self.place(0), target(&self.caret[0])),
                (self.place(1), target(&self.caret[1])),
            ],
            selection: self
                .selection
                .as_ref()
                .map(|[start, end]| [(self.place(2), target(start)), (self.place(3), target(end))]),
            scroll: (self.scroll(), self.scroll_target()),
            height: (self.height(), target(&self.height)),
            caret_alpha: self.caret_alpha(),
            flash: self.flash_alpha(),
            typing: self.typing.probe(),
            placeholder: self.placeholder(),
            invalid: self.invalid(),
        }
    }
}
