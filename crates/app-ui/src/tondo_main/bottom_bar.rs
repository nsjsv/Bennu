//! 内容区底下那条：用户排在底部的几项（选中统计、隐藏文件开关、按钮……）。一项都没有时不占地方。

use bennu_theme::icons::IconSymbol;
use tondo_ui::{
    container, fill, icon, item, row, rule, text, tooltip, Align, Edges, Element, TextSize, Tone,
};

use super::toolbar::{strip, with_toolbar_menu};
use super::MainShell;
use crate::app::toolbar::BOTTOM_ROW_HEIGHT;
use crate::formatting::format_file_size;
use crate::model::Message;
use crate::toolbar::{ToolbarBar, ToolbarItem};

const INSET: f32 = 16.0;
const SUMMARY_ICON: f32 = 14.0;

pub(super) fn bottom_bar(shell: &MainShell) -> Option<Element<MainShell>> {
    let browser = &shell.browser;
    let layout = &browser.user_config().toolbars;
    let slots: Vec<(Option<usize>, ToolbarItem)> = layout
        .items(ToolbarBar::Bottom)
        .iter()
        .cloned()
        .enumerate()
        .map(|(index, item)| (Some(index), item))
        .collect();
    let rows = browser.bottom_toolbar_rows();
    if rows.is_empty() {
        return None;
    }
    let strips = rows
        .iter()
        .enumerate()
        .map(|(at, row_items)| {
            container(strip(shell, ToolbarBar::Bottom, at, &slots, row_items))
                .height(BOTTOM_ROW_HEIGHT)
                .into()
        })
        .collect();
    Some(
        tondo_ui::column(vec![
            rule().into(),
            with_toolbar_menu(
                shell,
                container(tondo_ui::column(strips))
                    .padding(Edges {
                        left: INSET,
                        right: INSET,
                        ..Edges::ZERO
                    })
                    .width(fill())
                    .into(),
            ),
        ])
        .into(),
    )
}

/// 选中统计：几个文件夹、几个文件、选中的多大 / 一共多大；后面是隐藏了几项，点了显示或藏起来。分屏时每个
/// 窗格一组，竖线隔开。
pub(super) fn selection_summary(shell: &MainShell) -> Element<MainShell> {
    let browser = &shell.browser;
    let symbol = |symbol| {
        icon(shell.pictures.symbol(symbol))
            .size(SUMMARY_ICON)
            .tone(Tone::Muted)
    };
    let caption = |value: String| text(value).size(TextSize::Caption).tone(Tone::Muted);
    let mut groups: Vec<Element<MainShell>> = Vec::new();
    for entry in browser.pane_status_strip_entries() {
        if !groups.is_empty() {
            groups.push(caption("|".to_owned()).into());
        }
        let mut group: Vec<Element<MainShell>> = Vec::new();
        if let Some(selection) = entry.selection {
            if selection.directory_count > 0 {
                group.push(symbol(IconSymbol::Folder).into());
                group.push(caption(selection.directory_count.to_string()).into());
            }
            if selection.file_count > 0 {
                group.push(symbol(IconSymbol::File).into());
            }
        }
        let total = entry
            .visible_files_total_size_bytes
            .map(format_file_size)
            .unwrap_or_else(|| "-".to_owned());
        // 有选中时是「选中的 / 一共」，没有时只写一共多大。
        let size = match entry.selection {
            Some(selection) if selection.file_count > 0 => format!(
                "{} · {} / {}",
                selection.file_count,
                format_file_size(selection.file_total_bytes),
                total
            ),
            Some(selection) => format!(
                "{} / {}",
                format_file_size(selection.file_total_bytes),
                total
            ),
            None => total,
        };
        group.push(caption(size).into());
        if let Some(hidden) = entry.hidden_entry_count {
            let ghost = match browser.options.include_hidden {
                true => IconSymbol::GhostX,
                false => IconSymbol::Ghost,
            };
            let toggle = row![symbol(ghost), caption(hidden.to_string())]
                .gap(4.0)
                .align(Align::Center)
                .padding(4);
            group.push(
                tooltip(
                    item(toggle).on_press(|shell: &mut MainShell| {
                        shell.dispatch(Message::ShowHiddenFilesToggled);
                    }),
                    tr!("Show Hidden Files"),
                )
                .into(),
            );
        }
        groups.push(row(group).gap(6.0).align(Align::Center).into());
    }
    row(groups).gap(16.0).align(Align::Center).into()
}
