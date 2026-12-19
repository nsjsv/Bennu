//! 缩略图画进 Tondo 的格子：会话说哪张做好了（文件在缩略图缓存里），第一次要画时在后台解成像素，解好交回
//! 界面线程重画。像素的缓存和预算在 `bennu_tondo::Thumbnails`（主窗口同一套）。

use bennu_tondo::thumbnails::{decode, Lookup};
use iced::advanced::image::Handle;

use super::PortalShell;

impl PortalShell {
    /// 做好了的这张缩略图；还没解好时先没有。
    pub(super) fn thumbnail(&self, handle: &Handle) -> Option<tondo::Image> {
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
