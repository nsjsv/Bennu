//! 文件选择器的侧边栏设置：只读主程序状态库里收藏、网络连接、智能文件夹、拖成的先后这几个键，两边侧边栏显示
//! 同一份。设置文档的其余键与这里无关；备份与提示归主程序启动加载。

use std::path::Path;

use bennu_sidebar::{
    network_connections_from_stored, sidebar_favorites_from_stored, SidebarConfig, SidebarOrder,
    StoredNetworkConnection, StoredSidebarFavorite,
};
use bennu_state::{StoreResult, UserSettingsStore};
use serde::{Deserialize, Serialize};

/// 设置文档里侧边栏用到的键。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SidebarSettings {
    sidebar_favorites: Option<Vec<StoredSidebarFavorite>>,
    network_connections: Vec<StoredNetworkConnection>,
    /// 存下的搜索写法；主程序有这个键以前存的设置里没有。
    #[serde(default)]
    smart_folders: Vec<String>,
    #[serde(default)]
    sidebar_order: SidebarOrder,
}

/// 侧栏要的主程序设置：位置（收藏、网络连接）和智能文件夹。
#[derive(Debug, Default, PartialEq)]
pub(crate) struct PickerSidebarSettings {
    pub(crate) places: SidebarConfig,
    pub(crate) smart_folders: Vec<String>,
    /// 用户在主程序的侧栏里拖成的先后。
    pub(crate) order: SidebarOrder,
}

/// 文件选择器每次打开窗口读一次：只读，不备份、不写。还没有设置行时为默认——没设收藏，
/// 由调用方回落默认用户目录与 GTK 书签。
pub(crate) fn read_sidebar_settings(
    state_database_path: &Path,
) -> StoreResult<PickerSidebarSettings> {
    let Some(read) = UserSettingsStore::new(state_database_path)?
        .read_user_preferences(&SidebarSettings::default())?
    else {
        return Ok(PickerSidebarSettings::default());
    };
    let preferences = read.preferences;
    Ok(PickerSidebarSettings {
        places: SidebarConfig {
            favorites: preferences
                .sidebar_favorites
                .as_deref()
                .map(sidebar_favorites_from_stored),
            network_connections: network_connections_from_stored(&preferences.network_connections),
        },
        smart_folders: preferences.smart_folders,
        order: preferences.sidebar_order,
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use bennu_sidebar::{SidebarFavoriteConfig, SidebarSection};
    use bennu_state::StoredPath;

    use super::*;

    fn stored_connection(id: &str, protocol: &str, uri: &str) -> StoredNetworkConnection {
        StoredNetworkConnection {
            id: id.to_owned(),
            label: format!(" {id} "),
            protocol: protocol.to_owned(),
            uri: uri.to_owned(),
            auto_connect: true,
        }
    }

    #[test]
    fn the_sidebar_shows_the_places_and_smart_folders_saved_by_the_main_program() {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("state.sqlite");
        let mut sidebar_order = SidebarOrder::default();
        sidebar_order.arrange_sections(&[SidebarSection::Devices, SidebarSection::Places]);
        let saved = SidebarSettings {
            sidebar_favorites: Some(vec![StoredSidebarFavorite {
                label: "Projects".to_owned(),
                path: StoredPath::from_path(Path::new("/srv/projects")),
            }]),
            network_connections: vec![
                stored_connection("nas", "smb", "smb://server/share"),
                stored_connection("bad", "afp", "afp://server"),
            ],
            smart_folders: vec!["会议 类型:文档".to_owned()],
            sidebar_order,
        };
        UserSettingsStore::new(&database)
            .unwrap()
            .save_user_preferences(&bennu_state::PreferencesChange {
                seen: saved.clone(),
                current: saved,
            })
            .unwrap();

        let settings = read_sidebar_settings(&database).unwrap();
        let config = settings.places;

        assert_eq!(settings.smart_folders, ["会议 类型:文档"]);
        assert_eq!(settings.order.sections()[0], SidebarSection::Devices);
        assert_eq!(
            config.favorites,
            Some(vec![SidebarFavoriteConfig {
                label: "Projects".to_owned(),
                path: PathBuf::from("/srv/projects"),
            }])
        );
        assert_eq!(config.network_connections.len(), 1);
        assert_eq!(config.network_connections[0].connection.id.as_str(), "nas");
        assert_eq!(config.network_connections[0].connection.label, "nas");
        assert!(config.network_connections[0].auto_connect);
    }

    #[test]
    fn without_saved_settings_the_sidebar_uses_its_defaults() {
        let directory = tempfile::tempdir().unwrap();

        let settings = read_sidebar_settings(&directory.path().join("state.sqlite")).unwrap();

        assert_eq!(settings, PickerSidebarSettings::default());
        assert_eq!(settings.places.favorites, None);
    }
}
