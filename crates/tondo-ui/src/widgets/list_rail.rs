//! 分组时列表右边一列各组的短名（索引栏）：看得见的最上面那组亮着；在上面按下跳到那一组（组名顶到
//! 最上面），按住上下扫逐组跳，在栏外松开也算完。栏上的指针不落到下面的条目上（不悬停、不选、不拉框），滚轮照常滚
//! 列表。栏占着右边一条，行、格子排在它左边，不压着字；窄到让出这一条各列就要横着滚时没有栏。分组、不分了、放得下放不下
//! 变了时栏淡入淡出，行跟着收窄、放宽。栏上不一定每组都有（最前面没有组名的那段文件夹没有），列了两组以上才有栏。

use std::rc::Rc;

use tondo::{PointerButton, Rect, Spring, SpringParams};

use super::super::text::text;
use super::List;
use crate::element::Element;
use crate::theme::{Corner, TextSize, Tone};
use crate::tree::NodeId;
use crate::units::{Constraints, Extent};
use crate::widget::{Change, Event, EventCx, LayoutCx, Slot, Status};
use crate::widgets::layout::{column, container};

/// 一个短名那一行多高、左右空多少，栏离滚动条、离左边的条目多远（逻辑像素）。
const ITEM_HEIGHT: f32 = 20.0;
const ITEM_PADDING: f32 = 5.0;
const TRAILING: f32 = 6.0;
const LEADING: f32 = 6.0;

/// 第几项说成什么（[`List::scroll_says`]）。
pub(super) type SaysAt<S> = Rc<dyn Fn(&S, usize) -> Option<String>>;

pub(super) struct Rail {
    /// 栏上各格：第几组、短名，按组的顺序；空的是没有栏。
    labels: Rc<[(usize, String)]>,
    /// 不分组了，正淡掉：只剩样子，组已经没了。
    leaving: bool,
    /// 上次排版时放不放得下；没排过的没有。
    fits: Option<bool>,
    /// 来了几成。
    came: Spring,
    /// 上次排版栏在哪（物理像素，相对列表左上角）。
    area: Rect,
    /// 按住了在扫。
    scrubbing: bool,
    /// 点的是栏上哪一格、为它滚到哪（逻辑像素）：最后几组到不了最上面，没再滚开时亮的还是点的那一格。
    picked: Option<(usize, f64)>,
}

impl Rail {
    pub(super) fn none() -> Self {
        Self {
            labels: Rc::default(),
            leaving: false,
            fits: None,
            came: Spring::new(0.0, SpringParams::REARRANGE),
            area: Rect::default(),
            scrubbing: false,
            picked: None,
        }
    }

    /// 栏在用着，点得到。
    pub(super) fn shown(&self) -> bool {
        self.drawn() && !self.leaving && self.fits != Some(false)
    }

    /// 排版时量出来放不放得下。一上来就放不下的不淡，直接没有。返回要不要接着动。
    fn fit(&mut self, fits: bool) -> bool {
        let before = self.fits.replace(fits);
        if self.leaving || before == Some(fits) {
            return false;
        }
        let came = f64::from(u8::from(fits));
        match before {
            Some(_) => self.came.set_target(came),
            None if fits => {}
            None => self.came.jump_to(came),
        }
        self.scrubbing &= fits;
        !self.came.is_settled()
    }

    /// 画着，正淡掉的也算。
    pub(super) fn drawn(&self) -> bool {
        self.labels.len() >= 2
    }

    pub(super) fn merge(&mut self, incoming: &Self) -> Change {
        if incoming.drawn() {
            let change = Change::layout_if(&self.labels, &incoming.labels);
            if change != Change::NONE {
                self.picked = None;
            }
            self.labels = Rc::clone(&incoming.labels);
            self.leaving = false;
            self.came
                .set_target(f64::from(u8::from(self.fits != Some(false))));
            return change | Change::ANIMATE;
        }
        if !self.drawn() || self.leaving {
            return Change::NONE;
        }
        self.leaving = true;
        self.scrubbing = false;
        self.came.set_target(0.0);
        Change::LAYOUT | Change::ANIMATE
    }

    /// 推一步，返回动没动。
    pub(super) fn step(&mut self, seconds: f64) -> bool {
        let moving = !self.came.is_settled();
        self.came.step(seconds);
        moving
    }

    pub(super) fn is_settled(&self) -> bool {
        self.came.is_settled()
    }
}

impl<S: 'static> List<S> {
    /// 分组时右边列一列组的短名：`labels` 是（第几组、短名），按组的顺序，先给 [`List::groups`]。点、按住扫跳到
    /// 那一组。
    pub fn group_rail(
        mut self,
        labels: impl IntoIterator<Item = (usize, impl Into<String>)>,
    ) -> Self {
        let labels: Rc<[(usize, String)]> = labels
            .into_iter()
            .map(|(group, label)| (group, label.into()))
            .collect();
        assert!(
            labels.iter().all(|(group, _)| *group < self.groups.len()),
            "栏上的组都在组里"
        );
        self.rail.labels = labels;
        self.rail.came.jump_to(1.0);
        self
    }

    /// 拖着滚动条时滑块旁边浮出来一小块，写 `says` 给的：和滑块一样高的是第几项，拖到谁那里了。右边列着组名
    /// （[`Self::group_rail`]）时它已经说了，不再写。
    pub fn scroll_says(mut self, says: impl Fn(&S, usize) -> Option<String> + 'static) -> Self {
        self.says = Some(Rc::new(says));
        self
    }

    /// 正拖着滚动条时旁边写什么；内容从控件里 `origin`（物理像素，沿着滚的方向）开始。
    pub(super) fn says_beside_thumb(&self, app: &S, origin: f64) -> Option<Rc<str>> {
        let says = self.says.as_ref().filter(|_| !self.rail.shown())?;
        let beside = (self.scroller.held_at()? - origin) / f64::from(self.scroller.scale());
        let line = self.lines.lines_between(beside, beside + 1.0);
        let item = self.lines.items_in(&line).next()?;
        says(app, item).map(Rc::from)
    }

    /// 栏：亮着的是 `active` 那一组。
    pub(super) fn rail_element(&self, active: Option<usize>) -> Element<S> {
        let rows = self
            .rail
            .labels
            .iter()
            .enumerate()
            .map(|(row, (_, label))| {
                let lit = active == Some(row);
                let tone = match lit {
                    true => Tone::AccentInk,
                    false => Tone::Muted,
                };
                let row = container(text(label.as_str()).size(TextSize::Caption).tone(tone))
                    .padding(crate::units::Edges::symmetric(0.0, ITEM_PADDING))
                    .height(ITEM_HEIGHT)
                    .align_y(crate::units::Align::Center)
                    .corner(Corner::Control);
                match lit {
                    true => row.background(Tone::AccentSoft).into(),
                    false => row.into(),
                }
            })
            .collect();
        column(rows).into()
    }

    /// 栏占着的那一条现在多宽（物理像素）。一行行的跟着栏来去慢慢让；一格格的一下让够，不在半路上换一行几个。`least` 是条目
    /// 最少要多宽。
    pub(super) fn rail_room(&mut self, cx: &mut LayoutCx<'_, S>, room: Extent, least: f32) -> f32 {
        if !self.rail.drawn() {
            return 0.0;
        }
        let node = *cx.children().last().expect("有栏就有它的节点");
        let rail = cx.measure(node, Constraints::new(room.width, room.height));
        let whole = rail.width + (TRAILING + LEADING) * cx.scale();
        if self.rail.fit(least + whole <= room.width) {
            cx.animate();
        }
        let came = match self.cell_width {
            Some(_) => self.rail.came.target(),
            None => self.rail.came.value(),
        };
        (whole * came as f32).round()
    }

    /// 淡完了的栏从子控件里拿掉。
    pub(super) fn drop_gone_rail(&mut self, cx: &mut LayoutCx<'_, S>) {
        if self.rail.leaving && self.rail.is_settled() {
            self.rail = Rail::none();
            let mut children = cx.children();
            children.pop();
            cx.set_children(children.into_iter().map(Slot::Keep).collect());
        }
    }

    /// 栏上亮哪一格：点了的那一格，滚开了就是组名的上边在滚到的地方（逻辑像素）或更上面的最后一组；还在栏上头一组
    /// 前面（最前面那段文件夹）时都不亮。
    fn rail_active(&self, offset: f64) -> Option<usize> {
        if let Some((row, heading)) = self.rail.picked {
            if heading == self.scroller.heading() {
                return Some(row);
            }
        }
        self.rail
            .labels
            .iter()
            .take_while(|(group, _)| self.lines.title_top(*group) <= offset + 0.5)
            .count()
            .checked_sub(1)
    }

    /// 排版时：按滚到的地方换亮着的组，贴着右边（让开滚动条）、在条目那一块竖着居中。`offset` 是滚到的地方（物理
    /// 像素），`own` 是列表多大，`top` 是钉着的列头多高，`gutter` 是滚动条那一条多宽。
    pub(super) fn place_rail(
        &mut self,
        cx: &mut LayoutCx<'_, S>,
        node: NodeId,
        offset: f64,
        own: Extent,
        top: f32,
        gutter: f32,
    ) {
        let scale = cx.scale();
        let active = match self.rail.leaving {
            true => None,
            false => self.rail_active(offset / f64::from(scale)),
        };
        let node = cx.update_child(node, self.rail_element(active));
        cx.fade(node, self.rail.came.value().clamp(0.0, 1.0) as f32);
        let size = cx.measure(node, Constraints::new(own.width, own.height));
        let x = own.width - gutter - (TRAILING * scale).round() - size.width;
        let y = top + ((own.height - top - size.height) / 2.0).max(0.0);
        cx.place(node, x.round(), y.round());
        self.rail.area = Rect::new(
            x.round() as i32,
            y.round() as i32,
            size.width.round() as i32,
            size.height.round() as i32,
        );
    }

    /// 栏上的指针：按下、按住扫跳组，松开收手；栏上挪动接住，不让下面的条目悬停。别的不管。
    pub(super) fn rail_event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        if !self.rail.shown() {
            return Status::Ignored;
        }
        let bounds = cx.bounds();
        let inside = |x: f64, y: f64| {
            self.rail
                .area
                .contains(x - f64::from(bounds.x), y - f64::from(bounds.y))
        };
        match *event {
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Primary,
            } if inside(x, y) => {
                self.rail.scrubbing = true;
                cx.capture_pointer();
                self.rail_jump(y - f64::from(bounds.y), cx);
                Status::Handled
            }
            Event::PointerMoved { y, .. } if self.rail.scrubbing => {
                self.rail_jump(y - f64::from(bounds.y), cx);
                Status::Handled
            }
            Event::PointerMoved { x, y } if inside(x, y) => Status::Handled,
            Event::PointerReleased { .. } if self.rail.scrubbing => {
                self.rail.scrubbing = false;
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    /// 跳到栏上 `y`（物理像素，相对列表上边）那一格的组：组名顶到最上面。
    fn rail_jump(&mut self, y: f64, cx: &mut EventCx<'_, S>) {
        let item = f64::from(ITEM_HEIGHT * cx.scale());
        let last = self.rail.labels.len() - 1;
        let row = (((y - f64::from(self.rail.area.y)) / item).floor().max(0.0) as usize).min(last);
        let top = self.lines.title_top(self.rail.labels[row].0);
        self.scroller.reveal(top, top + self.scroller.viewport());
        self.rail.picked = Some((row, self.scroller.heading()));
        cx.invalidate(Change::ANIMATE | Change::LAYOUT);
    }
}
