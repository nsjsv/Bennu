//! 启动时打开哪里：检查定的文件夹还在不在，或者把上次的标签找回来。

use std::collections::HashMap;
use std::path::PathBuf;

use bennu_state::StateDatabase;

use crate::config::{UiLanguage, UserConfig};

use super::session::BrowserSessionSnapshot;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StartupDirectoryValidationRequest {
    pub(crate) generation: u64,
    pub(crate) input: String,
    pub(crate) directory: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StartupDirectoryAvailability {
    Usable,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StartupSessionSource {
    Home,
    CustomDirectory(PathBuf),
    PreviousSession,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StartupSessionPlanRequest {
    pub(crate) home: PathBuf,
    pub(crate) source: StartupSessionSource,
}

#[derive(Debug, Clone)]
pub(crate) enum StartupSessionPlan {
    Directory {
        directory: PathBuf,
        error: Option<String>,
    },
    Session(BrowserSessionSnapshot),
}

#[derive(Debug, Clone)]
pub(crate) struct ClassifiedStartupSession {
    pub(crate) request: StartupSessionPlanRequest,
    pub(crate) plan: StartupSessionPlan,
}

#[derive(Debug, Clone)]
pub(crate) struct LoadedStateDatabase {
    pub(crate) database: StateDatabase,
    pub(crate) column_width_overrides: HashMap<usize, f32>,
    /// 上次保存栏宽时的参考内容宽度;None 表示旧数据未记录过(按当前窗口兜底)。
    pub(crate) column_width_reference_content_width: Option<f32>,
    pub(crate) classified_startup_session: Option<ClassifiedStartupSession>,
}

#[derive(Debug, Clone)]
pub(crate) struct StartupEnvironment {
    pub(crate) home: PathBuf,
    pub(crate) system_language: UiLanguage,
    pub(crate) user_config: UserConfig,
    /// 读设置、配置时要告诉用户的事；界面接收后提示一次并据此决定能否写回。
    pub(crate) settings_recoveries: Vec<crate::config::SettingsRecovery>,
    /// 各文件夹自己的显示方式。启动目录一读就要用，所以和设置一起读，不等状态库那一步。
    pub(crate) folder_displays: Result<Vec<bennu_state::StoredFolderDisplay>, String>,
    pub(crate) state_database_path: PathBuf,
}
