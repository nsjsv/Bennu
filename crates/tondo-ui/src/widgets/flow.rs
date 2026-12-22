//! 从左往右排、放不下折行（一排按钮、一堆标签），同一行里高矮不一的上下居中。子控件多了少了、换了顺序，留下的从画着的地方滑到新地方，新来的在
//! 该在的地方淡入，拿掉的空出来的地方由后面的滑过来补上（删一个后缀，后面的挪过来）。宽度、缩放变了直接到位，
//! 跟着窗口走的不飞。子控件要给 key 才跟着自己走；没 key 的按位置对上，不会乱动。

use tondo::{Spring, SpringParams};

use crate::element::Element;
use crate::tree::NodeId;
use crate::units::{Constraints, Extent, Frame, Length};
use crate::widget::{newer, Animation, Change, LayoutCx, Widget};

/// 从左往右排，一行放不下折到下一行。
pub struct Flow<S: 'static> {
    props: FlowProps,
    children: Vec<Element<S>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct FlowProps {
    gap: f32,
    line_gap: f32,
    frame: Frame,
}

/// 从左往右排，放不下折行：一排按钮、一堆标签。
pub fn wrap<S: 'static>(children: Vec<Element<S>>) -> Flow<S> {
    Flow {
        props: FlowProps {
            gap: 0.0,
            line_gap: 0.0,
            frame: Frame {
                width: crate::units::fill(),
                height: Length::Hug,
            },
        },
        children,
    }
}

impl<S: 'static> Flow<S> {
    /// 左右隔多远；行与行之间默认也隔这么远。
    pub fn gap(mut self, logical: f32) -> Self {
        self.props.gap = logical;
        self.props.line_gap = logical;
        self
    }

    pub fn line_gap(mut self, logical: f32) -> Self {
        self.props.line_gap = logical;
        self
    }
}

impl<S: 'static> From<Flow<S>> for Element<S> {
    fn from(flow: Flow<S>) -> Self {
        Element::with_children(
            FlowWidget {
                props: flow.props,
                places: Vec::new(),
                laid: None,
                painted: Vec::new(),
            },
            flow.children,
        )
    }
}

struct FlowWidget {
    props: FlowProps,
    /// 每个子控件画在哪、淡入了几成，按节点记（不按第几个）：换了顺序、拿掉了前面的，跟着自己走。
    places: Vec<Place>,
    /// 上次排版时多宽、什么缩放：变了的话直接到位。
    laid: Option<(f32, f32)>,
    painted: Vec<(i32, i32, u8)>,
}

struct Place {
    node: NodeId,
    x: Spring,
    y: Spring,
    shown: Spring,
}

impl<S: 'static> Widget<S> for FlowWidget {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: FlowWidget = newer(newer_widget);
        let change = Change::layout_if(&self.props, &incoming.props);
        self.props = incoming.props;
        change
    }

    fn frame(&self) -> Frame {
        self.props.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let (gap, line_gap) = (cx.px(self.props.gap), cx.px(self.props.line_gap));
        let room = constraints.max.width;
        let (mut x, mut y, mut line_height, mut widest) = (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
        let children = cx.children();
        let mut wanted = Vec::with_capacity(children.len());
        let mut line_start = 0;
        let center = |line: &mut [(f32, f32)], line_height: f32| {
            for (_, y) in line {
                // 先记着的是行顶减去自己半个高。
                *y = (*y + line_height / 2.0).round();
            }
        };
        for child in &children {
            let size = cx.measure(*child, Constraints::new(room, constraints.max.height));
            if x > 0.0 && x + size.width > room {
                center(&mut wanted[line_start..], line_height);
                line_start = wanted.len();
                x = 0.0;
                y += line_height + line_gap;
                line_height = 0.0;
            }
            wanted.push((x, y - size.height / 2.0));
            widest = widest.max(x + size.width);
            x += size.width + gap;
            line_height = line_height.max(size.height);
        }
        center(&mut wanted[line_start..], line_height);
        // 第一次排时都直接在；宽度、缩放变了直接到位，不飞。
        let first = self.laid.is_none();
        let relaid = self.laid != Some((room, cx.scale()));
        self.laid = Some((room, cx.scale()));
        self.places.retain(|place| children.contains(&place.node));
        for (child, (x, y)) in children.iter().zip(&wanted) {
            let (x, y) = (f64::from(*x), f64::from(*y));
            match self.places.iter_mut().find(|place| place.node == *child) {
                Some(place) if relaid => {
                    place.x.jump_to(x);
                    place.y.jump_to(y);
                }
                Some(place) => {
                    place.x.set_target(x);
                    place.y.set_target(y);
                }
                None => {
                    let mut shown = Spring::new(f64::from(u8::from(first)), SpringParams::FADE);
                    shown.set_target(1.0);
                    self.places.push(Place {
                        node: *child,
                        x: Spring::new(x, SpringParams::MOTION),
                        y: Spring::new(y, SpringParams::MOTION),
                        shown,
                    });
                }
            }
        }
        let mut moving = false;
        for place in &self.places {
            cx.place(place.node, place.x.value() as f32, place.y.value() as f32);
            cx.fade(place.node, place.shown.value().clamp(0.0, 1.0) as f32);
            moving |= !(place.x.is_settled() && place.y.is_settled() && place.shown.is_settled());
        }
        self.painted = self.look();
        // 滑过去、淡入是排版时才定下的，要说一声才有人推。
        if moving {
            cx.animate();
        }
        constraints.fit(
            self.props.frame,
            Extent::new(widest, y + line_height),
            cx.scale(),
        )
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let mut running = false;
        for place in &mut self.places {
            for spring in [&mut place.x, &mut place.y, &mut place.shown] {
                spring.step(seconds);
                running |= !spring.is_settled();
            }
        }
        let painted = self.look();
        let change = Change::layout_if(&self.painted, &painted);
        self.painted = painted;
        Animation {
            change,
            running,
            ..Animation::IDLE
        }
    }
}

impl FlowWidget {
    /// 看得出的样子：各子控件画在哪（整像素）、多浓（按 1/255）。
    fn look(&self) -> Vec<(i32, i32, u8)> {
        self.places
            .iter()
            .map(|place| {
                (
                    place.x.value().round() as i32,
                    place.y.value().round() as i32,
                    (place.shown.value().clamp(0.0, 1.0) * 255.0).round() as u8,
                )
            })
            .collect()
    }
}
