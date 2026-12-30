//! 右键菜单项的词表:每类菜单的项枚举、全集顺序、展示文案与存储字符串转换。

use crate::model::SearchEntryTypePreset;
use bennu_theme::icons::IconSymbol;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum FileAreaMenuItem {
    Open,
    /// 只给有执行权限的程序、脚本。
    Run,
    /// 只在搜索结果里有意义：打开结果所在的文件夹并选中它。
    OpenContainingFolder,
    /// 解压一组的入口：点它就是智能解压，悬停展开下面几项。
    SmartExtractHere,
    ExtractToArchiveFolder,
    /// 先选文件夹再解压进去。
    ExtractTo,
    /// 完整读一遍，看有没有损坏。
    CheckArchive,
    /// 只给外壳（安装包、电子书、光盘镜像……）：双击交给默认程序，从这里进去看。
    BrowseArchive,
    OpenWith,
    /// 只给当前用户进不去的文件夹：经系统授权以管理员身份打开。
    OpenAsAdministrator,
    /// 只给还没收藏的文件夹：加到侧栏收藏夹最后。
    AddToFavorites,
    Copy,
    Duplicate,
    Move,
    Tools,
    CreateArchive,
    ConvertFormat,
    FileChecksum,
    Paste,
    Rename,
    BatchRename,
    /// 只给启动器（`.desktop`）：改名称、图标、命令。
    EditLauncher,
    EditArticle,
    NewEntry,
    NewFile,
    NewFolder,
    NewFolderFromSelection,
    OpenTerminalHere,
    CopyPath,
    CreateSymlink,
    Delete,
    /// 选中项的标签：子菜单里逐个勾，末尾「编辑标签…」。
    Tags,
    Properties,
    SendToPhone,
    /// 适用于这一批的自定义动作所在的位置：不超过 4 个直接排开，多了收进一个子菜单。
    Actions,
}

pub(crate) const FILE_ENTRY_MENU_ITEMS: [FileAreaMenuItem; 35] = [
    FileAreaMenuItem::Open,
    FileAreaMenuItem::Run,
    FileAreaMenuItem::OpenContainingFolder,
    FileAreaMenuItem::SmartExtractHere,
    FileAreaMenuItem::ExtractToArchiveFolder,
    FileAreaMenuItem::ExtractTo,
    FileAreaMenuItem::CheckArchive,
    FileAreaMenuItem::BrowseArchive,
    FileAreaMenuItem::OpenWith,
    FileAreaMenuItem::AddToFavorites,
    FileAreaMenuItem::OpenAsAdministrator,
    FileAreaMenuItem::Copy,
    FileAreaMenuItem::Duplicate,
    FileAreaMenuItem::Move,
    FileAreaMenuItem::Tools,
    FileAreaMenuItem::CreateArchive,
    FileAreaMenuItem::ConvertFormat,
    FileAreaMenuItem::FileChecksum,
    FileAreaMenuItem::Paste,
    FileAreaMenuItem::Rename,
    FileAreaMenuItem::BatchRename,
    FileAreaMenuItem::EditLauncher,
    FileAreaMenuItem::EditArticle,
    FileAreaMenuItem::NewEntry,
    FileAreaMenuItem::NewFile,
    FileAreaMenuItem::NewFolder,
    FileAreaMenuItem::NewFolderFromSelection,
    FileAreaMenuItem::OpenTerminalHere,
    FileAreaMenuItem::CopyPath,
    FileAreaMenuItem::CreateSymlink,
    FileAreaMenuItem::SendToPhone,
    FileAreaMenuItem::Actions,
    FileAreaMenuItem::Delete,
    FileAreaMenuItem::Tags,
    FileAreaMenuItem::Properties,
];

/// 空白处右键菜单的项全集(条目菜单的子集)。
pub(crate) const FILE_BLANK_MENU_ITEMS: [FileAreaMenuItem; 6] = [
    FileAreaMenuItem::Paste,
    FileAreaMenuItem::NewEntry,
    FileAreaMenuItem::NewFile,
    FileAreaMenuItem::NewFolder,
    FileAreaMenuItem::OpenTerminalHere,
    FileAreaMenuItem::Actions,
];

/// 文件条目菜单、空白处菜单的悬停子菜单分组。锚点行单点执行自身动作(纯触发器除外),
/// 成员渲染进子菜单且保留独立可见性;组是结构常量,不参与存储与排序配置。
pub(crate) struct FileEntryMenuGroupSpec {
    pub(crate) anchor: FileAreaMenuItem,
    pub(crate) members: &'static [FileAreaMenuItem],
}

pub(crate) const FILE_ENTRY_MENU_GROUPS: [FileEntryMenuGroupSpec; 5] = [
    FileEntryMenuGroupSpec {
        anchor: FileAreaMenuItem::SmartExtractHere,
        members: &[
            FileAreaMenuItem::ExtractToArchiveFolder,
            FileAreaMenuItem::ExtractTo,
            FileAreaMenuItem::CheckArchive,
            FileAreaMenuItem::BrowseArchive,
        ],
    },
    FileEntryMenuGroupSpec {
        anchor: FileAreaMenuItem::Copy,
        members: &[FileAreaMenuItem::Duplicate, FileAreaMenuItem::CopyPath],
    },
    FileEntryMenuGroupSpec {
        anchor: FileAreaMenuItem::Tools,
        members: &[
            FileAreaMenuItem::CreateArchive,
            FileAreaMenuItem::ConvertFormat,
            FileAreaMenuItem::FileChecksum,
            FileAreaMenuItem::CreateSymlink,
            FileAreaMenuItem::EditLauncher,
            FileAreaMenuItem::EditArticle,
        ],
    },
    FileEntryMenuGroupSpec {
        anchor: FileAreaMenuItem::Rename,
        members: &[FileAreaMenuItem::BatchRename],
    },
    FileEntryMenuGroupSpec {
        anchor: FileAreaMenuItem::NewEntry,
        members: &[
            FileAreaMenuItem::NewFile,
            FileAreaMenuItem::NewFolder,
            FileAreaMenuItem::NewFolderFromSelection,
        ],
    },
];

/// 成员所属组的锚点;非成员返回 None。
pub(crate) fn file_entry_group_anchor_of(item: FileAreaMenuItem) -> Option<FileAreaMenuItem> {
    FILE_ENTRY_MENU_GROUPS
        .iter()
        .find(|group| group.members.contains(&item))
        .map(|group| group.anchor)
}

/// 锚点对应的组;非锚点返回 None。
pub(crate) fn file_entry_group_of(
    anchor: FileAreaMenuItem,
) -> Option<&'static FileEntryMenuGroupSpec> {
    FILE_ENTRY_MENU_GROUPS
        .iter()
        .find(|group| group.anchor == anchor)
}

impl FileAreaMenuItem {
    pub(crate) fn label(self) -> String {
        match self {
            Self::Open => tr!("Open"),
            Self::Run => tr!("Run"),
            Self::OpenContainingFolder => tr!("Open Containing Folder"),
            Self::SmartExtractHere => tr!("Smart Extract Here"),
            Self::ExtractToArchiveFolder => tr!("Extract to Archive Folder"),
            Self::ExtractTo => tr!("Extract To..."),
            Self::CheckArchive => tr!("Check Archive"),
            Self::BrowseArchive => tr!("Browse Archive Contents"),
            Self::OpenWith => tr!("Open with"),
            Self::OpenAsAdministrator => tr!("Open as Administrator"),
            Self::AddToFavorites => tr!("Add to Favorites"),
            Self::Copy => tr!("Copy"),
            Self::Duplicate => tr!("Duplicate"),
            Self::Move => tr!("Move"),
            Self::Tools => tr!("Tools"),
            Self::CreateArchive => tr!("Create Archive..."),
            Self::ConvertFormat => tr!("Convert Format..."),
            Self::FileChecksum => tr!("File Checksum..."),
            Self::Paste => tr!("Paste"),
            Self::Rename => tr!("Rename"),
            Self::BatchRename => tr!("Batch Rename..."),
            Self::EditLauncher => tr!("Edit Launcher..."),
            Self::EditArticle => tr!("Edit Markdown"),
            Self::NewEntry => tr!("New..."),
            Self::NewFile => tr!("New File"),
            Self::NewFolder => tr!("New Folder"),
            Self::NewFolderFromSelection => tr!("New Folder with Selection"),
            Self::OpenTerminalHere => tr!("Open Terminal Here"),
            Self::CopyPath => tr!("Copy Path"),
            Self::CreateSymlink => tr!("Create Symbolic Link"),
            Self::Delete => tr!("Delete"),
            Self::Tags => tr!("Tags"),
            Self::Properties => tr!("Properties"),
            Self::SendToPhone => tr!("Send to Phone"),
            Self::Actions => tr!("Actions"),
        }
    }

    /// 放在横按钮上时写的短一些的名字：一格只有四五个字宽，菜单里那一行的整句放不下。没有的照 [`Self::label`]。
    pub(crate) fn button_name(self) -> Option<String> {
        match self {
            Self::SmartExtractHere => Some(tr!("Smart Extract")),
            Self::OpenTerminalHere => Some(tr!("Terminal")),
            _ => None,
        }
    }

    pub(super) fn config_value(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Run => "run",
            Self::OpenContainingFolder => "open_containing_folder",
            Self::SmartExtractHere => "smart_extract_here",
            Self::ExtractToArchiveFolder => "extract_to_archive_folder",
            Self::ExtractTo => "extract_to",
            Self::CheckArchive => "check_archive",
            Self::BrowseArchive => "browse_archive",
            Self::OpenWith => "open_with",
            Self::OpenAsAdministrator => "open_as_administrator",
            Self::AddToFavorites => "add_to_favorites",
            Self::Copy => "copy",
            Self::Duplicate => "duplicate",
            Self::Move => "move",
            Self::Tools => "tools",
            Self::CreateArchive => "create_archive",
            Self::ConvertFormat => "convert_format",
            Self::FileChecksum => "file_checksum",
            Self::Paste => "paste",
            Self::Rename => "rename",
            Self::BatchRename => "batch_rename",
            Self::EditLauncher => "edit_launcher",
            Self::EditArticle => "edit_markdown",
            Self::NewEntry => "new_entry",
            Self::NewFile => "new_file",
            Self::NewFolder => "new_folder",
            Self::NewFolderFromSelection => "new_folder_from_selection",
            Self::OpenTerminalHere => "open_terminal_here",
            Self::CopyPath => "copy_path",
            Self::CreateSymlink => "create_symlink",
            Self::Delete => "delete",
            Self::Tags => "tags",
            Self::Properties => "properties",
            Self::SendToPhone => "send_to_phone",
            Self::Actions => "actions",
        }
    }

    pub(super) fn from_config_value(value: &str) -> Option<Self> {
        Some(match value {
            "open" => Self::Open,
            "run" => Self::Run,
            "open_containing_folder" => Self::OpenContainingFolder,
            "smart_extract_here" => Self::SmartExtractHere,
            "extract_to_archive_folder" => Self::ExtractToArchiveFolder,
            "extract_to" => Self::ExtractTo,
            "check_archive" => Self::CheckArchive,
            "browse_archive" => Self::BrowseArchive,
            "open_with" => Self::OpenWith,
            "open_as_administrator" => Self::OpenAsAdministrator,
            "add_to_favorites" => Self::AddToFavorites,
            "copy" => Self::Copy,
            "duplicate" => Self::Duplicate,
            "move" => Self::Move,
            "tools" => Self::Tools,
            "create_archive" => Self::CreateArchive,
            "convert_format" => Self::ConvertFormat,
            "file_checksum" => Self::FileChecksum,
            "paste" => Self::Paste,
            "rename" => Self::Rename,
            "batch_rename" => Self::BatchRename,
            "edit_launcher" => Self::EditLauncher,
            "edit_markdown" => Self::EditArticle,
            "new_entry" => Self::NewEntry,
            "new_file" => Self::NewFile,
            "new_folder" => Self::NewFolder,
            "new_folder_from_selection" => Self::NewFolderFromSelection,
            "open_terminal_here" => Self::OpenTerminalHere,
            "copy_path" => Self::CopyPath,
            "create_symlink" => Self::CreateSymlink,
            "delete" => Self::Delete,
            "tags" => Self::Tags,
            "properties" => Self::Properties,
            "send_to_phone" => Self::SendToPhone,
            "actions" => Self::Actions,
            _ => return None,
        })
    }

    /// 纯触发器锚点:自身无动作,单点仅展开子菜单(成员空时整行省略)。
    pub(crate) fn is_pure_trigger(self) -> bool {
        matches!(self, Self::Tools | Self::NewEntry)
    }

    /// 能不能放到最上面那排横按钮里：点了就做一件事的才行，只展开子菜单的、排出来是好几行的（标签、动作）不行。
    pub(crate) fn can_be_a_button(self) -> bool {
        !self.is_pure_trigger() && !matches!(self, Self::Tags | Self::Actions)
    }

    /// 与 floating_panels 菜单渲染使用的图标保持一致。
    pub(crate) fn icon(self) -> IconSymbol {
        match self {
            Self::Open => IconSymbol::Folder,
            Self::OpenContainingFolder => IconSymbol::FolderOpen,
            Self::SmartExtractHere | Self::ExtractToArchiveFolder => IconSymbol::FileArchive,
            Self::ExtractTo => IconSymbol::FolderOpen,
            Self::CheckArchive => IconSymbol::Check,
            Self::BrowseArchive => IconSymbol::Eye,
            Self::OpenWith => IconSymbol::Monitor,
            Self::OpenAsAdministrator => IconSymbol::Lock,
            Self::AddToFavorites => IconSymbol::Bookmark,
            Self::Copy => IconSymbol::Copy,
            Self::Duplicate => IconSymbol::CopyPlus,
            Self::Paste => IconSymbol::ClipboardPaste,
            Self::Move => IconSymbol::Scissors,
            Self::Tools | Self::EditLauncher => IconSymbol::Settings,
            Self::CreateArchive => IconSymbol::FileArchive,
            Self::ConvertFormat => IconSymbol::FileImage,
            Self::FileChecksum => IconSymbol::Hash,
            Self::Rename | Self::BatchRename | Self::EditArticle => IconSymbol::Pencil,
            Self::NewEntry => IconSymbol::File,
            Self::NewFile => IconSymbol::FilePlus,
            Self::NewFolder => IconSymbol::FolderPlus,
            Self::NewFolderFromSelection => IconSymbol::Folder,
            Self::OpenTerminalHere => IconSymbol::Terminal,
            Self::CopyPath => IconSymbol::List,
            Self::CreateSymlink => IconSymbol::Link,
            Self::SendToPhone => IconSymbol::Download,
            Self::Run | Self::Actions => IconSymbol::Play,
            Self::Delete => IconSymbol::Trash,
            Self::Tags => IconSymbol::Tag,
            Self::Properties => IconSymbol::FileText,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrashMenuItem {
    Restore,
    DeletePermanently,
    Properties,
    EmptyTrash,
}

pub(crate) const TRASH_MENU_ITEMS: [TrashMenuItem; 4] = [
    TrashMenuItem::Restore,
    TrashMenuItem::DeletePermanently,
    TrashMenuItem::Properties,
    TrashMenuItem::EmptyTrash,
];

impl TrashMenuItem {
    pub(crate) fn label(self) -> String {
        match self {
            Self::Restore => tr!("Restore"),
            Self::DeletePermanently => tr!("Delete Permanently"),
            Self::Properties => tr!("Properties"),
            Self::EmptyTrash => tr!("Empty Trash"),
        }
    }

    pub(super) fn config_value(self) -> &'static str {
        match self {
            Self::Restore => "restore",
            Self::DeletePermanently => "delete_permanently",
            Self::Properties => "properties",
            Self::EmptyTrash => "empty_trash",
        }
    }

    pub(super) fn from_config_value(value: &str) -> Option<Self> {
        Some(match value {
            "restore" => Self::Restore,
            "delete_permanently" => Self::DeletePermanently,
            "properties" => Self::Properties,
            "empty_trash" => Self::EmptyTrash,
            _ => return None,
        })
    }

    pub(crate) fn icon(self) -> IconSymbol {
        match self {
            Self::Restore => IconSymbol::ArrowLeft,
            Self::DeletePermanently | Self::EmptyTrash => IconSymbol::Trash,
            Self::Properties => IconSymbol::FileText,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BookmarkMenuItem {
    RemoveFromFavorites,
}

pub(crate) const BOOKMARK_MENU_ITEMS: [BookmarkMenuItem; 1] =
    [BookmarkMenuItem::RemoveFromFavorites];

impl BookmarkMenuItem {
    pub(crate) fn label(self) -> String {
        match self {
            Self::RemoveFromFavorites => tr!("Remove from Favorites"),
        }
    }

    pub(super) fn config_value(self) -> &'static str {
        match self {
            Self::RemoveFromFavorites => "remove_from_favorites",
        }
    }

    pub(super) fn from_config_value(value: &str) -> Option<Self> {
        Some(match value {
            "remove_from_favorites" => Self::RemoveFromFavorites,
            _ => return None,
        })
    }

    pub(crate) fn icon(self) -> IconSymbol {
        IconSymbol::Trash
    }
}

/// 侧栏设备菜单与网络连接菜单的项就是现有动作枚举,这里只提供存储字符串转换。
pub(crate) mod device_action_config_values {
    use crate::sidebar_devices::SidebarDeviceAction;

    pub(crate) fn device_config_value(action: SidebarDeviceAction) -> &'static str {
        match action {
            SidebarDeviceAction::Unlock => "unlock",
            SidebarDeviceAction::Mount => "mount",
            SidebarDeviceAction::Unmount => "unmount",
            SidebarDeviceAction::Eject => "eject",
        }
    }

    pub(crate) fn device_from_config_value(value: &str) -> Option<SidebarDeviceAction> {
        Some(match value {
            "unlock" => SidebarDeviceAction::Unlock,
            "mount" => SidebarDeviceAction::Mount,
            "unmount" => SidebarDeviceAction::Unmount,
            "eject" => SidebarDeviceAction::Eject,
            _ => return None,
        })
    }

    pub(crate) const DEVICE_MENU_ITEMS: [SidebarDeviceAction; 4] = [
        SidebarDeviceAction::Unlock,
        SidebarDeviceAction::Mount,
        SidebarDeviceAction::Unmount,
        SidebarDeviceAction::Eject,
    ];
}

pub(crate) mod network_action_config_values {
    use crate::network_connections::SidebarNetworkConnectionAction;
    use bennu_theme::icons::IconSymbol;

    pub(crate) fn network_config_value(action: SidebarNetworkConnectionAction) -> &'static str {
        match action {
            SidebarNetworkConnectionAction::Connect => "connect",
            SidebarNetworkConnectionAction::Disconnect => "disconnect",
            SidebarNetworkConnectionAction::Edit => "edit",
            SidebarNetworkConnectionAction::Remove => "remove",
        }
    }

    pub(crate) fn network_from_config_value(value: &str) -> Option<SidebarNetworkConnectionAction> {
        Some(match value {
            "connect" => SidebarNetworkConnectionAction::Connect,
            "disconnect" => SidebarNetworkConnectionAction::Disconnect,
            "edit" => SidebarNetworkConnectionAction::Edit,
            "remove" => SidebarNetworkConnectionAction::Remove,
            _ => return None,
        })
    }

    pub(crate) fn network_icon(action: SidebarNetworkConnectionAction) -> IconSymbol {
        match action {
            SidebarNetworkConnectionAction::Connect => IconSymbol::Link,
            SidebarNetworkConnectionAction::Disconnect => IconSymbol::Close,
            SidebarNetworkConnectionAction::Edit => IconSymbol::Pencil,
            SidebarNetworkConnectionAction::Remove => IconSymbol::Trash,
        }
    }

    pub(crate) const NETWORK_MENU_ITEMS: [SidebarNetworkConnectionAction; 4] = [
        SidebarNetworkConnectionAction::Connect,
        SidebarNetworkConnectionAction::Disconnect,
        SidebarNetworkConnectionAction::Edit,
        SidebarNetworkConnectionAction::Remove,
    ];
}

pub(super) fn search_entry_type_config_value(preset: SearchEntryTypePreset) -> &'static str {
    match preset {
        SearchEntryTypePreset::Spreadsheets => "spreadsheets",
        SearchEntryTypePreset::Video => "video",
        SearchEntryTypePreset::Images => "images",
        SearchEntryTypePreset::Text => "text",
        SearchEntryTypePreset::Documents => "documents",
        SearchEntryTypePreset::Folders => "folders",
        SearchEntryTypePreset::Audio => "audio",
        SearchEntryTypePreset::Pdf => "pdf",
        SearchEntryTypePreset::Files => "files",
        SearchEntryTypePreset::Archives => "archives",
        SearchEntryTypePreset::Links => "links",
    }
}

pub(super) fn search_entry_type_from_config_value(value: &str) -> Option<SearchEntryTypePreset> {
    Some(match value {
        "spreadsheets" => SearchEntryTypePreset::Spreadsheets,
        "video" => SearchEntryTypePreset::Video,
        "images" => SearchEntryTypePreset::Images,
        "text" => SearchEntryTypePreset::Text,
        "documents" => SearchEntryTypePreset::Documents,
        "folders" => SearchEntryTypePreset::Folders,
        "audio" => SearchEntryTypePreset::Audio,
        "pdf" => SearchEntryTypePreset::Pdf,
        "files" => SearchEntryTypePreset::Files,
        "archives" => SearchEntryTypePreset::Archives,
        "links" => SearchEntryTypePreset::Links,
        _ => return None,
    })
}
