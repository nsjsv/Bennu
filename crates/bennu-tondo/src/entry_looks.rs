//! 条目身上用户给的样子：文件夹设的颜色、小图标（规则在 `bennu_preview::folder_looks`）、换成的图标，文件名旁的
//! 标签圆点（颜色在 `bennu_preview::tag_looks`）。主窗口和文件选择门户都用。

use std::hash::{DefaultHasher, Hash, Hasher};

use bennu_preview::entry_icons::{file_entry_icon, link_badge, EntryIcon};
use bennu_preview::folder_looks::{
    emblem_symbol, folder_motive, lighten, motive_color, EMBLEM_DROP, EMBLEM_SCALE,
};
use bennu_preview::tag_looks::{shown_tag_dots, tag_rgb};
use bennu_theme::entry_badges::{entry_badge_size, EntryBadge};
use bennu_theme::file_icons::{FileIcon, FileIconStyle, FolderMotive, FolderParts};
use bennu_theme::icons::IconSymbol;
use file_core::{ChosenIcon, DirectoryEntry, FolderStyle, TagColor};
use tondo::{Color, Image};
use tondo_ui::{
    column, container, icon, image, layers, pocket, row, space, swap, text, unfold, Align, Corner,
    Edges, Element, Icon, Photo, TextSize, Tone,
};

use crate::pictures::{parse_file_icon, Pictures};
use crate::system_icons::{SystemIconShown, PATIENCE};

/// 标签圆点多大、隔多远。
const TAG_DOT: f32 = 8.0;
const TAG_DOT_GAP: f32 = 3.0;
/// 一行里名字和它后面的标记（git 字母、标签圆点）之间：git 字母自己那一格左右还各空一点。
pub const MARK_GAP: f32 = 6.0;
/// 角标里的图标占角标多大。
const BADGE_ICON_RATIO: f32 = 0.66;
/// 圆点：一个白的圆，画的时候整个染成标签色。
const DOT_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><circle cx="4" cy="4" r="4" fill="#fff"/></svg>"##;

/// 文件夹前面那一片，和文件夹图标同样 16×16、底边和左右对齐：照片从它上沿露出来。
const FOLDER_FRONT_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M1 8.7a.8.8 0 0 1 .8-.8h12.4a.8.8 0 0 1 .8.8V12a1 1 0 0 1-1 1H2a1 1 0 0 1-1-1z"/></svg>"##;
/// 它比文件夹浅几成：看得出在前面。
const FRONT_LIGHTEN: f32 = 0.16;

/// 条目画的是哪一种：换了种就慢慢换过去。
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Shown {
    Thumbnail,
    Colored,
    Monochrome,
    System(SystemIconShown),
    /// 用户选的哪一个（按内容算的号）。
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

/// 大图里叠在图标上沿的一块（标签圆点、git 字母），`across` 说靠左角还是右角。横的图在 `side` 见方的格子里上下空着，让到图的
/// 上沿，不飘在图上面；缩略图刚做好时滑下来。竖的图左右空着的不让：图窄，两个角上的会撞在一起。
pub fn on_upper_corner<A: 'static>(
    mark: Element<A>,
    across: Align,
    thumbnail: Option<&Image>,
    side: f32,
) -> Element<A> {
    let above = thumbnail
        .filter(|picture| picture.width() > picture.height())
        .map(|picture| side * (1.0 - picture.height() as f32 / picture.width() as f32) / 2.0);
    let above = unfold(above.map(|above| space(0, above).into()));
    container(column![above, mark].align(across))
        .align_x(across)
        .width(side)
        .height(side)
        .into()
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
        chosen: Option<&ChosenIcon>,
        icon: EntryIcon,
        style: Option<&FolderStyle>,
        dark: bool,
        size: f32,
    ) -> (Element<A>, Shown) {
        let own = || self.entry_icon_and_kind(icon, style, dark, size);
        let Some(chosen) = chosen else {
            return own();
        };
        self.chosen_icon_and_kind(chosen, size, || own().0)
    }

    fn chosen_icon_and_kind<A: 'static>(
        &self,
        chosen: &ChosenIcon,
        size: f32,
        instead: impl FnOnce() -> Element<A>,
    ) -> (Element<A>, Shown) {
        let mut which = DefaultHasher::new();
        chosen.hash(&mut which);
        let (picture, shown) = self.system_icons.chosen(chosen, size, instead);
        (picture, Shown::Chosen(which.finish(), shown))
    }

    /// 用户选的图标（工具栏按钮的、启动器的、「选择图标」里的一格）；找不到、解不了的画 `instead`。
    pub fn chosen_icon<A: 'static>(
        &self,
        chosen: &ChosenIcon,
        size: f32,
        instead: impl FnOnce() -> Element<A>,
    ) -> Element<A> {
        crossfading(self.chosen_icon_and_kind(chosen, size, instead))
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
        let motive = folder_motive(style.emblem, parts)
            .and_then(|motive| self.drawn_motive(motive, chosen, parts, size));
        match motive {
            Some(motive) => layers(vec![shape.into(), motive]).into(),
            None => shape.into(),
        }
    }

    /// 文件夹上的小图案，`chosen` 是文件夹设的颜色。
    fn drawn_motive<A: 'static>(
        &self,
        motive: FolderMotive,
        chosen: Option<Color>,
        parts: FolderParts,
        size: f32,
    ) -> Option<Element<A>> {
        let svg = self.motive_svg(motive)?;
        Some(match motive.color() {
            // 标志（python、gitlab……）原样画。
            None => tondo_ui::svg(svg).width(size).height(size).into(),
            Some(_) => icon(Icon::Svg(svg))
                .size(size)
                .color(motive_color(chosen, parts))
                .into(),
        })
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
                    .filter(|chosen| matches!(chosen, ChosenIcon::Themed(_)));
                self.chosen_or_own_icon(named, icon, style, dark, side)
            }
        };
        self.with_link_badge(crossfading(picture), entry, side)
    }

    /// 大图里的文件夹 `folder`，照常画的是 `whole`：里面的照片 `photos` 从口里探出头来。线条的、系统的、自己选的图标
    /// 没有口，就是 `whole`。
    pub fn folder_with_photos<A: 'static>(
        &self,
        folder: &DirectoryEntry,
        whole: Element<A>,
        photos: Vec<Photo>,
        icons: FileIconStyle,
        dark: bool,
        side: f32,
    ) -> Element<A> {
        let style = folder.folder_style();
        let parts = match file_entry_icon(icons, folder) {
            EntryIcon::Colored(icon) => icon.folder_parts(),
            EntryIcon::Monochrome(_) | EntryIcon::System { .. } => None,
        };
        let parts = parts.filter(|_| style.is_none_or(|style| style.icon.is_none()));
        let (Some(parts), Some(front)) = (parts, self.folder_front()) else {
            return pocket(whole, || space(0, 0).into(), Vec::new());
        };
        let chosen = style.and_then(|style| style.color);
        let chosen = chosen.map(|color| tag_color(color, dark));
        let color = lighten(chosen.unwrap_or(parts.color), FRONT_LIGHTEN);
        let motive = folder_motive(style.and_then(|style| style.emblem), parts);
        let motive = motive.and_then(|motive| self.drawn_motive(motive, chosen, parts, side));
        let front = move || {
            let front = icon(Icon::Svg(front)).size(side).color(color).into();
            layers(std::iter::once(front).chain(motive).collect()).into()
        };
        pocket(whole, front, photos)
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
        let corner = match badge {
            EntryBadge::Link => Align::End,
            EntryBadge::Cut | EntryBadge::Copied => Align::Start,
        };
        let corner = container(self.badge(badge, side))
            .align_x(corner)
            .align_y(Align::End)
            .width(side)
            .height(side);
        layers(vec![content, corner.into()]).into()
    }

    /// `side` 见方的图标上那么大的一个角标。
    pub fn badge<A: 'static>(&self, badge: EntryBadge, side: f32) -> Element<A> {
        let symbol = match badge {
            EntryBadge::Link => IconSymbol::ArrowUpRight,
            EntryBadge::Cut => IconSymbol::Scissors,
            EntryBadge::Copied => IconSymbol::Copy,
        };
        let plate_side = entry_badge_size(side);
        container(icon(self.symbol(symbol)).size(plate_side * BADGE_ICON_RATIO))
            .center()
            .width(plate_side)
            .height(plate_side)
            .background(Tone::Popover)
            .border(Tone::Outline, 1.0)
            .corner(Corner::Inner)
            .into()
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

    fn folder_front(&self) -> Option<tondo::Svg> {
        self.folder_front
            .get_or_init(|| parse_bundled(FOLDER_FRONT_SVG.as_bytes(), "folder front"))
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

    struct Marked(Option<Image>, Option<tondo_ui::Handle<Marked>>);

    const SIDE: f32 = 60.0;

    impl tondo_ui::App for Marked {
        fn view(&self, _window: tondo_ui::WindowId) -> Element<Self> {
            on_upper_corner(text("M").into(), Align::End, self.0.as_ref(), SIDE)
        }

        fn started(&mut self, handle: tondo_ui::Handle<Self>) {
            self.1 = Some(handle);
        }
    }

    /// 横的图上下空着，标记让到图的上沿；竖的图、图标上还在格子的角上。缩略图刚做好时一路滑下来，不跳。
    #[test]
    fn marks_sit_on_the_upper_edge_of_a_wide_picture() {
        use std::time::{Duration, Instant};
        use tondo::Application;
        let picture = |width: u32, height: u32| {
            let pixels = vec![255; (width * height * 4) as usize];
            Some(Image::from_rgba(width, height, pixels).unwrap())
        };
        let start = Instant::now();
        let mut canvas = tondo::Canvas::new(100, 100);
        let mut above = |runtime: &mut tondo_ui::Runtime<Marked>, frame: u64| {
            let context = tondo::FrameContext {
                now: start + Duration::from_millis(16 * frame),
                previous_frame: Duration::ZERO,
            };
            let window = tondo_ui::MAIN_WINDOW;
            runtime.paint(window, context, &mut canvas, &mut Default::default());
            runtime.bounds_of::<tondo_ui::Text>(window)[0].y
        };
        for (shown, expected) in [
            (None, 0),
            (picture(20, 40), 0),
            (picture(40, 20), SIDE as i32 / 4),
        ] {
            let mut runtime = tondo_ui::Runtime::new(Marked(shown, None));
            assert_eq!(above(&mut runtime, 0), expected);
        }

        let mut runtime = tondo_ui::Runtime::new(Marked(None, None));
        above(&mut runtime, 0);
        let handle = runtime.app().1.clone().expect("开始跑了");
        handle.update(move |app| app.0 = picture(40, 20));
        runtime.woken();
        let way: Vec<i32> = (1..60).map(|frame| above(&mut runtime, frame)).collect();
        assert!(way.is_sorted(), "{way:?}");
        assert!(way[0] < SIDE as i32 / 8, "{way:?}");
        assert_eq!(way.last(), Some(&(SIDE as i32 / 4)));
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
