//! 给读屏软件的树：读得出的控件各一个节点（角色、名字、状态、能做的事），纯排版的不出现；图标按钮
//! 用悬停提示当名字，按钮、列表项没写名字的用里面的字；读屏软件能按按钮、翻开关、选列表项、聚焦
//! 输入框、点菜单项；只有读屏软件看得见的东西变了才给新树。

use tondo::accesskit::{Action, ActionRequest, Node, NodeId, Role, Toggled, TreeId};
use tondo::{Application, Window};

use super::harness::Harness;
use crate::{
    button, column, context_menu, icon_button, list, menu_item, row, switch, text, text_input,
    tooltip, App, Element, Icon, Selection, WindowId, MAIN_WINDOW,
};

#[derive(Default)]
struct Form {
    saved: u32,
    deleted: u32,
    hidden: bool,
    name: String,
    selection: Selection,
    opened: u32,
}

impl App for Form {
    fn windows(&self) -> Vec<Window> {
        vec![Window::new(MAIN_WINDOW, "表单")]
    }

    fn view(&self, _window: WindowId) -> Element<Self> {
        let menu = |_: &Form| vec![menu_item("打开").on_press(|app: &mut Form| app.opened += 1)];
        column![
            row![
                button("保存").on_press(|app: &mut Form| app.saved += 1),
                tooltip(
                    icon_button(Icon::Trash).on_press(|app: &mut Form| app.deleted += 1),
                    "删除",
                ),
            ],
            switch("显示隐藏文件", self.hidden).on_toggle(|app: &mut Form, on| app.hidden = on),
            text_input(self.name.as_str())
                .placeholder("名字")
                .on_change(|app: &mut Form, name| app.name = name),
            context_menu(text("右键这里"), menu),
            list(100, 24.0, |_: &Form, index| text(format!("第 {index} 行"))
                .into())
            .selection(self.selection.clone())
            .on_select(|app: &mut Form, selection| app.selection = selection)
            .height(200),
        ]
        .gap(4.0)
        .into()
    }
}

const WIDTH: u32 = 360;
const HEIGHT: u32 = 420;

fn tree(harness: &mut Harness<Form>) -> Vec<(NodeId, Node)> {
    harness.runtime.accessibility_tree(MAIN_WINDOW).nodes
}

/// 某个角色、某个名字的节点。
fn find(nodes: &[(NodeId, Node)], role: Role, label: &str) -> (NodeId, Node) {
    nodes
        .iter()
        .find(|(_, node)| node.role() == role && node.label() == Some(label))
        .cloned()
        .unwrap_or_else(|| panic!("没有叫「{label}」的 {role:?}：{nodes:#?}"))
}

fn act(harness: &mut Harness<Form>, action: Action, target: NodeId) {
    harness.runtime.accessibility_action(
        MAIN_WINDOW,
        ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node: target,
            data: None,
        },
    );
    harness.settle();
}

#[test]
fn readable_controls_get_a_node_each_and_layout_does_not() {
    let mut harness = Harness::new(Form::default(), WIDTH, HEIGHT);
    harness.settle();
    let update = harness.runtime.accessibility_tree(MAIN_WINDOW);
    let nodes = &update.nodes;
    let root = update.tree.expect("第一次给的带树的信息").root;
    let (_, window) = nodes.iter().find(|(id, _)| *id == root).expect("根在里面");
    assert_eq!(
        (window.role(), window.label()),
        (Role::Window, Some("表单"))
    );
    assert!(
        nodes
            .iter()
            .all(|(_, node)| node.role() != Role::GenericContainer && node.role() != Role::Unknown),
        "行、列不出现"
    );
    let (_, save) = find(nodes, Role::Button, "保存");
    assert!(save.supports_action(Action::Click));
    find(nodes, Role::Button, "删除");
    let (_, hidden) = find(nodes, Role::Switch, "显示隐藏文件");
    assert_eq!(hidden.toggled(), Some(Toggled::False));
    let field = nodes
        .iter()
        .find(|(_, node)| node.role() == Role::TextInput)
        .expect("有输入框");
    assert_eq!(field.1.placeholder(), Some("名字"));
    let (_, third) = find(nodes, Role::ListBoxOption, "第 2 行");
    assert_eq!(
        (third.position_in_set(), third.size_of_set()),
        (Some(3), Some(100)),
        "第几项、一共几项"
    );
    let list = nodes
        .iter()
        .find(|(_, node)| node.role() == Role::ListBox)
        .expect("有列表");
    assert!(
        list.1.children().len() < 20,
        "只有看得见的几行：{}",
        list.1.children().len()
    );
}

#[test]
fn a_screen_reader_presses_toggles_selects_and_focuses() {
    let mut harness = Harness::new(Form::default(), WIDTH, HEIGHT);
    harness.settle();
    let nodes = tree(&mut harness);
    act(
        &mut harness,
        Action::Click,
        find(&nodes, Role::Button, "保存").0,
    );
    act(
        &mut harness,
        Action::Click,
        find(&nodes, Role::Button, "删除").0,
    );
    act(
        &mut harness,
        Action::Click,
        find(&nodes, Role::Switch, "显示隐藏文件").0,
    );
    act(
        &mut harness,
        Action::Click,
        find(&nodes, Role::ListBoxOption, "第 4 行").0,
    );
    let app = harness.runtime.app();
    assert_eq!((app.saved, app.deleted, app.hidden), (1, 1, true));
    assert_eq!(app.selection, Selection::only(4));
    let nodes = tree(&mut harness);
    assert_eq!(
        find(&nodes, Role::Switch, "显示隐藏文件").1.toggled(),
        Some(Toggled::True)
    );
    assert_eq!(
        find(&nodes, Role::ListBoxOption, "第 4 行").1.is_selected(),
        Some(true)
    );
    // 聚焦输入框：光标出来，读屏软件的焦点也在它上面。
    let field = nodes
        .iter()
        .find(|(_, node)| node.role() == Role::TextInput)
        .expect("有输入框")
        .0;
    act(&mut harness, Action::Focus, field);
    assert!(harness.runtime.text_cursor(MAIN_WINDOW).is_some());
    assert_eq!(harness.runtime.accessibility_tree(MAIN_WINDOW).focus, field);
}

#[test]
fn an_open_menu_reads_its_items_and_takes_the_focus() {
    let mut harness = Harness::new(Form::default(), WIDTH, HEIGHT);
    harness.settle();
    let label = harness
        .runtime
        .bounds_of::<crate::ContextMenu<Form>>(MAIN_WINDOW)[0];
    let (x, y) = (f64::from(label.x) + 10.0, f64::from(label.y) + 5.0);
    harness.send(tondo::InputEvent::PointerMoved { x, y });
    harness.send(tondo::InputEvent::PointerPressed {
        x,
        y,
        button: tondo::PointerButton::Secondary,
    });
    harness.send(tondo::InputEvent::PointerReleased {
        x,
        y,
        button: tondo::PointerButton::Secondary,
    });
    harness.settle();
    let update = harness.runtime.accessibility_tree(MAIN_WINDOW);
    let (menu, _) = update
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Menu)
        .expect("开着的菜单读得出");
    assert_eq!(update.focus, *menu, "菜单开着时焦点在菜单上");
    let (open, _) = find(&update.nodes, Role::MenuItem, "打开");
    // 按下键挪到第一项：只重画了高亮，读屏软件照样拿到新树，焦点在那一项上。
    harness.send(tondo::InputEvent::Key(tondo::KeyInput {
        key: tondo::Key::Down,
        text: None,
        modifiers: tondo::Modifiers::default(),
    }));
    harness.settle();
    let update = harness
        .runtime
        .accessibility_update(MAIN_WINDOW)
        .expect("键盘停的那一项变了");
    assert_eq!(update.focus, open);
    act(&mut harness, Action::Click, open);
    assert_eq!(harness.runtime.app().opened, 1);
    assert!(
        harness.runtime.popups(MAIN_WINDOW).is_empty(),
        "点了以后收起"
    );
}

/// 窗口窄得光标那一行没有地方了：没报出去的不能当焦点，读屏那边的库会崩。
#[test]
fn the_focus_never_points_at_a_row_that_does_not_show() {
    let mut harness = Harness::new(Form::default(), WIDTH, HEIGHT);
    harness.settle();
    let rows = harness.runtime.bounds_of::<crate::List<Form>>(MAIN_WINDOW)[0];
    harness.click(f64::from(rows.x) + 20.0, f64::from(rows.y) + 10.0);
    harness.settle();
    let nodes = tree(&mut harness);
    let (first, _) = find(&nodes, Role::ListBoxOption, "第 0 行");
    assert_eq!(harness.runtime.accessibility_tree(MAIN_WINDOW).focus, first);
    let size = tondo::Size {
        width: 1,
        height: HEIGHT,
    };
    harness.runtime.configure(MAIN_WINDOW, size, 1.0);
    harness.resize(size.width, size.height);
    harness.settle();
    let update = harness.runtime.accessibility_tree(MAIN_WINDOW);
    assert!(update.nodes.iter().any(|(id, _)| *id == update.focus));
}

#[test]
fn a_new_tree_only_when_something_readable_changed() {
    let mut harness = Harness::new(Form::default(), WIDTH, HEIGHT);
    harness.settle();
    harness.runtime.accessibility_tree(MAIN_WINDOW);
    assert!(harness.runtime.accessibility_update(MAIN_WINDOW).is_none());
    // 悬停只是样子变了。
    let save = harness
        .runtime
        .bounds_of::<crate::Button<Form>>(MAIN_WINDOW)[0];
    harness.send(tondo::InputEvent::PointerMoved {
        x: f64::from(save.x) + 5.0,
        y: f64::from(save.y) + 5.0,
    });
    harness.settle();
    assert!(harness.runtime.accessibility_update(MAIN_WINDOW).is_none());
    harness.change(|app| app.name = "报告".into());
    harness.settle();
    let update = harness
        .runtime
        .accessibility_update(MAIN_WINDOW)
        .expect("输入框里的字变了");
    let field = update
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::TextInput)
        .expect("有输入框");
    assert_eq!(field.1.value(), Some("报告"));
}
