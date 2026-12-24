//! 回收站读出问题时文件区顶上一条：读失败了说为什么；有读不了的项时说几个，能展开看是哪些。

use bennu_theme::icons::IconSymbol;
use tondo_ui::{
    button, column, container, fill, icon, row, text, unfold, Align, Corner, Element, TextSize,
    Tone,
};

use super::MainShell;
use crate::model::Message;

/// 展开时最多列这么多条，再多只说还有几条。
const MAX_DETAILS: usize = 50;

pub(super) fn trash_notice(shell: &MainShell) -> Option<Element<MainShell>> {
    let trash = &shell.browser.trash_refresh;
    let warnings = trash
        .snapshot()
        .map(|snapshot| snapshot.skipped.as_slice())
        .unwrap_or_default();
    let refresh_error = trash.last_error();
    if warnings.is_empty() && refresh_error.is_none() {
        return None;
    }
    let summary = refresh_error.map_or_else(
        || tr!("Trash loaded with %1 warning(s)", warnings.len()),
        |error| tr!("Trash refresh failed: %1", error),
    );
    let expanded = trash.warning_details_expanded();
    let mut heading = vec![
        Element::from(icon(shell.pictures.symbol(IconSymbol::TriangleAlert)).tone(Tone::Danger)),
        text(summary).width(fill()).into(),
    ];
    if !warnings.is_empty() {
        let label = match expanded {
            true => tr!("Hide warning details"),
            false => tr!("Show warning details"),
        };
        heading.push(
            button(label)
                .plain()
                .on_press(|shell: &mut MainShell| shell.dispatch(Message::TrashWarningsToggled))
                .into(),
        );
    }
    let heading = row(heading).gap(8.0).align(Align::Center).width(fill());
    let details = expanded.then(|| {
        let mut details: Vec<Element<MainShell>> = Vec::new();
        details.extend(warnings.iter().take(MAX_DETAILS).map(|warning| {
            text(format!("{}: {}", warning.path.display(), warning.message))
                .size(TextSize::Caption)
                .elide_middle()
                .width(fill())
                .into()
        }));
        if warnings.len() > MAX_DETAILS {
            details.push(
                text(tr!("%1 more warning(s)", warnings.len() - MAX_DETAILS))
                    .size(TextSize::Caption)
                    .into(),
            );
        }
        column(details).gap(5.0).width(fill()).into()
    });
    let content = column![heading, unfold(details).gap(5.0)];
    Some(
        container(content.padding(10).width(fill()))
            .background(Tone::DangerSoft)
            .corner(Corner::Control)
            .width(fill())
            .into(),
    )
}
