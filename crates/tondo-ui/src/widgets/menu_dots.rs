//! 菜单里的一排圆点（右键菜单里常用的标签、换颜色）：点一个勾上、再点去掉，菜单留着。圆点下面一行小字平时写这一排是什么，
//! 指着一个时写它的名字。键盘左右在圆点之间走。一块菜单最多一排，放不下的折到下一行。

use std::rc::Rc;

use tondo::accesskit::{self, Node, Role, Toggled};
use tondo::{Painter, Rect, Spring, SpringParams, TextLine};

use super::super::icon::{draw_icon, Icon};
use super::super::jelly::BOUNCE;
use super::super::menu_item::{Mark, MenuDot, MenuItem};
use super::super::press::quantize;
use super::{MenuPanel, RowText, ICON, TEXT_INSET};
use crate::glow::Spot;
use crate::widget::{access_rect, Change, EventCx, PaintCx};

/// 一行最多几个；一格多大、圆点多大、勾上以后多大、里面的勾多大、名字那一行多高、圆点上面留多少（逻辑像素）。
const PER_LINE: usize = 8;
const CELL: f32 = 28.0;
const SIZE: f32 = 14.0;
const MARKED_SIZE: f32 = 18.0;
const GLYPH: f32 = 12.0;
const NAME_HEIGHT: f32 = 22.0;
const TOP_GAP: f32 = 3.0;

/// `count` 个圆点那一行多高（逻辑像素）。
pub(super) fn dots_height(count: usize) -> f32 {
    TOP_GAP + count.div_ceil(PER_LINE) as f32 * CELL + NAME_HEIGHT
}

/// `count` 个圆点要多宽（逻辑像素，从行的左边算起）。
pub(super) fn dots_width(count: usize) -> f32 {
    2.0 * first_cell() + count.min(PER_LINE) as f32 * CELL
}

/// 头一格离行的左边多远：圆点和别的行的图标竖着对齐。
fn first_cell() -> f32 {
    TEXT_INSET + (ICON - CELL) / 2.0
}

/// 一个圆点勾上了几成；勾掉的时候里面的记号还要画着淡掉。
struct Marked {
    grown: Spring,
    painted: i32,
    glyph: Option<Mark>,
}

impl Marked {
    fn new(mark: Option<Mark>) -> Self {
        let grown = f64::from(u8::from(mark.is_some()));
        Self {
            grown: Spring::new(grown, BOUNCE),
            painted: quantize(grown),
            glyph: mark,
        }
    }

    fn follow(&mut self, mark: Option<Mark>) {
        self.grown.set_target(f64::from(u8::from(mark.is_some())));
        self.glyph = mark.or(self.glyph);
    }
}

/// 菜单里那一排圆点此刻的样子，新描述不带来的。
pub(super) struct DotsLook {
    /// 指着第几个（高亮在这一排上时才算数）。
    pub(super) pointed: usize,
    marked: Vec<Marked>,
    /// 名字那一行写着哪个的名字（`None` 是这一排是什么），正从哪个换过来。
    named: Option<usize>,
    named_before: Option<usize>,
    renaming: Spring,
    painted_renaming: i32,
}

impl Default for DotsLook {
    fn default() -> Self {
        Self {
            pointed: 0,
            marked: Vec::new(),
            named: None,
            named_before: None,
            renaming: Spring::new(1.0, SpringParams::FADE),
            painted_renaming: quantize(1.0),
        }
    }
}

impl DotsLook {
    /// 照 `dots` 换：同一排的勾弹出来、缩回去，换了一排的直接是那个样子。
    pub(super) fn follow<'a, S: 'static>(
        &mut self,
        dots: impl Iterator<Item = &'a MenuDot<S>> + Clone,
    ) {
        if self.marked.len() != dots.clone().count() {
            self.marked = dots.map(|dot| Marked::new(dot.mark)).collect();
            self.pointed = 0;
            return;
        }
        for (marked, dot) in self.marked.iter_mut().zip(dots) {
            marked.follow(dot.mark);
        }
    }

    fn name(&mut self, named: Option<usize>) {
        if self.named == named {
            return;
        }
        self.named_before = std::mem::replace(&mut self.named, named);
        self.renaming.jump_to(0.0);
        self.renaming.set_target(1.0);
    }

    /// 往前推，返回看得出的变化。
    pub(super) fn step(&mut self, seconds: f64) -> Change {
        self.renaming.step(seconds);
        let renaming = quantize(self.renaming.value());
        let mut change = Change::paint_if(&self.painted_renaming, &renaming);
        self.painted_renaming = renaming;
        for marked in &mut self.marked {
            marked.grown.step(seconds);
            let grown = quantize(marked.grown.value());
            change |= Change::paint_if(&marked.painted, &grown);
            marked.painted = grown;
        }
        change
    }

    pub(super) fn is_settled(&self) -> bool {
        self.renaming.is_settled() && self.marked.iter().all(|marked| marked.grown.is_settled())
    }
}

impl<S: 'static> MenuPanel<S> {
    /// 圆点那一排是第几行。
    pub(super) fn dots_row(&self) -> Option<usize> {
        self.items.iter().position(|item| !item.dots.is_empty())
    }

    /// 圆点那一排在 `row` 上时第 `dot` 个的那一格。
    fn dot_cell(row: Rect, dot: usize, scale: f32) -> Rect {
        let px = |logical: f32| (logical * scale).round() as i32;
        let (line, column) = ((dot / PER_LINE) as f32, (dot % PER_LINE) as f32);
        Rect::new(
            row.x + px(first_cell() + column * CELL),
            row.y + px(TOP_GAP + line * CELL),
            px(CELL),
            px(CELL),
        )
    }

    /// 第 `dot` 个的高光画在哪。
    pub(super) fn dot_spot(&self, dot: usize, scale: f32) -> Option<Spot> {
        let row = self.dots_row()?;
        let cell = Self::dot_cell(self.row(row, self.size.0, scale), dot, scale);
        Some(Spot {
            rect: cell,
            radius: cell.width as f32 / 2.0,
            ring: None,
        })
    }

    /// 高亮在第 `index` 行时高光、读屏软件认的编号：圆点接在各行后面往下编。
    pub(super) fn part_of(&self, index: usize) -> usize {
        match self.dots_row() == Some(index) {
            true => self.items.len() + self.dots.pointed,
            false => index,
        }
    }

    /// 编号 `part` 是第几行；是一个圆点的先指着它。
    pub(super) fn row_of_part(&mut self, part: usize) -> usize {
        match (part.checked_sub(self.items.len()), self.dots_row()) {
            (Some(dot), Some(row)) => {
                self.dots.pointed = dot;
                row
            }
            _ => part,
        }
    }

    /// 菜单上 `local`（物理像素，相对菜单左上角）那里能点的：第几行，圆点那一排还要指着其中一个。
    pub(super) fn pressable_under(&mut self, local: (f64, f64), scale: f32) -> Option<usize> {
        let row = self.row_under(local, scale)?;
        if !self.items[row].enabled() {
            return None;
        }
        if self.dots_row() == Some(row) {
            let of_row = self.row(row, self.size.0, scale);
            let dot = (0..self.items[row].dots.len())
                .find(|dot| Self::dot_cell(of_row, *dot, scale).contains(local.0, local.1))?;
            self.dots.pointed = dot;
        }
        Some(row)
    }

    /// 高亮在圆点那一排上时，左右走一个；走不动（到头了、不在那一排上）返回假。
    pub(super) fn step_dot(&mut self, forward: bool, cx: &mut EventCx<'_, S>) -> bool {
        let Some(row) = self.active.filter(|row| self.dots_row() == Some(*row)) else {
            return false;
        };
        let next = match forward {
            true => self.dots.pointed + 1,
            false => self.dots.pointed.wrapping_sub(1),
        };
        if next >= self.items[row].dots.len() {
            return false;
        }
        self.dots.pointed = next;
        self.highlighted(cx);
        true
    }

    /// 点了指着的那个。
    pub(super) fn press_dot(&self, row: usize, cx: &mut EventCx<'_, S>) {
        let action = Rc::clone(&self.items[row].dots[self.dots.pointed].action);
        cx.update(|app| action(app));
    }

    /// 名字那一行跟着高亮换。
    pub(super) fn name_dot(&mut self) {
        let on_dots = self.active.is_some() && self.active == self.dots_row();
        let pointed = self.dots.pointed;
        self.dots.name(on_dots.then_some(pointed));
    }

    pub(super) fn dot_nodes(&self, bounds: Rect, scale: f32) -> Vec<Node> {
        let Some(row) = self.dots_row() else {
            return Vec::new();
        };
        let of_row = self.row(row, bounds.width, scale);
        let dots = self.items[row].dots.iter().enumerate();
        dots.map(|(index, dot)| {
            let mut node = Node::new(Role::MenuItemCheckBox);
            node.set_label(dot.name.as_str());
            node.set_toggled(match dot.mark {
                Some(Mark::Check) => Toggled::True,
                Some(Mark::Dash) => Toggled::Mixed,
                None => Toggled::False,
            });
            node.add_action(accesskit::Action::Click);
            let cell = Self::dot_cell(of_row, index, scale);
            node.set_bounds(access_rect(cell.translate(bounds.x, bounds.y)));
            node
        })
        .collect()
    }

    /// 画圆点那一排，`row` 是它在面上的范围。
    pub(super) fn paint_dots(
        &self,
        painter: &mut Painter,
        cx: &mut PaintCx<'_>,
        (item, line): (&MenuItem<S>, &RowText),
        row: Rect,
        alpha: f32,
    ) {
        let palette = &cx.theme.palette;
        for (index, (dot, marked)) in item.dots.iter().zip(&self.dots.marked).enumerate() {
            let cell = Self::dot_cell(row, index, cx.scale);
            let center = (
                cell.x as f32 + cell.width as f32 / 2.0,
                cell.y as f32 + cell.height as f32 / 2.0,
            );
            let grown = marked.painted as f32 / 4096.0;
            let radius = cx.px(SIZE + (MARKED_SIZE - SIZE) * grown) / 2.0;
            let color = dot.dot.color(palette);
            painter.fill_circle(center, radius, color.with_alpha(color.a * alpha));
            let glyph = match marked.glyph.filter(|_| marked.painted > 0) {
                Some(Mark::Check) => Icon::Check,
                Some(Mark::Dash) => Icon::Minimize,
                None => continue,
            };
            let size = cx.px(GLYPH).round() as i32;
            let frame = Rect::new(
                (center.0 - size as f32 / 2.0).round() as i32,
                (center.1 - size as f32 / 2.0).round() as i32,
                size,
                size,
            );
            // 圆点在浅色主题里偏深、在深色主题里偏浅：浮层的底色压在上面都看得清。
            let ink = palette.popover.with_alpha(grown.clamp(0.0, 1.0) * alpha);
            draw_icon(painter, &glyph, frame, ink);
        }
        let text_of = |named: Option<usize>| -> &TextLine {
            named
                .and_then(|dot| line.dot_names.get(dot))
                .unwrap_or(&line.label)
        };
        let left = row.x + cx.px(TEXT_INSET).round() as i32;
        let room = row.right() - cx.px(TEXT_INSET).round() as i32 - left;
        let top = row.bottom() as f32 - cx.px(NAME_HEIGHT);
        let arrived = self.dots.painted_renaming as f32 / 4096.0;
        for (named, shown) in [
            (self.dots.named_before, 1.0 - arrived),
            (self.dots.named, arrived),
        ] {
            if shown <= 0.0 {
                continue;
            }
            let text = text_of(named);
            let y = top + (cx.px(NAME_HEIGHT) - text.height()) / 2.0;
            let color = match named {
                Some(_) => palette.text,
                None => palette.muted,
            };
            let color = color.with_alpha(color.a * alpha * shown);
            text.draw_fitted(painter, cx.text, left, y.round() as i32, room, color);
        }
    }
}
