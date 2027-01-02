//! 焦点圈、悬停圈画在控件自己的框外面：控件贴着滚动区的边时会被裁掉一截。这里把主窗口的每个对话框、面板都摆出来
//! 查一遍（设置、LocalSend 那几个窗口在 `tondo_windows/outline_tests.rs`）。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use file_core::{ConversionEncoderAvailability, DirectoryEntry, EntryMetadata, FileKind};
use tondo::{Application, Canvas, Damage, FrameContext, Size};
use tondo_ui::{Runtime, MAIN_WINDOW};

use super::launcher_editor::tests::editing;
use super::preview_window::tests::shell;
use super::test_window::run;
use super::MainShell;
use crate::app::archive_creation::ArchiveCreationMessage;
use crate::app::checksum::ChecksumMessage;
use crate::app::launcher_editing::LauncherPage;
use crate::app::tags::{TagMessage, TagNamingTarget, TagSurface};
use crate::model::{
    AdvancedNewFolderMode, AdvancedNewFolderState, BatchRenameMessage, BatchRenameRuleKind,
    BrowserLocation, BrowserViewMode, ConvertDefaults, ConvertEdit, ConvertPage, ConvertSource,
    ConvertState, ConvertibleMediaKind, DirectoryCollectionPhase, Message, PresetEdit,
    PresetNaming,
};
use crate::network_connections::NetworkConnectionEditorState;
use crate::open_with::OpenWithState;

/// 高到什么都不用滚：滚到一半露出半截的不算。
const SIZE: Size = Size {
    width: 1400,
    height: 5000,
};

/// 看着一个文件夹，选中了里面的两个文件。
fn with_files_chosen() -> MainShell {
    let mut shell = shell();
    let paths = ["/files/a.txt", "/files/b.txt"].map(PathBuf::from);
    let tab = shell.browser.tab_mut();
    tab.location = BrowserLocation::Directory(PathBuf::from("/files"));
    let entry = |path: &PathBuf| {
        DirectoryEntry::new(
            path.clone(),
            FileKind::File,
            EntryMetadata::default(),
            false,
        )
    };
    tab.entries = paths.iter().map(entry).collect::<Vec<_>>().into();
    tab.directory_collection_phase = DirectoryCollectionPhase::Ready;
    tab.selected = Some(paths[0].clone());
    for path in paths {
        tab.selected_paths.insert(path);
    }
    shell
}

fn converting(page: ConvertPage) -> ConvertState {
    let sources = [
        ("/files/a.png", ConvertibleMediaKind::Image),
        ("/files/b.mkv", ConvertibleMediaKind::Video),
        ("/files/c.flac", ConvertibleMediaKind::Audio),
    ]
    .map(|(path, kind)| ConvertSource {
        path: path.into(),
        kind,
        bytes: 1000,
    });
    let mut state =
        ConvertState::new(sources.into(), &ConvertDefaults::default(), &[]).expect("能转");
    state.accept_encoder_probe(ConversionEncoderAvailability::from_encoder_names([
        "libx264",
        "libx265",
        "libmp3lame",
        "aac",
        "libwebp",
        "gif",
    ]));
    for kind in ["image", "video", "audio"] {
        state.apply(match kind {
            "image" => ConvertEdit::Image(crate::model::SectionEdit::MoreToggled),
            "video" => ConvertEdit::Video(crate::model::SectionEdit::MoreToggled),
            _ => ConvertEdit::Audio(crate::model::SectionEdit::MoreToggled),
        });
    }
    state.apply(ConvertEdit::Preset(PresetEdit::NameRequested(
        PresetNaming::New,
    )));
    state.apply(ConvertEdit::Page(page));
    state
}

/// 改名框一出来就拿着焦点。
fn renaming(shell: &mut MainShell, view_mode: BrowserViewMode) {
    shell.browser.tab_mut().choose_view_mode(view_mode);
    let path = PathBuf::from("/files/a.txt");
    drop(shell.browser.update(Message::BeginRename(path.clone())));
    assert!(shell.browser.renaming.is_some());
    shell.rename_focus = Some((path, 0..1));
}

/// 侧栏里就地新建标签，打好 `name` 按了回车；名字不对的留在那里说明。
fn naming_a_tag(shell: &mut MainShell, name: &str) {
    let messages = [
        TagMessage::NamingStarted(TagSurface::Sidebar, TagNamingTarget::New { under: None }),
        TagMessage::NamingInputChanged(name.to_owned()),
    ];
    for message in messages {
        drop(shell.browser.update(Message::Tags(message)));
    }
    if !name.is_empty() {
        drop(
            shell
                .browser
                .update(Message::Tags(TagMessage::NamingSubmitted)),
        );
    }
    let naming = shell.browser.tag_naming.as_ref().expect("还在打");
    assert_eq!(naming.error.is_some(), !name.is_empty());
}

fn cut_in(shell: MainShell) -> Vec<(tondo::Rect, tondo::Rect)> {
    let mut runtime = Runtime::new(shell);
    runtime.configure(MAIN_WINDOW, SIZE, 1.0);
    let mut canvas = Canvas::new(SIZE.width, SIZE.height);
    let mut now = Instant::now();
    for _ in 0..60 {
        let frame = FrameContext {
            now,
            previous_frame: Duration::ZERO,
        };
        runtime.paint(MAIN_WINDOW, frame, &mut canvas, &mut Damage::default());
        now += Duration::from_millis(16);
    }
    let mut cut = runtime.cut_outlines(MAIN_WINDOW);
    // 底部条的按钮贴着窗口下沿：按下时冒出去的那点本来就在窗口外面。
    cut.retain(|(control, _)| control.bottom() < SIZE.height as i32);
    cut
}

#[test]
fn no_control_in_the_main_window_has_its_outline_cut() {
    type Open = (&'static str, fn(&mut MainShell));
    let opened: [Open; 26] = [
        ("什么都没开", |_| {}),
        ("转换", |shell| {
            let browser = &mut shell.browser;
            browser.convert = Some(converting(ConvertPage::Main));
        }),
        ("转换的高级页", |shell| {
            let browser = &mut shell.browser;
            browser.convert = Some(converting(ConvertPage::Advanced));
        }),
        ("编辑启动器", |shell| {
            shell.browser.launcher_editing = Some(editing(LauncherPage::Common));
        }),
        ("编辑启动器的高级页", |shell| {
            shell.browser.launcher_editing = Some(editing(LauncherPage::Advanced));
        }),
        ("新建压缩包", |shell| {
            let message = ArchiveCreationMessage::OpenSelected;
            run(shell, Message::ArchiveCreation(message));
            assert!(shell.browser.archive_creation.is_some());
        }),
        ("校验和", |shell| {
            run(shell, Message::Checksum(ChecksumMessage::OpenSelected));
            assert!(shell.browser.checksum.is_some());
        }),
        ("打开方式", |shell| {
            let browser = &mut shell.browser;
            browser.open_with = Some(OpenWithState::new(vec!["/files/a.txt".into()], None));
        }),
        ("批量改名", |shell| {
            run(
                shell,
                Message::BatchRename(BatchRenameMessage::OpenSelected),
            );
            assert!(shell.browser.batch_rename.is_some());
        }),
        ("新建多个文件夹", |shell| {
            let browser = &mut shell.browser;
            let state = AdvancedNewFolderState::new(
                Path::new("/files").into(),
                Default::default(),
                browser.operation_targets(),
            );
            assert!(state.gather);
            browser.advanced_new_folder = Some(state);
        }),
        ("按编号新建", |shell| {
            let browser = &mut shell.browser;
            let mut state = AdvancedNewFolderState::new(
                Path::new("/files").into(),
                Default::default(),
                Default::default(),
            );
            state.mode = AdvancedNewFolderMode::Numbered;
            browser.advanced_new_folder = Some(state);
        }),
        ("编辑标签", |shell| {
            let browser = &mut shell.browser;
            let targets = [PathBuf::from("/files/a.txt")].into();
            let message = TagMessage::EditorRequested(targets);
            drop(browser.update(Message::Tags(message)));
            assert!(browser.tag_editor.is_some());
        }),
        ("侧栏里新建标签", |shell| naming_a_tag(shell, "")),
        ("侧栏里标签名不对", |shell| {
            naming_a_tag(shell, "a,b")
        }),
        ("所有标签", |shell| {
            run(shell, Message::Tags(TagMessage::AllTagsOpened));
        }),
        ("几个标签一起看", |shell| {
            let named = |name: &str| file_search::TagFilter {
                name: name.to_owned(),
                color: None,
            };
            let shown = [
                Message::Tags(TagMessage::SidebarTagOpened(named("red"))),
                Message::SearchTagToggled(named("工作/发票")),
                Message::Tags(TagMessage::TagExcluded(named("blue"))),
                Message::Tags(TagMessage::PageFiltersOpened),
            ];
            for message in shown {
                drop(shell.browser.update(message));
            }
        }),
        ("所有标签里新建", |shell| {
            run(shell, Message::Tags(TagMessage::AllTagsOpened));
            let target = TagNamingTarget::New { under: None };
            let naming = TagMessage::NamingStarted(TagSurface::Page, target);
            run(shell, Message::Tags(naming));
        }),
        ("网络连接", |shell| {
            let browser = &mut shell.browser;
            browser.network_connection_editor = Some(NetworkConnectionEditorState::add());
        }),
        ("快捷键一览", |shell| {
            shell.browser.shortcut_help = Some(Default::default())
        }),
        ("自定义工具栏", |shell| {
            let browser = &mut shell.browser;
            let message = crate::app::toolbar::ToolbarMessage::CustomizeRequested;
            drop(browser.update(Message::Toolbar(message)));
            assert!(browser.toolbar_editing.is_some());
        }),
        ("列表里改名", |shell| {
            renaming(shell, BrowserViewMode::List)
        }),
        ("分栏里改名", |shell| {
            renaming(shell, BrowserViewMode::Columns)
        }),
        ("图标里改名", |shell| {
            renaming(shell, BrowserViewMode::Icons)
        }),
        ("搜索", |shell| {
            let browser = &mut shell.browser;
            drop(browser.update(Message::SearchInputChanged("a".to_owned())));
            assert!(browser.open_search().is_some());
        }),
        ("批量改名加了规则", |shell| {
            run(
                shell,
                Message::BatchRename(BatchRenameMessage::OpenSelected),
            );
            for kind in BatchRenameRuleKind::ALL {
                let message = BatchRenameMessage::AddRuleSelected(kind);
                run(shell, Message::BatchRename(message));
            }
            let state = shell.browser.batch_rename.as_ref().expect("开着");
            // 一打开就有一条。
            assert_eq!(state.draft.rules.len(), 1 + BatchRenameRuleKind::ALL.len());
        }),
        ("地址栏", |shell| {
            let browser = &mut shell.browser;
            let pane = browser.active_pane_id();
            drop(browser.update(Message::AddressEditingRequested(pane)));
        }),
    ];
    let mut cut = Vec::new();
    for (name, open) in opened {
        let mut shell = with_files_chosen();
        {
            let _runtime = shell.executor.enter();
            open(&mut shell);
        }
        cut.extend(cut_in(shell).into_iter().map(|found| (name, found)));
    }
    assert!(cut.is_empty(), "{cut:#?}");
}
