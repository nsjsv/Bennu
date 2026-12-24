//! 输入框的动画：光标滑到新位置、呼吸一阵后停在亮着；选中两头从光标往外展开、跟着键走；单行横着滚、删到末尾时字
//! 贴着右边；多行框一行行长高、缩矮；占位字、警示圈淡入淡出；打的字淡入、后面的字滑开、删掉的往下掉；回车框闪一下。
//! 看不见（没焦点）、换了排法、少动画时直接到位。每一帧照样核对两条不变量（见 [`super::harness`]）。

use std::time::Duration;

use tondo::{
    Application, CaretBlink, ImeInput, InputEvent, Key, KeyInput, Modifiers, Preedit, Rect, Size,
    SystemSettings, WindowState,
};

use super::harness::Harness;
use crate::widgets::text_input::{Probe, TypingProbe};
use crate::{column, text_area, text_input, App, Element, TextInput, WindowId, MAIN_WINDOW};

const WIDTH: u32 = 360;
const HEIGHT: u32 = 300;
/// 单行框的左上角在 (12, 12)，160 宽、40 高；字离左右边 14，光标 2 宽。
const SINGLE: (f64, f64) = (90.0, 32.0);
const ROOM: f32 = 160.0 - 2.0 * 14.0;
const CARET: f32 = 2.0;
/// 多行框在单行框下面隔 10。
const MULTI: (f64, f64) = (100.0, 80.0);

#[derive(Default)]
struct Form {
    name: String,
    note: String,
    invalid: bool,
    /// 单行框改过后面多一个按钮，框窄一截。
    confirm: bool,
    submitted: u32,
}

impl App for Form {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let button = match self.confirm && !self.name.is_empty() {
            true => 30.0,
            false => 0.0,
        };
        column![
            text_input(self.name.as_str())
                .placeholder("Name")
                .invalid(self.invalid)
                .width(160.0 - button)
                .on_change(|app: &mut Form, text| app.name = text)
                .on_submit(|app: &mut Form| app.submitted += 1),
            text_area(self.note.as_str()).on_change(|app: &mut Form, text| app.note = text),
        ]
        .gap(10.0)
        .padding(12)
        .into()
    }
}

fn harness_with(form: Form) -> Harness<Form> {
    let mut harness = Harness::new(form, WIDTH, HEIGHT);
    harness.settle();
    harness
}

fn harness() -> Harness<Form> {
    harness_with(Form::default())
}

/// 第几个输入框（0 单行、1 多行）这一帧的动画。
fn probe(harness: &Harness<Form>, index: usize) -> Probe {
    let tree = harness.tree();
    let id = tree.collect(|widget| widget.as_any().is::<TextInput<Form>>())[index];
    tree.widget(id)
        .as_any()
        .downcast_ref::<TextInput<Form>>()
        .expect("输入框")
        .probe()
}

fn press(harness: &mut Harness<Form>, key: Key, modifiers: Modifiers) {
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: None,
        modifiers,
    }));
}

fn typed(harness: &mut Harness<Form>, text: &str) {
    harness.send(InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some(text.into()),
        modifiers: Modifiers::default(),
    }));
}

fn shift() -> Modifiers {
    Modifiers {
        shift: true,
        ..Modifiers::default()
    }
}

/// 上一帧重画了多少像素。
fn repainted(harness: &Harness<Form>) -> i64 {
    harness.repainted().rects().iter().map(Rect::area).sum()
}

/// 在半路上：比起点更靠近终点，但还没到。
fn halfway(drawn: f32, from: f32, to: f32) -> bool {
    (drawn - from).abs() > 0.0 && (drawn - to).abs() > 0.0 && (drawn - from) * (to - drawn) > 0.0
}

#[test]
fn the_caret_slides_to_where_it_moved_and_lands_exactly_there() {
    let mut harness = harness();
    harness.click(SINGLE.0, SINGLE.1);
    typed(&mut harness, "hello");
    harness.settle();
    let (drawn, end) = probe(&harness, 0).caret[0];
    assert!(
        end > 20.0 && drawn == end,
        "停稳了画在目标上：{drawn} {end}"
    );
    press(&mut harness, Key::Home, Modifiers::default());
    // 输入法的候选框马上跟到光标要停的地方，不跟着滑。
    let ime = harness.runtime.text_cursor(MAIN_WINDOW).expect("有焦点");
    assert_eq!(ime.x, 12 + 14);
    harness.frames(1);
    let (drawn, target) = probe(&harness, 0).caret[0];
    assert_eq!(target, 0.0);
    assert!(halfway(drawn, end, target), "一帧以后在半路上：{drawn}");
    harness.frames(1);
    assert!(
        repainted(&harness) < 160 * 40 / 4,
        "滑着的时候只重画光标走过的那一条：{:?}",
        harness.repainted()
    );
    harness.settle();
    assert_eq!(probe(&harness, 0).caret[0], (0.0, 0.0));
}

#[test]
fn a_caret_out_of_sight_lands_without_flying() {
    let mut harness = harness();
    // 应用在别处改了值：没焦点，光标直接到新的末尾。
    harness.change(|form| form.name = "hello there".into());
    harness.frames(1);
    let (drawn, target) = probe(&harness, 0).caret[0];
    assert!(target > 0.0 && drawn == target, "{drawn} {target}");
    // 点进去：光标就在点的地方出现，不从原来的末尾飞过来。
    harness.click(30.0, SINGLE.1);
    harness.frames(1);
    let (drawn, target) = probe(&harness, 0).caret[0];
    assert!(target < 10.0 && drawn == target, "{drawn} {target}");
}

#[test]
fn a_selection_spreads_out_from_the_caret_and_its_ends_follow_the_keys() {
    let mut harness = harness();
    harness.click(SINGLE.0, SINGLE.1);
    typed(&mut harness, "hello world");
    for _ in 0..4 {
        press(&mut harness, Key::Left, Modifiers::default());
    }
    harness.settle();
    let caret = probe(&harness, 0).caret[0].1;
    harness.send(InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some("a".into()),
        modifiers: Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
    }));
    harness.frames(1);
    let [start, end] = probe(&harness, 0).selection.expect("全选了");
    assert_eq!(start.1, 0.0);
    assert!(end.1 > caret);
    assert!(
        halfway(start.0, caret, start.1),
        "开头从光标往左展开：{start:?}"
    );
    assert!(halfway(end.0, caret, end.1), "结尾从光标往右展开：{end:?}");
    harness.settle();
    let [start, end] = probe(&harness, 0).selection.expect("全选了");
    assert!(start.0 == start.1 && end.0 == end.1, "{start:?} {end:?}");
    // Shift+左：结尾那头往回滑一个字，开头不动。
    let all = end.1;
    press(&mut harness, Key::Left, shift());
    harness.frames(1);
    let [start, end] = probe(&harness, 0).selection.expect("还选着");
    assert_eq!(start, (0.0, 0.0));
    assert!(end.1 < all && halfway(end.0, all, end.1), "{end:?}");
    harness.settle();
    // 不选了：底色马上没了，光标照常在。
    press(&mut harness, Key::Right, Modifiers::default());
    harness.frames(1);
    assert!(probe(&harness, 0).selection.is_none());
}

#[test]
fn a_long_line_scrolls_smoothly_and_its_end_stays_against_the_right_edge() {
    let mut harness = harness();
    harness.click(SINGLE.0, SINGLE.1);
    typed(&mut harness, "The quick brown fox jumps over the lazy dog");
    harness.settle();
    let (drawn, far) = probe(&harness, 0).scroll;
    let end = probe(&harness, 0).caret[0].1;
    assert!(
        far > 0.0 && drawn == far,
        "字比框长，挪过去露出光标：{drawn} {far}"
    );
    assert_eq!(far, end + CARET - ROOM, "光标刚好露在最右边");
    press(&mut harness, Key::Home, Modifiers::default());
    harness.frames(1);
    let (drawn, target) = probe(&harness, 0).scroll;
    assert_eq!(target, 0.0);
    assert!(halfway(drawn, far, 0.0), "滑回开头：{drawn}");
    harness.settle();
    press(&mut harness, Key::End, Modifiers::default());
    harness.settle();
    assert_eq!(probe(&harness, 0).scroll, (far, far));
    // 从末尾往回删：字的末尾一直贴着右边，框里不空出一截。
    for _ in 0..6 {
        press(&mut harness, Key::Backspace, Modifiers::default());
    }
    harness.settle();
    let probe = probe(&harness, 0);
    assert!(probe.scroll.1 < far);
    assert_eq!(probe.scroll.1, probe.caret[0].1 + CARET - ROOM);
}

#[test]
fn a_text_area_grows_and_shrinks_line_by_line() {
    let mut harness = harness();
    let area =
        |harness: &Harness<Form>| harness.runtime.bounds_of::<TextInput<Form>>(MAIN_WINDOW)[1];
    harness.click(MULTI.0, MULTI.1);
    for line in ["one", "two", "three"] {
        if line != "one" {
            press(&mut harness, Key::Enter, Modifiers::default());
        }
        typed(&mut harness, line);
    }
    harness.settle();
    let three = area(&harness).height;
    // 第四行放不下三行高的框：一帧帧长高。
    press(&mut harness, Key::Enter, Modifiers::default());
    harness.frames(2);
    let (drawn, four) = probe(&harness, 1).height;
    assert!(
        halfway(drawn, three as f32, four),
        "{three} → {drawn} → {four}"
    );
    assert_eq!(area(&harness).height, drawn as i32, "占的地方跟着长");
    harness.settle();
    assert_eq!(area(&harness).height, four as i32);
    // 删掉这一行：一帧帧缩回去。
    press(&mut harness, Key::Backspace, Modifiers::default());
    harness.frames(2);
    let (drawn, target) = probe(&harness, 1).height;
    assert_eq!(target, three as f32);
    assert!(halfway(drawn, four, target), "{four} → {drawn} → {target}");
    harness.settle();
    assert_eq!(area(&harness).height, three);
}

#[test]
fn the_caret_keeps_sliding_when_the_box_narrows_under_it() {
    // 打了字后面多出一个按钮、框窄了一截：字没挪地方，光标照样滑，不直接跳到位。
    let mut harness = harness_with(Form {
        confirm: true,
        ..Form::default()
    });
    harness.click(SINGLE.0, SINGLE.1);
    harness.settle();
    for letter in ["w", "w"] {
        let (from, _) = probe(&harness, 0).caret[0];
        typed(&mut harness, letter);
        harness.frames(1);
        let (drawn, target) = probe(&harness, 0).caret[0];
        assert!(
            halfway(drawn, from, target),
            "{letter}：{from} → {drawn} → {target}"
        );
        harness.settle();
    }
}

#[test]
fn a_new_layout_lands_at_once_instead_of_flying() {
    let note = "A note long enough to wrap onto a few lines once the window gets narrower.";
    let mut harness = harness_with(Form {
        note: note.into(),
        ..Form::default()
    });
    harness.click(MULTI.0, MULTI.1);
    press(
        &mut harness,
        Key::End,
        Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
    );
    harness.settle();
    let before = probe(&harness, 1);
    let narrow = WIDTH / 2;
    harness.runtime.configure(
        MAIN_WINDOW,
        Size {
            width: narrow,
            height: HEIGHT,
        },
        1.0,
    );
    harness.resize(narrow, HEIGHT);
    harness.frame();
    let after = probe(&harness, 1);
    assert!(after.caret[1].1 > before.caret[1].1, "折到了更下面的行");
    assert_eq!(after.caret[0].0, after.caret[0].1, "换了排法光标直接到位");
    assert_eq!(after.caret[1].0, after.caret[1].1);
    assert!(after.height.1 > before.height.1 && after.height.0 == after.height.1);
}

#[test]
fn the_placeholder_and_the_warning_ring_fade_in_and_out() {
    let mut harness = harness();
    assert_eq!(probe(&harness, 0).placeholder, 1.0);
    harness.click(SINGLE.0, SINGLE.1);
    typed(&mut harness, "a");
    harness.frames(2);
    let faded = probe(&harness, 0).placeholder;
    assert!(faded > 0.0 && faded < 1.0, "打了字占位字淡出：{faded}");
    harness.settle();
    assert_eq!(probe(&harness, 0).placeholder, 0.0);
    press(&mut harness, Key::Backspace, Modifiers::default());
    harness.frames(2);
    let back = probe(&harness, 0).placeholder;
    assert!(back > 0.0 && back < 1.0, "删空了淡入：{back}");
    harness.settle();
    assert_eq!(probe(&harness, 0).placeholder, 1.0);
    harness.change(|form| form.invalid = true);
    harness.frames(2);
    let ring = probe(&harness, 0).invalid;
    assert!(ring > 0.0 && ring < 1.0, "警示圈淡入：{ring}");
    harness.settle();
    assert_eq!(probe(&harness, 0).invalid, 1.0);
    // 一出现就标着警示的：圈一开始就在。
    let mut harness = Harness::new(
        Form {
            invalid: true,
            ..Form::default()
        },
        WIDTH,
        HEIGHT,
    );
    harness.frames(1);
    assert_eq!(probe(&harness, 0).invalid, 1.0);
}

#[test]
fn the_caret_breathes_between_lit_and_half_for_a_while_then_rests_lit() {
    let mut harness = harness();
    harness.click(SINGLE.0, SINGLE.1);
    typed(&mut harness, "abc");
    harness.settle();
    // 刚打完字亮着停一整轮：只定时，不要帧。
    assert_eq!(probe(&harness, 0).caret_alpha, 1.0);
    assert!(!harness.wants_frame() && harness.runtime.next_wakeup(MAIN_WINDOW).is_some());
    // 呼吸到一半打字：马上亮，重新停一轮。
    for _ in 0..15 {
        harness.wait_for_wakeup();
    }
    assert!(probe(&harness, 0).caret_alpha < 1.0, "在呼吸");
    typed(&mut harness, "d");
    harness.frames(1);
    assert_eq!(probe(&harness, 0).caret_alpha, 1.0);
    harness.settle();
    let resumed = harness.now;
    let (mut dimmest, mut steps): (f32, u32) = (1.0, 0);
    while harness.runtime.next_wakeup(MAIN_WINDOW).is_some() {
        assert!(!harness.wants_frame(), "一步一步靠定时，两步之间不要帧");
        harness.wait_for_wakeup();
        assert!(
            repainted(&harness) <= 2 * 20,
            "呼吸的时候只重画光标那一道：{:?}",
            harness.repainted()
        );
        dimmest = dimmest.min(probe(&harness, 0).caret_alpha);
        steps += 1;
        assert!(steps < 30 * 12, "呼吸得停");
    }
    assert!(steps > 30 * 8, "一秒三十步，不跟着屏幕刷新多画：{steps}");
    assert!(
        (0.38..0.42).contains(&dimmest),
        "最暗是半亮，不灭：{dimmest}"
    );
    assert_eq!(probe(&harness, 0).caret_alpha, 1.0, "最后停在亮着");
    assert_eq!(harness.runtime.next_wakeup(MAIN_WINDOW), None);
    let breathed = harness.now - resumed;
    assert!(
        breathed > Duration::from_secs(9) && breathed < Duration::from_secs(11),
        "停一轮加呼吸约 10 秒：{breathed:?}"
    );
    // 再打字又停一轮；点到框外面丢了焦点就不呼吸：丢之前定的那一次到了也不要帧、不再定时。
    typed(&mut harness, "e");
    harness.settle();
    assert!(harness.runtime.next_wakeup(MAIN_WINDOW).is_some());
    harness.click(SINGLE.0, 250.0);
    harness.settle();
    assert_eq!(probe(&harness, 0).caret_alpha, 0.0);
    harness.wait_for_wakeup();
    assert!(!harness.wants_frame());
    assert_eq!(harness.runtime.next_wakeup(MAIN_WINDOW), None);
}

/// 窗口换到后台：焦点还在框里，光标淡掉、不再定时；换回来接着亮着、呼吸。
#[test]
fn the_caret_hides_while_the_window_is_in_the_background() {
    let active = |active| {
        InputEvent::WindowState(WindowState {
            active,
            ..WindowState::default()
        })
    };
    let mut harness = harness();
    harness.click(SINGLE.0, SINGLE.1);
    typed(&mut harness, "abc");
    harness.settle();
    harness.send(active(false));
    harness.frames(2);
    let fading = probe(&harness, 0).caret_alpha;
    assert!(fading > 0.0 && fading < 1.0, "淡掉：{fading}");
    harness.settle();
    assert_eq!(probe(&harness, 0).caret_alpha, 0.0);
    harness.wait_for_wakeup();
    assert!(!harness.wants_frame());
    assert_eq!(harness.runtime.next_wakeup(MAIN_WINDOW), None);

    harness.send(active(true));
    harness.settle();
    assert_eq!(probe(&harness, 0).caret_alpha, 1.0);
    assert!(harness.runtime.next_wakeup(MAIN_WINDOW).is_some());
}

#[test]
fn a_typed_letter_fades_in_where_it_lands_and_only_that_patch_repaints() {
    let mut harness = harness();
    harness.click(SINGLE.0, SINGLE.1);
    typed(&mut harness, "ab");
    harness.settle();
    typed(&mut harness, "c");
    harness.frames(1);
    let moving = probe(&harness, 0).typing.moving;
    // 只有新打的 c（第 2 个字节）在淡入，就在该在的地方；前面的不动。
    assert!(
        matches!(moving.as_slice(), [(2, (0, 0), alpha)] if *alpha > 0.0 && *alpha < 1.0),
        "{moving:?}"
    );
    harness.frames(1);
    assert!(
        repainted(&harness) < 160 * 40,
        "只重画这个字和光标那一块：{:?}",
        harness.repainted()
    );
    harness.settle();
    assert!(probe(&harness, 0).typing.moving.is_empty());
}

#[test]
fn letters_after_an_edit_slide_over_and_deleted_ones_fall_away() {
    let mut harness = harness();
    harness.click(SINGLE.0, SINGLE.1);
    typed(&mut harness, "hello");
    press(&mut harness, Key::Home, Modifiers::default());
    harness.settle();
    typed(&mut harness, "x");
    harness.frames(1);
    let TypingProbe {
        falling, moving, ..
    } = probe(&harness, 0).typing;
    assert_eq!(falling, 0);
    // x 淡入；后面的 hello 从原来的地方往右滑，还在新地方的左边。
    assert!(
        moving.len() == 6
            && moving.iter().all(|(byte, (dx, dy), alpha)| match byte {
                0 => (*dx, *dy) == (0, 0) && *alpha < 1.0,
                _ => *dx < 0 && *dy == 0 && *alpha == 1.0,
            }),
        "{moving:?}"
    );
    harness.settle();
    // 删掉 x：它往下掉着淡出，后面的往左滑回来。
    press(&mut harness, Key::Backspace, Modifiers::default());
    harness.frames(1);
    let TypingProbe {
        falling, moving, ..
    } = probe(&harness, 0).typing;
    assert_eq!(falling, 1);
    assert!(
        moving.len() == 5 && moving.iter().all(|(_, (dx, _), _)| *dx > 0),
        "{moving:?}"
    );
    harness.settle();
    let TypingProbe {
        progress,
        falling,
        moving,
    } = probe(&harness, 0).typing;
    assert!(progress == 1.0 && falling == 0 && moving.is_empty());
}

#[test]
fn committing_what_the_input_method_composed_drops_nothing() {
    let mut harness = harness();
    harness.click(SINGLE.0, SINGLE.1);
    harness.send(InputEvent::Ime(ImeInput::Preedit(Some(Preedit {
        text: "ni".into(),
        cursor: None,
    }))));
    harness.settle();
    harness.send(InputEvent::Ime(ImeInput::Preedit(None)));
    harness.send(InputEvent::Ime(ImeInput::Commit("你".into())));
    harness.frames(1);
    let TypingProbe {
        falling, moving, ..
    } = probe(&harness, 0).typing;
    assert_eq!(falling, 0, "换掉的拼音不往下掉");
    assert!(
        moving
            .iter()
            .any(|(byte, _, alpha)| *byte == 0 && *alpha < 1.0),
        "上屏的字淡入：{moving:?}"
    );
}

#[test]
fn pressing_enter_flashes_the_box() {
    let mut harness = harness();
    harness.click(SINGLE.0, SINGLE.1);
    harness.settle();
    press(&mut harness, Key::Enter, Modifiers::default());
    harness.frames(1);
    let flash = probe(&harness, 0).flash;
    assert!(flash > 0.3 && flash < 1.0, "亮一下马上开始退：{flash}");
    assert_eq!(harness.runtime.app().submitted, 1);
    harness.settle();
    assert_eq!(probe(&harness, 0).flash, 0.0);
}

#[test]
fn with_blinking_turned_off_the_caret_stays_lit_and_sets_no_timer() {
    let mut harness = harness();
    harness.runtime.system_settings(SystemSettings {
        caret_blink: CaretBlink {
            enabled: false,
            ..CaretBlink::default()
        },
        ..SystemSettings::default()
    });
    harness.click(SINGLE.0, SINGLE.1);
    typed(&mut harness, "abc");
    harness.settle();
    assert_eq!(probe(&harness, 0).caret_alpha, 1.0);
    assert_eq!(harness.runtime.next_wakeup(MAIN_WINDOW), None);
}

#[test]
fn with_reduced_motion_everything_lands_in_one_frame() {
    let mut harness = harness();
    harness.runtime.system_settings(SystemSettings {
        reduced_motion: true,
        ..SystemSettings::default()
    });
    harness.click(SINGLE.0, SINGLE.1);
    typed(&mut harness, "hello");
    harness.settle();
    press(&mut harness, Key::Home, Modifiers::default());
    harness.frames(1);
    assert_eq!(probe(&harness, 0).caret[0], (0.0, 0.0));
    assert!(!harness.wants_frame());
    // 打字、删字也是：没有淡入、滑开、往下掉。
    typed(&mut harness, "x");
    harness.frames(1);
    press(&mut harness, Key::Delete, Modifiers::default());
    harness.frames(1);
    let TypingProbe {
        progress,
        falling,
        moving,
    } = probe(&harness, 0).typing;
    assert!(progress == 1.0 && falling == 0 && moving.is_empty());
    assert!(!harness.wants_frame());
    // 光标不渐变地呼吸：停完一轮后半轮换一次亮、半亮，两次之间不要帧。
    harness.wait_for_wakeup();
    let mut seen = Vec::new();
    for _ in 0..4 {
        harness.wait_for_wakeup();
        assert!(!harness.wants_frame());
        seen.push(probe(&harness, 0).caret_alpha);
    }
    assert_eq!(seen, [0.4, 1.0, 0.4, 1.0], "一亮一半亮");
    tondo::set_reduced_motion(false);
}
