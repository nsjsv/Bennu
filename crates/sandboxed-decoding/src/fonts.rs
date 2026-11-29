//! SVG 里的文字要字体时，worker 问主程序要。主程序只交它字体库里登记过的字体文件（只读 fd），
//! worker 自己一个文件都打不开。字体库由界面那边注入（这里不依赖界面库）。

use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::sync::Arc;

use rustix::fs::{Mode, OFlags};

use crate::protocol::FontQuery;

pub trait FontFiles: Send + Sync {
    /// 按 SVG 里写的字体要一个：字体文件和文件里第几套字形（.ttc）。
    fn matching(&self, query: &FontQuery) -> Option<(PathBuf, u32)>;
    /// 含这个字的一个字体（界面字体的回退链里找）。
    fn covering(&self, ch: char) -> Option<(PathBuf, u32)>;
}

pub(crate) fn answer_font_request(
    fonts: Option<&Arc<dyn FontFiles>>,
    lookup: impl FnOnce(&dyn FontFiles) -> Option<(PathBuf, u32)>,
) -> Option<(OwnedFd, u32)> {
    let (path, face_index) = lookup(fonts?.as_ref())?;
    let file = rustix::fs::open(
        &path,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOCTTY,
        Mode::empty(),
    )
    .map_err(|error| {
        tracing::debug!(target: "sandboxed_decoding", ?path, %error, "font file could not be opened");
    })
    .ok()?;
    Some((file, face_index))
}
