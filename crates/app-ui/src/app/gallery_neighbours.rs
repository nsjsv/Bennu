//! 画廊里正看着的那张的前一张、后一张提前读好：一翻过去就是清楚的，不先糊一下。正看着的也记着，翻走以后它就是邻居，不用再读。
//! 手上最多三张屏幕那么大的图，走远了就放掉。

use std::path::{Path, PathBuf};

use bennu_preview::original_image_preview::{read_ahead, OriginalImagePreview};
use bennu_preview::picture::Picture;
use bennu_preview::preview_loading::{classify_preview_path, PreviewPathKind};
use file_core::{ArchivePathIdentity, DirectoryEntry, FileKind, ImageKind};
use tokio_util::sync::{CancellationToken, DropGuard};

use super::global_error::GlobalErrorSource;
use super::main_window_preview::{PreviewLoadSurface, PreviewSpot};
use super::FileBrowser;
use crate::model::{ImagePreviewContent, Message, PreviewContent, PreviewState};
use crate::task::Task;

#[derive(Debug, Default)]
pub(super) struct GalleryNeighbours {
    photos: Vec<Neighbour>,
    /// 读过几次：停掉的那次迟到的结果按它认出来。
    readings: u64,
}

#[derive(Debug)]
struct Neighbour {
    path: PathBuf,
    photo: Photo,
}

#[derive(Debug)]
enum Photo {
    /// 放掉就停。
    Reading {
        reading: u64,
        _stop: DropGuard,
    },
    /// 还在读就翻到它了：大图等着它，是预览的第几代。
    Awaited {
        reading: u64,
        generation: u64,
        _stop: DropGuard,
    },
    Read(OriginalImagePreview),
    /// 提前读不了（动图、太大、读不出来），读过又变了：翻到它时照常读，该报的错那时报。
    Left,
}

impl GalleryNeighbours {
    fn position(&self, path: &Path) -> Option<usize> {
        self.photos.iter().position(|photo| photo.path == path)
    }

    /// 文件变了：读过的不算数，翻到它时照常读。大图正等着的那次接着等，和照常读到一半时文件变了一样。
    pub(super) fn forget(&mut self, changed: impl Fn(&Path) -> bool) {
        for Neighbour { path, photo } in &mut self.photos {
            match photo {
                Photo::Reading { .. } | Photo::Read(_) if changed(path) => *photo = Photo::Left,
                Photo::Reading { .. } | Photo::Read(_) | Photo::Awaited { .. } | Photo::Left => {}
            }
        }
    }
}

impl FileBrowser {
    /// 翻到的 `path` 提前读过：读好了的马上就是它，还在读的等那一次。没有的照常读。
    pub(super) fn open_gallery_neighbour(&mut self, path: &Path) -> Option<Task<Message>> {
        if self.preview_engine.preview_load_surface != PreviewLoadSurface::MainWindow {
            return None;
        }
        let at = self.gallery_neighbours.position(path)?;
        let Neighbour { path, photo } = self.gallery_neighbours.photos.swap_remove(at);
        let shown = match photo {
            Photo::Left => return None,
            Photo::Read(photo) => {
                self.preview_engine.show_image_loading(path.clone());
                let generation = self.preview_engine.next_original_image_preview_generation();
                self.accept_original_image_preview(path, generation, Ok(photo))
            }
            Photo::Reading { reading, _stop } | Photo::Awaited { reading, _stop, .. } => {
                self.show_thumbnail_while_loading(&path);
                self.preview_engine.show_image_loading(path.clone());
                let generation = self.preview_engine.next_original_image_preview_generation();
                let photo = Photo::Awaited {
                    reading,
                    generation,
                    _stop,
                };
                let photos = &mut self.gallery_neighbours.photos;
                photos.push(Neighbour { path, photo });
                Task::none()
            }
        };
        self.retract_global_error(GlobalErrorSource::Preview);
        Some(Task::batch([shown, self.request_browser_session_save()]))
    }

    pub(super) fn accept_gallery_neighbour(
        &mut self,
        read: u64,
        outcome: Result<OriginalImagePreview, String>,
    ) -> Task<Message> {
        let photos = &mut self.gallery_neighbours.photos;
        let at = photos.iter().position(|neighbour| match neighbour.photo {
            Photo::Reading { reading, .. } | Photo::Awaited { reading, .. } => reading == read,
            Photo::Read(_) | Photo::Left => false,
        });
        // 走远了、停掉了的。
        let Some(at) = at else {
            return Task::none();
        };
        let Neighbour { path, photo } = photos.swap_remove(at);
        if let Photo::Awaited { generation, .. } = photo {
            return match outcome {
                Ok(photo) => self.accept_original_image_preview(path, generation, Ok(photo)),
                Err(_) if generation == self.preview_engine.original_image_preview_generation => {
                    self.open_preview_for_resolved_path(path, FileKind::File)
                }
                // 等的时候又换了别的。
                Err(_) => Task::none(),
            };
        }
        let photo = match outcome {
            Ok(photo) => Photo::Read(photo),
            Err(error) => {
                tracing::debug!(target: "app_ui::preview", ?path, %error, "photo not read ahead");
                Photo::Left
            }
        };
        photos.push(Neighbour { path, photo });
        Task::none()
    }

    /// 手上的跟着正看着的走，每次更新的出口问一次：走远了的放掉。正看着的还在读时别的都停下，解码一次只解一张，先紧着它；
    /// 读好了记着，翻走再翻回来不用重读，这时才去读前后的。
    pub(super) fn sync_gallery_neighbours(&mut self) -> Task<Message> {
        let within_reach = self.gallery_entries_within_reach();
        let near = |path: &Path| within_reach.iter().any(|entry| entry.path() == path);
        let loading = self.main_picture_is_loading();
        let generation = self.preview_engine.original_image_preview_generation;
        let neighbours = &mut self.gallery_neighbours;
        neighbours.photos.retain(|neighbour| match neighbour.photo {
            Photo::Awaited { generation: of, .. } => of == generation,
            Photo::Reading { .. } => !loading && near(&neighbour.path),
            Photo::Read(_) | Photo::Left => near(&neighbour.path),
        });
        if loading {
            return Task::none();
        }
        if let Some((path, photo)) = self.preview_engine.screen_sized_photo() {
            if near(&path) && neighbours.position(&path).is_none() {
                let photo = Photo::Read(photo);
                neighbours.photos.push(Neighbour { path, photo });
            }
        }
        let beside = within_reach.iter().skip(1);
        let unread =
            beside.filter(|entry| self.gallery_neighbours.position(entry.path()).is_none());
        let unread: Vec<_> = unread
            .filter(|entry| self.can_be_read_ahead(entry))
            .collect();
        Task::batch(
            unread
                .into_iter()
                .map(|entry| self.read_gallery_neighbour(entry)),
        )
    }

    fn main_picture_is_loading(&self) -> bool {
        match &self.preview_engine.preview {
            Some(PreviewState::Loading(_) | PreviewState::DownloadingRemoteFile(_)) => true,
            Some(PreviewState::Ready(PreviewContent::Image(image))) => {
                matches!(image, ImagePreviewContent::Thumbnail { .. })
            }
            Some(
                PreviewState::Ready(_) | PreviewState::ImageError { .. } | PreviewState::Error(_),
            )
            | None => false,
        }
    }

    /// 正看着的，再是后一项、前一项：多半往后翻，先读后一张。不在画廊里时没有。
    fn gallery_entries_within_reach(&self) -> Vec<DirectoryEntry> {
        if self.preview_spot() != Some(PreviewSpot::Gallery)
            || self.preview_session_held_by_window()
        {
            return Vec::new();
        }
        let pane_id = self.active_pane_id();
        let Some(item) = self.gallery_item(pane_id) else {
            return Vec::new();
        };
        let pane = self.pane_view(pane_id).expect("正用着的窗格现在有");
        let items = self.list_items(pane_id);
        let after = (item + 1 < items.item_count()).then_some(item + 1);
        [Some(item), after, item.checked_sub(1)]
            .into_iter()
            .flatten()
            .filter_map(|item| items.entry_shown_at(pane, item).cloned())
            .collect()
    }

    /// 本机上的照片。网络盘上的不读：没点过的东西不去下载。矢量图翻到时再画也快。
    fn can_be_read_ahead(&self, entry: &DirectoryEntry) -> bool {
        let path = entry.path();
        let rules = &self.user_config.preview_extension_rules;
        entry.followed_kind() == FileKind::File
            && classify_preview_path(path, rules) == Some(PreviewPathKind::Image)
            && entry.media_by_name().image_kind() != Some(ImageKind::Vector)
            && file_core::archive_path_identity(path) != ArchivePathIdentity::InsideArchive
            && !self.is_seen_as_administrator(path)
            && !self.path_is_remote_mount(path)
    }

    fn read_gallery_neighbour(&mut self, entry: &DirectoryEntry) -> Task<Message> {
        let path = entry.path().to_path_buf();
        let neighbours = &mut self.gallery_neighbours;
        neighbours.readings += 1;
        let reading = neighbours.readings;
        let cancellation = CancellationToken::new();
        let photo = Photo::Reading {
            reading,
            _stop: cancellation.clone().drop_guard(),
        };
        neighbours.photos.push(Neighbour {
            path: path.clone(),
            photo,
        });
        let small = self.thumbnail_cache.largest_ready_for_source(&path);
        let placeholder = small.map(|ready| Picture::Thumbnail(ready.handle.clone()));
        let thumbnail = self.preview_thumbnail_store(entry.clone());
        let limit = PreviewPathKind::Image.size_limit(self.user_config.preview_size_limits);
        let bound = self.preview_engine.image_decode_bound();
        let read = read_ahead(path, limit, bound, placeholder, cancellation, thumbnail);
        Task::perform(read, move |outcome| {
            Message::GalleryNeighbourRead(reading, outcome)
        })
    }
}

#[cfg(test)]
#[path = "gallery_neighbours_tests.rs"]
mod tests;
