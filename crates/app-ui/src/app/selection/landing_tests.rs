use super::*;
use crate::model::TransferSources;

fn own(paths: Vec<PathBuf>) -> TransferSources {
    TransferSources {
        paths: paths.into(),
        access: FileAccess::Own,
    }
}

async fn planned(directory: &Path, operation: PendingOperation) -> PlannedLanding {
    plan_landing(LandingFolder::own(directory.to_path_buf()), operation, None).await
}

fn landed(planned: PlannedLanding) -> Vec<(PathBuf, PathBuf, TransferConflictStrategy)> {
    let transfers = planned.transfers.into_iter();
    transfers
        .flat_map(|checked| checked.transfers)
        .map(|transfer| {
            let QueuedTransfer {
                source,
                target,
                conflict_strategy,
            } = transfer;
            (source, target, conflict_strategy)
        })
        .collect()
}

/// 一个文件夹：压缩包 `docs.zip`（只要是真有的文件，里面的按路径认）、`notes.txt`、空文件夹 `landing`。
struct Workspace(tempfile::TempDir);

impl Workspace {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("docs.zip"), b"payload").unwrap();
        std::fs::write(folder.path().join("notes.txt"), b"data").unwrap();
        std::fs::create_dir(folder.path().join("landing")).unwrap();
        Self(folder)
    }

    fn at(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }
}

/// 移进自己、移进自己里面、已经在那里的都是白挪；同一批里别的照常移动。
#[tokio::test]
async fn what_would_not_move_is_left_out_and_the_rest_moves() {
    let folder = Workspace::new();
    let landing = folder.at("landing");
    std::fs::write(landing.join("there.txt"), b"").unwrap();
    let sources = vec![
        landing.clone(),
        landing.join("there.txt"),
        folder.0.path().to_path_buf(),
        folder.at("notes.txt"),
    ];

    let moved = planned(&landing, PendingOperation::Move(own(sources))).await;
    let stays = planned(&landing, PendingOperation::Move(own(vec![landing.clone()]))).await;

    assert_eq!(
        landed(moved),
        [(
            folder.at("notes.txt"),
            landing.join("notes.txt"),
            TransferConflictStrategy::Fail
        )]
    );
    assert!(stays.unasked.is_none() && stays.transfers.is_none());
}

/// 几个文件夹里的同名文件一起复制过来：后来的目标不变，由引擎续编号。
#[tokio::test]
async fn later_sources_with_the_same_name_keep_their_target_and_let_the_engine_number_them() {
    let folder = Workspace::new();
    let landing = folder.at("landing");
    let sources = ["a", "b"].map(|parent| {
        let parent = folder.at(parent);
        std::fs::create_dir(&parent).unwrap();
        std::fs::write(parent.join("report.pdf"), b"").unwrap();
        parent.join("report.pdf")
    });

    let copied = planned(&landing, PendingOperation::Copy(own(sources.to_vec()))).await;

    let target = landing.join("report.pdf");
    let [first, second] = sources;
    assert_eq!(
        landed(copied),
        [
            (first, target.clone(), TransferConflictStrategy::Fail),
            (second, target, TransferConflictStrategy::KeepBoth),
        ]
    );
}

/// 复制到原来就在的那个文件夹：再来一份副本。首选的副本名占用了也不改，由引擎续编号；带点的文件夹不当有扩展名。
#[tokio::test]
async fn copies_landing_where_they_already_are_become_duplicates() {
    let folder = Workspace::new();
    std::fs::write(folder.at("notes copy.txt"), b"older copy").unwrap();
    std::fs::create_dir(folder.at("v1.2")).unwrap();
    let sources = vec![folder.at("notes.txt"), folder.at("v1.2")];

    let copied = planned(folder.0.path(), PendingOperation::Copy(own(sources))).await;

    assert_eq!(
        landed(copied),
        [
            (
                folder.at("notes.txt"),
                folder.at("notes copy.txt"),
                TransferConflictStrategy::KeepBoth
            ),
            (
                folder.at("v1.2"),
                folder.at("v1.2 copy"),
                TransferConflictStrategy::KeepBoth
            ),
        ]
    );
}

/// 包里的复制、移动都是提取出来，一起的真文件照常落；压缩包本身是真文件。
#[tokio::test]
async fn archive_members_are_extracted_beside_the_real_files() {
    let folder = Workspace::new();
    let landing = folder.at("landing");
    let member = folder.at("docs.zip").join("photos/1.txt");
    let sources = vec![
        member.clone(),
        folder.at("docs.zip"),
        folder.at("notes.txt"),
    ];

    for operation in [PendingOperation::Copy, PendingOperation::Move] {
        let landing_plan = planned(&landing, operation(own(sources.clone()))).await;

        assert_eq!(
            landing_plan.unasked,
            Some(QueuedFileOperation::ExtractArchiveMembers {
                sources: vec![member.clone()],
                destination: landing.clone(),
                password: None,
            })
        );
        let landed = landed(landing_plan);
        let names: Vec<_> = landed.iter().map(|(source, ..)| source.clone()).collect();
        assert_eq!(names, [folder.at("docs.zip"), folder.at("notes.txt")]);
    }
}

/// 链接指向源的绝对路径；有包里的时一个都不建。
#[tokio::test]
async fn links_point_at_their_sources_and_are_not_made_for_archive_members() {
    let folder = Workspace::new();
    let landing = folder.at("landing");
    let real = folder.at("notes.txt");
    let member = folder.at("docs.zip").join("report.pdf");

    let linked = planned(&landing, PendingOperation::Link(own(vec![real.clone()]))).await;
    let mixed = planned(
        &landing,
        PendingOperation::Link(own(vec![real.clone(), member])),
    )
    .await;

    assert_eq!(
        linked.unasked,
        Some(QueuedFileOperation::CreateSymbolicLinks {
            links: vec![SymbolicLinkCreation {
                link_path: landing.join("notes link.txt"),
                name_kind: EntryNameKind::File,
                target_path: real,
            }]
        })
    );
    assert!(mixed.unasked.is_none() && mixed.transfers.is_none());
}

/// 压缩包里只读：放在包里面、包的最外层都不落。
#[test]
fn nothing_lands_inside_an_archive() {
    let (browser, _) = FileBrowser::new(crate::config::default_user_config());
    let folder = Workspace::new();
    let archive = folder.at("docs.zip");

    for inside in [archive.join("photos"), archive] {
        let operation = PendingOperation::Move(own(vec![folder.at("notes.txt")]));
        let landing = browser.land_operation_in(LandingFolder::own(inside), operation);
        assert!(landing.is_none());
    }
}
