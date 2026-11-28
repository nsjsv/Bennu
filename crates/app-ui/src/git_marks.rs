//! 名字后面的 git 标记：文件一个字母，文件夹一个点。颜色是轻重：冲突红、没暂存橙、没跟踪蓝、
//! 全暂存绿，用标签的同一套主题色，深浅主题都看得清。

use file_core::git_status::GitTone;
use iced::widget::{container, text};
use iced::{Element, Length, Theme};

use crate::app::git_status::GitMark;
use crate::model::Message;
use crate::tags::TagColorLook;
use file_core::TagColor;

fn tone_color(tone: GitTone) -> TagColor {
    match tone {
        GitTone::Conflict => TagColor::Red,
        GitTone::Unstaged => TagColor::Orange,
        GitTone::Untracked => TagColor::Blue,
        GitTone::Staged => TagColor::Green,
    }
}

/// 和名字一样大、加粗；占一个字宽，字母宽窄不同时后面的标签圆点也对得齐。
pub(crate) fn git_mark_view(mark: GitMark, size: f32) -> Element<'static, Message> {
    let (label, tone) = match mark {
        GitMark::Letter(letter, tone) => (letter, tone),
        GitMark::Folder(tone) => ("•", tone),
    };
    let color = tone_color(tone);
    container(
        text(label)
            .size(size)
            .font(bennu_theme::typography::BOLD)
            .style(move |theme: &Theme| text::Style {
                color: Some(color.color(theme)),
            }),
    )
    .center_x(Length::Fixed(size))
    .into()
}
