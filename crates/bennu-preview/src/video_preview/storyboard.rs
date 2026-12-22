//! 进度条缩略图：把一个视频按时间均分成几格，每格取中间那一刻（前一个关键帧）缩成小图。
//! 先做中间那格，再做四分之一处、四分之三处……做了几格就盖住整条进度条；还没做到的格子
//! 用离得最近的做好的那张。只放在内存里，换文件就丢。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use bennu_ui_types::image;
use bennu_ui_types::Size;
use futures::stream::{self, Stream, StreamExt};

use super::{load_video_still, FramePlan, SeekPrecision};

/// 每格大约这么长。
const SECONDS_PER_CELL: u64 = 2;
const MIN_CELLS: u64 = 8;
/// 一个视频最多这么多格：4K HEVC 每格约 0.25 秒 CPU，48 格十来秒。
const MAX_CELLS: u64 = 48;
/// 短于这个的视频拖起来本来就快、格子都落在同一个关键帧上，不做（只显示时间）。
const MIN_DURATION: Duration = Duration::from_secs(4);
/// 缩略图长边（逻辑像素）。
pub(crate) const CELL_LONG_EDGE: f32 = 160.0;

/// 一个视频分几格、总长多少。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StoryboardSheet {
    count: u32,
    duration: Duration,
}

impl StoryboardSheet {
    pub(crate) fn for_duration(duration: Duration) -> Option<Self> {
        (duration >= MIN_DURATION).then(|| Self {
            count: (duration.as_secs() / SECONDS_PER_CELL).clamp(MIN_CELLS, MAX_CELLS) as u32,
            duration,
        })
    }

    /// 第 `index` 格取哪一刻：格子中间。
    pub(crate) fn cell_time(self, index: u32) -> Duration {
        self.duration
            .mul_f64(f64::from(2 * index + 1) / f64::from(2 * self.count))
    }

    /// `position` 落在哪一格。
    pub(crate) fn cell_at(self, position: Duration) -> u32 {
        let share = position.min(self.duration).as_secs_f64() / self.duration.as_secs_f64();
        ((share * f64::from(self.count)) as u32).min(self.count - 1)
    }

    /// 做的顺序：中间那格，再两半各自的中间……做了一部分时已经大致盖住整条。
    fn subdivision_order(self) -> Vec<u32> {
        let mut order = Vec::with_capacity(self.count as usize);
        let mut ranges = std::collections::VecDeque::from([(0, self.count)]);
        while let Some((low, high)) = ranges.pop_front() {
            if low >= high {
                continue;
            }
            let middle = low + (high - low) / 2;
            order.push(middle);
            ranges.push_back((low, middle));
            ranges.push_back((middle + 1, high));
        }
        order
    }
}

/// 缩略图画多大（逻辑像素）：长边 `CELL_LONG_EDGE`，比例跟画面一样（小视频也放到这么大）。
pub(crate) fn storyboard_cell_size(plan: &FramePlan) -> Size {
    let (width, height) = (plan.width as f32, plan.height as f32);
    let scale = CELL_LONG_EDGE / width.max(height);
    Size::new(width * scale, height * scale)
}

/// 做好的缩略图：视图拿去画，克隆只是加引用计数。
#[derive(Debug, Clone)]
pub(crate) struct StoryboardPictures {
    sheet: StoryboardSheet,
    /// 画出来多大（逻辑像素），比例跟画面一样。
    pub(crate) cell_size: Size,
    cells: Arc<Vec<Option<image::Handle>>>,
}

impl StoryboardPictures {
    /// `position` 那一刻用哪张：那一格做好了就用它，没有就用离得最近的做好的那格。
    pub(crate) fn picture_at(&self, position: Duration) -> Option<&image::Handle> {
        let wanted = self.sheet.cell_at(position) as usize;
        let nearest = (0..self.cells.len())
            .filter(|index| self.cells[*index].is_some())
            .min_by_key(|index| index.abs_diff(wanted))?;
        self.cells[nearest].as_ref()
    }
}

/// 一个视频的缩略图和在后台做它的任务。
#[derive(Debug, Clone)]
pub struct VideoStoryboard {
    pictures: StoryboardPictures,
    /// 换文件、预览结束时随播放状态丢掉，后台任务跟着停（正在跑的 ffmpeg 被杀掉）。
    _work: tondo_ui::task::AbortOnDrop,
}

impl VideoStoryboard {
    pub(crate) fn new(
        sheet: StoryboardSheet,
        cell_size: Size,
        work: tondo_ui::task::AbortOnDrop,
    ) -> Self {
        Self {
            pictures: StoryboardPictures {
                sheet,
                cell_size,
                cells: Arc::new(vec![None; sheet.count as usize]),
            },
            _work: work,
        }
    }

    pub(crate) fn pictures(&self) -> &StoryboardPictures {
        &self.pictures
    }

    pub(crate) fn accept_cell(&mut self, index: u32, picture: image::Handle) {
        if let Some(cell) = Arc::make_mut(&mut self.pictures.cells).get_mut(index as usize) {
            *cell = Some(picture);
        }
    }
}

/// 按先中间后细分的顺序一格一格地解（同时只起一个 ffmpeg），解好一格送一格；
/// 某一格解不出来就空着。`plan` 是缩略图大小的出帧方式（见 `FramePlan::thumbnail`）。
pub(crate) fn storyboard_cells(
    path: PathBuf,
    plan: Arc<FramePlan>,
    sheet: StoryboardSheet,
) -> impl Stream<Item = (u32, image::Handle)> {
    stream::iter(sheet.subdivision_order()).filter_map(move |index| {
        let path = path.clone();
        let plan = Arc::clone(&plan);
        async move {
            let picture =
                load_video_still(path, plan, sheet.cell_time(index), SeekPrecision::Keyframe)
                    .await
                    .ok()?;
            Some((index, picture.rgba_image()))
        }
    })
}

#[cfg(test)]
#[path = "storyboard_tests.rs"]
mod tests;
