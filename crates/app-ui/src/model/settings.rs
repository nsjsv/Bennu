use bennu_theme::icons::IconSymbol;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingsCategory {
    General,
    Appearance,
    View,
    Preview,
    Tags,
    ContextMenu,
    Actions,
    Search,
    Index,
    Transfer,
    Shortcuts,
    About,
}

impl SettingsCategory {
    pub(crate) const ALL: [Self; 12] = [
        Self::General,
        Self::Appearance,
        Self::View,
        Self::Preview,
        Self::Tags,
        Self::ContextMenu,
        Self::Actions,
        Self::Search,
        Self::Index,
        Self::Transfer,
        Self::Shortcuts,
        Self::About,
    ];

    pub(crate) fn label(self) -> String {
        match self {
            Self::General => tr!("General"),
            Self::Appearance => tr!("Appearance"),
            Self::View => tr!("View"),
            Self::Preview => tr!("Preview"),
            Self::Tags => tr!("Tags"),
            Self::ContextMenu => tr!("Context menus"),
            Self::Actions => tr!("Actions"),
            Self::Search => tr!("Search"),
            Self::Index => tr!("Index"),
            Self::Transfer => tr!("Transfer"),
            Self::Shortcuts => tr!("Shortcuts"),
            Self::About => tr!("About"),
        }
    }

    pub(crate) fn icon(self) -> IconSymbol {
        match self {
            Self::General => IconSymbol::Settings,
            Self::Appearance => IconSymbol::Palette,
            Self::View => IconSymbol::Grid,
            Self::Preview => IconSymbol::Eye,
            Self::Tags => IconSymbol::Tag,
            Self::ContextMenu => IconSymbol::Menu,
            Self::Actions => IconSymbol::Play,
            Self::Search => IconSymbol::Search,
            Self::Index => IconSymbol::Database,
            Self::Transfer => IconSymbol::Send,
            Self::Shortcuts => IconSymbol::Keyboard,
            Self::About => IconSymbol::Info,
        }
    }
}

/// 设置里等着确认的恢复默认：确认框开着时记着是哪一个，确认、取消都不用再带上它。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingsReset {
    /// 预览里某一类的后缀（按 `PreviewFileSizeKind::ALL` 第几类）。
    PreviewExtensions(usize),
    /// 某一个右键菜单的顺序和显示哪些。
    ContextMenu(crate::model::ContextMenuSettingsPage),
}

/// 设置详情区的二级页面；一级仍是 SettingsCategory 分类页。二级页自己的状态放在这里，
/// “在哪一页”和“那一页的状态”只有一个主人。
#[derive(Debug, Clone)]
pub(crate) enum SettingsSubpage {
    /// “关于”分类下的日志。
    Logs,
    /// “动作”分类下编辑一个动作。
    ActionEditor(Box<crate::actions::editor::ActionEditor>),
}
