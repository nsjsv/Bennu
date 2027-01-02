//! 图标够大时，文件夹露出里面的头几张照片（[`thumbnails::photos_inside`]）。看得见哪些文件夹由缩略图调度算，交到这里记下；
//! update 出口发出读取，停住了才读。看过的记到离开这里为止，里面的东西变了（和「里面有几项」一起作废）再看一遍。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use file_core::{DirectoryEntry, FileKind};
use thumbnails::{photos_inside, ThumbnailRequest, ThumbnailSourceMetadata};
use tondo_ui::MOST_PHOTOS;

use super::FileBrowser;
use crate::model::Message;
use crate::task::Task;
use crate::thumbnail_cache::{ThumbnailLoadPolicy, ThumbnailScope};
use bennu_theme::file_icons::FileIconStyle;

/// 一趟看几个文件夹：先看完的先露出来，不等一整屏。
const AT_A_TIME: usize = 16;

/// 图标再小（逻辑像素），露出来的就看不清是什么了。
const LEAST_ICON: f32 = 36.0;

/// 图标边长是 `icon_side` 时，露出来的照片要多大的缩略图；图标太小的不露。
pub(crate) fn folder_photo_edge(icon_side: f32) -> Option<u32> {
    (icon_side >= LEAST_ICON).then(|| (icon_side * 4.0 / 3.0).round() as u32)
}

/// 一张照片，和看到时的大小、修改时间。
pub(crate) type PhotoInside = (PathBuf, ThumbnailSourceMetadata);

/// 看过的一个文件夹。
#[derive(Debug)]
struct Inside {
    photos: Vec<PhotoInside>,
    /// 看过以后里面变了：新的看到以前照旧露着。
    changed: bool,
}

#[derive(Debug, Default)]
pub(crate) struct FolderPhotos {
    seen: HashMap<PathBuf, Inside>,
    /// 每个显示位置现在这一屏还没看过的。新的一屏替换旧的，一闪而过的不看。
    wanted: HashMap<ThumbnailScope, Vec<PathBuf>>,
    looking: HashSet<PathBuf>,
}

impl FolderPhotos {
    /// 这个位置现在显示着这些文件夹。
    fn want<'a>(&mut self, scope: ThumbnailScope, folders: impl Iterator<Item = &'a Path>) {
        let unseen: Vec<PathBuf> = folders
            .filter(|folder| {
                let seen = self.seen.get(*folder);
                seen.is_none_or(|inside| inside.changed) && !self.looking.contains(*folder)
            })
            .map(Path::to_path_buf)
            .collect();
        match unseen.is_empty() {
            true => self.wanted.remove(&scope),
            false => self.wanted.insert(scope, unseen),
        };
    }

    fn take_resting(&mut self, moving: impl Fn(&ThumbnailScope) -> bool) -> Vec<PathBuf> {
        let mut folders = Vec::new();
        self.wanted.retain(|scope, wanted| {
            if moving(scope) {
                return true;
            }
            let new = wanted.drain(..);
            folders.extend(new.filter(|folder| self.looking.insert(folder.clone())));
            false
        });
        folders
    }

    /// 看完了。看的时候里面又变了的，这一份先露着，还要再看。
    fn look_done(&mut self, folder: PathBuf, photos: Vec<PhotoInside>) {
        let changed = !self.looking.remove(&folder);
        self.seen.insert(folder, Inside { photos, changed });
    }

    /// `folder` 里的东西变了。
    pub(crate) fn note_changed(&mut self, folder: &Path) {
        self.looking.remove(folder);
        if let Some(inside) = self.seen.get_mut(folder) {
            inside.changed = true;
        }
    }

    /// `folder` 露出来的照片，最前面的在第一个；没看过、没有照片的是空的。
    pub(crate) fn requests(&self, folder: &Path, max_edge: u32) -> Vec<ThumbnailRequest> {
        let photos = self
            .seen
            .get(folder)
            .map_or(&[][..], |inside| &inside.photos);
        let request = |(photo, version): &PhotoInside| ThumbnailRequest {
            cover_of: Some(folder.to_path_buf()),
            ..ThumbnailRequest::new(photo, *version, max_edge)
        };
        photos.iter().map(request).collect()
    }

    /// 做好的这张还露在它的文件夹上。
    pub(super) fn still_shows(&self, request: &ThumbnailRequest) -> bool {
        let inside = (request.cover_of.as_ref()).and_then(|folder| self.seen.get(folder));
        let photo = (&request.source, &request.metadata);
        let same = |(path, version): &PhotoInside| (path, version) == photo;
        inside.is_some_and(|inside| inside.photos.iter().any(same))
    }

    /// 离开了的文件夹里的不再记着。
    pub(super) fn retain_inside(&mut self, roots: &[PathBuf]) {
        self.seen.retain(|folder, _| {
            let parent = folder.parent();
            roots.iter().any(|root| parent == Some(root))
        });
    }
}

impl FileBrowser {
    /// 看得见的 `shown` 里，文件夹要露出来的照片要哪些缩略图；没看过的文件夹记下要看。
    pub(super) fn want_folder_photos(
        &mut self,
        scope: &ThumbnailScope,
        shown: &[DirectoryEntry],
        max_edge: u32,
    ) -> Vec<ThumbnailRequest> {
        let folders: Vec<&DirectoryEntry> = shown
            .iter()
            .filter(|entry| self.folder_shows_photos(entry))
            .collect();
        let paths = folders.iter().map(|folder| folder.path());
        self.folder_photos.want(scope.clone(), paths);
        folders
            .iter()
            .flat_map(|folder| self.folder_photos.requests(folder.path(), max_edge))
            .collect()
    }

    /// 露不露照片：彩色的文件夹图标才有口；自己选了图标、封面的照用户选的画。远处的、以管理员身份看着的不去读。
    fn folder_shows_photos(&self, entry: &DirectoryEntry) -> bool {
        self.user_config.file_icon_style == FileIconStyle::Colored
            && entry.followed_kind() == FileKind::Directory
            && entry.folder_cover().is_none()
            && entry
                .folder_style()
                .is_none_or(|style| style.icon.is_none())
            && self.thumbnail_load_policy_for_path(entry.path())
                == ThumbnailLoadPolicy::LoadOrGenerate
    }

    pub(super) fn start_folder_photo_reads(&mut self) -> Task<Message> {
        let thumbnails = &self.thumbnail_cache;
        let folders = self
            .folder_photos
            .take_resting(|scope| thumbnails.is_moving(scope));
        let looks = folders.chunks(AT_A_TIME).map(|folders| {
            let folders = folders.to_vec();
            Task::future(async move {
                let look = |folder: PathBuf| (photos_inside(&folder, MOST_PHOTOS), folder);
                let look = move || folders.into_iter().map(look).collect();
                let seen = tokio::task::spawn_blocking(look).await;
                Message::FolderPhotosSeen(seen.expect("看文件夹里有什么的线程不会崩"))
            })
        });
        Task::batch(looks)
    }

    pub(super) fn accept_folder_photos(
        &mut self,
        seen: Vec<(Vec<PhotoInside>, PathBuf)>,
    ) -> Task<Message> {
        for (photos, folder) in seen {
            self.folder_photos.look_done(folder, photos);
        }
        self.schedule_thumbnail_refresh()
    }
}

#[cfg(test)]
#[path = "folder_photos_tests.rs"]
mod tests;
