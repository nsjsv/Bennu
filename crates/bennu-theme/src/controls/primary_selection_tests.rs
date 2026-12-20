//! PRIMARY 选区包装的不变量：选区定下来才写、写过不重写、密码框不写；
//! 中键把 PRIMARY 经输入框自己的编辑消息粘贴进去。
//!
//! 用 iced 的空渲染器 `()` 直接驱动 `Widget::update`。空渲染器的文字命中测试永远没有结果，
//! 点击和拖选落在第 0 个字符：测试里点哪儿都等于点到最前面，所以“点击处”只能验证成
//! “光标确实被点击挪到了点击处”（粘贴出现在最前面而不是原光标处）。空渲染器的多行编辑器
//! 读不出选区，多行输入区只验证粘贴消息和事件通路。

use iced::advanced::clipboard::{self, Clipboard};
use iced::advanced::widget::Tree;
use iced::advanced::{layout, mouse, Layout, Shell};
use iced::{Element, Event, Length, Point, Rectangle, Size, Theme};


#[derive(Debug, Clone, PartialEq)]
enum Message {
}

#[derive(Default)]
struct FakeClipboard {
    standard: Option<String>,
    primary: Option<String>,
    primary_writes: Vec<String>,
}

impl Clipboard for FakeClipboard {
    fn read(&self, kind: clipboard::Kind) -> Option<String> {
        match kind {
            clipboard::Kind::Standard => self.standard.clone(),
            clipboard::Kind::Primary => self.primary.clone(),
        }
    }

    fn write(&mut self, kind: clipboard::Kind, contents: String) {
        match kind {
            clipboard::Kind::Standard => self.standard = Some(contents),
            clipboard::Kind::Primary => {
                self.primary_writes.push(contents.clone());
                self.primary = Some(contents);
            }
        }
    }
}

struct Harness<'a> {
    element: Element<'a, Message, Theme, ()>,
    tree: Tree,
    node: layout::Node,
    clipboard: FakeClipboard,
    messages: Vec<Message>,
}

impl<'a> Harness<'a> {
    fn new(element: impl Into<Element<'a, Message, Theme, ()>>) -> Self {
        let mut element = element.into();
        let mut tree = Tree::new(&element);
        let limits = layout::Limits::new(Size::ZERO, Size::new(200.0, 120.0));
        let node = element.as_widget_mut().layout(&mut tree, &(), &limits);
        Self {
            element,
            tree,
            node,
            clipboard: FakeClipboard::default(),
            messages: Vec::new(),
        }
    }

    fn bounds(&self) -> Rectangle {
        self.node.bounds()
    }

    fn inside(&self) -> mouse::Cursor {
        mouse::Cursor::Available(self.bounds().center())
    }

    fn outside(&self) -> mouse::Cursor {
        mouse::Cursor::Available(Point::new(self.bounds().width + 50.0, 0.0))
    }

    /// 返回这次事件是否被捕获。
    fn send(&mut self, event: Event, cursor: mouse::Cursor) -> bool {
        self.dispatch(event, cursor, false)
    }

    fn dispatch(&mut self, event: Event, cursor: mouse::Cursor, already_captured: bool) -> bool {
        let bounds = self.bounds();
        let mut shell = Shell::new(&mut self.messages);
        if already_captured {
            shell.capture_event();
        }
        self.element.as_widget_mut().update(
            &mut self.tree,
            &event,
            Layout::new(&self.node),
            cursor,
            &(),
            &mut self.clipboard,
            &mut shell,
            &bounds,
        );
        shell.is_event_captured()
    }

}

fn press(button: mouse::Button) -> Event {
    Event::Mouse(mouse::Event::ButtonPressed(button))
}

fn release(button: mouse::Button) -> Event {
    Event::Mouse(mouse::Event::ButtonReleased(button))
}

/// 记下每次指针移动时收到的指针位置：看包装交给被包控件的是哪一点。
struct CursorProbe(std::rc::Rc<std::cell::RefCell<Vec<Option<Point>>>>);

impl iced::advanced::Widget<Message, Theme, ()> for CursorProbe {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &(),
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn draw(
        &self,
        _tree: &Tree,
        _renderer: &mut (),
        _theme: &Theme,
        _style: &iced::advanced::renderer::Style,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
    }

    fn update(
        &mut self,
        _tree: &mut Tree,
        event: &Event,
        _layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &(),
        _clipboard: &mut dyn Clipboard,
        _shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        if let Event::Mouse(mouse::Event::CursorMoved { .. }) = event {
            self.0.borrow_mut().push(cursor.position());
        }
    }
}

fn moved(position: Point) -> (Event, mouse::Cursor) {
    (
        Event::Mouse(mouse::Event::CursorMoved { position }),
        mouse::Cursor::Available(position),
    )
}

/// 多行文字控件（信息面板的值也是）的拖选只认落在自己范围里的指针：在控件里按下左键后，
/// 拖到上面、下面、左右出界，交给它的都是范围里的点（上面是开头，下面是结尾）；松开以后、
/// 或者左键是在别处按下的，指针原样交过去。
#[test]
fn a_drag_started_inside_follows_the_pointer_out_of_the_control() {
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let mut harness = Harness::new(Element::new(super::primary_selection::PrimarySelection {
        inner: Element::new(CursorProbe(seen.clone())),
        selection: None,
        accepts_paste: false,
    }));
    let bounds = harness.bounds();
    let (right, bottom) = (bounds.width - 0.5, bounds.height - 0.5);
    let drag_to = |harness: &mut Harness<'_>, point: Point| {
        let (event, cursor) = moved(point);
        harness.send(event, cursor);
        seen.borrow_mut().pop().expect("the control saw the move")
    };

    let inside = harness.inside();
    harness.send(press(mouse::Button::Left), inside);
    let below = Point::new(10.0, bounds.height + 40.0);
    assert_eq!(
        drag_to(&mut harness, below),
        Some(Point::new(right, bottom))
    );
    let above = Point::new(150.0, -30.0);
    assert_eq!(drag_to(&mut harness, above), Some(Point::new(0.0, 0.0)));
    let off_to_the_right = Point::new(bounds.width + 60.0, 50.0);
    assert_eq!(
        drag_to(&mut harness, off_to_the_right),
        Some(Point::new(right, 50.0))
    );
    let off_to_the_left = Point::new(-20.0, 50.0);
    assert_eq!(
        drag_to(&mut harness, off_to_the_left),
        Some(Point::new(0.0, 50.0))
    );
    let within = Point::new(40.0, 30.0);
    assert_eq!(drag_to(&mut harness, within), Some(within));

    harness.send(release(mouse::Button::Left), inside);
    assert_eq!(drag_to(&mut harness, below), Some(below));

    harness.send(press(mouse::Button::Left), harness.outside());
    assert_eq!(drag_to(&mut harness, below), Some(below));
}
