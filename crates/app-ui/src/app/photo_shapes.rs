//! 照片墙上各项的长宽比。照片先在解码沙箱里读文件头，看得见的先读，再是接着往下滚马上要看到的：滚过去时多半已经知道了，不会
//! 排好了又一张张挤来挤去。知道的记在条目身上（[`DirectoryEntry::photo_shape`]），这里只管读谁、什么时候墙要重排。

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;

use file_core::{DirectoryEntry, FileKind, ImageKind, MediaByName};
use futures::StreamExt;
use sandboxed_decoding::DecoderPool;

use super::FileBrowser;
use crate::model::{BrowserPaneId, BrowserViewMode, Message};
use crate::task::Task;
use crate::thumbnail_cache::ThumbnailLoadPolicy;

/// 看得见的后面、前面各先读多远：滚一会儿都不会追上。
const AHEAD: usize = 2000;
const BEHIND: usize = 500;
/// 还没报看得见哪几项时先当一屏有这么多。
const SCREENFUL: usize = 40;
/// 看不见的一批读几个、同时读几个：一批读完墙才重排一次；读头是小活，不占满解码进程，缩略图照样做。
const AT_A_TIME: usize = 200;
const AT_ONCE: usize = 4;

/// 还没读到的照片先当多数相机拍的那种；视频当宽屏；图标和名字放在方的里。
const PHOTO: f32 = 4.0 / 3.0;
const VIDEO: f32 = 16.0 / 9.0;
const CARD: f32 = 1.0;

/// 照片墙一行 `row` 高（逻辑像素）时，要多大的缩略图：多数照片是 3:2 的，按长边算。
pub(crate) fn wall_photo_edge(row: f32) -> u32 {
    (row * 1.5).round() as u32
}

/// 照片墙上没有图可铺的（文件夹、别的文件）画多大的图标。
pub(crate) fn wall_icon_side(row: f32) -> f32 {
    (row * 0.42).round()
}

/// 要看的一项，能不能读它的内容（远处的、以管理员身份看着的不读）。
type Unseen = (DirectoryEntry, ThumbnailLoadPolicy);

/// 一面墙照哪一份行流排的。
struct Wall {
    items: u64,
    shapes: Rc<[f32]>,
}

#[derive(Default)]
pub(crate) struct PhotoShapes {
    /// 各窗格的墙上离看得见的最近的还没看过的，读完一批再挑。
    unseen: HashMap<BrowserPaneId, Vec<Unseen>>,
    reading: bool,
    /// 各窗格的墙上次排的：没变就是同一份，界面库靠它认出不用重排。
    walls: RefCell<HashMap<BrowserPaneId, Wall>>,
}

impl FileBrowser {
    /// 窗格 `pane_id` 的照片墙各项的长宽比，按先后。列表变了才整份看一遍，又知道了几张的只改那几张
    /// （[`Self::reshape_walls`]）。
    pub(crate) fn wall_shapes(&self, pane_id: BrowserPaneId) -> Rc<[f32]> {
        let items = self.list_items(pane_id);
        let mut walls = self.photo_shapes.walls.borrow_mut();
        if let Some(wall) = walls.get(&pane_id) {
            if wall.items == items.fingerprint() {
                return Rc::clone(&wall.shapes);
            }
        }
        let pane = self.pane_view(pane_id).expect("画的窗格都是现在有的");
        let shapes: Rc<[f32]> = items.item_entries(pane).map(shown_shape).collect();
        let wall = Wall {
            items: items.fingerprint(),
            shapes: Rc::clone(&shapes),
        };
        walls.insert(pane_id, wall);
        shapes
    }

    /// `paths` 的长宽比刚知道（已经记在条目上了）：画着它们的墙跟着改。
    fn reshape_walls<'a>(&self, paths: impl Iterator<Item = &'a Path> + Clone) {
        for (pane_id, wall) in &mut *self.photo_shapes.walls.borrow_mut() {
            let items = self.list_items(*pane_id);
            // 列表也变了的，画的时候整份重看。
            let Some(pane) = self
                .pane_view(*pane_id)
                .filter(|_| wall.items == items.fingerprint())
            else {
                continue;
            };
            let learned = paths.clone().filter_map(|path| {
                let item = items.item_of_path(pane, path)?;
                let shape = shown_shape(items.entry_shown_at(pane, item));
                (wall.shapes[item] != shape).then_some((item, shape))
            });
            let learned: Vec<(usize, f32)> = learned.collect();
            if learned.is_empty() {
                continue;
            }
            let mut shapes = wall.shapes.to_vec();
            for (item, shape) in learned {
                shapes[item] = shape;
            }
            wall.shapes = shapes.into();
        }
    }

    /// 照片墙看得见的换了、列表变了：挑还没看过的，看得见的单独一批，不等别的；再从看得见的往外。正读着的那一批读完了会
    /// 再来挑。
    pub(super) fn want_photo_shapes(&mut self, pane_id: BrowserPaneId) {
        let pane = self.pane_view(pane_id).expect("排的窗格都是现在有的");
        if pane.view_mode != BrowserViewMode::PhotoWall || self.photo_shapes.reading {
            return;
        }
        // 报了以后条目可能少了，不在了的那几项没有条目。
        let shown: Range<usize> = match self.grid_items_shown(pane_id) {
            Some([first, .., last]) => first.start..last.end,
            Some([only]) => only.clone(),
            Some([]) | None => 0..SCREENFUL,
        };
        let items = self.list_items(pane_id);
        let unseen = |item| {
            let entry = items.entry_shown_at(pane, item)?;
            let policy = || self.thumbnail_load_policy_for_path(entry.path());
            (entry.photo_shape().is_none()).then(|| (entry.clone(), policy()))
        };
        let mut wanted: Vec<Unseen> = shown.clone().filter_map(unseen).collect();
        if wanted.is_empty() {
            let ahead = shown.end..shown.end + AHEAD;
            let behind = (shown.start.saturating_sub(BEHIND)..shown.start).rev();
            let near = ahead.chain(behind).filter_map(unseen);
            wanted = near.take(AT_A_TIME).collect();
        }
        self.photo_shapes.unseen.insert(pane_id, wanted);
    }

    /// 没有照片墙画着的窗格不再记着它的墙；挑好了的读起来。每次更新的出口问一次。
    pub(super) fn start_photo_shape_reads(&mut self) -> Task<Message> {
        let walls = self.pane_layout.visible_pane_ids();
        let walls = walls.into_iter().filter(|pane| {
            self.pane_view(*pane)
                .is_some_and(|pane| pane.view_mode == BrowserViewMode::PhotoWall)
        });
        let walls: Vec<BrowserPaneId> = walls.collect();
        let shapes = &mut self.photo_shapes;
        shapes
            .walls
            .get_mut()
            .retain(|pane, _| walls.contains(pane));
        if shapes.reading {
            return Task::none();
        }
        let unseen: Vec<Unseen> = shapes.unseen.drain().flat_map(|(_, unseen)| unseen).collect();
        if unseen.is_empty() {
            return Task::none();
        }
        shapes.reading = true;
        Task::future(async move {
            let read = futures::stream::iter(unseen).map(|(entry, policy)| async move {
                entry.learn_photo_shape(shape_of(&entry, policy).await);
                entry
            });
            Message::PhotoShapesRead(read.buffer_unordered(AT_ONCE).collect().await)
        })
    }

    pub(super) fn accept_photo_shapes(&mut self, read: &[DirectoryEntry]) {
        self.photo_shapes.reading = false;
        self.reshape_walls(read.iter().map(DirectoryEntry::path));
        for pane_id in self.pane_layout.visible_pane_ids() {
            self.want_photo_shapes(pane_id);
        }
    }

    /// `path` 的缩略图做好了，是这么宽、这么高：视频、内置解码器不认的图这时才知道长宽比。
    pub(super) fn learn_shape_of_thumbnail(&mut self, path: &Path, size: (u32, u32)) {
        let learned = (self.entry_for_path(path).zip(shape(size)))
            .is_some_and(|(entry, shape)| entry.learn_photo_shape(shape));
        if learned {
            self.reshape_walls(std::iter::once(path));
        }
    }
}

/// 墙上给这一项留多宽（高的几倍）；占位、状态行不是条目。没读到的先猜，只看不花时间的：几万项里挨个认类型太慢。
fn shown_shape(entry: Option<&DirectoryEntry>) -> f32 {
    let Some(entry) = entry else {
        return CARD;
    };
    let guess = match entry.followed_kind() {
        FileKind::File => PHOTO,
        FileKind::Directory | FileKind::Symlink | FileKind::Other => CARD,
    };
    entry.photo_shape().unwrap_or(guess)
}

/// 宽是高的几倍。解码进程报的大小，是零的不算。
fn shape((width, height): (u32, u32)) -> Option<f32> {
    (width > 0 && height > 0).then(|| width as f32 / height as f32)
}

async fn shape_of(entry: &DirectoryEntry, policy: ThumbnailLoadPolicy) -> f32 {
    if entry.followed_kind() != FileKind::File {
        return CARD;
    }
    let source = match entry.media_by_name() {
        MediaByName::Image(ImageKind::Raster(source)) => source,
        MediaByName::Image(ImageKind::Vector) => return PHOTO,
        MediaByName::Video | MediaByName::MaybeVideo => return VIDEO,
        MediaByName::Audio | MediaByName::Other => return CARD,
    };
    match policy {
        ThumbnailLoadPolicy::CacheOnly => return PHOTO,
        ThumbnailLoadPolicy::LoadOrGenerate => {}
    }
    let pool = DecoderPool::shared();
    match pool.builtin_dimensions(entry.path(), source).await {
        Ok(size) => size.and_then(shape).unwrap_or(PHOTO),
        Err(error) => {
            // 做缩略图时会再读它一次，读不了的那边画出来。
            tracing::debug!(
                target: "app_ui::thumbnail",
                source = ?entry.path(),
                %error,
                "a picture's size could not be read"
            );
            PHOTO
        }
    }
}

#[cfg(test)]
#[path = "photo_shapes_tests.rs"]
mod tests;
