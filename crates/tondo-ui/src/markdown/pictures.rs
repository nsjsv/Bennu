//! 文章里的图片从哪来（[`Pictures`]）：排到露出来的一块，里面的图还没有就向应用要，说清楚最多多宽；应用拿到、解好了
//! 交回来（[`Pictures::put`]），那一块重排、图淡入。没人显示的图放掉，只记着多大：滚回来先空着那么大一块再要一次，
//! 看着的不跳。网上的图不自己去拿，读的人点了才拿（[`Pictures::fetch_from_web`]）。

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use tondo::{Image, ImageWatch};

/// 界面缩窄、放宽着的时候不每一像素都重要一张：再要时宽往上凑成它的倍数，画的时候缩一点。
const WIDTH_STEP: u32 = 128;

/// 向应用要一张图。
#[derive(Clone, Debug, PartialEq)]
pub struct PictureWanted {
    /// 照文章里写的。
    pub link: Arc<str>,
    /// 最多多宽（物理像素）：再宽画不出来，解大了白占内存。
    pub room: u32,
    /// 要画成多宽（物理像素）。还不知道图多大、文章里也没说时没有。
    pub shown: Option<u32>,
    /// 一逻辑像素画成几个物理像素：矢量图照它定画多细。
    pub scale: f32,
}

impl PictureWanted {
    /// 最宽用得上多宽。
    fn width(&self) -> u32 {
        self.shown.unwrap_or(self.room)
    }
}

/// `link` 在网上：读的人点过以后才会去要（[`Pictures::fetch_from_web`]）。
pub fn on_the_web(link: &str) -> bool {
    let starts = |scheme: &str| {
        let head = link.get(..scheme.len());
        head.is_some_and(|head| head.eq_ignore_ascii_case(scheme))
    };
    ["http:", "https:", "//"].into_iter().any(starts)
}

/// 排这一处要多宽的（[`PictureWanted`] 里照字面的几样）。
pub(super) struct Need {
    pub(super) room: u32,
    pub(super) shown: Option<u32>,
    pub(super) scale: f32,
}

/// 应用的回话。
#[derive(Clone, Debug)]
pub enum PictureAnswer {
    /// 解好的，和图自己多大（逻辑像素；解的时候缩过的，这里是没缩的）。
    Here { image: Image, natural: (f32, f32) },
    /// 显示不了，为什么。
    Missing(String),
}

/// 一篇文章的图。应用留着它，描述文章时交给 [`super::MarkdownView::pictures`]、[`super::MarkdownEditor::pictures`]；拷一份是
/// 同一份，看和改换着来时图还在。
#[derive(Clone)]
pub struct Pictures(Rc<Shelf>);

struct Shelf {
    /// 没有的是谁也不去拿：文章里的图都只显示说明。
    fetch: Option<Box<dyn Fn(PictureWanted)>>,
    slots: RefCell<HashMap<Arc<str>, Slot>>,
    /// 交回来过几次。
    revision: Cell<u64>,
    /// 读的人点了要网上的：那时交回来过几次。
    from_web: Cell<Option<u64>>,
}

struct Slot {
    state: State,
    /// 要过的最宽有多宽；0 是还没要（[`Pictures::carried_on`] 接过来的，有图也再要一次）。
    asked: u32,
    /// 现在这张是要多宽时交回来的。
    answered: u32,
    /// 第几次交回来的（[`Shelf::revision`]）。
    changed: u64,
    /// 第几次交回来时才看得见图的（之前空着，或者是一小块）。
    arrived: u64,
}

enum State {
    /// 要了还没到；知道多大的是丢掉了重要的。
    Coming(Option<(f32, f32)>),
    Missing(Arc<str>),
    Here {
        natural: (f32, f32),
        kept: Kept,
    },
}

/// 图在谁手里：刚交回来还没人画过的先留着，画过的由显示着的那几块留着。
enum Kept {
    Fresh(Image),
    Shown(ImageWatch),
}

impl Kept {
    fn image(&self) -> Option<Image> {
        match self {
            Kept::Fresh(image) => Some(image.clone()),
            Kept::Shown(watch) => watch.image(),
        }
    }
}

impl State {
    /// 换一份 [`Pictures`] 时带过去的样子。
    fn carried(&self) -> Self {
        match self {
            State::Coming(natural) => State::Coming(*natural),
            State::Missing(reason) => State::Missing(Arc::clone(reason)),
            State::Here { natural, kept } => match kept.image() {
                Some(image) => State::Here {
                    natural: *natural,
                    kept: Kept::Fresh(image),
                },
                None => State::Coming(Some(*natural)),
            },
        }
    }
}

/// 一张图现在能画成什么样。
pub(super) enum Sight {
    Here {
        image: Image,
        natural: (f32, f32),
    },
    /// 要了还没到。
    Coming(Option<(f32, f32)>),
    /// 在去网上拿的路上。
    Fetching,
    OnTheWeb,
    Missing(Arc<str>),
}

impl Default for Pictures {
    fn default() -> Self {
        Self::shelf(None)
    }
}

impl Pictures {
    /// 要图的时候叫 `fetch`：别在里面解码，放到后台去，好了 [`Self::put`]。
    pub fn new(fetch: impl Fn(PictureWanted) + 'static) -> Self {
        Self::shelf(Some(Box::new(fetch)))
    }

    fn shelf(fetch: Option<Box<dyn Fn(PictureWanted)>>) -> Self {
        Self(Rc::new(Shelf {
            fetch,
            slots: RefCell::default(),
            revision: Cell::new(0),
            from_web: Cell::new(None),
        }))
    }

    /// 同一篇重新读过（别处改了它、换成编辑器），往后向 `fetch` 要：有的图先接着显示。本机的再要一遍，图可能也改了；
    /// 网上的不再下载，点过的还算点过。
    pub fn carried_on(&self, fetch: impl Fn(PictureWanted) + 'static) -> Self {
        let carried = Self::new(fetch);
        carried.0.from_web.set(self.0.from_web.get().map(|_| 0));
        let slots = self.0.slots.borrow();
        let slots = slots.iter().map(|(link, slot)| {
            let state = slot.state.carried();
            let downloaded = on_the_web(link) && matches!(state, State::Here { .. });
            let slot = Slot {
                state,
                asked: if downloaded { slot.asked } else { 0 },
                answered: 0,
                changed: 0,
                arrived: 0,
            };
            (Arc::clone(link), slot)
        });
        carried.0.slots.replace(slots.collect());
        carried
    }

    /// 要过的 `wanted` 有了结果。先要的可以后到：已经有更清楚的一张就不换。
    pub fn put(&self, wanted: &PictureWanted, answer: PictureAnswer) {
        let mut slots = self.0.slots.borrow_mut();
        let slot = slots.get_mut(&wanted.link).expect("要过的才会交回来");
        if wanted.width() < slot.answered {
            return;
        }
        slot.answered = wanted.width();
        let revision = self.0.revision.get() + 1;
        self.0.revision.set(revision);
        slot.changed = revision;
        let showing = matches!(slot.state, State::Here { .. });
        if matches!(answer, PictureAnswer::Here { .. }) && !showing {
            slot.arrived = revision;
        }
        slot.state = match answer {
            PictureAnswer::Here { image, natural } => State::Here {
                natural,
                kept: Kept::Fresh(image),
            },
            PictureAnswer::Missing(reason) => State::Missing(reason.into()),
        };
    }

    /// 读的人点了：这一篇里网上的图都去拿，之后露出来的也是。
    pub(super) fn fetch_from_web(&self) {
        let revision = self.0.revision.get() + 1;
        self.0.revision.set(revision);
        self.0.from_web.set(Some(revision));
    }

    pub(super) fn revision(&self) -> u64 {
        self.0.revision.get()
    }

    /// `link` 在第 `revision` 次交回来以后又变过。
    pub(super) fn changed_since(&self, link: &str, revision: u64) -> bool {
        let clicked = self.0.from_web.get().is_some_and(|at| at > revision);
        let slots = self.0.slots.borrow();
        let answered = slots.get(link).is_some_and(|slot| slot.changed > revision);
        answered || (clicked && on_the_web(link))
    }

    /// 第 `revision` 次以后到的图（不算显示不了的，也不算换上更清楚的一张）。
    pub(super) fn arrived_since(&self, revision: u64) -> Vec<Arc<str>> {
        let slots = self.0.slots.borrow();
        let arrived = slots.iter().filter(|(_, slot)| slot.arrived > revision);
        arrived.map(|(link, _)| Arc::clone(link)).collect()
    }

    /// 换了一份没有；都没处去拿图的，哪份都一样。
    pub(super) fn same(&self, other: &Pictures) -> bool {
        let nowhere = |pictures: &Pictures| pictures.0.fetch.is_none();
        Rc::ptr_eq(&self.0, &other.0) || (nowhere(self) && nowhere(other))
    }

    /// 看一眼 `link` 那张现在怎样，没有、不够清楚的去要。
    pub(super) fn look(&self, link: &Arc<str>, need: Need) -> Sight {
        let Some(fetch) = &self.0.fetch else {
            return Sight::Missing("".into());
        };
        if on_the_web(link) && self.0.from_web.get().is_none() {
            return Sight::OnTheWeb;
        }
        let mut slots = self.0.slots.borrow_mut();
        let slot = slots.entry(Arc::clone(link)).or_insert(Slot {
            state: State::Coming(None),
            asked: 0,
            answered: 0,
            changed: 0,
            arrived: 0,
        });
        let sight = match slot.sight() {
            // 在网上拿要一会儿：说一声，不空着。
            Sight::Coming(None) if on_the_web(link) => Sight::Fetching,
            sight => sight,
        };
        let needed = need.shown.unwrap_or(need.room);
        let enough = match &sight {
            Sight::Here { image, .. } => slot.asked > 0 && image.width() >= needed,
            Sight::Missing(_) => slot.asked > 0,
            Sight::Coming(_) | Sight::Fetching | Sight::OnTheWeb => false,
        };
        if enough || slot.asked >= needed {
            return sight;
        }
        let wanted = PictureWanted {
            link: Arc::clone(link),
            room: need.room,
            shown: match slot.asked {
                0 => need.shown,
                _ => Some(needed.next_multiple_of(WIDTH_STEP)),
            },
            scale: need.scale,
        };
        slot.asked = wanted.width();
        // 应用可能当场就交回来（[`Self::put`]）。
        drop(slots);
        fetch(wanted);
        sight
    }
}

impl Slot {
    fn sight(&mut self) -> Sight {
        match &mut self.state {
            State::Coming(natural) => Sight::Coming(*natural),
            State::Missing(reason) => Sight::Missing(Arc::clone(reason)),
            State::Here { natural, kept } => {
                let natural = *natural;
                match kept.image() {
                    Some(image) => {
                        *kept = Kept::Shown(image.watch());
                        Sight::Here { image, natural }
                    }
                    None => {
                        self.state = State::Coming(Some(natural));
                        self.asked = 0;
                        self.answered = 0;
                        Sight::Coming(Some(natural))
                    }
                }
            }
        }
    }
}
