//! 内容区底下那条：用户排在底部的几项（选中统计、隐藏文件开关、按钮……），侧栏藏着时最前面还有任务那一段。一项都没有时不占
//! 地方。

use bennu_theme::icons::IconSymbol;
use tondo_ui::{
    container, fill, icon, item, reveal, row, rule, space, text, tooltip, Align, Edges, Element,
    TextSize, Tone,
};

use super::toolbar::{strip, with_toolbar_menu};
use super::{task_strip, MainShell};
use crate::app::toolbar::BOTTOM_ROW_HEIGHT;
use crate::formatting::format_file_size;
use crate::model::Message;
use crate::toolbar::{ToolbarBar, ToolbarItem};

const INSET: f32 = 16.0;
const SUMMARY_ICON: f32 = 14.0;

pub(super) fn bottom_bar(shell: &MainShell) -> Option<Element<MainShell>> {
    let browser = &shell.browser;
    if !browser.bottom_bar_shown() {
        return None;
    }
    let layout = &browser.user_config().toolbars;
    let slots: Vec<(Option<usize>, ToolbarItem)> = layout
        .items(ToolbarBar::Bottom)
        .iter()
        .cloned()
        .enumerate()
        .map(|(index, item)| (Some(index), item))
        .collect();
    let mut tasks = Some(match browser.sidebar_visible() {
        true => None,
        false => task_strip::in_bottom_bar(shell),
    });
    let rows = browser.bottom_toolbar_rows();
    let strips = rows
        .iter()
        .enumerate()
        .map(|(at, row_items)| {
            let items = container(strip(shell, ToolbarBar::Bottom, at, &slots, row_items))
                .padding(Edges::symmetric(0.0, INSET))
                .width(fill())
                .height(BOTTOM_ROW_HEIGHT);
            match tasks.take() {
                Some(tasks) => row![reveal(tasks), items].into(),
                None => items.into(),
            }
        })
        .collect();
    Some(
        tondo_ui::column(vec![
            rule().into(),
            with_toolbar_menu(shell, tondo_ui::column(strips).width(fill()).into()),
        ])
        .into(),
    )
}

/// 选中统计：几个文件夹、几个文件、选中的多大 / 一共多大；后面是隐藏了几项，点了显示或藏起来。没有的不写。分屏时
/// 每个窗格一组，竖线隔开。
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
        // 选中了什么才写什么：从旁边撑出来，不选了收回去。
        let selection = entry.selection;
        let folders = selection.map_or(0, |selection| selection.directory_count);
        let files = selection.map_or(0, |selection| selection.file_count);
        let folders = (folders > 0).then(|| {
            let folders = caption(folders.to_string());
            let folders = row![symbol(IconSymbol::Folder), folders, space(0, 0)];
            folders.gap(6.0).align(Align::Center).into()
        });
        let files = (files > 0).then(|| row![symbol(IconSymbol::File), space(6, 0)].into());
        let mut group: Vec<Element<MainShell>> = Vec::new();
        let total = entry.visible_files_total_size_bytes.map(format_file_size);
        // 选中了文件时是「选中的 / 一共」，没选时只写一共多大。只选了文件夹时不写：挨着文件夹的个数，看着像它有这么大。
        let size = match selection {
            Some(chosen) if chosen.file_count > 0 => {
                let size = format_file_size(chosen.file_total_bytes);
                let chosen = format!("{} · {size}", chosen.file_count);
                Some(match total {
                    Some(total) => format!("{chosen} / {total}"),
                    None => chosen,
                })
            }
            Some(_) => None,
            None => total,
        };
        group.push(reveal(size.map(|size| caption(size).into())).into());
        let hidden = entry.hidden_entry_count.filter(|count| *count > 0);
        let hidden = hidden.map(|hidden| {
            let ghost = match browser.options.include_hidden {
                true => IconSymbol::GhostX,
                false => IconSymbol::Ghost,
            };
            let toggle = row![symbol(ghost), caption(hidden.to_string())]
                .gap(4.0)
                .align(Align::Center)
                .padding(4);
            tooltip(
                item(toggle).on_press(|shell: &mut MainShell| {
                    shell.dispatch(Message::ShowHiddenFilesToggled);
                }),
                tr!("Show Hidden Files"),
            )
            .into()
        });
        group.push(reveal(hidden).into());
        let sizes = row(group).gap(6.0).align(Align::Center);
        let group = row![reveal(folders), reveal(files), sizes];
        groups.push(group.align(Align::Center).into());
    }
    row(groups).gap(16.0).align(Align::Center).into()
}

#[cfg(test)]
#[path = "bottom_bar_tests.rs"]
mod tests;
