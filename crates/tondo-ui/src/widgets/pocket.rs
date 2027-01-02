//! 口袋：几张照片从口里探出头来，下半截在前面那片 `front` 后面。照片来了一张接一张升上来，没了、换了几张先沉下去；前面那片
//! 跟着浓淡，没有照片时只有 `back`。

use tondo::{Color, Image, Painter, Rect, Spring, SpringParams};

use super::content::Content;
use crate::element::{Element, Key};
use crate::units::{fill, Constraints, Extent, Frame};
use crate::widget::{newer, Animation, Change, Children, LayoutCx, PaintCx, Widget};

/// 口在多高（从上往下占几成），照片露到这里为止。
const MOUTH: f32 = 7.9 / 16.0;
/// 每一种张数里各张的上沿在多高、左右各空多少（占几成），最前面的在第一个：后面的窄一点、高一点，露出一条边。
const SEATS: [&[(f32, f32)]; 3] = [
    &[(2.9 / 16.0, 2.7 / 16.0)],
    &[(3.5 / 16.0, 2.7 / 16.0), (2.1 / 16.0, 3.3 / 16.0)],
    &[
        (3.8 / 16.0, 2.7 / 16.0),
        (2.6 / 16.0, 3.3 / 16.0),
        (1.4 / 16.0, 3.9 / 16.0),
    ],
];
/// 最多几张。
pub const MOST_PHOTOS: usize = SEATS.len();
/// 照片横竖比、圆角占宽的几成、四周白边多粗（逻辑像素）。
const ASPECT: f32 = 1.5;
const ROUND: f32 = 0.05;
const RIM: f32 = 1.0;
/// 后面一张比前面一张晚走几成。
const STAGGER: f32 = 0.14;

/// 一张照片和认它的键（同一张换了清楚的一份时原地换，不重新升一遍）；还在解的没有图。
pub type Photo = (Key, Option<Image>);

type Arrived = (Key, Image);

pub struct Pocket<S: 'static> {
    back: Content<S>,
    /// 有照片露着才要。
    front: Option<Box<dyn FnOnce() -> Element<S>>>,
    photos: Vec<Arrived>,
    /// 沉下去以后换上的。
    next: Option<Vec<Arrived>>,
    /// 还没到齐：先到的几张拿着，等齐了一起露。没人拿着，留图的那边一挤就放手，又得从头解，永远等不齐。
    awaiting: Option<Vec<Arrived>>,
    /// 升上来几成。
    risen: Spring,
}

/// `back` 是整个口袋，`front` 是压在照片前面的那一片（和 `back` 一样大）；`photos` 最前面的在第一个，不超过 [`MOST_PHOTOS`] 张。
/// 解好了几张先不露，到齐了一起；等的时候露着原来的。一出现就到齐的已经升好了。
pub fn pocket<S: 'static>(
    back: impl Into<Element<S>>,
    front: impl FnOnce() -> Element<S> + 'static,
    photos: Vec<Photo>,
) -> Element<S> {
    assert!(photos.len() <= MOST_PHOTOS, "口袋里最多露 {MOST_PHOTOS} 张");
    let (photos, awaiting) = match all_here(photos) {
        Ok(photos) => (photos, None),
        Err(early) => (Vec::new(), Some(early)),
    };
    let risen = if photos.is_empty() { 0.0 } else { 1.0 };
    Element::new(Pocket {
        back: Content::new(back),
        front: Some(Box::new(front)),
        photos,
        next: None,
        awaiting,
        risen: Spring::new(risen, SpringParams::REARRANGE),
    })
}

/// 都解好了的那几张；还差几张的，已经有的那些。
fn all_here(photos: Vec<Photo>) -> Result<Vec<Arrived>, Vec<Arrived>> {
    let wanted = photos.len();
    let here = photos.into_iter();
    let here: Vec<_> = here
        .filter_map(|(key, image)| Some((key, image?)))
        .collect();
    if here.len() == wanted {
        Ok(here)
    } else {
        Err(here)
    }
}

fn same_photos(one: &[Arrived], other: &[Arrived]) -> bool {
    one.iter()
        .map(|(key, _)| key)
        .eq(other.iter().map(|(key, _)| key))
}

impl<S: 'static> Pocket<S> {
    fn shows_photos(&self) -> bool {
        !self.photos.is_empty()
    }

    /// 照片都沉下去了：换上等着的那几张，有的话升上来。
    fn refill(&mut self, photos: Vec<Arrived>) {
        self.risen
            .set_target(if photos.is_empty() { 0.0 } else { 1.0 });
        self.photos = photos;
        self.next = None;
    }

    fn turn_to(&mut self, photos: Vec<Arrived>) -> Change {
        if same_photos(&self.photos, &photos) {
            let change = Change::layout_if(&self.photos, &photos);
            self.photos = photos;
            return match self.next.take() {
                Some(_) => {
                    self.risen.set_target(1.0);
                    change | Change::ANIMATE
                }
                None => change,
            };
        }
        if self.photos.is_empty() {
            self.refill(photos);
        } else {
            self.next = Some(photos);
            self.risen.set_target(0.0);
        }
        Change::LAYOUT | Change::ANIMATE
    }
}

impl<S: 'static> Widget<S> for Pocket<S> {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Pocket<S> = newer(newer_widget);
        self.back = incoming.back;
        self.front = incoming.front;
        self.awaiting = incoming.awaiting;
        match self.awaiting {
            Some(_) => Change::NONE,
            None => self.turn_to(incoming.photos),
        }
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let back = self.back.take();
        let front = self.front.take().expect("每份新描述都带着");
        Children::New(match self.shows_photos() {
            true => vec![back, Element::new(Photos::default()), front()],
            false => vec![back],
        })
    }

    fn frame(&self) -> Frame {
        self.back.frame()
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let children = cx.children();
        let size = cx.measure(children[0], constraints);
        cx.place(children[0], 0.0, 0.0);
        if let [_, photos, front] = children[..] {
            let risen = self.risen.value() as f32;
            let shown = Photos {
                photos: self.photos.clone(),
                risen,
                shown: Vec::new(),
            };
            let photos = cx.update_child(photos, Element::new(shown));
            let whole = Constraints::tight(size.width, size.height);
            for child in [photos, front] {
                cx.measure(child, whole);
                cx.place(child, 0.0, 0.0);
            }
            cx.fade(front, risen.clamp(0.0, 1.0));
        }
        size
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        if self.risen.is_settled() {
            return Animation::IDLE;
        }
        self.risen.step(seconds);
        if self.risen.is_settled() {
            if let Some(next) = self.next.take() {
                self.refill(next);
            }
        }
        Animation {
            change: Change::LAYOUT,
            running: !self.risen.is_settled(),
            ..Animation::IDLE
        }
    }
}

/// 口里的几张照片，只画口以上的。
#[derive(Default)]
struct Photos {
    photos: Vec<Arrived>,
    risen: f32,
    /// 缩好的，和画在哪（从左上角算起，物理像素）。
    shown: Vec<(Image, Rect)>,
}

impl Photos {
    /// 第 `index` 张现在升上来几成：后面的晚一点动，最后一起到。
    fn risen(&self, index: usize) -> f32 {
        let late = STAGGER * index as f32;
        ((self.risen - late) / (1.0 - late)).max(0.0)
    }
}

impl<S: 'static> Widget<S> for Photos {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Photos = newer(newer_widget);
        let change = Change::layout_if(&self.photos, &incoming.photos)
            | Change::paint_if(&self.photos, &incoming.photos)
            | Change::paint_if(&self.risen, &incoming.risen);
        self.photos = incoming.photos;
        self.risen = incoming.risen;
        change
    }

    fn frame(&self) -> Frame {
        Frame {
            width: fill(),
            height: fill(),
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let whole = constraints.max;
        let seats = match self.photos.len() {
            0 => &[],
            photos => SEATS[photos - 1],
        };
        let rim = cx.px(RIM).round().max(1.0);
        let placed = self
            .photos
            .iter()
            .zip(seats)
            .map(|((_, photo), (top, beside))| {
                let width = (whole.width * (1.0 - 2.0 * beside)).round();
                let card = Rect::new(
                    ((whole.width - width) / 2.0).round() as i32,
                    (whole.height * top).round() as i32,
                    width as i32,
                    (width / ASPECT).round() as i32,
                );
                let inside = card.inset(rim as i32);
                (cx.shared.pictures.covering(photo, inside), card)
            });
        self.shown = placed.collect();
        whole
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let bounds = cx.bounds;
        let mouth = bounds.y + (bounds.height as f32 * MOUTH).ceil() as i32;
        let above = Rect::from_edges(bounds.x, bounds.y, bounds.right(), mouth);
        let mut painter = painter.clipped(above);
        let rim = cx.px(RIM).round().max(1.0);
        for (index, (photo, card)) in self.shown.iter().enumerate().rev() {
            let card = card.translate(bounds.x, bounds.y);
            let sunk = (mouth - card.y) as f32 * (1.0 - self.risen(index));
            let card = card.translate(0, sunk.round() as i32);
            let radius = card.width as f32 * ROUND;
            painter.fill_rounded_rect(card, radius + rim, Color::hex(0xffffff));
            let inside = card.inset(rim as i32);
            let centred = (
                inside.x - (photo.width() as i32 - inside.width) / 2,
                inside.y - (photo.height() as i32 - inside.height) / 2,
            );
            painter.draw_image(photo, centred, inside, radius);
        }
    }
}
