//! 侧栏的 LocalSend 入口和它下面的收藏设备：点开窗口，文件拖上来发出去。

use iced::alignment::Vertical;
use iced::widget::{button, container, mouse_area, Row};
use iced::{Element, Length, Padding};

use super::{
    sidebar_label, sidebar_row_button_style, SIDEBAR_LABEL_SPACING, SIDEBAR_ROW_HEIGHT,
    SIDEBAR_ROW_PADDING_X,
};
use crate::app::transfer::TransferMessage;
use crate::app::FileBrowser;
use crate::config::FavoriteTransferDevice;
use crate::file_drag_hit_test_bounds::FileDragHitTestMarker;
use crate::file_drag_hit_test_marker::track_file_drag_hit_test_marker;
use crate::model::{FileDropTarget, Message};
use crate::view::local_send_tiles::device_icon;
use crate::view::{IconTone, MENU_ICON_SIZE};
use bennu_theme::icons::IconSymbol;

/// LocalSend 入口：点开窗口；拖上来的文件进待发列表。
pub(super) fn sidebar_local_send_item(browser: &FileBrowser) -> Element<'_, Message> {
    sidebar_local_send_row(
        browser,
        sidebar_label(IconSymbol::Send, &tr!("LocalSend"), IconTone::Normal),
        SIDEBAR_ROW_PADDING_X,
        FileDropTarget::LocalSend,
    )
}

/// LocalSend 下面一台收藏的设备：点开窗口；文件拖上来松手直接发给它。不显示在不在线：
/// 松手时的发送本身就是检测。
pub(super) fn sidebar_local_send_device_item<'a>(
    browser: &'a FileBrowser,
    favorite: &'a FavoriteTransferDevice,
) -> Element<'a, Message> {
    sidebar_local_send_row(
        browser,
        sidebar_label(
            device_icon(favorite.device_type.as_deref()),
            &favorite.alias,
            IconTone::Normal,
        ),
        // 图标和“LocalSend”几个字对齐，看得出是它下面的。
        SIDEBAR_ROW_PADDING_X + MENU_ICON_SIZE + SIDEBAR_LABEL_SPACING,
        FileDropTarget::LocalSendDevice(favorite.fingerprint.clone()),
    )
}

/// LocalSend 的侧栏行：点开窗口，文件拖到上面时和指针悬停一样高亮。它们不是路径，悬停用
/// 按钮自身的状态出样式，不往按路径记的 `hovered_sidebar` 里塞假路径。
fn sidebar_local_send_row<'a>(
    browser: &FileBrowser,
    label: Row<'static, Message>,
    indent: f32,
    drop_target: FileDropTarget,
) -> Element<'a, Message> {
    let drop_hovered = browser
        .file_drop_session
        .as_ref()
        .is_some_and(|session| session.hovered_target.as_ref() == Some(&drop_target));
    let item = button(
        container(label)
            .height(Length::Fill)
            .align_y(Vertical::Center),
    )
    .on_press(Message::Transfer(TransferMessage::LocalSendWindowRequested))
    .padding(Padding {
        top: 0.0,
        right: SIDEBAR_ROW_PADDING_X,
        bottom: 0.0,
        left: indent,
    })
    .height(Length::Fixed(SIDEBAR_ROW_HEIGHT))
    .width(Length::Fill)
    .style(sidebar_row_button_style(drop_hovered));
    // 应用内拖拽在这里松手时要结束拖拽（同其他侧栏行）；按钮只在自己被按下时
    // 才吃掉松开事件，拖拽经过时不会。
    track_file_drag_hit_test_marker(
        mouse_area(item).on_release(Message::DragSelectionFinished),
        FileDragHitTestMarker::FixedTarget {
            target: drop_target,
        },
    )
}
