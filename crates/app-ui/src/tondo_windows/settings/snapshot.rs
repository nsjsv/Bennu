//! 设置窗口要显示的东西：只取正在看的那一页要显示的值，别的页的值变了不交、设置窗口不醒。

use tondo_ui::Element;

use super::about::{AboutPage, LogsPage};
use super::action_editor::EditorPage;
use super::actions::ActionsPage;
use super::appearance::AppearancePage;
use super::confirm::Confirmation;
use super::context_menus::ContextMenusPage;
use super::display::DisplayPage;
use super::general::GeneralPage;
use super::index::IndexPage;
use super::names::SoughtSetting;
use super::preview::PreviewPage;
use super::search::SearchPage;
use super::shortcuts::ShortcutsPage;
use super::tags::TagsPage;
use super::transfer::TransferPage;
use super::SettingsWindow;
use crate::app::tags::TagNamingTarget;
use crate::app::FileBrowser;
use crate::model::{ContextMenuSettingsPage, SettingsCategory, SettingsSubpage};
use crate::tondo_windows::app::WindowsApp;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SettingsSnapshot {
    /// 一开始多大（放大前的逻辑像素）。
    pub(in crate::tondo_windows) size: (u32, u32),
    pub(super) category: SettingsCategory,
    /// 开着二级页（日志、编辑一个动作）时它的名字：顶上一条换成返回和它。
    pub(super) subpage: Option<String>,
    pub(super) page: Page,
    /// 搜到了、跳过去的那一处。
    pub(in crate::tondo_windows) sought: Option<SoughtSetting>,
    /// 有新版本还没在「关于」里看过：分类栏的「关于」上一个小圆点。
    pub(super) unseen_release: bool,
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
    Tags(TagsPage),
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
    pub(crate) fn of(browser: &FileBrowser, window: &SettingsWindow) -> Self {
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
            size: window.size(),
            category,
            subpage,
            page,
            sought: browser.sought_setting.clone(),
            unseen_release: browser.unseen_release().is_some(),
            confirming: Confirmation::of(browser),
        }
    }
}

impl SettingsSnapshot {
    /// 「标签」一页里正给谁打名字。
    pub(in crate::tondo_windows) fn tag_named(&self) -> Option<&TagNamingTarget> {
        let Page::Tags(page) = &self.page else {
            return None;
        };
        page.naming()
    }

    /// 「右键菜单」一页里正摆着哪个菜单。
    pub(in crate::tondo_windows) fn menu_laid_out(&self) -> Option<ContextMenuSettingsPage> {
        match &self.page {
            Page::ContextMenus(page) => Some(page.menu()),
            _ => None,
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
            SettingsCategory::Tags => Page::Tags(TagsPage::of(browser)),
            SettingsCategory::ContextMenu => Page::ContextMenus(ContextMenusPage::of(browser)),
            SettingsCategory::Shortcuts => Page::Shortcuts(ShortcutsPage::of(browser)),
            SettingsCategory::Actions => Page::Actions(ActionsPage::of(browser)),
            SettingsCategory::Search => Page::Search(SearchPage::of(browser)),
            SettingsCategory::Index => Page::Index(IndexPage::of(browser)),
            SettingsCategory::Transfer => Page::Transfer(TransferPage::of(browser)),
            SettingsCategory::About => Page::About(AboutPage::of(browser)),
        }
    }

    pub(super) fn view(&self, app: &WindowsApp) -> Element<WindowsApp> {
        match self {
            Page::General(page) => page.view(app),
            Page::Appearance(page) => page.view(app),
            Page::Display(page) => page.view(app),
            Page::Preview(page) => page.view(app),
            Page::Tags(page) => page.view(app),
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
}
