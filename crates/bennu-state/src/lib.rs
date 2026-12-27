//! Bennu 的应用状态存储：一个进程、一个 `state.sqlite`。
//!
//! 数据库句柄 `StateDatabase` 每进程只开一次、只建一次表；用户设置、浏览会话、传输记录、
//! 超级输入框命令结果、记住的窗口大小、文件夹的排序各有一个存储类型，从同一个句柄派生，互不知道对方的表。

mod browser_session;
mod command_outputs;
mod database;
mod error;
mod folder_displays;
mod preferences_payload;
mod shutdown;
mod stored_path;
mod transfer_history;
mod user_settings;
mod window_sizes;

pub use browser_session::{
    BrowserSessionStore, StoredBrowserLocation, StoredBrowserPane, StoredBrowserPaneLayout,
    StoredBrowserSession, StoredBrowserTab, StoredBrowserViewMode, StoredColumnBrowserViewport,
    StoredColumnViewport, StoredListViewport, StoredSplitAxis,
};
pub use command_outputs::{
    CommandOutputStore, StoredCommandOutput, StoredCommandResult, StoredExit,
};
pub use database::StateDatabase;
pub use error::{StoreError, StoreResult};
pub use folder_displays::{
    DisplayScope, FolderDisplayChange, FolderDisplayStore, StoredFolderDisplay,
};
pub use preferences_payload::{
    merge_stored_preferences, PreferencesChange, UnreadablePreferences,
    UnreadablePreferencesBackup, UserPreferencesRead, USER_PREFERENCES_KEY,
};
pub use shutdown::{StoredApplicationShutdown, StoredBrowserSessionShutdown};
pub use stored_path::StoredPath;
pub use transfer_history::{
    StoredTransferDirection, StoredTransferItem, StoredTransferRecord, StoredTransferResult,
    TransferHistoryRead, TransferHistoryStore,
};
pub use user_settings::UserSettingsStore;
pub use window_sizes::{StoredWindowSize, WindowSizeStore};

#[cfg(test)]
mod tests;
