//! 记下来的一次重画：控件按先后记下要画什么（[`crate::Painter`]），画完再一起落到像素上。
//!
//! 整窗重画时像素是大头（2560×1440 一层填色单线程就要 1 毫秒多），记下来以后一个线程画不完的把
//! 要画的那块横着切成几条，几个线程一起画：每条从头到尾把记下的每一步只画在自己那几行里，和一个
//! 线程按这几行裁着画一模一样（按区域重画本来就要求裁着画和整块画结果相同）。要读已经画好的像素的那一步
//! （背后模糊）是分界：前面的都画完它才做，它做完后面的才接着画。

use std::ops::Range;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use cosmic_text::SwashContent;
use rayon::{ThreadPool, ThreadPoolBuilder};

use crate::corner::{CornerMask, RoundedShape};
use crate::glyph_run::GlyphRun;
use crate::image_region::ImageRegion;
use crate::raster::Raster;
use crate::shadow::ShadowField;
use crate::{Color, Image, Rect};

/// 一个线程最多画这么久，再久就叫别的线程来帮着画剩下的条。一个线程画得完的不叫：叫醒的线程干完还要
/// 空转一会儿才睡，多叫醒一个每帧就多花零点几毫秒 CPU（每次都叫醒 8 个时，换排序、展开收起每帧的 CPU
/// 是一个线程画的两倍上下）。按像素多少估不准：同样大的一块，确认框带着大阴影、压暗整窗，比换深浅贵
/// 两三倍，所以照这一帧已经画完的几条量出来估。试过 1.5 毫秒：CPU 少一成上下，列表↔网格最慢一帧到
/// 4 毫秒边上；1 毫秒时 3.6。
pub(crate) const SHARE: Duration = Duration::from_micros(1000);
/// 切多细（像素）：先画的几条拿来估全部要多久，也让叫来帮忙的有条可拿。
pub(crate) const BAND_PIXELS: i64 = 64 * 1024;
const MAX_BANDS: i64 = 48;
/// 连调用的线程在内，画的线程最多这么多：再多内存带宽先满了（2560×1440 整窗填色、混色、再填色，
/// 1 个线程 1.1 毫秒、4 个 0.30、8 个 0.23、16 个 0.27）。
const MAX_THREADS: usize = 8;

/// 记下的一步：画什么，只准画在 `clip` 里。别的画法（显卡）按 [`Step::primitive`] 看它。
pub struct Step {
    pub(crate) clip: Rect,
    /// 会画到的范围（记的时候估的，已经裁到 `clip` 里）：只会比实际画到的大，字形还没光栅化，按一行的高度
    /// 往外放了一圈。
    pub(crate) reach: Rect,
    pub(crate) command: Command,
}

pub(crate) enum Command {
    /// 直接换成这个颜色，不混色。
    Clear {
        rect: Rect,
        color: Color,
    },
    FillRect {
        rect: Rect,
        color: Color,
    },
    /// 整像素对齐的圆角矩形（`shape`），角查 `mask`。
    RoundedRect {
        rect: Rect,
        shape: RoundedShape,
        mask: Arc<CornerMask>,
        color: Color,
    },
    /// 边落在小数像素上的圆角矩形。
    Shape {
        shape: RoundedShape,
        color: Color,
    },
    /// 圆角矩形里面从原来的换成这个颜色，不混色：`strength` 是 1 就全换掉，不到 1 换到那几成；边上没盖满的按覆盖率
    /// 再少换一些。整像素对齐的带上矩形和角的覆盖率表。
    Replace {
        shape: RoundedShape,
        mask: Option<(Rect, Arc<CornerMask>)>,
        color: Color,
        strength: f32,
    },
    /// 外框减内框的一圈边。整像素对齐、整像素宽的带上两框的角的覆盖率表（`masks`），按表画，不逐个像素
    /// 算曲线：大圆角的卡片描一圈细线，逐个算的话角里几千个像素各算两遍曲线。
    Stroke {
        outer: RoundedShape,
        inner: RoundedShape,
        color: Color,
        masks: Option<Box<RingMasks>>,
    },
    /// 按 `frame` 那么大的覆盖率蒙版盖一块颜色（存起来的图标，`key` 是存它的键），绕 `frame` 的中心顺时针
    /// 转 `turn`（弧度，0 是不转）。
    Mask {
        frame: Rect,
        key: u64,
        mask: Arc<[u8]>,
        color: Color,
        turn: f32,
    },
    /// 一行字里的第 `range` 个字形，`origin` 是这一行的左边、基线：灰度的按 `color` 盖，彩色的（表情）照原色画。
    Glyphs {
        origin: (i32, i32),
        run: Arc<GlyphRun>,
        range: Range<u32>,
        color: Color,
    },
    /// 带圆角的图片：`shape` 是 `frame` 带上圆角，`corners` 是它的角的覆盖率表。
    Image {
        image: Image,
        origin: (i32, i32),
        frame: Rect,
        rounded: Option<(RoundedShape, Arc<CornerMask>)>,
    },
    /// 图片的一块，画的时候才缩；`frame`、`rounded` 同上。
    ImageRegion {
        drawn: Box<ImageRegion>,
        frame: Rect,
        rounded: Option<(RoundedShape, Arc<CornerMask>)>,
    },
    /// 一帧视频，缩到 `rect`（物理像素）那么大画。`picture` 是 CPU 画法转好的那张（[`Step::convert_videos`]）。
    Video {
        video: crate::video::VideoFrame,
        rect: Rect,
        picture: OnceLock<Image>,
    },
    Shadow {
        field: Box<ShadowField>,
        color: Color,
        /// 浓度每一档（1/255）的预乘颜色，记的时候算一次，几条共用。
        levels: Arc<[[u8; 4]; 256]>,
    },
    Polyline {
        points: Box<[(f32, f32)]>,
        width: f32,
        color: Color,
    },
    Circle {
        center: (f32, f32),
        outer: f32,
        inner: Option<f32>,
        color: Color,
    },
    Arc {
        center: (f32, f32),
        radius: f32,
        width: f32,
        angles: (f32, f32),
        color: Color,
    },
    /// 背后模糊：读已经画好的像素，前后的步骤以它为界分开画。
    Blur {
        rect: Rect,
        corner: f32,
        frost: crate::blur::Frost,
    },
    /// 再盖一次最近糊的那一份（[`crate::Painter::blur_again`]）：放大、盖回去和模糊的最后一步一样，也以它为界分开画。
    BlurAgain {
        rect: Rect,
        corner: f32,
        frost: crate::blur::Frost,
    },
    /// 整块按 `opacity` 淡下去的一组（[`crate::Painter::faded`]），只画在 `area` 里；有 `rounded` 时只露出那个圆角
    /// 矩形里面，角上按它的覆盖率表淡掉（[`crate::Painter::rounded`]）。
    Group {
        area: Rect,
        opacity: f32,
        steps: Vec<Step>,
        rounded: Option<(RoundedShape, Arc<CornerMask>)>,
    },
}

/// 一圈边的外框、内框（整像素对齐的矩形）和各自的角的覆盖率表。
pub(crate) struct RingMasks {
    pub(crate) outer: (Rect, Arc<CornerMask>),
    pub(crate) inner: (Rect, Arc<CornerMask>),
}

impl Step {
    /// 只准画在这里面。
    pub fn clip(&self) -> Rect {
        self.clip
    }

    /// 把要画的视频换成屏幕颜色、缩好。要在分条画以前做：它也找画画的那几个线程帮忙，留到画的时候转，几个线程都等着
    /// 它，就没有线程来帮它，谁也走不动。
    fn convert_videos(&self) {
        match &self.command {
            Command::Video {
                video,
                rect,
                picture,
            } => {
                picture.get_or_init(|| video.scaled(rect.width as u32, rect.height as u32));
            }
            Command::Group { steps, .. } => steps.iter().for_each(Self::convert_videos),
            Command::Clear { .. }
            | Command::FillRect { .. }
            | Command::RoundedRect { .. }
            | Command::Shape { .. }
            | Command::Replace { .. }
            | Command::Stroke { .. }
            | Command::Mask { .. }
            | Command::Glyphs { .. }
            | Command::Image { .. }
            | Command::ImageRegion { .. }
            | Command::Shadow { .. }
            | Command::Polyline { .. }
            | Command::Circle { .. }
            | Command::Arc { .. }
            | Command::Blur { .. }
            | Command::BlurAgain { .. } => {}
        }
    }

    /// 画到的地方真正有多大：字形这时已经光栅化了，按它实际的大小；别的就是记的时候算的。
    pub(crate) fn drawn_bounds(&self) -> Rect {
        match &self.command {
            Command::Glyphs {
                origin, run, range, ..
            } => run
                .images(range)
                .fold(Rect::default(), |bounds, (frame, ..)| bounds.union(frame))
                .translate(origin.0, origin.1)
                .intersect(self.clip),
            _ => self.reach,
        }
    }

    /// 淡下去的一组里这一步能不能直接画在底下的像素上（[`Raster::fade`]）：直接换色的不和底下混，
    /// 套着的一组自己要先画进一层，叠着的字形会互相透出来，都得先画进组的那一层。
    pub(crate) fn fades_in_place(&self) -> bool {
        match &self.command {
            Command::Clear { .. } | Command::Replace { .. } | Command::Group { .. } => false,
            Command::Glyphs { run, range, .. } => range.len() == 1 || !run.overlaps(),
            _ => true,
        }
    }

    pub(crate) fn paint(&self, raster: &mut Raster) {
        raster.restrict(self.clip);
        if !raster.clip.intersects(self.reach) {
            return;
        }
        match &self.command {
            Command::Clear { rect, color } => raster.clear(*rect, *color),
            Command::FillRect { rect, color } => raster.fill_rect(*rect, *color),
            Command::RoundedRect {
                rect, mask, color, ..
            } => raster.fill_rounded_rect(*rect, mask, *color),
            Command::Shape { shape, color } => raster.fill_shape(shape, *color),
            Command::Replace {
                shape,
                mask,
                color,
                strength,
            } => match mask {
                Some((rect, mask)) => raster.replace_rounded_rect(*rect, mask, *color, *strength),
                None => raster.replace_shape(shape, *color, *strength),
            },
            Command::Stroke {
                outer,
                inner,
                color,
                masks,
            } => match masks {
                Some(masks) => raster.stroke_ring(masks, *color),
                None => raster.stroke_shape(outer, inner, *color),
            },
            Command::Mask {
                frame,
                mask,
                color,
                turn,
                ..
            } if *turn == 0.0 => raster.draw_mask(*frame, mask, *color),
            Command::Mask {
                frame,
                mask,
                color,
                turn,
                ..
            } => raster.draw_turned_mask(*frame, mask, *turn, *color),
            Command::Glyphs {
                origin,
                run,
                range,
                color,
            } => {
                for (frame, _, image) in run.images(range) {
                    let frame = frame.translate(origin.0, origin.1);
                    match image.content {
                        SwashContent::Color => raster.draw_rgba(frame, &image.data),
                        // 只按灰度光栅化，不会出现分色蒙版。
                        SwashContent::Mask | SwashContent::SubpixelMask => {
                            raster.draw_mask(frame, &image.data, *color);
                        }
                    }
                }
            }
            Command::Image {
                image,
                origin,
                frame,
                rounded,
            } => {
                let corners = rounded.as_ref().map(|(_, corners)| &**corners);
                raster.draw_image(image, *origin, *frame, corners);
            }
            Command::ImageRegion {
                drawn,
                frame,
                rounded,
            } => {
                let corners = rounded.as_ref().map(|(_, corners)| &**corners);
                raster.draw_image_region(drawn, *frame, corners);
            }
            Command::Video { rect, picture, .. } => {
                let picture = picture.get().expect("分条画之前转好了");
                raster.draw_image(picture, (rect.x, rect.y), *rect, None);
            }
            Command::Shadow { field, levels, .. } => raster.draw_shadow(field, levels),
            Command::Polyline {
                points,
                width,
                color,
            } => raster.draw_polyline(points, *width, *color),
            Command::Circle {
                center,
                outer,
                inner,
                color,
            } => raster.circle(*center, *outer, *inner, *color),
            Command::Arc {
                center,
                radius,
                width,
                angles,
                color,
            } => raster.stroke_arc(*center, *radius, *width, *angles, *color),
            Command::Group {
                area,
                opacity,
                steps,
                rounded,
            } => raster.draw_group(*area, *opacity, steps, rounded.as_ref()),
            // 最外面一层的模糊在分界处单独做，到不了这里；淡入淡出的组里的模糊读不到组外面画好的东西，
            // 不画（只在淡的那一会儿看不出毛玻璃）。
            Command::Blur { .. } | Command::BlurAgain { .. } => {}
        }
    }
}

/// 把 `steps` 画进整块画布的像素（`width` 宽）里的 `regions`（互不重叠的几块，每一步只画在它自己那块里）。
/// `blur` 是模糊用的缓冲区。
pub(crate) fn rasterize(
    steps: &[Step],
    pixels: &mut [u8],
    width: i32,
    regions: &[Rect],
    blur: &mut crate::blur::BlurBuffers,
) {
    let span = regions
        .iter()
        .fold(Rect::default(), |span, region| span.union(*region));
    let area = regions.iter().map(Rect::area).sum();
    steps.iter().for_each(Step::convert_videos);
    // 条按面积切：滚动只露出窄窄一条，里面几百个没见过的字就都落在一两个线程上。
    crate::ready_pixels(steps);
    let mut rest = steps;
    loop {
        let blurs = |step: &Step| {
            matches!(
                step.command,
                Command::Blur { .. } | Command::BlurAgain { .. }
            )
        };
        let barrier = rest.iter().position(blurs);
        let (before, after) = rest.split_at(barrier.unwrap_or(rest.len()));
        paint_rows(before, pixels, width, span, area);
        let Some((step, after)) = after.split_first() else {
            return;
        };
        match step.command {
            Command::Blur {
                rect,
                corner,
                frost,
            } => crate::blur::blur_behind(pixels, width, step.clip, (rect, corner, frost), blur),
            Command::BlurAgain {
                rect,
                corner,
                frost,
            } => crate::blur::blur_again(pixels, width, step.clip, (rect, corner, frost), blur),
            _ => unreachable!("在模糊那一步切开的"),
        }
        rest = after;
    }
}

/// 画 `span` 那几行（几块要画的区域合起来的外框，一共 `area` 个像素）：一帧里几块的活一起算要不要叫别的
/// 线程帮忙（分开一块块算，每块都觉得自己一个线程画得完，加起来就超了）。条按行切，每一步只画在自己的
/// 裁剪框里，几块之间空着的行什么都不画。
fn paint_rows(steps: &[Step], pixels: &mut [u8], width: i32, region: Rect, area: i64) {
    if steps.is_empty() || region.is_empty() {
        return;
    }
    let band_height = (region.height as usize).div_ceil(band_count(area));
    let stride = width as usize * 4;
    let rows = &mut pixels[region.y as usize * stride..region.bottom() as usize * stride];
    share_bands(rows, band_height * stride, |index, band| {
        let top = region.y + (index * band_height) as i32;
        let band_rows = Rect::new(region.x, top, region.width, band_height as i32);
        let mut raster = Raster::new(band, width, (0, top), region.intersect(band_rows));
        for step in steps {
            step.paint(&mut raster);
        }
    });
}

/// 正等着看的画：[`share_bands_by`]，每个线程最多画 [`SHARE`]。
pub(crate) fn share_bands(rows: &mut [u8], band: usize, paint: impl Fn(usize, &mut [u8]) + Sync) {
    share_bands_by(SHARE, rows, band, paint);
}

/// 把 `rows` 每 `band` 个字节切一条交给 `paint(第几条, 那一条)`：调用的线程先画，照已经画完的几条估一个线程画完
/// 全部要多久，每个线程最多画 `share`，差几个叫几个。
pub(crate) fn share_bands_by(
    share: Duration,
    rows: &mut [u8],
    band: usize,
    paint: impl Fn(usize, &mut [u8]) + Sync,
) {
    let bands = rows.len().div_ceil(band.max(1));
    let Some(pool) = pool().filter(|_| bands > 1) else {
        for (index, chunk) in rows.chunks_mut(band.max(1)).enumerate() {
            paint(index, chunk);
        }
        return;
    };
    let queue = Mutex::new(rows.chunks_mut(band).enumerate());
    // 画完了几条、一共画了多久（各个线程加起来）。
    let painted = AtomicUsize::new(0);
    let work = AtomicU64::new(0);
    // 拿条时才锁，画的时候不锁。
    let take = || queue.lock().expect("拿条时不会出错").next();
    let run = |(index, chunk): (usize, &mut [u8])| {
        let started = Instant::now();
        paint(index, chunk);
        work.fetch_add(started.elapsed().as_nanos() as u64, Ordering::Relaxed);
        painted.fetch_add(1, Ordering::Relaxed);
    };
    let help = || {
        while let Some(chunk) = take() {
            run(chunk);
        }
    };
    let most = pool.current_num_threads() + 1;
    pool.in_place_scope(|scope| {
        let mut threads = 1;
        while let Some(chunk) = take() {
            run(chunk);
            let done = painted.load(Ordering::Relaxed).max(1) as u64;
            let alone = work.load(Ordering::Relaxed) / done * bands as u64;
            let wanted = (alone.div_ceil(share.as_nanos() as u64) as usize).min(most);
            while threads < wanted {
                scope.spawn(|_| help());
                threads += 1;
            }
        }
    });
}

/// 一共要画 `area` 个像素时切成几条：少的一条，在调用的线程上直接画。
fn band_count(area: i64) -> usize {
    (area / BAND_PIXELS).clamp(1, MAX_BANDS) as usize
}

/// 帮着画的几个线程（调用的线程自己也画），整个程序共用，第一次用到时才建。建不起来（系统不让开
/// 线程）就都在调用的线程上画，只是慢些。
pub(crate) fn pool() -> Option<&'static ThreadPool> {
    static POOL: OnceLock<Option<ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let helpers = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(MAX_THREADS)
            - 1;
        if helpers == 0 {
            return None;
        }
        ThreadPoolBuilder::new()
            .num_threads(helpers)
            .thread_name(|index| format!("tondo-paint-{index}"))
            .build()
            .inspect_err(|error| tracing::warn!(%error, "paint threads could not start; painting on one thread"))
            .ok()
    })
    .as_ref()
}

#[cfg(test)]
#[path = "scene_tests.rs"]
mod tests;
