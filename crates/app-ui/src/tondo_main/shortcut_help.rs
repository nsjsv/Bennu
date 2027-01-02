//! F1 快捷键一览：说明在左，键画成一个个键帽在右，一组组分两栏排，长了中间滚。一打开就能打字筛，按说明、按键都行，
//! 筛出来的排成一栏。字照着当前的键位、动作库、字母键模式现排。

use bennu_theme::icons::IconSymbol;
use tondo::FontWeight;
use tondo_ui::{
    button, column, container, fill, gathering, paragraph, row, scroll, swap, text, text_input,
    Align, Corner, Edges, Element, TextSize, Tone,
};

use super::dialogs::hint;
use super::MainShell;
use crate::app::shortcut_help::{ShortcutHelp, ShortcutHelpMessage};
use crate::model::Message;
use crate::shortcuts::{shortcut_help_sections, HelpKeys, HelpRow, HelpSection};

pub(super) const WIDTH: f32 = 820.0;
/// 窗口再高也只到这么高：两栏的字太长看着累。
const MAX_HEIGHT: f32 = 680.0;
const SECTION_GAP: f32 = 22.0;
const ROW_GAP: f32 = 6.0;
const CAP: f32 = 22.0;
/// 一起按的几个键挨着，几种按法之间隔开。
const CAP_GAP: f32 = 3.0;
const WAY_GAP: f32 = 10.0;
/// 一行最多这么多个键帽，绑得多的一种按法一行，不把说明挤没。
const LINE_CAPS: usize = 6;

pub(super) fn shortcut_help(shell: &MainShell, help: &ShortcutHelp) -> Element<MainShell> {
    let browser = &shell.browser;
    let sections = shortcut_help_sections(
        &browser.keymap(),
        browser.action_library.shortcut_targets(),
        browser.user_config().letter_mode,
    );
    let heading = row![
        text(tr!("Keyboard Shortcuts"))
            .size(TextSize::Title)
            .width(fill()),
        button(tr!("Customize…"))
            .plain()
            .on_press(|shell: &mut MainShell| {
                shell.dispatch(send(ShortcutHelpMessage::CustomizeRequested));
            }),
    ]
    .align(Align::Center);
    let filter = text_input(&help.query)
        .icon(shell.pictures.symbol(IconSymbol::Search))
        .placeholder(tr!("Search by name or key"))
        .clearable(tr!("Clear search text"))
        .autofocus()
        .on_change(|shell: &mut MainShell, query| {
            shell.dispatch(send(ShortcutHelpMessage::Filtered(query)));
        })
        .width(fill());
    let filtering = !help.query.trim().is_empty();
    // 打着字时 Esc 只清掉字，空着时才关掉这一页。
    let filter = match filtering {
        true => filter.on_cancel(|shell: &mut MainShell| {
            shell.dispatch(send(ShortcutHelpMessage::Filtered(String::new())));
        }),
        false => filter,
    };
    let listed = match filtering {
        true => found(sections, &help.query),
        false => all(sections),
    };
    container(
        column![heading, filter, swap(listed.key(filtering)).crossfading(),]
            .gap(14.0)
            .height(fill()),
    )
    .max_height(MAX_HEIGHT)
    .into()
}

fn send(message: ShortcutHelpMessage) -> Message {
    Message::ShortcutHelp(message)
}

/// 两栏按行数大致对半分：每一组放进当时短的那一栏。
fn all(sections: Vec<HelpSection>) -> Element<MainShell> {
    let mut columns: [Vec<Element<MainShell>>; 2] = [Vec::new(), Vec::new()];
    let mut heights = [0usize; 2];
    for section in sections {
        let shorter = usize::from(heights[1] < heights[0]);
        heights[shorter] += section.rows.len() + 2;
        let mut rows = vec![section_title(section.title)];
        rows.extend(section.rows.into_iter().map(help_row));
        columns[shorter].push(column(rows).gap(ROW_GAP).into());
    }
    let [left, right] = columns.map(|sections| column(sections).gap(SECTION_GAP).width(fill()));
    scroll(row![left, right].gap(36.0).width(fill()))
        .height(fill())
        .into()
}

/// 对得上的：多了少了一条的撑开、收起。
fn found(sections: Vec<HelpSection>, query: &str) -> Element<MainShell> {
    let mut rows = Vec::new();
    for section in sections
        .into_iter()
        .filter_map(|section| section.matching(query))
    {
        let group = section.title.clone();
        // 和上一组隔开；跟着这一组一起来去。
        let above = if rows.is_empty() {
            0.0
        } else {
            SECTION_GAP - ROW_GAP
        };
        let title = container(section_title(section.title)).padding(Edges {
            top: above,
            ..Edges::ZERO
        });
        rows.push(Element::from(title).key(("组", &group)));
        rows.extend(section.rows.into_iter().map(|help| {
            let name = help.label.clone();
            help_row(help).key((&group, name))
        }));
    }
    if rows.is_empty() {
        rows.push(hint(tr!("No matches")).key("没有"));
    }
    scroll(gathering(rows).gap(ROW_GAP)).height(fill()).into()
}

fn section_title(title: String) -> Element<MainShell> {
    text(title).weight(FontWeight::Semibold).into()
}

fn help_row(help: HelpRow) -> Element<MainShell> {
    // 说明长了折行，不截掉。
    let label = paragraph(help.label).selectable(false).width(fill());
    let (keys, align): (Element<MainShell>, _) = match help.keys {
        HelpKeys::Pressed(ways) => {
            let crowded = ways.iter().map(Vec::len).sum::<usize>() > LINE_CAPS;
            let ways = ways.into_iter().map(caps).collect();
            match crowded {
                // 说明挨着头一行，不然看着像头一行是上一条的。
                true => (
                    column(ways).gap(CAP_GAP).align(Align::End).into(),
                    Align::Start,
                ),
                false => (row(ways).gap(WAY_GAP).into(), Align::Center),
            }
        }
        HelpKeys::Written(words) => (
            text(words).size(TextSize::Caption).tone(Tone::Muted).into(),
            Align::Center,
        ),
    };
    row![label, keys]
        .gap(12.0)
        .align(align)
        .width(fill())
        .into()
}

/// 一种按法：一起按的几个键帽。
fn caps(keys: Vec<String>) -> Element<MainShell> {
    let cap = |key: String| {
        container(text(key).size(TextSize::Caption).weight(FontWeight::Medium))
            .center()
            .padding(Edges::symmetric(0.0, 6.0))
            .height(CAP)
            .background(Tone::High)
            .corner(Corner::Checkbox)
            .into()
    };
    row(keys.into_iter().map(cap).collect()).gap(CAP_GAP).into()
}
