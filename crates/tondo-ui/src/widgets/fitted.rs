//! 按一个长宽比放进给的地方：等比缩到刚好放得下（小的也放大），在剩下的地方正中。和 SwiftUI 的
//! `aspectRatio(contentMode: .fit)` 一样。预览里的图片、视频画面、文档页都这样摆，透明图底下的棋盘格
//! 和图片叠在同一块里，大小一样。

use crate::element::Element;
use crate::units::{Constraints, Extent};
use crate::widget::{newer, Change, Children, LayoutCx, Widget};

/// `content` 按 `width : height` 的比例放进给的地方，正中。比例的两项有一项是 0 时铺满。
pub fn fitted<S: 'static>(content: impl Into<Element<S>>, width: f32, height: f32) -> Fitted<S> {
    Fitted {
        content: Some(content.into()),
        ratio: (width, height),
    }
}

pub struct Fitted<S: 'static> {
    content: Option<Element<S>>,
    ratio: (f32, f32),
}

/// 等比放进 `room`：先按宽，高放不下再按高；一个方向不限（在滚动区里）就按另一个方向。按整物理像素，
/// 边上不糊。
fn contained(room: Extent, (width, height): (f32, f32)) -> Extent {
    if width <= 0.0 || height <= 0.0 {
        return room;
    }
    let aspect = width / height;
    let room = match (room.width.is_finite(), room.height.is_finite()) {
        (true, true) => room,
        (true, false) => Extent::new(room.width, room.width / aspect),
        (false, true) => Extent::new(room.height * aspect, room.height),
        (false, false) => Extent::new(width, height),
    };
    let (mut fit_width, mut fit_height) = (room.width, room.width / aspect);
    if fit_height > room.height {
        fit_height = room.height;
        fit_width = fit_height * aspect;
    }
    Extent::new(
        fit_width.round().clamp(1.0_f32.min(room.width), room.width),
        fit_height
            .round()
            .clamp(1.0_f32.min(room.height), room.height),
    )
}

fn finite_or(limit: f32, size: f32) -> f32 {
    if limit.is_finite() {
        limit
    } else {
        size
    }
}

impl<S: 'static> Widget<S> for Fitted<S> {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Fitted<S> = newer(newer_widget);
        let change = Change::layout_if(&self.ratio, &incoming.ratio);
        self.content = incoming.content;
        self.ratio = incoming.ratio;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        match self.content.take() {
            Some(content) => Children::New(vec![content]),
            None => Children::Keep,
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let Some(&content) = cx.children().first() else {
            return constraints.min;
        };
        let size = contained(constraints.max, self.ratio);
        // 有边的方向占满给的地方（在里面正中），不限的方向就是这块的大小。
        let room = Extent::new(
            finite_or(constraints.max.width, size.width).max(constraints.min.width),
            finite_or(constraints.max.height, size.height).max(constraints.min.height),
        );
        cx.measure(content, Constraints::tight(size.width, size.height));
        cx.place(
            content,
            ((room.width - size.width) / 2.0).round(),
            ((room.height - size.height) / 2.0).round(),
        );
        room
    }
}

crate::into_element!(generic Fitted);
