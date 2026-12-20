//! SVG 放大后的细节：底下是整张按屏幕大小渲染的那张，放大到它不够清楚时，在解码进程里按屏幕像素
//! 渲染看得见的那一块（外加一圈余量）盖在上面。平移出余量、缩放变了才重渲；同时只有一块在路上，回来时
//! 视口又变了就按新的再要一次。内存只跟窗口大小有关，不像整张按放大后的尺寸光栅化那样能到几百 MB。

use crate::task::Task;
use bennu_ui_types::image;
use sandboxed_decoding::protocol::{PixelSize, SvgInfo, SvgView};

use crate::original_image_preview::SharedSvgSession;
use crate::preview::{ImagePreviewContent, PreviewContent, PreviewState};
use crate::preview_message::PreviewMessage;
use crate::zoom_tiles::{SvgDetail, TileView, ZoomTilesMessage};

/// 看得见的部分每边再多渲染这么多（按看得见的宽高算）：小幅平移不用重渲。
const MARGIN: f32 = 0.25;
/// 已有的那块每个单位的像素在要的这么多倍之内就不重渲（缩小一点还清楚，放大一点不至于浪费）。
const DENSITY_RANGE: (f32, f32) = (0.9, 1.6);

#[derive(Debug, Default)]
pub(crate) struct SvgDetailState {
    shown: Option<SvgDetail>,
    rendering: bool,
    /// 渲染出过错：这张图停在底下那张，不再试（免得每次平移都重来一遍）。
    failed: bool,
}

impl super::PreviewEngine {
    /// 放大到底下那张不够清楚：看得见的那块还没有（或者清晰度不对）就去渲染。
    pub(crate) fn request_svg_detail(&mut self, view: TileView) -> Task<PreviewMessage> {
        self.zoom_tile_view = Some(view);
        self.render_visible_svg_detail()
    }

    /// 缩回到底下那张够用：那块丢掉（会话留着，再放大直接渲染）。
    pub(crate) fn release_svg_detail(&mut self) {
        self.zoom_tile_view = None;
        self.svg_detail.shown = None;
    }

    pub(crate) fn accept_svg_detail(
        &mut self,
        generation: u64,
        outcome: Result<SvgDetail, String>,
    ) -> Task<PreviewMessage> {
        if generation != self.original_image_preview_generation {
            return Task::none();
        }
        self.svg_detail.rendering = false;
        match outcome {
            Ok(detail) if self.zoom_tile_view.is_some() => self.svg_detail.shown = Some(detail),
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(target: "app_ui::preview", %error, "rendering the zoomed SVG failed");
                self.svg_detail.failed = true;
                return Task::none();
            }
        }
        // 渲染的时候视口可能又动了。
        self.render_visible_svg_detail()
    }

    pub(crate) fn visible_svg_detail(&self) -> Option<&SvgDetail> {
        self.zoom_tile_view.and(self.svg_detail.shown.as_ref())
    }

    fn render_visible_svg_detail(&mut self) -> Task<PreviewMessage> {
        let Some(view) = self.zoom_tile_view else {
            return Task::none();
        };
        if self.svg_detail.rendering || self.svg_detail.failed {
            return Task::none();
        }
        let Some(PreviewState::Ready(PreviewContent::Image(ImagePreviewContent::OriginalSvg {
            info,
            session,
            ..
        }))) = &self.preview
        else {
            return Task::none();
        };
        let Some(wanted) = wanted_region(&view, *info) else {
            return Task::none();
        };
        if self
            .svg_detail
            .shown
            .as_ref()
            .is_some_and(|shown| covers(shown, &view, *info, wanted.density))
        {
            return Task::none();
        }
        self.svg_detail.rendering = true;
        render_command(
            session.clone(),
            wanted,
            self.original_image_preview_generation,
        )
    }
}

/// 要渲染的一块：看得见的部分加一圈余量（SVG 坐标），按现在的显示清晰度要多少像素。
struct WantedRegion {
    region: SvgView,
    pixels: PixelSize,
    density: f32,
}

fn wanted_region(view: &TileView, info: SvgInfo) -> Option<WantedRegion> {
    let [left, top, right, bottom] = view.visible_fraction()?;
    let (margin_x, margin_y) = ((right - left) * MARGIN, (bottom - top) * MARGIN);
    let left = (left - margin_x).max(0.0);
    let top = (top - margin_y).max(0.0);
    let right = (right + margin_x).min(1.0);
    let bottom = (bottom + margin_y).min(1.0);
    let density = view.shown_pixel_width() / info.width;
    let region = SvgView {
        x: left * info.width,
        y: top * info.height,
        width: (right - left) * info.width,
        height: (bottom - top) * info.height,
    };
    let pixels = PixelSize {
        width: (region.width * density).round().max(1.0) as u32,
        height: (region.height * density).round().max(1.0) as u32,
    };
    Some(WantedRegion {
        region,
        pixels,
        density,
    })
}

/// 已有的那块盖得住看得见的部分、清晰度也合适。
fn covers(shown: &SvgDetail, view: &TileView, info: SvgInfo, density: f32) -> bool {
    let Some([left, top, right, bottom]) = view.visible_fraction() else {
        return true;
    };
    let region = shown.region;
    let epsilon = 1e-3;
    let inside = region.x <= left * info.width + epsilon
        && region.y <= top * info.height + epsilon
        && region.x + region.width >= right * info.width - epsilon
        && region.y + region.height >= bottom * info.height - epsilon;
    let ratio = shown.density / density;
    inside && (DENSITY_RANGE.0..=DENSITY_RANGE.1).contains(&ratio)
}

fn render_command(
    session: SharedSvgSession,
    wanted: WantedRegion,
    generation: u64,
) -> Task<PreviewMessage> {
    let WantedRegion {
        region,
        pixels,
        density,
    } = wanted;
    Task::perform(
        async move {
            let rendered = session.0.lock().await.render(region, pixels).await;
            rendered
                .map(|pixels| SvgDetail {
                    region,
                    handle: image::Handle::from_rgba(
                        pixels.width(),
                        pixels.height(),
                        pixels.into_bytes(),
                    ),
                    density,
                })
                .map_err(|error| error.to_string())
        },
        move |outcome| {
            PreviewMessage::ZoomTiles(ZoomTilesMessage::SvgRendered {
                generation,
                outcome,
            })
        },
    )
}

#[cfg(test)]
mod tests {
    use bennu_ui_types::{Point, Size};

    use super::*;

    const SVG: SvgInfo = SvgInfo {
        width: 100.0,
        height: 50.0,
        has_intrinsic_size: true,
    };

    /// 媒体区 400×200，适应时图正好占满；`scale` 倍放大、按 `offset` 平移。
    fn view(scale: f32, offset: Point) -> TileView {
        TileView {
            panel: Size::new(400.0, 200.0),
            fit: Size::new(400.0, 200.0),
            scale,
            offset,
            display_scale: 2.0,
        }
    }

    fn rendered(wanted: &WantedRegion) -> SvgDetail {
        SvgDetail {
            region: wanted.region,
            handle: image::Handle::from_rgba(1, 1, vec![0; 4]),
            density: wanted.density,
        }
    }

    /// 放大 4 倍看正中间：要的是中间那 1/4 外加每边再多它的 1/4，按屏幕像素渲染（不按整张放大后的大小）。
    #[test]
    fn the_wanted_region_is_the_visible_part_with_a_margin_at_screen_density() {
        let wanted = wanted_region(&view(4.0, Point::ORIGIN), SVG).unwrap();
        assert_eq!(wanted.density, 400.0 * 4.0 * 2.0 / 100.0);
        let region = wanted.region;
        assert!((region.x - 31.25).abs() < 1e-3, "{region:?}");
        assert!((region.width - 37.5).abs() < 1e-3, "{region:?}");
        assert!((region.y - 15.625).abs() < 1e-3, "{region:?}");
        assert!((region.height - 18.75).abs() < 1e-3, "{region:?}");
        assert_eq!(
            wanted.pixels,
            PixelSize {
                width: 1200,
                height: 600
            }
        );
    }

    /// 余量以内的平移不重渲；平移出余量、或者缩放差太多（太糊、太浪费）才重渲。
    #[test]
    fn a_rendered_region_is_reused_until_the_view_leaves_it_or_the_density_drifts() {
        let shown = rendered(&wanted_region(&view(4.0, Point::ORIGIN), SVG).unwrap());
        let density = |view: &TileView| wanted_region(view, SVG).unwrap().density;

        let nudged = view(4.0, Point::new(30.0, 10.0));
        assert!(covers(&shown, &nudged, SVG, density(&nudged)));

        let panned_away = view(4.0, Point::new(400.0, 0.0));
        assert!(!covers(&shown, &panned_away, SVG, density(&panned_away)));

        let sharper = view(8.0, Point::ORIGIN);
        assert!(!covers(&shown, &sharper, SVG, density(&sharper)));

        let slightly_smaller = view(3.8, Point::ORIGIN);
        assert!(covers(
            &shown,
            &slightly_smaller,
            SVG,
            density(&slightly_smaller)
        ));
    }

    /// 边上的余量不出图：靠左上角看时从 0 开始。
    #[test]
    fn the_margin_stays_inside_the_picture() {
        let corner = view(4.0, Point::new(600.0, 300.0));
        let region = wanted_region(&corner, SVG).unwrap().region;
        assert_eq!((region.x, region.y), (0.0, 0.0));
        assert!(region.width <= SVG.width && region.height <= SVG.height);
    }
}
