//! 窗口里的悬停底（2026-12-14 用户：「全程只能有两个鼠标悬浮背景。就是侧边栏有一个，鼠标悬浮到别的地方就从
//! 这里分裂过去。鼠标离开后回去」；又说「不是点击高光。是鼠标悬浮的。鼠标放在一个多选栏或者开关就用被鼠标
//! 悬浮高光包裹住」）。整个窗口最多两块：
//! - 侧栏那一块（`park`）：指针在侧栏的项上时跟着滑；指针去了侧栏外面要悬停底的控件上、或者停在空白上一会儿，
//!   滑回选中的那一项（垫在选中块底下）。原来停在指针最后经过的那一项上，2026-12-16 用户：「鼠标悬浮的背景放在
//!   一个地方移走后不动了。应该回到点击的那个栏」。
//! - 跑出去的那一块（`roam`）：指针到了侧栏外面要悬停底的控件上，从侧栏那一块分出来——挨着的拉长着滑过去，
//!   远的先伸出一截再整块滑过去，路上一直是一整块、边走边变成那个控件的大小（缩成一小滴飞的话它太淡，
//!   用户说「高亮每次移动的时候中间都会空一下」）；指针走了停一小会儿（划过行之间的缝不算走）再滑回去合上。
//!
//! 两块都贴着它们垫着的控件：控件跟着内容滚了，连同路上的动画一起挪，不在后面追。指针不动、内容滚过去换了
//! 指针下面的控件时，直接到新的那个上面，不滑（2026-12-14 用户：「鼠标放在一个地方，控件被框选后，滚动画面
//! 高亮会错位」）。
//!
//! 控件自己不画悬停底，只说悬停时底垫成什么样（[`crate::Widget::hover_spot`]）：没底色的（整行、图标按钮、
//! 文字按钮）垫满自己，自己有底色的（下拉框、开关、输入框、按钮）被它包着、四周大出一圈，勾选框是围着框的圆。
//! 侧栏的项说自己是侧栏那一块停的地方（[`crate::Widget::glow_parking`]）。没有侧栏的窗口里只有跑出去的那一块，
//! 在原地淡入淡出。
//!
//! 下拉框的菜单里也是这一套（2026-12-14 用户：「高光应该和主体使用一个。倒是可以从圈选的当前项分裂出来」）：
//! 选着的那一项是停的地方，指到别的选项时从它分出来；右键菜单没有选着的，就在原地淡入、在行之间滑。
//!
//! 它垫在内容底下、所有底色上面：带底色的控件（容器、滚动区）画完自己的底接着画它（[`crate::PaintCx::paint_glow`]），
//! 所以飞过侧栏、卡片时都看得见，字、图标盖在它上面。只画在那块底里面，圆角的按圆角裁（[`tondo::Painter::rounded`]）：
//! 圆角外面露出来的是后面的底，后面那层已经画过一遍，再画一遍角上就深一块（2026-12-17 用户截图：悬停时 LocalSend
//! 「按 IP 添加」的圆头像变成方的）。浮层（提示、对话框、菜单）里的控件不归它，照旧自己画。

use tondo::{Color, Painter, Rect, Spring, SpringParams};

use crate::theme::Theme;
use crate::widgets::jelly::JellySpan;

/// 动画按这个长度（逻辑像素）当一个单位算：和侧栏一项一样高，果冻的弹簧按这个尺度调过。
const UNIT: f32 = 40.0;
/// 悬停底多浓：主题的状态层，字的颜色这么透。要比选中的淡底（`accent_soft`）浅得多，两样一眼分得出。
pub const HOVER_LAYER: f32 = 0.05;
/// 自己有底色的控件被悬停底包着：悬停底是离它 `GAP`、到它外面 `WRAP` 的一圈（逻辑像素）。中间空出一道
/// 底色，看得出是包着它的一圈；连成一块的话颜色和控件太像，像是控件变大了（2026-12-14 用户：「包裹和控件的
/// 颜色太像，包裹起来看起来像是按钮放大了」）。
pub(crate) const WRAP: f32 = 7.0;
const GAP: f32 = 3.0;
/// 指针停在不要悬停底的地方这么久（秒）才回去（跑出去的那一块合回侧栏、侧栏那一块回到选中的那一项）。还在挪
/// 就一直等（[`Glow::pointer_moved`]）：从一个控件挪到远处另一个、从侧栏一项挪到另一项，路上划过空白不回去又
/// 出来（2026-12-14 用户：「不然鼠标移动的时候悬浮总是飞回去又回来了」）。
const LINGER: f64 = 0.2;
/// 从侧栏那一块伸出来的那一截：伸出去多远、多粗（按那一块的高算）。
const REACH: f64 = 0.8;
const TONGUE: f64 = 0.55;
/// 一截伸到离伸满还差这么多（单位）就整块滑过去：等它停稳再走，分开的那一下拖得太长。
const CLOSE_ENOUGH: f64 = 0.3;
/// 到了以后冲过头最多露出目标外面多远（单位）：再远的裁掉，不伸到滚动条、窗口边上。
const OVERSHOOT_ROOM: f64 = 0.25;
/// 两块挨着多近算近（单位）：同一列上下隔着不到这么远、或同一行左右隔着不到这么远，直接滑过去。
const NEAR_GAP: f64 = 2.5;
/// 一圈宽到这么宽（单位）就是垫满：比哪一块的一半都宽。
const SOLID: f64 = 1.0e3;
/// 圆角、那一圈宽的弹簧：平滑到位；按单位算停得细（几个像素宽的一圈也看得出在变），不像
/// [`SpringParams::MOTION`] 那样按像素算、差十像素就一下落到位。
const SHAPE: SpringParams = SpringParams {
    stiffness: 600.0,
    damping_ratio: 1.0,
    rest: 0.005,
};

/// 一块悬停底要垫成的样子：范围（物理像素，窗口坐标）和圆角（物理像素）；`ring` 是包着控件时那一圈多宽，
/// `None` 是垫满。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub rect: Rect,
    pub radius: f32,
    pub ring: Option<f32>,
}

impl Spot {
    /// 垫满 `bounds`（没底色的：整行、图标按钮、文字按钮），圆角 `radius`（逻辑像素）。
    pub fn filling(bounds: Rect, radius: f32, scale: f32) -> Self {
        Self {
            rect: bounds,
            radius: radius * scale,
            ring: None,
        }
    }

    /// 隔开一道、包着 `bounds` 的一圈（自己有底色的：下拉框、开关、输入框、按钮）。`radius` 是控件自己的
    /// 圆角（物理像素）：一圈的外沿和它同心，直角的控件（圆角收没了）外面也是直角。
    pub fn wrapping(bounds: Rect, radius: f32, scale: f32) -> Self {
        let wrap = (WRAP * scale).round();
        Self {
            rect: bounds.inset(-(wrap as i32)),
            radius: if radius > 0.0 { radius + wrap } else { 0.0 },
            ring: Some(wrap - (GAP * scale).round()),
        }
    }
}

/// 侧栏那一块悬停底停在哪些控件上（[`crate::Widget::glow_parking`]）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parking {
    /// 不是侧栏的项：悬停底从侧栏那一块分出来到这里。
    Elsewhere,
    /// 侧栏的项：侧栏那一块滑过来、停在这里。
    Sidebar,
    /// 侧栏选中的那一项：指针还没进过侧栏时，侧栏那一块停在这里。
    Chosen,
}

/// 一块的样子：四条边、圆角（物理像素，窗口坐标），包着控件时是多宽的一圈，只画在 `clip` 里。
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shape {
    edges: [f32; 4],
    radius: f32,
    ring: Option<f32>,
    clip: Rect,
}

impl Shape {
    fn area(&self) -> Rect {
        let [left, top, right, bottom] = self.edges;
        Rect::from_edges(
            left.floor() as i32 - 1,
            top.floor() as i32 - 1,
            right.ceil() as i32 + 1,
            bottom.ceil() as i32 + 1,
        )
        .intersect(self.clip)
    }

    fn fill(&self, painter: &mut Painter, color: Color) {
        let mut painter = painter.clipped(self.area());
        match self.ring {
            Some(width) => painter.stroke_rounded_edges(self.edges, self.radius, width, color),
            None => painter.fill_rounded_edges(self.edges, self.radius, color),
        }
    }
}

/// 这一帧两块画成什么样。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Look {
    park: Option<Shape>,
    roam: Option<Shape>,
    /// 侧栏那一块的浓淡。
    park_shown: f32,
    /// 跑出去的那一块的浓淡（没有侧栏时淡入淡出）。
    shown: f32,
}

impl Look {
    /// 画出来碰到的像素（重画用），一块一个。
    pub(crate) fn areas(&self) -> [Rect; 2] {
        [self.park, self.roam].map(|shape| shape.map_or(Rect::default(), |shape| shape.area()))
    }

    /// 画在带底色的 `surface` 那块里（它刚画完自己的底），整体再淡 `opacity`（淡入淡出的菜单）。
    pub(crate) fn paint(&self, painter: &mut Painter, surface: Rect, theme: &Theme, opacity: f32) {
        let ink = theme.palette.text;
        let layer = HOVER_LAYER * opacity;
        let mut painter = painter.clipped(surface);
        match (self.park, self.roam) {
            // 碰在一起（分开、合上的那一下）：当一块画，叠着的地方不加深。
            (Some(park), Some(roam)) if park.area().intersects(roam.area()) => {
                let area = park.area().union(roam.area());
                painter.faded(area, layer * self.shown, |painter| {
                    park.fill(painter, ink);
                    roam.fill(painter, ink);
                });
            }
            (park, roam) => {
                if let Some(park) = park {
                    park.fill(&mut painter, ink.with_alpha(layer * self.park_shown));
                }
                if let Some(roam) = roam {
                    roam.fill(&mut painter, ink.with_alpha(layer * self.shown));
                }
            }
        }
    }

    /// 两块各自只画在 `clip` 换出来的那块里。
    pub(crate) fn clipped(&self, clip: impl Fn(Rect) -> Rect) -> Look {
        let shape = |shape: Shape| Shape {
            clip: clip(shape.clip),
            ..shape
        };
        Look {
            park: self.park.map(shape),
            roam: self.roam.map(shape),
            ..*self
        }
    }

    /// 只有跑出去的那一块（菜单里：停的那一块是开菜单的控件，在菜单外面，窗口那边画）。
    pub(crate) fn without_park(&self) -> Look {
        Look {
            park: None,
            ..*self
        }
    }

    /// 换到别的坐标里（菜单按自己左上角排，画在弹出面上，弹出时还绕锚点那个角缩放）：横竖各按 `x`、`y` 换。
    pub(crate) fn placed(&self, x: impl Fn(f32) -> f32, y: impl Fn(f32) -> f32) -> Look {
        let shape = |shape: Shape| {
            let [left, top, right, bottom] = shape.edges;
            let clip = shape.clip;
            let round = |value: f32| value.round() as i32;
            Shape {
                edges: [x(left), y(top), x(right), y(bottom)],
                clip: Rect::from_edges(
                    round(x(clip.x as f32)),
                    round(y(clip.y as f32)),
                    round(x(clip.right() as f32)),
                    round(y(clip.bottom() as f32)),
                ),
                ..shape
            }
        };
        Look {
            park: self.park.map(shape),
            roam: self.roam.map(shape),
            ..*self
        }
    }

    /// 跑出去的那一块是多宽的一圈（测试看它包着控件）；垫满是 `None`。
    #[cfg(test)]
    pub(crate) fn roam_ring(&self) -> Option<f32> {
        self.roam.and_then(|shape| shape.ring)
    }

    /// 跑出去的那一块只画在哪里面（测试看它到的时候裁不裁）。
    #[cfg(test)]
    pub(crate) fn roam_clip(&self) -> Option<Rect> {
        self.roam.map(|shape| shape.clip)
    }

    /// 两块各自取整到像素（测试看它们走到哪了）。
    #[cfg(test)]
    pub(crate) fn rects(&self) -> [Option<Rect>; 2] {
        [self.park, self.roam].map(|shape| {
            shape.map(|shape| {
                let [left, top, right, bottom] = shape.edges.map(|edge| edge.round() as i32);
                Rect::from_edges(left, top, right, bottom)
            })
        })
    }
}

/// 侧栏那一块。
struct Park<K> {
    x: JellySpan,
    y: JellySpan,
    radius: f64,
    /// 停在（正滑向）哪一项，那一项在哪（物理像素）。
    at: K,
    rect: Rect,
    clip: Rect,
    /// 浓淡：没有选中的那一项可停时，指针来了淡入，走了在原地淡出。
    shown: Spring,
}

impl<K> Park<K> {
    /// 没地方停了，正在淡出。
    fn is_leaving(&self) -> bool {
        self.shown.target() == 0.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    /// 合在侧栏那一块里（看不见）；没有侧栏的窗口里是淡没了。
    Home,
    /// 从侧栏那一块朝要去的地方伸出一截。
    Pull,
    /// 到了撑开，或者近的直接滑过去；之后跟着它（滚动时一起走）。回去的路上最后也是这一段。
    Settle,
}

/// `K` 认得出是哪个控件：窗口里是节点，菜单里是第几行。
pub(crate) struct Glow<K> {
    park: Option<Park<K>>,
    /// 指针在侧栏上正经过的那一项：侧栏那一块停在这里。指针去了侧栏外面要悬停底的控件上、在空白上停够了，清掉，
    /// 侧栏那一块回到选中的那一项。
    passing: Option<K>,
    /// 跑出去的那一块：两个方向的边、圆角（单位），浓淡，走到哪一段。
    x: JellySpan,
    y: JellySpan,
    radius: Spring,
    /// 垫满了几成（1 是垫满，0 是 `ring_width` 宽的一圈）：从垫满变成一圈时从中间掏空。和大小分开算：
    /// 按「一圈多宽」算的话，一块边走边长大时那一圈跟不上，中间空出一块（用户：「高亮每次移动的时候中间
    /// 都会空一下」）。
    fill: Spring,
    /// 包着控件时那一圈多宽（单位）。
    ring_width: f64,
    shown: Spring,
    stage: Stage,
    /// 垫在哪个控件底下（或正往它去）；`None` 是在回去的路上或已经合上了。
    target: Option<K>,
    /// 正去的那个控件（回去的路上是侧栏那一块停的那一项）和它上一帧的样子：同一个挪了，连路上的一起挪。
    goal: Option<(K, Spot)>,
    /// 整块已经缩进了目标四周那一圈里（到了）：这以后只画在目标露出来的那块里。换目标时清掉。
    fitted: bool,
    /// 这一帧指针下面换了一个，是内容在不动的指针底下挪过来的（滚动、展开），不是指针挪过去的。
    carried: bool,
    /// 指针离开以后还要等多久才回去（秒）。
    lingering: Option<f64>,
    /// 到了以后只画在目标露出来的那块里（滚到卡片标题底下的半行不画到标题上），路上画在整个窗口里。
    goal_clip: Rect,
    window: Rect,
    /// 一个单位是多少物理像素。
    unit: f64,
}

/// 窗口告诉悬停底的：节点现在的悬停底样子和它露出来的那块（不在了是 `None`）。
pub(crate) type Place<'a, K> = &'a dyn Fn(K) -> Option<(Spot, Rect)>;

impl<K: Copy + PartialEq> Glow<K> {
    pub(crate) fn new() -> Self {
        Self {
            park: None,
            passing: None,
            x: JellySpan::new(0.0, 0.0),
            y: JellySpan::new(0.0, 0.0),
            radius: Spring::new(0.0, SHAPE),
            fill: Spring::new(1.0, SHAPE),
            ring_width: 0.0,
            shown: Spring::new(0.0, SpringParams::FADE),
            stage: Stage::Home,
            target: None,
            goal: None,
            fitted: false,
            carried: false,
            lingering: None,
            goal_clip: Rect::default(),
            window: Rect::default(),
            unit: f64::from(UNIT),
        }
    }

    /// 每帧排完版告诉它：指针下面要悬停底的控件和它算不算侧栏的项、侧栏选中的那一项、各节点现在的样子。
    pub(crate) fn aim(
        &mut self,
        hovered: Option<(K, Parking)>,
        chosen: Option<K>,
        place: Place<'_, K>,
        window: Rect,
        scale: f32,
    ) {
        self.unit = f64::from(UNIT * scale);
        self.window = window;
        let sidebar = hovered.filter(|(_, parking)| *parking != Parking::Elsewhere);
        match hovered {
            Some((id, Parking::Sidebar | Parking::Chosen)) => self.passing = Some(id),
            Some((_, Parking::Elsewhere)) => self.passing = None,
            None => {}
        }
        self.aim_park(self.passing, chosen, place);
        if self.stage == Stage::Home {
            // 合着的时候贴着侧栏那一块，出门时从它现在在的地方出。
            if let Some(park) = self.parked() {
                let ((x, y), radius) = ((park.x.edges(), park.y.edges()), park.radius);
                self.x.jump_to(x.0, x.1);
                self.y.jump_to(y.0, y.1);
                self.radius.jump_to(radius);
                self.fill.jump_to(1.0);
            }
        }
        // 正去的地方挪了：垫着的控件跟着内容滚了（指针走了、等着回去时也跟着），回去的路上侧栏那一块换了一项。
        let going = match self.target {
            Some(id) => place(id).map(|(spot, clip)| {
                self.goal_clip = clip;
                (id, spot)
            }),
            None if self.stage != Stage::Home => self.home(),
            None => None,
        };
        if let Some((id, spot)) = going {
            self.follow(id, spot);
        }
        let elsewhere = hovered
            .filter(|(_, parking)| *parking == Parking::Elsewhere)
            .and_then(|(id, _)| place(id).map(|(spot, clip)| (id, spot, clip)));
        match elsewhere {
            Some((id, spot, clip)) => {
                self.lingering = None;
                if self.target != Some(id) {
                    self.target = Some(id);
                    self.goal_clip = clip;
                    self.fitted = false;
                    self.head_to(id, spot);
                }
            }
            // 指针回到侧栏的项上：马上回去，不等。
            None if sidebar.is_some() => match self.target {
                Some(_) => self.go_home(),
                None => self.lingering = None,
            },
            None if (self.target.is_some() || self.passing.is_some())
                && self.lingering.is_none() =>
            {
                self.lingering = Some(LINGER);
            }
            None => {}
        }
        self.carried = false;
        self.note_fitted();
    }

    /// 内容在不动的指针底下挪了、指针下面换了一个（滚动、展开）：下一次 [`Self::aim`] 直接到它那里，不滑过去。
    pub(crate) fn content_moved(&mut self) {
        self.carried = true;
    }

    /// 指针挪了一下：正等着回去的话从头等。
    pub(crate) fn pointer_moved(&mut self) {
        if self.lingering.is_some() {
            self.lingering = Some(LINGER);
        }
    }

    /// 还合着时从 `spot` 出门，不从停的地方（下拉框的菜单：从按下的地方出来，看得出是从哪儿点开的）。下一次
    /// [`Self::aim`] 照常朝要去的地方走。一出门就是整块的浓淡，和从侧栏那一块分出来的一样：淡入的话一起步就
    /// 走出三成（弹簧全速起步），还没看清就离开了出发的地方。
    pub(crate) fn depart_from(&mut self, spot: Spot, scale: f32) {
        if self.stage != Stage::Home {
            return;
        }
        self.unit = f64::from(UNIT * scale);
        let (x, y) = units(spot.rect, self.unit);
        self.x.jump_to(x.0, x.1);
        self.y.jump_to(y.0, y.1);
        self.radius.jump_to(f64::from(spot.radius) / self.unit);
        self.fill.jump_to(1.0);
        self.shown.jump_to(1.0);
        self.stage = Stage::Settle;
    }

    /// 侧栏那一块：停在指针正经过的那一项上，没有（或者那一项没了）停在选中的那一项上；停的那一项挪了（侧栏
    /// 滚了）跟着走。
    fn aim_park(&mut self, passing: Option<K>, chosen: Option<K>, place: Place<'_, K>) {
        let unit = self.unit;
        let at = passing.filter(|id| place(*id).is_some()).or(chosen);
        let Some((at, (spot, clip))) = at.and_then(|id| place(id).map(|placed| (id, placed)))
        else {
            match &mut self.park {
                Some(park) if place(park.at).is_some() => park.shown.set_target(0.0),
                Some(_) | None => self.park = None,
            }
            return;
        };
        let (x, y) = units(spot.rect, unit);
        let radius = f64::from(spot.radius) / unit;
        let Some(park) = &mut self.park else {
            let mut park = Park {
                x: JellySpan::new(x.0, x.1),
                y: JellySpan::new(y.0, y.1),
                radius,
                at,
                rect: spot.rect,
                clip,
                shown: Spring::new(f64::from(u8::from(passing.is_none())), SpringParams::FADE),
            };
            park.shown.set_target(1.0);
            park.x.set_own_length(x.1 - x.0);
            park.y.set_own_length(y.1 - y.0);
            self.park = Some(park);
            return;
        };
        park.clip = clip;
        park.radius = radius;
        park.shown.set_target(1.0);
        let was = std::mem::replace(&mut park.rect, spot.rect);
        if park.at == at {
            // 同一项挪了（侧栏滚了）：连路上的一起挪，不追着它滑。
            let (was_x, was_y) = units(was, unit);
            park.x.shift(x.0 - was_x.0, x.1 - was_x.1);
            park.y.shift(y.0 - was_y.0, y.1 - was_y.1);
        } else if self.carried {
            // 侧栏在不动的指针底下滚过去、指针下面换了一项：直接到。
            park.x.jump_to(x.0, x.1);
            park.y.jump_to(y.0, y.1);
        } else {
            park.x.move_to(x.0, x.1);
            park.y.move_to(y.0, y.1);
        }
        park.at = at;
    }

    /// 侧栏那一块，正在淡出的不算。
    fn parked(&self) -> Option<&Park<K>> {
        self.park.as_ref().filter(|park| !park.is_leaving())
    }

    /// 侧栏那一块停的那一项和它的样子：跑出去的那一块回去时朝这里。
    fn home(&self) -> Option<(K, Spot)> {
        let park = self.parked()?;
        let spot = Spot {
            rect: park.rect,
            radius: (park.radius * self.unit) as f32,
            ring: None,
        };
        Some((park.at, spot))
    }

    /// 正去的那个控件这一帧在 `spot`。同一个挪了、变了大小（滚动、重排）：连路上的一起挪，不追着它滑（追的话
    /// 滚的时候一路落在它后面）；换了圆角、包着它的那一圈（换了主题的圆角档）的照新样子变过去。换了一个的
    /// 滑过去。
    fn follow(&mut self, id: K, spot: Spot) {
        let before = self.goal.replace((id, spot));
        if self.stage != Stage::Settle {
            return;
        }
        let Some((_, old)) = before.filter(|(was, _)| *was == id) else {
            return self.settle(spot);
        };
        let ((old_x, old_y), (x, y)) = (units(old.rect, self.unit), units(spot.rect, self.unit));
        self.x.shift(x.0 - old_x.0, x.1 - old_x.1);
        self.y.shift(y.0 - old_y.0, y.1 - old_y.1);
        if (old.radius, old.ring) != (spot.radius, spot.ring) {
            self.settle(spot);
        }
    }

    /// 换了要去的地方：滑过去；从侧栏那一块出门去远处时先伸出一截。
    fn head_to(&mut self, id: K, spot: Spot) {
        self.goal = Some((id, spot));
        // 从侧栏那一块分出来的一出门就是整块的浓淡；没有侧栏的才淡入。
        match self.parked() {
            Some(_) => self.shown.jump_to(1.0),
            None => self.shown.set_target(1.0),
        }
        let here = (self.x.edges(), self.y.edges());
        let there = units(spot.rect, self.unit);
        match self.stage {
            // 没有侧栏：在那里淡入。
            Stage::Home if self.parked().is_none() => self.land(spot),
            Stage::Home if !near(here, there) => self.pull_toward(there),
            // 已经在外面，内容在不动的指针底下滚过去、指针下面换了一个：直接到。滑过去的话一路落在指针后面，
            // 垫在两个控件中间（2026-12-14 用户选的）。
            Stage::Pull | Stage::Settle if self.carried => self.land(spot),
            _ => self.settle(spot),
        }
    }

    /// 直接落在 `spot` 上，不走过去。
    fn land(&mut self, spot: Spot) {
        let (x, y) = units(spot.rect, self.unit);
        self.x.jump_to(x.0, x.1);
        self.y.jump_to(y.0, y.1);
        self.radius.jump_to(f64::from(spot.radius) / self.unit);
        self.fill.jump_to(f64::from(u8::from(spot.ring.is_none())));
        if let Some(ring) = spot.ring {
            self.ring_width = f64::from(ring) / self.unit;
        }
        self.stage = Stage::Settle;
    }

    /// 回去合上：滑回侧栏那一块；没有侧栏的原地淡出。
    fn go_home(&mut self) {
        self.target = None;
        self.fitted = false;
        self.lingering = None;
        self.goal = self.home();
        match self.goal {
            Some((_, home)) => self.settle(home),
            None => self.shown.set_target(0.0),
        }
    }

    fn settle(&mut self, spot: Spot) {
        let (x, y) = units(spot.rect, self.unit);
        let ring = spot.ring.map(|ring| f64::from(ring) / self.unit);
        self.aim_shape(x, y, f64::from(spot.radius) / self.unit, ring);
        self.stage = Stage::Settle;
    }

    /// 从侧栏那一块朝 `there` 伸出一截：顺着离得远的那个方向，从那一块那一边伸出去，细一点。
    fn pull_toward(&mut self, there: Span2) {
        let (x, y) = (self.x.target(), self.y.target());
        let thickness = (y.1 - y.0).min(x.1 - x.0);
        let girth = TONGUE * thickness;
        let reach = REACH * thickness;
        let (dx, dy) = (middle(there.0) - middle(x), middle(there.1) - middle(y));
        let across = |span: (f64, f64)| (middle(span) - girth / 2.0, middle(span) + girth / 2.0);
        let out = |span: (f64, f64), toward: f64| {
            let edge = if toward > 0.0 { span.1 } else { span.0 };
            let tip = edge + toward.signum() * reach;
            let root = edge - toward.signum() * thickness / 2.0;
            (root.min(tip), root.max(tip))
        };
        let (tongue_x, tongue_y) = if dx.abs() >= dy.abs() {
            (out(x, dx), across(y))
        } else {
            (across(x), out(y, dy))
        };
        self.aim_shape(tongue_x, tongue_y, girth / 2.0, None);
        self.stage = Stage::Pull;
    }

    fn aim_shape(&mut self, x: (f64, f64), y: (f64, f64), radius: f64, ring: Option<f64>) {
        self.x.set_own_length(x.1 - x.0);
        self.y.set_own_length(y.1 - y.0);
        self.x.move_to(x.0, x.1);
        self.y.move_to(y.0, y.1);
        self.radius.set_target(radius);
        match ring {
            Some(width) => {
                self.ring_width = width;
                self.fill.set_target(0.0);
            }
            None => self.fill.set_target(1.0),
        }
    }

    pub(crate) fn step(&mut self, seconds: f64) {
        if let Some(left) = self.lingering {
            let left = left - seconds;
            self.lingering = (left > 0.0).then_some(left);
            if self.lingering.is_none() {
                // 侧栏那一块下一次 `aim` 回到选中的那一项（同一帧里，排完版就是）。
                self.passing = None;
                if self.target.is_some() {
                    self.go_home();
                }
            }
        }
        if let Some(park) = &mut self.park {
            park.x.step(seconds);
            park.y.step(seconds);
            park.shown.step(seconds);
        }
        let gone = |park: &mut Park<K>| park.is_leaving() && park.shown.is_settled();
        self.park.take_if(gone);
        self.x.step(seconds);
        self.y.step(seconds);
        self.radius.step(seconds);
        self.fill.step(seconds);
        self.shown.step(seconds);
        let reached = |glow: &Self, distance: f64| {
            let (x, y) = (glow.x.target(), glow.y.target());
            let (now_x, now_y) = (glow.x.edges(), glow.y.edges());
            [x.0 - now_x.0, x.1 - now_x.1, y.0 - now_y.0, y.1 - now_y.1]
                .iter()
                .all(|gap| gap.abs() < distance)
        };
        match self.stage {
            Stage::Pull if reached(self, CLOSE_ENOUGH) => {
                if let Some((_, goal)) = self.goal {
                    self.settle(goal);
                }
            }
            Stage::Settle if self.target.is_none() && self.roam_is_still() => {
                self.stage = Stage::Home;
            }
            _ => {}
        }
        self.note_fitted();
    }

    /// 整块缩进了目标四周一点点里以后才只画在目标露出来的那块、四周那一圈里：路上就裁的话，滑过来的那一段
    /// 一下没了；还比目标大一圈的时候裁，到的那一帧大半块一下没了（2026-12-14 用户：「前一秒还是完整的，后一帧
    /// 就被遮住了好多」）。走了一步、目标挪了以后都要看。
    fn note_fitted(&mut self) {
        let Some(room) = self.room() else {
            return;
        };
        let px = |value: f64| (value * self.unit).round() as i32;
        let (x, y) = (self.x.edges(), self.y.edges());
        let drawn = Rect::from_edges(
            px(x.0.min(x.1)),
            px(y.0.min(y.1)),
            px(x.0.max(x.1)),
            px(y.0.max(y.1)),
        );
        self.fitted |= room.contains_rect(drawn);
    }

    /// 垫着一个控件时到了以后能画到哪：它四周留出冲过头的那一点，不伸到滚动条、窗口边上。
    fn room(&self) -> Option<Rect> {
        let (_, goal) = self.goal?;
        let margin = (OVERSHOOT_ROOM * self.unit).round() as i32;
        (self.stage == Stage::Settle && self.target.is_some()).then(|| goal.rect.inset(-margin))
    }

    /// 只画在这里面：到了以后是目标露出来的那块，路上是整个窗口。按目标这一帧在哪算，滚动时不落后一帧。
    fn clip(&self) -> Rect {
        match self.room() {
            Some(room) if self.fitted => self.goal_clip.intersect(room),
            _ => self.window,
        }
    }

    fn roam_is_still(&self) -> bool {
        self.x.is_settled()
            && self.y.is_settled()
            && self.radius.is_settled()
            && self.fill.is_settled()
            && self.shown.is_settled()
    }

    /// 还要推：在走、在等着回去。
    pub(crate) fn is_running(&self) -> bool {
        self.lingering.is_some()
            || !self.roam_is_still()
            || self.park.as_ref().is_some_and(|park| {
                !(park.x.is_settled() && park.y.is_settled() && park.shown.is_settled())
            })
    }

    /// 这一帧那一圈多宽（单位）：垫满了几成按这一块现在的大小算，垫满就是 [`SOLID`]。
    fn ring(&self) -> f64 {
        let fill = self.fill.value().clamp(0.0, 1.0);
        if fill >= 1.0 {
            return SOLID;
        }
        let half = solid((self.x.edges(), self.y.edges()));
        self.ring_width + (half - self.ring_width).max(0.0) * fill
    }

    /// 这一帧的样子。
    pub(crate) fn look(&self) -> Option<Look> {
        let unit = self.unit;
        let park = self.park.as_ref().map(|park| {
            shape(
                (park.x.edges(), park.y.edges()),
                park.radius,
                SOLID,
                unit,
                park.clip,
            )
        });
        let roam = (self.stage != Stage::Home && self.shown.value() > 0.001).then(|| {
            shape(
                (self.x.edges(), self.y.edges()),
                self.radius.value(),
                self.ring(),
                unit,
                self.clip(),
            )
        });
        let strength =
            |shown: &Spring| (shown.value().clamp(0.0, 1.0) as f32 * 64.0).round() / 64.0;
        (park.is_some() || roam.is_some()).then(|| Look {
            park,
            roam,
            park_shown: self.park.as_ref().map_or(0.0, |park| strength(&park.shown)),
            shown: strength(&self.shown),
        })
    }
}

/// 左右、上下两段（单位）。
type Span2 = ((f64, f64), (f64, f64));

fn units(rect: Rect, unit: f64) -> Span2 {
    let to_units = |value: i32| f64::from(value) / unit;
    (
        (to_units(rect.x), to_units(rect.right())),
        (to_units(rect.y), to_units(rect.bottom())),
    )
}

/// 按单位的两段画成物理像素的一块：取整到 1/4 像素，没动到看得出的地方就不重画；挤短时两头交错一点的
/// 按交错前的顺序画。那一圈宽过这一块的一半就是垫满。
fn shape((x, y): Span2, radius: f64, ring: f64, unit: f64, clip: Rect) -> Shape {
    let px = |value: f64| ((value * unit) as f32 * 4.0).round() / 4.0;
    let edges = [
        px(x.0.min(x.1)),
        px(y.0.min(y.1)),
        px(x.0.max(x.1)),
        px(y.0.max(y.1)),
    ];
    let shortest = (edges[2] - edges[0]).min(edges[3] - edges[1]).max(0.0);
    // 一圈的宽落在整像素上：边停稳以后描边能查角上的覆盖率表，不逐像素算；一像素一档地变宽变窄看不出跳。
    let ring = ((ring.max(0.0) * unit) as f32).round();
    Shape {
        edges,
        radius: px(radius.max(0.0)).min(shortest / 2.0),
        ring: (2.0 * ring < shortest).then_some(ring),
        clip,
    }
}

/// 垫满 `x`×`y` 这一块要多宽的一圈（单位）：短的那边的一半。
fn solid((x, y): Span2) -> f64 {
    ((x.1 - x.0).abs().min((y.1 - y.0).abs()) / 2.0).max(0.0)
}

fn middle(span: (f64, f64)) -> f64 {
    (span.0 + span.1) / 2.0
}

/// 两块挨得近：一个方向上大半重合，另一个方向上隔得不远。
fn near(a: Span2, b: Span2) -> bool {
    let overlap = |a: (f64, f64), b: (f64, f64)| {
        let shared = a.1.min(b.1) - a.0.max(b.0);
        shared >= 0.5 * (a.1 - a.0).min(b.1 - b.0)
    };
    let gap = |a: (f64, f64), b: (f64, f64)| (a.0.max(b.0) - a.1.min(b.1)).max(0.0);
    (overlap(a.0, b.0) && gap(a.1, b.1) <= NEAR_GAP)
        || (overlap(a.1, b.1) && gap(a.0, b.0) <= NEAR_GAP)
}
