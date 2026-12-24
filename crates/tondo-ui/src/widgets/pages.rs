//! 一层层进去的页（设置里的「日志」「编辑动作」）：进去时新页从右边滑进来盖住旧页，旧页往左退四分之一、渐渐压暗；
//! 退出来反过来，上面那页往右滑走，底下那页从左边回来、亮回来。同一层换页直接换；要淡过去的，
//! 外面自己包一层 [`super::swap`]。
//!
//! 底下那页是压暗（中间垫一层渐深的暗色），不是淡出：淡出要把整页先画到一块单独的图层再合上去，整页滑的每一帧
//! 都多一倍的活（2560×1440 一帧 1.9 → 0.9 毫秒，2026-12-15 量）。
//!
//! 换走的那页应用已经不再描述了，这里留着原来那棵子树照原样滑走，期间点不到、Tab 不到（[`LayoutCx::inert`]），
//! 走完从树里拿掉。滑到一半又回去（刚进去就按返回）：两页对调，从现在画的地方往回走。
//!
//! 高度跟着内容的（对话框里的几页），两页不一样高时，自己的高从旧页的渐渐变成新页的，和滑一起走完；
//! 每页照自己的高排，多出来的裁掉。
//!
//! 新描述留到排版时才对上旧的（`children` 返回 [`Children::Keep`]）：页的 key 变了要留着旧的、另建新的，只有排版
//! 时能这样给子控件（[`LayoutCx::set_children`]）；key 没变就照常更新那一页（[`LayoutCx::update_child`]）。

use tondo::{Spring, SpringParams};

use tondo::Painter;

use crate::element::{Element, Key};
use crate::tree::NodeId;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{
    newer, Animation, Change, Children, LayoutCx, Overflow, PaintCx, Slot, Widget,
};

/// 底下那页退多远（自己宽度的几成）。
const PARALLAX: f32 = 0.25;
/// 底下那页最暗压到对话框背后那层暗色的几成。
const DIM: f32 = 0.5;

pub struct Pages<S: 'static> {
    depth: usize,
    /// 新描述带来的那一页，排版时对上。
    incoming: Option<Element<S>>,
    frame: Frame,
    /// 现在这一页：节点、key、第几层。
    current: Option<(NodeId, Option<Key>, usize)>,
    /// 正在滑走的那页和它的 key。
    leaving: Option<(NodeId, Option<Key>)>,
    /// 滑的时候垫在两页中间、压暗底下那页的一层。
    veil: Option<NodeId>,
    /// 是进去（新页从右边盖上来）还是退出来（旧页往右滑走）。
    deeper: bool,
    /// 0 → 1：换页走了几成。
    slide: Spring,
    /// 排的、画的都照它：弹簧挪了不到一个像素、一档浓淡时不重排。
    painted: (i32, u8),
    width: f32,
}

/// 第 `depth` 层的页 `page`（带 key：换了 key 就是换了一页）。
pub fn pages<S: 'static>(depth: usize, page: Element<S>) -> Pages<S> {
    Pages {
        depth,
        frame: page.widget.frame(),
        incoming: Some(page),
        current: None,
        leaving: None,
        veil: None,
        deeper: true,
        slide: Spring::new(1.0, SpringParams::REARRANGE),
        painted: (0, 255),
        width: 0.0,
    }
}

impl<S: 'static> Pages<S> {
    fn look(&self) -> (i32, u8) {
        let progress = self.slide.value().clamp(0.0, 1.0) as f32;
        (
            (self.width * progress).round() as i32,
            (progress * 255.0).round() as u8,
        )
    }

    /// 对上新描述的那一页：同一页照常更新；换了一页时，层数变了就滑过去，没变就直接换。
    fn adopt(&mut self, cx: &mut LayoutCx<'_, S>, page: Element<S>) {
        let key = page.key;
        let Some((current, current_key, current_depth)) = self.current else {
            cx.set_children(vec![Slot::New(page)]);
            self.current = Some((cx.children()[0], key, self.depth));
            return;
        };
        if key == current_key {
            let id = cx.update_child(current, page);
            self.current = Some((id, key, current_depth));
            return;
        }
        // 滑到一半又回到正在走的那页：两页对调，从现在画的地方往回走。
        if let Some((leaving, leaving_key)) = self.leaving.filter(|(_, leaving)| *leaving == key) {
            let id = cx.update_child(leaving, page);
            cx.inert(id, false);
            self.leaving = Some((current, current_key));
            self.deeper = !self.deeper;
            let id = self.stack(cx, Slot::Keep(id));
            self.current = Some((id, leaving_key, self.depth));
            let done = self.slide.value();
            self.slide = Spring::new(1.0 - done, SpringParams::REARRANGE);
            self.slide.set_target(1.0);
            cx.animate();
            return;
        }
        if self.depth == current_depth {
            cx.set_children(vec![Slot::New(page)]);
            self.current = Some((cx.children()[0], key, self.depth));
            self.leaving = None;
            self.veil = None;
            self.slide = Spring::new(1.0, SpringParams::REARRANGE);
            return;
        }
        // 换到另一层的页：原来那页留着滑走（之前还在走的那页直接拿掉）。
        self.deeper = self.depth > current_depth;
        self.leaving = Some((current, current_key));
        let fresh = self.stack(cx, Slot::New(page));
        self.current = Some((fresh, key, self.depth));
        self.slide = Spring::new(0.0, SpringParams::REARRANGE);
        self.slide.set_target(1.0);
        cx.animate();
    }

    /// 摆成三层：底下的页、压暗它的那层、上面的页（进去时上面是新页，退出来时是正在走的那页）。返回现在这一页
    /// （`current`）的节点。
    fn stack(&mut self, cx: &mut LayoutCx<'_, S>, current: Slot<S>) -> NodeId {
        let (leaving, _) = self.leaving.expect("滑的时候有正在走的那页");
        let veil = match self.veil {
            Some(veil) => Slot::Keep(veil),
            None => Slot::New(Element::new(Veil { shade: 0 })),
        };
        let (slots, at) = match self.deeper {
            true => (vec![Slot::Keep(leaving), veil, current], 2),
            false => (vec![current, veil, Slot::Keep(leaving)], 0),
        };
        cx.set_children(slots);
        let children = cx.children();
        self.veil = Some(children[1]);
        children[at]
    }

    /// 新描述还是现在这一页、也没有正在走的：照常就地更新就行。
    fn in_place(&self) -> bool {
        let key = self.incoming.as_ref().map(|page| page.key);
        self.leaving.is_none()
            && self
                .current
                .is_some_and(|(_, current, _)| key == Some(current))
    }
}

impl<S: 'static> Widget<S> for Pages<S> {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Pages<S> = newer(newer_widget);
        let change = Change::layout_if(&self.frame, &incoming.frame);
        self.depth = incoming.depth;
        self.frame = incoming.frame;
        self.incoming = incoming.incoming;
        match self.in_place() {
            true => change,
            // 换了页、正在滑：留到排版时对上。
            false => change | Change::LAYOUT,
        }
    }

    /// 平常（同一页、没在滑）照常就地更新，不为对上新描述多排一次版。
    fn children(&mut self, _app: &S) -> Children<S> {
        match self.in_place() {
            true => Children::New(self.incoming.take().into_iter().collect()),
            false => Children::Keep,
        }
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    /// 停着时不裁：贴着边的控件的焦点圈画在这外面。
    fn overflow(&self) -> Overflow {
        match self.leaving {
            Some(_) => Overflow::Clip,
            None => Overflow::Visible,
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        // 就地更新时同一个 key 换了种控件会是个新节点：以树上那一个为准。
        if let (None, Some(current), [child]) =
            (self.leaving, &mut self.current, &cx.children()[..])
        {
            current.0 = *child;
        }
        if let Some(page) = self.incoming.take() {
            self.adopt(cx, page);
        }
        if let Some((leaving, _)) = self.leaving.filter(|_| self.slide.is_settled()) {
            let current = self.current.map(|(id, ..)| id);
            cx.set_children(current.map(Slot::Keep).into_iter().collect());
            debug_assert!(!cx.children().contains(&leaving));
            self.leaving = None;
            self.veil = None;
        }
        let Some((current, ..)) = self.current else {
            return constraints.min;
        };
        let size = cx.measure(current, constraints);
        let size = constraints.fit(self.frame, size, cx.scale());
        self.width = size.width;
        self.painted = self.look();
        let (moved, shown) = self.painted;
        let parallax = |moved: i32| (moved as f32 * PARALLAX).round();
        let (Some((leaving, _)), Some(veil)) = (self.leaving, self.veil) else {
            cx.place(current, 0.0, 0.0);
            return size;
        };
        let leaving_size = cx.measure(leaving, constraints);
        let leaving_height = constraints.fit(self.frame, leaving_size, cx.scale()).height;
        let progress = moved as f32 / self.width.max(1.0);
        let size = Extent {
            height: (leaving_height + (size.height - leaving_height) * progress).round(),
            ..size
        };
        cx.inert(leaving, true);
        let shade = match self.deeper {
            // 新页从右边盖上来，旧页往左退、压暗。
            true => {
                cx.place(current, (self.width - moved as f32).round(), 0.0);
                cx.place(leaving, -parallax(moved), 0.0);
                shown
            }
            // 上面那页往右滑走，底下那页从左边回来、亮回来。
            false => {
                cx.place(leaving, moved as f32, 0.0);
                cx.place(current, -parallax(size.width.round() as i32 - moved), 0.0);
                255 - shown
            }
        };
        let veil = cx.update_child(veil, Element::new(Veil { shade }));
        cx.measure(veil, Constraints::tight(size.width, size.height));
        cx.place(veil, 0.0, 0.0);
        size
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let was_running = !self.slide.is_settled();
        self.slide.step(seconds);
        let running = !self.slide.is_settled();
        // 停下的那一帧一定重排一次：走完的那页在排版里拿掉。
        let change = match was_running && !running {
            true => Change::LAYOUT,
            false => Change::layout_if(&self.painted, &self.look()),
        };
        Animation {
            change,
            running,
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic Pages);

/// 垫在两页中间、压暗底下那页的一层：对话框背后那层暗色的几成（按 1/255）。
struct Veil {
    shade: u8,
}

impl<S: 'static> Widget<S> for Veil {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Veil = newer(newer_widget);
        let change = Change::paint_if(&self.shade, &incoming.shade);
        self.shade = incoming.shade;
        change
    }

    fn layout(&mut self, _cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        constraints.min
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        if self.shade == 0 {
            return;
        }
        let scrim = cx.theme.palette.scrim;
        let alpha = scrim.a * DIM * f32::from(self.shade) / 255.0;
        painter.fill_rect(cx.bounds, scrim.with_alpha(alpha));
    }
}
