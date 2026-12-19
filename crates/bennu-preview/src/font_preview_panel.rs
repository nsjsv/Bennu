//! 字体预览面板：族名、一行事实，下面是解码进程用这个字体排的样张。空格窗口、文件选择对话框和
//! 侧边面板共用。

use bennu_localization::tr;
use bennu_theme::scrollbar::{enhanced_scrollbar, ScrollbarAxis};
use bennu_theme::styles::{
    enhanced_scrollbar_style, enhanced_vertical_scrollbar_direction, muted_text_color,
};
use bennu_theme::typography::{BOLD, TITLE_SIZE};
use iced::widget::{column, image, text};
use iced::{ContentFit, Element, Length};

use crate::audio_track_text::fact_line;
use crate::font_preview::{FontFacts, FontOutlines, FontPreview};
use crate::panel_text::readable_text;
use crate::scroll_wiring::ScrollRegionWiring;
use crate::text_highlight::HighlightPalette;
use crate::text_status_bar::group_digits;

const PANEL_PADDING: f32 = 16.0;

pub(crate) fn font_preview_panel<'a, Message>(
    font: &'a FontPreview,
    palette: HighlightPalette,
    scroll: ScrollRegionWiring<'a, Message>,
) -> Element<'a, Message>
where
    Message: 'static,
{
    let specimen = match palette {
        HighlightPalette::Light => &font.for_light_theme,
        HighlightPalette::Dark => &font.for_dark_theme,
    };
    let content = column![
        readable_text(font.facts.family.clone())
            .size(TITLE_SIZE)
            .font(BOLD),
        readable_text(fact_line(style_facts(&font.facts))).style(muted),
        readable_text(fact_line(technical_facts(&font.facts))).style(muted),
        image(specimen.clone())
            .width(Length::Fill)
            .content_fit(ContentFit::ScaleDown),
    ]
    .spacing(8)
    .padding(PANEL_PADDING)
    .width(Length::Fill);
    scroll.scrollable(content.into(), |scroller| {
        enhanced_scrollbar(
            scroller
                .width(Length::Fill)
                .height(Length::Fill)
                .direction(enhanced_vertical_scrollbar_direction())
                .style(enhanced_scrollbar_style),
            ScrollbarAxis::Vertical,
        )
    })
}

fn muted(theme: &iced::Theme) -> text::Style {
    text::Style {
        color: Some(muted_text_color(theme)),
    }
}

/// 「Regular · Fira Sans Regular」：档的名字和全名（全名和族名加档名一样时只说一遍）。
pub(crate) fn style_facts(facts: &FontFacts) -> Vec<String> {
    let mut parts: Vec<String> = facts.style.iter().cloned().collect();
    if let Some(full_name) = &facts.full_name {
        let is_family_and_style = parts
            .first()
            .is_some_and(|style| *full_name == format!("{} {style}", facts.family));
        if *full_name != facts.family && !is_family_and_style {
            parts.push(full_name.clone());
        }
    }
    parts
}

pub(crate) fn technical_facts(facts: &FontFacts) -> Vec<String> {
    let mut parts = Vec::new();
    match facts.outlines {
        FontOutlines::TrueType => parts.push(tr!("TrueType outlines")),
        FontOutlines::Cff => parts.push(tr!("PostScript outlines")),
        FontOutlines::Unknown => {}
    }
    if facts.variable {
        parts.push(tr!("Variable"));
    }
    if facts.monospaced {
        parts.push(tr!("Monospaced"));
    }
    parts.push(tr!("%1 glyphs", group_digits(u64::from(facts.glyph_count))));
    if facts.faces > 1 {
        parts.push(tr!("%1 faces in this collection", facts.faces.to_string()));
    }
    parts.extend(facts.version.iter().cloned());
    parts
}
