//! F1 快捷键一览：一组组分两栏排，长了中间滚。字和 iced 版同一份（照着当前的键位、动作库、字母键模式现排）。

use tondo::FontWeight;
use tondo_ui::{
    column, container, fill, paragraph, row, scroll, text, Element, Length, TextSize, Tone,
};

use super::MainShell;
use crate::shortcuts::{shortcut_help_sections, HelpSection};

pub(super) const WIDTH: f32 = 820.0;
/// 窗口再高也只到这么高：两栏的字太长看着累。
const MAX_HEIGHT: f32 = 680.0;
const KEYS_WIDTH: f32 = 180.0;
const SECTION_GAP: f32 = 18.0;

pub(super) fn shortcut_help(shell: &MainShell) -> Element<MainShell> {
    let browser = &shell.browser;
    let sections = shortcut_help_sections(
        &browser.keymap(),
        browser.action_library.shortcut_targets(),
        browser.user_config().letter_mode,
    );
    // 两栏按行数大致对半分：每一组放进当时短的那一栏。
    let mut columns: [Vec<Element<MainShell>>; 2] = [Vec::new(), Vec::new()];
    let mut heights = [0usize; 2];
    for section in sections {
        let shorter = usize::from(heights[1] < heights[0]);
        heights[shorter] += section.rows.len() + 2;
        columns[shorter].push(section_view(section));
    }
    let [left, right] = columns;
    let body = scroll(
        row![
            tondo_ui::column(left).gap(SECTION_GAP).width(fill()),
            tondo_ui::column(right).gap(SECTION_GAP).width(fill()),
        ]
        .gap(28.0)
        .width(fill()),
    )
    .background(Tone::Popover)
    .height(Length::Shrink);
    container(
        column![text(tr!("Keyboard Shortcuts")).size(TextSize::Title), body]
            .gap(12.0)
            .height(Length::Shrink),
    )
    .max_height(MAX_HEIGHT)
    .into()
}

fn section_view(section: HelpSection) -> Element<MainShell> {
    let mut rows = vec![Element::from(
        text(section.title).weight(FontWeight::Semibold),
    )];
    rows.extend(section.rows.into_iter().map(|help| {
        row![
            text(help.keys).size(TextSize::Caption).width(KEYS_WIDTH),
            // 说明长了折行，不截掉。
            paragraph(help.label)
                .size(TextSize::Caption)
                .tone(Tone::Muted)
                .width(fill()),
        ]
        .gap(8.0)
        .into()
    }));
    tondo_ui::column(rows).gap(6.0).into()
}
