//! 缩略图画进 Tondo 的格子：状态机说哪张做好了（文件在缩略图缓存里），第一次要画时在后台解成像素，解好交回
//! 界面线程。像素的缓存和预算在 `bennu_tondo::thumbnails`（文件选择窗口同一套）。

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;

use bennu_tondo::thumbnails::{decode, Lookup};
use bennu_ui_types::image::Handle;
use file_core::DirectoryEntry;
use thumbnails::ThumbnailRequest;
use tondo_ui::Photo;

use super::MainShell;

/// 认这一张照片的键。
fn keyed(photo: &Path) -> tondo_ui::Key {
    let mut hasher = DefaultHasher::new();
    photo.hash(&mut hasher);
    hasher.finish()
}

impl MainShell {
    /// 条目这会儿画哪张缩略图，按 `edge` 那一档要。
    pub(super) fn entry_thumbnail(
        &self,
        entry: &DirectoryEntry,
        edge: u32,
    ) -> Option<tondo::Image> {
        self.thumbnail(&ThumbnailRequest::for_entry(entry, edge)?)
    }

    /// 要的那一档解好了就是它。换了看法、换了大小要的是另一档，还没做好、没解好时先画手上解好的里最大的一张，不变回类型图标
    /// 再变回来。
    fn thumbnail(&self, request: &ThumbnailRequest) -> Option<tondo::Image> {
        let cache = &self.browser.thumbnail_cache;
        let wanted = cache
            .ready_for_request(request)
            .and_then(|ready| self.picture(&ready.handle));
        wanted.or_else(|| {
            let mut thumbnails = self.thumbnails.borrow_mut();
            cache
                .ready_sizes_for_request(request)
                .filter_map(|ready| thumbnails.at_hand(&ready.handle))
                .max_by_key(|picture| picture.width().max(picture.height()))
        })
    }

    /// 文件夹 `folder` 露出来的照片，还在解的没有图；做不出来的（坏了的图）不算。
    pub(super) fn folder_photos(&self, folder: &Path, edge: u32) -> Vec<Photo> {
        let requests = self.browser.folder_photos.requests(folder, edge);
        let photo = |request: &ThumbnailRequest| {
            let image = self.thumbnail(request);
            let broken = image.is_none() && self.browser.thumbnail_cache.has_failed(request);
            (!broken).then(|| (keyed(&request.source), image))
        };
        requests.iter().filter_map(photo).collect()
    }

    /// 缩略图缓存里的一张图（做好了的缩略图、工具栏按钮换上的图片）：第一次要画时在后台解，解好以前先没有。
    pub(super) fn picture(&self, handle: &Handle) -> Option<tondo::Image> {
        let lookup = self.thumbnails.borrow_mut().lookup(handle);
        match lookup {
            Lookup::Ready(image) => Some(image),
            Lookup::NotYet => None,
            Lookup::Decode { id, path } => {
                let handle = self.handle.clone().expect("画界面时框架已经开始跑了");
                self.executor.spawn_blocking(move || {
                    let image = decode(&path);
                    handle.update(move |shell| shell.thumbnails.get_mut().decoded(id, image));
                });
                None
            }
        }
    }
}
