//! 造输入框，和应用给它设的东西。

use std::ops::Range;
use std::rc::Rc;

use tondo::TextEdit;

use crate::units::{fill, Align, Frame, Length};
use crate::widgets::edit_menu::EditMenu;
use crate::widgets::icon::Icon;
use crate::widgets::press::{Clicks, Stretch};
use crate::widgets::scroller::Scroller;

use super::motion::Motion;
use super::shape::Lines;
use super::{Shown, TextInput};

/// 单行输入框。`value` 是应用里的值，改了通过 `on_change` 交回应用。
pub fn text_input<S: 'static>(value: impl Into<String>) -> TextInput<S> {
    field(value.into(), Lines::Single, Shown::Plain)
}

/// 密码框：单行，每个字画成一个点；选中的不能复制、剪切，也不进主选区（别处中键粘不出密码）；双击就全选（密码里
/// 没有词）。
pub fn password_input<S: 'static>(value: impl Into<String>) -> TextInput<S> {
    field(value.into(), Lines::Single, Shown::Masked)
}

/// 原地改的一行字（文件名）：框跟着字变宽，到 `most`（逻辑像素）宽折行、长高；回车是提交，打不进换行。字离框比别的
/// 输入框近，好盖在原来的字上（[`crate::in_place`]）。
pub fn folded_input<S: 'static>(value: impl Into<String>, most: f32) -> TextInput<S> {
    let align = Align::Start;
    let mut input = field(value.into(), Lines::Folded { most, align }, Shown::Plain);
    input.frame.width = Length::Hug;
    input
}

/// 多行输入框：按宽度折行，至少三行高，内容多了跟着长高，长到八行就在框里滚。
pub fn text_area<S: 'static>(value: impl Into<String>) -> TextInput<S> {
    field(value.into(), Lines::Multi { rows: 3 }, Shown::Plain)
}

fn field<S: 'static>(value: String, lines: Lines, shown: Shown) -> TextInput<S> {
    let mut edit = TextEdit::default();
    edit.set_text(value.clone());
    TextInput {
        motion: Motion::new(value.is_empty()),
        scroller: Scroller::new(tondo::Axis::Vertical),
        value,
        placeholder: String::new(),
        invalid: false,
        icon: None,
        clear: None,
        over_clear: false,
        lines,
        shown,
        on_change: None,
        on_submit: None,
        on_cancel: None,
        on_past_end: None,
        on_backspace_when_empty: None,
        select_on_focus: None,
        select_all_requests: 0,
        wants_focus: None,
        autofocus: false,
        on_focus: None,
        has_focus: false,
        frame: Frame {
            width: fill(),
            height: Length::Hug,
        },
        edit,
        shaped: None,
        clicks: Clicks::default(),
        stretch: Stretch::default(),
        dragging: false,
        column: None,
        height: 0.0,
        menu: EditMenu::default(),
    }
}

impl<S: 'static> TextInput<S> {
    /// 空着时显示的淡字。
    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// 字前面放一个图标。
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// 有字时最右边出一个叉，点了清空，光标留在框里。`label` 是读屏软件念的名字。
    pub fn clearable(mut self, label: impl Into<String>) -> Self {
        self.clear = Some(label.into());
        self
    }

    /// 多行输入框至少几行高。
    pub fn rows(mut self, rows: u32) -> Self {
        if let Lines::Multi { .. } = self.lines {
            self.lines = Lines::Multi { rows: rows.max(1) };
        }
        self
    }

    /// 折着行的（[`folded_input`]）字比框窄时怎么摆：和它盖着的字一样。
    pub(crate) fn folded_align(mut self, to: Align) -> Self {
        if let Lines::Folded { align, .. } = &mut self.lines {
            *align = to;
        }
        self
    }

    /// 值不对（名字里有不能用的字）：框一直用警示色圈着。
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self.motion.invalid_from_start(invalid);
        self
    }

    pub fn on_change(mut self, action: impl Fn(&mut S, String) + 'static) -> Self {
        self.on_change = Some(Rc::new(action));
        self
    }

    /// 单行输入框按回车做什么。
    pub fn on_submit(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_submit = Some(Rc::new(action));
        self
    }

    /// 按 Esc 做什么（放弃改名）：先做它，焦点再走。和点到别处走了焦点分得开。
    pub fn on_cancel(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_cancel = Some(Rc::new(action));
        self
    }

    /// 光标已经在最后、没选着字时按 → 或 End 做什么（收下灰着接在后面的建议，像终端里那样）。不给时照常挪光标。
    pub fn on_past_end(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_past_end = Some(Rc::new(action));
        self
    }

    /// 框已经空着时按退格做什么（删掉前面的标签）。删最后一个字的那一下不算。
    pub fn on_backspace_when_empty(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_backspace_when_empty = Some(Rc::new(action));
        self
    }

    /// 拿到焦点时选中 `range`（字节）：改名时选中不带扩展名的那段，打字直接换掉它。
    pub fn select_on_focus(mut self, range: Range<usize>) -> Self {
        self.select_on_focus = Some(range);
        self
    }

    /// 框已经开着、有焦点时应用要把字全选上（再按一次编辑地址的快捷键）：每要一次把 `requests` 加一。
    pub fn select_all_requests(mut self, requests: u64) -> Self {
        self.select_all_requests = requests;
        self
    }

    /// 该不该有键盘焦点（按 `/` 跳到搜索框）。和 [`Self::on_focus`] 一起用：点进去、按 Esc
    /// 出来也交回应用，两边对得上。
    pub fn focused(mut self, focused: bool) -> Self {
        self.wants_focus = Some(focused);
        self
    }

    /// 一出现就拿键盘焦点，之后焦点去了别处也不抢回来（打开的查找条：点进正文选字，焦点留在正文）。应用不用记
    /// 焦点在不在这里；要记的用 [`Self::focused`]。
    pub fn autofocus(mut self) -> Self {
        self.autofocus = true;
        self
    }

    /// 焦点来了、走了做什么。
    pub fn on_focus(mut self, action: impl Fn(&mut S, bool) + 'static) -> Self {
        self.on_focus = Some(Rc::new(action));
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.frame.width = width.into();
        self
    }
}
