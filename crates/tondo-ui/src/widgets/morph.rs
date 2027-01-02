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
use crate::tree::Takeover;
use crate::units::{Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, Animation, Change, Children, Departure, LayoutCx, Morphing, Sizing, Widget,
};

/// 大图来了这么久（秒）才换走的，照平常的快慢飞；换得比这快，也飞得一样快（[`pace_after`]）。
const UNHURRIED: f64 = 0.27;
/// 最快约 0.05 秒走到九成：再快就只剩一两帧，看不出是飞过去的。
const QUICKEST_STIFFNESS: f64 = 2500.0;
/// 上次没画的在这一趟的这一段里淡入。
const FADES_IN: (f32, f32) = (0.5, 0.9);

pub struct Morph<S: 'static> {
    /// 没有的是只有一种样子才有的（[`emerging`]）。
    tag: Option<Key>,
    /// 换样子以前这个标签的在时从它那里来（[`Morph::grown_from`]）。
    origin: Option<Key>,
    content: Content<S>,
    sizing: Sizing,
    /// 排过了：一直在的，换样子时不重新淡入。
    laid_out: bool,
    /// 大的那一份换走了，下次排版从那里飞回来，或者就地淡入（[`Widget::recall`]）。
    recalled: Option<(Option<Departure>, SpringParams)>,
    /// 起飞时按什么排、排出来多大：路上每一帧不再按落下以后的大小排一遍，图要多缩一次。
    landing: Option<(Constraints, Extent)>,
    arrival: Option<Arrival>,
}

/// 换了样子以后这一趟：从 `from`（窗口里的物理像素）飞过来，上次没画的就地淡入。
struct Arrival {
    from: Option<Departure>,
    progress: Spring,
    /// 上一次排版时走了几成：这一帧推了一步、还没排就换走了的，大小和位置都停在那里。
    laid_out: f32,
    /// 来了多久（[`Morphing::age`]）。
    age: f64,
    pace: SpringParams,
    homeward: bool,
}

/// `content` 换了样子还是同一个东西，`tag` 认它（整个窗口里不重复，比如条目的键加上是哪一块）。
pub fn morph<S: 'static>(tag: impl Hash, content: impl Into<Element<S>>) -> Morph<S> {
    tagged(morph_tag(tag), content)
}

/// [`morph`] 里 `tag` 算出来的那个：控件自己包的那一块（[`crate::List::arrows_fly_as`]）要和别处画的认作同一个时用。
pub fn morph_tag(tag: impl Hash) -> u64 {
    hash_key(&tag)
}

pub(crate) fn tagged<S: 'static>(tag: Key, content: impl Into<Element<S>>) -> Morph<S> {
    Morph {
        tag: Some(tag),
        ..emerging(content)
    }
}

/// `content` 只有一种样子才有，换过来时淡入。
pub(crate) fn emerging<S: 'static>(content: impl Into<Element<S>>) -> Morph<S> {
    Morph {
        tag: None,
        origin: None,
        content: Content::new(content),
        sizing: Sizing::Grows,
        laid_out: false,
        recalled: None,
        landing: None,
        arrival: None,
    }
}

impl<S: 'static> Morph<S> {
    /// 落下以后多大：铺满的不用排就知道，大图少缩一遍。
    fn landing_size(&self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let frame = cx.frame_of(content);
        if let (Length::Fill(_), Length::Fill(_)) = (frame.width, frame.height) {
            return constraints.fit(frame, Extent::ZERO, cx.scale());
        }
        cx.in_passing(None, |cx| cx.measure(content, constraints))
    }

    /// 换样子以前有标签是 `origin` 的就从它那里来，没有再找同一个标签的：一个东西同时画了一大一小两份的样子，换过来大的从原来
    /// 那一份长大，换走时缩回去。
    pub fn grown_from(mut self, origin: impl Hash) -> Self {
        self.origin = Some(hash_key(&origin));
        self
    }

    /// 只走位置，一出发就是新的大小：字一路变宽的话，每一帧都要重新折行、省略，看着在抖。
    pub fn keep_size(mut self) -> Self {
        self.sizing = Sizing::Kept;
        self
    }
}

impl Arrival {
    fn opacity(&self) -> f32 {
        let (start, end) = FADES_IN;
        match self.from {
            Some(_) => 1.0,
            None => ((self.laid_out - start) / (end - start)).clamp(0.0, 1.0),
        }
    }
}

/// 一趟刚出发：装着它们的（[`crate::swap`]）用同一个，和它们同时到。
pub(super) fn flight(pace: SpringParams) -> Spring {
    let mut progress = Spring::new(0.0, pace);
    progress.set_target(1.0);
    progress
}

/// 看了 `seen` 秒就换走的，这一趟飞多快：翻得越快飞得越快，每一张都飞到，又不用等它。
pub(super) fn pace_after(seen: f64) -> SpringParams {
    let calm = SpringParams::REARRANGE;
    // 走完一趟要多久和刚度的平方根成反比。
    let stiffness = calm.stiffness * (UNHURRIED / seen).powi(2);
    SpringParams {
        stiffness: stiffness.clamp(calm.stiffness, QUICKEST_STIFFNESS),
        ..calm
    }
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
        // 画在哪按标签记：换了标签要重新记一遍。
        let change = Change::layout_if(&self.tag, &incoming.tag);
        self.tag = incoming.tag;
        self.origin = incoming.origin;
        self.content = incoming.content;
        self.sizing = incoming.sizing;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        Children::New(vec![self.content.take()])
    }

    fn frame(&self) -> Frame {
        self.content.frame()
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let recalled = self.recalled.take();
        if recalled.is_some() || cx.is_restyling() && (self.tag.is_some() || !self.laid_out) {
            cx.animate();
            let sources = [self.origin, self.tag].into_iter().flatten();
            let before = cx.takes_over();
            // 接着的那一份已经有这么大了：就在原地换，不再走一趟。
            let in_place = before.as_ref().is_some_and(|before| {
                before.from.area.width as f32 >= self.landing_size(cx, constraints).width.floor()
            });
            let homeward = matches!(recalled, Some((Some(_), _)));
            let (from, pace, age) = match (recalled, before) {
                (Some((from, pace)), _) => (from, pace, 0.0),
                (None, Some(Takeover { from, age, pace })) => (Some(from), pace, age),
                (None, None) => {
                    let from = sources.into_iter().find_map(|tag| cx.morphed_from(tag));
                    (from, SpringParams::REARRANGE, 0.0)
                }
            };
            self.arrival = Some(Arrival {
                from,
                progress: match in_place {
                    true => Spring::new(1.0, pace),
                    false => flight(pace),
                },
                laid_out: 0.0,
                age,
                pace,
                homeward,
            });
        }
        // 边飞边变大小的，里面每一帧都按路上的大小排，落下以后多大只在出发时量一次；别的按自己的大小排，里面换了什么也跟着换。
        let resizing = self.arrival.as_ref().is_some_and(|arrival| {
            self.sizing == Sizing::Grows && arrival.from.is_some() && !arrival.progress.is_settled()
        });
        let landing = self.landing.filter(|(room, _)| *room == constraints);
        let natural = match (resizing, landing) {
            (true, Some((_, natural))) => natural,
            (true, None) => self.landing_size(cx, constraints),
            (false, _) => cx.measure(content, constraints),
        };
        self.landing = Some((constraints, natural));
        self.laid_out = true;
        if let Some(arrival) = &mut self.arrival {
            arrival.laid_out = arrival.progress.value() as f32;
        }
        if let (true, Some(arrival)) = (resizing, &self.arrival) {
            if let Some(Departure { area, picture }) = &arrival.from {
                let progress = arrival.laid_out;
                // 整像素的：外框取整以后没变时不重画，里面的图也得一样大。
                let passing = Constraints::tight(
                    toward(area.width as f32, natural.width, progress).round(),
                    toward(area.height as f32, natural.height, progress).round(),
                );
                cx.in_passing(picture.clone(), |cx| cx.measure(content, passing));
            }
        }
        cx.place(content, 0.0, 0.0);
        cx.fade(content, self.arrival.as_ref().map_or(1.0, Arrival::opacity));
        // 外面按本来的大小排：飞的时候旁边的东西不跟着动。
        natural
    }

    fn morph(&self, bounds: Rect) -> Option<Morphing> {
        let shift = self.arrival.as_ref().and_then(|arrival| {
            let from = arrival.from.as_ref()?.area;
            let at = |from: i32, to: i32| {
                (toward(from as f32, to as f32, arrival.laid_out) - to as f32).round() as i32
            };
            Some((at(from.x, bounds.x), at(from.y, bounds.y)))
        });
        Some(Morphing {
            tag: self.tag?,
            origin: self.origin,
            age: self
                .arrival
                .as_ref()
                .map_or(f64::INFINITY, |arrival| arrival.age),
            pace: self
                .arrival
                .as_ref()
                .map_or(SpringParams::REARRANGE, |arrival| arrival.pace),
            homeward: self
                .arrival
                .as_ref()
                .is_some_and(|arrival| arrival.homeward && !arrival.progress.is_settled()),
            shift,
            sizing: self.sizing,
        })
    }

    fn recall(&mut self, from: Option<Departure>, pace: SpringParams) -> Change {
        self.recalled = Some((from, pace));
        Change::LAYOUT
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let Some(arrival) = &mut self.arrival else {
            return Animation::IDLE;
        };
        let flew = !arrival.progress.is_settled();
        arrival.progress.step(seconds);
        arrival.age += seconds;
        let flies = !arrival.progress.is_settled();
        let running = flies || arrival.age < UNHURRIED;
        if !running {
            self.arrival = None;
        }
        Animation {
            change: match (flew, flies) {
                (true, true) => Change::LAYOUT,
                // 路上排得粗：最后一帧已经是落下的大小，换成清楚的也要重画。
                (true, false) => Change::LAYOUT | Change::PAINT,
                (false, _) => Change::NONE,
            },
            running,
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic Morph);
