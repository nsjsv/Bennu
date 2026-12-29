//! 两个并排的列表（分屏的两个窗格），焦点归应用说的那个：点进另一个时它拿到焦点并告诉应用，哪怕按的是它已经选中
//! 的那一项（选中没变、不会报选中）。

use std::cell::Cell;
use std::rc::Rc;

use tondo::{Application, InputEvent, Key, KeyInput, Modifiers};

use super::harness::Harness;
use crate::{
    context_menu, list, menu_item, nav_sizes, row, swap, text, App, Element, Selection, WindowId,
    MAIN_WINDOW,
};

const WIDTH: u32 = 400;
const HEIGHT: u32 = 200;
const ROW: f64 = 24.0;

struct Panes {
    active: usize,
    selections: [Selection; 2],
}

impl App for Panes {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let pane = |side: usize| -> Element<Self> {
            list(5, ROW as f32, |_: &Panes, index| {
                text(format!("第 {index} 项")).into()
            })
            .selection(self.selections[side].clone())
            .on_select(move |app: &mut Panes, selection| app.selections[side] = selection)
            .focused(self.active == side)
            .on_focus(move |app: &mut Panes, focused| {
                if focused {
                    app.active = side;
                }
            })
            .width(WIDTH as f32 / 2.0)
            .into()
        };
        row![pane(0), pane(1)].into()
    }
}

#[test]
fn pressing_the_selected_row_of_the_other_list_moves_the_focus_there() {
    let mut harness = Harness::new(
        Panes {
            active: 1,
            selections: [Selection::only(2), Selection::only(0)],
        },
        WIDTH,
        HEIGHT,
    );
    harness.settle();
    harness.click(20.0, ROW * 2.0 + ROW / 2.0);
    harness.settle();
    assert_eq!(harness.runtime.app().active, 0, "选中没变，焦点照样过来");
    harness.send(InputEvent::Key(KeyInput {
        key: Key::Down,
        text: None,
        modifiers: Modifiers::default(),
    }));
    harness.settle();
    let app = harness.runtime.app();
    assert_eq!(app.selections[0].cursor(), Some(3), "方向键归它");
    assert_eq!(app.selections[1].cursor(), Some(0), "另一个不动");
}

/// 指针在列表里换到另一项上时报一声，同一项上挪不报，离开列表报没有。
#[test]
fn the_list_tells_which_item_the_pointer_moved_onto() {
    struct Pointed {
        /// 应用要不要听（停靠栏开着跟悬停）：后来才要的也听得到。
        listens: bool,
        reports: Vec<Option<usize>>,
    }
    impl App for Pointed {
        fn view(&self, _window: WindowId) -> Element<Self> {
            let list = list(5, ROW as f32, |_: &Pointed, index| {
                text(format!("第 {index} 项")).into()
            });
            match self.listens {
                true => list
                    .on_hover(|app: &mut Pointed, item| app.reports.push(item))
                    .into(),
                false => list.into(),
            }
        }
    }
    let mut harness = Harness::new(
        Pointed {
            listens: false,
            reports: Vec::new(),
        },
        WIDTH,
        HEIGHT,
    );
    harness.settle();
    harness.change(|app| app.listens = true);
    harness.settle();
    for y in [ROW * 1.5, ROW * 1.6, ROW * 3.5] {
        harness.send(InputEvent::PointerMoved { x: 50.0, y });
    }
    harness.send(InputEvent::PointerLeft);
    harness.settle();
    assert_eq!(harness.runtime.app().reports, [Some(1), Some(3), None]);
}

/// 中键按在标签、地址栏的一段、侧栏的一项、列表的一项上（在新标签里开、关掉标签）：各自报按在哪，不算点了它。
#[test]
fn a_middle_press_reports_what_it_landed_on_without_choosing_it() {
    #[derive(Default)]
    struct Middle {
        pressed: Vec<String>,
        chosen: usize,
    }
    impl App for Middle {
        fn view(&self, _window: WindowId) -> Element<Self> {
            crate::column![
                crate::item(text("标签"))
                    .on_press(|app: &mut Middle| app.chosen += 1)
                    .on_middle_press(|app: &mut Middle| app.pressed.push("标签".into())),
                crate::button("文档")
                    .plain()
                    .on_press(|app: &mut Middle| app.chosen += 1)
                    .on_middle_press(|app: &mut Middle| app.pressed.push("文档".into())),
                crate::nav("主目录")
                    .section(
                        "",
                        [
                            ("主目录", crate::Icon::Home, "主目录"),
                            ("下载", crate::Icon::Home, "下载")
                        ]
                    )
                    .on_select(|app: &mut Middle, _| app.chosen += 1)
                    .on_middle_press(|app: &mut Middle, place: &str| app
                        .pressed
                        .push(place.into())),
                list(3, ROW as f32, |_: &Middle, index| text(format!(
                    "第 {index} 项"
                ))
                .into())
                .on_middle_press(|app: &mut Middle, index| app
                    .pressed
                    .push(format!("第 {index} 项")))
                .height(ROW as f32 * 3.0),
            ]
            .into()
        }
    }
    let mut harness = Harness::new(Middle::default(), WIDTH, 400);
    harness.settle();
    let center = |rect: tondo::Rect| (f64::from(rect.x + 20), f64::from(rect.y + rect.height / 2));
    let tab = harness
        .runtime
        .bounds_of::<crate::Item<Middle>>(MAIN_WINDOW)[0];
    let segment = harness
        .runtime
        .bounds_of::<crate::Button<Middle>>(MAIN_WINDOW)[0];
    let places = harness
        .runtime
        .bounds_of::<crate::Nav<Middle, &'static str>>(MAIN_WINDOW)[0];
    let rows = harness
        .runtime
        .bounds_of::<crate::List<Middle>>(MAIN_WINDOW)[0];
    // 侧栏第二项（下载）、列表第二行。
    let second_place = (
        f64::from(places.x + 20),
        f64::from(places.y)
            + f64::from(nav_sizes::TOP + nav_sizes::ROW_GAP + nav_sizes::ROW_HEIGHT * 1.5),
    );
    let second_row = (f64::from(rows.x + 20), f64::from(rows.y) + ROW * 1.5);
    for (x, y) in [center(tab), center(segment), second_place, second_row] {
        harness.send(InputEvent::PointerMoved { x, y });
        harness.send(InputEvent::PointerPressed {
            x,
            y,
            button: tondo::PointerButton::Middle,
        });
        harness.send(InputEvent::PointerReleased {
            x,
            y,
            button: tondo::PointerButton::Middle,
        });
    }
    harness.settle();
    let app = harness.runtime.app();
    assert_eq!(app.pressed, ["标签", "文档", "下载", "第 1 项"]);
    assert_eq!(app.chosen, 0, "中键不算点");
}

/// 第一次画出来时就带着选中的项（打开文件夹时指定了要选的文件）：滚到它看得见。
#[test]
fn a_list_first_shown_with_a_cursor_scrolls_to_it() {
    struct Opened(Selection);
    impl App for Opened {
        fn view(&self, _window: WindowId) -> Element<Self> {
            list(100, ROW as f32, |_: &Opened, index| {
                text(format!("第 {index} 项")).into()
            })
            .selection(self.0.clone())
            .on_select(|app: &mut Opened, selection| app.0 = selection)
            .into()
        }
    }
    let mut harness = Harness::new(Opened(Selection::only(80)), WIDTH, HEIGHT);
    harness.settle();
    // 第 80 项贴着下沿：最下面那一点点在它身上。
    harness.click(20.0, f64::from(HEIGHT) - 2.0);
    harness.settle();
    assert_eq!(harness.runtime.app().0.cursor(), Some(80));
}

/// 早就列着的列表里多出几项、同时选中其中一个（刚下完的文件排在最后）：照样滚到它看得见；前面多出一组，也按新的位置找。
#[test]
fn a_cursor_on_an_item_that_arrives_with_it_scrolls_into_view() {
    struct Growing {
        groups: Vec<(&'static str, usize)>,
        chosen: Selection,
    }
    impl App for Growing {
        fn view(&self, _window: WindowId) -> Element<Self> {
            let count = self.groups.iter().map(|(_, count)| count).sum();
            list(count, ROW as f32, |_: &Growing, index| {
                text(format!("第 {index} 项")).into()
            })
            .groups(self.groups.clone())
            .selection(self.chosen.clone())
            .on_select(|app: &mut Growing, chosen| app.chosen = chosen)
            .into()
        }
    }
    for grown in [vec![("旧的", 121)], vec![("新的", 60), ("旧的", 61)]] {
        let mut harness = Harness::new(
            Growing {
                groups: vec![("旧的", 100)],
                chosen: Selection::default(),
            },
            WIDTH,
            HEIGHT,
        );
        harness.settle();
        harness.change(|app| {
            app.groups = grown.clone();
            app.chosen = Selection::only(120);
        });
        harness.settle();
        harness.change(|app| app.chosen = Selection::default());
        harness.click(20.0, f64::from(HEIGHT) - 2.0);
        harness.settle();
        assert_eq!(
            harness.runtime.app().chosen.cursor(),
            Some(120),
            "{grown:?}"
        );
    }
}

/// 从键盘打开右键菜单：应用要一次，外面包着的右键菜单对着选中的那一项弹出，第一项已经亮着，回车就做它。
#[test]
fn the_application_opens_the_context_menu_from_the_keyboard() {
    #[derive(Default)]
    struct Menu {
        wants: bool,
        opened: bool,
    }
    impl App for Menu {
        fn view(&self, _window: WindowId) -> Element<Self> {
            let rows = list(5, ROW as f32, |_: &Menu, index| {
                text(format!("第 {index} 项")).into()
            })
            .selection(Selection::only(2))
            .focused(true);
            context_menu(rows, |_: &Menu| {
                vec![
                    menu_item("打开").on_press(|menu: &mut Menu| menu.opened = true),
                    menu_item("删除"),
                ]
            })
            .into()
        }

        fn shortcut(&mut self, _window: WindowId, key: &KeyInput) -> bool {
            self.wants = key.key == Key::Menu;
            self.wants
        }

        fn keyboard_menu(&mut self, _window: WindowId) -> bool {
            std::mem::take(&mut self.wants)
        }
    }
    let mut harness = Harness::new(Menu::default(), WIDTH, HEIGHT);
    harness.settle();
    assert!(harness.runtime.popups(MAIN_WINDOW).is_empty());
    let press = |key| {
        InputEvent::Key(KeyInput {
            key,
            text: None,
            modifiers: Modifiers::default(),
        })
    };
    harness.send(press(Key::Menu));
    harness.settle();
    assert_eq!(harness.runtime.popups(MAIN_WINDOW).len(), 1);
    harness.send(press(Key::Enter));
    harness.settle();
    assert!(harness.runtime.app().opened);
}

/// 应用把字母换成方向键：和真按了方向键一样，由拿着焦点的列表走。
#[test]
fn a_key_the_app_swaps_for_another_moves_the_list() {
    #[derive(Default)]
    struct Letters {
        chosen: Selection,
        instead: Option<Key>,
    }
    impl App for Letters {
        fn view(&self, _window: WindowId) -> Element<Self> {
            list(5, ROW as f32, |_: &Letters, index| {
                text(format!("第 {index} 项")).into()
            })
            .selection(self.chosen.clone())
            .on_select(|app: &mut Letters, chosen| app.chosen = chosen)
            .focused(true)
            .into()
        }

        fn shortcut(&mut self, _window: WindowId, key: &KeyInput) -> bool {
            self.instead = (key.text.as_deref() == Some("j")).then_some(Key::Down);
            self.instead.is_some()
        }

        fn key_instead(&mut self, _window: WindowId) -> Option<KeyInput> {
            self.instead.take().map(|key| KeyInput {
                key,
                text: None,
                modifiers: Modifiers::default(),
            })
        }
    }
    let mut harness = Harness::new(Letters::default(), WIDTH, HEIGHT);
    harness.settle();
    for expected in 0..3 {
        harness.send(InputEvent::Key(KeyInput {
            key: Key::Other,
            text: Some("j".to_owned()),
            modifiers: Modifiers::default(),
        }));
        harness.settle();
        assert_eq!(harness.runtime.app().chosen.cursor(), Some(expected));
    }
}

/// 后台的活交回来以后应用要键盘：不等下一次输入，标着的控件拿到焦点，接着按的键归它。
#[test]
fn keyboard_asked_for_after_background_work_goes_to_the_marked_widget() {
    // 后台的活改的应用状态：测试从外面置位。
    #[derive(Default)]
    struct Preview {
        wants: Rc<Cell<bool>>,
        cursor: Selection,
    }
    impl App for Preview {
        fn view(&self, _window: WindowId) -> Element<Self> {
            let rows: Element<Self> = list(5, ROW as f32, |_: &Preview, index| {
                text(format!("第 {index} 项")).into()
            })
            .selection(self.cursor.clone())
            .on_select(|app: &mut Preview, cursor| app.cursor = cursor)
            .into();
            rows.keyboard_target()
        }

        fn take_keyboard(&mut self, _window: WindowId) -> bool {
            self.wants.take()
        }
    }
    let wants = Rc::new(Cell::new(false));
    let app = Preview {
        wants: Rc::clone(&wants),
        cursor: Selection::default(),
    };
    let mut harness = Harness::new(app, WIDTH, HEIGHT);
    harness.settle();
    let down = || {
        InputEvent::Key(KeyInput {
            key: Key::Down,
            text: None,
            modifiers: Modifiers::default(),
        })
    };
    harness.send(down());
    harness.settle();
    assert_eq!(harness.runtime.app().cursor.cursor(), None);

    wants.set(true);
    let mut requests = tondo::WindowRequests::default();
    tondo::Application::window_requests(&mut harness.runtime, MAIN_WINDOW, &mut requests);
    harness.send(down());
    harness.settle();
    assert_eq!(harness.runtime.app().cursor.cursor(), Some(0));
}

/// 换内容的同时要键盘：新的一页排版时才生出来，生出来以后归它，不是要的那一刻没有就算了；换走的那一页也不算。
#[test]
fn keyboard_asked_for_while_the_page_changes_goes_to_the_new_page() {
    #[derive(Default)]
    struct Preview {
        page: usize,
        wants: bool,
        cursors: [Selection; 2],
    }
    impl App for Preview {
        fn view(&self, _window: WindowId) -> Element<Self> {
            let page = self.page;
            let rows: Element<Self> = list(5, ROW as f32, |_: &Preview, index| {
                text(format!("第 {index} 项")).into()
            })
            .selection(self.cursors[page].clone())
            .on_select(move |app: &mut Preview, cursor| app.cursors[page] = cursor)
            .into();
            swap(rows.keyboard_target().key(page)).into()
        }

        fn take_keyboard(&mut self, _window: WindowId) -> bool {
            std::mem::take(&mut self.wants)
        }
    }
    let mut harness = Harness::new(Preview::default(), WIDTH, HEIGHT);
    harness.settle();
    for (page, cursors) in [(1, [None, Some(0)]), (0, [Some(0), Some(0)])] {
        harness.change(|app| (app.page, app.wants) = (page, true));
        let mut requests = tondo::WindowRequests::default();
        harness.runtime.window_requests(MAIN_WINDOW, &mut requests);
        harness.settle();
        harness.send(InputEvent::Key(KeyInput {
            key: Key::Down,
            text: None,
            modifiers: Modifiers::default(),
        }));
        harness.settle();
        let app = harness.runtime.app();
        assert_eq!([0, 1].map(|page| app.cursors[page].cursor()), cursors);
    }
}
