//! 一排放不下时一起缩的（路径栏的一段段）：先按各自要的宽排；放不下时能缩的那几个按各自能缩的多少同比例缩，
//! 缩到各自的下限为止（名字从中间省掉）；缩到底还放不下就照下限排，报出比给的宽的宽度，外面的
//! [`crate::scroll_across`] 横着滚。不能缩的（分隔的箭头、图标）照原样。各项上下居中。

use crate::element::Element;
use crate::units::{Constraints, Extent, Frame, Length};
use crate::widget::{newer, Change, Children, LayoutCx, Widget};

pub struct Squeeze<S: 'static> {
    /// 新描述带来的各项，交给树以后就空了。
    children: Option<Vec<Element<S>>>,
    /// 各项最窄缩到多宽（逻辑像素）；`None` 不缩。和各项一样多。
    floors: Vec<Option<f32>>,
    /// 项和项之间空多宽（逻辑像素）。
    gap: f32,
}

/// `children` 排成一排，各自最窄缩到 `floors` 里那个宽（`None` 不缩，和 `children` 一样多）。
pub fn squeeze<S: 'static>(children: Vec<Element<S>>, floors: Vec<Option<f32>>) -> Squeeze<S> {
    assert_eq!(children.len(), floors.len(), "每一项都要说缩不缩");
    Squeeze {
        children: Some(children),
        floors,
        gap: 0.0,
    }
}

impl<S: 'static> Squeeze<S> {
    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }
}

/// 各项排多宽：放得下按要的；放不下时能缩的按能缩的多少同比例缩，缩到底为止。
pub(crate) fn allocate(wanted: &[f32], least: &[f32], room: f32) -> Vec<f32> {
    let total: f32 = wanted.iter().sum();
    let give: f32 = wanted.iter().zip(least).map(|(want, low)| want - low).sum();
    let over = total - room;
    if over <= 0.0 {
        return wanted.to_vec();
    }
    if over >= give {
        return least.to_vec();
    }
    let fraction = over / give;
    wanted
        .iter()
        .zip(least)
        .map(|(want, low)| want - (want - low) * fraction)
        .collect()
}

impl<S: 'static> Widget<S> for Squeeze<S> {
    /// 只摆各项，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Squeeze<S> = newer(newer_widget);
        let change = Change::layout_if(&self.floors, &incoming.floors)
            | Change::layout_if(&self.gap, &incoming.gap);
        self.children = incoming.children;
        self.floors = incoming.floors;
        self.gap = incoming.gap;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        Children::New(self.children.take().expect("每份新描述都带着各项"))
    }

    fn frame(&self) -> Frame {
        Frame {
            width: Length::Hug,
            height: Length::Hug,
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let scale = cx.scale();
        let own = constraints.max;
        let children = cx.children();
        let natural: Vec<Extent> = children
            .iter()
            .map(|child| cx.measure(*child, Constraints::new(f32::INFINITY, own.height)))
            .collect();
        let wanted: Vec<f32> = natural.iter().map(|size| size.width.ceil()).collect();
        let least: Vec<f32> = wanted
            .iter()
            .zip(&self.floors)
            .map(|(want, floor)| match floor {
                Some(floor) => want.min((floor * scale).round()),
                None => *want,
            })
            .collect();
        let gap = (self.gap * scale).round();
        let gaps = gap * children.len().saturating_sub(1) as f32;
        let widths = allocate(&wanted, &least, (own.width - gaps).max(0.0));
        let height = natural.iter().map(|size| size.height).fold(0.0, f32::max);
        let mut x = 0.0;
        for (child, width) in children.iter().zip(&widths) {
            let width = width.round();
            let size = cx.measure(
                *child,
                Constraints {
                    min: Extent::new(width, 0.0),
                    max: Extent::new(width, height),
                },
            );
            cx.place(*child, x, ((height - size.height) / 2.0).round());
            x += width + gap;
        }
        Extent::new((x - gap).max(0.0), height)
    }
}

crate::into_element!(generic Squeeze);
