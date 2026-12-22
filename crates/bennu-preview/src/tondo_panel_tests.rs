//! Tondo 画的预览面板（[`super::docked_preview`]）：不连显示服务器，画到不再动，看读屏软件那边写着什么、点了交回什么。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bennu_theme::file_icons::FileIconStyle;
use bennu_theme::icons::IconSymbol;
use file_core::FileKind;
use tondo::{
    Application, Canvas, Damage, FrameContext, InputEvent, PointerButton, Size, WindowRequests,
};
use tondo_ui::keyboard::{Key, KeyInput, Modifiers};
use tondo_ui::{space, App, Element, Runtime, WindowId, MAIN_WINDOW};

use super::{docked_preview, window_preview, PreviewHost};
use crate::engine::test_support::test_engine;
use crate::engine::{PreviewEngine, PreviewLoadSurface};
use crate::entry_icons::EntryIcon;
use crate::folder_preview::FolderPreviewMessage;
use crate::image_preview_viewport::PreviewImageViewportMessage;
use crate::preview::{
    ArchiveSummary, FileFacts, ImagePreviewContent, PreviewContent, PreviewSize, PreviewState,
    PreviewTreeEntry,
};
use crate::preview_message::{ImageStep, PreviewMessage};
use crate::text_document::{
    opened_from_bytes, FindEvent, SearchDirection, TextJump, TextPreviewDocument, TextViewerEvent,
};
use crate::text_preview::TextPreviewFormat;

struct Host {
    engine: PreviewEngine,
    sent: Vec<PreviewMessage>,
    /// 宿主换好的图：要哪张都给这张。
    picture: Option<tondo_ui::Image>,
    sized: Option<PreviewSize>,
}

impl PreviewHost for Host {
    fn preview_engine(&self) -> &PreviewEngine {
        &self.engine
    }

    fn dispatch_preview(&mut self, message: PreviewMessage) {
        self.sent.push(message);
    }

    fn file_icon_style(&self) -> FileIconStyle {
        FileIconStyle::Colored
    }

    fn entry_icon(&self, _icon: EntryIcon, side: f32) -> Element<Self> {
        space(side, side).into()
    }

    fn symbol(&self, _symbol: IconSymbol) -> tondo_ui::Icon {
        tondo_ui::Icon::Close
    }

    fn picture(&self, _handle: &bennu_ui_types::image::Handle) -> Option<tondo_ui::Image> {
        self.picture.clone()
    }

    fn preview_panel_sized(&mut self, _surface: PreviewLoadSurface, size: PreviewSize) {
        self.sized = Some(size);
    }

    fn text_view(&self) -> crate::text_view::TextViewSettings {
        crate::text_view::TextViewSettings::default()
    }
}

impl App for Host {
    fn view(&self, _window: WindowId) -> Element<Self> {
        match self.engine.preview_load_surface {
            PreviewLoadSurface::RightDockedPanel => docked_preview(self),
            PreviewLoadSurface::StandaloneWindow => window_preview(self),
        }
    }
}

const WIDTH: u32 = 320;
const HEIGHT: u32 = 400;

struct Panel {
    runtime: Runtime<Host>,
    canvas: Canvas,
    now: Instant,
}

/// 一个文本文件：预览说它打开了，引擎里也建好了它的文档。
fn text_engine(
    surface: PreviewLoadSurface,
    name: &str,
    bytes: &str,
    format: TextPreviewFormat,
) -> PreviewEngine {
    let path = PathBuf::from(format!("/data/{name}"));
    let opened = opened_from_bytes(bytes.as_bytes().to_vec(), TextJump::Start, format);
    let document = TextPreviewDocument::open(1, path.clone(), &opened).0;
    let mut engine = test_engine(surface);
    engine.preview = Some(PreviewState::Ready(PreviewContent::Text {
        path,
        opened: Arc::new(opened),
    }));
    engine.text_preview_document = Some(document);
    engine
}

impl Panel {
    fn showing(preview: PreviewState) -> Self {
        Self::with_picture(preview, None)
    }

    fn reading(name: &str, bytes: &str, format: TextPreviewFormat) -> Self {
        let surface = PreviewLoadSurface::RightDockedPanel;
        Self::with_engine(text_engine(surface, name, bytes, format), None)
    }

    fn key(&mut self, key: Key, text: Option<&str>, modifiers: Modifiers) {
        self.runtime.input(
            MAIN_WINDOW,
            InputEvent::Key(KeyInput {
                key,
                text: text.map(str::to_owned),
                modifiers,
            }),
            &mut WindowRequests::default(),
        );
        self.settle();
    }

    fn with_picture(preview: PreviewState, picture: Option<tondo_ui::Image>) -> Self {
        let mut engine = test_engine(PreviewLoadSurface::RightDockedPanel);
        engine.preview = Some(preview);
        // 像主窗口那样：打开预览前记下显示的是哪个文件。
        engine.preview_shown_path = Some(PathBuf::from("/data/shown"));
        Self::with_engine(engine, picture)
    }

    fn with_engine(engine: PreviewEngine, picture: Option<tondo_ui::Image>) -> Self {
        Self::sized(engine, picture, WIDTH)
    }

    /// 比停靠栏宽的地方（预览窗口那么宽）。
    fn sized(engine: PreviewEngine, picture: Option<tondo_ui::Image>, width: u32) -> Self {
        let mut panel = Self::unsettled(engine, picture, width);
        panel.settle();
        panel
    }

    /// 还没画：一直在动的（转圈）用 [`Self::frames`] 画几帧看，等不到不动。
    fn unsettled(engine: PreviewEngine, picture: Option<tondo_ui::Image>, width: u32) -> Self {
        let mut runtime = Runtime::new(Host {
            engine,
            sent: Vec::new(),
            picture,
            sized: None,
        });
        runtime.configure(
            MAIN_WINDOW,
            Size {
                width,
                height: HEIGHT,
            },
            1.0,
        );
        Self {
            runtime,
            canvas: Canvas::new(width, HEIGHT),
            now: Instant::now(),
        }
    }

    /// 一帧一帧画 `count` 帧，每帧过 1/60 秒。
    fn frames(&mut self, count: usize) {
        for _ in 0..count {
            self.runtime.paint(
                MAIN_WINDOW,
                FrameContext {
                    now: self.now,
                    previous_frame: Duration::ZERO,
                },
                &mut self.canvas,
                &mut Damage::default(),
            );
            self.now += Duration::from_micros(16_667);
        }
    }

    fn settle(&mut self) {
        for _ in 0..240 {
            self.runtime.paint(
                MAIN_WINDOW,
                FrameContext {
                    now: self.now,
                    previous_frame: Duration::ZERO,
                },
                &mut self.canvas,
                &mut Damage::default(),
            );
            self.now += Duration::from_micros(16_667);
            if !self.runtime.wants_frame(MAIN_WINDOW) {
                // 像平台那样等到要的时间再画（「加载中」等一会儿才出来）。
                match self.runtime.next_wakeup(MAIN_WINDOW) {
                    Some(at) => self.now = self.now.max(at),
                    None => return,
                }
            }
        }
        panic!("一直在要帧");
    }

    fn find(&mut self, words: &str) -> Option<(f64, f64)> {
        let tree = self.runtime.accessibility_tree(MAIN_WINDOW);
        tree.nodes
            .iter()
            .find(|(_, node)| node.label() == Some(words) || node.value() == Some(words))
            .and_then(|(_, node)| node.bounds())
            .map(|rect| ((rect.x0 + rect.x1) / 2.0, (rect.y0 + rect.y1) / 2.0))
    }

    /// 读屏软件那边写着 `words` 的那一块的左边和竖着的中线。
    fn left_of(&mut self, words: &str) -> Option<(f64, f64)> {
        let tree = self.runtime.accessibility_tree(MAIN_WINDOW);
        tree.nodes
            .iter()
            .find(|(_, node)| node.label() == Some(words))
            .and_then(|(_, node)| node.bounds())
            .map(|rect| (rect.x0, (rect.y0 + rect.y1) / 2.0))
    }

    fn click(&mut self, (x, y): (f64, f64)) {
        for event in [
            InputEvent::PointerMoved { x, y },
            InputEvent::PointerPressed {
                x,
                y,
                button: PointerButton::Primary,
            },
            InputEvent::PointerReleased {
                x,
                y,
                button: PointerButton::Primary,
            },
        ] {
            self.runtime
                .input(MAIN_WINDOW, event, &mut WindowRequests::default());
            self.settle();
        }
    }
}

#[test]
fn a_file_without_a_preview_shows_its_name_type_and_size() {
    let mut panel = Panel::showing(PreviewState::Ready(PreviewContent::FileFacts(FileFacts {
        path: PathBuf::from("/data/disk.img"),
        kind: FileKind::File,
        type_name: Some("Raw disk image".to_owned()),
        size: Some(2048),
    })));
    let (name_x, _) = panel.find("disk.img").expect("写着名字");
    assert!(
        (name_x - f64::from(WIDTH) / 2.0).abs() <= 1.0,
        "名字在正中：{name_x}"
    );
    assert!(
        panel
            .find("Raw\u{a0}disk\u{a0}image\u{a0}· 2.0\u{a0}KiB")
            .is_some(),
        "下面一行类型 · 大小"
    );
}

#[test]
fn an_image_that_failed_offers_to_try_again() {
    let path = PathBuf::from("/data/broken.png");
    let mut panel = Panel::showing(PreviewState::ImageError {
        path: path.clone(),
        error: "Could not decode".to_owned(),
    });
    assert!(panel.find("Could not decode").is_some());
    let retry = panel.find("Retry").expect("有重试");
    panel.click(retry);
    assert!(matches!(
        panel.runtime.app().sent[..],
        [PreviewMessage::RetryImagePreview(ref retried)] if *retried == path
    ));
}

fn red_raster(width: u32, height: u32, has_alpha: bool) -> PreviewState {
    let handle = bennu_ui_types::image::Handle::from_rgba(1, 1, vec![255, 0, 0, 255]);
    PreviewState::Ready(PreviewContent::Image(ImagePreviewContent::OriginalRaster {
        path: PathBuf::from("/data/wide.png"),
        raster_handle: handle.clone(),
        placeholder_handle: handle,
        width,
        height,
        pixel_width: width,
        has_alpha,
    }))
}

/// 换好的图，4:1，和 [`red_raster`] 说的 400×100 一个比例。
fn red() -> tondo_ui::Image {
    tondo_ui::Image::from_rgba(4, 1, [255, 0, 0, 255].repeat(4)).expect("四个像素")
}

#[test]
fn an_image_fills_the_panel_width_at_its_own_aspect_ratio() {
    // 400×100 的图在 320 宽的面板里是 320×80，上下正中：160 到 240。
    let panel = Panel::with_picture(red_raster(400, 100, false), Some(red()));
    let [r, g, b, _] = panel.canvas.rgba_at(WIDTH / 2, HEIGHT / 2);
    assert!(r > 200 && g < 50 && b < 50, "中间是图");
    assert_eq!(
        panel.canvas.rgba_at(WIDTH / 2, 150),
        panel.canvas.rgba_at(WIDTH / 2, 20),
        "图上面空着"
    );
    let [r, g, ..] = panel.canvas.rgba_at(2, HEIGHT / 2);
    assert!(r > 200 && g < 50, "小图也放大到顶满宽");
}

#[test]
fn a_transparent_image_waits_on_a_checkerboard_until_its_pixels_are_ready() {
    // 宿主还没换好图：透明图先露出棋盘格，不空着。
    let panel = Panel::with_picture(red_raster(100, 100, true), None);
    let light = panel.canvas.rgba_at(WIDTH / 2 + 2, HEIGHT / 2 + 2);
    let dark = panel.canvas.rgba_at(WIDTH / 2 + 10, HEIGHT / 2 + 2);
    assert_ne!(light, dark, "深浅相间");
}

#[test]
fn an_image_reports_its_room_and_zooms_on_the_wheel() {
    let mut panel = Panel::with_picture(red_raster(400, 100, false), Some(red()));
    assert_eq!(
        panel.runtime.app().sized,
        Some(PreviewSize {
            width: WIDTH as f32,
            height: HEIGHT as f32
        }),
        "量到的大小交给宿主：缩放、拖动按它算"
    );
    panel.runtime.input(
        MAIN_WINDOW,
        InputEvent::Scroll {
            x: 100.0,
            y: 200.0,
            axis: tondo::Axis::Vertical,
            delta: tondo::ScrollDelta::Steps(-1.0),
        },
        &mut WindowRequests::default(),
    );
    assert!(matches!(
        panel.runtime.app().sent[..],
        [PreviewMessage::PreviewImageViewport(
            PreviewLoadSurface::RightDockedPanel,
            PreviewImageViewportMessage::Zoomed(bennu_ui_types::mouse::ScrollDelta::Lines { y, .. }, at),
        )] if y == 1.0 && at == bennu_ui_types::Point::new(100.0, 200.0)
    ));
}

#[test]
fn after_a_click_plus_zooms_in_and_the_arrows_step_through_images() {
    let mut panel = Panel::with_picture(red_raster(400, 100, false), Some(red()));
    panel.click((160.0, 200.0));
    let clicked = panel.runtime.app().sent.len();
    for (key, text) in [(Key::Other, Some("+")), (Key::Right, None)] {
        panel.runtime.input(
            MAIN_WINDOW,
            InputEvent::Key(KeyInput {
                key,
                text: text.map(str::to_owned),
                modifiers: Default::default(),
            }),
            &mut WindowRequests::default(),
        );
    }
    assert!(matches!(
        panel.runtime.app().sent[clicked..],
        [
            PreviewMessage::PreviewImageViewport(
                PreviewLoadSurface::RightDockedPanel,
                PreviewImageViewportMessage::ZoomedIn,
            ),
            PreviewMessage::ImageStepRequested(ImageStep::Next),
        ]
    ));
}

#[test]
fn markdown_is_shown_rendered_and_its_keys_open_the_search() {
    let mut panel = Panel::reading(
        "README.md",
        "# Bennu\n\nA file manager.\n",
        TextPreviewFormat::Markdown,
    );
    assert!(panel.find("Bennu").is_some(), "标题渲染出来了");
    let words = panel.find("A file manager.").expect("正文渲染出来了");
    assert!(panel.find("# Bennu").is_none(), "不是原文");
    // 点进文章拿到焦点，F3、Shift+F3、Ctrl+F 交成查找。
    panel.click(words);
    let ctrl = Modifiers {
        ctrl: true,
        ..Default::default()
    };
    let shift = Modifiers {
        shift: true,
        ..Default::default()
    };
    panel.key(Key::Function(3), None, Modifiers::default());
    panel.key(Key::Function(3), None, shift);
    panel.key(Key::Other, Some("f"), ctrl);
    assert!(matches!(
        panel.runtime.app().sent[..],
        [
            PreviewMessage::TextViewer(TextViewerEvent::Find(FindEvent::Step(
                SearchDirection::Forward
            ))),
            PreviewMessage::TextViewer(TextViewerEvent::Find(FindEvent::Step(
                SearchDirection::Backward
            ))),
            PreviewMessage::TextViewer(TextViewerEvent::Find(FindEvent::OpenSearch { seed: None })),
        ]
    ));
}

#[test]
fn a_csv_file_is_shown_as_a_table() {
    let panel_rows = "name,size\nnotes.txt,12\nphoto.png,4096\n";
    let mut panel = Panel::reading("files.csv", panel_rows, TextPreviewFormat::Delimited);
    for cell in ["name", "size", "notes.txt", "4096"] {
        assert!(panel.find(cell).is_some(), "表里有 {cell}");
    }
    let (name_x, name_y) = panel.find("name").expect("表头");
    let (size_x, size_y) = panel.find("size").expect("表头");
    assert_eq!(name_y, size_y, "表头在一行");
    assert!(size_x > name_x, "一列一列往右排");
    let (_, row_y) = panel.find("notes.txt").expect("第一行");
    assert!(row_y > name_y, "数据在表头下面");
    assert!(
        panel.find("Only the first").is_none(),
        "读全了不说只显示前几行"
    );
}

fn archive_entry(
    id: usize,
    name: &str,
    kind: FileKind,
    depth: usize,
    parent: Option<usize>,
) -> PreviewTreeEntry {
    PreviewTreeEntry {
        id,
        name: name.to_owned(),
        kind,
        depth,
        parent,
        is_expanded: true,
        len: Some(2048),
        modified: None,
    }
}

fn archive(docs_open: bool) -> PreviewState {
    let mut docs = archive_entry(0, "docs", FileKind::Directory, 0, None);
    docs.is_expanded = docs_open;
    PreviewState::Ready(PreviewContent::Archive {
        entries: vec![
            docs,
            archive_entry(1, "readme.md", FileKind::File, 1, Some(0)),
            archive_entry(2, "photo.png", FileKind::File, 0, None),
        ],
        summary: ArchiveSummary {
            files: 2,
            folders: 1,
            unpacked_bytes: 4096,
            archive_bytes: 1024,
        },
    })
}

#[test]
fn an_archive_shows_its_tree_and_the_arrow_folds_a_folder() {
    let mut panel = Panel::showing(archive(true));
    for name in ["docs", "readme.md", "photo.png"] {
        assert!(panel.find(name).is_some(), "列出了 {name}");
    }
    assert!(
        panel
            .find("2 files · 1 folders · 4.0 KiB unpacked · packed to 25%")
            .is_some(),
        "底下一行总计"
    );
    let (docs_left, docs_y) = panel.left_of("docs").expect("docs");
    let (readme_left, readme_y) = panel.left_of("readme.md").expect("readme");
    assert!(
        readme_y > docs_y && readme_left > docs_left,
        "子项在下面、往里缩一层"
    );
    // 箭头在图标前面：名字左边让过间隔、图标，再往左半个箭头。
    panel.click((docs_left - 6.0 - 16.0 - 9.0, docs_y));
    assert!(matches!(
        panel.runtime.app().sent[..],
        [PreviewMessage::PreviewTreeDirectoryToggled(0)]
    ));

    let mut panel = Panel::showing(archive(false));
    assert!(panel.find("docs").is_some());
    assert!(panel.find("readme.md").is_none(), "收着的文件夹不列里面的");
    assert!(panel.find("photo.png").is_some());
}

fn font(family: &str) -> PreviewState {
    let handle = bennu_ui_types::image::Handle::from_rgba(1, 1, vec![0, 0, 0, 255]);
    PreviewState::Ready(PreviewContent::Font(Box::new(
        crate::font_preview::FontPreview {
            facts: crate::font_preview::FontFacts {
                family: family.to_owned(),
                style: Some("Regular".to_owned()),
                full_name: Some(format!("{family} Regular")),
                version: Some("Version 1.0".to_owned()),
                glyph_count: 812,
                outlines: crate::font_preview::FontOutlines::TrueType,
                variable: false,
                monospaced: true,
                faces: 1,
            },
            for_light_theme: handle.clone(),
            for_dark_theme: handle,
        },
    )))
}

#[test]
fn a_font_shows_its_name_facts_and_specimen_at_the_panel_width() {
    let mut panel = Panel::with_picture(font("Fira Sans"), Some(red()));
    assert!(panel.find("Fira Sans").is_some(), "族名");
    assert!(
        panel.find("Regular").is_some(),
        "档名（全名是族名加档名，不重复）"
    );
    // 一项里不折行：项里的空格是不折行的空格。
    let technical = crate::audio_track_text::fact_line(
        [
            "TrueType outlines",
            "Monospaced",
            "812 glyphs",
            "Version 1.0",
        ]
        .map(str::to_owned),
    );
    assert!(panel.find(&technical).is_some(), "轮廓、等宽、字形数、版本");
    // 样张 4:1，按面板宽（减去两边的边和滚动条让出的那条）缩下来。
    let (left, right, top, bottom) = red_area(&panel).expect("画了样张");
    let width = f64::from(right + 1 - left);
    assert_eq!(left, 16, "左边留着边");
    assert!(
        right < WIDTH - 16 && width > f64::from(WIDTH) / 2.0,
        "差不多占满宽：{left}..{right}"
    );
    assert!(
        (f64::from(bottom + 1 - top) - width / 4.0).abs() <= 1.0,
        "高按 4:1：{top}..{bottom}"
    );
}

/// 红色像素的范围：最左、最右、最上、最下（含）。
fn red_area(panel: &Panel) -> Option<(u32, u32, u32, u32)> {
    let reds: Vec<(u32, u32)> = (0..HEIGHT)
        .flat_map(|y| (0..WIDTH).map(move |x| (x, y)))
        .filter(|&(x, y)| panel.canvas.rgba_at(x, y) == [255, 0, 0, 255])
        .collect();
    let left = reds.iter().map(|p| p.0).min()?;
    let right = reds.iter().map(|p| p.0).max()?;
    let top = reds.iter().map(|p| p.1).min()?;
    let bottom = reds.iter().map(|p| p.1).max()?;
    Some((left, right, top, bottom))
}

fn animated(width: u32, height: u32) -> PreviewState {
    animated_lasting(width, height, None)
}

fn animated_lasting(width: u32, height: u32, duration: Option<Duration>) -> PreviewState {
    use crate::animated_image_preview::{
        AnimatedImageFrame, AnimatedImagePlayback, AnimatedImagePreview,
    };
    let path = PathBuf::from("/data/spinner.gif");
    let frame = AnimatedImageFrame {
        path: path.clone(),
        generation: 1,
        position: Duration::ZERO,
        delay: Duration::from_millis(40),
        handle: bennu_ui_types::image::Handle::from_rgba(1, 1, vec![255, 0, 0, 255]),
        width,
        height,
    };
    let preview =
        AnimatedImagePreview::new(path, frame, 1, duration, AnimatedImagePlayback::Animated)
            .expect("有大小");
    PreviewState::Ready(PreviewContent::AnimatedImage(preview))
}

#[test]
fn an_animated_image_fits_the_panel_at_its_aspect_ratio_and_waits_for_pixels() {
    let waiting = Panel::showing(animated(400, 100));
    assert_eq!(red_area(&waiting), None, "像素还没换好时不画");

    let panel = Panel::with_picture(animated(400, 100), Some(red()));
    let (left, right, top, bottom) = red_area(&panel).expect("画了这一帧");
    assert_eq!((left, right + 1), (0, WIDTH), "按宽铺满");
    assert_eq!(bottom + 1 - top, WIDTH / 4, "高按 4:1");
    let middle = top + (bottom + 1 - top) / 2;
    assert!(middle.abs_diff(HEIGHT / 2) <= 1, "竖着在中间");
}

fn song() -> PreviewState {
    PreviewState::Ready(PreviewContent::Audio {
        path: PathBuf::from("/music/morning.flac"),
        details: Box::new(crate::preview::AudioPreviewDetails {
            len: 1024,
            probe: crate::audio_preview::AudioProbe {
                duration: Some(Duration::from_secs(185)),
                duration_is_estimate: false,
                tags: crate::audio_preview::AudioTags {
                    title: Some("Morning".to_owned()),
                    artist: Some("Ada".to_owned()),
                    album: None,
                },
                stream: Default::default(),
                embedded_cover_stream: None,
                embedded_lyrics: None,
            },
        }),
        cover: None,
        lyrics: None,
    })
}

#[test]
fn a_song_shows_its_name_and_the_play_button_and_keys_reach_the_player() {
    let mut panel = Panel::showing(song());
    assert!(panel.find("Morning").is_some(), "歌名");
    assert!(panel.find("Ada").is_some(), "歌手");
    assert!(panel.find("3:05").is_some(), "时长");
    // 按钮按读屏的说法找不着名字（图标按钮），按位置：最下面一行正中是播放键。
    let tree = panel.runtime.accessibility_tree(MAIN_WINDOW);
    let play = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == tondo::accesskit::Role::Button)
        .filter_map(|(_, node)| node.bounds())
        .min_by(|a, b| {
            let middle = |rect: &tondo::accesskit::Rect| ((rect.x0 + rect.x1) / 2.0 - 160.0).abs();
            middle(a).total_cmp(&middle(b))
        })
        .expect("有按钮");
    panel.click(((play.x0 + play.x1) / 2.0, (play.y0 + play.y1) / 2.0));
    // 点一下面板（歌名那里）拿到键盘：→ 快进。
    let title = panel.find("Morning").expect("歌名");
    panel.click(title);
    panel.key(Key::Right, None, Modifiers::default());
    assert!(matches!(
        panel.runtime.app().sent[..],
        [
            PreviewMessage::AudioPreviewPlaybackToggled,
            PreviewMessage::MediaKey(crate::preview_message::MediaKeyCommand::SeekForward(_)),
        ]
    ));
}

#[test]
fn a_database_lists_its_tables_shows_the_first_one_and_a_click_picks_another() {
    use crate::sqlite_preview::{
        SqliteCell, SqliteDatabasePreview, SqliteTableData, SqliteTableSummary,
    };
    let database = SqliteDatabasePreview {
        tables: vec![
            SqliteTableSummary {
                name: "songs".to_owned(),
                row_count: 2,
            },
            SqliteTableSummary {
                name: "artists".to_owned(),
                row_count: 7,
            },
        ],
    };
    let path = PathBuf::from("/data/library.db");
    let mut engine = test_engine(PreviewLoadSurface::RightDockedPanel);
    drop(engine.start_sqlite_preview(path.clone(), &database));
    let state = engine.sqlite_preview.as_mut().expect("刚建好");
    state.table_data = Some(SqliteTableData {
        table: "songs".to_owned(),
        columns: vec!["title".to_owned(), "plays".to_owned()],
        rows: vec![
            vec![
                SqliteCell::Text("Morning".to_owned()),
                SqliteCell::Integer(12),
            ],
            vec![SqliteCell::Text("Night".to_owned()), SqliteCell::Null],
        ],
        truncated: false,
    });
    engine.preview = Some(PreviewState::Ready(PreviewContent::Sqlite(database)));
    engine.preview_shown_path = Some(path);
    let mut panel = Panel::with_engine(engine, None);
    for words in ["songs", "artists", "7", "title", "Morning", "12", "NULL"] {
        assert!(panel.find(words).is_some(), "有 {words}");
    }
    let (title_x, _) = panel.find("title").expect("列头");
    let (songs_x, _) = panel.find("songs").expect("表名");
    assert!(title_x > songs_x, "数据在表列表右边");
    let artists = panel.find("artists").expect("第二个表");
    panel.click(artists);
    assert!(matches!(
        &panel.runtime.app().sent[..],
        [PreviewMessage::SqlitePreview(
            crate::sqlite_preview::SqlitePreviewMessage::TableSelected(name)
        )] if name == "artists"
    ));
}

fn clip(frame: Option<Arc<crate::video_surface::VideoPicture>>) -> PreviewState {
    use crate::video_preview::{
        VideoColor, VideoPrimaries, VideoProbe, VideoStreamFacts, VideoTransfer, YuvMatrix,
    };
    let color = VideoColor {
        matrix: YuvMatrix::Bt709,
        transfer: VideoTransfer::Sdr,
        primaries: VideoPrimaries::Bt709,
    };
    PreviewState::Ready(PreviewContent::Video {
        path: PathBuf::from("/videos/harbor.mp4"),
        details: Arc::new(crate::preview::VideoPreviewDetails {
            len: 4096,
            probe: VideoProbe {
                duration: Some(Duration::from_secs(95)),
                container: None,
                bit_rate: None,
                video: Some(VideoStreamFacts {
                    ordinal: 0,
                    codec: "h264".to_owned(),
                    width: 1280,
                    height: 720,
                    sample_aspect: (1, 1),
                    frame_rate: Some((30, 1)),
                    rotation: 0,
                    pixel_format: None,
                    color,
                    interlaced: false,
                    bit_rate: None,
                }),
                audio_tracks: Vec::new(),
                subtitle_tracks: Vec::new(),
            },
            subtitles: Vec::new(),
        }),
        frame,
    })
}

/// 16:9 的一帧红（BT.709 有限范围的纯红），和探测到的显示比例一样（出帧计划保证）。
fn red_picture() -> Arc<crate::video_surface::VideoPicture> {
    use crate::video_preview::{VideoColor, VideoPrimaries, VideoTransfer, YuvMatrix};
    let (width, height) = (32, 18);
    let mut bytes = vec![63; width * height];
    for _ in 0..(width * height / 4) {
        bytes.extend([102, 240]);
    }
    Arc::new(crate::video_surface::VideoPicture::new(
        width as u32,
        height as u32,
        crate::video_surface::SampleDepth::Eight,
        VideoColor {
            matrix: YuvMatrix::Bt709,
            transfer: VideoTransfer::Sdr,
            primaries: VideoPrimaries::Bt709,
        },
        bytes,
    ))
}

/// 画成红色（差一两级也算）的那一块：左、右、上、下。
fn reddish_area(panel: &Panel) -> Option<(u32, u32, u32, u32)> {
    let reds: Vec<(u32, u32)> = (0..HEIGHT)
        .flat_map(|y| (0..WIDTH).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let [r, g, b, _] = panel.canvas.rgba_at(x, y);
            r > 245 && g < 10 && b < 10
        })
        .collect();
    let left = reds.iter().map(|p| p.0).min()?;
    let right = reds.iter().map(|p| p.0).max()?;
    let top = reds.iter().map(|p| p.1).min()?;
    let bottom = reds.iter().map(|p| p.1).max()?;
    Some((left, right, top, bottom))
}

#[test]
fn a_video_fills_the_width_at_its_ratio_keeps_its_place_before_the_first_frame_and_a_click_reaches_the_engine(
) {
    let mut waiting = Panel::showing(clip(None));
    assert_eq!(reddish_area(&waiting), None, "第一帧还没到");
    let name_before = waiting.find("harbor.mp4").expect("文件名");

    let mut panel = Panel::showing(clip(Some(red_picture())));
    let (left, right, top, bottom) = reddish_area(&panel).expect("画了这一帧");
    assert_eq!((left, right + 1), (0, WIDTH), "按宽铺满");
    assert!(
        (bottom + 1 - top).abs_diff(WIDTH * 9 / 16) <= 1,
        "高按 16:9"
    );
    assert_eq!(
        panel.find("harbor.mp4"),
        Some(name_before),
        "帧到了下面那块不跳"
    );
    assert!(panel.find("1:35").is_some(), "时长");

    panel.click((f64::from(WIDTH / 2), f64::from(top + 20)));
    panel.key(Key::Right, None, Modifiers::default());
    assert!(matches!(
        panel.runtime.app().sent[..],
        [
            PreviewMessage::VideoPreviewSurfacePressed,
            PreviewMessage::MediaKey(crate::preview_message::MediaKeyCommand::SeekForward(_)),
        ]
    ));
}

#[test]
fn a_wide_window_keeps_centered_content_in_its_middle() {
    let mut engine = test_engine(PreviewLoadSurface::StandaloneWindow);
    engine.preview = Some(PreviewState::Ready(PreviewContent::FileFacts(FileFacts {
        path: PathBuf::from("/data/disk.img"),
        kind: FileKind::File,
        type_name: None,
        size: None,
    })));
    let mut panel = Panel::sized(engine, None, 748);
    let (x, _) = panel.find("disk.img").expect("写着名字");
    assert!((x - 374.0).abs() <= 1.0, "在正中：{x}");
}

#[test]
fn a_wide_window_keeps_the_waiting_hint_in_its_middle() {
    let mut engine = test_engine(PreviewLoadSurface::StandaloneWindow);
    engine.preview = Some(PreviewState::Loading(PathBuf::from("/data/big.png")));
    let mut panel = Panel::unsettled(engine, None, 748);
    // 等过半秒才淡入。
    panel.frames(90);
    let (x, _) = panel.find("Loading preview...").expect("等久了露出来");
    assert!((x - 374.0).abs() <= 1.0, "在正中：{x}");
}

#[test]
fn in_the_window_a_video_fits_the_room_and_a_rounded_bar_floats_over_it_while_paused() {
    let mut engine = test_engine(PreviewLoadSurface::StandaloneWindow);
    engine.preview = Some(clip(Some(red_picture())));
    let mut panel = Panel::sized(engine, None, 748);
    let (left, _) = panel.left_of("0:00 / 1:35").expect("没在放，条一直在");
    // 条最宽 720 居中，外面留 16、里面留 10：时间不贴窗边。
    assert!(left >= 26.0, "条不贴窗边：{left}");

    panel.click((374.0, 60.0));
    assert!(matches!(
        panel.runtime.app().sent[..],
        [PreviewMessage::VideoPreviewSurfacePressed]
    ));
}

#[test]
fn in_fullscreen_a_playing_video_hides_the_bar_and_the_pointer_after_the_pointer_rests() {
    use tondo::{Application, PointerShape};
    let mut engine = test_engine(PreviewLoadSurface::StandaloneWindow);
    engine.preview = Some(clip(Some(red_picture())));
    let mut playback = crate::preview::VideoPreviewPlayback::ready(
        PathBuf::from("/videos/harbor.mp4"),
        Some(Duration::from_secs(95)),
        false,
    );
    playback.status = crate::preview::VideoPreviewPlaybackStatus::Playing;
    engine.video_preview = Some(playback);
    engine.video_fullscreen = Some(crate::engine::video_fullscreen::VideoFullscreen::PreviewWindow);
    let mut panel = Panel::sized(engine, None, 748);
    let shape = |panel: &Panel| panel.runtime.pointer_shape(MAIN_WINDOW);

    panel.runtime.input(
        MAIN_WINDOW,
        InputEvent::PointerMoved { x: 374.0, y: 100.0 },
        &mut WindowRequests::default(),
    );
    panel.frames(30);
    assert!(panel.find("0:00 / 1:35").is_some(), "一动条就出来");
    assert_eq!(shape(&panel), PointerShape::Default);

    // 放着、指针停住：过了全屏那 2 秒条和光标一起藏（[`Panel::settle`] 照要的叫醒推时间）。
    panel.settle();
    assert_eq!(shape(&panel), PointerShape::Hidden, "停够了光标藏起来");
    // 四周是黑的：窗口比 16:9 宽，左右露出来的那一条。
    assert_eq!(
        panel.canvas.rgba_at(2, 200),
        [0, 0, 0, 255],
        "画面左右是纯黑"
    );
}

/// 十句带时间轴的歌词，每句 10 秒。
fn song_with_lyrics() -> PreviewState {
    let PreviewState::Ready(PreviewContent::Audio {
        path,
        details,
        cover,
        ..
    }) = song()
    else {
        unreachable!("song() 是一首歌");
    };
    let lines = (0..10)
        .map(|index| crate::audio_preview::LyricLine {
            time: Duration::from_secs(index * 10),
            text: format!("Line {index}"),
        })
        .collect();
    PreviewState::Ready(PreviewContent::Audio {
        path,
        details,
        cover,
        lyrics: Some(Arc::new(crate::audio_preview::AudioLyrics::Synced(lines))),
    })
}

#[test]
fn in_the_window_a_song_shows_its_lyrics_beside_the_name_and_a_click_on_a_line_seeks_there() {
    let mut engine = test_engine(PreviewLoadSurface::StandaloneWindow);
    engine.preview = Some(song_with_lyrics());
    engine.preview_size = PreviewSize {
        width: 748.0,
        height: 400.0,
    };
    let mut panel = Panel::sized(engine, None, 748);
    let (title_x, _) = panel.find("Morning").expect("歌名");
    let (line_x, _) = panel.find("Line 0").expect("第一句");
    assert!(line_x > title_x, "宽窗口里歌词在名字右边");

    // 放到第五句：整列往上滑，第五句到了中间，第一句滑出去。
    let (_, line_4_at_start) = panel.find("Line 4").expect("第五句");
    let mut later = test_engine(PreviewLoadSurface::StandaloneWindow);
    later.preview = Some(song_with_lyrics());
    later.preview_size = PreviewSize {
        width: 748.0,
        height: 400.0,
    };
    let mut playback =
        crate::preview::AudioPreviewPlayback::ready(PathBuf::from("/music/morning.flac"));
    playback.position = Duration::from_secs(41);
    later.audio_preview = Some(playback);
    let mut playing = Panel::sized(later, None, 748);
    let (_, line_4) = playing.find("Line 4").expect("第五句");
    let (_, line_0) = playing.find("Line 0").expect("第一句还在树里");
    assert!(
        line_4 < line_4_at_start,
        "整列往上滑了：{line_4_at_start} → {line_4}"
    );
    assert!(line_0 < 20.0, "第一句滑到上面去了：{line_0}");

    let line = panel.find("Line 6").expect("第七句");
    panel.click(line);
    assert!(
        matches!(
            panel.runtime.app().sent[..],
            [PreviewMessage::AudioLyricsLineSelected(6)]
        ),
        "{:?}",
        panel.runtime.app().sent
    );
}

#[test]
fn in_the_window_the_waveform_is_the_progress_bar_and_a_click_seeks_there() {
    let mut engine = test_engine(PreviewLoadSurface::StandaloneWindow);
    engine.preview = Some(song());
    engine.preview_size = PreviewSize {
        width: 748.0,
        height: 400.0,
    };
    let mut analysis =
        crate::preview::AudioAnalysis::new(PathBuf::from("/music/morning.flac"), 1024);
    analysis.waveform =
        crate::preview::AudioAnalysisState::Ready(Arc::new(crate::audio_preview::AudioWaveform {
            levels: vec![0.5; 400],
            duration: Duration::from_secs(185),
        }));
    engine.audio_analysis = Some(analysis);
    let mut panel = Panel::sized(engine, None, 748);
    assert!(panel.find("Waveform").is_some(), "上面一行能切换两种图");
    // 进度图在「波形 / 声谱图」那行下面：点它的正中。
    let (_, switch_y) = panel.find("Waveform").expect("切换");
    panel.click((374.0, switch_y + 50.0));
    let sent = &panel.runtime.app().sent;
    assert!(
        matches!(
            sent[..],
            [
                PreviewMessage::AudioPreviewSeekRequested(seconds),
                PreviewMessage::AudioPreviewSeekCommitted,
            ] if (seconds - 92.5).abs() < 2.0
        ),
        "{sent:?}"
    );
}

#[test]
fn in_the_window_an_image_sits_on_black_with_a_zoom_bar_and_i_toggles_its_info() {
    let mut engine = test_engine(PreviewLoadSurface::StandaloneWindow);
    engine.preview = Some(red_raster(64, 36, false));
    engine.preview_shown_path = Some(PathBuf::from("/data/shown"));
    engine.preview_size = PreviewSize {
        width: 748.0,
        height: 400.0,
    };
    let mut panel = Panel::sized(engine, None, 748);
    assert_eq!(
        panel.canvas.rgba_at(2, 200),
        [0, 0, 0, 255],
        "图片四周是黑的"
    );
    // 指针一动浮出缩放条；没在 1:1 时那个钮写着 1:1。
    panel.runtime.input(
        MAIN_WINDOW,
        InputEvent::PointerMoved { x: 374.0, y: 200.0 },
        &mut WindowRequests::default(),
    );
    panel.frames(30);
    let actual = panel.find("1:1").expect("缩放条浮出来了");
    panel.click(actual);
    panel.click((374.0, 200.0));
    panel.key(Key::Other, Some("i"), Modifiers::default());
    let sent = &panel.runtime.app().sent;
    assert!(
        sent.iter().any(|message| matches!(
            message,
            PreviewMessage::PreviewImageViewport(
                PreviewLoadSurface::StandaloneWindow,
                crate::image_preview_viewport::PreviewImageViewportMessage::FitOrActualToggled
            )
        )),
        "{sent:?}"
    );
    assert!(
        matches!(sent.last(), Some(PreviewMessage::ImageInfoToggled)),
        "窗口里 I 开关信息层：{sent:?}"
    );
}

#[test]
fn a_folder_shows_its_tree_and_a_row_can_be_selected_and_opened() {
    let root = PathBuf::from("/data/shown");
    let entry = |name: &str, kind, len| {
        let metadata = file_core::EntryMetadata {
            len,
            ..Default::default()
        };
        file_core::DirectoryEntry::new(root.join(name), kind, metadata, false)
    };
    let listing = vec![
        entry("docs", FileKind::Directory, 0),
        entry("photo.png", FileKind::File, 2048),
    ];
    let mut folder =
        crate::folder_preview::FolderPreview::new(root.clone(), listing, Default::default());
    drop(folder.begin(1, 1));
    let mut panel = Panel::showing(PreviewState::Ready(PreviewContent::Folder(Box::new(
        folder,
    ))));

    for words in ["docs", "Reading…", "photo.png", "2.0 KiB"] {
        assert!(panel.find(words).is_some(), "列出了 {words}");
    }
    assert!(
        panel
            .find("Calculating… 1 files · 1 folders · 2.0 KiB in total")
            .is_some(),
        "底下一行总计"
    );

    let photo = panel.find("photo.png").expect("photo");
    panel.click(photo);
    panel.click(photo);
    assert!(panel.runtime.app().sent.iter().any(|sent| matches!(
        sent,
        PreviewMessage::FolderPreview(FolderPreviewMessage::Selected(path))
            if *path == root.join("photo.png")
    )));
    assert!(panel.runtime.app().sent.iter().any(|sent| matches!(
        sent,
        PreviewMessage::FolderEntryOpened { path, kind: FileKind::File }
            if *path == root.join("photo.png")
    )));
}

#[path = "tondo_window_tests.rs"]
mod window;
