//! 输入框、能选的字自带的右键菜单：剪切、复制、粘贴、全选（只用鼠标的人靠它复制）。菜单挂在控件下面，点了交回
//! 控件（[`Event::Command`]），要做的事在控件里。菜单上的字由应用按界面语言给（[`crate::App::labels`]）。
//!
//! 应用自己写的、能选字的控件（预览里按需读的大文档）也用它：事件里 [`EditMenu::open_on`]、[`EditMenu::close_on`]、
//! [`EditCommand::of`]，排版时 [`EditMenu::sync_labels`] 再把 [`EditMenu::panel`] 交给 `LayoutCx::set_float`。

use std::rc::Rc;

use tondo::{PointerButton, PopupSide};

use super::menu::menu_panel;
use super::menu_item::{menu_item, separator};
use crate::element::Element;
use crate::widget::{Anchor, Change, Event, EventCx, LayoutCx};
use crate::Labels;

/// 菜单里点了哪一项。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditCommand {
    Cut,
    Copy,
    Paste,
    SelectAll,
}

impl EditCommand {
    const ALL: [EditCommand; 4] = [Self::Cut, Self::Copy, Self::Paste, Self::SelectAll];

    /// 交回控件的事件里是哪一项。
    pub fn of(event: &Event) -> Option<Self> {
        match event {
            Event::Command(code) => Self::ALL.get(*code as usize).copied(),
            _ => None,
        }
    }
}

/// 只读的字只有复制、全选；输入框还有剪切、粘贴。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Editing {
    ReadOnly,
    Editable,
}

#[derive(Default)]
pub struct EditMenu {
    /// 开着的话，在控件上哪一点（逻辑像素，相对控件左上角）。
    at: Option<(f32, f32)>,
    /// 开过几次：每次开都是新的一块菜单，从头弹出来。
    opened: u32,
    labels: Rc<Labels>,
}

impl EditMenu {
    /// 在控件上右键按下：在按的地方开菜单。是右键按下就用掉这个事件。
    pub fn open_on<S>(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> bool {
        let Event::PointerPressed {
            x,
            y,
            button: PointerButton::Secondary,
        } = *event
        else {
            return false;
        };
        let (bounds, scale) = (cx.bounds(), cx.scale());
        self.opened += 1;
        self.at = Some((
            (x - f64::from(bounds.x)) as f32 / scale,
            (y - f64::from(bounds.y)) as f32 / scale,
        ));
        cx.invalidate(Change::LAYOUT);
        true
    }

    /// 菜单该收起来了（点了一项、点了别处、按了 Esc）：是这个事件就用掉。
    pub fn close_on<S>(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> bool {
        if !matches!(event, Event::Dismiss) {
            return false;
        }
        self.at = None;
        cx.invalidate(Change::LAYOUT);
        true
    }

    /// 排版时拿应用给的字（换了界面语言，下次开的菜单就是新的字）。
    pub fn sync_labels<S>(&mut self, cx: &LayoutCx<'_, S>) {
        if !Rc::ptr_eq(&self.labels, &cx.shared.labels) {
            self.labels = Rc::clone(&cx.shared.labels);
        }
    }

    /// 开着时的菜单；没选中字时剪切、复制是灰的。
    pub fn panel<S: 'static>(&self, editing: Editing, has_selection: bool) -> Option<Element<S>> {
        let (x, y) = self.at?;
        let labels = &self.labels;
        let item = |label: &str, command: EditCommand, enabled: bool| {
            let item = menu_item(label);
            match enabled {
                true => item.command(command as u32),
                false => item,
            }
        };
        let mut items = Vec::new();
        if editing == Editing::Editable {
            items.push(item(&labels.cut, EditCommand::Cut, has_selection));
        }
        items.push(item(&labels.copy, EditCommand::Copy, has_selection));
        if editing == Editing::Editable {
            items.push(item(&labels.paste, EditCommand::Paste, true));
            items.push(separator());
        }
        items.push(item(&labels.select_all, EditCommand::SelectAll, true));
        let anchor = Anchor {
            area: Some((x, y, 0.0, 0.0)),
            side: PopupSide::Below,
        };
        Some(menu_panel(items, anchor, false).key(self.opened))
    }
}
