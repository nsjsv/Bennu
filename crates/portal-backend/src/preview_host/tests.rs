//! 预览宿主单测：空格 toggle 状态机、会话偏好回落、窗口生命周期
//! （Esc/失焦/chrome 控制按钮/pending resize）、滚动管线复位与图片
//! 首帧缩略图三态（命中/未命中/迟到不回退）。
//!
//! Task 返回值统一用 `let _ =` 收掉：这些入口的 Task 只在真实 daemon
//! 循环里路由，单测断言对象是宿主/引擎状态本身。

use std::path::{Path, PathBuf};

use bennu_ui_types::window;
use file_core::entry::{DirectoryEntry, EntryMetadata};
use file_core::FileKind;

use bennu_preview::article_links::LinkTarget;
use bennu_preview::preview::PreviewWindowProfile;
use bennu_preview::preview::{ImagePreviewContent, PreviewContent, PreviewState};
use bennu_preview::preview_config::PreviewAutoClose;
use bennu_preview::preview_loading::classify_preview_path;
use bennu_preview::preview_message::{ArticleLinkMessage, PreviewMessage};
use futures::StreamExt;
use thumbnails::{CachedThumbnail, ThumbnailRequest, ThumbnailSourceMetadata};

use crate::dbus_file_chooser::PickerResolution;
use crate::picker_request::{PickerKind, PickerRequestSpec};
use crate::picker_session::scan::{DirectoryScanOutcome, DirectoryScanResult};
use crate::picker_session::{PickerSession, SessionMessage};
use crate::task::Action;
use crate::{Message, PickerDaemon};

use super::content::{handle_preview_message, preview_thumbnail_edge_for_size};
use super::{PreviewHost, PreviewSelection};

fn host() -> PreviewHost {
    // 指向不存在的库路径：配置读取失败 → 默认规则回落（design 决策
    // #2），同时隔离测试机上的真实主软件配置。
    let missing = tempfile::tempdir().unwrap().keep().join("state.sqlite");
    PreviewHost::new(missing)
}

fn file_selection(path: &Path) -> PreviewSelection {
    PreviewSelection {
        path: path.to_path_buf(),
        kind: FileKind::File,
        on_network: false,
    }
}

/// 把正在等的大小关按量到 `size` 字节收尾（路径、类型、上限照宿主自己会给的）。
fn finish_size_check(host: &mut PreviewHost, size: u64) {
    let Some(PreviewState::Loading(path)) = &host.engine.preview else {
        panic!("no size check is waiting");
    };
    let classification = classify_preview_path(path, &host.preferences.extension_rules)
        .expect("a size check runs only for classified files");
    let measured = bennu_preview::engine::FileSizeMeasured {
        generation: host.engine.size_check_generation,
        path: path.clone(),
        classification,
        limit: classification.size_limit(host.preferences.size_limits),
        size: Some(size),
    };
    let _ = host.route_engine_fallback(PreviewMessage::FileSizeMeasured(measured));
}

#[test]
fn space_without_selection_is_silent() {
    let mut host = host();
    let _ = host.request_preview(None, None);
    assert!(host.engine.preview.is_none());
    assert!(host.engine.preview_window.is_none());
}

#[test]
fn space_with_selection_enters_loading() {
    let mut host = host();
    let selection = file_selection(Path::new("/tmp/notes.txt"));
    let _ = host.request_preview(None, Some(&selection));
    assert!(matches!(
        &host.engine.preview,
        Some(PreviewState::Loading(path)) if path == Path::new("/tmp/notes.txt")
    ));
    assert_eq!(
        host.engine.preview_shown_path.as_deref(),
        Some(Path::new("/tmp/notes.txt"))
    );
    assert!(host.engine.preview_window.is_some());
}

#[test]
fn space_without_selection_closes_stale_session_instead_of_orphaning() {
    // portal 特有态：预览活跃期间选中被清空（导航换目录/清选）。
    // 再按空格必须收回预览窗，而不是丢掉关窗 Task 留孤儿窗。
    let mut host = host();
    let _ = host.request_preview(None, Some(&file_selection(Path::new("/tmp/a.txt"))));
    assert!(host.engine.preview_window.is_some());
    let _ = host.request_preview(None, None);
    assert!(host.engine.preview.is_none());
    assert!(host.engine.preview_window.is_none());
}

#[test]
fn space_on_same_path_toggles_close() {
    let mut host = host();
    let selection = file_selection(Path::new("/tmp/notes.txt"));
    let _ = host.request_preview(None, Some(&selection));
    assert!(host.standalone_session_active());
    let _ = host.request_preview(None, Some(&selection));
    assert!(host.engine.preview.is_none());
    assert!(host.engine.preview_window.is_none());
    assert!(host.engine.preview_shown_path.is_none());
    assert!(host.engine.owner_window.is_none());
}

#[test]
fn space_on_different_path_replaces_session() {
    let mut host = host();
    let _ = host.request_preview(None, Some(&file_selection(Path::new("/tmp/a.txt"))));
    let _ = host.request_preview(None, Some(&file_selection(Path::new("/tmp/b.txt"))));
    assert!(matches!(
        &host.engine.preview,
        Some(PreviewState::Loading(path)) if path == Path::new("/tmp/b.txt")
    ));
    assert!(host.engine.preview_window.is_some());
}

#[test]
fn inside_archive_member_is_silent_but_browsing_root_previews() {
    let base = tempfile::tempdir().unwrap();
    let archive = base.path().join("pack.zip");
    std::fs::write(&archive, b"").unwrap();

    // 包内成员：静默拦截（虚拟路径读不了文件）。
    let mut host = host();
    let member = file_selection(&archive.join("inner.txt"));
    let _ = host.request_preview(None, Some(&member));
    assert!(host.engine.preview.is_none());
    assert!(host.engine.preview_window.is_none());

    // 包根本身（BrowsingRoot）：真实文件，归档预览照常发起。
    let root = file_selection(&archive);
    let _ = host.request_preview(None, Some(&root));
    assert!(matches!(
        &host.engine.preview,
        Some(PreviewState::Loading(path)) if path == &archive
    ));
}

#[test]
fn oversized_file_shows_the_file_card() {
    let mut host = host();
    let limit = host.preferences.size_limits.image_bytes;
    let _ = host.request_preview(None, Some(&file_selection(Path::new("/tmp/big.png"))));
    // 先量：量完之前不开窗、不探测尺寸。
    assert!(host.engine.preview_window.is_none());
    finish_size_check(&mut host, limit + 1);
    assert!(matches!(
        &host.engine.preview,
        Some(PreviewState::Loading(path)) if path == Path::new("/tmp/big.png")
    ));
    assert!(host.engine.preview_window.is_some());
}

#[test]
fn only_types_with_a_size_limit_are_measured() {
    let mut host = host();
    // 文本按需读取，没有上限，不量。
    let _ = host.request_preview(None, Some(&file_selection(Path::new("/tmp/big.log"))));
    assert_eq!(host.engine.size_check_generation, 0);
    let _ = host.request_preview(None, Some(&file_selection(Path::new("/tmp/big.png"))));
    assert_eq!(host.engine.size_check_generation, 1);
}

#[test]
fn unpreviewable_type_shows_the_file_card_not_an_error() {
    let mut host = host();
    // 类型库按名字就能确定是非文本（共享库），没有内容可预览。
    let _ = host.request_preview(None, Some(&file_selection(Path::new("/tmp/libblob.so"))));
    assert!(matches!(
        &host.engine.preview,
        Some(PreviewState::Loading(path)) if path == Path::new("/tmp/libblob.so")
    ));
    assert!(host.engine.preview_window.is_some());
}

#[test]
fn image_selection_waits_for_dimensions_before_window() {
    let mut host = host();
    let selection = file_selection(Path::new("/tmp/photo.png"));
    let _ = host.request_preview(None, Some(&selection));
    // 图片窗口按内容尺寸开启：尺寸探测回流前不开窗（主软件同款）。
    assert!(matches!(
        host.engine.preview,
        Some(PreviewState::Loading(_))
    ));
    assert!(host.engine.preview_window.is_none());
}

#[test]
fn audio_selection_uses_audio_profile_window() {
    let mut host = host();
    let selection = file_selection(Path::new("/tmp/track.flac"));
    let _ = host.request_preview(None, Some(&selection));
    assert!(matches!(
        host.engine.preview,
        Some(PreviewState::Loading(_))
    ));
    assert_eq!(
        host.engine.preview_window_profile,
        PreviewWindowProfile::Audio
    );
    // 播放在内容到了时由引擎打开（只有声音的「视频」走视频分派，也是这样打开）。
    assert!(host.engine.audio_preview.is_none());
}

#[test]
fn pinned_state_survives_session_switch() {
    let mut host = host();
    let _ = host.request_preview(None, Some(&file_selection(Path::new("/tmp/a.txt"))));
    host.engine.preview_window_pinned = true;
    let _ = host.request_preview(None, Some(&file_selection(Path::new("/tmp/b.txt"))));
    assert!(host.engine.preview_window_pinned);
}

#[test]
fn missing_preferences_database_falls_back_to_default_rules() {
    // host() 的库路径不存在：默认规则仍把 .txt 分类为文本预览。
    let mut host = host();
    let selection = file_selection(Path::new("/tmp/notes.txt"));
    let _ = host.request_preview(None, Some(&selection));
    assert!(matches!(
        host.engine.preview,
        Some(PreviewState::Loading(_))
    ));
}

#[test]
fn session_preferences_drive_classification_and_limits() {
    // 会话偏好是分类/上限的唯一判定源（open_preview 会话开始时从
    // 主软件库重读；库→域类型的解析在 bennu-preview 侧已测）。
    let mut host = host();
    assert!(classify_preview_path(
        Path::new("/tmp/libnotes.so"),
        &host.preferences.extension_rules
    )
    .is_none());
    host.preferences.extension_rules.text.push("so".to_owned());
    assert!(classify_preview_path(
        Path::new("/tmp/libnotes.so"),
        &host.preferences.extension_rules
    )
    .is_some());
    host.preferences.size_limits.image_bytes = 10;
    let limit_of = |path: &str| {
        classify_preview_path(Path::new(path), &host.preferences.extension_rules)
            .unwrap()
            .size_limit(host.preferences.size_limits)
    };
    assert_eq!(limit_of("/tmp/photo.png"), 10);
    // 文本没有上限（0 = 不限制）。
    assert_eq!(limit_of("/tmp/notes.md"), 0);
}

#[test]
fn window_close_replaces_session_state() {
    let mut host = host();
    let _ = host.request_preview(None, Some(&file_selection(Path::new("/tmp/a.txt"))));
    let Some(preview_window) = host.engine.preview_window else {
        panic!("会话必须持有预览窗");
    };
    // 返回的关窗 Task 只负责对已亡窗口 no-op；状态复位才是断言对象。
    let _ = host.handle_window_closed(preview_window);
    assert!(host.engine.preview_window.is_none());
    assert!(host.engine.preview.is_none());
}

#[test]
fn esc_close_clears_session_and_host_bookkeeping() {
    // Esc 分层的域内收尾：会话/请求窗全部复位。
    let mut host = host();
    let _ = host.request_preview(None, Some(&file_selection(Path::new("/tmp/a.txt"))));
    let preview_window = host.engine.preview_window.unwrap();
    host.focused_window = Some(preview_window);

    let _ = host.close_focused_preview();
    assert!(host.engine.preview_window.is_none());
    assert!(host.engine.preview.is_none());
    assert!(host.engine.owner_window.is_none());
    assert_eq!(host.focused_window, None);
}

#[test]
fn unfocused_close_honors_pinned_exception() {
    // 失焦自动关闭门禁：未钉住关闭，钉住保留（主软件
    // should_close_unfocused_window 同语义）。
    let mut host = host();
    let _ = host.request_preview(None, Some(&file_selection(Path::new("/tmp/a.txt"))));
    let preview_window = host.engine.preview_window.unwrap();

    // X11 上新开的窗口拿到焦点之前先收到一次失焦：那一次不关。
    let _ = host.handle_window_unfocused(preview_window);
    assert_eq!(host.engine.preview_window, Some(preview_window));

    host.engine.note_window_focused(preview_window);
    let _ = host.handle_window_unfocused(preview_window);
    assert!(host.engine.preview_window.is_none());

    let _ = host.request_preview(None, Some(&file_selection(Path::new("/tmp/b.txt"))));
    let preview_window = host.engine.preview_window.unwrap();
    host.engine.note_window_focused(preview_window);
    host.engine.preview_window_pinned = true;
    let _ = host.handle_window_unfocused(preview_window);
    assert_eq!(host.engine.preview_window, Some(preview_window));
    // 非预览窗失焦（选择窗）：不动预览会话。
    let _ = host.handle_window_unfocused(window::Id::unique());
    assert_eq!(host.engine.preview_window, Some(preview_window));
}

#[test]
fn resize_follows_pending_target_before_accepting_user_size() {
    // pending resize 匹配语义：未到目标尺寸时重发 resize 且不采纳
    // 当帧尺寸；匹配后清 pending 并采纳。
    let mut host = host();
    let _ = host.request_preview(None, Some(&file_selection(Path::new("/tmp/a.txt"))));
    let preview_window = host.engine.preview_window.unwrap();
    let pending = host.engine.pending_preview_resize.unwrap();

    // 假 WM 回了一个错误尺寸：保持 pending（Some = 提前返回重发 resize）。
    let _ = host.handle_window_resized_engine(preview_window, 300.0, 200.0);
    let still_pending = host.engine.pending_preview_resize.unwrap();
    assert!(bennu_preview::engine::preview_size_matches(
        still_pending,
        pending,
    ));

    // 目标尺寸到达：采纳并清 pending（None = 走文档重排/档位刷新路径）。
    // resize 事件报的是整窗尺寸（内容 + 顶栏），pending 只指内容区。
    let target = bennu_preview::engine::preview_window_size_for_content(pending);
    let _ = host.handle_window_resized_engine(preview_window, target.width, target.height);
    assert!(host.engine.pending_preview_resize.is_none());
    assert!(bennu_preview::engine::preview_size_matches(
        host.engine.preview_size,
        pending,
    ));

    // 无 pending 时：用户手动 resize 直接采纳。
    let _ = host.handle_window_resized_engine(preview_window, 512.0, 640.0);
    assert_eq!(host.engine.preview_size.width, 512.0);
}

// ---------------------------------------------------------------------------
// 图片首帧缩略图三态（主软件 request_preview_thumbnail_for_entry /
// accept_preview_thumbnail_ready 的 portal 对齐锚点）。
// ---------------------------------------------------------------------------

fn daemon_with_image_row(file_name: &str) -> (PickerDaemon, window::Id, PathBuf) {
    let (daemon, window, [path]) = daemon_with_rows([file_name]);
    (daemon, window, path)
}

/// 测试专用 daemon：选择窗里是这几个文件（绕过 new() 的主题解析，
/// 其需 tokio reactor）。
fn daemon_with_rows<const COUNT: usize>(
    file_names: [&str; COUNT],
) -> (PickerDaemon, window::Id, [PathBuf; COUNT]) {
    let (reply, _receiver) = tokio::sync::oneshot::channel::<PickerResolution>();
    let base = tempfile::tempdir().unwrap();
    let mut session = PickerSession::new(
        &PickerRequestSpec {
            kind: PickerKind::OpenFile {
                multiple: false,
                directory: false,
            },
            accept_label: None,
            title: None,
            filters: Vec::new(),
            active_filter: None,
            start_folder: None,
            choices: Vec::new(),
        },
        "/req/preview".to_string(),
        base.keep(),
        crate::picker_session::DisplayChoices::viewing(crate::picker_session::PickerViewMode::List),
        reply,
    );
    let folder = session.current_directory().unwrap();
    let paths = file_names.map(|name| folder.join(name));
    session.apply_scan(DirectoryScanResult {
        location: session.location().clone(),
        outcome: Ok(DirectoryScanOutcome {
            entries: (paths.iter())
                .map(|path| {
                    DirectoryEntry::new(
                        path.clone(),
                        FileKind::File,
                        EntryMetadata::default(),
                        false,
                    )
                })
                .collect(),
            ..Default::default()
        }),
    });
    let mut daemon = crate::test_daemon();
    let window = window::Id::unique();
    daemon.windows.insert(window, session);
    (daemon, window, paths)
}

/// 关掉「失去焦点时关闭」：回到选择窗不关，选了别的文件才关；「切换文件时关闭」也关掉就一直留着。
#[test]
fn with_focus_loss_off_only_another_selection_closes_the_preview() {
    for on_file_switch in [true, false] {
        let (mut daemon, picker, [first, second]) = daemon_with_rows(["a.txt", "b.txt"]);
        let choose = |daemon: &mut PickerDaemon, path: &Path| {
            let chosen = SessionMessage::EntriesChosen {
                paths: vec![path.to_path_buf()],
                cursor: Some(path.to_path_buf()),
            };
            let _ = crate::update(daemon, Message::Session(picker, chosen));
        };
        choose(&mut daemon, &first);
        let space = Message::PreviewSpacePressed {
            source: Some(picker),
        };
        let _ = crate::update(&mut daemon, space);
        let preview = daemon.preview.engine.preview_window.expect("开着");
        daemon.preview.preferences.auto_close = PreviewAutoClose {
            on_focus_loss: false,
            on_file_switch,
        };

        let _ = crate::update(&mut daemon, Message::WindowFocused(preview));
        let _ = crate::update(&mut daemon, Message::WindowUnfocused(preview));
        choose(&mut daemon, &first);
        assert_eq!(daemon.preview.engine.preview_window, Some(preview));

        choose(&mut daemon, &second);
        let still_open = daemon.preview.engine.preview_window.is_some();
        assert_eq!(still_open, !on_file_switch);
    }
}

/// 文章里的链接通到本机的文件：选择窗只到它的文件夹去，选中它是把它交出去，要用户自己来。
#[test]
fn a_link_to_a_file_takes_the_picker_to_its_folder_without_choosing_it() {
    let (mut daemon, window, path) = daemon_with_image_row("photo.png");
    daemon.preview.engine.owner_window = Some(window);
    let link = ArticleLinkMessage::Open(LinkTarget::File(path.clone()));
    let task = handle_preview_message(&mut daemon, PreviewMessage::ArticleLink(link));
    let actions = task.into_stream().expect("有事要做").collect::<Vec<_>>();
    let sent = futures::executor::block_on(actions);
    let opened: Vec<_> = (sent.iter())
        .filter_map(|action| match action {
            Action::Output(Message::Session(
                to,
                SessionMessage::PreviewEntryOpened { path, kind },
            )) => Some((*to, path.as_path(), *kind)),
            _ => None,
        })
        .collect();
    let folder = path.parent().expect("在文件夹里");
    assert_eq!(opened, [(window, folder, FileKind::Directory)]);
}

/// 走真实行内管线种入一张 128 档就绪缩略图：列表说生成了这几行 → 入队 →
/// drain → 回信（与 picker_session::thumbnails 测试同手法）。
fn seed_row_thumbnail(daemon: &mut PickerDaemon, window: window::Id) {
    let session = daemon.windows.get_mut(&window).unwrap();
    session.update(SessionMessage::EntriesShown {
        lane: None,
        shown: 0..2,
        motion: tondo_ui::ScrollMotion::Resting,
    });
    for request in session
        .drain_pending_thumbnail_requests()
        .into_iter()
        .map(|due| due.request().clone())
        .collect::<Vec<_>>()
    {
        session.accept_thumbnail_ready(request.clone(), Ok(Some(fake_cached(&request, 128, 128))));
    }
}

fn fake_cached(request: &ThumbnailRequest, width: u32, height: u32) -> CachedThumbnail {
    CachedThumbnail {
        key: request.key(),
        source: request.source.clone(),
        output: PathBuf::from("/tmp/fake-thumbnail.png"),
        width,
        height,
        cache_hit: true,
        source_version: request.metadata,
    }
}

fn open_image_preview_loading(daemon: &mut PickerDaemon, window: window::Id, path: &Path) -> u64 {
    let _ = daemon
        .preview
        .request_preview(Some(window), Some(&file_selection(path)));
    finish_size_check(&mut daemon.preview, 16);
    daemon.preview.engine.original_image_preview_generation
}

fn displayed_thumbnail_edge(host: &PreviewHost) -> Option<u32> {
    host.displayed_thumbnail_edge().map(|(_, edge)| edge)
}

fn preview_edge_for_test_dimensions() -> u32 {
    preview_thumbnail_edge_for_size(bennu_preview::engine::image_preview_size_from_dimensions(
        2000, 3000,
    ))
}

fn test_metadata() -> ThumbnailSourceMetadata {
    ThumbnailSourceMetadata {
        len: 0,
        modified: None,
    }
}

fn preview_tier_request(path: &Path) -> ThumbnailRequest {
    ThumbnailRequest::new(path, test_metadata(), preview_edge_for_test_dimensions())
}

#[test]
fn image_first_frame_hit_shows_thumbnail_without_pending_mark() {
    // 命中：就绪表已有 128 档小图 → 首帧立即上屏，无等待标记（档位
    // 升级入队与原图加载已随 Task 发起，不在此断言）。
    let (mut daemon, window, path) = daemon_with_image_row("photo.png");
    seed_row_thumbnail(&mut daemon, window);
    let generation = open_image_preview_loading(&mut daemon, window, &path);

    let _ = PreviewHost::accept_image_preview_dimensions(
        &mut daemon,
        path.clone(),
        generation,
        Ok(bennu_preview::original_image_preview::ImageProbe {
            width: 2000,
            height: 3000,
            animated: false,
        }),
    );

    let host = &daemon.preview;
    assert!(matches!(
        host.engine.preview,
        Some(PreviewState::Ready(PreviewContent::Image(
            ImagePreviewContent::Thumbnail { max_edge: 128, .. }
        )))
    ));
    assert!(host.engine.pending_preview_thumbnail_display.is_none());
    // 等待标记不命中（命中分支已展示，无需替换 Loading）。
    assert!(!host
        .engine
        .pending_preview_thumbnail_display_matches(&preview_tier_request(&path)));
}

#[test]
fn session_enqueues_preview_tier_with_dedup() {
    // 预览档位入队原语：新请求入队等待；同 key 重复入队合并（仍等待）；
    // drain 出队的正是预览档位。
    let (mut daemon, window, path) = daemon_with_image_row("photo.png");
    let request = preview_tier_request(&path);
    let session = daemon.windows.get_mut(&window).unwrap();
    assert!(session.enqueue_preview_thumbnail_request(request.clone()));
    assert!(session.enqueue_preview_thumbnail_request(request.clone()));
    let drained = session
        .drain_pending_thumbnail_requests()
        .into_iter()
        .map(|due| due.request().clone())
        .collect::<Vec<_>>();
    assert_eq!(drained.len(), 1);
    assert_eq!(drained[0].max_edge, preview_edge_for_test_dimensions());
    assert_eq!(drained[0].source, path);
}

#[test]
fn image_first_frame_miss_marks_pending_and_cleared_by_failure() {
    // 未命中：无就绪缩略图 → 并行生成预览档位 + 等待标记（key 与档位
    // 请求一致）；失败回信清除标记，Loading 保持（原图解码兑底，不因
    // 缩略图卡死）。
    let (mut daemon, window, path) = daemon_with_image_row("photo.png");
    let generation = open_image_preview_loading(&mut daemon, window, &path);

    let _ = PreviewHost::accept_image_preview_dimensions(
        &mut daemon,
        path.clone(),
        generation,
        Ok(bennu_preview::original_image_preview::ImageProbe {
            width: 2000,
            height: 3000,
            animated: false,
        }),
    );

    let host = &mut daemon.preview;
    assert!(matches!(
        host.engine.preview,
        Some(PreviewState::Loading(_))
    ));
    let request = preview_tier_request(&path);
    assert!(host
        .engine
        .pending_preview_thumbnail_display_matches(&request));

    let _ = host.accept_session_thumbnail_outcome(
        &request,
        &Err(crate::picker_session::thumbnails::ThumbnailLoadFailed),
    );
    assert!(host.engine.pending_preview_thumbnail_display.is_none());
    assert!(matches!(
        host.engine.preview,
        Some(PreviewState::Loading(_))
    ));
}

#[test]
fn image_first_frame_pending_replaced_by_ready_reply() {
    // 未命中后的成功回信：等待标记命中 → Loading 换首帧。
    let (mut daemon, _window, path) = daemon_with_image_row("photo.png");
    let generation = open_image_preview_loading(&mut daemon, _window, &path);
    let _ = PreviewHost::accept_image_preview_dimensions(
        &mut daemon,
        path.clone(),
        generation,
        Ok(bennu_preview::original_image_preview::ImageProbe {
            width: 2000,
            height: 3000,
            animated: false,
        }),
    );

    let request = preview_tier_request(&path);
    let edge = preview_edge_for_test_dimensions();
    let ready = fake_cached(&request, edge, edge);
    let _ = daemon
        .preview
        .accept_session_thumbnail_outcome(&request, &Ok(Some(ready)));
    assert_eq!(displayed_thumbnail_edge(&daemon.preview), Some(edge));
    assert!(daemon
        .preview
        .engine
        .pending_preview_thumbnail_display
        .is_none());
}

#[test]
fn late_smaller_thumbnail_never_downgrades_display() {
    // 迟到不回退：展示已是预览档位首帧后，更小的回信（128）不得替换；
    // 更大的回信才升级。
    let (mut daemon, window, path) = daemon_with_image_row("photo.png");
    let generation = open_image_preview_loading(&mut daemon, window, &path);
    let _ = PreviewHost::accept_image_preview_dimensions(
        &mut daemon,
        path.clone(),
        generation,
        Ok(bennu_preview::original_image_preview::ImageProbe {
            width: 2000,
            height: 3000,
            animated: false,
        }),
    );

    let edge = preview_edge_for_test_dimensions();
    let tier_request = preview_tier_request(&path);
    let _ = daemon.preview.accept_session_thumbnail_outcome(
        &tier_request,
        &Ok(Some(fake_cached(&tier_request, edge, edge))),
    );
    assert_eq!(displayed_thumbnail_edge(&daemon.preview), Some(edge));

    // 迟到的小图：不回退。
    let small = ThumbnailRequest::new(&path, test_metadata(), 128);
    let _ = daemon
        .preview
        .accept_session_thumbnail_outcome(&small, &Ok(Some(fake_cached(&small, 128, 128))));
    assert_eq!(displayed_thumbnail_edge(&daemon.preview), Some(edge));

    // 更大：升级。
    let bigger = ThumbnailRequest::new(&path, test_metadata(), 1024);
    let _ = daemon
        .preview
        .accept_session_thumbnail_outcome(&bigger, &Ok(Some(fake_cached(&bigger, 1024, 1024))));
    assert_eq!(displayed_thumbnail_edge(&daemon.preview), Some(1024));
}

#[test]
fn image_dimensions_without_session_falls_back_to_original_only() {
    // 请求窗已亡（会话不在）：无缩略图档位可查，原图直解，状态仍就绪。
    let (mut daemon, window, path) = daemon_with_image_row("photo.png");
    let generation = open_image_preview_loading(&mut daemon, window, &path);
    daemon.preview.engine.owner_window = None;

    let _ = PreviewHost::accept_image_preview_dimensions(
        &mut daemon,
        path.clone(),
        generation,
        Ok(bennu_preview::original_image_preview::ImageProbe {
            width: 2000,
            height: 3000,
            animated: false,
        }),
    );

    // 仍处 Loading（原图命令已发起，回信才上屏）；无等待标记。
    let host = &daemon.preview;
    assert!(matches!(
        host.engine.preview,
        Some(PreviewState::Loading(_))
    ));
    assert!(host.engine.pending_preview_thumbnail_display.is_none());
}
