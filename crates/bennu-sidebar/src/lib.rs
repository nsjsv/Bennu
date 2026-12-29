//! 侧边栏数据单源：主程序 app-ui 与 FileChooser portal（portal-backend）
//! 共用同一份位置/收藏/GTK 书签计算、设置行里收藏与网络连接的解释、设备与
//! 网络连接条目视图模型。本 crate 只承载纯数据与解析（不依赖界面框架）；位置/设备对应哪个图标是视图层的事，由两个宿主的
//! 侧边栏视图各自用 bennu-theme 的图标词汇映射。

pub mod config;
pub mod device_actions;
pub mod encrypted_unlock;
pub mod entries;
pub mod locations;
pub mod network_errors;
pub mod order;
pub mod saved_connections;
pub mod stored;
pub mod tag_list;
pub mod tag_tree;

pub use config::{
    parse_toml_network_connections, parse_toml_sidebar_favorites, SidebarConfig,
    SidebarFavoriteConfig,
};
pub use device_actions::{
    perform_sidebar_device_action, unlock_sidebar_device, SidebarDeviceActionOutcome,
};
pub use encrypted_unlock::{EncryptedUnlock, Passphrase, UnlockAttempt};
pub use entries::{
    network_mounts, path_is_on_network, selected_sidebar_device, SidebarDeviceAction,
    SidebarDeviceEntry, SidebarNetworkConnectionAction, SidebarNetworkConnectionEntry,
};
pub use locations::{
    home_sidebar_location, sidebar_favorite_configs, sidebar_locations, SidebarLocation,
    SidebarLocationKind,
};
pub use network_errors::network_mount_error_text;
pub use order::{FoldedSections, SidebarOrder, SidebarSection, TRASH_KEY};
pub use saved_connections::SavedNetworkConnection;
pub use stored::{
    network_connections_from_stored, sidebar_favorites_from_stored, StoredNetworkConnection,
    StoredSidebarFavorite,
};
pub use tag_list::{replay_list, TagList};
pub use tag_tree::{tags_in_order, SidebarTagTree, TagFold, TagTreeRow};

/// 侧边栏宽度契约：主程序持久化宽度与 portal 每窗独立宽度共用同一组
/// 默认值与夹取范围，两进程拖宽手感一致。
pub const DEFAULT_SIDEBAR_WIDTH: f32 = 180.0;
pub const MIN_SIDEBAR_WIDTH: f32 = 140.0;
pub const MAX_SIDEBAR_WIDTH: f32 = 360.0;

pub fn normalize_sidebar_width(width: f32) -> f32 {
    if width.is_finite() {
        width.clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH)
    } else {
        DEFAULT_SIDEBAR_WIDTH
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_width_clamps_into_bounds_and_rejects_non_finite() {
        assert_eq!(normalize_sidebar_width(200.0), 200.0);
        assert_eq!(normalize_sidebar_width(10.0), MIN_SIDEBAR_WIDTH);
        assert_eq!(normalize_sidebar_width(9999.0), MAX_SIDEBAR_WIDTH);
        assert_eq!(normalize_sidebar_width(f32::NAN), DEFAULT_SIDEBAR_WIDTH);
        assert_eq!(
            normalize_sidebar_width(f32::INFINITY),
            DEFAULT_SIDEBAR_WIDTH
        );
    }
}
