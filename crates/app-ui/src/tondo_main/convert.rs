//! 转换格式：最上面快捷设置，中间每类媒体一块（图片、视频、声音），下面存到哪。次要的选项收在每块的「更多」里，
//! 平常只露格式和质量。视频那一块在 `convert_video.rs`，快捷设置和预设那一行在 `convert_presets.rs`，
//! 把引擎能调的全列出来的二级页在 `convert_advanced.rs`。

use bennu_theme::icons::IconSymbol;
use file_core::{
    AudioChannelSpec, ConversionEncoderAvailability, ConversionQualityPreset, PhotoMetadata,
};
use tondo_ui::{
    button, column, container, fill, gathering, icon, icon_button, item, pages, paragraph, row,
    rule, segmented, select, space, text, text_input, tooltip, Align, Corner, Edges, Element, Icon,
    TextSize, Tone,
};

use super::dialogs::{error, field, framed_scrolling};
use super::{convert_advanced, convert_presets as presets, convert_video, MainShell};
use crate::app::asks::sources_subject;
use crate::app::convert::ConvertMessage;
use crate::model::{
    extra_args_message, AudioConvertOptions, AudioEdit, ConvertEdit, ConvertInputError,
    ConvertPage, ConvertState, ImageConvertOptions, ImageEdit, MediaOptions, MediaSection, Message,
    QualityChoice, QualityControl, QualitySelection, ResizeChoice, ResizeSelection, SectionEdit,
    AUDIO_TARGET_FORMATS, IMAGE_TARGET_FORMATS, QUALITY_PRESETS, RESIZE_PERCENT_CHOICES,
    SIZE_UNITS,
};

pub(super) const WIDTH: f32 = 600.0;
const NOTICE_ICON: f32 = 14.0;
const FORMAT_WIDTH: f32 = 240.0;
pub(super) const CONTROL_WIDTH: f32 = 170.0;
const TARGET_SIZE_WIDTH: f32 = 120.0;
const SIZE_UNIT_WIDTH: f32 = 90.0;

/// 卡片里的一行。
/// 一行和它的名字：选别的格式时多了少了的几行按名字认。
pub(super) type Row = (String, Element<MainShell>);

/// Esc：在高级页是返回，在第一页是不做了。
pub(super) fn dismissal(state: &ConvertState) -> Message {
    match state.page {
        ConvertPage::Main => Message::DismissFloating,
        ConvertPage::Advanced => edit(ConvertEdit::Page(ConvertPage::Main)),
    }
}

/// 两页之间左右滑。
pub(super) fn convert(shell: &MainShell, state: &ConvertState) -> Element<MainShell> {
    let (depth, page) = match state.page {
        ConvertPage::Main => (0, main_page(shell, state)),
        ConvertPage::Advanced => (1, convert_advanced::advanced_page(shell, state)),
    };
    pages(depth, page.key(depth)).into()
}

fn main_page(shell: &MainShell, state: &ConvertState) -> Element<MainShell> {
    let encoders = state.probed_encoders();
    let mut body = vec![field(tr!("Quick settings"), presets::quick_settings(state))];
    if let Some(section) = &state.image {
        body.push(image_section(section, encoders));
    }
    if let Some(section) = &state.video {
        body.push(convert_video::video_section(section, encoders));
    }
    if let Some(section) = &state.audio {
        body.push(audio_section(section, encoders));
    }
    body.push(output(shell, state));
    body.push(advanced_entry(state));
    // 没探测完不提示：探测很快，先出一行再没了只会让框跳一下。
    if encoders.is_some_and(|encoders| encoders.is_empty()) {
        body.push(ffmpeg_notice(shell).key("没有编码器"));
    }
    let input_error = state.input_error();
    let ready = input_error.is_none();
    body.extend(
        input_error
            .and_then(|problem| input_error_text(state, problem))
            .map(error),
    );
    framed_scrolling(
        tr!("Convert Format"),
        Some(sources_subject(&state.sources())),
        body,
        vec![super::dialogs::cancel(), submit_button(ready)],
    )
}

pub(super) fn submit_button(ready: bool) -> Element<MainShell> {
    let mut submit = button(tr!("Convert")).primary();
    if ready {
        submit = submit.on_press(|shell: &mut MainShell| {
            shell.dispatch(Message::Convert(ConvertMessage::Submitted));
        });
    }
    submit.into()
}

/// 进高级页的一行；右边灰字是设过几项。
fn advanced_entry(state: &ConvertState) -> Element<MainShell> {
    let count = state.advanced_count();
    let summary = match count {
        0 => String::new(),
        _ => tr!("%1 changed", count),
    };
    let entry = item(
        row![
            text(tr!("Advanced")),
            space(fill(), 0),
            muted(summary),
            icon(Icon::ChevronRight).size(NOTICE_ICON).tone(Tone::Muted),
        ]
        .gap(8.0)
        .align(Align::Center)
        .padding(Edges::symmetric(8.0, 0.0)),
    )
    .on_press(dispatching(edit(ConvertEdit::Page(ConvertPage::Advanced))));
    entry.into()
}

pub(super) fn dispatching(message: Message) -> impl Fn(&mut MainShell) + 'static {
    move |shell: &mut MainShell| shell.dispatch(message.clone())
}

pub(super) fn edit(edit: ConvertEdit) -> Message {
    Message::Convert(ConvertMessage::Edit(edit))
}

/// 空着就放在原文件旁边；能手打，右边按钮开选目录的框。
fn output(shell: &MainShell, state: &ConvertState) -> Element<MainShell> {
    let typed = text_input(&state.output_directory_text)
        .placeholder(tr!("Next to the original files"))
        .on_change(|shell: &mut MainShell, text| {
            shell.dispatch(edit(ConvertEdit::OutputDirectory(text)));
        })
        .width(fill());
    let choose = icon_button(shell.pictures.symbol(IconSymbol::FolderOpen)).on_press(dispatching(
        Message::Convert(ConvertMessage::OutputDirectoryBrowse),
    ));
    field(
        tr!("Save to"),
        row![typed, tooltip(choose, tr!("Choose directory"))]
            .gap(6.0)
            .align(Align::Center)
            .into(),
    )
}

fn ffmpeg_notice(shell: &MainShell) -> Element<MainShell> {
    row![
        icon(shell.pictures.symbol(IconSymbol::TriangleAlert)).size(NOTICE_ICON),
        paragraph(tr!(
            "ffmpeg is not installed, so video, audio and some image formats cannot be converted."
        )),
    ]
    .gap(6.0)
    .align(Align::Center)
    .into()
}

/// 缺编码器不出红字：上面那句 ffmpeg 没装已经说了。
pub(super) fn input_error_text(state: &ConvertState, error: ConvertInputError) -> Option<String> {
    match error {
        ConvertInputError::MissingEncoder => None,
        ConvertInputError::TargetSize => Some(tr!("Enter a number for the target size.")),
        ConvertInputError::LongEdge => Some(tr!("Enter the long edge in pixels.")),
        ConvertInputError::Trim => Some(tr!(
            "Write times like 1:30 or 0:01:30.5, with the end after the start."
        )),
        ConvertInputError::OutputDirectory => Some(tr!("Enter an absolute path.")),
        ConvertInputError::Advanced(knob) => Some(tr!(
            "“%1” in Advanced is not valid.",
            state.knob_label(knob)
        )),
        ConvertInputError::ExtraArgs(error) => Some(extra_args_message(&error)),
    }
}

fn image_section(
    section: &MediaSection<ImageConvertOptions>,
    encoders: Option<&ConversionEncoderAvailability>,
) -> Element<MainShell> {
    let options = &section.options;
    let formats = available_formats(&IMAGE_TARGET_FORMATS, encoders, |encoders, format| {
        encoders.supports_lossy_image(format)
    });
    let mut rows = vec![format_row(formats, options.target_format, |format| {
        image_edit(SectionEdit::Options(ImageEdit::Format(format)))
    })];
    rows.extend(quality_rows(options, image_edit));
    let mut summary: Vec<String> = resize_summary(&options.resize).into_iter().collect();
    let mut more = resize_rows(
        &options.resize,
        |choice| image_edit(SectionEdit::Options(ImageEdit::Resize(choice))),
        |text| image_edit(SectionEdit::Options(ImageEdit::LongEdge(text))),
    );
    // 别的格式写不进这些信息，不放一个不起作用的选项。
    if options.target_format.carries_photo_metadata() {
        if options.metadata == PhotoMetadata::Strip {
            summary.push(tr!("No photo info"));
        }
        more.push(photo_metadata_row(options.metadata));
    }
    rows.extend(more_rows(section, summary, image_edit, more));
    section_card(tr!("Images"), section, rows)
}

fn audio_section(
    section: &MediaSection<AudioConvertOptions>,
    encoders: Option<&ConversionEncoderAvailability>,
) -> Element<MainShell> {
    let options = &section.options;
    let formats = available_formats(&AUDIO_TARGET_FORMATS, encoders, |encoders, format| {
        encoders.supports_audio(format)
    });
    let mut rows = vec![format_row(formats, options.target_format, |format| {
        audio_edit(SectionEdit::Options(AudioEdit::Format(format)))
    })];
    rows.extend(quality_rows(options, audio_edit));
    let summary = channels_summary(options.channels).into_iter().collect();
    let more = vec![channels_row(options.channels, |channels| {
        audio_edit(SectionEdit::Options(AudioEdit::Channels(channels)))
    })];
    rows.extend(more_rows(section, summary, audio_edit, more));
    section_card(tr!("Audio"), section, rows)
}

pub(super) fn image_edit(edit: SectionEdit<ImageEdit>) -> Message {
    Message::Convert(ConvertMessage::Edit(ConvertEdit::Image(edit)))
}

pub(super) fn audio_edit(edit: SectionEdit<AudioEdit>) -> Message {
    Message::Convert(ConvertMessage::Edit(ConvertEdit::Audio(edit)))
}

/// 小标题：`图片 · 3 个 · PNG、JPEG · 12 MiB`，下面一块底色，行和行之间一条细线。
pub(super) fn section_card<O>(
    kind: String,
    section: &MediaSection<O>,
    rows: Vec<Row>,
) -> Element<MainShell> {
    let sources = &section.sources;
    let count = sources.paths.len();
    let size = bennu_localization::format_file_size(sources.total_bytes);
    let formats = sources.format_summary(&tr!(", "));
    let heading = match formats.is_empty() {
        true => tr!("%1 · %2 files · %3", kind, count, size),
        false => tr!("%1 · %2 files · %3 · %4", kind, count, formats, size),
    };
    card(heading, rows)
}

/// 小标题加一块底色，行和行之间一条细线。
pub(super) fn card(heading: String, rows: Vec<Row>) -> Element<MainShell> {
    let lined = rows.into_iter().enumerate().map(|(index, (name, row))| {
        let lined = match index {
            0 => row,
            _ => column![rule(), row].gap(2.0).into(),
        };
        lined.key(name)
    });
    let card = container(gathering(lined.collect()).gap(2.0))
        .background(Tone::Raised)
        .corner(Corner::Control)
        .padding(Edges::symmetric(2.0, 12.0))
        .width(fill());
    field(heading, card.into())
}

/// 左边名字（下面可以有一行灰字），右边控件。
pub(super) fn control_row(
    label: String,
    caption: Option<String>,
    control: impl Into<Element<MainShell>>,
) -> Row {
    let mut words = vec![Element::from(text(label.as_str()))];
    words.extend(caption.map(|caption| {
        paragraph(caption)
            .size(TextSize::Caption)
            .tone(Tone::Muted)
            .into()
    }));
    let line = row![
        tondo_ui::column(words).gap(2.0).width(fill()),
        container(control).named(label.clone()),
    ]
    .gap(12.0)
    .align(Align::Center)
    .padding(Edges::symmetric(8.0, 0.0))
    .width(fill());
    (label, line.into())
}

pub(super) fn muted(words: String) -> Element<MainShell> {
    text(words).tone(Tone::Muted).into()
}

/// 几段里选一段：选了第几段发哪个消息。
pub(super) fn choices<T: Copy + PartialEq + 'static>(
    options: Vec<(T, String)>,
    selected: T,
    message: impl Fn(T) -> Message + 'static,
) -> Element<MainShell> {
    let chosen = options
        .iter()
        .position(|(each, _)| *each == selected)
        .expect("选着的在列着的里面");
    let values: Vec<T> = options.iter().map(|(each, _)| *each).collect();
    segmented(options.into_iter().map(|(_, label)| label), chosen)
        .on_select(move |shell: &mut MainShell, index| shell.dispatch(message(values[index])))
        .into()
}

/// 探测完之前列出全部格式：探测很快，回来以后编不了的格式会自己退掉。
pub(super) fn available_formats<F: Copy>(
    formats: &[F],
    encoders: Option<&ConversionEncoderAvailability>,
    supports: impl Fn(&ConversionEncoderAvailability, F) -> bool,
) -> Vec<F> {
    formats
        .iter()
        .copied()
        .filter(|format| encoders.is_none_or(|encoders| supports(encoders, *format)))
        .collect()
}

/// 格式多得分段放不下，用下拉。
pub(super) fn format_row<F>(
    formats: Vec<F>,
    selected: F,
    message: impl Fn(F) -> Message + 'static,
) -> Row
where
    F: Copy + PartialEq + std::fmt::Display + 'static,
{
    let chosen = formats
        .iter()
        .position(|format| *format == selected)
        .expect("选着的格式在列着的里面");
    let labels: Vec<String> = formats.iter().map(ToString::to_string).collect();
    let pick = select(labels, chosen)
        .on_select(move |shell: &mut MainShell, index| shell.dispatch(message(formats[index])))
        .width(FORMAT_WIDTH);
    control_row(tr!("Format"), None, pick)
}

/// 无损格式没有这一行；GIF 只有档位；其余是档位加「按大小」，选了按大小再多一行填多大。
pub(super) fn quality_rows<O: MediaOptions>(
    options: &O,
    wrap: fn(SectionEdit<O::Edit>) -> Message,
) -> Vec<Row>
where
    O::Edit: 'static,
{
    let quality = options.quality();
    let presets = || {
        QUALITY_PRESETS
            .into_iter()
            .map(|preset| (QualityChoice::Preset(preset), preset_label(preset)))
            .collect::<Vec<_>>()
    };
    let quality_row = |options, selected| {
        control_row(
            tr!("Quality"),
            None,
            choices(options, selected, move |choice| {
                wrap(SectionEdit::Quality(choice))
            }),
        )
    };
    match options.quality_control() {
        QualityControl::Lossless => Vec::new(),
        QualityControl::PresetOnly => {
            vec![quality_row(
                presets(),
                QualityChoice::Preset(quality.preset),
            )]
        }
        QualityControl::PresetOrSize => {
            let choice = quality.choice();
            let mut options = presets();
            options.push((QualityChoice::TargetSize, tr!("By size")));
            let mut rows = vec![quality_row(options, choice)];
            if choice == QualityChoice::TargetSize {
                rows.push(target_size_row(quality, wrap));
            }
            rows
        }
    }
}

/// 只填数字，单位在后面的下拉里选。
fn target_size_row<E: 'static>(
    quality: &QualitySelection,
    wrap: fn(SectionEdit<E>) -> Message,
) -> Row {
    let size = text_input(&quality.target_size_text)
        .on_change(move |shell: &mut MainShell, text| {
            shell.dispatch(wrap(SectionEdit::TargetSize(text)));
        })
        .width(TARGET_SIZE_WIDTH);
    let chosen = SIZE_UNITS
        .iter()
        .position(|unit| *unit == quality.target_size_unit)
        .expect("选着的单位在列着的里面");
    let unit = select(SIZE_UNITS.iter().map(ToString::to_string), chosen)
        .on_select(move |shell: &mut MainShell, index| {
            shell.dispatch(wrap(SectionEdit::TargetSizeUnit(SIZE_UNITS[index])));
        })
        .width(SIZE_UNIT_WIDTH);
    let unit = container(unit).named(tr!("Unit"));
    control_row(
        tr!("Target size per file"),
        None,
        row![size, unit].gap(6.0).align(Align::Center),
    )
}

fn preset_label(preset: ConversionQualityPreset) -> String {
    match preset {
        ConversionQualityPreset::Low => tr!("Low"),
        ConversionQualityPreset::Medium => tr!("Medium"),
        ConversionQualityPreset::High => tr!("High"),
    }
}

/// 「更多」：收着时右边灰字列出改过的，全是默认就空着；点了展开下面几行。
pub(super) fn more_rows<O: MediaOptions>(
    section: &MediaSection<O>,
    summary: Vec<String>,
    wrap: fn(SectionEdit<O::Edit>) -> Message,
    rows: Vec<Row>,
) -> Vec<Row> {
    let chevron = match section.more_expanded {
        true => Icon::ChevronDown,
        false => Icon::ChevronRight,
    };
    let toggle = item(
        row![
            text(tr!("More")),
            space(fill(), 0),
            muted(summary.join(" · ")),
            icon(chevron).size(NOTICE_ICON).tone(Tone::Muted),
        ]
        .gap(8.0)
        .align(Align::Center)
        .padding(Edges::symmetric(8.0, 0.0)),
    )
    .on_press(dispatching(wrap(SectionEdit::MoreToggled)));
    let mut all = vec![(tr!("More"), toggle.into())];
    if section.more_expanded {
        all.extend(rows);
    }
    all
}

pub(super) fn resize_summary(resize: &ResizeSelection) -> Option<String> {
    match resize.choice {
        ResizeChoice::Percent(percent) if percent >= 100 => None,
        ResizeChoice::Percent(percent) => Some(format!("{percent}%")),
        ResizeChoice::LongEdge => Some(tr!("Long edge %1", resize.long_edge_text.trim())),
    }
}

/// 缩放：百分比或「长边」；选了长边再多一行填像素。
pub(super) fn resize_rows(
    resize: &ResizeSelection,
    choose: impl Fn(ResizeChoice) -> Message + 'static,
    long_edge_changed: impl Fn(String) -> Message + 'static,
) -> Vec<Row> {
    let options = RESIZE_PERCENT_CHOICES
        .into_iter()
        .map(|percent| (ResizeChoice::Percent(percent), format!("{percent}%")))
        .chain([(ResizeChoice::LongEdge, tr!("Long edge"))])
        .collect();
    let mut rows = vec![control_row(
        tr!("Resize"),
        None,
        choices(options, resize.choice, choose),
    )];
    if resize.choice == ResizeChoice::LongEdge {
        let pixels = text_input(&resize.long_edge_text)
            .placeholder("1920")
            .on_change(move |shell: &mut MainShell, text| {
                shell.dispatch(long_edge_changed(text));
            })
            .width(CONTROL_WIDTH);
        rows.push(control_row(
            tr!("Long edge up to"),
            None,
            row![pixels, muted(tr!("px"))].gap(6.0).align(Align::Center),
        ));
    }
    rows
}

/// 拍摄时间、相机、GPS、颜色配置；去掉时连位置一起去掉，发给别人放心些。
pub(super) fn photo_metadata_row(selected: PhotoMetadata) -> Row {
    let options = vec![
        (PhotoMetadata::Keep, tr!("Keep")),
        (PhotoMetadata::Strip, tr!("Remove")),
    ];
    control_row(
        tr!("Photo info"),
        Some(tr!("Date taken, camera, location and color profile")),
        choices(options, selected, |metadata| {
            image_edit(SectionEdit::Options(ImageEdit::Metadata(metadata)))
        }),
    )
}

pub(super) fn channels_summary(channels: AudioChannelSpec) -> Option<String> {
    (channels == AudioChannelSpec::Mono).then(|| tr!("Mono"))
}

pub(super) fn channels_row(
    selected: AudioChannelSpec,
    message: impl Fn(AudioChannelSpec) -> Message + 'static,
) -> Row {
    let options = vec![
        (AudioChannelSpec::Keep, tr!("Keep")),
        (AudioChannelSpec::Mono, tr!("Mono")),
    ];
    control_row(tr!("Channels"), None, choices(options, selected, message))
}

/// 与界面上其余大小写法一致（KiB/MiB/GiB），中英文都不翻。
impl std::fmt::Display for crate::model::SizeUnit {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::KiB => "KiB",
            Self::MiB => "MiB",
            Self::GiB => "GiB",
        })
    }
}
