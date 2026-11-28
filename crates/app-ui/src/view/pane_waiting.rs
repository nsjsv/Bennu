//! 窗格在等结果（在搜、一条都还没到）：内容区正中是和预览加载同一个等待提示，半秒内到了就
//! 一直空着，不闪。

use iced::widget::{container, Stack};
use iced::{Element, Length, Padding};

use crate::model::Message;

/// 提示盖在窗格上面、从 `top` 往下的那一块正中。提示淡入时先铺一层底色再渐渐透明，所以表头
/// 这类要一直看得见的东西得在 `top` 以上。
pub(crate) fn pane_waiting<'a>(
    surface: Element<'a, Message>,
    label: String,
    top: f32,
) -> Element<'a, Message> {
    let hint = container(bennu_preview::delayed_waiting_hint(label))
        .padding(Padding::ZERO.top(top))
        .width(Length::Fill)
        .height(Length::Fill);
    Stack::with_children([surface, hint.into()])
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}
