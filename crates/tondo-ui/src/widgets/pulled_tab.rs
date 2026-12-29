//! 从一排、一列里拉出去的那个（[`super::reorder_row`] 的标签、[`super::reorder`] 的一行）：离开原来的地方，缩成一张小卡片
//! 跟着指针走；拉回来、松手的地方不收它，就飞回自己的位置；收下了就地淡掉。
//!
//! 画在哪只有一条算法：自己的位置和指针底下之间，走出去几成（[`Flight::out`]）就在几成处。两头这期间都可以在动（指针在
//! 挪、那一排在滑），走完了正好叠上，不跳。

use std::rc::Rc;

use tondo::{Rect, Spring, SpringParams};

use super::press::quantize;
use super::reorder::LiftCard;
use crate::element::{Element, Key};
use crate::theme::Corner;
use crate::units::{Constraints, Extent};
use crate::widget::{newer, Change, Children, EventCx, Layer, LayoutCx, Widget};

/// 离这一排、这一列的边这么远（逻辑像素）算拉了出去：排顺序的时候手歪一点不算。
pub(super) const PULL_DISTANCE: f64 = 16.0;

/// 按住的那个拉到了这一排外面。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pull {
    /// 指针在窗口的哪（逻辑像素）。
    At(f32, f32),
    /// 又拉回这一排：接着排顺序。
    Back,
    /// 在外面松了手；顺序没变。
    Dropped,
}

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

struct Flight {
    key: Key,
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
struct FlightLook {
    /// 从这一排的左上角算，物理像素。
    place: Rect,
    /// 底下的卡片浮起来几成、还看得见几成（[`quantize`]）。
    lift: i32,
    seen: i32,
}

impl Flight {
    /// `key` 从 `home` 刚拉出去，指针在 `pointer`。
    fn new(key: Key, home: Rect, pointer: (f32, f32)) -> Self {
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

    fn is_out(&self) -> bool {
        self.heading == Heading::Out
    }

    fn point_at(&mut self, pointer: (f32, f32)) {
        self.pointer = pointer;
    }

    /// 拉在外面，指针这一处松手会怎样。
    fn pull(&mut self, landing: Landing) {
        self.heading = Heading::Out;
        self.landing = landing;
        self.out.set_target(1.0);
    }

    fn go_home(&mut self) {
        self.heading = Heading::Home;
        self.out.set_target(0.0);
    }

    /// 在外面松了手。
    fn let_go(&mut self) {
        match self.landing {
            Landing::Refused => self.go_home(),
            Landing::Taken => self.vanish(),
        }
    }

    /// 这一排里没有它了，或者被别处收下了：就地淡掉。
    fn vanish(&mut self) {
        self.heading = Heading::Taken;
        self.seen.set_target(0.0);
    }

    /// 它自己的位置现在在 `home`。被收下的不再跟着：原位正收拢，跟着它就也缩成一条。
    fn settle_at(&mut self, home: Rect) {
        match self.heading {
            Heading::Out | Heading::Home => self.home = home,
            Heading::Taken => {}
        }
    }

    /// 推一帧。返回这之前在不在动。
    fn step(&mut self, seconds: f64) -> bool {
        let moving = self.is_moving();
        self.out.step(seconds);
        self.seen.step(seconds);
        moving
    }

    /// 回到了自己的位置，或者淡没了：不用再画它。
    fn is_over(&self) -> bool {
        match self.heading {
            Heading::Out => false,
            Heading::Home => self.out.is_settled(),
            Heading::Taken => self.seen.is_settled(),
        }
    }

    /// 还在变，要一帧一帧推。
    fn is_moving(&self) -> bool {
        !(self.out.is_settled() && self.seen.is_settled())
    }

    /// 它原来那个位置上露着几成：在外面时空着；被收走了、这一排却还留着它（换到同一个窗格的另一边）时淡进来。
    fn left_behind(&self) -> f32 {
        1.0 - self.seen.value().clamp(0.0, 1.0) as f32
    }

    /// 画成什么样。它自己那个位置上的卡片浮起来了 `lift` 几成：回到那里时和它接上。
    fn look(&self, lift: f32, scale: f32) -> FlightLook {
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

type PulledLook<S> = Rc<dyn Fn(&S, usize) -> Element<S>>;
type PullAction<S> = Rc<dyn Fn(&mut S, usize, Pull) -> Landing>;

/// 一排、一列里能往外拉的那一套：应用给的样子和动作，和正飞着的那个。
pub(super) struct Pulling<S: 'static> {
    actions: Option<(PulledLook<S>, PullAction<S>)>,
    /// 拉在外面、正飞回来、被别处收下正淡掉的那个；上次排版画成什么样。
    flight: Option<Flight>,
    flown: Option<FlightLook>,
}

impl<S: 'static> Pulling<S> {
    /// 拉不出去的。
    pub(super) fn never() -> Self {
        Self {
            actions: None,
            flight: None,
            flown: None,
        }
    }

    pub(super) fn by(
        look: impl Fn(&S, usize) -> Element<S> + 'static,
        action: impl Fn(&mut S, usize, Pull) -> Landing + 'static,
    ) -> Self {
        Self {
            actions: Some((Rc::new(look), Rc::new(action))),
            ..Self::never()
        }
    }

    pub(super) fn is_possible(&self) -> bool {
        self.actions.is_some()
    }

    /// 换上新描述的 `incoming`；`still_there` 说飞着的那个还在不在，不在了就地淡掉。
    pub(super) fn renew(&mut self, incoming: Self, still_there: impl Fn(Key) -> bool) {
        self.actions = incoming.actions;
        if let Some(flight) = &mut self.flight {
            if !still_there(flight.key) {
                flight.vanish();
            }
        }
    }

    /// 按着第 `index` 个（`key`）的指针挪到了 `(x, y)`，`outside` 是出没出去：出去了、在外面挪、回来了，告诉应用。`home` 是
    /// 它自己的位置（物理像素，从控件的左上角算）。返回是不是在外面。
    pub(super) fn follow(
        &mut self,
        (index, key): (usize, Key),
        home: impl FnOnce() -> Rect,
        (x, y): (f64, f64),
        outside: bool,
        cx: &mut EventCx<'_, S>,
    ) -> bool {
        let Some((_, action)) = self.actions.clone() else {
            return false;
        };
        let (bounds, scale) = (cx.bounds(), f64::from(cx.scale()));
        let pointer = (
            (x - f64::from(bounds.x)) as f32,
            (y - f64::from(bounds.y)) as f32,
        );
        // 上一个还在往回飞时又拉出另一个：跟着指针的是这一个。
        let flight = self.flight.take().filter(|flight| flight.key == key);
        if !outside {
            self.flight = flight.map(|mut flight| {
                flight.point_at(pointer);
                if flight.is_out() {
                    flight.go_home();
                    cx.update(|app| action(app, index, Pull::Back));
                }
                flight
            });
            return false;
        }
        let at = Pull::At((x / scale) as f32, (y / scale) as f32);
        let landing = cx.update(|app| action(app, index, at));
        let mut flight = flight.unwrap_or_else(|| Flight::new(key, home(), pointer));
        flight.point_at(pointer);
        flight.pull(landing);
        self.flight = Some(flight);
        true
    }

    /// 松开了按着的第 `index` 个：在外面的话告诉应用，返回真。
    pub(super) fn let_go(&mut self, index: Option<usize>, cx: &mut EventCx<'_, S>) -> bool {
        let Some(flight) = self.flight.as_mut().filter(|flight| flight.is_out()) else {
            return false;
        };
        flight.let_go();
        let index = index.expect("拉在外面的还按着");
        let (_, action) = self.actions.clone().expect("有动作才拉得出去");
        cx.update(|app| action(app, index, Pull::Dropped));
        true
    }

    /// 不拖了：第 `index` 个还在外面就飞回来，告诉应用它回来了。
    pub(super) fn take_back(&mut self, index: Option<usize>, cx: &mut EventCx<'_, S>) {
        let flight = self.flight.as_mut().filter(|flight| flight.is_out());
        if let Some((flight, index)) = flight.zip(index) {
            flight.go_home();
            let (_, action) = self.actions.clone().expect("有动作才拉得出去");
            cx.update(|app| action(app, index, Pull::Back));
        }
    }

    /// 飞着的那个到了没有：到了就不再画它。被收走的等它在这一排里的位置也收拢了（`closing` 说还在不在收）：早拿掉，
    /// 正收着的那一格又露出来。
    pub(super) fn land(&mut self, closing: impl Fn(Key) -> bool) {
        self.flight = self
            .flight
            .take()
            .filter(|flight| !flight.is_over() || closing(flight.key));
    }

    /// `key` 这次排在 `place`；`leaving` 是应用不要它了，正收着。返回它在自己的位置上露着几成。
    pub(super) fn seated(&mut self, key: Key, place: Rect, leaving: bool) -> f32 {
        let Some(flight) = self.flight.as_mut().filter(|flight| flight.key == key) else {
            return 1.0;
        };
        flight.settle_at(place);
        match leaving {
            true => 0.0,
            false => flight.left_behind(),
        }
    }

    pub(super) fn is_flying(&self) -> bool {
        self.flight.is_some()
    }

    /// 上次排版飞着的那个；`index_of` 说它现在是第几个，这一排里已经没有它的，留着树上原来的样子。
    pub(super) fn described(
        &self,
        app: &S,
        index_of: impl Fn(Key) -> Option<usize>,
    ) -> Option<Element<S>> {
        self.pulled(app, self.flown?, index_of)
    }

    /// 排好以后摆上飞着的那个。它自己位置上的卡片浮起来了 `lift` 几成。
    pub(super) fn arrange(
        &mut self,
        cx: &mut LayoutCx<'_, S>,
        lift: f32,
        index_of: impl Fn(Key) -> Option<usize>,
    ) {
        let scale = cx.scale();
        self.flown = self.flight.as_ref().map(|flight| flight.look(lift, scale));
        // 已经飞着的只换地方：这一排可能正收起来、应用不再描述它，不能再问里面是什么。
        let flying = self.flown.and_then(|look| match cx.float() {
            Some(_) => {
                let content = None;
                Some(Element::new(PulledTab { content, look }))
            }
            None => self.pulled(cx.app(), look, index_of),
        });
        cx.set_float(flying);
    }

    fn pulled(
        &self,
        app: &S,
        look: FlightLook,
        index_of: impl Fn(Key) -> Option<usize>,
    ) -> Option<Element<S>> {
        let key = self.flight.as_ref()?.key;
        let (face, _) = self.actions.as_ref()?;
        Some(Element::new(PulledTab {
            content: index_of(key).map(|index| face(app, index)),
            look,
        }))
    }

    /// 推一帧。返回这之前在不在动。
    pub(super) fn step(&mut self, seconds: f64) -> bool {
        self.flight
            .as_mut()
            .is_some_and(|flight| flight.step(seconds))
    }

    pub(super) fn is_moving(&self) -> bool {
        self.flight.as_ref().is_some_and(Flight::is_moving)
    }
}

/// 飞着的那一个：底下一张浮起来的卡片，上面是它本来的样子。浮在窗口所有东西上面，不被那一排裁掉。
pub(crate) struct PulledTab<S: 'static> {
    /// 那一排里已经没有它时不再有新描述，留着树上原来的。
    content: Option<Element<S>>,
    look: FlightLook,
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
