//! 没有内容可预览时的卡片：类型图标、名字、一行「类型 · 大小」，整块居中。空格窗口、文件选择
//! 对话框和侧边面板共用这一个函数——它不是错误，不画警告。

use bennu_theme::file_icons::FileIconStyle;
use bennu_theme::icons::{icon_tone_style, IconTone};
use bennu_theme::styles::muted_text_color;
use bennu_theme::typography::{BOLD, TITLE_SIZE};
use iced::alignment::Horizontal;
use iced::widget::{column, container};
use iced::{Alignment, Element, Length};

use crate::audio_track_text::fact_line;
use crate::entry_icons::path_entry_icon;
use crate::formatting::format_file_size;
use crate::panel_text::readable_text;
use crate::preview::FileFacts;

const ICON_EDGE: f32 = 64.0;
const MAX_WIDTH: f32 = 420.0;

pub(crate) fn file_facts_panel<'a, Message: 'static>(
    facts: &FileFacts,
    icon_style: FileIconStyle,
) -> Element<'a, Message> {
    let name = facts.path.file_name().unwrap_or(facts.path.as_os_str());
    let details = fact_line(
        facts
            .type_name
            .iter()
            .cloned()
            .chain(facts.size.map(format_file_size)),
    );
    let content = column![
        path_entry_icon(icon_style, facts.kind, &facts.path).view(
            ICON_EDGE,
            icon_tone_style(IconTone::Normal),
            1.0
        ),
        readable_text(name.to_string_lossy().into_owned())
            .size(TITLE_SIZE)
            .font(BOLD)
            .align_x(Horizontal::Center),
        readable_text(details)
            .style(|theme: &iced::Theme| iced::widget::text::Style {
                color: Some(muted_text_color(theme)),
            })
            .align_x(Horizontal::Center),
    ]
    .spacing(8)
    .max_width(MAX_WIDTH)
    .align_x(Alignment::Center);
    container(content).center(Length::Fill).into()
}
