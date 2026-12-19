//! 预览交回给宿主的活：Tondo 的 [`tondo_ui::Task`]，要窗口做的事是 [`PreviewRequest`]。宿主（主窗口、文件选择门户）
//! 用 `map_request` 换成自己的说法。见 `.trellis/tasks/12-14-tondo-preview-window/design.md` 第 1 步。

use std::convert::Infallible;

use futures::stream::StreamExt;

pub type Task<T> = tondo_ui::Task<T, PreviewRequest>;
pub type Action<T> = tondo_ui::task::Action<T, PreviewRequest>;

pub enum PreviewRequest {
    /// 复制选中的字、安装命令：放进剪贴板（或选中即复制的主选区）。
    WriteClipboard {
        target: crate::text_document::ClipboardTarget,
        text: String,
    },
    /// 量预览窗口所在的屏幕：多少物理像素、缩放多少倍。宿主知道就回，量不了就把 `reply` 丢掉（等的那边当没量到）。
    MeasureDisplay(futures::channel::oneshot::Sender<Option<crate::preview::DisplayMetrics>>),
    /// 文本预览搜索条里的输入框有没有键盘焦点（在里面打空格不是关预览）。宿主答不上来就把 `reply` 丢掉。
    ReadFindInputFocus(futures::channel::oneshot::Sender<bool>),
    /// 开预览窗口：`window` 是它以后的编号，有 `owner` 时挂在它下面（合成器当对话框，摆在主人旁边、保持在它上面）。
    OpenWindow {
        window: iced::window::Id,
        owner: Option<iced::window::Id>,
        settings: PreviewWindowSettings,
    },
    /// 要开着的预览窗口做的事。窗口还按 iced 的编号认：宿主的消息里也是它。
    Window {
        window: iced::window::Id,
        request: PreviewWindowRequest,
    },
    /// 这块滚动区滚到这里（逻辑像素）。滚动区按宿主交进来的 iced 控件编号认：主窗口、文件选择门户各自给，
    /// 换成按区域说要两个宿主一起换。
    ScrollTo {
        region: iced::widget::Id,
        x: f32,
        y: f32,
    },
    /// 键盘给文本预览搜索条的输入框，里面的字全选（直接打字就替换）。
    FocusFindInput,
    /// 把 Markdown 的第几块滚进视口：已经看得见就不动，否则放到视口约三分之一高处。
    RevealMarkdownBlock(usize),
    /// 键盘交给预览内容（文本查看器、Markdown 和音视频的按键壳），别的输入框都失焦。
    FocusContentKeyboard,
}

/// 开预览窗口用的：内容区多大、按哪一档定最小尺寸、一开就全屏不全屏，宿主的程序身份。
pub struct PreviewWindowSettings {
    pub profile: crate::preview::PreviewWindowProfile,
    pub size: crate::preview::PreviewSize,
    pub fullscreen: bool,
    pub identity: crate::engine::PreviewWindowIdentity,
}

pub enum PreviewWindowRequest {
    /// 内容区最小能缩到这么大。
    SetMinContentSize(crate::preview::PreviewSize),
    /// 内容区改成这么大。
    ResizeContent(crate::preview::PreviewSize),
    /// 全屏，或者回到普通窗口。
    SetFullscreen(bool),
    GainFocus,
    Close,
}

/// iced 说法的活原样带上：iced 交回的消息照旧，别的每一步交给 `effect` 装成宿主的请求。不先让一次（
/// [`tondo_ui::Task::from_actions`]），和别的活一起 `batch` 时先后和 iced 一样。
pub fn from_iced<T: Send + 'static, R: Send + 'static>(
    task: iced::Task<T>,
    effect: fn(iced_runtime::Action<Infallible>) -> R,
) -> tondo_ui::Task<T, R> {
    use iced_runtime::Action as Iced;
    let Some(stream) = iced_runtime::task::into_stream(task) else {
        return tondo_ui::Task::none();
    };
    // iced 自己的「换掉消息类型」不公开，只好一项项抄。
    tondo_ui::Task::from_actions(stream.map(move |action| {
        tondo_ui::task::Action::Request(effect(match action {
            Iced::Output(output) => return tondo_ui::task::Action::Output(output),
            Iced::LoadFont { bytes, channel } => Iced::LoadFont { bytes, channel },
            Iced::Widget(operation) => Iced::Widget(operation),
            Iced::Clipboard(action) => Iced::Clipboard(action),
            Iced::Window(action) => Iced::Window(action),
            Iced::System(action) => Iced::System(action),
            Iced::Image(action) => Iced::Image(action),
            Iced::Reload => Iced::Reload,
            Iced::Exit => Iced::Exit,
        }))
    }))
}

/// 放进剪贴板。
pub fn write_clipboard<T: Send + 'static>(
    target: crate::text_document::ClipboardTarget,
    text: String,
) -> Task<T> {
    Task::request(PreviewRequest::WriteClipboard { target, text })
}

/// 要预览窗口做一件事。
pub fn preview_window<T: Send + 'static>(
    window: iced::window::Id,
    request: PreviewWindowRequest,
) -> Task<T> {
    Task::request(PreviewRequest::Window { window, request })
}

/// 宿主给的这块滚动区滚到这里。
pub fn scroll_to<T: Send + 'static>(region: iced::widget::Id, x: f32, y: f32) -> Task<T> {
    Task::request(PreviewRequest::ScrollTo { region, x, y })
}

/// iced 宿主（文件选择门户）跑它：一步步翻回 iced 的活。
pub fn into_iced<T: Send + 'static>(task: Task<T>) -> iced::Task<T> {
    let Some(stream) = task.into_stream() else {
        return iced::Task::none();
    };
    iced::Task::stream(stream).then(|action| match action {
        Action::Output(output) => iced::Task::done(output),
        Action::Request(request) => request_into_iced(request),
    })
}

/// iced 宿主怎么做预览要窗口做的一件事。
pub fn request_into_iced<T: Send + 'static>(request: PreviewRequest) -> iced::Task<T> {
    match request {
        PreviewRequest::WriteClipboard { target, text } => match target {
            crate::text_document::ClipboardTarget::Standard => iced::clipboard::write(text),
            crate::text_document::ClipboardTarget::Primary => iced::clipboard::write_primary(text),
        },
        PreviewRequest::MeasureDisplay(reply) => iced_measure_display(reply),
        PreviewRequest::ReadFindInputFocus(reply) => {
            crate::text_find_bar::iced_find_input_focused(reply)
        }
        PreviewRequest::OpenWindow {
            window,
            owner,
            settings,
        } => {
            let mut iced_settings = crate::engine::preview_window_settings(
                settings.profile,
                settings.size,
                &settings.identity,
            );
            iced_settings.fullscreen = settings.fullscreen;
            if let Some(owner) = owner {
                iced_winit::wayland::set_parent(window, owner);
            }
            iced_runtime::task::oneshot(|channel| {
                iced_runtime::Action::Window(iced_runtime::window::Action::Open(
                    window,
                    iced_settings,
                    channel,
                ))
            })
            .discard()
        }
        PreviewRequest::Window { window, request } => window_into_iced(window, request),
        PreviewRequest::ScrollTo { region, x, y } => iced::widget::operation::scroll_to(
            region,
            iced::widget::scrollable::AbsoluteOffset { x, y },
        ),
        PreviewRequest::FocusFindInput => iced::Task::batch([
            iced::widget::operation::focus(crate::text_find_bar::find_input_id()),
            iced::widget::operation::select_all(crate::text_find_bar::find_input_id()),
        ]),
        PreviewRequest::RevealMarkdownBlock(block) => {
            crate::markdown_preview::iced_reveal_markdown_block(block)
        }
        PreviewRequest::FocusContentKeyboard => {
            crate::text_preview_viewer::iced_focus_preview_keyboard()
        }
    }
}

fn window_into_iced<T: Send + 'static>(
    id: iced::window::Id,
    request: PreviewWindowRequest,
) -> iced::Task<T> {
    use crate::engine::preview_window_size_for_content;
    use iced::window;
    match request {
        PreviewWindowRequest::SetMinContentSize(size) => {
            window::set_min_size(id, Some(preview_window_size_for_content(size)))
        }
        PreviewWindowRequest::ResizeContent(size) => {
            window::resize(id, preview_window_size_for_content(size))
        }
        PreviewWindowRequest::SetFullscreen(fullscreen) => window::set_mode(
            id,
            if fullscreen {
                window::Mode::Fullscreen
            } else {
                window::Mode::Windowed
            },
        ),
        PreviewWindowRequest::GainFocus => window::gain_focus(id),
        PreviewWindowRequest::Close => window::close(id),
    }
}

/// 量屏幕：问宿主（[`PreviewRequest::MeasureDisplay`]）。宿主量不了（丢了回话）时是没量到，和 iced 那边找不到
/// 窗口、量不到屏幕一样。
pub fn measure_display() -> Task<Option<crate::preview::DisplayMetrics>> {
    let (reply, answer) = futures::channel::oneshot::channel();
    Task::request(PreviewRequest::MeasureDisplay(reply)).chain(Task::future(async move {
        // 宿主量不了时丢了回话：当没量到。
        answer.await.unwrap_or(None)
    }))
}

/// iced 宿主量屏幕：最近的那个窗口所在的显示器，按 iced 的逻辑大小乘缩放。量完回话；等的那件活已经被丢掉时
/// 没人收，不用管。
pub fn iced_measure_display<T: Send + 'static>(
    reply: futures::channel::oneshot::Sender<Option<crate::preview::DisplayMetrics>>,
) -> iced::Task<T> {
    let mut reply = Some(reply);
    iced::window::latest()
        .then(|window| match window {
            Some(window) => iced::window::monitor_size(window).then(move |logical| {
                iced::window::scale_factor(window).map(move |scale_factor| {
                    logical.map(|size| crate::preview::DisplayMetrics {
                        pixels: iced::Size::new(
                            (size.width * scale_factor).round() as u32,
                            (size.height * scale_factor).round() as u32,
                        ),
                        scale_factor,
                    })
                })
            }),
            None => iced::Task::done(None),
        })
        .then(move |display| {
            if let Some(reply) = reply.take() {
                // 等的那件活已经被丢掉时没人收。
                let _ = reply.send(display);
            }
            iced::Task::none()
        })
}

#[cfg(test)]
mod tests {
    use futures::StreamExt;

    use super::{measure_display, Action, PreviewRequest};
    use crate::preview::DisplayMetrics;

    /// 宿主怎么回，量屏幕就得到什么；宿主丢了回话是没量到。
    fn measured(answer: Option<DisplayMetrics>, drop_reply: bool) -> Vec<Option<DisplayMetrics>> {
        let stream = measure_display().into_stream().expect("有活");
        futures::executor::block_on(async move {
            let mut stream = stream;
            let mut outputs = Vec::new();
            while let Some(action) = stream.next().await {
                match action {
                    Action::Request(PreviewRequest::MeasureDisplay(reply)) => match drop_reply {
                        true => drop(reply),
                        false => reply.send(answer).expect("还在等"),
                    },
                    Action::Request(_) => panic!("只量屏幕"),
                    Action::Output(display) => outputs.push(display),
                }
            }
            outputs
        })
    }

    #[test]
    fn the_display_is_what_the_host_measured() {
        let screen = DisplayMetrics {
            pixels: iced::Size::new(2560, 1440),
            scale_factor: 1.5,
        };
        assert_eq!(measured(Some(screen), false), [Some(screen)]);
        assert_eq!(measured(None, true), [None], "宿主量不了");
    }
}
