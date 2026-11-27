//! 加载久了才显出来的「加载中」：转圈加一行有光扫过的灰字，放在内容区正中。窗口和侧边面板共用。

use iced::widget::{column, container};
use iced::{Alignment, Element, Length};

use bennu_localization::tr;
use bennu_theme::controls::spinner;

use crate::shimmer_text::shimmer_text;

const SPINNER_SIZE: f32 = 28.0;

pub(crate) fn loading_hint<'a, Message: 'a>() -> Element<'a, Message> {
    let spinner = spinner(SPINNER_SIZE);
    let label = shimmer_text(tr!("Loading preview..."));
    container(
        column![spinner, label]
            .spacing(12)
            .align_x(Alignment::Center),
    )
    .center(Length::Fill)
    .into()
}
