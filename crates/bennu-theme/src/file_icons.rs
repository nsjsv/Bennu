//! 文件、文件夹的彩色图标：Material Icon Theme（MIT，`assets/icons/material/LICENSE.md`）。
//!
//! 按名字挑图标，规则就是主题清单本来的用法（完整文件名优先，其次最长的扩展名，不分大小写），表由
//! `assets/icons/material/generate.py` 从主题的清单生成。图标自带颜色，不随文字色染色；浅色
//! 主题下主题有专门版本的（浅色底上看不清的淡色图标）换成浅色版。
//!
//! 界面上的按钮、菜单图标仍是 lucide（`icons`），这里只管代表文件、文件夹的图标。

use std::ffi::OsStr;
use std::sync::OnceLock;

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::svg as core_svg;
use iced::advanced::widget::{Tree, Widget};
use iced::widget::{svg, Svg};
use iced::{mouse, Element, Length, Radians, Rectangle, Size, Theme};

mod generated;

/// 设置里选的文件、文件夹图标：彩色的 Material 图标，或者原来跟文字同色的 lucide 线条图标。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FileIconStyle {
    #[default]
    Colored,
    Monochrome,
}

impl FileIconStyle {
    pub const ALL: [Self; 2] = [Self::Colored, Self::Monochrome];

    pub fn label(self) -> String {
        match self {
            Self::Colored => bennu_localization::tr!("Colored"),
            Self::Monochrome => bennu_localization::tr!("Monochrome"),
        }
    }

    pub const fn config_value(self) -> &'static str {
        match self {
            Self::Colored => "colored",
            Self::Monochrome => "monochrome",
        }
    }

    pub fn from_config_value(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|style| style.config_value() == value)
    }
}

/// 图标表里的一项；`light`、`open` 是浅色版、打开版在表里的位置，没有时为 `NO_ICON`。
struct IconData {
    name: &'static str,
    svg: &'static [u8],
    light: u16,
    open: u16,
}

const NO_ICON: u16 = u16::MAX;

/// 一个 Material 图标。常量（`FileIcon::FOLDER`、`FileIcon::RUST`……）由生成的表给出。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FileIcon(u16);

/// 每个图标的 SVG 句柄只建一次：`Handle::from_memory` 每次都要把整个文件哈希一遍算 id，
/// 视图每次重建都调用的话，一屏几十行就是几十次。
static HANDLES: [OnceLock<svg::Handle>; generated::ICON_COUNT] =
    [const { OnceLock::new() }; generated::ICON_COUNT];

/// Linux 上文件名最长 255 字节；更长的名字（别的系统挂进来的）只看末尾，扩展名照样认得出。
const MAX_NAME: usize = 255;

impl FileIcon {
    /// 按文件名挑图标；主题没有专门图标的返回 `None`，由调用方按文件类别兜底。
    pub fn for_file_name(name: &OsStr) -> Option<Self> {
        let mut buffer = [0; MAX_NAME];
        let (name, whole) = ascii_lowercase(name.as_encoded_bytes(), &mut buffer);
        if whole {
            if let Some(icon) = lookup(&generated::FILE_NAMES, name) {
                return Some(icon);
            }
        }
        // 扩展名从第一个点开始试：`types.d.ts` 先试 `d.ts`，再试 `ts`。
        name.iter()
            .enumerate()
            .filter(|(_, byte)| **byte == b'.')
            .find_map(|(dot, _)| lookup(&generated::FILE_EXTENSIONS, &name[dot + 1..]))
    }

    /// 按文件夹名挑图标（`src`、`.git`、`node_modules`……）；没有专门图标的返回 `None`。
    pub fn for_folder_name(name: &OsStr) -> Option<Self> {
        let mut buffer = [0; MAX_NAME];
        let (name, whole) = ascii_lowercase(name.as_encoded_bytes(), &mut buffer);
        whole.then(|| lookup(&generated::FOLDER_NAMES, name)).flatten()
    }

    /// 文件夹的打开版（三栏里展开着的、树里展开着的）；没有打开版的图标原样返回。
    pub fn opened(self) -> Self {
        match self.data().open {
            NO_ICON => self,
            open => Self(open),
        }
    }

    /// 主题里的名字（`folder-src`、`rust`），测试和调试用。
    pub fn name(self) -> &'static str {
        self.data().name
    }

    /// 按界面明暗挑版本：浅色界面上用主题的浅色版（如果有）。
    pub fn for_dark_theme(self, dark: bool) -> Self {
        match self.data().light {
            light if !dark && light != NO_ICON => Self(light),
            _ => self,
        }
    }

    /// 原始 SVG（拖拽图标要把几个图标拼进一张图）。
    pub fn svg_bytes(self) -> &'static [u8] {
        self.data().svg
    }

    pub fn handle(self) -> svg::Handle {
        HANDLES[usize::from(self.0)]
            .get_or_init(|| {
                #[allow(clippy::disallowed_methods, reason = "程序自带的图标 SVG")]
                svg::Handle::from_memory(self.data().svg)
            })
            .clone()
    }

    /// 彩色图标部件：边长 `size` 的正方形，不随主题色染色。
    pub fn view(self, size: f32) -> FileIconView {
        FileIconView {
            icon: self,
            size,
            opacity: 1.0,
        }
    }

    /// 普通的 svg 部件，要整个染成一种颜色时用（上了色的文件夹）。
    pub fn tinted_view(self, size: f32) -> Svg<'static, Theme> {
        Svg::new(self.handle())
            .width(Length::Fixed(size))
            .height(Length::Fixed(size))
    }

    fn data(self) -> &'static IconData {
        &generated::ICONS[usize::from(self.0)]
    }
}

/// 名字转成小写 ASCII（只有 ASCII 字母变，别的字节原样）；第二个值说明是不是整个名字。
fn ascii_lowercase<'a>(name: &[u8], buffer: &'a mut [u8; MAX_NAME]) -> (&'a [u8], bool) {
    let whole = name.len() <= MAX_NAME;
    let tail = &name[name.len().saturating_sub(MAX_NAME)..];
    let lowered = &mut buffer[..tail.len()];
    for (out, byte) in lowered.iter_mut().zip(tail) {
        *out = byte.to_ascii_lowercase();
    }
    (lowered, whole)
}

fn lookup(table: &[(&str, FileIcon)], key: &[u8]) -> Option<FileIcon> {
    if key.is_empty() {
        return None;
    }
    table
        .binary_search_by(|(name, _)| name.as_bytes().cmp(key))
        .ok()
        .map(|index| table[index].1)
}

/// 画彩色文件图标的部件。比 `Svg` 省事：尺寸固定，不量 SVG 的原始大小；不跟踪鼠标悬停
/// （`Svg` 每次指针进出都要求重画）；按主题明暗挑浅色版在画的时候做，视图不用知道主题。
#[derive(Debug, Clone, Copy)]
pub struct FileIconView {
    icon: FileIcon,
    size: f32,
    opacity: f32,
}

impl FileIconView {
    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }
}

impl<Message, Renderer> Widget<Message, Theme, Renderer> for FileIconView
where
    Renderer: core_svg::Renderer,
{
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.size), Length::Fixed(self.size))
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let size = Size::new(self.size, self.size);
        layout::Node::new(limits.resolve(Length::Fixed(self.size), Length::Fixed(self.size), size))
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        if self.opacity <= 0.0 {
            return;
        }
        let bounds = layout.bounds();
        let icon = self.icon.for_dark_theme(theme.extended_palette().is_dark);
        renderer.draw_svg(
            core_svg::Svg {
                handle: icon.handle(),
                color: None,
                rotation: Radians(0.0),
                opacity: self.opacity,
            },
            bounds,
            bounds,
        );
    }
}

impl<'a, Message, Renderer> From<FileIconView> for Element<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Renderer: core_svg::Renderer + 'a,
{
    fn from(view: FileIconView) -> Self {
        Element::new(view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str) -> Option<&'static str> {
        FileIcon::for_file_name(OsStr::new(name)).map(FileIcon::name)
    }

    fn folder(name: &str) -> Option<&'static str> {
        FileIcon::for_folder_name(OsStr::new(name)).map(FileIcon::name)
    }

    #[test]
    fn tables_are_sorted_for_binary_search() {
        for table in [
            &generated::FILE_NAMES[..],
            &generated::FILE_EXTENSIONS[..],
            &generated::FOLDER_NAMES[..],
        ] {
            assert!(table.windows(2).all(|pair| pair[0].0.as_bytes() < pair[1].0.as_bytes()));
            assert!(table.iter().all(|(name, _)| *name == name.to_ascii_lowercase()));
        }
    }

    #[test]
    fn whole_file_name_wins_over_extension() {
        assert_eq!(file("Cargo.toml"), Some("toml"));
        assert_eq!(file("README.md"), Some("readme"));
        assert_eq!(file("notes.md"), Some("markdown"));
        assert_eq!(file("Dockerfile"), Some("docker"));
        assert_eq!(file("Makefile"), Some("makefile"));
        assert_eq!(file("LICENSE"), Some("license"));
    }

    #[test]
    fn names_match_regardless_of_case() {
        assert_eq!(file("PHOTO.JPG"), Some("image"));
        assert_eq!(file("main.RS"), Some("rust"));
        assert_eq!(folder("SRC"), Some("folder-src"));
        assert_eq!(folder("Music"), Some("folder-audio"));
    }

    #[test]
    fn longest_compound_extension_wins() {
        assert_eq!(file("index.d.ts"), Some("typescript-def"));
        assert_eq!(file("app.ts"), Some("typescript"));
        assert_eq!(file("backup.tar.gz"), Some("zip"));
        assert_eq!(file(".env"), Some("tune"));
    }

    #[test]
    fn linux_meanings_override_web_ones() {
        assert_eq!(file("script.pl"), Some("perl"));
        assert_eq!(file("release.tar.gz.sig"), Some("key"));
        assert_eq!(file("sshd.service"), Some("systemd"));
        assert_eq!(file(".bashrc"), Some("console"));
        assert_eq!(file("PKGBUILD"), Some("console"));
        assert_eq!(file("Tool.AppImage"), Some("exe"));
        assert_eq!(folder(".ssh"), Some("folder-keys"));
        // 目标文件不当 3D 模型，交给类别兜底。
        assert_eq!(file("main.o"), None);
    }

    #[test]
    fn unknown_names_fall_through() {
        assert_eq!(file("unknown-blob"), None);
        assert_eq!(file("trailing."), None);
        assert_eq!(file("名字.未知"), None);
        assert_eq!(folder("Projects 2026"), None);
        assert_eq!(file("照片.png"), Some("image"));
    }

    #[test]
    fn overlong_names_still_match_by_extension() {
        let long = format!("{}.rs", "a".repeat(400));
        assert_eq!(file(&long), Some("rust"));
        assert_eq!(folder(&"src".repeat(100)), None);
    }

    #[test]
    fn folders_have_open_variants_and_files_do_not() {
        assert_eq!(FileIcon::FOLDER.opened().name(), "folder-open");
        assert_eq!(FileIcon::FOLDER_SRC.opened().name(), "folder-src-open");
        assert_eq!(FileIcon::RUST.opened(), FileIcon::RUST);
    }

    #[test]
    fn light_theme_uses_light_variant_when_there_is_one() {
        assert_eq!(FileIcon::TOML.for_dark_theme(false).name(), "toml_light");
        assert_eq!(FileIcon::TOML.for_dark_theme(true), FileIcon::TOML);
        assert_eq!(FileIcon::RUST.for_dark_theme(false), FileIcon::RUST);
        assert_eq!(
            FileIcon::FOLDER_CURSOR.opened().for_dark_theme(false).name(),
            "folder-cursor-open_light"
        );
    }

    #[test]
    fn every_icon_is_an_svg_and_has_one_handle() {
        for index in 0..generated::ICON_COUNT {
            let icon = FileIcon(index as u16);
            assert!(icon.svg_bytes().starts_with(b"<svg"), "{}", icon.name());
            assert_eq!(icon.handle().id(), icon.handle().id());
        }
    }
}
