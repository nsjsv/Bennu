//! 选择窗口起始目录与视图模式的跨窗口记忆。记忆文件复用主应用的
//! `~/.config/bennu/` 配置目录，独立成 `portal.toml`，不与主程序配置耦合。
//! last_directory 与 view_mode 由同一个 `store_portal_memory` 原子写回，
//! 避免两个写者各写各的字段互相覆盖。

use std::path::{Path, PathBuf};

use file_core::FileKind;
use serde::{Deserialize, Serialize};

use crate::picker_session::conversion::{ImageSize, PhotoLocation};
use crate::picker_session::{DisplayChoices, ListSort, PickerViewMode};

const PORTAL_MEMORY_FILE: &str = "portal.toml";

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PortalMemory {
    pub(crate) last_directory: Option<PathBuf>,
    /// 视图模式（PickerViewMode::storage_value）；serde default 保证
    /// 旧版文件（无 view_mode 字段）照常解析。
    #[serde(default)]
    pub(crate) view_mode: Option<String>,
    /// 排序列与方向（`ListSort::storage_values`）；旧版文件没有，回落名称升序。
    #[serde(default)]
    pub(crate) sort_column: Option<String>,
    #[serde(default)]
    pub(crate) sort_direction: Option<String>,
    /// 显示隐藏文件（Ctrl+H）。
    #[serde(default)]
    pub(crate) show_hidden: bool,
    /// 上次关窗时的窗口大小（没最大化时的，逻辑像素）。
    #[serde(default)]
    pub(crate) window_width: Option<u32>,
    #[serde(default)]
    pub(crate) window_height: Option<u32>,
    /// 上次的侧栏宽度。
    #[serde(default)]
    pub(crate) sidebar_width: Option<u32>,
    /// 交出去的照片去掉拍摄地点（底栏的勾选框）。
    #[serde(default)]
    pub(crate) remove_photo_location: bool,
    /// 交出去的大图片缩小（底栏的勾选框）。
    #[serde(default)]
    pub(crate) shrink_large_images: bool,
}

impl PortalMemory {
    /// 测试辅助：从 TOML 文本解析（生产读取走 load_portal_memory）。
    #[cfg(test)]
    pub(crate) fn parse_for_test(text: &str) -> Self {
        toml::from_str(text).unwrap_or_default()
    }

    pub(crate) fn remembered_directory(&self) -> Option<&Path> {
        self.last_directory
            .as_deref()
            .filter(|dir| dir.is_absolute())
    }

    /// 存储的视图模式原始值（语义映射在 PickerViewMode::from_storage_value）。
    pub(crate) fn stored_view_mode(&self) -> Option<&str> {
        self.view_mode.as_deref()
    }

    /// 上次的窗口大小；没记过、比最小尺寸还小（手改坏了）就用默认的。
    pub(crate) fn window_size(&self) -> Option<bennu_ui_types::Size> {
        let minimum = crate::window_size::window_min_size();
        let width = self.window_width? as f32;
        let height = self.window_height? as f32;
        (width >= minimum.width && height >= minimum.height)
            .then(|| bennu_ui_types::Size::new(width, height))
    }

    /// 上次关窗时的显示方式。
    pub(crate) fn display_choices(&self) -> DisplayChoices {
        DisplayChoices {
            sidebar_width: self.sidebar_width.map(|width| width as f32),
            view_mode: PickerViewMode::from_storage_value(self.stored_view_mode()),
            list_sort: ListSort::from_storage_values(
                self.sort_column.as_deref(),
                self.sort_direction.as_deref(),
            ),
            show_hidden: self.show_hidden,
            photo_location: if self.remove_photo_location {
                PhotoLocation::Remove
            } else {
                PhotoLocation::Keep
            },
            image_size: if self.shrink_large_images {
                ImageSize::Shrunk
            } else {
                ImageSize::Original
            },
        }
    }
}

/// 起始目录优先级：调用方 `current_folder` > 上次记忆 > 主目录。
/// 各级候选必须存在且是目录，否则顺延下一级；在断着的网络盘上、到时间不答的也顺延，不然选过一次网络盘里的文件，
/// 断网以后哪个程序都打不开选择窗。记忆值由调用方注入，避免逻辑分支依赖真实 HOME 的文件状态。
pub(crate) async fn resolve_start_directory(
    current_folder: Option<&Path>,
    remembered_directory: Option<&Path>,
) -> PathBuf {
    for folder in [current_folder, remembered_directory].into_iter().flatten() {
        if kind_in_time(folder).await == Some(FileKind::Directory) {
            return folder.to_path_buf();
        }
    }
    file_core::app_dirs::home_dir()
}

/// 是文件还是文件夹（链接看它指向的）；没有、看不了、盘到时间不答的是 `None`。
pub(crate) async fn kind_in_time(path: &Path) -> Option<FileKind> {
    let looking = tokio::fs::metadata(path);
    let metadata = tokio::time::timeout(desktop_linux::DISK_ANSWERS_WITHIN, looking).await;
    Some(FileKind::of(metadata.ok()?.ok()?.file_type()))
}

/// 读取记忆；文件缺失、损坏视为无记忆。目录有效性由 `remembered_directory`
/// 在使用处判定。
pub(crate) fn load_portal_memory() -> PortalMemory {
    std::fs::read_to_string(file_core::app_dirs::app_config_dir().join(PORTAL_MEMORY_FILE))
        .ok()
        .and_then(|text| toml::from_str::<PortalMemory>(&text).ok())
        .unwrap_or_default()
}

/// 整体写回记忆；内容不变不写盘。先写临时文件再改名，读方永远不会
/// 观察到半个文件。
pub(crate) fn store_portal_memory(memory: &PortalMemory) {
    let config_dir = file_core::app_dirs::app_config_dir();
    if load_portal_memory() == *memory {
        return;
    }
    let Ok(text) = toml::to_string_pretty(memory) else {
        return;
    };
    if std::fs::create_dir_all(&config_dir).is_ok() {
        let path = config_dir.join(PORTAL_MEMORY_FILE);
        let staging = config_dir.join(format!("{PORTAL_MEMORY_FILE}.new"));
        if std::fs::write(&staging, text).is_ok() && std::fs::rename(&staging, path).is_err() {
            let _ = std::fs::remove_file(&staging);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 记忆文件读写依赖真实 HOME，测试只覆盖纯逻辑分支；涉及文件系统的
    // 行为通过 resolve_start_directory 的降级链验证（临时 HOME 不可移植
    // 的部分留给手动验收）。

    #[tokio::test]
    async fn resolve_prefers_existing_caller_folder() {
        let existing = tempfile::tempdir().unwrap();
        let remembered = tempfile::tempdir().unwrap();
        assert_eq!(
            resolve_start_directory(Some(existing.path()), Some(remembered.path())).await,
            existing.path()
        );
    }

    #[tokio::test]
    async fn resolve_prefers_remembered_when_caller_folder_missing() {
        let remembered = tempfile::tempdir().unwrap();
        assert_eq!(
            resolve_start_directory(
                Some(Path::new("/nonexistent-picker-folder")),
                Some(remembered.path())
            )
            .await,
            remembered.path()
        );
    }

    #[tokio::test]
    async fn resolve_skips_missing_remembered_directory() {
        // 记忆路径无效时跳过该级，落到主目录。
        assert_eq!(
            resolve_start_directory(None, Some(Path::new("/nonexistent-picker-memory"))).await,
            file_core::app_dirs::home_dir()
        );
    }

    #[tokio::test]
    async fn resolve_final_fallback_is_home() {
        assert_eq!(
            resolve_start_directory(None, None).await,
            file_core::app_dirs::home_dir()
        );
    }

    #[test]
    fn legacy_file_without_view_mode_field_still_parses() {
        // 旧版 portal.toml 只有 last_directory：serde default 保证解析
        // 成功、视图模式缺省为无值（会话侧回落 List）。
        let memory: PortalMemory = toml::from_str("last_directory = \"/tmp\"\n").unwrap();
        assert_eq!(memory.last_directory.as_deref(), Some(Path::new("/tmp")));
        assert_eq!(memory.stored_view_mode(), None);
        assert_eq!(memory.remembered_directory(), Some(Path::new("/tmp")));
    }

    #[test]
    fn view_mode_field_round_trips() {
        let memory: PortalMemory =
            toml::from_str("last_directory = \"/tmp\"\nview_mode = \"icons\"\n").unwrap();
        assert_eq!(memory.stored_view_mode(), Some("icons"));

        let written = toml::to_string_pretty(&memory).unwrap();
        let reparsed: PortalMemory = toml::from_str(&written).unwrap();
        assert_eq!(memory, reparsed);
    }

    #[test]
    fn corrupted_document_falls_back_to_default() {
        let memory: PortalMemory = toml::from_str("view_mode = [broken").unwrap_or_default();
        assert_eq!(memory, PortalMemory::default());
    }

    #[test]
    fn sort_and_hidden_files_round_trip_and_old_files_default() {
        let memory = PortalMemory::parse_for_test(
            "view_mode = \"list\"\nsort_column = \"modified\"\nsort_direction = \"descending\"\nshow_hidden = true\n",
        );
        let display = memory.display_choices();
        assert_eq!(
            display.list_sort.storage_values(),
            ("modified", "descending")
        );
        assert!(display.show_hidden);
        let text = toml::to_string_pretty(&memory).unwrap();
        assert_eq!(PortalMemory::parse_for_test(&text), memory);

        let old = PortalMemory::parse_for_test("last_directory = \"/tmp\"\n").display_choices();
        assert_eq!(old.list_sort.storage_values(), ("name", "ascending"));
        assert!(!old.show_hidden);
    }

    #[test]
    fn window_size_and_sidebar_width_round_trip_and_old_files_default() {
        let memory = PortalMemory::parse_for_test(
            "window_width = 1200\nwindow_height = 800\nsidebar_width = 240\n",
        );
        assert_eq!(
            memory.window_size(),
            Some(bennu_ui_types::Size::new(1200.0, 800.0))
        );
        assert_eq!(memory.display_choices().sidebar_width, Some(240.0));
        let text = toml::to_string_pretty(&memory).unwrap();
        assert_eq!(PortalMemory::parse_for_test(&text), memory);

        let old = PortalMemory::parse_for_test("last_directory = \"/tmp\"\n");
        assert_eq!(old.window_size(), None);
        assert_eq!(old.display_choices().sidebar_width, None);
        // 小得不像话的（手改坏了）不用。
        let tiny = PortalMemory::parse_for_test("window_width = 10\nwindow_height = 10\n");
        assert_eq!(tiny.window_size(), None);
    }
}
