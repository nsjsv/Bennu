//! 输入框里会动的：光标滑到新位置、呼吸，选中底色两头跟着滑，单行的字横着滚，多行框长高、缩矮，悬停、焦点圈、
//! 警示圈、占位字淡入淡出，回车交了时框闪一下，打字时字淡入、滑开、往下掉（[`super::typing`]）。位置都在字的
//! 坐标里（物理像素，相对整段字的左上角），目标由排好的字定（[`Motion::aim`]）。

use std::time::Duration;

use tondo::{CaretBlink, Color, Painter, Paragraph, Rect, Spring, SpringParams, TextSystem};

use super::typing::Typing;
use super::{Lines, Shaped};
use crate::widget::{Animation, Change};
use crate::widgets::caret_breath::Breath;
use crate::widgets::selection_edges::SelectionEdges;

pub(super) struct Motion {
    hover: Spring,
    focus: Spring,
    /// 光标露着几成：有焦点、窗口又正用着时露着。
    caret_shown: Spring,
    invalid: Spring,
    placeholder: Spring,
    /// 光标的横坐标、顶边。
    caret: [Spring; 2],
    /// 选中的开头、结尾那两道边（头一行、末一行上）。
    selection: SelectionEdges,
    /// 露不下的字往左（折着行的往上）挪了多少。
    scroll: Spring,
    /// 整个框多高；折着行的字多宽（框跟着它），别的用不着，一直是 0。
    height: Spring,
    width: Spring,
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

/// 光标那一道竖线按什么画（物理像素）：字的左上角离框的左上角多远（还没往左、往上挪），多宽多高。
#[derive(Clone, Copy, Debug)]
pub(super) struct CaretBox {
    pub(super) origin: (i32, i32),
    /// 字往哪边挪（[`Lines::scrolls`]）。
    pub(super) scrolls: (i32, i32),
    pub(super) width: f32,
    pub(super) height: f32,
}

/// 画出来看得出的样子：变了才重画；高度、宽度变了还要重排。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Look {
    /// 悬停、焦点、警示、占位字、光标、回车闪的亮度，按 1/255。
    fades: [u8; 6],
    /// 光标横坐标、顶边，选中两头，按 1/8 像素（画在小数像素上）；横着挪按整像素（字画在整像素上）。
    places: [i32; 5],
    height: i32,
    width: i32,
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
            caret_shown: Spring::new(0.0, SpringParams::FADE),
            invalid: Spring::new(0.0, SpringParams::FADE),
            placeholder: Spring::new(f64::from(u8::from(empty)), SpringParams::FADE),
            caret: [place(), place()],
            selection: SelectionEdges::default(),
            scroll: Spring::new(0.0, SpringParams::MOTION),
            height: Spring::new(0.0, SpringParams::MOTION),
            width: Spring::new(0.0, SpringParams::MOTION),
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

    pub(super) fn set_focus(&mut self, focused: bool) {
        self.focus.set_target(f64::from(u8::from(focused)));
    }

    pub(super) fn show_caret(&mut self, shown: bool, blink: CaretBlink) {
        self.caret_shown.set_target(f64::from(u8::from(shown)));
        match shown {
            true => self.wake = self.breath.restart(blink),
            // 光标淡出，不再为它定时。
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

    /// 排好的字换成 `shown`：新字淡入、挪了的滑过去、删掉的往下掉（拼着的拼音换掉不算删）。
    pub(super) fn typed(
        &mut self,
        shaped: &mut Shaped,
        lines: Lines,
        system: &mut TextSystem,
        shown: &str,
    ) {
        let (size, wrap) = (shaped.size, shaped.wrap);
        let retype = |text: &mut Paragraph| lines.retype(text, system, shown, size, wrap);
        let preedit = shaped.preedit.clone();
        self.typing.typed(&mut shaped.text, preedit, shown, retype);
        shaped.empty = shown.is_empty();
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
        let ends = shaped
            .selection
            .as_ref()
            .map(|range| [range.start, range.end].map(|byte| shaped.text.caret(byte).x.round()));
        self.selection.aim(ends, || self.caret[0].value() as f32);
        self.caret[0].set_target(f64::from(x));
        self.caret[1].set_target(f64::from(top));
        let scroll = shaped.scroll(lines, self.scroll.target() as f32);
        self.scroll.set_target(f64::from(scroll));
        self.height.set_target(f64::from(shaped.height(lines)));
        if let Lines::Folded { .. } = lines {
            self.width.set_target(f64::from(shaped.width()));
        }
        // 打字时占位字快点走开，免得和刚打的字叠着；删空了慢慢回来。
        self.placeholder.retune(match shaped.empty {
            true => SpringParams::FADE,
            false => SpringParams::FADE_OUT,
        });
        self.placeholder
            .set_target(f64::from(u8::from(shaped.empty)));
        if !(focused && same_geometry) {
            land(self.caret.iter_mut().chain([&mut self.scroll]));
            self.selection.land();
        }
        if !same_geometry {
            land([&mut self.height, &mut self.width, &mut self.placeholder]);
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
                let (x, y) = Self::text_corner(look, caret);
                let area = area.translate(x, y);
                animation.repaint = Some(animation.repaint.map_or(area, |caret| caret.union(area)));
            }
            (Some(_), None) => animation.change |= Change::PAINT,
        }
        if (look.height, look.width) != (before.height, before.width) {
            animation.change |= Change::LAYOUT;
        }
        animation
    }

    fn springs(&mut self) -> impl Iterator<Item = &mut Spring> {
        [
            &mut self.hover,
            &mut self.focus,
            &mut self.caret_shown,
            &mut self.invalid,
            &mut self.placeholder,
            &mut self.scroll,
            &mut self.height,
            &mut self.width,
            &mut self.flash,
        ]
        .into_iter()
        .chain(&mut self.caret)
        .chain(self.selection.springs())
    }

    fn look(&self) -> Look {
        let fade = |value: f64| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        let eighths = |spring: &Spring| (spring.value() * 8.0).round() as i32;
        let [start, end] = self.selection.places();
        Look {
            fades: [
                fade(self.hover.value()),
                fade(self.focus.value()),
                fade(self.invalid.value()),
                fade(self.placeholder.value()),
                fade(self.caret_shown.value() * f64::from(self.breath.alpha())),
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
            width: self.width.value().round() as i32,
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

    #[cfg(test)]
    fn place(&self, index: usize) -> f32 {
        self.painted.places[index] as f32 / 8.0
    }

    /// 光标这一帧画成的那一道：左、上、右、下（相对框的左上角）。
    pub(super) fn caret_edges(&self, caret: CaretBox) -> [f32; 4] {
        Self::caret_edges_in(self.painted, caret)
    }

    /// 字的左上角这一帧离框的左上角多远。
    fn text_corner(look: Look, caret: CaretBox) -> (i32, i32) {
        (
            caret.origin.0 - caret.scrolls.0 * look.places[4],
            caret.origin.1 - caret.scrolls.1 * look.places[4],
        )
    }

    fn caret_edges_in(look: Look, caret: CaretBox) -> [f32; 4] {
        let eighths = |value: i32| value as f32 / 8.0;
        let (x, y) = Self::text_corner(look, caret);
        let left = x as f32 + eighths(look.places[0]);
        let top = y as f32 + eighths(look.places[1]);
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

    pub(super) fn text_width(&self) -> f32 {
        self.painted.width as f32
    }

    pub(super) fn selection_edges(&self) -> &SelectionEdges {
        &self.selection
    }
}

/// 直接落到目标上，不滑。
fn land<'a>(springs: impl IntoIterator<Item = &'a mut Spring>) {
    for spring in springs {
        spring.jump_to(spring.target());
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
                .targets()
                .map(|[start, end]| [(self.place(2), start), (self.place(3), end)]),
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
