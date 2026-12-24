//! 视图模式（列表/大图/多栏）状态与跨模式不变量。当前目录与确认集
//! 的唯一读取口（`target_directory` / `selected_paths`）、切换时的派生
//! 状态清理（展开/悬停/type-ahead）与主选中项揭示、以及随模式变化的
//! 几何（可见缩略图区间、翻页步长、网格光标位移、滚动揭示行矩形）
//! 全部集中在本模块：其余模块消费这里的方法，禁止各自按模式分支。

use std::path::Path;

use bennu_theme::icon_grid_geometry::{self, IconGridDirection};
use file_core::entry::FileKind;

use super::{DirectoryListing, PickerSession, SessionEffect};
use crate::picker_session::PickerLocation;

/// portal 大图固定默认档图标边长（主软件 DEFAULT_ICON_GRID_SIZE 同值）。
pub(crate) const ICON_GRID_EDGE: u32 = 96;
/// 列表行内缩略图请求档位：与主软件 normal 桶同 key 布局（多栏栏内
/// 小缩略图同档）。
pub(super) const LIST_THUMBNAIL_EDGE: u32 = 96;
/// 列表视口宽度未测量（首帧探针未回）时的列数估算基准：窗口默认宽。
const FALLBACK_VIEWPORT_WIDTH: f32 = 820.0;

/// portal 视图模式。多栏视图由 09-23-filechooser-columns-view 实现：
/// 状态先行（含持久化枚举值），按钮暂不渲染。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum PickerViewMode {
    #[default]
    List,
    Icons,
    Columns,
}

impl PickerViewMode {
    /// portal.toml 的 view_mode 字段值 → 模式。未知值回落 List。
    pub(crate) fn from_storage_value(value: Option<&str>) -> Self {
        match value {
            Some("icons") => Self::Icons,
            Some("columns") => Self::Columns,
            _ => Self::List,
        }
    }

    pub(crate) fn storage_value(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Icons => "icons",
            Self::Columns => "columns",
        }
    }
}

impl PickerSession {
    /// 这个位置实际的显示方式。多栏要沿一串目录展开，回收站不是目录，选了多栏
    /// 也按列表显示。
    pub(crate) fn view_mode(&self) -> PickerViewMode {
        self.view_mode_when_chosen(self.chosen_view_mode)
    }

    /// 用户选的视图：视图按钮亮的、跨窗口记住的都是它。
    pub(crate) fn chosen_view_mode(&self) -> PickerViewMode {
        self.chosen_view_mode
    }

    fn view_mode_when_chosen(&self, chosen: PickerViewMode) -> PickerViewMode {
        match (&self.location, chosen) {
            // 回收站、搜索结果不是一棵目录树，没有栏可分。
            (PickerLocation::Trash | PickerLocation::Search(_), PickerViewMode::Columns) => {
                PickerViewMode::List
            }
            (_, chosen) => chosen,
        }
    }

    /// 确认/保存/记忆的目标目录唯一读取口：列表与大图 = 浏览目录；
    /// 多栏 = 焦点栏目录。回收站不是目录，没有。
    pub(crate) fn target_directory(&self) -> Option<&Path> {
        match self.view_mode() {
            PickerViewMode::List | PickerViewMode::Icons => self.location.directory(),
            PickerViewMode::Columns => Some(self.columns.focused_directory()),
        }
    }

    /// 视图切换：选中按路径原样带过去（新视图里不存在的自然丢掉）；离开多栏时目录 = 焦点栏目录、
    /// 它的扫描内容上移为根列表；进入多栏时栏链 = [当前目录]，只选中一个文件夹时追加它的子栏；
    /// 展开、悬停、type-ahead 作废；列表与大图的主选中项等新几何的探针回信后再揭示。
    pub(crate) fn select_view_mode(&mut self, mode: PickerViewMode) -> SessionEffect {
        if mode == self.chosen_view_mode {
            return SessionEffect::None;
        }
        // 过渡按实际显示方式算：回收站里在列表和多栏之间换，显示不变，只记下选择。
        let shown_mode = self.view_mode_when_chosen(mode);
        if shown_mode == self.view_mode() {
            self.chosen_view_mode = mode;
            return SessionEffect::None;
        }
        if self.view_mode() == PickerViewMode::Columns {
            let focused = self.columns.focused_directory().to_path_buf();
            if self.current_directory() != Some(focused.as_path()) {
                // 焦点栏扫描内容上移为根列表（还在扫时保持 Pending，回信按新目录回填）。
                self.listing = self
                    .expansions
                    .remove(&focused)
                    .map(|state| state.listing)
                    .unwrap_or(DirectoryListing::Pending);
                self.location = PickerLocation::Directory(focused);
            }
        }
        self.expansions.clear();
        self.chosen_view_mode = mode;
        self.keyboard_nav.reset();
        if shown_mode == PickerViewMode::Columns {
            return self.begin_columns_chain();
        }
        self.refresh_rows();
        SessionEffect::None
    }

    /// 进入多栏：栏链 = [当前目录]；只选中了一个文件夹时追加它的子栏（扫描随打开效果发起）。
    fn begin_columns_chain(&mut self) -> SessionEffect {
        // 只有目录会显示成多栏（见 `view_mode()`）。
        let Some(root) = self.current_directory().map(Path::to_path_buf) else {
            return SessionEffect::None;
        };
        self.columns.reset(root);
        self.refresh_rows();
        let selected = self.selected_paths();
        if let [only] = selected.as_slice() {
            let opens_child = self
                .column_entries_iter(0)
                .any(|entry| entry.path() == only && entry.followed_kind() == FileKind::Directory);
            if opens_child {
                return self.columns_open_child(0, only.clone());
            }
        }
        SessionEffect::None
    }

    /// 翻页步长（条目数）：列表与大图按主滚动区一屏，多栏按焦点栏一屏；视口还没量到时按固定条数。
    pub(super) fn page_step_entries_or_fallback(&self) -> isize {
        match self.view_mode() {
            PickerViewMode::Columns => self.columns_page_rows(),
            PickerViewMode::List | PickerViewMode::Icons => super::keyboard_nav::PAGE_FALLBACK_ROWS,
        }
        .max(1)
    }

    /// 大图网格列数：视口宽（探针缓存）不足时按窗口默认宽估算。
    pub(crate) fn icon_grid_column_count(&self) -> usize {
        icon_grid_geometry::column_count_for_width(self.icon_grid_viewport_width(), ICON_GRID_EDGE)
    }

    /// 当前视图每行条目数：列表 1；大图 = 网格列数。
    fn entries_per_row(&self) -> usize {
        match self.view_mode() {
            PickerViewMode::Icons => self.icon_grid_column_count(),
            PickerViewMode::List | PickerViewMode::Columns => 1,
        }
    }

    /// 方向键的光标位移（条目数）：大图 ↑↓ = ∓列数、←→ = ±1；
    /// 列表 ↑↓ = ∓1。列表的 ←→ 返回 None（折叠开关归键盘路由的
    /// 既有逻辑，大图无展开语义）。
    pub(crate) fn cursor_move_delta(&self, direction: IconGridDirection) -> Option<isize> {
        match self.view_mode() {
            PickerViewMode::Icons => {
                let columns = self.entries_per_row().max(1) as isize;
                Some(match direction {
                    IconGridDirection::Up => -columns,
                    IconGridDirection::Down => columns,
                    IconGridDirection::Left => -1,
                    IconGridDirection::Right => 1,
                })
            }
            PickerViewMode::List | PickerViewMode::Columns => match direction {
                IconGridDirection::Up => Some(-1),
                IconGridDirection::Down => Some(1),
                IconGridDirection::Left | IconGridDirection::Right => None,
            },
        }
    }

    /// 这个视图里的缩略图要多大：大图一档，列表和多栏的行内小图一档。
    pub(crate) fn thumbnail_edge_for_view(&self) -> u32 {
        match self.view_mode() {
            PickerViewMode::Icons => icon_grid_geometry::thumbnail_edge(ICON_GRID_EDGE),
            PickerViewMode::List | PickerViewMode::Columns => LIST_THUMBNAIL_EDGE,
        }
    }

    fn icon_grid_viewport_width(&self) -> f32 {
        FALLBACK_VIEWPORT_WIDTH
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dbus_file_chooser::PickerResolution;
    use crate::picker_request::{PickerKind, PickerRequestSpec};
    use crate::picker_session::scan::{DirectoryScanOutcome, DirectoryScanResult};
    use crate::picker_session::{PickerSession, SessionMessage};
    use file_core::entry::{DirectoryEntry, EntryMetadata, FileKind};

    fn session_with_entries(names: &[(&str, FileKind)]) -> PickerSession {
        let (reply, _receiver) = tokio::sync::oneshot::channel::<PickerResolution>();
        let base = tempfile::tempdir().unwrap();
        let mut session = PickerSession::new(
            &PickerRequestSpec {
                kind: PickerKind::OpenFile {
                    multiple: true,
                    directory: false,
                },
                accept_label: None,
                title: None,
                filters: Vec::new(),
                active_filter: None,
                start_folder: None,
                choices: Vec::new(),
            },
            "/req/view-mode".to_string(),
            base.keep(),
            crate::picker_session::DisplayChoices::viewing(
                crate::picker_session::PickerViewMode::List,
            ),
            reply,
        );
        let entries = names
            .iter()
            .map(|&(name, kind)| {
                DirectoryEntry::new(
                    session.current_directory().unwrap().join(name),
                    kind,
                    EntryMetadata::default(),
                    false,
                )
            })
            .collect();
        session.apply_scan(DirectoryScanResult {
            location: session.location().clone(),
            outcome: Ok(DirectoryScanOutcome {
                entries,
                ..Default::default()
            }),
        });
        session
    }

    fn storage_value_of(memory_toml: &str) -> Option<String> {
        crate::location::PortalMemory::parse_for_test(memory_toml)
            .stored_view_mode()
            .map(str::to_owned)
    }

    #[test]
    fn storage_values_round_trip_and_unknown_values_fall_back_to_list() {
        assert_eq!(
            PickerViewMode::from_storage_value(None),
            PickerViewMode::List
        );
        assert_eq!(
            PickerViewMode::from_storage_value(
                storage_value_of("view_mode = \"list\"\n").as_deref()
            ),
            PickerViewMode::List
        );
        assert_eq!(
            PickerViewMode::from_storage_value(
                storage_value_of("view_mode = \"icons\"\n").as_deref()
            ),
            PickerViewMode::Icons
        );
        // Columns 已放开：持久化值直接承接多栏视图。
        assert_eq!(
            PickerViewMode::from_storage_value(
                storage_value_of("view_mode = \"columns\"\n").as_deref()
            ),
            PickerViewMode::Columns
        );
        assert_eq!(PickerViewMode::Columns.storage_value(), "columns");
        assert_eq!(
            PickerViewMode::from_storage_value(
                storage_value_of("view_mode = \"gibberish\"\n").as_deref()
            ),
            PickerViewMode::List
        );
        assert_eq!(PickerViewMode::List.storage_value(), "list");
        assert_eq!(PickerViewMode::Icons.storage_value(), "icons");
    }

    #[test]
    fn switching_to_icons_clears_expansions_but_keeps_root_selection() {
        let mut session = session_with_entries(&[
            ("branch", FileKind::Directory),
            ("deep.txt", FileKind::File),
            ("kept.txt", FileKind::File),
        ]);
        // 展开第一行后同时选中深层子条目与根级条目。
        session.update(session.expand_toggle(0));
        session.apply_scan(DirectoryScanResult {
            location: PickerLocation::Directory(
                session.current_directory().unwrap().join("branch"),
            ),
            outcome: Ok(DirectoryScanOutcome {
                entries: vec![DirectoryEntry::new(
                    session.current_directory().unwrap().join("branch/deep.txt"),
                    FileKind::File,
                    EntryMetadata::default(),
                    false,
                )],
                ..Default::default()
            }),
        });
        assert!(session.rows().len() > 3);
        // 行序：branch(0)、branch/deep.txt(1)、deep.txt(2)、kept.txt(3)。
        session.update(session.entry_click(1, false, false));
        session.update(session.entry_click(3, true, false));
        assert_eq!(session.selected_paths().len(), 2);
        let deep_path = session.current_directory().unwrap().join("branch/deep.txt");

        session.update(SessionMessage::ViewModeSelected {
            mode: PickerViewMode::Icons,
        });

        // 行集合回到根条目；深层选中丢弃、根级选中保留。
        assert_eq!(session.rows().len(), 3);
        let paths = session.selected_paths();
        assert!(!paths.contains(&deep_path));
        assert_eq!(
            paths,
            vec![session.current_directory().unwrap().join("kept.txt")]
        );
    }

    #[test]
    fn switching_to_same_mode_is_a_no_op() {
        let mut session = session_with_entries(&[("a.txt", FileKind::File)]);
        session.update(session.entry_click(0, false, false));
        let effect = session.update(SessionMessage::ViewModeSelected {
            mode: PickerViewMode::List,
        });
        assert!(matches!(effect, crate::picker_session::SessionEffect::None));
    }

    #[test]
    fn list_left_right_delegate_to_expansion_toggle() {
        let session = session_with_entries(&[("a.txt", FileKind::File)]);
        // 列表的 ←→ 不产生位移（键盘路由转目录行折叠开关）。
        assert_eq!(session.cursor_move_delta(IconGridDirection::Left), None);
        assert_eq!(session.cursor_move_delta(IconGridDirection::Right), None);
        assert_eq!(session.cursor_move_delta(IconGridDirection::Up), Some(-1));
        assert_eq!(session.cursor_move_delta(IconGridDirection::Down), Some(1));
    }

    #[test]
    fn selected_paths_and_target_directory_are_the_single_read_path() {
        let mut session = session_with_entries(&[("a.txt", FileKind::File)]);
        session.update(session.entry_click(0, false, false));
        assert_eq!(session.target_directory(), session.current_directory());
        assert_eq!(
            session.selected_paths(),
            vec![session.current_directory().unwrap().join("a.txt")]
        );
    }
}
