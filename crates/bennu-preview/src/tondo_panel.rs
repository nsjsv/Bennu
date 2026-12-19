//! Tondo 画的预览面板（主窗口右边停靠栏里那一格）。和 iced 版（`docked_preview_panel`）看的是同一份状态
//! （[`PreviewEngine`]），按种类一样样搬过来；还没搬的种类先只画图标和名字。见
//! `.trellis/tasks/12-14-tondo-preview-window/design.md` 第 2 步。
//!
//! 预览要宿主给的东西（图标的缓存、往状态机交消息）经 [`PreviewHost`] 拿：主窗口、以后的文件选择门户各自实现。

use std::path::Path;
use std::time::Duration;

use bennu_localization::tr;
use bennu_theme::file_icons::FileIconStyle;
use bennu_theme::icons::IconSymbol;
use file_core::FileKind;
use iced::widget::image::Handle as ImageHandle;
use tondo_ui::{
    button, checkerboard, column, container, delayed, fill, fitted, icon, layers, paragraph,
    progress_ring, space, text, Align, Element, TextSize, Tone,
};

use crate::audio_track_text::fact_line;
use crate::engine::{PreviewEngine, PreviewLoadSurface};
use crate::entry_icons::{path_entry_icon, EntryIcon};
use crate::formatting::format_file_size;
use crate::preview::{FileFacts, ImagePreviewContent, PreviewContent, PreviewState};
use crate::preview_message::PreviewMessage;
use crate::preview_panel::tool_required_explanation;
use crate::preview_reveal::LOADING_HINT_DELAY;

/// 预览嵌在哪个应用里：它的状态从这里读，用户的动作从这里交回。
pub trait PreviewHost: Sized + 'static {
    fn preview_engine(&self) -> &PreviewEngine;
    fn dispatch_preview(&mut self, message: PreviewMessage);
    fn file_icon_style(&self) -> FileIconStyle;
    /// 文件类型的图标（宿主缓存着解析好的图）。
    fn entry_icon(&self, icon: EntryIcon, side: f32) -> Element<Self>;
    fn symbol(&self, symbol: IconSymbol) -> tondo_ui::Icon;
    /// 预览里的一张图（解码进程交回的像素、缩略图缓存里的文件）换成 Tondo 的。还没换好时没有，换好了
    /// 宿主重画。
    fn picture(&self, handle: &ImageHandle) -> Option<tondo_ui::Image>;
}

const ICON_EDGE: f32 = 64.0;
const ALERT_EDGE: f32 = 32.0;
const SPINNER_EDGE: f32 = 28.0;
/// 说明折行的最大宽度：太宽的一行读起来累。
const MAX_TEXT_WIDTH: f32 = 420.0;
const GAP: f32 = 8.0;
/// 内容到了从底色淡入：和「加载中」同一种淡法，只是不等。
const ARRIVE_AT_ONCE: Duration = Duration::ZERO;
/// 图片都认成同一份内容：一张接一张看时直接换，不每张从底色淡入一次（和 iced 版一样）。
const IMAGE_KEY: (&str, std::path::PathBuf) = ("image", std::path::PathBuf::new());

/// 停靠栏里的预览。
pub fn docked_preview<H: PreviewHost>(host: &H) -> Element<H> {
    let engine = host.preview_engine();
    let Some(preview) = engine.preview.as_ref() else {
        return space(fill(), fill()).into();
    };
    // 每换一个文件、每换一种画法是一份新的内容：按这两样认，换了就重新淡入。
    let (key, body): (_, Element<H>) = match preview {
        // 连着看图时上一张垫着，新图到了才换（不闪「加载中」）。
        PreviewState::Loading(_) => match engine
            .image_view(PreviewLoadSurface::RightDockedPanel)
            .loading_backdrop
        {
            Some(backdrop) => (IMAGE_KEY, image_media(host, backdrop)),
            None => {
                return delayed(
                    centered(waiting(tr!("Loading preview..."))),
                    LOADING_HINT_DELAY,
                )
                .into();
            }
        },
        PreviewState::DownloadingRemoteFile(download) => (
            ("downloading", download.source_path.clone()),
            centered(waiting(tr!("Loading preview..."))),
        ),
        PreviewState::Ready(PreviewContent::Image(content)) => {
            (IMAGE_KEY, image_media(host, content))
        }
        PreviewState::Ready(PreviewContent::FileFacts(facts)) => (
            ("facts", facts.path.clone()),
            centered(file_facts(host, facts)),
        ),
        PreviewState::Ready(PreviewContent::ToolRequired { path, tool }) => {
            let copy = tool.install_command().map(|_| {
                let tool = *tool;
                button(tr!("Copy Command"))
                    .on_press(move |host: &mut H| {
                        host.dispatch_preview(PreviewMessage::CopyToolInstallCommand(tool))
                    })
                    .into()
            });
            (
                ("tool", path.clone()),
                centered(trouble(host, tool_required_explanation(*tool), copy)),
            )
        }
        PreviewState::ImageError { path, error } => {
            let retry_path = path.clone();
            let retry = button(tr!("Retry"))
                .on_press(move |host: &mut H| {
                    host.dispatch_preview(PreviewMessage::RetryImagePreview(retry_path.clone()))
                })
                .into();
            (
                ("image-error", path.clone()),
                centered(trouble(host, error.clone(), Some(retry))),
            )
        }
        PreviewState::Error(error) => (
            (
                "error",
                engine.preview_shown_path.clone().unwrap_or_default(),
            ),
            centered(trouble(host, error.clone(), None)),
        ),
        PreviewState::Ready(content) => {
            let path = engine.preview_shown_path.clone().unwrap_or_default();
            (
                ("named", path.clone()),
                centered(named(host, &path, content)),
            )
        }
    };
    Element::from(delayed(body, ARRIVE_AT_ONCE)).key(key)
}

/// 一张图等比放进面板正中，小图也放大（和 iced 版一样）。透明的垫棋盘格。原图还没换成 Tondo 的图时先画
/// 占位的那张（屏幕大小的原图几十 MB，换要一会儿）；不两张叠着画：两张半透明叠在一起边缘会变深。
fn image_media<H: PreviewHost>(host: &H, content: &ImagePreviewContent) -> Element<H> {
    let shown = |handle: &ImageHandle| {
        host.picture(handle)
            .map(|image| Element::from(tondo_ui::image(image).width(fill()).height(fill())))
    };
    let board = || Element::from(checkerboard().width(fill()).height(fill()));
    let mut parts = Vec::new();
    match content {
        ImagePreviewContent::Thumbnail { handle, .. } => parts.extend(shown(handle)),
        ImagePreviewContent::OriginalRaster {
            raster_handle,
            placeholder_handle,
            has_alpha,
            ..
        } => {
            if *has_alpha {
                parts.push(board());
            }
            parts.extend(shown(raster_handle).or_else(|| shown(placeholder_handle)));
        }
        ImagePreviewContent::OriginalSvg { base_handle, .. } => {
            parts.push(board());
            parts.extend(shown(base_handle));
        }
    }
    let (width, height) = content.dimensions();
    fitted(layers(parts), width as f32, height as f32).into()
}

/// 在等、说不准多久：转圈加一行灰字。
fn waiting<H: PreviewHost>(label: String) -> Element<H> {
    column![
        progress_ring(None).size(SPINNER_EDGE),
        text(label).tone(Tone::Muted),
    ]
    .gap(12.0)
    .align(Align::Center)
    .into()
}

/// 没有内容可预览：类型图标、名字、一行「类型 · 大小」。不是错误，不画警告。
fn file_facts<H: PreviewHost>(host: &H, facts: &FileFacts) -> Element<H> {
    let details = fact_line(
        facts
            .type_name
            .iter()
            .cloned()
            .chain(facts.size.map(format_file_size)),
    );
    let mut lines = name_lines(host, &facts.path, facts.kind);
    lines.push(caption(details));
    stacked(lines)
}

/// 这种预览还没搬到 Tondo：先只画图标和名字。
fn named<H: PreviewHost>(host: &H, path: &Path, content: &PreviewContent) -> Element<H> {
    let kind = match content {
        PreviewContent::Folder(_) => FileKind::Directory,
        _ => FileKind::File,
    };
    stacked(name_lines(host, path, kind))
}

fn name_lines<H: PreviewHost>(host: &H, path: &Path, kind: FileKind) -> Vec<Element<H>> {
    let name = path.file_name().unwrap_or(path.as_os_str());
    let icon = path_entry_icon(host.file_icon_style(), kind, path);
    vec![
        host.entry_icon(icon, ICON_EDGE),
        paragraph(name.to_string_lossy().into_owned())
            .size(TextSize::Title)
            .align(Align::Center)
            .into(),
    ]
}

/// 出了问题、缺了东西：警示图标、灰的说明，有能做的事时下面一个按钮。
fn trouble<H: PreviewHost>(host: &H, message: String, action: Option<Element<H>>) -> Element<H> {
    let mut lines = vec![
        icon(host.symbol(IconSymbol::TriangleAlert))
            .size(ALERT_EDGE)
            .tone(Tone::Muted)
            .into(),
        caption(message),
    ];
    lines.extend(action);
    column(lines).gap(12.0).align(Align::Center).into()
}

fn caption<H: PreviewHost>(line: String) -> Element<H> {
    paragraph(line)
        .tone(Tone::Muted)
        .align(Align::Center)
        .into()
}

fn stacked<H: PreviewHost>(lines: Vec<Element<H>>) -> Element<H> {
    column(lines).gap(GAP).align(Align::Center).into()
}

/// 在给的地方正中，最宽 [`MAX_TEXT_WIDTH`]。
fn centered<H: PreviewHost>(content: Element<H>) -> Element<H> {
    container(container(content).width(MAX_TEXT_WIDTH))
        .center()
        .width(fill())
        .height(fill())
        .into()
}

#[cfg(test)]
#[path = "tondo_panel_tests.rs"]
mod tests;
