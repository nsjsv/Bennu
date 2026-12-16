//! 设置窗口要显示的东西：主窗口每次 `update` 完从自己的状态里取一份，克隆过去（设置窗口在别的线程上，
//! 拿不到主窗口的状态）。只取正在看的那一页要显示的值；一样就不交，设置窗口不醒。

use bennu_theme::icons::IconSymbol;
use tondo_ui::Element;

use super::about::{AboutPage, LogsPage};
use super::action_editor::EditorPage;
use super::actions::ActionsPage;
use super::app::SettingsApp;
use super::appearance::AppearancePage;
use super::confirm::Confirmation;
use super::context_menus::ContextMenusPage;
use super::display::DisplayPage;
use super::general::GeneralPage;
use super::index::IndexPage;
use super::preview::PreviewPage;
use super::search::SearchPage;
use super::shortcuts::ShortcutsPage;
use super::transfer::TransferPage;
use crate::app::FileBrowser;
use crate::model::{SettingsCategory, SettingsSubpage, WindowControlKind, WindowControlSide};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SettingsSnapshot {
    /// 深色：跟着 Bennu 的深浅设置（跟随系统时跟系统）。
    pub(super) dark: bool,
    /// 跟着「界面字号」整体放大几倍，和主窗口一样。
    pub(super) zoom: f32,
    /// 关闭按钮放哪边：设置窗口顶上的关闭跟着「窗口控制」放。
    pub(super) close_side: WindowControlSide,
    pub(super) category: SettingsCategory,
    /// 开着二级页（日志、编辑一个动作）时它的名字：顶上一条换成返回和它。
    pub(super) subpage: Option<String>,
    pub(super) page: Page,
    /// 开着的确认框问的是什么。
    pub(super) confirming: Option<Confirmation>,
}

/// 正在看的那一页。
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Page {
    General(GeneralPage),
    Appearance(AppearancePage),
    Display(DisplayPage),
    Preview(PreviewPage),
    ContextMenus(ContextMenusPage),
    Shortcuts(ShortcutsPage),
    Actions(ActionsPage),
    ActionEditor(Box<EditorPage>),
    Search(SearchPage),
    Index(IndexPage),
    Transfer(TransferPage),
    About(AboutPage),
    Logs(LogsPage),
}

impl SettingsSnapshot {
    #[cfg(test)]
    pub(super) fn empty() -> Self {
        Self {
            dark: false,
            zoom: 1.0,
            close_side: WindowControlSide::Right,
            category: SettingsCategory::About,
            subpage: None,
            page: Page::About(AboutPage::default()),
            confirming: None,
        }
    }

    pub(crate) fn of(browser: &FileBrowser) -> Self {
        let category = browser.selected_settings_category;
        let (subpage, page) = match (category, &browser.settings_subpage) {
            (SettingsCategory::About, Some(SettingsSubpage::Logs)) => {
                (Some(tr!("Logs")), Page::Logs(LogsPage::of(browser)))
            }
            (SettingsCategory::Actions, Some(SettingsSubpage::ActionEditor(editor))) => {
                let name = editor.draft.name.trim();
                let title = match name.is_empty() {
                    true => tr!("New Action"),
                    false => name.to_owned(),
                };
                (
                    Some(title),
                    Page::ActionEditor(Box::new(EditorPage::of(browser, editor))),
                )
            }
            _ => (None, Page::of(browser, category)),
        };
        Self {
            dark: browser.is_dark(),
            zoom: browser.interface_scale(),
            close_side: browser
                .user_config()
                .window_controls
                .placement(WindowControlKind::Close)
                .side(),
            category,
            subpage,
            page,
            confirming: Confirmation::of(browser),
        }
    }
}

impl Page {
    fn of(browser: &FileBrowser, category: SettingsCategory) -> Self {
        match category {
            SettingsCategory::General => Page::General(GeneralPage::of(browser)),
            SettingsCategory::Appearance => Page::Appearance(AppearancePage::of(browser)),
            SettingsCategory::View => Page::Display(DisplayPage::of(browser)),
            SettingsCategory::Preview => Page::Preview(PreviewPage::of(browser)),
            SettingsCategory::ContextMenu => Page::ContextMenus(ContextMenusPage::of(browser)),
            SettingsCategory::Shortcuts => Page::Shortcuts(ShortcutsPage::of(browser)),
            SettingsCategory::Actions => Page::Actions(ActionsPage::of(browser)),
            SettingsCategory::Search => Page::Search(SearchPage::of(browser)),
            SettingsCategory::Index => Page::Index(IndexPage::of(browser)),
            SettingsCategory::Transfer => Page::Transfer(TransferPage::of(browser)),
            SettingsCategory::About => Page::About(AboutPage::of(browser)),
        }
    }

    pub(super) fn view(&self, app: &SettingsApp) -> Element<SettingsApp> {
        match self {
            Page::General(page) => page.view(app),
            Page::Appearance(page) => page.view(app),
            Page::Display(page) => page.view(app),
            Page::Preview(page) => page.view(app),
            Page::ContextMenus(page) => page.view(app),
            Page::Shortcuts(page) => page.view(app),
            Page::Actions(page) => page.view(app),
            Page::ActionEditor(page) => page.view(app),
            Page::Search(page) => page.view(app),
            Page::Index(page) => page.view(app),
            Page::Transfer(page) => page.view(app),
            Page::About(page) => page.view(app),
            Page::Logs(page) => page.view(app),
        }
    }

    /// 这一页另外要的线条图标（右键菜单里各项的图标）。
    pub(super) fn symbols(&self) -> Vec<IconSymbol> {
        match self {
            Page::ContextMenus(page) => page.symbols().collect(),
            _ => Vec::new(),
        }
    }
}
