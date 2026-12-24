//! 换了样子还是同一个东西：同一个标签的元素上一次排版画在别处、是别的大小，新的一出现就从那里一路走到、
//! 变到自己的位置和大小（列表↔网格时文件的图标从一行左边的小图标变成格子里的大图标，名字从图标右边挪到
//! 下面）。上一次没画的（只有新样子才有的日期、大小，从看不见的地方来的）等飞的走过一半，在自己的地方淡入。
//!
//! 只在装它的内容换样子时飞（[`LayoutCx::restyling`]）：滚动、换排序、拖宽时跟着就变。大小一路变是按变到的大小重新
//! 排里面的内容（图标照样清楚），不是把画好的拉伸；字一出发就按新的宽度折好行，只走位置（[`Morph::keep_size`]）。
//! 位置由框架在定下范围时挪（[`Widget::morph`]）：自己排版时还不知道会被摆在哪。

use std::hash::Hash;

use tondo::{Rect, Spring, SpringParams};

use super::content::Content;
use crate::element::{hash_key, Element, Key};
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{newer, Animation, Change, Children, LayoutCx, Morphing, Sizing, Widget};

/// 上次没画的在这一趟的这一段里淡入。
const FADES_IN: (f32, f32) = (0.5, 0.9);

pub struct Morph<S: 'static> {
    /// 没有的是只有一种样子才有的（[`emerging`]）。
    tag: Option<Key>,
    content: Content<S>,
    sizing: Sizing,
    /// 排过了：一直在的，换样子时不重新淡入。
    laid_out: bool,
    arrival: Option<Arrival>,
}

/// 换了样子以后这一趟：从 `from`（窗口里的物理像素）飞过来，上次没画的就地淡入。
struct Arrival {
    from: Option<Rect>,
    progress: Spring,
}

/// `content` 换了样子还是同一个东西，`tag` 认它（整个窗口里不重复，比如条目的键加上是哪一块）。
pub fn morph<S: 'static>(tag: impl Hash, content: impl Into<Element<S>>) -> Morph<S> {
    Morph {
        tag: Some(hash_key(&tag)),
        ..emerging(content)
    }
}

/// `content` 只有一种样子才有，换过来时淡入。
pub(crate) fn emerging<S: 'static>(content: impl Into<Element<S>>) -> Morph<S> {
    Morph {
        tag: None,
        content: Content::new(content),
        sizing: Sizing::Grows,
        laid_out: false,
        arrival: None,
    }
}

impl<S: 'static> Morph<S> {
    /// 只走位置，一出发就是新的大小：字一路变宽的话，每一帧都要重新折行、省略，看着在抖。
    pub fn keep_size(mut self) -> Self {
        self.sizing = Sizing::Kept;
        self
    }
}

impl Arrival {
    fn progress(&self) -> f32 {
        self.progress.value() as f32
    }

    fn opacity(&self) -> f32 {
        let (start, end) = FADES_IN;
        match self.from {
            Some(_) => 1.0,
            None => ((self.progress() - start) / (end - start)).clamp(0.0, 1.0),
        }
    }
}

/// 一趟刚出发：装着它们的（[`crate::swap`]）用同一个，和它们同时到。
pub(super) fn flight() -> Spring {
    let mut progress = Spring::new(0.0, SpringParams::REARRANGE);
    progress.set_target(1.0);
    progress
}

/// 从 `from` 走到 `to` 走了 `progress` 成。
fn toward(from: f32, to: f32, progress: f32) -> f32 {
    from + (to - from) * progress
}

impl<S: 'static> Widget<S> for Morph<S> {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Morph<S> = newer(newer_widget);
        self.tag = incoming.tag;
        self.content = incoming.content;
        self.sizing = incoming.sizing;
        Change::NONE
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        Children::New(vec![self.content.take()])
    }

    fn frame(&self) -> Frame {
        self.content.frame()
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let natural = cx.measure(content, constraints);
        if cx.is_restyling() && (self.tag.is_some() || !self.laid_out) {
            cx.animate();
            self.arrival = Some(Arrival {
                from: self.tag.and_then(|tag| cx.morphed_from(tag)),
                progress: flight(),
            });
        }
        self.laid_out = true;
        if let (Sizing::Grows, Some(arrival)) = (self.sizing, &self.arrival) {
            if let Some(from) = arrival.from {
                let progress = arrival.progress();
                cx.measure(
                    content,
                    Constraints::tight(
                        toward(from.width as f32, natural.width, progress),
                        toward(from.height as f32, natural.height, progress),
                    ),
                );
            }
        }
        cx.place(content, 0.0, 0.0);
        cx.fade(content, self.arrival.as_ref().map_or(1.0, Arrival::opacity));
        // 外面按本来的大小排：飞的时候旁边的东西不跟着动。
        natural
    }

    fn morph(&self, bounds: Rect) -> Option<Morphing> {
        let flight = self
            .arrival
            .as_ref()
            .and_then(|arrival| Some((arrival.from?, arrival.progress())));
        let shift = flight.map_or((0, 0), |(from, progress)| {
            let at = |from: i32, to: i32| {
                (toward(from as f32, to as f32, progress) - to as f32).round() as i32
            };
            (at(from.x, bounds.x), at(from.y, bounds.y))
        });
        Some(Morphing {
            tag: self.tag?,
            shift,
            sizing: self.sizing,
        })
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let Some(arrival) = &mut self.arrival else {
            return Animation::IDLE;
        };
        arrival.progress.step(seconds);
        let running = !arrival.progress.is_settled();
        if !running {
            self.arrival = None;
        }
        Animation {
            change: Change::LAYOUT,
            running,
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic Morph);
