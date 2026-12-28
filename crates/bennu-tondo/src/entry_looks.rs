//! 条目身上用户给的样子：文件夹设的颜色、小图标（规则在 `bennu_preview::folder_looks`）、换成的图标，文件名旁的
//! 标签圆点（颜色在 `bennu_preview::tag_looks`）。主窗口和文件选择门户都用。

use std::hash::{DefaultHasher, Hash, Hasher};

use bennu_preview::entry_icons::{file_entry_icon, link_badge, EntryIcon};
use bennu_preview::folder_looks::{
    emblem_symbol, folder_motive, motive_color, EMBLEM_DROP, EMBLEM_SCALE,
};
use bennu_preview::tag_looks::{shown_tag_dots, tag_rgb};
use bennu_theme::entry_badges::{entry_badge_size, EntryBadge};
use bennu_theme::file_icons::{FileIcon, FileIconStyle, FolderMotive};
use bennu_theme::icons::IconSymbol;
use file_core::{DirectoryEntry, FolderIcon, FolderStyle, TagColor};
use tondo::{Color, Image};
use tondo_ui::{
    container, icon, image, layers, row, space, swap, text, Align, Corner, Edges, Element, Icon,
    TextSize, Tone,
};

use crate::pictures::{parse_file_icon, Pictures};
use crate::system_icons::{SystemIconShown, PATIENCE};

/// 标签圆点多大、隔多远。
const TAG_DOT: f32 = 8.0;
const TAG_DOT_GAP: f32 = 3.0;
/// 角标里的图标占角标多大。
const BADGE_ICON_RATIO: f32 = 0.66;
/// 圆点：一个白的圆，画的时候整个染成标签色。
const DOT_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><circle cx="4" cy="4" r="4" fill="#fff"/></svg>"##;

/// 条目画的是哪一种：换了种就慢慢换过去。
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Shown {
    Thumbnail,
    Colored,
    Monochrome,
    System(SystemIconShown),
    /// 用户给文件夹选的哪一个（按内容算的号）。
    Chosen(u64, SystemIconShown),
}

fn crossfading<A: 'static>((picture, shown): (Element<A>, Shown)) -> Element<A> {
    let picture = swap(picture.key(shown)).crossfading();
    match shown {
        Shown::System(SystemIconShown::Awaiting) | Shown::Chosen(_, SystemIconShown::Awaiting) => {
            picture.holding(PATIENCE).into()
        }
        _ => picture.into(),
    }
}

/// 标签色在深浅背景上的样子。
pub fn tag_color(color: TagColor, dark: bool) -> Color {
    let rgb = tag_rgb(color, dark);
    Color::rgba(
        f32::from((rgb >> 16) as u8) / 255.0,
        f32::from((rgb >> 8) as u8) / 255.0,
        f32::from(rgb as u8) / 255.0,
        1.0,
    )
}

impl Pictures {
    /// 条目的图标，文件夹设了样式就按样式画：选了图标、图片的整个换成它；设了颜色、小图标的，彩色图标按层重画，单色的是
    /// 线条文件夹上叠小图标，系统的染不了色，画彩色的那一套；没设的照常（[`Pictures::entry_icon`]）。
    pub fn styled_entry_icon<A: 'static>(
        &self,
        icon: EntryIcon,
        style: Option<&FolderStyle>,
        dark: bool,
        size: f32,
    ) -> Element<A> {
        let chosen = style.and_then(|style| style.icon.as_ref());
        crossfading(self.chosen_or_own_icon(chosen, icon, style, dark, size))
    }

    /// 画 `chosen`；没有、找不到、解不了的画条目自己的。
    fn chosen_or_own_icon<A: 'static>(
        &self,
        chosen: Option<&FolderIcon>,
        icon: EntryIcon,
        style: Option<&FolderStyle>,
        dark: bool,
        size: f32,
    ) -> (Element<A>, Shown) {
        let own = || self.entry_icon_and_kind(icon, style, dark, size);
        let Some(chosen) = chosen else {
            return own();
        };
        self.chosen_icon(chosen, size, || own().0)
    }

    fn chosen_icon<A: 'static>(
        &self,
        chosen: &FolderIcon,
        size: f32,
        instead: impl FnOnce() -> Element<A>,
    ) -> (Element<A>, Shown) {
        let mut which = DefaultHasher::new();
        chosen.hash(&mut which);
        let (picture, shown) = self.system_icons.chosen(chosen, size, instead);
        (picture, Shown::Chosen(which.finish(), shown))
    }

    /// 能选给文件夹的一个图标，不看是哪个文件夹（「选择图标」里的一格）；解不了的画一个灰的图片图标。
    pub fn folder_icon<A: 'static>(&self, chosen: &FolderIcon, size: f32) -> Element<A> {
        crossfading(self.chosen_icon(chosen, size, || {
            icon(self.symbol(IconSymbol::FileImage))
                .size(size)
                .tone(Tone::Faint)
                .into()
        }))
    }

    fn entry_icon_and_kind<A: 'static>(
        &self,
        icon: EntryIcon,
        style: Option<&FolderStyle>,
        dark: bool,
        size: f32,
    ) -> (Element<A>, Shown) {
        let style = style.filter(|style| style.color.is_some() || style.emblem.is_some());
        match (icon, style) {
            (EntryIcon::Colored(icon), None) => {
                (self.colored_icon(icon, dark, size), Shown::Colored)
            }
            (
                EntryIcon::Colored(folder)
                | EntryIcon::System {
                    instead: folder, ..
                },
                Some(style),
            ) => (
                self.layered_folder(folder, style, dark, size),
                Shown::Colored,
            ),
            (EntryIcon::Monochrome(symbol), None) => {
                let symbol = tondo_ui::icon(self.symbol(symbol)).size(size);
                (symbol.into(), Shown::Monochrome)
            }
            (EntryIcon::Monochrome(_), Some(style)) => {
                (self.line_folder(style, dark, size), Shown::Monochrome)
            }
            (EntryIcon::System { icon, instead }, None) => {
                let (icon, shown) = self
                    .system_icons
                    .drawn(icon, size, || self.colored_icon(instead, dark, size));
                (icon, Shown::System(shown))
            }
        }
    }

    fn colored_icon<A: 'static>(&self, icon: FileIcon, dark: bool, size: f32) -> Element<A> {
        match self.file_svg(icon.for_dark_theme(dark)) {
            Some(svg) => tondo_ui::svg(svg).width(size).height(size).into(),
            None => space(size, size).into(),
        }
    }

    /// 彩色文件夹：颜色和小图案各改各的。设了颜色就把文件夹染成它，没设的保持本来的颜色；设了小图标就换上它的
    /// 图案，没设的留着本来的（下载的箭头、src 的尖括号）。
    fn layered_folder<A: 'static>(
        &self,
        folder: FileIcon,
        style: &FolderStyle,
        dark: bool,
        size: f32,
    ) -> Element<A> {
        let parts = folder
            .folder_parts()
            .expect("只有文件夹有样式（file-core 只给文件夹读样式）");
        let chosen = style.color.map(|color| tag_color(color, dark));
        let Some(shape) = self.file_svg(parts.shape) else {
            return space(size, size).into();
        };
        let shape = icon(Icon::Svg(shape))
            .size(size)
            .color(chosen.unwrap_or(parts.color));
        let Some(motive) = folder_motive(style.emblem, parts) else {
            return shape.into();
        };
        let Some(svg) = self.motive_svg(motive) else {
            return shape.into();
        };
        let motive: Element<A> = match motive.color() {
            // 标志（python、gitlab……）原样画。
            None => tondo_ui::svg(svg).width(size).height(size).into(),
            Some(_) => icon(Icon::Svg(svg))
                .size(size)
                .color(motive_color(chosen, parts))
                .into(),
        };
        layers(vec![shape.into(), motive]).into()
    }

    /// 单色（线条）文件夹：设了颜色的染成它，小图标缩小了放在文件夹身子上。
    fn line_folder<A: 'static>(&self, style: &FolderStyle, dark: bool, size: f32) -> Element<A> {
        let mut folder = icon(self.symbol(IconSymbol::Folder)).size(size);
        if let Some(color) = style.color {
            folder = folder.color(tag_color(color, dark));
        }
        let Some(emblem) = style.emblem else {
            return folder.into();
        };
        let emblem = icon(self.symbol(emblem_symbol(emblem))).size((size * EMBLEM_SCALE).round());
        let emblem = container(emblem)
            .center()
            .width(size)
            .height(size)
            .padding(Edges {
                top: size * EMBLEM_DROP,
                ..Edges::ZERO
            });
        layers(vec![folder.into(), emblem.into()]).into()
    }

    /// 条目画的样子：有缩略图画缩略图，不然是类型图标（文件夹设了颜色、小图标就按样式画）；画的是链接指向的东西时右下角叠
    /// 小箭头角标。缩略图刚做好、换了一种图标时慢慢换过去。
    pub fn entry_picture<A: 'static>(
        &self,
        entry: &DirectoryEntry,
        thumbnail: Option<Image>,
        icons: FileIconStyle,
        dark: bool,
        side: f32,
    ) -> Element<A> {
        let picture = match thumbnail {
            Some(thumbnail) => (
                image(thumbnail).width(side).height(side).into(),
                Shown::Thumbnail,
            ),
            None => {
                let icon = file_entry_icon(icons, entry);
                let style = entry.folder_style();
                // 选的是图片时等它的缩略图，不另外解一份。
                let named = style
                    .and_then(|style| style.icon.as_ref())
                    .filter(|chosen| matches!(chosen, FolderIcon::Themed(_)));
                self.chosen_or_own_icon(named, icon, style, dark, side)
            }
        };
        self.with_link_badge(crossfading(picture), entry, side)
    }

    /// 画的是链接指向的东西时，`side` 见方的图标右下角叠一个小箭头角标（亮底细边，压在缩略图、彩色图标上都看得清）。
    /// 不是链接原样返回。
    pub fn with_link_badge<A: 'static>(
        &self,
        content: Element<A>,
        entry: &DirectoryEntry,
        side: f32,
    ) -> Element<A> {
        match link_badge(entry) {
            Some(badge) => self.with_badge(content, badge, side),
            None => content,
        }
    }

    /// `side` 见方的图标上叠一个角标：链接在右下角，还没粘贴的剪切、复制在左下角（两个同时有也不互相挡）。
    pub fn with_badge<A: 'static>(
        &self,
        content: Element<A>,
        badge: EntryBadge,
        side: f32,
    ) -> Element<A> {
        let (symbol, corner) = match badge {
            EntryBadge::Link => (IconSymbol::ArrowUpRight, Align::End),
            EntryBadge::Cut => (IconSymbol::Scissors, Align::Start),
            EntryBadge::Copied => (IconSymbol::Copy, Align::Start),
        };
        let plate_side = entry_badge_size(side);
        let plate = container(icon(self.symbol(symbol)).size(plate_side * BADGE_ICON_RATIO))
            .center()
            .width(plate_side)
            .height(plate_side)
            .background(Tone::Popover)
            .border(Tone::Outline, 1.0)
            .corner(Corner::Inner);
        let corner = container(plate)
            .align_x(corner)
            .align_y(Align::End)
            .width(side)
            .height(side);
        layers(vec![content, corner.into()]).into()
    }

    /// 文件名旁的标签圆点；没有标签（或还没读到）时没有。多了少画一个、换成「+N」。
    pub fn tag_dots<A: 'static>(&self, entry: &DirectoryEntry, dark: bool) -> Option<Element<A>> {
        let tags = entry.tags().filter(|tags| !tags.is_empty())?;
        let (shown, more) = shown_tag_dots(tags.len());
        let dot = self.dot_svg()?;
        let mut parts: Vec<Element<A>> = tags
            .iter()
            .take(shown)
            .map(|tag| {
                icon(Icon::Svg(dot.clone()))
                    .size(TAG_DOT)
                    .color(tag_color(tag.color, dark))
                    .into()
            })
            .collect();
        if let Some(more) = more {
            parts.push(
                text(format!("+{more}"))
                    .size(TextSize::Caption)
                    .tone(Tone::Muted)
                    .into(),
            );
        }
        Some(row(parts).gap(TAG_DOT_GAP).align(Align::Center).into())
    }

    fn file_svg(&self, icon: FileIcon) -> Option<tondo::Svg> {
        self.file_icons
            .borrow_mut()
            .entry(icon)
            .or_insert_with(|| parse_file_icon(icon))
            .clone()
    }

    fn motive_svg(&self, motive: FolderMotive) -> Option<tondo::Svg> {
        self.motives
            .borrow_mut()
            .entry(motive)
            .or_insert_with(|| parse_bundled(motive.svg_bytes(), "folder motive"))
            .clone()
    }

    fn dot_svg(&self) -> Option<tondo::Svg> {
        self.dot
            .get_or_init(|| parse_bundled(DOT_SVG.as_bytes(), "tag dot"))
            .clone()
    }
}

/// 程序自带的 SVG；解析不了（不该有）的记下来，空着不画，不拦着别的。
#[allow(clippy::disallowed_methods, reason = "程序自带的图标 SVG")]
fn parse_bundled(bytes: &[u8], what: &str) -> Option<tondo::Svg> {
    match tondo::Svg::parse(bytes) {
        Ok(svg) => Some(svg),
        Err(error) => {
            tracing::error!(what, %error, "a bundled picture could not be parsed");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_pictures_parse() {
        let pictures = Pictures::default();
        assert!(pictures.dot_svg().is_some());
        for motive in [
            FolderMotive::STAR,
            FolderMotive::DOWNLOAD,
            FolderMotive::SRC,
        ] {
            assert!(pictures.motive_svg(motive).is_some(), "{motive:?}");
        }
    }

    #[test]
    fn red_tag_keeps_its_fixed_color() {
        let red = tag_color(TagColor::Red, false);
        assert_eq!(
            (
                (red.r * 255.0).round() as u8,
                (red.g * 255.0).round() as u8,
                (red.b * 255.0).round() as u8
            ),
            (0xE5, 0x48, 0x4D)
        );
    }
}
