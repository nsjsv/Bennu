//! SQLite 的预览：左边表的列表（上面一个筛选框，每个表一行名字一行行数），中间一条能拖的缝，右边选中的表的前 200
//! 行。数据到之前右边空着，不闪「加载中」。预览窗口里多一页：打一句 SQL 看结果；停靠栏窄，没有这一页。

use std::rc::Rc;

use bennu_localization::tr;
use tondo_ui::{
    column, container, fill, list, scroll, segmented, space, split, table, text, text_input, Axis,
    Edges, Element, Selection, TextSize, Tone,
};

use crate::engine::{SqlitePreviewState, SQLITE_DATA_MIN_WIDTH, SQLITE_TABLES_MIN_WIDTH};
use crate::preview_message::PreviewMessage;
use crate::sqlite_preview::{
    SqliteCell, SqliteDatabasePreview, SqlitePreviewMessage, SqlitePreviewTab,
};
use crate::sqlite_preview_panel::cell_text;
use crate::tondo_panel::PreviewHost;

/// 表列表一行多高：名字一行、行数一行小字。
const TABLE_ROW_HEIGHT: f32 = 44.0;
const GAP: f32 = 6.0;
/// 输入框离四边多远：它的焦点圈、悬停圈画在框外面，贴着边会被裁掉。
const FIELD_INSET: f32 = 8.0;

fn send(message: SqlitePreviewMessage) -> PreviewMessage {
    PreviewMessage::SqlitePreview(message)
}

/// 预览窗口里的：上面选看表还是打 SQL。
pub(crate) fn sqlite_window<H: PreviewHost>(
    host: &H,
    preview: &SqliteDatabasePreview,
) -> Element<H> {
    let state = session(host);
    let (chosen, page) = match state.active_tab {
        SqlitePreviewTab::Tables => (0, sqlite_tables(host, preview)),
        SqlitePreviewTab::Sql => (1, sql_page(state)),
    };
    let tabs = segmented([tr!("Table Data"), tr!("SQL Query")], chosen).on_select(
        |host: &mut H, chosen| {
            let tab = [SqlitePreviewTab::Tables, SqlitePreviewTab::Sql][chosen];
            host.dispatch_preview(send(SqlitePreviewMessage::TabSelected(tab)))
        },
    );
    let tabs = container(tabs).padding(Edges {
        bottom: 0.0,
        ..Edges::all(FIELD_INSET)
    });
    column![tabs, page].width(fill()).height(fill()).into()
}

fn session<H: PreviewHost>(host: &H) -> &SqlitePreviewState {
    host.preview_engine()
        .sqlite_preview
        .as_ref()
        .expect("SQLite 的内容和它的会话状态在引擎里同一步建好")
}

/// 打一句 SQL，回车执行。查询期间留着上次的结果，新的到了直接换。
fn sql_page<H: PreviewHost>(state: &SqlitePreviewState) -> Element<H> {
    let input = text_input(state.sql_text.as_str())
        .placeholder(tr!("SQL query (Enter to run)"))
        .autofocus()
        .on_change(|host: &mut H, value| {
            host.dispatch_preview(send(SqlitePreviewMessage::SqlTextChanged(value)))
        })
        .on_submit(|host: &mut H| host.dispatch_preview(send(SqlitePreviewMessage::SqlSubmitted)))
        .width(fill());
    let outcome: Element<H> = match &state.sql_result {
        Some(Ok(outcome)) if outcome.columns.is_empty() => {
            note(tr!("Statement executed. No result rows."), Tone::Muted)
        }
        Some(Ok(outcome)) => rows_table(&outcome.columns, &outcome.rows, outcome.truncated),
        Some(Err(error)) => note(error.clone(), Tone::Danger),
        None => space(fill(), fill()).into(),
    };
    column![container(input).padding(Edges::all(FIELD_INSET)), outcome]
        .width(fill())
        .height(fill())
        .into()
}

fn note<H: PreviewHost>(words: String, tone: Tone) -> Element<H> {
    container(text(words).tone(tone))
        .padding(Edges::all(2.0 * GAP))
        .width(fill())
        .height(fill())
        .into()
}

/// 表头和各行；只读了前 200 行时下面说一句。
fn rows_table<H: PreviewHost>(
    columns: &[String],
    rows: &[Vec<SqliteCell>],
    truncated: bool,
) -> Element<H> {
    let header = columns
        .iter()
        .map(|name| text(name.clone()).into())
        .collect();
    let rows = rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|cell| text(cell_text(cell)).into())
                .collect()
        })
        .collect();
    let mut parts: Vec<Element<H>> = vec![table(header, rows).into()];
    if truncated {
        parts.push(
            text(tr!("Only the first 200 rows are shown."))
                .size(TextSize::Caption)
                .tone(Tone::Muted)
                .into(),
        );
    }
    scroll(column(parts).gap(GAP).padding(Edges::all(GAP))).into()
}

/// 表的列表和选中那个表的数据：停靠栏里就是它。
pub(crate) fn sqlite_tables<H: PreviewHost>(
    host: &H,
    preview: &SqliteDatabasePreview,
) -> Element<H> {
    if preview.tables.is_empty() {
        return container(text(tr!("This database has no tables")).tone(Tone::Muted))
            .center()
            .width(fill())
            .height(fill())
            .into();
    }
    let state = session(host);
    let data: Element<H> = match &state.table_data {
        Some(data) => rows_table(&data.columns, &data.rows, data.truncated),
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
    column![container(input).padding(Edges::all(FIELD_INSET)), body]
        .width(fill())
        .height(fill())
        .into()
}
