//! 一个窗格这次画哪几列、每列怎么分宽。表头、条目行、加载和传输占位行都从同一份排，
//! 列数和分宽对得上，上下对齐。

use std::rc::Rc;

use bennu_localization::WIDEST_FILE_SIZE;
use bennu_preview::formatting::WIDEST_TIME;
use bennu_theme::list_columns::{ColumnSizing, ListColumnSizing, ListColumns};
use iced::widget::Space;
use iced::{Element, Length};

use super::{ListGeometry, LIST_COLUMN_GAP_WIDTH, LIST_HEADER_PADDING};
use crate::app::panes::BrowserPaneView;
use crate::app::FileBrowser;
use crate::formatting::item_count_label;
use crate::list_cell_text::WIDEST_PERMISSIONS;
use crate::model::{ListColumnConfig, ListColumnKind, Message};

pub(crate) struct VisibleListColumns {
    configs: Vec<ListColumnConfig>,
    sizing: Rc<ListColumnSizing>,
}

impl VisibleListColumns {
    pub(crate) fn of_pane(
        browser: &FileBrowser,
        pane: BrowserPaneView<'_>,
        geometry: &ListGeometry,
    ) -> Self {
        let configs = browser
            .user_config()
            .list_view_preferences
            .visible_columns()
            .filter(|column| column.kind.applies_at(pane.location))
            .cloned()
            .collect::<Vec<_>>();
        // 表头和行的左右内边距：默认档两者一样，别的密度档行的跟着缩放，取大的。
        let row_chrome = (geometry.row_padding.left + geometry.row_padding.right)
            .max(f32::from(LIST_HEADER_PADDING[1]) * 2.0);
        let sizing = ListColumnSizing::new(
            configs
                .iter()
                .map(|column| column_sizing(column, geometry))
                .collect(),
            row_chrome,
        );
        Self { configs, sizing }
    }

    pub(crate) fn sizing(&self) -> Rc<ListColumnSizing> {
        self.sizing.clone()
    }

    /// 条目行：每列后面空一道分隔宽。
    pub(crate) fn row<'a>(
        &self,
        mut cell: impl FnMut(&ListColumnConfig) -> Element<'a, Message>,
    ) -> Element<'a, Message> {
        self.row_with_separators(|column| {
            (
                cell(column),
                Space::new()
                    .width(Length::Fixed(LIST_COLUMN_GAP_WIDTH))
                    .into(),
            )
        })
    }

    /// 表头：每列后面跟它自己的分隔（拖动改宽的热区）。
    pub(crate) fn row_with_separators<'a>(
        &self,
        mut cell: impl FnMut(&ListColumnConfig) -> (Element<'a, Message>, Element<'a, Message>),
    ) -> Element<'a, Message> {
        self.configs
            .iter()
            .fold(ListColumns::new(self.sizing.clone()), |row, column| {
                let (cell, separator) = cell(column);
                row.push(cell, separator)
            })
            .into()
    }
}

fn column_sizing(column: &ListColumnConfig, geometry: &ListGeometry) -> ColumnSizing {
    let header = column.kind.label();
    let text_size = geometry.text_size;
    match column.kind {
        ListColumnKind::Name => {
            // 名字前面：缩进（顶层为 0，但行里照样隔一个间距）、展开箭头、缩略图槽，各隔一个间距。
            let leading = geometry.toggle_width
                + geometry.icon_density.thumbnail_size()
                + 3.0 * geometry.row_spacing;
            ColumnSizing::name(column.width, header, leading, text_size)
        }
        ListColumnKind::Location => ColumnSizing::name(column.width, header, 0.0, text_size),
        ListColumnKind::Modified
        | ListColumnKind::Accessed
        | ListColumnKind::Created
        | ListColumnKind::Changed => {
            ColumnSizing::detail(column.width, header, [WIDEST_TIME.to_owned()], text_size)
        }
        // 文件夹按设置写项目数，四位数的项目数和最宽的大小一样要放得下。
        ListColumnKind::Size => ColumnSizing::detail(
            column.width,
            header,
            [WIDEST_FILE_SIZE.to_owned(), item_count_label(9999)],
            text_size,
        ),
        ListColumnKind::Permissions => ColumnSizing::detail(
            column.width,
            header,
            [WIDEST_PERMISSIONS.to_owned()],
            text_size,
        ),
        ListColumnKind::Kind
        | ListColumnKind::Owner
        | ListColumnKind::Group
        | ListColumnKind::Tags => ColumnSizing::detail(column.width, header, [], text_size),
    }
}
