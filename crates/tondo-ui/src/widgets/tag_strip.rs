//! 一排标签（列表的「标签」列）：每个一小块，圆点加名字，从左往右排，放不下的收成「+3」；连第一个都放不下时它变窄、名字
//! 截断。整排是一个控件：列表里每行都有这一格，一块一个控件会把滚动拖慢。

use tondo::{accesskit, FontWeight, Painter, Rect, TextLine};

use super::choice::Dot;
use super::tag::{paint_block, DOT_INSET, LEADING};
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{newer, AccessCx, Change, LayoutCx, PaintCx, Widget};

/// 一块多高、两块之间隔多远（逻辑像素）。
const HEIGHT: f32 = 22.0;
const GAP: f32 = 4.0;

pub struct TagStrip {
    tags: Vec<(String, Dot)>,
    /// 排好的名字和按多大的字排的。
    shaped: Option<(f32, Vec<TextLine>)>,
    /// 画出来的几块：左边、宽（物理像素）。
    blocks: Vec<(i32, i32)>,
    /// 没画出来的有几个，写在哪。
    more: Option<(i32, TextLine)>,
}

pub fn tag_strip(tags: Vec<(String, Dot)>) -> TagStrip {
    TagStrip {
        tags,
        shaped: None,
        blocks: Vec::new(),
        more: None,
    }
}

/// 宽 `widths` 的几块在 `room` 里画得下前几块（至少一块），和没画的那几个的「+N」：`more` 排它、`more_width` 量它。
fn fitted<M>(
    widths: &[f32],
    room: f32,
    gap: f32,
    mut more: impl FnMut(usize) -> M,
    more_width: impl Fn(&M) -> f32,
) -> (usize, Option<M>) {
    let packed = |count: usize| -> f32 { widths[..count].iter().map(|width| width + gap).sum() };
    let all = widths.len();
    if packed(all) - gap <= room {
        return (all, None);
    }
    for count in (1..all).rev() {
        let hidden = more(all - count);
        if count == 1 || packed(count) + more_width(&hidden) <= room {
            return (count, Some(hidden));
        }
    }
    (all, None)
}

impl<S: 'static> Widget<S> for TagStrip {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: TagStrip = newer(newer_widget);
        if incoming.tags == self.tags {
            return Change::NONE;
        }
        *self = incoming;
        Change::LAYOUT | Change::PAINT
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let size = cx.font_px(cx.theme().text.caption);
        if self.shaped.as_ref().is_none_or(|(at, _)| *at != size) {
            let names = self.tags.iter();
            let lines = names.map(|(name, _)| cx.text().line(name, size, FontWeight::Regular));
            self.shaped = Some((size, lines.collect()));
        }
        let lines = &self.shaped.as_ref().expect("刚排好").1;
        let around = cx.px(DOT_INSET + LEADING);
        let widths: Vec<f32> = lines
            .iter()
            .map(|line| (line.width() + around).ceil())
            .collect();
        let (room, gap) = (constraints.max.width, cx.px(GAP).round());
        let more = |hidden: usize| {
            let hidden = format!("+{hidden}");
            cx.text().line(&hidden, size, FontWeight::Regular)
        };
        let (shown, more) = fitted(&widths, room, gap, more, |more| more.width().ceil());
        self.more = more.map(|more| (0, more));
        let kept = self
            .more
            .as_ref()
            .map_or(0.0, |(_, more)| gap + more.width().ceil());
        let mut x = 0.0;
        self.blocks.clear();
        for width in &widths[..shown] {
            let width = width.min((room - kept - x).max(0.0));
            self.blocks.push((x as i32, width as i32));
            x += width + gap;
        }
        if let Some((left, more)) = &mut self.more {
            *left = x as i32;
            x += more.width().ceil() + gap;
        }
        let content = Extent::new((x - gap).max(0.0), cx.px(HEIGHT).round());
        constraints.fit(Frame::default(), content, cx.scale())
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let Some((_, lines)) = &self.shaped else {
            return;
        };
        let bounds = cx.bounds;
        let height = (cx.px(HEIGHT).round() as i32).min(bounds.height);
        let top = bounds.y + (bounds.height - height) / 2;
        let blocks = self.blocks.iter().zip(&self.tags).zip(lines);
        for (((left, width), (_, dot)), line) in blocks {
            let block = Rect::new(bounds.x + left, top, *width, height);
            paint_block(painter, cx, block, Some(*dot), line, block.width);
        }
        if let Some((left, more)) = &self.more {
            let y = top + ((height as f32 - more.height()) / 2.0).round() as i32;
            let muted = cx.theme.palette.muted;
            more.draw(painter, cx.text, bounds.x + left, y, muted);
        }
    }

    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<accesskit::Node> {
        let mut node = accesskit::Node::new(accesskit::Role::Label);
        let names: Vec<&str> = self.tags.iter().map(|(name, _)| name.as_str()).collect();
        node.set_label(names.join(", "));
        Some(node)
    }
}

crate::into_element!(TagStrip);

#[cfg(test)]
mod tests {
    use super::fitted;

    /// 「+N」本身也要地方：放不下它时再少画一块；再窄也画第一块。
    #[test]
    fn blocks_that_do_not_fit_are_counted_instead() {
        let fit = |room: f32| fitted(&[40.0, 40.0, 40.0], room, 4.0, |hidden| hidden, |_| 16.0);
        assert_eq!(fit(128.0), (3, None));
        assert_eq!(fit(127.0), (2, Some(1)));
        assert_eq!(fit(103.0), (1, Some(2)));
        assert_eq!(fit(20.0), (1, Some(2)));
        let alone = fitted(&[40.0], 20.0, 4.0, |hidden| hidden, |_| 16.0);
        assert_eq!(alone, (1, None), "只有一个就让它变窄");
        let none = fitted(&[], 20.0, 4.0, |hidden: usize| hidden, |_| 16.0);
        assert_eq!(none, (0, None));
    }
}
