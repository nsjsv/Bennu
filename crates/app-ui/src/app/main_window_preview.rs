//! 主窗口里那一份预览：画廊中间那张大的，或者右边停靠栏的预览面板（[`PreviewSpot`]）。内容和空格打开的独立窗口是同一份
//! 会话。

use std::path::Path;

use crate::task::{Task, UiTask};
use bennu_preview::document_preview::PageFit;
use file_core::FileKind;

use super::FileBrowser;
use crate::model::{BrowserViewMode, Message, PreviewSize, PreviewWindowProfile};
use crate::right_dock::DockPanel;

/// 面板内容区四周留白。
pub(crate) const PANEL_CONTENT_PADDING: f32 = 12.0;
/// 内容区宽度下限;拖窄到极限时保证媒体与滚动区仍有可读尺寸。
const MIN_PANEL_CONTENT_WIDTH: f32 = 120.0;
/// 高度估算下限,防止极端小窗时出现负值尺寸。
const MIN_PANEL_CONTENT_HEIGHT: f32 = 160.0;

// 会话呈现面类型已随预览状态机下沉 bennu-preview（engine 的
// PreviewLoadSurface）；此处 re-export 维持 crate::app::main_window_preview::
// 调用路径（keyboard_navigation / preview_state / 测试）。
pub(crate) use bennu_preview::engine::PreviewLoadSurface;

/// 主窗口里那一份预览画在哪。会话只有一份，同一时刻只有一处画它。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PreviewSpot {
    /// 正在用的窗格是画廊：中间那张大的。
    Gallery,
    /// 右边停靠栏的预览面板。
    Panel,
}

impl FileBrowser {
    /// 单点收敛:主窗口里有地方画预览 ⇒ preview 状态与目标(见 [`Self::main_window_preview_item`])一致；信息面板显示着 ⇒ 信息快照对应目标。悬停先于两个面板
    /// 同步,两边读同一个 [`FileBrowser::dock_item`]。唯一调用点是
    /// [`FileBrowser::update`] 主入口末尾,覆盖点击/键盘/删除/改名/tab 切换/窗格切换/
    /// 目录导航,以及启动偏好加载(同样经由消息处理抵达)。没有画廊、面板也没显示(栏隐藏、关掉、
    /// 或藏在同格别的标签后面)时什么都不读。
    pub(crate) fn sync_right_dock_panels(&mut self) -> Task<Message> {
        let hover = self.sync_dock_hover();
        self.sync_quick_actions_panel();
        let info = self.sync_info_panel();
        let folder_tree = self.sync_folder_tree();
        Task::batch([hover, self.sync_main_window_preview(), info, folder_tree])
    }

    fn sync_main_window_preview(&mut self) -> Task<Message> {
        if self.preview_spot().is_none() || self.preview_session_held_by_window() {
            return Task::none();
        }
        let Some((path, kind)) = self
            .main_window_preview_target()
            .map(|(path, kind)| (path.to_path_buf(), kind))
        else {
            // 空态：清掉内容。文件夹、包里面的成员连同路径一起登记，
            // 否则收敛点每轮 update 都会重复清空/重载。
            if let Some(item) = self.main_window_preview_item().map(Path::to_path_buf) {
                self.preview_engine.preview_shown_path = Some(item);
            }
            if self.preview_engine.preview.is_some() {
                self.preview_engine.clear_preview();
            }
            return Task::none();
        };
        // 必须同时校验 preview 非空:clear_preview 不重置 preview_shown_path,
        // “选中 A → 点空白清空 → 再选中 A”时路径相等但内容已丢失,必须重载。
        if self.preview_engine.preview.is_some()
            && self.preview_engine.preview_shown_path.as_deref() == Some(path.as_path())
        {
            return Task::none();
        }
        self.preview_engine.preview_load_surface = PreviewLoadSurface::MainWindow;
        // open_preview_for_resolved_path 不登记目标路径(Space 流程由
        // open_preview 预先写入);面板流程在此等价登记,保证会话目标可查。
        self.preview_engine.preview_shown_path = Some(path.clone());
        self.open_preview_for_resolved_path(path, kind)
    }

    /// 主窗口里那一份预览这会儿画在哪；没有地方画时什么都不读。
    pub(crate) fn preview_spot(&self) -> Option<PreviewSpot> {
        if self.tab().view_mode() == BrowserViewMode::Gallery {
            Some(PreviewSpot::Gallery)
        } else if self.right_dock.layout().shows(DockPanel::Preview) {
            Some(PreviewSpot::Panel)
        } else {
            None
        }
    }

    /// 主窗口里要预览的是哪一项：画廊是它正中那一项，面板是停靠区的条目（悬停项或选中项）。
    fn main_window_preview_item(&self) -> Option<&Path> {
        match self.preview_spot()? {
            PreviewSpot::Gallery => {
                let entry = self.gallery_entry(self.active_pane_id())?;
                Some(entry.path())
            }
            PreviewSpot::Panel => self.dock_item(),
        }
    }

    /// 要预览的条目。文件夹不在主窗口里预览（面板里和侧栏、多栏的下一栏重复，用户 2026-09-06 定的；画廊里
    /// 画的是文件夹自己）；包里面的成员是虚拟路径，读不了文件。空格打开的独立窗口照常预览它们。
    fn main_window_preview_target(&self) -> Option<(&Path, FileKind)> {
        let path = self.main_window_preview_item()?;
        let kind = self.followed_entry_kind(path).unwrap_or(FileKind::Other);
        let previewable = kind != FileKind::Directory
            && file_core::archive_path_identity(path)
                != file_core::ArchivePathIdentity::InsideArchive;
        previewable.then_some((path, kind))
    }

    /// 主窗口里画不画共用的预览内容（画在 [`Self::preview_spot`]）：只在内容正是那里的目标时画。主窗口管着内容时
    /// 两者总是一致；空格窗口开着时内容归窗口，窗口里是文件夹（这里该是空态）或钉住的窗口还停在别的
    /// 文件上，都不跟着画，免得点一下是空的、按了空格却冒出来。
    pub(crate) fn main_window_shows_preview(&self) -> bool {
        let engine = &self.preview_engine;
        engine.preview.is_some()
            && self
                .main_window_preview_target()
                .is_some_and(|(path, _)| engine.preview_shown_path.as_deref() == Some(path))
    }

    /// 空格要预览的正是主窗口里正显示着的条目（还没有窗口）：会话原样交给窗口，不重读——重读时
    /// 会闪一下「加载中」，在放的音乐也会从头开始。内容还没就绪时返回 None，照常加载。
    pub(super) fn hand_main_window_session_over(&mut self) -> Option<Task<Message>> {
        let path = self.tab().selected.clone()?;
        if self.preview_engine.preview_window.is_some()
            || !self.main_window_shows_preview()
            || self.preview_engine.preview_shown_path.as_deref() != Some(path.as_path())
        {
            return None;
        }
        let handed_over = self.preview_engine.hand_session_to_window()?;
        let on_network_mount = self.path_is_remote_mount(&path);
        Some(Task::batch([
            crate::task::Task::preview(handed_over.map(Message::Preview)),
            self.preview_content_presented(on_network_mount),
        ]))
    }

    /// 关窗口时内容已就绪、正是主窗口里要显示的：内容还给它（声音停下），不清空重读。还在加载、
    /// 出错的照旧清空，由主窗口按自己的规则重新加载（窗口里的出错会关窗口，主窗口要的是能重试的错误）。
    pub(super) fn main_window_takes_session_back(&self) -> bool {
        self.preview_engine.preview_window.is_some()
            && matches!(
                self.preview_engine.preview,
                Some(crate::model::PreviewState::Ready(_))
            )
            && self.main_window_shows_preview()
    }

    /// 预览内容只有一份，空格打开的独立窗口和主窗口共用。窗口开着时它归窗口：主窗口不换
    /// 目标、不清空，悬停也不碰它。否则主窗口照选中项改它，窗口里的内容就被一起换掉——选中的是
    /// 文件夹时面板要显示空态，会把窗口里的文件夹预览清掉。窗口关了才归主窗口。
    pub(super) fn preview_session_held_by_window(&self) -> bool {
        self.preview_engine.preview_window.is_some()
    }

    /// 主窗口里换了选中、换了地方：主窗口里那份内容不要了，出口（`sync_right_dock_panels`）再照新的读。归窗口的
    /// 不碰，换了文件窗口关不关看 `close_preview_left_behind`。
    pub(super) fn clear_main_window_preview(&mut self) {
        if !self.preview_session_held_by_window() {
            self.preview_engine.clear_preview();
        }
    }

    /// Tondo 外壳量到了主窗口里的预览多大（看图缩放、拖动按它算能拖多远）。
    pub(super) fn measure_main_window_preview(&mut self, size: PreviewSize) {
        self.measured_main_window_preview = self.preview_spot().map(|spot| (spot, size));
    }

    /// 主窗口里预览内容视口的尺寸：在这个地方量到过用量到的，刚换过来、还没量的先估。
    pub(crate) fn main_window_preview_viewport(&self) -> PreviewSize {
        let spot = self.preview_spot();
        match self.measured_main_window_preview {
            Some((measured, size)) if Some(measured) == spot => size,
            Some(_) | None => match spot {
                Some(PreviewSpot::Gallery) => self.gallery_picture_estimate(),
                Some(PreviewSpot::Panel) | None => self.preview_panel_estimate(),
            },
        }
    }

    /// 估预览面板的内容多大：宽度精确(决定媒体适配与分页文档页宽),高度允许 ±数 px 误差
    /// (只影响垂直居中留白与滚动高度估算)。
    fn preview_panel_estimate(&self) -> PreviewSize {
        let width = (self.right_dock_effective_width()
            - super::right_dock::RESIZE_HANDLE_WIDTH
            - PANEL_CONTENT_PADDING * 2.0)
            .max(MIN_PANEL_CONTENT_WIDTH);
        let height = self
            .right_dock_panel_area(DockPanel::Preview)
            .map_or(0.0, |area| area.height - PANEL_CONTENT_PADDING * 2.0)
            .max(MIN_PANEL_CONTENT_HEIGHT);
        PreviewSize { width, height }
    }

    /// 加载管线中的窗口呈现步骤:独立窗口会话照常确保/聚焦窗口,
    /// 面板会话原样跳过,窗口保持关闭、不缩放、不抢焦点。
    pub(super) fn preview_window_presentation_command(
        &mut self,
        profile: PreviewWindowProfile,
    ) -> Task<Message> {
        crate::task::Task::preview(
            self.preview_engine
                .preview_window_presentation_command(profile)
                .map(Message::Preview),
        )
    }

    /// 当前预览表面的媒体区视口尺寸:独立窗口会话沿用窗口尺寸,
    /// 面板会话用面板估算值。预览内容的排版与缩放钳制共用这一个来源,
    /// 保证视图渲染基准与交互消息的处理基准一致。
    pub(super) fn preview_surface_viewport(&self) -> PreviewSize {
        self.surface_viewport(self.preview_engine.preview_load_surface)
    }

    /// 预览内容照现在给它的地方排。
    pub(super) fn fit_preview_to_surface(&mut self) -> Task<Message> {
        let size = self.preview_surface_viewport();
        let page_fit = self.preview_page_fit();
        crate::task::Task::preview(
            self.preview_engine
                .preview_surface_resized(size, page_fit)
                .map(Message::Preview),
        )
    }

    /// 文档的页默认多宽：画廊里一次看一项，整页看得全；预览面板窄，独立窗口是拿来读的，都铺满宽度。
    pub(super) fn preview_page_fit(&self) -> PageFit {
        match (
            self.preview_engine.preview_load_surface,
            self.preview_spot(),
        ) {
            (PreviewLoadSurface::MainWindow, Some(PreviewSpot::Gallery)) => PageFit::WholePage,
            (PreviewLoadSurface::MainWindow, Some(PreviewSpot::Panel) | None)
            | (PreviewLoadSurface::StandaloneWindow, _) => PageFit::Width,
        }
    }

    /// 某一个面的媒体区视口尺寸（图片缩放平移按发消息的那个面算）。
    pub(super) fn surface_viewport(&self, surface: PreviewLoadSurface) -> PreviewSize {
        match surface {
            PreviewLoadSurface::StandaloneWindow => self.preview_engine.preview_size,
            PreviewLoadSurface::MainWindow => self.main_window_preview_viewport(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};

    use file_core::{DirectoryEntry, EntryMetadata, FileKind};

    use super::*;
    use crate::config;
    use crate::model::{PreviewContent, PreviewState};

    fn test_file_entry(path: &Path) -> DirectoryEntry {
        DirectoryEntry::new(
            path.to_path_buf(),
            FileKind::File,
            EntryMetadata {
                len: 0,
                modified: None,
                ..EntryMetadata::default()
            },
            false,
        )
    }

    fn panel_open_browser() -> FileBrowser {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        browser.right_dock.toggle_visible();
        browser
    }

    #[test]
    fn sync_loads_selected_target_only_while_panel_is_open() {
        let path = PathBuf::from("/workspace/report.txt");
        let mut browser = panel_open_browser();
        browser.tab_mut().entries = vec![test_file_entry(&path)].into();
        browser.tab_mut().selected = Some(path.clone());

        drop(browser.sync_right_dock_panels());

        assert_eq!(
            browser.preview_engine.preview_shown_path,
            Some(path.clone())
        );
        assert!(matches!(
            browser.preview_engine.preview,
            Some(PreviewState::Loading(_))
        ));
        assert_eq!(
            browser.preview_engine.preview_load_surface,
            PreviewLoadSurface::MainWindow
        );

        // 面板关闭后同一收敛点必须原样空操作,预览不得被改动。
        let mut closed_browser = browser;
        closed_browser.right_dock.toggle_visible();
        drop(closed_browser.sync_right_dock_panels());
        assert_eq!(closed_browser.preview_engine.preview_shown_path, Some(path));
    }

    #[test]
    fn sync_with_no_target_clears_stale_preview_content() {
        let mut browser = panel_open_browser();
        browser.preview_engine.preview = Some(PreviewState::Error("stale".to_owned()));
        browser.preview_engine.preview_shown_path = Some(PathBuf::from("/workspace/report.txt"));

        drop(browser.sync_right_dock_panels());

        assert!(browser.preview_engine.preview.is_none());
    }

    #[test]
    fn sync_reloads_target_after_content_was_cleared_at_same_path() {
        // 回归:clear_preview 不重置 preview_shown_path;“选中 A → 点空白
        // 清空 → 再选中 A”时若只比较路径会误判“已一致”,面板停留在空态。
        let path = PathBuf::from("/workspace/report.txt");
        let mut browser = panel_open_browser();
        browser.tab_mut().entries = vec![test_file_entry(&path)].into();
        browser.preview_engine.preview_shown_path = Some(path.clone());
        browser.preview_engine.preview = None;
        browser.tab_mut().selected = Some(path.clone());

        drop(browser.sync_right_dock_panels());

        assert!(matches!(
            browser.preview_engine.preview,
            Some(PreviewState::Loading(_))
        ));
    }

    /// 回归：预览面板显示着时，对文件夹按空格，窗口里的文件夹预览刚开始加载就被面板按
    /// “选中的是文件夹 → 空态”清掉，窗口一片空白。
    #[test]
    fn space_on_a_folder_keeps_its_preview_while_the_panel_shows() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("inside.txt"), b"x").unwrap();
        let path = folder.path().to_path_buf();
        let mut browser = panel_open_browser();
        browser.tab_mut().entries = vec![DirectoryEntry::new(
            path.clone(),
            FileKind::Directory,
            EntryMetadata::default(),
            false,
        )]
        .into();
        browser.tab_mut().selected = Some(path.clone());
        drop(browser.sync_right_dock_panels());

        drop(browser.request_preview());
        drop(browser.sync_right_dock_panels());

        assert!(browser.preview_engine.preview_window.is_some());
        assert!(matches!(
            &browser.preview_engine.preview,
            Some(PreviewState::Loading(loading)) if *loading == path
        ));
        assert_eq!(
            browser.preview_engine.preview_load_surface,
            PreviewLoadSurface::StandaloneWindow
        );
        // 面板对文件夹是空态，点一下是这样，按了空格也是这样，不跟着窗口画出来。
        assert!(!browser.main_window_shows_preview());
    }

    /// 空格窗口里的文件正是面板自己的目标时，面板照样显示它（同一份内容）。
    #[test]
    fn the_panel_shows_the_window_preview_of_its_own_file() {
        let path = PathBuf::from("/workspace/report.txt");
        let mut browser = panel_open_browser();
        browser.tab_mut().entries = vec![test_file_entry(&path)].into();
        browser.tab_mut().selected = Some(path.clone());
        drop(browser.sync_right_dock_panels());

        drop(browser.request_preview());
        drop(browser.sync_right_dock_panels());

        assert!(browser.preview_engine.preview_window.is_some());
        assert!(browser.main_window_shows_preview());
    }

    /// 窗口开着时选中项变了（钉住的窗口），面板不把新的选中项载进窗口；窗口关了面板才接手。
    #[test]
    fn the_panel_takes_the_preview_only_once_the_window_is_closed() {
        let shown = PathBuf::from("/workspace/shown.txt");
        let next = PathBuf::from("/workspace/next.txt");
        let mut browser = panel_open_browser();
        browser.tab_mut().entries = vec![test_file_entry(&shown), test_file_entry(&next)].into();
        browser.tab_mut().selected = Some(shown.clone());
        browser.preview_engine.preview_shown_path = Some(shown.clone());
        browser.preview_engine.preview = Some(PreviewState::Loading(shown.clone()));
        browser.preview_engine.preview_load_surface = PreviewLoadSurface::StandaloneWindow;
        browser.preview_engine.preview_window = Some(bennu_ui_types::window::Id::unique());
        browser.preview_engine.preview_window_pinned = true;

        browser.tab_mut().selected = Some(next.clone());
        drop(browser.sync_right_dock_panels());
        assert_eq!(browser.preview_engine.preview_shown_path, Some(shown));
        assert!(!browser.main_window_shows_preview());

        browser.preview_engine.preview_window_pinned = false;
        drop(browser.close_preview_window());
        drop(browser.sync_right_dock_panels());
        assert_eq!(
            browser.preview_engine.preview_shown_path,
            Some(next.clone())
        );
        assert_eq!(
            browser.preview_engine.preview_load_surface,
            PreviewLoadSurface::MainWindow
        );
    }

    #[test]
    fn directory_target_skips_preview_and_stays_converged() {
        // 目录不进面板预览(文件夹树与侧栏视觉重复):预览区回空态,
        // 信息区仍显示目录条目;目标必须登记,否则每轮 update 重复清空。
        let folder = PathBuf::from("/workspace/Projects");
        let mut browser = panel_open_browser();
        browser.tab_mut().entries = vec![DirectoryEntry::new(
            folder.clone(),
            FileKind::Directory,
            EntryMetadata::default(),
            false,
        )]
        .into();
        browser.tab_mut().selected = Some(folder.clone());
        browser.preview_engine.preview = Some(PreviewState::Error("previous".to_owned()));

        drop(browser.sync_right_dock_panels());

        assert_eq!(
            browser.preview_engine.preview_shown_path,
            Some(folder.clone())
        );
        assert!(browser.preview_engine.preview.is_none());

        // 再次收敛必须原样空操作(不重载、不清守卫外的状态)。
        drop(browser.sync_right_dock_panels());
        assert!(browser.preview_engine.preview.is_none());
        assert_eq!(browser.preview_engine.preview_shown_path, Some(folder));
    }

    #[test]
    fn file_target_after_directory_target_loads_again() {
        let folder = PathBuf::from("/workspace/Projects");
        let file = PathBuf::from("/workspace/Projects/main.rs");
        let mut browser = panel_open_browser();
        browser.tab_mut().entries = vec![
            DirectoryEntry::new(
                folder.clone(),
                FileKind::Directory,
                EntryMetadata::default(),
                false,
            ),
            test_file_entry(&file),
        ]
        .into();
        browser.tab_mut().selected = Some(folder);
        drop(browser.sync_right_dock_panels());
        assert!(browser.preview_engine.preview.is_none());

        browser.tab_mut().selected = Some(file.clone());
        drop(browser.sync_right_dock_panels());
        assert!(matches!(
            browser.preview_engine.preview,
            Some(PreviewState::Loading(_))
        ));
    }

    #[test]
    fn sync_keeps_ready_preview_when_target_already_matches() {
        let path = PathBuf::from("/workspace/report.txt");
        let mut browser = panel_open_browser();
        browser.preview_engine.preview_shown_path = Some(path.clone());
        browser.preview_engine.preview = Some(PreviewState::Ready(PreviewContent::Folder(
            Box::new(bennu_preview::folder_preview::FolderPreview::new(
                PathBuf::from("/workspace"),
                Vec::new(),
                file_core::ScanOptions::default(),
            )),
        )));
        browser.tab_mut().selected = Some(path);

        drop(browser.sync_right_dock_panels());

        assert!(matches!(
            browser.preview_engine.preview,
            Some(PreviewState::Ready(PreviewContent::Folder(_)))
        ));
    }

    #[test]
    fn a_preview_behind_another_tab_loads_nothing_until_it_is_shown() {
        let path = PathBuf::from("/workspace/report.txt");
        let mut browser = panel_open_browser();
        browser.tab_mut().entries = vec![test_file_entry(&path)].into();
        browser.tab_mut().selected = Some(path.clone());
        // 信息叠进预览那格并成为当前标签：预览藏在后面。
        browser
            .right_dock
            .move_panel(DockPanel::Info, crate::right_dock::DropTarget::Join(0));

        drop(browser.sync_right_dock_panels());
        assert!(browser.preview_engine.preview.is_none());

        browser.right_dock.select(DockPanel::Preview);
        drop(browser.sync_right_dock_panels());
        assert!(matches!(
            browser.preview_engine.preview,
            Some(PreviewState::Loading(_))
        ));
    }

    #[test]
    fn selected_multi_click_focus_is_the_convergence_target() {
        // “最后点选的那个”由 selection 层的 selected 单焦点语义保证;
        // 这里只锁住收敛点读取的就是 selected 而非多选集合。
        let first = PathBuf::from("/workspace/a.txt");
        let second = PathBuf::from("/workspace/b.txt");
        let mut browser = panel_open_browser();
        browser.tab_mut().entries = vec![test_file_entry(&first), test_file_entry(&second)].into();
        browser
            .tab_mut()
            .selected_paths
            .replace(HashSet::from([first.clone(), second.clone()]));
        browser.tab_mut().selected = Some(second.clone());

        drop(browser.sync_right_dock_panels());

        assert_eq!(browser.preview_engine.preview_shown_path, Some(second));
    }

    #[test]
    fn space_opens_standalone_window_while_panel_session_is_active() {
        // 回归:面板加载也置 preview=Some,Space 的 toggle 判定若借用
        // preview.is_some() 会误判“已显示”而永远打不开独立窗口。
        let path = PathBuf::from("/workspace/report.txt");
        let mut browser = panel_open_browser();
        browser.tab_mut().entries = vec![test_file_entry(&path)].into();
        browser.tab_mut().selected = Some(path.clone());
        browser.hovered_entry = Some(path.clone());
        drop(browser.sync_right_dock_panels());
        assert!(browser.preview_engine.preview.is_some());
        assert!(browser.preview_engine.preview_window.is_none());

        drop(browser.request_preview());

        assert_eq!(
            browser.preview_engine.preview_load_surface,
            PreviewLoadSurface::StandaloneWindow
        );
        assert!(browser.preview_engine.preview_window.is_some());
        assert_eq!(browser.preview_engine.preview_shown_path, Some(path));
    }

    #[test]
    fn space_closes_active_standalone_preview_window() {
        let path = PathBuf::from("/workspace/report.txt");
        let mut browser = panel_open_browser();
        browser.tab_mut().selected = Some(path.clone());
        browser.hovered_entry = Some(path.clone());
        browser.preview_engine.preview_shown_path = Some(path.clone());
        browser.preview_engine.preview = Some(PreviewState::Loading(path.clone()));
        browser.preview_engine.preview_window = Some(bennu_ui_types::window::Id::unique());

        drop(browser.request_preview());

        assert!(browser.preview_engine.preview_window.is_none());
        assert!(browser.preview_engine.preview.is_none());
    }

    #[test]
    fn space_without_hovered_entry_opens_selected_preview() {
        // 键盘选中即够:纯键盘操作没有 hovered_entry,Space 照样按选中项
        // 开独立窗口;面板会话(无独立窗口)不被清空,而是切到独立窗口。
        let path = PathBuf::from("/workspace/report.txt");
        let mut browser = panel_open_browser();
        browser.tab_mut().entries = vec![test_file_entry(&path)].into();
        browser.tab_mut().selected = Some(path.clone());
        browser.preview_engine.preview_shown_path = Some(path.clone());
        browser.preview_engine.preview = Some(PreviewState::Loading(path.clone()));

        drop(browser.request_preview());

        assert_eq!(
            browser.preview_engine.preview_load_surface,
            PreviewLoadSurface::StandaloneWindow
        );
        assert!(browser.preview_engine.preview_window.is_some());
        assert_eq!(browser.preview_engine.preview_shown_path, Some(path));
    }

    /// 面板正显示着选中的文件，按空格把这份内容交给窗口，不重读（重读时面板闪一下「加载中」）；
    /// 再按空格关窗口，内容还给面板，面板也不重读。
    #[test]
    fn space_hands_the_shown_item_to_the_window_and_back_without_reloading() {
        let path = PathBuf::from("/workspace/bundle.7z");
        let mut browser = panel_open_browser();
        browser.tab_mut().entries = vec![test_file_entry(&path)].into();
        browser.tab_mut().selected = Some(path.clone());
        browser.preview_engine.preview_shown_path = Some(path.clone());
        browser.preview_engine.preview = Some(PreviewState::Ready(PreviewContent::ToolRequired {
            path: path.clone(),
            tool: file_core::ExternalTool::SevenZip,
        }));
        let still_ready = |browser: &FileBrowser| {
            matches!(
                browser.preview_engine.preview,
                Some(PreviewState::Ready(PreviewContent::ToolRequired { .. }))
            )
        };

        drop(browser.request_preview());
        drop(browser.sync_right_dock_panels());
        assert!(still_ready(&browser));
        assert!(browser.preview_engine.preview_window.is_some());
        assert_eq!(
            browser.preview_engine.preview_load_surface,
            PreviewLoadSurface::StandaloneWindow
        );
        assert!(browser.main_window_shows_preview());

        drop(browser.request_preview());
        drop(browser.sync_right_dock_panels());
        assert!(still_ready(&browser));
        assert!(browser.preview_engine.preview_window.is_none());
        assert_eq!(
            browser.preview_engine.preview_load_surface,
            PreviewLoadSurface::MainWindow
        );
        assert_eq!(browser.preview_engine.preview_shown_path, Some(path));
    }

    /// 面板没显示（栏藏着）时手里的旧内容不算数：空格照常重新加载。
    #[test]
    fn space_reloads_when_the_panel_is_not_showing() {
        let path = PathBuf::from("/workspace/bundle.7z");
        let mut browser = panel_open_browser();
        browser.tab_mut().entries = vec![test_file_entry(&path)].into();
        browser.tab_mut().selected = Some(path.clone());
        browser.preview_engine.preview_shown_path = Some(path.clone());
        browser.preview_engine.preview = Some(PreviewState::Ready(PreviewContent::ToolRequired {
            path,
            tool: file_core::ExternalTool::SevenZip,
        }));
        browser.right_dock.toggle_visible();

        drop(browser.request_preview());
        assert!(!matches!(
            browser.preview_engine.preview,
            Some(PreviewState::Ready(_))
        ));
    }
}
