use std::fmt;

use iced::Element;

use super::settings_group::{dropdown_row, settings_group, RowNote, SettingsRow};
use crate::app::font_settings::{FontRole, InstalledFontList};
use crate::app::FileBrowser;
use crate::model::Message;
use bennu_theme::controls::dropdown;
use bennu_theme::typography::{DEFAULT_TEXT_SIZE, TEXT_SIZE_CHOICES};

/// 下拉里的一项：字体家族名，空串是「系统默认」（跟随 fontconfig）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FontPickOption<'a>(&'a str);

impl fmt::Display for FontPickOption<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() {
            return formatter.write_str(&tr!("System default"));
        }
        formatter.write_str(self.0)
    }
}

pub(super) fn font_settings_group(browser: &FileBrowser) -> Element<'_, Message> {
    settings_group(
        tr!("Fonts"),
        None,
        vec![
            font_row(browser, FontRole::Interface, tr!("Interface font"), None),
            font_row(
                browser,
                FontRole::Monospace,
                tr!("Monospace font"),
                Some(RowNote::Hint(tr!("Code previews and the terminal"))),
            ),
            text_size_row(browser),
        ],
    )
}

/// 下拉里的一档正文字号，默认那档标出来。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TextSizeOption(u16);

impl fmt::Display for TextSizeOption {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 == DEFAULT_TEXT_SIZE {
            return formatter.write_str(&tr!("%1 (default)", self.0));
        }
        write!(formatter, "{}", self.0)
    }
}

fn text_size_row(browser: &FileBrowser) -> SettingsRow<'static> {
    dropdown_row(
        tr!("Text size"),
        Some(RowNote::Hint(tr!("Icons and spacing scale with the text"))),
        dropdown(
            TEXT_SIZE_CHOICES.map(TextSizeOption).to_vec(),
            Some(TextSizeOption(browser.user_config().interface_text_size)),
            |selected| Message::TextSizeSelected(selected.0),
        ),
    )
}

fn font_row<'a>(
    browser: &'a FileBrowser,
    role: FontRole,
    title: String,
    note: Option<RowNote>,
) -> SettingsRow<'a> {
    let config = browser.user_config();
    let chosen = match role {
        FontRole::Interface => config.interface_font.as_str(),
        FontRole::Monospace => config.monospace_font.as_str(),
    };
    let mut options = vec![FontPickOption("")];
    if let InstalledFontList::Read(fonts) = &browser.installed_fonts {
        let families = match role {
            FontRole::Interface => &fonts.families,
            FontRole::Monospace => &fonts.monospace,
        };
        options.extend(families.iter().map(|family| FontPickOption(family)));
    }
    // 列表还没读完、或选的字体已经卸掉：选中项照样要显示出来。
    if !options.contains(&FontPickOption(chosen)) {
        options.push(FontPickOption(chosen));
    }

    dropdown_row(
        title,
        note,
        dropdown(options, Some(FontPickOption(chosen)), move |selected| {
            Message::FontSelected(role, selected.0.to_owned())
        }),
    )
}
