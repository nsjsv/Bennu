//! 个性化：圆角收没了（直角）时容器、悬停底都是直角，控件照样画对；应用关了动画时点一下、按一下键一帧就停。
//! 每一帧照样核对按区域画的和整窗重画的一样（见 [`super::harness`]）。

use tondo::{InputEvent, Key, KeyInput, Modifiers};

use super::harness::Harness;
use crate::{
    button, column, container, item, nav, row, scroll, segmented, select, switch, text, text_input,
    App, Corner, Element, Icon, Radii, Theme, Tone, WindowId, MAIN_WINDOW,
};

const WIDTH: u32 = 560;
const HEIGHT: u32 = 360;

struct Looks {
    roundness: f32,
    animations: bool,
    place: usize,
    on: bool,
    view: usize,
    name: String,
}

impl Looks {
    fn new(roundness: f32, animations: bool) -> Self {
        Self {
            roundness,
            animations,
            place: 0,
            on: false,
            view: 0,
            name: String::new(),
        }
    }
}

impl App for Looks {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let entries = (0..3).map(|index| (format!("第 {index} 项"), Icon::Home, index));
        let side = nav(self.place)
            .section("", entries)
            .on_select(|app: &mut Looks, place| app.place = place)
            .width(180.0);
        let page = column![
            container(text("卡片"))
                .padding(12)
                .background(Tone::Raised)
                .corner(Corner::Card),
            button("按钮").on_press(|_: &mut Looks| {}),
            switch("开关", self.on).on_toggle(|app: &mut Looks, on| app.on = on),
            segmented(["列表", "图标"], self.view)
                .on_select(|app: &mut Looks, view| app.view = view),
            select(["甲", "乙"], 0).on_select(|_: &mut Looks, _| {}),
            text_input(self.name.as_str()).on_change(|app: &mut Looks, name| app.name = name),
            item(text("能点的一行")).on_press(|_: &mut Looks| {}),
        ]
        .gap(8.0)
        .padding(12);
        row![side, container(scroll(page)).background(Tone::Card)].into()
    }

    fn theme(&self) -> Theme {
        Theme {
            radius: Radii::default().scaled(self.roundness),
            ..Theme::light()
        }
    }

    fn animations(&self) -> bool {
        self.animations
    }
}

fn looks(roundness: f32, animations: bool) -> Harness<Looks> {
    let mut harness = Harness::new(Looks::new(roundness, animations), WIDTH, HEIGHT);
    harness.settle();
    harness
}

fn tab(harness: &mut Harness<Looks>) {
    harness.send(InputEvent::Key(KeyInput {
        key: Key::Tab,
        text: None,
        modifiers: Modifiers::default(),
    }));
}

/// 卡片左上角那个像素：是卡片自己的颜色（直角），还是底下纸的颜色（圆角切掉了）。卡片在页的左上角，
/// 字离它的边 12。
fn corner_is_filled(harness: &Harness<Looks>) -> bool {
    let card = harness.bounds_at(184.0 + 12.0, 16.0);
    let middle = harness.pixel(card.x + card.width / 2, card.y + card.height / 2);
    harness.pixel(card.x, card.y) == middle
}

#[test]
fn square_corners_paint_square_and_everything_still_draws_right() {
    let mut round = looks(1.0, true);
    assert!(!corner_is_filled(&round), "照常是圆角");
    let mut square = looks(0.0, true);
    assert!(corner_is_filled(&square), "直角");
    // 点一点、Tab 走一遍：悬停底包着控件、跟着焦点走，每一帧照样核对（见 harness）。
    for harness in [&mut round, &mut square] {
        for _ in 0..8 {
            tab(harness);
            harness.settle();
        }
    }
    // Tab 到按钮上：包着它的那一圈在直角时也是直角，四个角上都垫着。
    tab(&mut square);
    square.settle();
    let ring = square.runtime.glow_rects(MAIN_WINDOW)[1].expect("悬停底在");
    let shade = square.pixel(ring.x, ring.y);
    let paper = square.pixel(ring.x - 3, ring.y + ring.height / 2);
    assert_ne!(shade, paper, "一圈的角上也垫着：{shade:?}");
}

/// 点一下开关以后画了几帧才停。
fn frames_after_a_click(harness: &mut Harness<Looks>) -> usize {
    let switch = harness
        .runtime
        .bounds_of::<crate::Choice<Looks>>(MAIN_WINDOW)[0];
    harness.click(
        f64::from(switch.right() - 20),
        f64::from(switch.y + switch.height / 2),
    );
    let mut frames = 0;
    while harness.wants_frame() && frames < 200 {
        harness.frame();
        frames += 1;
    }
    frames
}

#[test]
fn with_animations_off_a_change_lands_at_once() {
    let mut harness = looks(1.0, false);
    let still = frames_after_a_click(&mut harness);
    assert!(harness.runtime.app().on);
    assert!(
        still <= 3,
        "关了动画：几帧就停（按下、弹回各一帧）：{still}"
    );
    // 应用把动画开回来：又照常动。
    harness.change(|app| app.animations = true);
    harness.settle();
    let moving = frames_after_a_click(&mut harness);
    assert!(!harness.runtime.app().on);
    assert!(moving > 10, "开着动画：圆钮滑过去、弹一下：{moving}");
}

/// 指针停在按钮上时换圆角：包着它的那一圈跟着变，不用把指针挪开再放回来（2026-12-14 用户：「我切换圆角的时候，
/// 鼠标悬浮高亮不会跟随一起切换」）。
#[test]
fn the_hover_ring_follows_a_roundness_change_in_place() {
    let mut harness = looks(1.0, true);
    let button = harness
        .runtime
        .bounds_of::<crate::Button<Looks>>(MAIN_WINDOW)[0];
    harness.point_at(
        None,
        f64::from(button.x + button.width / 2),
        f64::from(button.y + button.height / 2),
    );
    harness.settle();
    let ring = harness.runtime.glow_rects(MAIN_WINDOW)[1].expect("悬停底包着按钮");
    let corner = |harness: &Harness<Looks>| harness.pixel(ring.x, ring.y);
    let paper = harness.pixel(ring.x - 3, ring.y + ring.height / 2);
    assert_eq!(corner(&harness), paper, "圆角时那一圈的角上是空的");
    harness.change(|app| app.roundness = 0.0);
    harness.settle();
    assert_ne!(
        corner(&harness),
        paper,
        "换成直角，指针没动那一圈也跟着变直角"
    );
}
