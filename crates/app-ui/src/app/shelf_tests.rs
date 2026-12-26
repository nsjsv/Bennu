//! 书架：从几个文件夹里攒起来，到别处一次拿走；放上来、拿下去都不动文件。

use std::path::{Path, PathBuf};

use thumbnails::{CachedThumbnail, ThumbnailRequest};
use tondo::{DragOrigin, Transfer};

use super::*;
use crate::app::selection::listed_file;
use crate::app::task_driving_tests::drive;
use crate::model::{BrowserPaneId, FileDropTarget, NavigationMode};
use crate::thumbnail_cache::{
    ThumbnailLoadOutcome, ThumbnailLoadPolicy, ThumbnailLoadResult, ThumbnailPriority,
    ThumbnailPurpose, ThumbnailWork, LIST_THUMBNAIL_EDGE,
};

/// 两个文件夹里各一个文件，还有一个空文件夹 `here`。
struct Folders {
    _kept: tempfile::TempDir,
    root: PathBuf,
}

impl Folders {
    fn new() -> Self {
        let kept = tempfile::tempdir().expect("临时目录");
        let root = kept.path().canonicalize().expect("临时目录的真实路径");
        for folder in ["one", "two", "here"] {
            std::fs::create_dir(root.join(folder)).expect("建文件夹");
        }
        std::fs::write(root.join("one/a.txt"), "a").expect("写文件");
        std::fs::write(root.join("two/b.txt"), "b").expect("写文件");
        Self { _kept: kept, root }
    }

    fn at(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }
}

fn browser() -> FileBrowser {
    FileBrowser::new(crate::config::default_user_config()).0
}

async fn go(browser: &mut FileBrowser, folder: PathBuf) {
    let opened = browser.navigate_to(folder, NavigationMode::RecordHistory);
    drive(browser, opened).await;
}

/// 从现在的文件夹里拖 `path` 放到书架上。
async fn drag_onto_shelf(browser: &mut FileBrowser, path: PathBuf) {
    let dragged = browser.drag_from_pane(BrowserPaneId::PRIMARY, listed_file(&path));
    assert!(browser.shelf_takes(DragOrigin::ThisApp).files);
    let dropped = Message::Dropped(FileDropTarget::Shelf, Ok(dragged), DragOrigin::ThisApp);
    let dropped = browser.update(dropped);
    drive(browser, dropped).await;
}

fn shelved(browser: &FileBrowser) -> Vec<&Path> {
    let items = browser.shelf.items().iter();
    items.map(DirectoryEntry::path).collect()
}

/// 书架上放着两个文件夹里的 a、b，看着 `here`。
async fn gathered(folders: &Folders) -> FileBrowser {
    let mut browser = browser();
    for (folder, file) in [
        ("one", "one/a.txt"),
        ("two", "two/b.txt"),
        ("two", "two/b.txt"),
    ] {
        go(&mut browser, folders.at(folder)).await;
        drag_onto_shelf(&mut browser, folders.at(file)).await;
    }
    assert_eq!(
        shelved(&browser),
        [folders.at("one/a.txt"), folders.at("two/b.txt")],
        "放过的不再放一份"
    );
    assert!(folders.at("one/a.txt").exists() && folders.at("two/b.txt").exists());
    go(&mut browser, folders.at("here")).await;
    browser
}

#[tokio::test]
async fn files_gathered_from_two_folders_are_copied_here_and_stay_on_the_shelf_until_moved() {
    let folders = Folders::new();
    let mut browser = gathered(&folders).await;

    let copied = browser.update(Message::Shelf(ShelfMessage::CopyHerePressed));
    drive(&mut browser, copied).await;
    assert!(folders.at("here/a.txt").exists() && folders.at("here/b.txt").exists());
    assert_eq!(shelved(&browser).len(), 2, "复制的还留着");

    std::fs::create_dir(folders.at("there")).expect("建文件夹");
    go(&mut browser, folders.at("there")).await;
    let moved = browser.update(Message::Shelf(ShelfMessage::MoveHerePressed));
    drive(&mut browser, moved).await;
    assert!(folders.at("there/a.txt").exists() && folders.at("there/b.txt").exists());
    assert!(!folders.at("one/a.txt").exists() && !folders.at("two/b.txt").exists());
    assert!(shelved(&browser).is_empty(), "挪走的不在书架上了");
}

/// 整摞拖到文件夹里和从别处拖来一样是移动；其中一个原来就在那里，别的照样挪过去，它还在书架上。
#[tokio::test]
async fn the_whole_pile_dragged_into_a_folder_moves_what_is_not_there_yet() {
    let folders = Folders::new();
    let mut browser = gathered(&folders).await;
    let one = folders.at("one");

    let dragged = browser.drag_shelf();
    assert!(
        !browser.shelf_takes(DragOrigin::ThisApp).files,
        "不用再放回来"
    );
    assert!(browser.own_drag_fits_into(&one));
    let target = FileDropTarget::Directory(one);
    let dropped = browser.update(Message::Dropped(target, Ok(dragged), DragOrigin::ThisApp));
    drive(&mut browser, dropped).await;

    assert!(folders.at("one/a.txt").exists() && folders.at("one/b.txt").exists());
    assert!(!folders.at("two/b.txt").exists());
    assert_eq!(shelved(&browser), [folders.at("one/a.txt")]);
}

#[tokio::test]
async fn the_shelf_follows_renames_and_forgets_what_was_deleted() {
    let folders = Folders::new();
    let mut browser = gathered(&folders).await;

    for (from, to) in [("one/a.txt", "one/c.txt"), ("two", "three")] {
        let (path, to) = (folders.at(from), folders.at(to));
        let new_name = to.file_name().expect("有名字").to_owned();
        let renamed =
            browser.enqueue_file_operation(file_operations::QueuedFileOperation::Rename {
                path,
                new_name,
            });
        drive(&mut browser, renamed).await;
    }
    assert_eq!(
        shelved(&browser),
        [folders.at("one/c.txt"), folders.at("three/b.txt")]
    );

    let deleted =
        browser.enqueue_file_operation(file_operations::QueuedFileOperation::DeletePermanently {
            paths: vec![folders.at("three")],
        });
    drive(&mut browser, deleted).await;
    assert_eq!(shelved(&browser), [folders.at("one/c.txt")]);
}

#[tokio::test]
async fn a_file_that_is_no_longer_there_is_reported_and_the_rest_go_on_the_shelf() {
    let folders = Folders::new();
    let mut browser = browser();
    let paths = [folders.at("one/gone.txt"), folders.at("one/a.txt")];
    let uris = desktop_linux::file_uris(&paths);
    let dropped = browser.update(Message::Dropped(
        FileDropTarget::Shelf,
        Ok(Transfer::Files(uris.into())),
        DragOrigin::OtherApp,
    ));
    drive(&mut browser, dropped).await;
    assert_eq!(shelved(&browser), [folders.at("one/a.txt")]);
    let (error, _) = browser.current_error_notification().expect("说哪个没放上");
    assert!(error.contains("gone.txt"), "{error}");
}

/// 压缩包里的离开包就读不了：不收。
/// 书架上看得见的图片自己去要缩略图、做好了收得下：放上来的那个文件夹早就不看了，列表那边不会替它要。改了名接着要。
#[test]
fn a_picture_on_the_shelf_gets_its_thumbnail_whichever_folder_is_shown() {
    let folders = Folders::new();
    let photo = folders.at("one/photo.png");
    std::fs::write(&photo, "").expect("写文件");
    let mut browser = browser();
    drop(browser.update(Message::Shelf(inspect(vec![photo.clone()]))));
    let wanted = |browser: &FileBrowser| {
        let photo = &browser.shelf.items()[0];
        ThumbnailRequest::for_entry(photo, LIST_THUMBNAIL_EDGE).expect("图片有缩略图")
    };
    let request = wanted(&browser);
    assert!(browser.thumbnail_cache.is_in_flight(&request.key()));

    drop(
        browser.update(Message::ThumbnailLoaded(ThumbnailLoadOutcome {
            result: ThumbnailLoadResult::Ready(CachedThumbnail {
                key: request.key(),
                source: photo.clone(),
                output: folders.at("cache.png"),
                width: 40,
                height: 30,
                cache_hit: false,
                source_version: request.metadata,
            }),
            work: ThumbnailWork {
                request: request.clone(),
                purpose: ThumbnailPurpose::List,
                priority: ThumbnailPriority::Visible,
                load_policy: ThumbnailLoadPolicy::LoadOrGenerate,
                scope: None,
            },
        })),
    );
    let ready = browser.thumbnail_cache.ready_for_request(&request);
    assert!(ready.is_some());

    let renamed = folders.at("one/renamed.png");
    browser.shelf.items[0].relocate(renamed);
    drop(browser.update(Message::Shelf(ShelfMessage::Pressed)));
    let request = wanted(&browser);
    assert!(browser.thumbnail_cache.is_in_flight(&request.key()));
}

#[test]
fn files_other_programs_cannot_open_do_not_go_on_the_shelf() {
    let folder = tempfile::tempdir().expect("临时目录");
    let archive = folder.path().join("docs.zip");
    std::fs::write(&archive, b"payload").expect("写压缩包");
    let mut browser = browser();
    let member = archive.join("photos/1.txt");
    browser.drag_from_pane(BrowserPaneId::PRIMARY, listed_file(&member));
    assert!(!browser.shelf_takes(DragOrigin::ThisApp).files);
    browser.drag_from_pane(BrowserPaneId::PRIMARY, listed_file(&archive));
    assert!(
        browser.shelf_takes(DragOrigin::ThisApp).files,
        "压缩包自己收"
    );
}
