//! 能点的一行按着 Ctrl 点做另一件事（多选里加减一项）；切换用的图标按钮开着时读屏软件念「按下」。

use tondo::accesskit::{Role, Toggled};
use tondo::{Application, InputEvent, Modifiers, Window};

use super::harness::Harness;
use crate::{column, icon_button, item, text, App, Element, Icon, WindowId, MAIN_WINDOW};

#[derive(Default)]
struct Devices {
    sent: u32,
    picked: u32,
    receiving: bool,
}

impl App for Devices {
    fn windows(&self) -> Vec<Window> {
        vec![Window::new(MAIN_WINDOW, "设备")]
    }

    fn view(&self, _window: WindowId) -> Element<Self> {
        column![
            item(text("手机").height(40))
                .on_press(|app: &mut Devices| app.sent += 1)
                .on_ctrl_press(|app: &mut Devices| app.picked += 1),
            icon_button(Icon::Settings)
                .toggled(self.receiving)
                .on_press(|app: &mut Devices| app.receiving = !app.receiving),
        ]
        .into()
    }
}

#[test]
fn a_ctrl_press_picks_the_row_instead_of_pressing_it() {
    let mut harness = Harness::new(Devices::default(), 300, 200);
    harness.settle();
    harness.click(10.0, 20.0);
    harness.send(InputEvent::Modifiers(Modifiers {
        ctrl: true,
        ..Modifiers::default()
    }));
    harness.click(10.0, 20.0);
    harness.click(10.0, 20.0);
    let app = &harness.runtime.common.app;
    assert_eq!((app.sent, app.picked), (1, 2));
}

#[test]
fn a_toggled_icon_button_is_read_as_pressed() {
    let mut harness = Harness::new(Devices::default(), 300, 200);
    harness.settle();
    let toggled = |harness: &mut Harness<Devices>| {
        harness
            .runtime
            .accessibility_tree(MAIN_WINDOW)
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::Button)
            .find_map(|(_, node)| node.toggled())
    };
    assert_eq!(toggled(&mut harness), None, "关着的不念按下");
    harness.click(16.0, 56.0);
    harness.settle();
    assert!(harness.runtime.common.app.receiving);
    assert_eq!(toggled(&mut harness), Some(Toggled::True));
}
