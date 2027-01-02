//! 文件夹里的头几张照片：大图里的文件夹把它们露出来，不打开就看得出里面是什么。

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use file_core::{compare_names, media_by_name, HiddenNames};

use crate::{is_supported_thumbnail_media, ThumbnailSourceMetadata};

/// 最多看这么多个名字：几十万张图的文件夹也不整个读完。
const MOST_NAMES: usize = 2000;

/// 阻塞。`folder` 里按名字排在最前面的 `most` 张照片，和看到时的大小、修改时间；隐藏的、坏了的链接不算，一层一层往里的不找。
/// 读不了的文件夹（没有权限）就是看不到里面，和没有照片一样。
pub fn photos_inside(folder: &Path, most: usize) -> Vec<(PathBuf, ThumbnailSourceMetadata)> {
    let Ok(listing) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let hidden_names = HiddenNames::of(folder);
    let mut photos: Vec<OsString> = listing
        .take(MOST_NAMES)
        .filter_map(|entry| Some(entry.ok()?.file_name()))
        .filter(|name| !hidden_names.includes(name))
        .filter(|name| {
            let media = media_by_name(Path::new(name));
            media.image_kind().is_some() && is_supported_thumbnail_media(media)
        })
        .collect();
    photos.sort_by(|one, other| compare_names(one, other));
    let looked_at = photos.into_iter().filter_map(|name| {
        let path = folder.join(name);
        let metadata = std::fs::metadata(&path)
            .ok()
            .filter(|found| found.is_file())?;
        let version = ThumbnailSourceMetadata {
            len: metadata.len(),
            modified: metadata.modified().ok(),
        };
        Some((path, version))
    });
    looked_at.take(most).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_photos_by_name_are_taken_and_nothing_else() {
        let folder = tempfile::tempdir().expect("临时目录");
        let names = [
            "10.jpg", "2.png", "1.txt", ".0.jpg", "0.jpg", "3.webp", "b.jpg",
        ];
        for name in names {
            std::fs::write(folder.path().join(name), "x").expect("写文件");
        }
        std::fs::write(folder.path().join(".hidden"), "0.jpg").expect("写清单");
        std::fs::create_dir(folder.path().join("0.png")).expect("名字像照片的文件夹");
        std::os::unix::fs::symlink("/nowhere", folder.path().join("1.jpg")).expect("坏链接");
        let found = photos_inside(folder.path(), 3);
        let found: Vec<_> = found
            .iter()
            .map(|(path, _)| path.file_name().unwrap())
            .collect();
        assert_eq!(found, ["2.png", "3.webp", "10.jpg"]);
        assert!(photos_inside(&folder.path().join("gone"), 3).is_empty());
    }
}
