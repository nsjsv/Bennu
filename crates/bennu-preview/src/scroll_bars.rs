//! 自己算滚到哪的查看器（文本、分页文档）摆滚动条：竖着、横着的一个摆法。

use std::cell::Cell;
use std::rc::Rc;

use tondo::{Axis, Rect};
use tondo_ui::{scroll_bar, Constraints, LayoutCx, NodeId};

/// 滚动条拖到了哪（0 到 1）：滚动条记下来，查看器排版时取走、照着滚。
pub(crate) type DraggedTo = Rc<Cell<Option<f64>>>;

/// `bar` 摆在 `area`（物理像素，相对查看器左上角）。`reach` 是滚到了哪、看得见几成（都是 0 到 1；看得见的是全部时
/// 没有滑块）。
pub(crate) fn place_scroll_bar<H: 'static>(
    cx: &mut LayoutCx<'_, H>,
    bar: NodeId,
    axis: Axis,
    reach: (f64, f64),
    dragged: &DraggedTo,
    area: Rect,
) {
    let dragged = Rc::clone(dragged);
    let element =
        scroll_bar(axis, reach.0, reach.1).on_drag(move |_host: &mut H, at| dragged.set(Some(at)));
    let bar = cx.update_child(bar, element.into());
    cx.measure(
        bar,
        Constraints::tight(area.width as f32, area.height as f32),
    );
    cx.place(bar, area.x as f32, area.y as f32);
}
