//! 关闭程序时的一次性提交：设置与浏览会话落在同一个事务里。
//! 它跨越两类存储，所以挂在共用的 `StateDatabase` 上，而不属于其中任何一类。

use rusqlite::TransactionBehavior;
use serde::Serialize;

use crate::browser_session::upsert_browser_session;
use crate::database::StateDatabase;
use crate::folder_displays::{write_folder_displays, FolderDisplayChange};
use crate::preferences_payload::{write_user_preferences, PreferencesChange};
use crate::{StoreResult, StoredBrowserSession};

#[derive(Debug, Clone, PartialEq)]
pub enum StoredBrowserSessionShutdown {
    Skip,
    Persist(StoredBrowserSession),
}

/// `T` 是应用的设置文档类型，存储层只把它序列化成设置行。
#[derive(Debug, Clone, PartialEq)]
pub struct StoredApplicationShutdown<T> {
    pub browser_session: StoredBrowserSessionShutdown,
    pub user_preferences: Option<PreferencesChange<T>>,
    /// 还没写下的文件夹显示方式。
    pub folder_displays: Vec<FolderDisplayChange>,
}

impl StateDatabase {
    pub fn commit_application_shutdown<T: Serialize>(
        &self,
        shutdown: StoredApplicationShutdown<T>,
    ) -> StoreResult<()> {
        let StoredApplicationShutdown {
            browser_session,
            user_preferences,
            folder_displays,
        } = shutdown;
        let browser_session_json = match &browser_session {
            StoredBrowserSessionShutdown::Skip => None,
            StoredBrowserSessionShutdown::Persist(session) => Some(serde_json::to_string(session)?),
        };
        let mut connection = self.write();
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;

        if let Some(change) = &user_preferences {
            write_user_preferences(&transaction, self.path(), change)?;
        }
        if let Some(payload_json) = browser_session_json {
            upsert_browser_session(&transaction, &payload_json)?;
        }
        write_folder_displays(&transaction, &folder_displays)?;
        transaction.commit()?;
        Ok(())
    }
}
