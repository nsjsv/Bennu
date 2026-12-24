//! 从一排里拉出去的那个（[`super::reorder_row`]，标签条的标签）：离开原来的地方，缩成一张小卡片跟着指针走；拉回来、松手
//! 的地方不收它，就飞回自己的位置；收下了就地淡掉。
//!
//! 画在哪只有一条算法：自己的位置和指针底下之间，走出去几成（[`Flight::out`]）就在几成处。两头这期间都可以在动（指针在
//! 挪、那一排在滑），走完了正好叠上，不跳。

use tondo::{Rect, Spring, SpringParams};

use super::press::quantize;
use super::reorder::LiftCard;
use crate::element::{Element, Key};
use crate::theme::Corner;
use crate::units::{Constraints, Extent};
use crate::widget::{newer, Change, Children, Layer, LayoutCx, Widget};

/// 拉出去以后最宽多宽（逻辑像素）：一排里只有两个时一个占半个窗口，那么大一块跟着走看不见底下。
const CARRIED_WIDTH: f32 = 220.0;

/// 停着的地方松手会怎样。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Landing {
    /// 收下它。
    Taken,
    /// 没地方收：它回到这一排。
    Refused,
}

/// 它正往哪去。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Heading {
    /// 拉在外面，跟着指针。
    Out,
    /// 回自己的位置。
    Home,
    /// 松手有地方收它，在那里淡掉。
    Taken,
}

pub(super) struct Flight {
    pub(super) key: Key,
    heading: Heading,
    /// 指针在哪（物理像素，从这一排的左上角算）。
    pointer: (f32, f32),
    /// 指针压着它横着的几成处；竖着总在正中。
    grip: f32,
    /// 上次问应用时，松手会怎样。
    landing: Landing,
    /// 自己的位置（物理像素，从这一排的左上角算）；那一排里已经没有它时是最后那一次的。
    home: Rect,
    /// 0 在自己的位置上，1 在指针底下。
    out: Spring,
    /// 还看得见几成。
    seen: Spring,
}

/// 画出来的样子：变了才重排。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct FlightLook {
    /// 从这一排的左上角算，物理像素。
    place: Rect,
    /// 底下的卡片浮起来几成、还看得见几成（[`quantize`]）。
    lift: i32,
    seen: i32,
}

impl Flight {
    /// `key` 从 `home` 刚拉出去，指针在 `pointer`。
    pub(super) fn new(key: Key, home: Rect, pointer: (f32, f32)) -> Self {
        let from_left = pointer.0 - home.x as f32;
        Self {
            key,
            heading: Heading::Out,
            pointer,
            // 拖到这一排的头上时它停在头上，指针可以已经到了它外面。
            grip: (from_left / home.width as f32).clamp(0.0, 1.0),
            landing: Landing::Refused,
            home,
            out: Spring::new(0.0, SpringParams::REARRANGE),
            seen: Spring::new(1.0, SpringParams::FADE_OUT),
        }
    }

    pub(super) fn is_out(&self) -> bool {
        self.heading == Heading::Out
    }

    pub(super) fn point_at(&mut self, pointer: (f32, f32)) {
        self.pointer = pointer;
    }

    /// 拉在外面，指针这一处松手会怎样。
    pub(super) fn pull(&mut self, landing: Landing) {
        self.heading = Heading::Out;
        self.landing = landing;
        self.out.set_target(1.0);
    }

    pub(super) fn go_home(&mut self) {
        self.heading = Heading::Home;
        self.out.set_target(0.0);
    }

    /// 在外面松了手。
    pub(super) fn let_go(&mut self) {
        match self.landing {
            Landing::Refused => self.go_home(),
            Landing::Taken => self.vanish(),
        }
    }

    /// 这一排里没有它了，或者被别处收下了：就地淡掉。
    pub(super) fn vanish(&mut self) {
        self.heading = Heading::Taken;
        self.seen.set_target(0.0);
    }

    /// 它自己的位置现在在 `home`。被收下的不再跟着：原位正收拢，跟着它就也缩成一条。
    pub(super) fn settle_at(&mut self, home: Rect) {
        match self.heading {
            Heading::Out | Heading::Home => self.home = home,
            Heading::Taken => {}
        }
    }

    /// 推一帧。返回这之前在不在动。
    pub(super) fn step(&mut self, seconds: f64) -> bool {
        let moving = self.is_moving();
        self.out.step(seconds);
        self.seen.step(seconds);
        moving
    }

    /// 回到了自己的位置，或者淡没了：不用再画它。
    pub(super) fn is_over(&self) -> bool {
        match self.heading {
            Heading::Out => false,
            Heading::Home => self.out.is_settled(),
            Heading::Taken => self.seen.is_settled(),
        }
    }

    /// 还在变，要一帧一帧推。
    pub(super) fn is_moving(&self) -> bool {
        !(self.out.is_settled() && self.seen.is_settled())
    }

    /// 它原来那个位置上露着几成：在外面时空着；被收走了、这一排却还留着它（换到同一个窗格的另一边）时淡进来。
    pub(super) fn left_behind(&self) -> f32 {
        1.0 - self.seen.value().clamp(0.0, 1.0) as f32
    }

    /// 画成什么样。它自己那个位置上的卡片浮起来了 `lift` 几成：回到那里时和它接上。
    pub(super) fn look(&self, lift: f32, scale: f32) -> FlightLook {
        let home = self.home;
        let out = self.out.value() as f32;
        let between = |home: f32, away: f32| home + (away - home) * out;
        let (width, height) = (home.width as f32, home.height as f32);
        let carried = width.min(CARRIED_WIDTH * scale);
        let (x, y) = self.pointer;
        FlightLook {
            place: Rect::new(
                between(home.x as f32, x - self.grip * carried).round() as i32,
                between(home.y as f32, y - height / 2.0).round() as i32,
                between(width, carried).round() as i32,
                home.height,
            ),
            lift: quantize(f64::from(out.clamp(0.0, 1.0).max(lift))),
            seen: quantize(self.seen.value().clamp(0.0, 1.0)),
        }
    }
}

/// 飞着的那一个：底下一张浮起来的卡片，上面是它本来的样子。浮在窗口所有东西上面，不被那一排裁掉。
pub(crate) struct PulledTab<S: 'static> {
    /// 那一排里已经没有它时不再有新描述，留着树上原来的。
    pub(super) content: Option<Element<S>>,
    pub(super) look: FlightLook,
}

impl<S: 'static> Widget<S> for PulledTab<S> {
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: PulledTab<S> = newer(newer_widget);
        let change = Change::layout_if(&self.look, &incoming.look);
        self.look = incoming.look;
        self.content = incoming.content;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        match self.content.take() {
            Some(content) => {
                let card = LiftCard {
                    corner: Corner::Control,
                };
                Children::New(vec![Element::new(card), content])
            }
            None => Children::Keep,
        }
    }

    fn layer(&self) -> Option<Layer> {
        Some(Layer::Carried {
            left: self.look.place.x,
            top: self.look.place.y,
        })
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, _constraints: Constraints) -> Extent {
        let [card, content] = cx.children()[..] else {
            unreachable!("卡片和内容一直在");
        };
        let place = self.look.place;
        let size = Extent::new(place.width as f32, place.height as f32);
        for child in [card, content] {
            cx.measure(child, Constraints::tight(size.width, size.height));
            cx.place(child, 0.0, 0.0);
            cx.inert(child, true);
        }
        let seen = self.look.seen as f32 / 4096.0;
        cx.fade(card, seen * self.look.lift as f32 / 4096.0);
        cx.fade(content, seen);
        size
    }
}
