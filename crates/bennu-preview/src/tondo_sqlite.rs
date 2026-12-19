//! Tondo 画的停靠栏 SQLite：左边表的列表（上面一个筛选框，每个表一行名字一行行数），中间一条能拖的缝，右边选中的
//! 表的前 200 行。和 iced 版（`sqlite_preview_panel` 的 `tables_tab`）看的是同一份状态（[`SqlitePreviewState`]）；
//! 停靠栏里和 iced 版一样没有 SQL 那一页。数据到之前右边空着，不闪「加载中」。

use std::rc::Rc;

use bennu_localization::tr;
use tondo_ui::{
    column, container, fill, list, scroll, split, table, text, text_input, Axis, Edges, Element,
    Selection, TextSize, Tone,
};

use crate::engine::{SqlitePreviewState, SQLITE_DATA_MIN_WIDTH, SQLITE_TABLES_MIN_WIDTH};
use crate::preview_message::PreviewMessage;
use crate::sqlite_preview::{SqliteDatabasePreview, SqlitePreviewMessage};
use crate::sqlite_preview_panel::cell_text;
use crate::tondo_panel::PreviewHost;

/// 表列表一行多高：名字一行、行数一行小字。
const TABLE_ROW_HEIGHT: f32 = 44.0;
const GAP: f32 = 6.0;

fn send(message: SqlitePreviewMessage) -> PreviewMessage {
    PreviewMessage::SqlitePreview(message)
}

pub(crate) fn sqlite_dock<H: PreviewHost>(host: &H, preview: &SqliteDatabasePreview) -> Element<H> {
    if preview.tables.is_empty() {
        return container(text(tr!("This database has no tables")).tone(Tone::Muted))
            .center()
            .width(fill())
            .height(fill())
            .into();
    }
    let state = host
        .preview_engine()
        .sqlite_preview
        .as_ref()
        .expect("SQLite 的内容和它的会话状态在引擎里同一步建好");
    let data: Element<H> = match &state.table_data {
        Some(data) => {
            let header = data
                .columns
                .iter()
                .map(|name| text(name.clone()).into())
                .collect();
            let rows = data
                .rows
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|cell| text(cell_text(cell)).into())
                        .collect()
                })
                .collect();
            let mut parts: Vec<Element<H>> = vec![table(header, rows).into()];
            if data.truncated {
                parts.push(
                    text(tr!("Only the first 200 rows are shown."))
                        .size(TextSize::Caption)
                        .tone(Tone::Muted)
                        .into(),
                );
            }
            scroll(column(parts).gap(GAP).padding(Edges::all(GAP))).into()
        }
        None => container(column![]).width(fill()).height(fill()).into(),
    };
    split(Axis::Horizontal, table_list(preview, state), data)
        .at(state.tables_width)
        .min(SQLITE_TABLES_MIN_WIDTH, SQLITE_DATA_MIN_WIDTH)
        .on_resize(|host: &mut H, width| {
            host.dispatch_preview(send(SqlitePreviewMessage::TablesResized(width)))
        })
        .into()
}

/// 筛选框和筛出来的表：点一个就看它的数据。
fn table_list<H: PreviewHost>(
    preview: &SqliteDatabasePreview,
    state: &SqlitePreviewState,
) -> Element<H> {
    let filter = state.table_filter.to_lowercase();
    let shown: Vec<(String, u64)> = preview
        .tables
        .iter()
        .filter(|table| filter.is_empty() || table.name.to_lowercase().contains(&filter))
        .map(|table| (table.name.clone(), table.row_count))
        .collect();
    let input = text_input(state.table_filter.clone())
        .placeholder(tr!("Filter tables"))
        .on_change(|host: &mut H, value| {
            host.dispatch_preview(send(SqlitePreviewMessage::TableFilterChanged(value)))
        })
        .width(fill());
    let body: Element<H> = if shown.is_empty() {
        text(tr!("No tables match")).tone(Tone::Muted).into()
    } else {
        let selected = state
            .selected_table
            .as_ref()
            .and_then(|selected| shown.iter().position(|(name, _)| name == selected));
        let drawn = Rc::new(shown);
        let names = Rc::clone(&drawn);
        list(drawn.len(), TABLE_ROW_HEIGHT, move |_: &H, index| {
            let (name, rows) = &drawn[index];
            column![
                text(name.clone()).elide_middle(),
                text(rows.to_string())
                    .size(TextSize::Caption)
                    .tone(Tone::Muted),
            ]
            .gap(1.0)
            .padding(Edges::symmetric(5.0, 8.0))
            .width(fill())
            .into()
        })
        .selection(match selected {
            Some(index) => Selection::only(index),
            // 选中的表被筛掉了：列表里这时没有选中的。
            None => Selection::default(),
        })
        .on_select(move |host: &mut H, selection: Selection| {
            if let Some(index) = selection.cursor() {
                host.dispatch_preview(send(SqlitePreviewMessage::TableSelected(
                    names[index].0.clone(),
                )))
            }
        })
        .into()
    };
    column![container(input).padding(Edges::symmetric(0.0, GAP)), body,]
        .gap(GAP)
        .width(fill())
        .height(fill())
        .into()
}
