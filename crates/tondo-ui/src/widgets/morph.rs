//! 换了样子还是同一个东西：同一个标签的元素上一次排版画在别处、是别的大小，新的一出现就从那里一路走到、
//! 变到自己的位置和大小（列表↔网格时文件的图标从一行左边的小图标变成格子里的大图标，名字从图标右边挪到
//! 下面）。
//!
//! 只在装它的控件换样子时飞（[`LayoutCx::restyling`]，列表↔网格）：滚动、换排序、拖宽时跟着就变，上一次
//! 没画的（从看不见的地方来的）就地出现。大小一路变是按变到的大小重新排里面的内容（图标、字照样清楚），
//! 不是把画好的拉伸；位置由框架在定下范围时挪（[`Widget::morph`]）：自己排版时还不知道会被摆在哪。

use std::hash::Hash;

use tondo::{Rect, Spring, SpringParams};

use crate::element::{hash_key, Element, Key};
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{newer, Animation, Change, Children, LayoutCx, Widget};

pub struct Morph<S: 'static> {
    tag: Key,
    content: Option<Element<S>>,
    content_frame: Frame,
    flight: Option<Flight>,
}

/// 从 `from`（窗口里的物理像素）飞过来，走了几成。
struct Flight {
    from: Rect,
    progress: Spring,
}

/// `content` 换了样子还是同一个东西，`tag` 认它（整个窗口里不重复，比如条目的键加上是哪一块）。
pub fn morph<S: 'static>(tag: impl Hash, content: impl Into<Element<S>>) -> Morph<S> {
    Morph {
        tag: hash_key(&tag),
        content: Some(content.into()),
        content_frame: Frame::default(),
        flight: None,
    }
}

impl Flight {
    fn progress(&self) -> f32 {
        self.progress.value() as f32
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
        self.tag = incoming.tag;
        self.content = incoming.content;
        Change::NONE
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let content = self.content.take().expect("每份新描述都带着内容");
        self.content_frame = content.widget.frame();
        Children::New(vec![content])
    }

    fn frame(&self) -> Frame {
        self.content_frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let natural = cx.measure(content, constraints);
        if let Some(from) = cx.morphed_from(self.tag) {
            let mut progress = Spring::new(0.0, SpringParams::REARRANGE);
            progress.set_target(1.0);
            cx.animate();
            self.flight = Some(Flight { from, progress });
        }
        if let Some(flight) = &self.flight {
            let progress = flight.progress();
            cx.measure(
                content,
                Constraints::tight(
                    toward(flight.from.width as f32, natural.width, progress),
                    toward(flight.from.height as f32, natural.height, progress),
                ),
            );
        }
        cx.place(content, 0.0, 0.0);
        // 外面按本来的大小排：飞的时候旁边的东西不跟着动。
        natural
    }

    fn morph(&self, bounds: Rect) -> Option<(Key, (i32, i32))> {
        let shift = self.flight.as_ref().map_or((0, 0), |flight| {
            let progress = flight.progress();
            let at = |from: i32, to: i32| {
                (toward(from as f32, to as f32, progress) - to as f32).round() as i32
            };
            (at(flight.from.x, bounds.x), at(flight.from.y, bounds.y))
        });
        Some((self.tag, shift))
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let Some(flight) = &mut self.flight else {
            return Animation::IDLE;
        };
        flight.progress.step(seconds);
        let running = !flight.progress.is_settled();
        if !running {
            self.flight = None;
        }
        Animation {
            change: Change::LAYOUT,
            running,
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic Morph);
