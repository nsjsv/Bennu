//! daemon 顶层消息体系：D-Bus 桥、选择窗会话、键盘路由、预览子系统
//! （包裹变体 + 预览窗窗口生命周期/滚动管线）与帧时钟。预览面板泛型
//! 要求 `Message: From<PreviewMessage> + Clone`（bennu-preview 边界
//! 契约）；桥事件本体不可 Clone（一次性 reply sender），Arc 包裹后
//! 从不进控件树的事件同样满足 bound。

use std::sync::Arc;

use bennu_ui_types::{keyboard, window};

use bennu_preview::preview_message::PreviewMessage;

use crate::dbus_file_chooser::BridgeEvent;
use crate::picker_session::SessionMessage;

impl From<PreviewMessage> for Message {
    fn from(message: PreviewMessage) -> Self {
        Message::Preview(message)
    }
}

#[derive(Clone)]
pub(crate) enum Message {
    Bridge(Arc<BridgeEvent>),
    /// 系统深浅色变了（启动时也来一次）：所有打开的选择窗立刻换色。
    SystemModeChanged(bennu_theme::AppearanceMode),
    /// 系统的图标主题：开始跟随时报一次现在的，之后每换一次报一次。
    SystemIconThemeChanged(Arc<desktop_linux::IconTheme>),
    /// 画到了文件夹自己选的主题图标，手上还没有主题。
    IconThemeWanted,
    Session(window::Id, SessionMessage),
    /// ffmpeg 编码器探测完了：发给每个选择窗（能转换的格式可能多了）。
    ConversionEncodersProbed(file_core::ConversionEncoderAvailability),
    /// 窗口管理器要关选择窗（关闭快捷键、任务栏）：先放掉借着窗口的东西再关，见 `native_window`。
    WindowCloseRequested(window::Id),
    WindowClosed(window::Id),
    KeyPressed {
        window: window::Id,
        key: keyboard::Key,
        modifiers: keyboard::Modifiers,
    },
    ModifiersChanged(keyboard::Modifiers),
    /// 空格预览 toggle（keyboard_route 裁决后的延迟消息；source = 选中项
    /// 所属选择窗，预览窗内按下时为发起会话的请求窗，可能已亡）。
    PreviewSpacePressed {
        source: Option<window::Id>,
    },
    /// 预览子系统包裹变体：引擎直连变体在 PreviewEngine 内处理，
    /// 回退变体由 preview_host 路由（对齐 app-ui update 入口模式）。
    Preview(PreviewMessage),
    /// 任一窗口尺寸变化：选择窗刷新 List 视口缓存（大图列数取自视口宽），
    /// 预览窗走 pending resize 匹配 + 文档重排。
    WindowResized {
        window: window::Id,
        width: f32,
        height: f32,
    },
    /// 预览窗 Esc（keyboard_route 裁决后的延迟消息）：只关预览。
    PreviewCloseFocused,
    WindowFocused(window::Id),
    WindowUnfocused(window::Id),
    /// 焦点探查回信：地址输入框是否仍持焦点（失焦即取消编辑）。
    AddressInputFocusChecked {
        window: window::Id,
        is_focused: bool,
    },
}
