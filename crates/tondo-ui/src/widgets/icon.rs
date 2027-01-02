//! 线条图标：在 24×24 的格子上画，按图标框缩放，任何大小、缩放下都清楚。还有单独的图标和
//! 图标按钮。

use std::rc::Rc;

use tondo::{
    accesskit, Color, Painter, PointerButton, PointerShape, Rect, Spring, SpringParams, Svg,
};

use super::press::{hand, Pressable, PRESS_REACH};
use crate::element::{hash_key, Element};
use crate::glow::Spot;
use crate::theme::{Theme, Tone};
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{
    newer, AccessCx, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx, Pressed,
    Status, Widget,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Icon {
    Home,
    Desktop,
    Document,
    Download,
    Image,
    Music,
    Video,
    Trash,
    Drive,
    Usb,
    Widgets,
    Plus,
    Close,
    ChevronDown,
    ChevronRight,
    More,
    Search,
    Check,
    Theme,
    /// 设置：三根滑杆。
    Settings,
    /// 用网格显示：四个方块。
    Grid,
    /// 用列表显示：三行。
    Rows,
    /// 标题栏的最小化：一横。
    Minimize,
    /// 标题栏的最大化：一个方框。
    Maximize,
    /// 标题栏的还原（已经最大化了）：叠着的两个方框。
    Restore,
    /// 应用自己的单色图标（程序自带的 SVG，比如整套线条图标）：只用它的透明度，按图标的颜色上色，和上面
    /// 这些画的一样跟着主题、悬停、禁用变色。
    Svg(Svg),
}

/// 线宽（格子单位）。
const STROKE: f32 = 1.85;

struct Pen<'a, 'b> {
    painter: &'a mut Painter<'b>,
    origin: (f32, f32),
    unit: f32,
    color: Color,
}

impl Pen<'_, '_> {
    fn point(&self, (x, y): (f32, f32)) -> (f32, f32) {
        (self.origin.0 + x * self.unit, self.origin.1 + y * self.unit)
    }

    fn line(&mut self, points: &[(f32, f32)]) {
        let points: Vec<(f32, f32)> = points.iter().map(|&point| self.point(point)).collect();
        self.painter
            .draw_polyline(&points, STROKE * self.unit, self.color);
    }

    /// 圆角矩形的轮廓，圆角用几段折线逼近（图标这么小看不出来）。
    fn rounded(&mut self, x: f32, y: f32, width: f32, height: f32, radius: f32) {
        let mut points = Vec::with_capacity(24);
        let corners = [
            (x + width - radius, y + radius, -90.0_f32),
            (x + width - radius, y + height - radius, 0.0),
            (x + radius, y + height - radius, 90.0),
            (x + radius, y + radius, 180.0),
        ];
        for (center_x, center_y, start) in corners {
            for step in 0..=4 {
                let angle = (start + step as f32 * 22.5).to_radians();
                points.push((
                    center_x + radius * angle.cos(),
                    center_y + radius * angle.sin(),
                ));
            }
        }
        points.push(points[0]);
        self.line(&points);
    }

    fn circle(&mut self, center: (f32, f32), radius: f32) {
        let center = self.point(center);
        self.painter
            .stroke_circle(center, radius * self.unit, STROKE * self.unit, self.color);
    }

    fn dot(&mut self, center: (f32, f32), radius: f32) {
        let center = self.point(center);
        self.painter
            .fill_circle(center, radius * self.unit, self.color);
    }
}

/// 在 `frame` 里画一个图标（按短边缩放）。同一种图标、同样大小只算一次线条，之后只换颜色。
pub(crate) fn draw_icon(painter: &mut Painter, icon: &Icon, frame: Rect, color: Color) {
    draw_turned_icon(painter, icon, frame, 0.0, color);
}

/// 同 [`draw_icon`]，绕 `frame` 的中心顺时针转 `turn`（弧度）。
pub(super) fn draw_turned_icon(
    painter: &mut Painter,
    icon: &Icon,
    frame: Rect,
    turn: f32,
    color: Color,
) {
    let size = (frame.width, frame.height);
    let key = match icon {
        Icon::Svg(svg) => crate::element::hash_key(&(svg.identity(), size)),
        drawn => crate::element::hash_key(&(std::mem::discriminant(drawn), size)),
    };
    painter.draw_cached_turned(key, frame, turn, color, |scratch, local| match icon {
        Icon::Svg(svg) => {
            let image = svg.render(local.width as u32, local.height as u32);
            scratch.draw_image(&image, (local.x, local.y), local, 0.0);
        }
        drawn => draw_strokes(scratch, drawn, local, Color::hex(0xffffff)),
    });
}

fn draw_strokes(painter: &mut Painter, icon: &Icon, frame: Rect, color: Color) {
    let unit = frame.width.min(frame.height) as f32 / 24.0;
    let mut pen = Pen {
        painter,
        origin: (frame.x as f32, frame.y as f32),
        unit,
        color,
    };
    match icon {
        // 应用的 SVG 图标在 `draw_icon` 里按图画，不走线条。
        Icon::Svg(_) => {}
        Icon::Home => {
            pen.line(&[(3.0, 10.5), (12.0, 3.5), (21.0, 10.5)]);
            pen.line(&[(5.5, 9.0), (5.5, 20.0), (18.5, 20.0), (18.5, 9.0)]);
            pen.line(&[(10.0, 20.0), (10.0, 14.5), (14.0, 14.5), (14.0, 20.0)]);
        }
        Icon::Desktop => {
            pen.rounded(3.0, 4.0, 18.0, 12.0, 2.5);
            pen.line(&[(12.0, 16.0), (12.0, 20.0)]);
            pen.line(&[(8.0, 20.0), (16.0, 20.0)]);
        }
        Icon::Document => {
            pen.line(&[
                (14.0, 3.0),
                (6.0, 3.0),
                (6.0, 21.0),
                (19.0, 21.0),
                (19.0, 8.0),
                (14.0, 3.0),
            ]);
            pen.line(&[(14.0, 3.0), (14.0, 8.0), (19.0, 8.0)]);
            pen.line(&[(9.0, 13.0), (16.0, 13.0)]);
            pen.line(&[(9.0, 17.0), (14.0, 17.0)]);
        }
        Icon::Download => {
            pen.line(&[(12.0, 3.5), (12.0, 15.0)]);
            pen.line(&[(7.0, 10.0), (12.0, 15.0), (17.0, 10.0)]);
            pen.line(&[(5.0, 20.0), (19.0, 20.0)]);
        }
        Icon::Image => {
            pen.rounded(3.0, 4.0, 18.0, 16.0, 2.5);
            pen.line(&[
                (3.5, 17.0),
                (8.5, 12.0),
                (13.0, 16.0),
                (15.5, 13.5),
                (20.5, 18.0),
            ]);
            pen.circle((15.5, 8.8), 1.6);
        }
        Icon::Music => {
            pen.circle((7.5, 17.5), 2.5);
            pen.circle((16.5, 15.5), 2.5);
            pen.line(&[(10.0, 17.5), (10.0, 5.5), (19.0, 3.5), (19.0, 15.5)]);
        }
        Icon::Video => {
            pen.rounded(2.5, 6.0, 14.0, 12.0, 2.5);
            pen.line(&[(16.5, 10.5), (21.5, 7.5), (21.5, 16.5), (16.5, 13.5)]);
        }
        Icon::Trash => {
            pen.line(&[(3.5, 6.5), (20.5, 6.5)]);
            pen.line(&[(9.0, 6.5), (9.0, 4.0), (15.0, 4.0), (15.0, 6.5)]);
            pen.line(&[(5.5, 6.5), (6.5, 20.5), (17.5, 20.5), (18.5, 6.5)]);
            pen.line(&[(10.0, 10.5), (10.0, 16.5)]);
            pen.line(&[(14.0, 10.5), (14.0, 16.5)]);
        }
        Icon::Drive => {
            pen.rounded(2.5, 7.0, 19.0, 10.0, 3.0);
            pen.dot((17.0, 12.0), 1.25);
            pen.line(&[(6.0, 12.0), (11.0, 12.0)]);
        }
        Icon::Usb => {
            pen.rounded(8.0, 3.0, 8.0, 6.0, 1.5);
            pen.rounded(6.0, 9.0, 12.0, 12.0, 3.0);
        }
        Icon::Widgets => {
            pen.rounded(3.5, 3.5, 7.5, 7.5, 2.0);
            pen.rounded(13.0, 3.5, 7.5, 7.5, 2.0);
            pen.rounded(3.5, 13.0, 7.5, 7.5, 2.0);
            pen.circle((16.75, 16.75), 3.75);
        }
        Icon::Plus => {
            pen.line(&[(12.0, 5.0), (12.0, 19.0)]);
            pen.line(&[(5.0, 12.0), (19.0, 12.0)]);
        }
        Icon::Close => {
            pen.line(&[(6.5, 6.5), (17.5, 17.5)]);
            pen.line(&[(17.5, 6.5), (6.5, 17.5)]);
        }
        Icon::Minimize => pen.line(&[(6.5, 12.0), (17.5, 12.0)]),
        Icon::Maximize => pen.rounded(6.5, 6.5, 11.0, 11.0, 1.5),
        Icon::Restore => {
            pen.rounded(5.5, 8.5, 10.0, 10.0, 1.5);
            pen.line(&[
                (8.5, 8.5),
                (8.5, 7.0),
                (10.0, 5.5),
                (17.0, 5.5),
                (18.5, 7.0),
            ]);
            pen.line(&[(18.5, 7.0), (18.5, 14.0), (17.0, 15.5), (15.5, 15.5)]);
        }
        Icon::ChevronDown => pen.line(&[(6.0, 9.5), (12.0, 15.5), (18.0, 9.5)]),
        Icon::ChevronRight => pen.line(&[(9.5, 6.0), (15.5, 12.0), (9.5, 18.0)]),
        Icon::More => {
            for x in [6.0, 12.0, 18.0] {
                pen.dot((x, 12.0), 1.7);
            }
        }
        Icon::Search => {
            pen.circle((10.5, 10.5), 6.5);
            pen.line(&[(15.5, 15.5), (20.5, 20.5)]);
        }
        Icon::Check => pen.line(&[(5.0, 12.5), (10.0, 17.5), (19.5, 7.0)]),
        Icon::Settings => {
            for (y, knob) in [(6.5, 15.0), (12.0, 8.5), (17.5, 13.5)] {
                pen.line(&[(4.0, y), (20.0, y)]);
                pen.dot((knob, y), 2.6);
            }
        }
        Icon::Grid => {
            for (x, y) in [(4.5, 4.5), (13.5, 4.5), (4.5, 13.5), (13.5, 13.5)] {
                let (right, bottom) = (x + 6.0, y + 6.0);
                pen.line(&[(x, y), (right, y), (right, bottom), (x, bottom), (x, y)]);
            }
        }
        Icon::Rows => {
            for y in [6.5, 12.0, 17.5] {
                pen.dot((5.5, y), 1.6);
                pen.line(&[(9.5, y), (19.5, y)]);
            }
        }
        Icon::Theme => {
            pen.circle((12.0, 12.0), 8.0);
            let center = pen.point((12.0, 12.0));
            let radius = 8.0 * unit;
            let left_half =
                Rect::from_edges(frame.x, frame.y, center.0.round() as i32, frame.bottom());
            pen.painter
                .clipped(left_half)
                .fill_circle(center, radius, color);
        }
    }
}

/// 一个图标。
#[derive(Clone, Debug, PartialEq)]
pub struct IconView {
    icon: Icon,
    /// 边长（逻辑像素）。
    size: f32,
    tone: Tone,
    /// 不跟主题的颜色（文件夹设的颜色、标签色）：设了就不用 `tone`。
    color: Option<Color>,
}

pub fn icon(icon: Icon) -> IconView {
    IconView {
        icon,
        size: 20.0,
        tone: Tone::Text,
        color: None,
    }
}

impl IconView {
    pub fn size(mut self, logical: f32) -> Self {
        self.size = logical;
        self
    }

    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    /// 画成这个颜色，不跟主题（用户给文件夹设的颜色、标签色）。能跟主题的用 [`Self::tone`]。
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }
}

impl<S: 'static> Widget<S> for IconView {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: IconView = newer(newer_widget);
        let change =
            Change::layout_if(&self.size, &incoming.size) | Change::paint_if(self, &incoming);
        *self = incoming;
        change
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let side = cx.px(self.size).round();
        constraints.fit(Frame::default(), Extent::new(side, side), cx.scale())
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        // 给的地方比边长小（行比图标矮）时缩小放进去：画在范围外面的那截会被裁掉。
        let bounds = cx.bounds;
        let side = (cx.px(self.size).round() as i32)
            .min(bounds.width)
            .min(bounds.height);
        let frame = Rect::new(
            bounds.x + (bounds.width - side) / 2,
            bounds.y + (bounds.height - side) / 2,
            side,
            side,
        );
        let color = self
            .color
            .unwrap_or_else(|| cx.theme.palette.tone(self.tone));
        draw_icon(painter, &self.icon, frame, color);
    }
}

crate::into_element!(IconView);

/// 点了以后做的事。
pub(crate) enum Press<S> {
    /// 改应用状态。
    App(Rc<dyn Fn(&mut S)>),
    /// 标题栏的按钮：按窗口管理器给的状态最小化、最大化或还原。
    Minimize,
    ToggleMaximized,
    /// 关这个按钮所在的窗口：和窗口管理器的关闭一样交给 [`crate::App::close`]。
    CloseWindow,
}

// 派生的要 `S: Clone`，应用状态不必能克隆。
impl<S> Clone for Press<S> {
    fn clone(&self) -> Self {
        match self {
            Self::App(action) => Self::App(Rc::clone(action)),
            Self::Minimize => Self::Minimize,
            Self::ToggleMaximized => Self::ToggleMaximized,
            Self::CloseWindow => Self::CloseWindow,
        }
    }
}

impl<S> Press<S> {
    fn run(&self, cx: &mut EventCx<'_, S>) {
        match self {
            Self::App(action) => cx.update(|app| action(app)),
            Self::Minimize => cx.minimize_window(),
            Self::ToggleMaximized => cx.toggle_maximized(),
            Self::CloseWindow => cx.close_window(),
        }
    }
}

/// 只有图标的方形按钮：平时没有底，悬停时垫上悬停底（窗口那一块，浮层里自己画），按下时浮出一层淡底。
pub struct IconButton<S: 'static> {
    icon: Icon,
    /// 盖住图标的一样；交给树以后就空了，盖没盖着看 `pictured`。
    picture: Option<Element<S>>,
    pictured: bool,
    /// 第几次盖上：淡到一半又盖上时是新的一个，正在淡掉的那个停住不动了。
    covering: u32,
    /// 图标露出几成：盖着时是 0。
    bare: Spring,
    /// 刚换下来的图标，和新图标浮现了几成（0 → 1）。
    replaced: Option<(Icon, Spring)>,
    weight: Weight,
    /// 关窗口这种不可挽回的：悬停时浮出警示色。
    destructive: bool,
    /// 切换按钮开着（正在从手机接收这类开了就一直在做的）：垫一块强调色的淡底。
    toggled: bool,
    ground: Ground,
    /// 开着的样子显出来几成：开、关都化过去。
    lit: Spring,
    /// 按下去的那件事还在做（刷新这一轮还没完）：图标一直转，点不了。
    busy: bool,
    /// 图标转到第几圈的哪儿（0..1）：忙完了接着转到正位才停，不一下跳回去。
    turned: f64,
    on_press: Option<Press<S>>,
    pressable: Pressable,
}

/// 按钮在它那一块里多要紧。
#[derive(Clone, Copy, PartialEq)]
enum Weight {
    Regular,
    /// 最要紧的那个（播放）：强调色的圆，比别的大一圈。
    Prominent,
    /// 附带的（小标题旁的「+」、一行里的箭头）：小一圈，平时颜色淡，指针停上来才和字一样亮。
    Minor,
}

/// 开着时垫在底下的那块谁画。
#[derive(Clone, Copy, PartialEq)]
enum Ground {
    Own,
    /// 它在的那一排画：换了选着的滑过去。
    Row,
}

/// 忙着时图标转一圈多久（秒）。
const SPIN: f64 = 1.0;
/// 按钮上的图标多大，盖住它的（[`IconButton::picture`]）也照这个大小画（逻辑像素）。
pub const BUTTON_ICON: f32 = 20.0;
/// 强调色的圆钮多大，上面的图标多大（逻辑像素）。
const PROMINENT: f32 = 48.0;
const PROMINENT_FACE: f32 = 24.0;
/// 小一圈的按钮多大，上面的图标多大（逻辑像素）。
const MINOR: f32 = 26.0;
const MINOR_FACE: f32 = 16.0;
/// 按不了时盖住图标的淡成多少（线条图标换成淡的颜色，它不能上色）。
const PICTURE_UNAVAILABLE: f32 = 0.45;

pub fn icon_button<S: 'static>(icon: Icon) -> IconButton<S> {
    IconButton {
        icon,
        picture: None,
        pictured: false,
        covering: 0,
        bare: Spring::new(1.0, SpringParams::FADE),
        replaced: None,
        weight: Weight::Regular,
        destructive: false,
        toggled: false,
        ground: Ground::Own,
        lit: Spring::new(0.0, SpringParams::FADE),
        busy: false,
        turned: 0.0,
        on_press: None,
        pressable: Pressable::new(),
    }
}

impl<S: 'static> IconButton<S> {
    pub fn on_press(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_press = Some(Press::App(Rc::new(action)));
        self
    }

    /// 图标换成应用自己画的（用户给按钮选的图标），[`BUTTON_ICON`] 见方：不上色，按不了时淡一些。
    pub fn picture(mut self, picture: impl Into<Element<S>>) -> Self {
        self.picture = Some(picture.into());
        self.pictured = true;
        self.bare = Spring::new(0.0, SpringParams::FADE);
        self
    }

    pub(crate) fn pressing(mut self, press: Press<S>) -> Self {
        self.on_press = Some(press);
        self
    }

    /// 悬停时浮出警示色（关窗口、删除）。
    pub fn danger(mut self) -> Self {
        self.destructive = true;
        self
    }

    /// 画成强调色的圆，大一圈：一块里只有一个最要紧的按钮时用（播放）。
    pub fn prominent(mut self) -> Self {
        self.weight = Weight::Prominent;
        self
    }

    /// 小一圈、淡一些：侧栏小标题旁的「+」、一行里的箭头这些附带的。
    pub fn small(mut self) -> Self {
        self.weight = Weight::Minor;
        self
    }

    fn bare_share(&self) -> f32 {
        self.bare.value().clamp(0.0, 1.0) as f32
    }

    /// 按得了，或者正忙着：照常的颜色。
    fn available(&self) -> bool {
        self.on_press.is_some() || self.busy
    }

    /// 按钮上的图标多大（逻辑像素）。
    fn face_edge(&self) -> f32 {
        match self.weight {
            Weight::Regular => BUTTON_ICON,
            Weight::Prominent => PROMINENT_FACE,
            Weight::Minor => MINOR_FACE,
        }
    }

    /// 当切换按钮用：`on` 时垫一块强调色的淡底，读屏软件念「按下」。
    pub fn toggled(mut self, on: bool) -> Self {
        self.toggled = on;
        self.lit.jump_to(f64::from(u8::from(on)));
        self
    }

    /// 挨着的几个里选一个（[`crate::choice_row`]、[`crate::OverflowRow::chosen`]），`on` 是选着它：和 [`Self::toggled`] 一样，
    /// 只是底下那块由那一排画，从一个滑到另一个。
    pub fn chosen_in_row(mut self, on: bool) -> Self {
        self.ground = Ground::Row;
        self.toggled(on)
    }

    /// 按了以后的事还在做：图标照常的颜色一直转，点不了，读屏软件念「忙」。不再给它 `on_press`。
    pub fn busy(mut self) -> Self {
        self.busy = true;
        self.on_press = None;
        self
    }
}

impl<S: 'static> Widget<S> for IconButton<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: IconButton<S> = newer(newer_widget);
        let enabled = |button: &IconButton<S>| button.on_press.is_some();
        let looks = |button: &IconButton<S>| {
            (
                button.icon.clone(),
                button.destructive,
                button.toggled,
                enabled(button),
                button.busy,
            )
        };
        let mut change = Change::paint_if(&looks(self), &looks(&incoming));
        // 开没开读屏软件也要知道；忙不忙还要转起来或者转到正位。
        if self.toggled != incoming.toggled {
            self.lit.set_target(incoming.lit.target());
            change |= Change::ACCESS | Change::ANIMATE;
        }
        if self.busy != incoming.busy {
            change |= Change::ACCESS | Change::ANIMATE;
        }
        // 图标换图标（播放变暂停）淡过去，不硬切。
        if self.icon != incoming.icon {
            let mut shown = Spring::new(0.0, SpringParams::FADE);
            shown.set_target(1.0);
            self.replaced = Some((self.icon.clone(), shown));
            change |= Change::ANIMATE;
        }
        if self.pictured != incoming.pictured {
            self.bare.set_target(incoming.bare.target());
            self.covering += u32::from(incoming.pictured);
            change |= Change::ANIMATE;
        }
        // 盖着的那一样浓淡在排版时给。
        if incoming.pictured && enabled(self) != enabled(&incoming) {
            change |= Change::LAYOUT;
        }
        if self.weight != incoming.weight {
            change |= Change::LAYOUT | Change::PAINT;
        }
        self.icon = incoming.icon;
        self.picture = incoming.picture;
        self.pictured = incoming.pictured;
        self.weight = incoming.weight;
        self.destructive = incoming.destructive;
        self.toggled = incoming.toggled;
        self.ground = incoming.ground;
        self.busy = incoming.busy;
        self.on_press = incoming.on_press;
        change
    }

    fn reach(&self) -> f32 {
        PRESS_REACH
    }

    /// 拿掉的那一样留到淡完：没盖过的按钮一个子控件都没有。
    fn children(&mut self, _app: &S) -> Children<S> {
        let picture = self.picture.take();
        let leaving = picture.is_none() && self.bare.value() < 1.0;
        Children::Lingering {
            now: picture
                .into_iter()
                .map(|each| each.key(self.covering))
                .collect(),
            gone: leaving
                .then(|| hash_key(&self.covering))
                .into_iter()
                .collect(),
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let side = match self.weight {
            Weight::Regular => cx.theme().control_height,
            Weight::Prominent => PROMINENT,
            Weight::Minor => MINOR,
        } * cx.scale();
        let own = constraints.fit(Frame::default(), Extent::new(side, side), cx.scale());
        let face = cx.px(self.face_edge()).round();
        let available = match self.available() {
            true => 1.0,
            false => PICTURE_UNAVAILABLE,
        };
        for picture in cx.children() {
            cx.fade(picture, (1.0 - self.bare_share()) * available);
            let extent = cx.measure(picture, Constraints::new(face, face));
            cx.place(
                picture,
                ((own.width - extent.width) / 2.0).round(),
                ((own.height - extent.height) / 2.0).round(),
            );
        }
        own
    }

    fn hover_spot(&self, bounds: Rect, scale: f32, theme: &Theme) -> Option<Spot> {
        self.on_press.as_ref().map(|_| match self.weight {
            // 自己有底色的，悬停底包在外面。
            Weight::Prominent => Spot::wrapping(bounds, bounds.height as f32 / 2.0, scale),
            Weight::Regular | Weight::Minor => Spot::filling(bounds, theme.radius.control, scale),
        })
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let (bounds, palette) = (cx.bounds, &cx.theme.palette);
        let hover = self.pressable.hover_amount();
        // 窗口那一块悬停底垫着时不再自己画悬停的底，按下的那一层照画。
        let hover_layer = if cx.glow_covers_hover() { 0.0 } else { hover };
        let press = self.pressable.press_amount();
        let prominent = self.weight == Weight::Prominent;
        let radius = match prominent {
            true => bounds.height as f32 / 2.0,
            false => cx.px(cx.theme.radius.control),
        };
        let scale = self.pressable.scale(bounds, cx.scale);
        if prominent {
            let fill = match self.on_press {
                Some(_) => palette.accent,
                None => palette.accent.faded(PICTURE_UNAVAILABLE),
            };
            painter.fill_rounded_rect_scaled(bounds, radius, (scale, scale), fill);
        }
        let lit = self.lit.value().clamp(0.0, 1.0) as f32;
        if lit > 0.0 && self.ground == Ground::Own {
            let ground = palette.accent_soft.faded(lit);
            painter.fill_rounded_rect_scaled(bounds, radius, (scale, scale), ground);
        }
        let layer = match self.destructive {
            true => palette.danger_soft.faded(hover_layer.max(press)),
            false => palette.state_layer(0.08 * hover_layer + 0.08 * press),
        };
        if layer.a > 0.0 {
            painter.fill_rounded_rect_scaled(bounds, radius, (scale, scale), layer);
        }
        let bare = self.bare_share();
        if bare == 0.0 {
            return;
        }
        let side = cx.px(self.face_edge()).round() as i32;
        let frame = Rect::new(
            bounds.x + (bounds.width - side) / 2,
            bounds.y + (bounds.height - side) / 2,
            side,
            side,
        );
        let color = match (self.available(), self.destructive) {
            _ if prominent => palette.on_accent,
            (false, _) => palette.faint,
            (true, true) => palette.text.mix(palette.danger, hover),
            (true, false) => {
                let unlit = match self.weight {
                    Weight::Minor => palette.muted.mix(palette.text, hover),
                    Weight::Regular | Weight::Prominent => palette.text,
                };
                unlit.mix(palette.on_accent_soft, lit)
            }
        };
        let color = color.faded(bare);
        let turn = (self.turned * std::f64::consts::TAU) as f32;
        let Some((old, shown)) = &self.replaced else {
            draw_turned_icon(painter, &self.icon, frame, turn, color);
            return;
        };
        let shown = shown.value().clamp(0.0, 1.0) as f32;
        draw_turned_icon(painter, old, frame, turn, color.faded(1.0 - shown));
        draw_turned_icon(painter, &self.icon, frame, turn, color.faded(shown));
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let Some(press) = self.on_press.clone() else {
            return Status::Ignored;
        };
        match event {
            Event::PointerPressed {
                button: PointerButton::Primary,
                ..
            } => {
                self.pressable.press();
                cx.capture_pointer();
                Status::Handled
            }
            Event::PointerReleased {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                if self.pressable.release() && cx.bounds().contains(*x, *y) {
                    press.run(cx);
                }
                Status::Handled
            }
            Event::Activate(Pressed::Itself) => {
                self.pressable.tap();
                press.run(cx);
                Status::Handled
            }
            Event::Hovered(inside) => {
                self.pressable.hover(*inside);
                Status::Ignored
            }
            Event::ShowFocus(shown) => {
                self.pressable.show_focus(*shown);
                Status::Ignored
            }
            _ => Status::Ignored,
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let mut animation = self.pressable.animate(seconds);
        if let Some((_, shown)) = &mut self.replaced {
            shown.step(seconds);
            if shown.is_settled() {
                self.replaced = None;
            }
            animation.change |= Change::PAINT;
            animation.running |= self.replaced.is_some();
        }
        if !self.bare.is_settled() {
            self.bare.step(seconds);
            animation.change |= Change::LAYOUT | Change::PAINT;
            animation.running |= !self.bare.is_settled();
        }
        if !self.lit.is_settled() {
            self.lit.step(seconds);
            animation.change |= Change::PAINT;
            animation.running |= !self.lit.is_settled();
        }
        if self.busy || self.turned > 0.0 {
            let turned = self.turned + seconds / SPIN;
            // 忙着就一圈圈接着转；忙完了转满这一圈停在正位。
            self.turned = match self.busy {
                true => turned.fract(),
                false if turned >= 1.0 => 0.0,
                false => turned,
            };
            animation.change |= Change::PAINT;
            animation.running = true;
            animation.ambient |= self.busy;
        }
        animation
    }

    fn pointer_shape(&self) -> PointerShape {
        hand(self.on_press.is_some())
    }

    /// 标题栏的窗口按钮不拿焦点：Tab 不在它们上面停，关窗口有快捷键。
    fn focusable(&self) -> bool {
        matches!(self.on_press, Some(Press::App(_)))
    }

    /// 图标没有字：名字由外面包着的悬停提示给（[`Widget::accessible_name`]）。
    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<accesskit::Node> {
        let mut node = accesskit::Node::new(accesskit::Role::Button);
        match (&self.on_press, self.busy) {
            (_, true) => node.set_busy(),
            (Some(_), false) => node.add_action(accesskit::Action::Click),
            (None, false) => node.set_disabled(),
        }
        if self.toggled {
            node.set_toggled(accesskit::Toggled::True);
        }
        Some(node)
    }
}

crate::into_element!(generic IconButton);
