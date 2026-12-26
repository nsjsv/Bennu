//! 文件能放进某几项的列表：拖着文件停在文件夹那一行上它亮起来、放下交给它；停在文件那一行上交给外面（放进
//! 列表列的那个文件夹）；自己拖出来的文件夹不能放进它自己。

use tondo::{DragOrigin, InputEvent, Rect, Transfer, TransferKinds};

use super::harness::Harness;
use crate::widgets::list::glow::Glow;
use crate::{drop_area, list, text, App, Element, WindowId, MAIN_WINDOW};

const WIDTH: u32 = 300;
const HEIGHT: u32 = 200;
const ROW: f64 = 24.0;
/// 0、2 是文件夹，2 是自己正拖着的那个。
const FOLDERS: [usize; 2] = [0, 2];
const DRAGGED: usize = 2;

#[derive(Default)]
struct Folder {
    /// 放进了哪一项（`None` 是放进列表列的这个文件夹）、谁拖来的。
    dropped: Vec<(Option<usize>, DragOrigin)>,
    /// 拖着停久了打开了哪几项。
    opened: Vec<usize>,
}

impl App for Folder {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let rows = list(6, ROW as f32, |_: &Folder, index| {
            text(format!("第 {index} 项")).into()
        })
        .drop_into(
            |_: &Folder, item, origin| {
                let own = origin == DragOrigin::ThisApp && item == DRAGGED;
                match FOLDERS.contains(&item) && !own {
                    true => FILES,
                    false => TransferKinds::NONE,
                }
            },
            |app: &mut Folder, item, _, origin| app.dropped.push((Some(item), origin)),
        )
        .on_drag_rest(|app: &mut Folder, item| app.opened.push(item));
        drop_area(
            rows,
            |_, _| FILES,
            |app: &mut Folder, _, origin| {
                app.dropped.push((None, origin));
            },
        )
        .into()
    }
}

const FILES: TransferKinds = TransferKinds::FILES;

fn middle(row: usize) -> f64 {
    ROW * row as f64 + ROW / 2.0
}

/// 悬停那块（总在最后）：拖着停在能放进去的那一项上时就是它。
fn hover<A: App>(harness: &Harness<A>) -> Rect {
    *harness
        .runtime
        .bounds_of::<Glow>(MAIN_WINDOW)
        .last()
        .expect("悬停那块一直在")
}

fn dropped(harness: &mut Harness<Folder>, row: usize, origin: DragOrigin) {
    harness.send(InputEvent::Dropped {
        x: 40.0,
        y: middle(row),
        transfer: Ok(Transfer::Files(vec!["file:///a".into()].into())),
        origin,
    });
    harness.settle();
}

#[test]
fn a_folder_row_takes_the_drop_and_other_rows_leave_it_to_the_folder_shown() {
    let mut harness = Harness::new(Folder::default(), WIDTH, HEIGHT);
    harness.settle();
    let accepted = harness
        .request(InputEvent::DragEntered {
            x: 40.0,
            y: middle(0),
            offered: FILES,
            origin: DragOrigin::OtherApp,
        })
        .accept_drop;
    assert_eq!(accepted, Some(FILES));
    harness.settle();
    assert_eq!(hover(&harness).y, 0, "文件夹那一行亮起来");
    harness.send(InputEvent::DragMoved {
        x: 40.0,
        y: middle(1),
    });
    harness.settle();
    dropped(&mut harness, 1, DragOrigin::OtherApp);
    dropped(&mut harness, 0, DragOrigin::OtherApp);
    // 自己拖着的那个文件夹不接，放在它上面等于放进列表列的这个文件夹。
    harness.send(InputEvent::DragEntered {
        x: 40.0,
        y: middle(DRAGGED),
        offered: FILES,
        origin: DragOrigin::ThisApp,
    });
    dropped(&mut harness, DRAGGED, DragOrigin::ThisApp);
    assert_eq!(
        harness.runtime.app().dropped,
        [
            (None, DragOrigin::OtherApp),
            (Some(0), DragOrigin::OtherApp),
            (None, DragOrigin::ThisApp),
        ]
    );
}

#[derive(Default)]
struct Places {
    dropped: Vec<&'static str>,
}

impl App for Places {
    fn view(&self, _window: WindowId) -> Element<Self> {
        crate::nav("主目录")
            .section(
                "",
                [
                    ("主目录", crate::Icon::Home, "主目录"),
                    ("设备", crate::Icon::Home, "设备"),
                    ("回收站", crate::Icon::Home, "回收站"),
                ],
            )
            .drop_into(
                |_: &Places, place, _| match *place {
                    "主目录" => TransferKinds::ANYTHING,
                    "回收站" => FILES,
                    _ => TransferKinds::NONE,
                },
                |app: &mut Places, place, _, _| app.dropped.push(place),
            )
            .into()
    }
}

/// 侧栏的每一项只接应用说它收的那几种：文件夹连浏览器里拖来的图片也收，回收站只收文件，还没挂上的设备都不收。
#[test]
fn a_sidebar_place_takes_only_the_kinds_the_app_says_fit() {
    let mut harness = Harness::new(Places::default(), WIDTH, HEIGHT);
    harness.settle();
    // 第一项在 4 到 44，第二项在 46 到 86，第三项在 88 到 128（逻辑像素，缩放 1）。
    let picture = TransferKinds {
        image: true,
        ..TransferKinds::NONE
    };
    let over = |harness: &mut Harness<Places>, y: f64, offered: TransferKinds| {
        harness
            .request(InputEvent::DragEntered {
                x: 60.0,
                y,
                offered,
                origin: DragOrigin::OtherApp,
            })
            .accept_drop
    };
    assert_eq!(over(&mut harness, 66.0, FILES), None, "设备不接");
    harness.send(InputEvent::DragLeft);
    assert_eq!(over(&mut harness, 108.0, picture), None, "回收站不收图片");
    assert_eq!(over(&mut harness, 108.0, FILES), Some(FILES));
    harness.send(InputEvent::DragLeft);
    let folder = over(&mut harness, 24.0, picture);
    assert_eq!(folder, Some(TransferKinds::ANYTHING));
    harness.send(InputEvent::Dropped {
        x: 60.0,
        y: 24.0,
        transfer: Ok(Transfer::Files(vec!["file:///a".into()].into())),
        origin: DragOrigin::OtherApp,
    });
    harness.settle();
    assert_eq!(harness.runtime.app().dropped, ["主目录"]);
}

/// 拖着在文件夹那一行上停半秒它打开一次（接着停着不再开）；从它上面挪开再回来重新计时。
#[test]
fn files_resting_on_a_folder_row_open_it_once() {
    let mut harness = Harness::new(Folder::default(), WIDTH, HEIGHT);
    harness.settle();
    harness.send(InputEvent::DragEntered {
        x: 40.0,
        y: middle(0),
        offered: FILES,
        origin: DragOrigin::OtherApp,
    });
    harness.frame();
    assert!(harness.runtime.app().opened.is_empty(), "刚停上去不开");
    harness.wait_for_wakeup();
    assert_eq!(harness.runtime.app().opened, [0]);
    harness.send(InputEvent::DragMoved {
        x: 41.0,
        y: middle(0),
    });
    harness.settle();
    assert_eq!(harness.runtime.app().opened, [0], "接着停着不再开");
    harness.send(InputEvent::DragMoved {
        x: 40.0,
        y: middle(1),
    });
    harness.send(InputEvent::DragMoved {
        x: 40.0,
        y: middle(0),
    });
    harness.frame();
    harness.wait_for_wakeup();
    assert_eq!(harness.runtime.app().opened, [0, 0], "挪开再回来重新计时");
}

/// 第几项往后才是文件夹：拖着停在底边上时起初一个也看不见。
const FAR_FOLDERS: usize = 20;
const LONG: usize = 30;

/// 很长的列表，外面接着列表列的这个文件夹。
#[derive(Default)]
struct Long {
    dropped: Vec<Option<usize>>,
}

impl App for Long {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let rows = list(LONG, ROW as f32, |_: &Long, index| {
            text(format!("第 {index} 项")).into()
        })
        .drop_into(
            |_: &Long, item, _| match item >= FAR_FOLDERS {
                true => FILES,
                false => TransferKinds::NONE,
            },
            |app: &mut Long, item, _, _| app.dropped.push(Some(item)),
        );
        drop_area(
            rows,
            |_, _| FILES,
            |app: &mut Long, _, _| app.dropped.push(None),
        )
        .into()
    }
}

/// 拖着停在列表底边上它自己滚，底下是文件、交给外面接的时候也滚，滚到头停；滚上来的文件夹接着亮、放得进。
/// 离开了边、拖出窗口就停。
#[test]
fn files_held_at_the_bottom_edge_scroll_the_list_to_folders_below() {
    let mut harness = Harness::new(Long::default(), WIDTH, HEIGHT);
    harness.settle();
    let bottom = f64::from(HEIGHT) - 4.0;
    let held = |harness: &mut Harness<Long>| {
        harness.send(InputEvent::DragEntered {
            x: 40.0,
            y: bottom,
            offered: FILES,
            origin: DragOrigin::OtherApp,
        });
    };
    let dropped = |harness: &mut Harness<Long>| {
        harness.send(InputEvent::Dropped {
            x: 40.0,
            y: bottom,
            transfer: Ok(Transfer::Files(vec!["file:///a".into()].into())),
            origin: DragOrigin::OtherApp,
        });
        harness.settle();
    };
    held(&mut harness);
    harness.frames(5);
    harness.send(InputEvent::DragMoved {
        x: 40.0,
        y: middle(3),
    });
    harness.settle();
    harness.send(InputEvent::DragMoved { x: 40.0, y: bottom });
    harness.frames(5);
    harness.send(InputEvent::DragLeft);
    harness.settle();
    // 两回都只滚了几帧：底下还是文件，交给外面。
    held(&mut harness);
    dropped(&mut harness);
    held(&mut harness);
    harness.settle();
    let lit = hover(&harness);
    assert!(
        lit.y < bottom as i32 && lit.bottom() > bottom as i32,
        "滚到头了，指针底下最后那个文件夹亮着：{lit:?}"
    );
    dropped(&mut harness);
    assert_eq!(harness.runtime.app().dropped, [None, Some(LONG - 1)]);
}

/// 侧栏，收藏那组能插：自己拖出来的东西插进缝里，别的程序拖来的只能放进项里。
#[derive(Default)]
struct Favorites {
    favorites: Vec<&'static str>,
    dropped: Vec<&'static str>,
    inserted: Vec<usize>,
}

impl App for Favorites {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let favorites = self
            .favorites
            .iter()
            .map(|name| (*name, crate::Icon::Home, *name));
        crate::nav("主目录")
            .section("", [("主目录", crate::Icon::Home, "主目录")])
            .section("收藏", favorites)
            .inserts(
                |_: &Favorites, origin| origin == DragOrigin::ThisApp,
                |app: &mut Favorites, index, _, _| app.inserted.push(index),
            )
            .drop_into(
                |_: &Favorites, _, _| FILES,
                |app: &mut Favorites, place, _, _| app.dropped.push(place),
            )
            .into()
    }
}

fn dropped_at<A: App>(harness: &mut Harness<A>, y: f64, origin: DragOrigin) {
    harness.send(InputEvent::DragEntered {
        x: 60.0,
        y,
        offered: FILES,
        origin,
    });
    harness.settle();
    harness.send(InputEvent::Dropped {
        x: 60.0,
        y,
        transfer: Ok(Transfer::Files(vec!["file:///a".into()].into())),
        origin,
    });
    harness.settle();
}

/// 收藏那组：项的上下边、小标题、组下面的空白是缝，自己拖来的放下插在那里，缝里亮一道线；项的中间照旧放进
/// 那一项。别的程序拖来的没有缝，整项都是放进它。
#[test]
fn own_drags_insert_into_the_gaps_of_the_favorites() {
    let favorites = Favorites {
        favorites: vec!["甲", "乙"],
        ..Favorites::default()
    };
    let mut harness = Harness::new(favorites, WIDTH, HEIGHT);
    harness.settle();
    // 主目录 4 到 44；收藏的小标题 56 到 86；甲 86 到 126，乙 128 到 168，组下面空到 180（逻辑像素，缩放 1）。
    let before = harness.pixel(100, 127);
    harness.send(InputEvent::DragEntered {
        x: 60.0,
        y: 122.0,
        offered: FILES,
        origin: DragOrigin::ThisApp,
    });
    harness.settle();
    assert_ne!(harness.pixel(100, 127), before, "甲和乙中间亮一道线");
    harness.send(InputEvent::DragLeft);
    harness.settle();
    assert_eq!(harness.pixel(100, 127), before, "拖走了线收起");
    for y in [122.0, 105.0, 70.0, 175.0] {
        dropped_at(&mut harness, y, DragOrigin::ThisApp);
    }
    dropped_at(&mut harness, 122.0, DragOrigin::OtherApp);
    let app = harness.runtime.app();
    assert_eq!(app.inserted, [1, 0, 2]);
    assert_eq!(app.dropped, ["甲", "甲"]);
}

/// 收藏空着时平时不画；拖着能插的东西进了窗口才露出小标题，放在上面插成第一个，拖走了又收起。
#[test]
fn an_empty_favorites_group_shows_up_only_while_something_it_takes_is_dragged_in() {
    let mut harness = Harness::new(Favorites::default(), WIDTH, HEIGHT);
    harness.settle();
    let caption = |harness: &Harness<Favorites>| {
        harness
            .runtime
            .bounds_of::<crate::widgets::text::Text>(MAIN_WINDOW)[1]
    };
    assert!(caption(&harness).is_empty(), "平时不画收藏的小标题");
    harness.send(InputEvent::DragEntered {
        x: 60.0,
        y: 20.0,
        offered: FILES,
        origin: DragOrigin::OtherApp,
    });
    harness.settle();
    assert!(caption(&harness).is_empty(), "别的程序拖来的插不进收藏");
    harness.send(InputEvent::DragLeft);
    harness.send(InputEvent::DragEntered {
        x: 60.0,
        y: 20.0,
        offered: FILES,
        origin: DragOrigin::ThisApp,
    });
    harness.settle();
    assert!(
        !caption(&harness).is_empty(),
        "自己拖着的进来了，露出小标题"
    );
    harness.send(InputEvent::DragLeft);
    harness.settle();
    assert!(caption(&harness).is_empty(), "拖走了又收起");
    dropped_at(&mut harness, 70.0, DragOrigin::ThisApp);
    assert_eq!(harness.runtime.app().inserted, [0]);
}

/// 0 是展开着的文件夹，1、2 是它里面的文件，3 是外面的文件。
struct Unfolded {
    dropped: Vec<usize>,
}

impl App for Unfolded {
    fn view(&self, _window: WindowId) -> Element<Self> {
        list(4, ROW as f32, |_: &Unfolded, index| {
            text(format!("第 {index} 项")).into()
        })
        .drop_into(
            |_: &Unfolded, item, _| match item {
                0 => FILES,
                _ => TransferKinds::NONE,
            },
            |app: &mut Unfolded, item, _, _| app.dropped.push(item),
        )
        .drop_counts_as(|_, item| match item {
            1 | 2 => 0,
            _ => item,
        })
        .into()
    }
}

#[test]
fn a_file_inside_an_open_folder_stands_for_the_folder() {
    let app = Unfolded {
        dropped: Vec::new(),
    };
    let mut harness = Harness::new(app, WIDTH, HEIGHT);
    harness.settle();
    for row in [2, 3] {
        dropped_at(&mut harness, middle(row), DragOrigin::OtherApp);
    }
    assert_eq!(harness.runtime.app().dropped, [0]);
}
