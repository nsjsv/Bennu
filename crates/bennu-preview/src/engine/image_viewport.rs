//! 图片预览缩放/平移交互：呈现面视口尺寸由宿主传入（预览窗口/右侧面板两种表面的几何归宿主）。
//! 放大到超过已解出的像素（先按屏幕大小解）时，在后台解一次原图换上。
//!
//! 两个面各缩放各的；补像素（原图、超大图的块、SVG 看得见那块）只按拿着会话的那个面算：
//! 块和 SVG 细节只跟一份视口几何。窗口开着时侧边自己放大，用屏幕大小那张——侧边那么窄，
//! 放大好几倍也够清楚。

use crate::task::Task;
use bennu_ui_types::Size;
use sandboxed_decoding::protocol::DecodeBound;

use crate::commands::preview::original_image_preview_command;
use crate::document_preview::PageFit;
use crate::image_preview_viewport::{
    image_preview_zoom_multiplier, ImagePreviewViewport, PreviewImageViewportMessage,
    IMAGE_PREVIEW_ZOOM_STEP,
};
use crate::preview::{
    image_preview_size, ImagePreviewContent, PreviewContent, PreviewSize, PreviewState,
};
use crate::preview_message::PreviewMessage;
use crate::zoom_tiles::TileView;

/// 显示出来的像素比已解出的多这么多以内不换原图：浮点误差，不值得再解一次。
const RESOLUTION_UPGRADE_SLACK: f32 = 1.02;

impl super::PreviewEngine {
    /// 图片预览的缩放/平移交互，`panel_size` 是 `surface` 那个面的媒体区。仅在静态图片预览
    /// 显示时生效：GIF/视频等面板没有接入 mouse_area，收到迟到消息也直接忽略。
    pub fn update_preview_image_viewport(
        &mut self,
        surface: super::PreviewLoadSurface,
        message: PreviewImageViewportMessage,
        panel_size: PreviewSize,
    ) -> Task<PreviewMessage> {
        let Some(PreviewState::Ready(PreviewContent::Image(content))) = &self.preview else {
            return Task::none();
        };
        let (image_width, image_height) = content.dimensions();
        // 缩略图占位时尺寸是缩略图的，不知道 1:1 在哪。
        let source_width = match content {
            ImagePreviewContent::Thumbnail { .. } => None,
            _ => Some(image_width),
        };

        let panel = Size::new(panel_size.width, panel_size.height);
        let (fit_width, fit_height) = image_preview_size(panel_size, image_width, image_height);
        let fit = Size::new(fit_width, fit_height);
        let display_scale = self.display_scale();
        let viewport = self.image_viewports.of_mut(surface);
        let actual = source_width
            .map(|width| ImagePreviewViewport::actual_size_scale(width, fit, display_scale));
        let at_actual =
            actual.is_some_and(|actual| (viewport.scale - actual).abs() <= actual * 1e-3);
        // 缩放范围只为像素图按 1:1 放宽：SVG 放大是按显示大小把整张图重画一遍，放到原始
        // 像素的 16 倍会画出几十亿像素，所以 SVG 照旧在适应窗口的 0.2–8 倍之间。
        let range = match content {
            ImagePreviewContent::OriginalRaster { .. } => actual,
            _ => None,
        };
        let zoom = |viewport: &mut ImagePreviewViewport, multiplier, anchor| {
            viewport.apply_zoom(multiplier, anchor, panel, fit, range);
        };
        match message {
            PreviewImageViewportMessage::PointerMoved(position) => {
                viewport.apply_pointer_motion(position, panel, fit);
            }
            PreviewImageViewportMessage::PointerLeft => viewport.pointer = None,
            PreviewImageViewportMessage::PanStarted(at) => {
                viewport.pointer = Some(at);
                viewport.panning = true;
            }
            PreviewImageViewportMessage::PanEnded => viewport.panning = false,
            PreviewImageViewportMessage::Zoomed(delta, at) => {
                viewport.pointer = Some(at);
                zoom(viewport, image_preview_zoom_multiplier(delta), Some(at));
            }
            PreviewImageViewportMessage::DoubleClicked(at) => match actual {
                _ if viewport.is_zoomed() => viewport.reset(),
                Some(actual) => {
                    viewport.pointer = Some(at);
                    zoom(viewport, actual / viewport.scale, Some(at));
                }
                None => {}
            },
            PreviewImageViewportMessage::ZoomedIn => zoom(viewport, IMAGE_PREVIEW_ZOOM_STEP, None),
            PreviewImageViewportMessage::ZoomedOut => {
                zoom(viewport, 1.0 / IMAGE_PREVIEW_ZOOM_STEP, None);
            }
            PreviewImageViewportMessage::FitRequested => viewport.reset(),
            PreviewImageViewportMessage::ActualSizeRequested => {
                if let Some(actual) = actual {
                    zoom(viewport, actual / viewport.scale, None);
                }
            }
            PreviewImageViewportMessage::FitOrActualToggled => match actual {
                Some(_) if at_actual => viewport.reset(),
                Some(actual) => zoom(viewport, actual / viewport.scale, None),
                None => {}
            },
        }
        if surface != self.preview_load_surface {
            return Task::none();
        }
        self.image_surface = Some(panel_size);
        self.load_full_image_when_magnified(panel, fit)
    }

    /// 预览区域改了大小（窗口拉大、右侧面板变宽变高、底部终端开关）：文档重排（页默认多宽见 `page_fit`）；图适应窗口的
    /// 大小跟着变，放大后要的像素也变了，和缩放、平移之后一样，重新看要不要原尺寸、要读哪些块。大小没变时
    /// 什么都不做，宿主每条消息处理完都可以问一次，不用在每个改大小的入口各接一遍。
    pub fn preview_surface_resized(
        &mut self,
        panel_size: PreviewSize,
        page_fit: PageFit,
    ) -> Task<PreviewMessage> {
        if let Some(PreviewState::Ready(PreviewContent::PagedDocument(_))) = &self.preview {
            return self.fit_document_preview(panel_size, page_fit);
        }
        if self.image_surface == Some(panel_size) {
            return Task::none();
        }
        self.image_surface = Some(panel_size);
        let Some(PreviewState::Ready(PreviewContent::Image(content))) = &self.preview else {
            return Task::none();
        };
        let (image_width, image_height) = content.dimensions();
        let (fit_width, fit_height) = image_preview_size(panel_size, image_width, image_height);
        self.load_full_image_when_magnified(
            Size::new(panel_size.width, panel_size.height),
            Size::new(fit_width, fit_height),
        )
    }

    /// 屏幕量好了：记下物理像素（下一张图按它解）和缩放倍数（1:1、文档渲染），开着的独立窗口按它再收一遍
    /// （第一次量到、换了屏幕时窗口可能超出屏幕）。
    pub(crate) fn accept_preview_display(
        &mut self,
        display: Option<crate::preview::DisplayMetrics>,
    ) {
        let Some(display) = display else {
            return;
        };
        self.display = Some(display);
        self.refit_preview_window_to_screen();
    }

    /// 逻辑像素换物理像素的倍数；还没量到按 1。
    pub(crate) fn display_scale(&self) -> f32 {
        self.display.map_or(1.0, |display| display.scale_factor)
    }

    /// 原图按屏幕大小解：再大窗口也放不下更多像素，放大时再解原图。
    pub fn image_decode_bound(&self) -> DecodeBound {
        let display = self
            .display
            .map_or(crate::video_preview::FALLBACK_DISPLAY, |display| {
                display.pixels
            });
        DecodeBound::within(display.width, display.height)
    }

    /// 按拿着会话的那个面看要不要更多像素。
    fn load_full_image_when_magnified(&mut self, panel: Size, fit: Size) -> Task<PreviewMessage> {
        let viewport = self.image_viewports.of(self.preview_load_surface);
        let shown_pixels = fit.width * viewport.scale * self.display_scale();
        let view = TileView {
            panel,
            fit,
            scale: viewport.scale,
            offset: viewport.offset,
            display_scale: self.display_scale(),
        };
        let Some(PreviewState::Ready(PreviewContent::Image(content))) = &self.preview else {
            return Task::none();
        };
        let (path, raster_handle, width, height) = match content {
            ImagePreviewContent::OriginalRaster {
                path,
                raster_handle,
                width,
                height,
                pixel_width,
                ..
            } => {
                if pixel_width >= width
                    || shown_pixels <= *pixel_width as f32 * RESOLUTION_UPGRADE_SLACK
                {
                    self.release_zoom_tiles();
                    return Task::none();
                }
                (path, raster_handle, width, height)
            }
            // SVG 放多大都能渲染清楚：底下那张不够了就渲染看得见的那块。
            ImagePreviewContent::OriginalSvg {
                base_pixel_width, ..
            } => {
                if shown_pixels <= *base_pixel_width as f32 * RESOLUTION_UPGRADE_SLACK {
                    self.release_svg_detail();
                    return Task::none();
                }
                return self.request_svg_detail(view);
            }
            ImagePreviewContent::Thumbnail { .. } => return Task::none(),
        };
        // 整张解超过 64 MB 的不整张解：切块，只读看得见的部分。
        if sandboxed_decoding::tile_layout::needs_tiling(*width, *height) {
            let upright = sandboxed_decoding::protocol::PixelSize {
                width: *width,
                height: *height,
            };
            return self.request_zoom_tiles(path.clone(), upright, view);
        }
        if self.full_image_requested {
            return Task::none();
        }
        self.full_image_requested = true;
        // 同一代际，换图或关掉时一起作废。
        original_image_preview_command(
            path.clone(),
            self.original_image_preview_generation,
            DecodeBound::FULL,
            Some(raster_handle.clone()),
            self.original_image_preview_cancel
                .clone()
                .unwrap_or_default(),
            None,
        )
    }
}

#[cfg(test)]
mod tests;
