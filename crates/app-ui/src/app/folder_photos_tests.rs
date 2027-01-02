//! 大图里的文件夹露出里面的照片：只看停住的那一屏，看过的不再看，里面变了再看一遍。

use super::*;
use crate::model::LocationKey;

const FOLDER: &str = "/w/a";

fn scope() -> ThumbnailScope {
    ThumbnailScope::PaneLocation {
        pane_id: 1,
        location: LocationKey::Directory("/w".into()),
    }
}

impl FolderPhotos {
    /// 这一屏停住了，看得见 [`FOLDER`]：要不要去看。
    fn goes_to_look(&mut self) -> bool {
        self.want(scope(), [Path::new(FOLDER)].into_iter());
        !self.take_resting(|_| false).is_empty()
    }

    fn sees(&mut self, photo: &str) {
        let photo = Path::new(FOLDER).join(photo);
        let version = ThumbnailSourceMetadata {
            len: 1,
            modified: None,
        };
        self.look_done(FOLDER.into(), vec![(photo, version)]);
    }

    fn shown(&self) -> Vec<ThumbnailRequest> {
        self.requests(Path::new(FOLDER), 96)
    }
}

#[test]
fn a_folder_is_looked_into_once_until_it_changes() {
    let mut photos = FolderPhotos::default();
    assert!(photos.goes_to_look());
    assert!(!photos.goes_to_look(), "正看着");
    photos.sees("1.png");
    assert!(!photos.goes_to_look(), "看过了");

    photos.note_changed(Path::new(FOLDER));
    assert!(photos.goes_to_look());
    assert_eq!(photos.shown().len(), 1, "新的看到以前还露着原来的");
    photos.note_changed(Path::new(FOLDER));
    photos.sees("2.png");
    assert!(photos.goes_to_look(), "看的时候又变了");
}

#[test]
fn folders_flying_past_are_not_looked_into() {
    let mut photos = FolderPhotos::default();
    photos.want(scope(), [Path::new("/w/past")].into_iter());
    assert!(photos.take_resting(|_| true).is_empty());
    photos.want(scope(), [Path::new(FOLDER)].into_iter());
    assert_eq!(photos.take_resting(|_| false), [Path::new(FOLDER)]);
}

#[test]
fn a_thumbnail_counts_only_while_its_folder_still_shows_that_photo() {
    let mut photos = FolderPhotos::default();
    photos.sees("1.png");
    let [request] = &photos.shown()[..] else {
        panic!("有一张");
    };
    assert_eq!(request.shown_for(), Path::new(FOLDER));
    assert!(photos.still_shows(request));
    photos.sees("2.png");
    assert!(!photos.still_shows(request));
    photos.retain_inside(&[PathBuf::from("/elsewhere")]);
    assert!(photos.shown().is_empty());
}
