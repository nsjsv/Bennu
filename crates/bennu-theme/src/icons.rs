use iced::widget::{svg, Svg};
use iced::{Length, Theme};

use crate::styles::{
    icon_svg_style, muted_icon_svg_style, on_accent_icon_svg_style, selected_icon_svg_style,
    warning_icon_svg_style,
};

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
    FileSolid,
    FolderSolid,
    ChevronRight,
    Close,
    Columns,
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
}

#[allow(clippy::disallowed_methods, reason = "程序自带的图标 SVG")]
pub fn rotated_chevron_right_view(rotation_degrees: f32, size: f32) -> Svg<'static, Theme> {
    Svg::new(svg::Handle::from_memory(rotated_chevron_right_bytes(
        rotation_degrees,
    )))
    .width(Length::Fixed(size))
    .height(Length::Fixed(size))
}

fn rotated_chevron_right_bytes(rotation_degrees: f32) -> Vec<u8> {
    let rotation_degrees = rotation_degrees.clamp(-90.0, 90.0);
    let Some(path_start) = CHEVRON_RIGHT_SVG.find("<path") else {
        return CHEVRON_RIGHT_SVG.as_bytes().to_vec();
    };
    let Some(svg_end) = CHEVRON_RIGHT_SVG.rfind("</svg>") else {
        return CHEVRON_RIGHT_SVG.as_bytes().to_vec();
    };

    format!(
        "{}<g transform=\"rotate({rotation_degrees:.2} 12 12)\">{}</g>{}",
        &CHEVRON_RIGHT_SVG[..path_start],
        &CHEVRON_RIGHT_SVG[path_start..svg_end],
        &CHEVRON_RIGHT_SVG[svg_end..]
    )
    .into_bytes()
}

impl IconSymbol {
    #[allow(clippy::disallowed_methods, reason = "程序自带的图标 SVG")]
    pub fn view(self, size: f32) -> Svg<'static, Theme> {
        Svg::new(svg::Handle::from_memory(self.bytes()))
            .width(Length::Fixed(size))
            .height(Length::Fixed(size))
    }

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
            Self::Copy => include_bytes!("../assets/icons/lucide/copy.svg"),
            Self::Download => include_bytes!("../assets/icons/lucide/download.svg"),
            Self::Eye => include_bytes!("../assets/icons/lucide/eye.svg"),
            Self::EyeOff => include_bytes!("../assets/icons/lucide/eye-off.svg"),
            Self::File => include_bytes!("../assets/icons/lucide/file.svg"),
            Self::FileSolid => include_bytes!("../assets/icons/solid/file.svg"),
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
            Self::FolderSolid => include_bytes!("../assets/icons/solid/folder.svg"),
            Self::FolderOpen => include_bytes!("../assets/icons/lucide/folder-open.svg"),
            Self::FolderPlus => include_bytes!("../assets/icons/lucide/folder-plus.svg"),
            Self::Grid => GRID_ICON,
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
        }
    }
}

/// 图标语义色调，主程序视图与 portal 同源消费。
#[derive(Debug, Clone, Copy)]
pub enum IconTone {
    Normal,
    /// 用不了、没接上的东西：没挂载的盘、没连接的网络位置。
    Muted,
    /// 选中的文件行这类强调色淡底上。
    Selected,
    Warning,
    /// 强调色实底上：开着的开关按钮。
    OnAccent,
}

/// 色调 → svg 着色样式函数（自主程序 app-ui view.rs 原样搬移）。
pub fn icon_tone_style(tone: IconTone) -> fn(&Theme, svg::Status) -> svg::Style {
    match tone {
        IconTone::Normal => icon_svg_style(),
        IconTone::Muted => muted_icon_svg_style(),
        IconTone::Selected => selected_icon_svg_style(),
        IconTone::Warning => warning_icon_svg_style(),
        IconTone::OnAccent => on_accent_icon_svg_style(),
    }
}

/// 按语义色调渲染的图标（自主程序 app-ui view.rs 原样搬移）。
pub fn themed_icon(symbol: IconSymbol, tone: IconTone, size: f32) -> Svg<'static, Theme> {
    symbol.view(size).style(icon_tone_style(tone))
}

const CHEVRON_RIGHT_ICON: &[u8] = include_bytes!("../assets/icons/lucide/chevron-right.svg");
const CHEVRON_RIGHT_SVG: &str = include_str!("../assets/icons/lucide/chevron-right.svg");
const CLOSE_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M18 6 6 18"/><path d="m6 6 12 12"/></svg>"#;
const COLUMNS_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2"/><path d="M9 3v18"/><path d="M15 3v18"/></svg>"#;
const DATABASE_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><ellipse cx="12" cy="5" rx="9" ry="3"/><path d="M3 5V19A9 3 0 0 0 21 19V5"/><path d="M3 12A9 3 0 0 0 21 12"/></svg>"#;
const HARD_DRIVE_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><line x1="22" x2="2" y1="12" y2="12"/><path d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"/><line x1="6" x2="6.01" y1="16" y2="16"/><line x1="10" x2="10.01" y1="16" y2="16"/></svg>"#;
const GRID_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="7" height="7" x="3" y="3" rx="1"/><rect width="7" height="7" x="14" y="3" rx="1"/><rect width="7" height="7" x="3" y="14" rx="1"/><rect width="7" height="7" x="14" y="14" rx="1"/></svg>"#;
const LIST_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M8 6h13"/><path d="M8 12h13"/><path d="M8 18h13"/><path d="M3 6h.01"/><path d="M3 12h.01"/><path d="M3 18h.01"/></svg>"#;
// lucide "refresh-cw"：设备列表手动刷新按钮。
const REFRESH_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/><path d="M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16"/><path d="M8 16H3v5"/></svg>"#;
// 最小化（也是移除徽标、菜单的混合态标记）的横线画在 y=11，不是几何中心 12：
// 窗口按钮图标只有 12 逻辑像素，24 格上 stroke-width=2 就是 1 逻辑像素；y=12 在
// 1× 和 1.5× 下都落在半像素边界，抗锯齿把线摊到两行，显得比同组的方框、叉浅。
// y=11 让线盖住一整行像素。
const MINUS_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 11h14"/></svg>"#;
const PAUSE_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="14" y="4" width="4" height="16" rx="1"/><rect x="6" y="4" width="4" height="16" rx="1"/></svg>"#;
const PLAY_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polygon points="6 3 20 12 6 21 6 3"/></svg>"#;
const SETTINGS_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9.671 4.136a2.34 2.34 0 0 1 4.659 0 2.34 2.34 0 0 0 3.319 1.915 2.34 2.34 0 0 1 2.33 4.033 2.34 2.34 0 0 0 0 3.831 2.34 2.34 0 0 1-2.33 4.033 2.34 2.34 0 0 0-3.319 1.915 2.34 2.34 0 0 1-4.659 0 2.34 2.34 0 0 0-3.32-1.915 2.34 2.34 0 0 1-2.33-4.033 2.34 2.34 0 0 0 0-3.831A2.34 2.34 0 0 1 6.35 6.051a2.34 2.34 0 0 0 3.32-1.915"/><circle cx="12" cy="12" r="3"/></svg>"#;
const SQUARE_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2"/></svg>"#;
const TERMINAL_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="4 17 10 11 4 5"/><line x1="12" x2="20" y1="19" y2="19"/></svg>"#;
// lucide 的 arrow-right-to-line、repeat-1、skip-forward（ISC 许可，同目录 LICENSE）。
const ARROW_RIGHT_TO_LINE_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M17 12H3"/><path d="m11 18 6-6-6-6"/><path d="M21 5v14"/></svg>"#;
const REPEAT_1_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m17 2 4 4-4 4"/><path d="M3 11v-1a4 4 0 0 1 4-4h14"/><path d="m7 22-4-4 4-4"/><path d="M21 13v1a4 4 0 0 1-4 4H3"/><path d="M11 10h1v4"/></svg>"#;
const SKIP_FORWARD_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polygon points="5 4 15 12 5 20 5 4"/><line x1="19" x2="19" y1="5" y2="19"/></svg>"#;
const VOLUME_2_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M11 4.702a1 1 0 0 0-1.707-.707L5.586 7.702A1 1 0 0 1 4.879 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h1.879a1 1 0 0 1 .707.298l3.707 3.707A1 1 0 0 0 11 19.298z"/><path d="M16 9a5 5 0 0 1 0 6"/><path d="M19.364 18.364a9 9 0 0 0 0-12.728"/></svg>"#;
