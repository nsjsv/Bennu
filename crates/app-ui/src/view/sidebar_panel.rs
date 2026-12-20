
use crate::model::SidebarLocation;
use bennu_sidebar::SidebarLocationKind;
use bennu_theme::icons::IconSymbol;


mod local_send;
/// 位置行图标。侧边栏数据 crate 不依赖图标词汇，映射由两个宿主的视图各持一份
/// （portal 侧栏同一张表）：没有同时能看到两种类型的共享 crate，为一张 8 行的表不值得再建一个。
mod smart_folders;
mod tags;

pub(crate) fn location_icon_symbol(location: &SidebarLocation) -> IconSymbol {
    match location.kind {
        SidebarLocationKind::Home => IconSymbol::House,
        SidebarLocationKind::Desktop => IconSymbol::Monitor,
        SidebarLocationKind::Documents => IconSymbol::FileText,
        SidebarLocationKind::Downloads => IconSymbol::Download,
        SidebarLocationKind::Pictures => IconSymbol::FileImage,
        SidebarLocationKind::Music => IconSymbol::Music,
        SidebarLocationKind::Videos => IconSymbol::Video,
        SidebarLocationKind::Bookmark => IconSymbol::Bookmark,
    }
}

// 侧栏列表的几何与行的样子和文件选择器同一份（bennu-theme）。拖动收藏调顺序时，动画按行高加间距
// 一格一格地挪（app/sidebar_bookmarks），所以行高固定；拖放落点不靠这些常量，按量出来的位置算。
pub(crate) use bennu_theme::sidebar_rows::{SIDEBAR_ROW_HEIGHT, SIDEBAR_ROW_SPACING};

