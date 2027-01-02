#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconSymbol {
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    /// 链接角标：指着别处的东西。
    ArrowUpRight,
    Bookmark,
    Check,
    ChevronRight,
    Close,
    Columns,
    /// 两列，每列几行短的。
    ListColumns,
    Copy,
    Download,
    Eye,
    EyeOff,
    File,
    FileArchive,
    FileAudio,
    FileCode,
    FileDatabase,
    FileExecutable,
    FileFont,
    FileImage,
    FilePresentation,
    FileSpreadsheet,
    FileText,
    FileVideo,
    /// 光盘、硬盘、虚拟机磁盘映像。
    DiskImage,
    Folder,
    FolderOpen,
    FolderPlus,
    Grid,
    /// 左边一块图标，右边两行字。
    Tiles,
    /// 一行一行高的。
    WideRows,
    /// 上面一张大的，底下一排小的。
    Gallery,
    Ghost,
    GhostX,
    GripVertical,
    HardDrive,
    /// 搜索索引。
    Database,
    Hash,
    /// 传输记录（带指针的逆时针箭头）。
    History,
    House,
    /// 锁着的加密分区。
    Lock,
    Link,
    List,
    Minus,
    Monitor,
    Music,
    /// 局域网。
    Network,
    Pause,
    PanelRight,
    Pencil,
    Pin,
    Play,
    /// 实心的播放、暂停：强调色圆钮上的大图标用，描边的在大块底上显得空。
    PlayFilled,
    PauseFilled,
    Plus,
    /// 二维码：让手机扫码传文件过来。
    QrCode,
    Refresh,
    Regex,
    RestoreWindow,
    /// 恢复默认（逆时针箭头）。
    RotateCcw,
    Search,
    Tag,
    Scissors,
    Send,
    Settings,
    Smartphone,
    Square,
    Star,
    /// 实心星：收藏了的设备。
    StarSolid,
    Terminal,
    Trash,
    TriangleAlert,
    Video,
    Volume2,
    /// 音频播完模式：放完停（→|）、单曲循环、接着放下一首。
    StopAfterTrack,
    Repeat1,
    SkipForward,
    Captions,
    AudioLines,
    Info,
    ZoomIn,
    ZoomOut,
    /// 图片适应窗口（四角括号）。
    Maximize,
    Palette,
    Keyboard,
    Menu,
    TextCursorInput,
    FileSearch,
    SquareArrowOutUpRight,
    ExternalLink,
    FilePlus,
    FolderInput,
    ClipboardPaste,
    CopyPlus,
    ClipboardType,
    FileX,
    Undo,
    Redo,
    Ellipsis,
    CheckCheck,
    FlipHorizontal,
    CopyCheck,
    SquarePlus,
    SquareX,
    SquareArrowRight,
    SquareArrowLeft,
    ArrowLeftToLine,
    ArrowRightToLine,
    AppWindow,
    SplitHorizontal,
    ArrowLeftRight,
    Compare,
    ArrowUpDown,
    Files,
    MoveRight,
    Scan,
    ScanEye,
    BadgeInfo,
    ListChecks,
    FolderTree,
    Zap,
    SquareTerminal,
    PanelLeft,
    Command,
    TextSearch,
    ChevronsRight,
    Sigma,
    SeparatorVertical,
    MoveHorizontal,
    /// 书架：放东西的托盘。
    Inbox,
}

impl IconSymbol {

    pub fn bytes(self) -> &'static [u8] {
        match self {
            Self::ArrowDown => include_bytes!("../assets/icons/lucide/arrow-down.svg"),
            Self::ArrowLeft => include_bytes!("../assets/icons/lucide/arrow-left.svg"),
            Self::ArrowRight => include_bytes!("../assets/icons/lucide/arrow-right.svg"),
            Self::ArrowUp => include_bytes!("../assets/icons/lucide/arrow-up.svg"),
            Self::ArrowUpRight => include_bytes!("../assets/icons/lucide/arrow-up-right.svg"),
            Self::Bookmark => include_bytes!("../assets/icons/lucide/bookmark.svg"),
            Self::Check => include_bytes!("../assets/icons/lucide/check.svg"),
            Self::ChevronRight => CHEVRON_RIGHT_ICON,
            Self::Close => CLOSE_ICON,
            Self::Columns => COLUMNS_ICON,
            Self::ListColumns => LIST_COLUMNS_ICON,
            Self::Copy => include_bytes!("../assets/icons/lucide/copy.svg"),
            Self::Download => include_bytes!("../assets/icons/lucide/download.svg"),
            Self::Eye => include_bytes!("../assets/icons/lucide/eye.svg"),
            Self::EyeOff => include_bytes!("../assets/icons/lucide/eye-off.svg"),
            Self::File => include_bytes!("../assets/icons/lucide/file.svg"),
            Self::FileArchive => include_bytes!("../assets/icons/lucide/file-archive.svg"),
            Self::FileCode => include_bytes!("../assets/icons/lucide/file-code.svg"),
            Self::FileImage => include_bytes!("../assets/icons/lucide/file-image.svg"),
            Self::FileAudio => include_bytes!("../assets/icons/lucide/file-music.svg"),
            Self::FileDatabase => include_bytes!("../assets/icons/lucide/file-database.svg"),
            Self::FileExecutable => include_bytes!("../assets/icons/lucide/file-cog.svg"),
            Self::FileFont => include_bytes!("../assets/icons/lucide/file-type.svg"),
            Self::FilePresentation => include_bytes!("../assets/icons/lucide/presentation.svg"),
            Self::FileSpreadsheet => include_bytes!("../assets/icons/lucide/file-spreadsheet.svg"),
            Self::FileVideo => include_bytes!("../assets/icons/lucide/file-play.svg"),
            Self::DiskImage => include_bytes!("../assets/icons/lucide/disc.svg"),
            Self::FileText => include_bytes!("../assets/icons/lucide/file-text.svg"),
            Self::Folder => include_bytes!("../assets/icons/lucide/folder.svg"),
            Self::FolderOpen => include_bytes!("../assets/icons/lucide/folder-open.svg"),
            Self::FolderPlus => include_bytes!("../assets/icons/lucide/folder-plus.svg"),
            Self::Grid => GRID_ICON,
            Self::Tiles => include_bytes!("../assets/icons/lucide/layout-list.svg"),
            Self::WideRows => {
                include_bytes!("../assets/icons/lucide/stretch-horizontal.svg")
            }
            Self::Gallery => include_bytes!("../assets/icons/lucide/gallery-thumbnails.svg"),
            Self::Ghost => include_bytes!("../assets/icons/lucide/ghost.svg"),
            Self::GhostX => include_bytes!("../assets/icons/lucide/ghost-x.svg"),
            Self::GripVertical => include_bytes!("../assets/icons/lucide/grip-vertical.svg"),
            Self::HardDrive => HARD_DRIVE_ICON,
            Self::Database => DATABASE_ICON,
            Self::Hash => include_bytes!("../assets/icons/lucide/hash.svg"),
            Self::History => include_bytes!("../assets/icons/lucide/history.svg"),
            Self::House => include_bytes!("../assets/icons/lucide/house.svg"),
            Self::Lock => include_bytes!("../assets/icons/lucide/lock.svg"),
            Self::Link => include_bytes!("../assets/icons/lucide/link.svg"),
            Self::RotateCcw => include_bytes!("../assets/icons/lucide/rotate-ccw.svg"),
            Self::List => LIST_ICON,
            Self::Minus => MINUS_ICON,
            Self::Monitor => include_bytes!("../assets/icons/lucide/monitor.svg"),
            Self::Music => include_bytes!("../assets/icons/lucide/music.svg"),
            Self::Network => include_bytes!("../assets/icons/lucide/network.svg"),
            Self::PanelRight => include_bytes!("../assets/icons/lucide/panel-right.svg"),
            Self::Pause => PAUSE_ICON,
            Self::Pencil => include_bytes!("../assets/icons/lucide/pencil.svg"),
            Self::Pin => include_bytes!("../assets/icons/lucide/pin.svg"),
            Self::Play => PLAY_ICON,
            Self::PlayFilled => PLAY_FILLED_ICON,
            Self::PauseFilled => PAUSE_FILLED_ICON,
            Self::Plus => include_bytes!("../assets/icons/lucide/plus.svg"),
            Self::QrCode => include_bytes!("../assets/icons/lucide/qr-code.svg"),
            Self::Refresh => REFRESH_ICON,
            Self::Regex => include_bytes!("../assets/icons/lucide/regex.svg"),
            Self::RestoreWindow => include_bytes!("../assets/icons/lucide/copy.svg"),
            Self::Search => include_bytes!("../assets/icons/lucide/search.svg"),
            Self::Tag => include_bytes!("../assets/icons/lucide/tag.svg"),
            Self::Scissors => include_bytes!("../assets/icons/lucide/scissors.svg"),
            Self::Send => include_bytes!("../assets/icons/lucide/send.svg"),
            Self::Settings => SETTINGS_ICON,
            Self::Smartphone => include_bytes!("../assets/icons/lucide/smartphone.svg"),
            Self::Square => SQUARE_ICON,
            Self::Star => include_bytes!("../assets/icons/lucide/star.svg"),
            Self::StarSolid => include_bytes!("../assets/icons/solid/star.svg"),
            Self::Terminal => TERMINAL_ICON,
            Self::Trash => include_bytes!("../assets/icons/lucide/trash-2.svg"),
            Self::TriangleAlert => include_bytes!("../assets/icons/lucide/triangle-alert.svg"),
            Self::Video => include_bytes!("../assets/icons/lucide/video.svg"),
            Self::Volume2 => VOLUME_2_ICON,
            Self::StopAfterTrack => ARROW_RIGHT_TO_LINE_ICON,
            Self::Repeat1 => REPEAT_1_ICON,
            Self::SkipForward => SKIP_FORWARD_ICON,
            Self::Captions => include_bytes!("../assets/icons/lucide/captions.svg"),
            Self::AudioLines => include_bytes!("../assets/icons/lucide/audio-lines.svg"),
            Self::Info => include_bytes!("../assets/icons/lucide/info.svg"),
            Self::ZoomIn => include_bytes!("../assets/icons/lucide/zoom-in.svg"),
            Self::ZoomOut => include_bytes!("../assets/icons/lucide/zoom-out.svg"),
            Self::Maximize => include_bytes!("../assets/icons/lucide/maximize.svg"),
            Self::Palette => include_bytes!("../assets/icons/lucide/palette.svg"),
            Self::Keyboard => include_bytes!("../assets/icons/lucide/keyboard.svg"),
            Self::Menu => include_bytes!("../assets/icons/lucide/menu.svg"),
            Self::TextCursorInput => include_bytes!("../assets/icons/lucide/text-cursor-input.svg"),
            Self::FileSearch => include_bytes!("../assets/icons/lucide/file-search.svg"),
            Self::SquareArrowOutUpRight => {
                include_bytes!("../assets/icons/lucide/square-arrow-out-up-right.svg")
            }
            Self::ExternalLink => include_bytes!("../assets/icons/lucide/external-link.svg"),
            Self::FilePlus => include_bytes!("../assets/icons/lucide/file-plus.svg"),
            Self::FolderInput => include_bytes!("../assets/icons/lucide/folder-input.svg"),
            Self::ClipboardPaste => include_bytes!("../assets/icons/lucide/clipboard-paste.svg"),
            Self::CopyPlus => include_bytes!("../assets/icons/lucide/copy-plus.svg"),
            Self::ClipboardType => include_bytes!("../assets/icons/lucide/clipboard-type.svg"),
            Self::FileX => include_bytes!("../assets/icons/lucide/file-x.svg"),
            Self::Undo => include_bytes!("../assets/icons/lucide/undo-2.svg"),
            Self::Redo => include_bytes!("../assets/icons/lucide/redo-2.svg"),
            Self::Ellipsis => include_bytes!("../assets/icons/lucide/ellipsis.svg"),
            Self::CheckCheck => include_bytes!("../assets/icons/lucide/check-check.svg"),
            Self::FlipHorizontal => include_bytes!("../assets/icons/lucide/flip-horizontal-2.svg"),
            Self::CopyCheck => include_bytes!("../assets/icons/lucide/copy-check.svg"),
            Self::SquarePlus => include_bytes!("../assets/icons/lucide/square-plus.svg"),
            Self::SquareX => include_bytes!("../assets/icons/lucide/square-x.svg"),
            Self::SquareArrowRight => {
                include_bytes!("../assets/icons/lucide/square-arrow-right.svg")
            }
            Self::SquareArrowLeft => include_bytes!("../assets/icons/lucide/square-arrow-left.svg"),
            Self::ArrowLeftToLine => {
                include_bytes!("../assets/icons/lucide/arrow-left-to-line.svg")
            }
            Self::ArrowRightToLine => ARROW_RIGHT_TO_LINE_ICON,
            Self::AppWindow => include_bytes!("../assets/icons/lucide/app-window.svg"),
            Self::SplitHorizontal => {
                include_bytes!("../assets/icons/lucide/square-split-horizontal.svg")
            }
            Self::ArrowLeftRight => include_bytes!("../assets/icons/lucide/arrow-left-right.svg"),
            Self::Compare => include_bytes!("../assets/icons/lucide/git-compare.svg"),
            Self::ArrowUpDown => include_bytes!("../assets/icons/lucide/arrow-up-down.svg"),
            Self::Files => include_bytes!("../assets/icons/lucide/files.svg"),
            Self::MoveRight => include_bytes!("../assets/icons/lucide/move-right.svg"),
            Self::Scan => include_bytes!("../assets/icons/lucide/scan.svg"),
            Self::ScanEye => include_bytes!("../assets/icons/lucide/scan-eye.svg"),
            Self::BadgeInfo => include_bytes!("../assets/icons/lucide/badge-info.svg"),
            Self::ListChecks => include_bytes!("../assets/icons/lucide/list-checks.svg"),
            Self::FolderTree => include_bytes!("../assets/icons/lucide/folder-tree.svg"),
            Self::Zap => include_bytes!("../assets/icons/lucide/zap.svg"),
            Self::SquareTerminal => include_bytes!("../assets/icons/lucide/square-terminal.svg"),
            Self::PanelLeft => include_bytes!("../assets/icons/lucide/panel-left.svg"),
            Self::Command => include_bytes!("../assets/icons/lucide/command.svg"),
            Self::TextSearch => include_bytes!("../assets/icons/lucide/text-search.svg"),
            Self::ChevronsRight => include_bytes!("../assets/icons/lucide/chevrons-right.svg"),
            Self::Sigma => include_bytes!("../assets/icons/lucide/sigma.svg"),
            Self::SeparatorVertical => {
                include_bytes!("../assets/icons/lucide/separator-vertical.svg")
            }
            Self::MoveHorizontal => include_bytes!("../assets/icons/lucide/move-horizontal.svg"),
            Self::Inbox => include_bytes!("../assets/icons/lucide/inbox.svg"),
        }
    }
}

const CHEVRON_RIGHT_ICON: &[u8] = include_bytes!("../assets/icons/lucide/chevron-right.svg");
const CLOSE_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M18 6 6 18"/><path d="m6 6 12 12"/></svg>"#;
const COLUMNS_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2"/><path d="M9 3v18"/><path d="M15 3v18"/></svg>"#;
const DATABASE_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><ellipse cx="12" cy="5" rx="9" ry="3"/><path d="M3 5V19A9 3 0 0 0 21 19V5"/><path d="M3 12A9 3 0 0 0 21 12"/></svg>"#;
const HARD_DRIVE_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><line x1="22" x2="2" y1="12" y2="12"/><path d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"/><line x1="6" x2="6.01" y1="16" y2="16"/><line x1="10" x2="10.01" y1="16" y2="16"/></svg>"#;
const GRID_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="7" height="7" x="3" y="3" rx="1"/><rect width="7" height="7" x="14" y="3" rx="1"/><rect width="7" height="7" x="3" y="14" rx="1"/><rect width="7" height="7" x="14" y="14" rx="1"/></svg>"#;
// 自己画的：列表那个图标横着放两份。
const LIST_COLUMNS_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h.01"/><path d="M3 12h.01"/><path d="M3 18h.01"/><path d="M7 6h3"/><path d="M7 12h3"/><path d="M7 18h3"/><path d="M14 6h.01"/><path d="M14 12h.01"/><path d="M14 18h.01"/><path d="M18 6h3"/><path d="M18 12h3"/><path d="M18 18h3"/></svg>"#;
const LIST_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M8 6h13"/><path d="M8 12h13"/><path d="M8 18h13"/><path d="M3 6h.01"/><path d="M3 12h.01"/><path d="M3 18h.01"/></svg>"#;
// lucide "refresh-cw"：设备列表手动刷新按钮。
const REFRESH_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/><path d="M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16"/><path d="M8 16H3v5"/></svg>"#;
const MINUS_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12h14"/></svg>"#;
const PAUSE_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="14" y="4" width="4" height="16" rx="1"/><rect x="6" y="4" width="4" height="16" rx="1"/></svg>"#;
const PLAY_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polygon points="6 3 20 12 6 21 6 3"/></svg>"#;
const PLAY_FILLED_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="currentColor" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polygon points="7 4 20 12 7 20 7 4"/></svg>"#;
const PAUSE_FILLED_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="currentColor" stroke="none"><rect x="13.5" y="4" width="5" height="16" rx="1.5"/><rect x="5.5" y="4" width="5" height="16" rx="1.5"/></svg>"#;
const SETTINGS_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9.671 4.136a2.34 2.34 0 0 1 4.659 0 2.34 2.34 0 0 0 3.319 1.915 2.34 2.34 0 0 1 2.33 4.033 2.34 2.34 0 0 0 0 3.831 2.34 2.34 0 0 1-2.33 4.033 2.34 2.34 0 0 0-3.319 1.915 2.34 2.34 0 0 1-4.659 0 2.34 2.34 0 0 0-3.32-1.915 2.34 2.34 0 0 1-2.33-4.033 2.34 2.34 0 0 0 0-3.831A2.34 2.34 0 0 1 6.35 6.051a2.34 2.34 0 0 0 3.32-1.915"/><circle cx="12" cy="12" r="3"/></svg>"#;
const SQUARE_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2"/></svg>"#;
const TERMINAL_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="4 17 10 11 4 5"/><line x1="12" x2="20" y1="19" y2="19"/></svg>"#;
// lucide 的 arrow-right-to-line、repeat-1、skip-forward（ISC 许可，同目录 LICENSE）。
const ARROW_RIGHT_TO_LINE_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M17 12H3"/><path d="m11 18 6-6-6-6"/><path d="M21 5v14"/></svg>"#;
const REPEAT_1_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m17 2 4 4-4 4"/><path d="M3 11v-1a4 4 0 0 1 4-4h14"/><path d="m7 22-4-4 4-4"/><path d="M21 13v1a4 4 0 0 1-4 4H3"/><path d="M11 10h1v4"/></svg>"#;
const SKIP_FORWARD_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polygon points="5 4 15 12 5 20 5 4"/><line x1="19" x2="19" y1="5" y2="19"/></svg>"#;
const VOLUME_2_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M11 4.702a1 1 0 0 0-1.707-.707L5.586 7.702A1 1 0 0 1 4.879 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h1.879a1 1 0 0 1 .707.298l3.707 3.707A1 1 0 0 0 11 19.298z"/><path d="M16 9a5 5 0 0 1 0 6"/><path d="M19.364 18.364a9 9 0 0 0 0-12.728"/></svg>"#;
