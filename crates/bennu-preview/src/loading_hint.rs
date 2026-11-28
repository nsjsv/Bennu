//! 加载久了才显出来的「加载中」：转圈加一行有光扫过的灰字，放在内容区正中。预览窗口、侧边面板
//! 和主程序里等结果的地方（搜索）共用一个样子。

use iced::widget::{column, container};
use iced::{Alignment, Element, Length};

use bennu_localization::tr;
use bennu_theme::controls::spinner;

use crate::preview_reveal::{preview_reveal, RevealPhase};
use crate::shimmer_text::shimmer_text;

const SPINNER_SIZE: f32 = 28.0;

pub(crate) fn loading_hint<'a, Message: 'a>() -> Element<'a, Message> {
    waiting_hint(tr!("Loading preview..."))
}

/// 在等、说不准多久：半秒内等到了就一直空着（不闪），过了才淡入转圈和这行字。铺满给它的
/// 地方、放在正中；画法和预览加载一样，它在的位置换成别的内容就没了。
pub fn delayed_waiting_hint<'a, Message: 'a>(label: String) -> Element<'a, Message> {
    preview_reveal(RevealPhase::Waiting, waiting_hint(label))
}

fn waiting_hint<'a, Message: 'a>(label: String) -> Element<'a, Message> {
    let spinner = spinner(SPINNER_SIZE);
    let label = shimmer_text(label);
    container(
        column![spinner, label]
            .spacing(12)
            .align_x(Alignment::Center),
    )
    .center(Length::Fill)
    .into()
}
