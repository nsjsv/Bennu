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
}

impl App for Folder {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let rows = list(6, ROW as f32, |_: &Folder, index| {
            text(format!("第 {index} 项")).into()
        })
        .drop_into(
            |_: &Folder, item, origin| {
                FOLDERS.contains(&item) && !(origin == DragOrigin::ThisApp && item == DRAGGED)
            },
            |app: &mut Folder, item, _, origin| app.dropped.push((Some(item), origin)),
        );
        drop_area(rows, |app: &mut Folder, _, origin| {
            app.dropped.push((None, origin));
        })
        .into()
    }
}

const FILES: TransferKinds = TransferKinds {
    text: false,
    files: true,
    image: false,
};

fn middle(row: usize) -> f64 {
    ROW * row as f64 + ROW / 2.0
}

/// 悬停那块（总在最后）：拖着停在能放进去的那一项上时就是它。
fn hover(harness: &Harness<Folder>) -> Rect {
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
        transfer: Transfer::Files(vec!["file:///a".into()]),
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
