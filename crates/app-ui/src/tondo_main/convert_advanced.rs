//! 转换格式的高级页：按媒体种类把引擎能调的全列出来，底下是将要执行的命令。

use bennu_theme::icons::IconSymbol;
use file_core::ConversionPreview;
use tondo_ui::{
    button, column, container, fill, gathering, icon_button, paragraph, row, scroll, select, space,
    text, text_input, tooltip, Align, Corner, Edges, Element, Length, TextSize, Tone,
};

use super::convert::{
    audio_edit, card, control_row, dispatching, edit, image_edit, input_error_text,
    photo_metadata_row, submit_button, Row, CONTROL_WIDTH,
};
use super::convert_video::{rotation_row, sound_row, trim_row, video_edit};
use super::dialogs::{actions, error, field};
use super::MainShell;
use crate::model::{
    ConvertEdit, ConvertPage, ConvertState, Knob, KnobControl, KnobGroup, KnobGroupKind, KnobRow,
    MediaOptions, MediaSection, Message, SectionEdit, VideoTarget,
};

const SELECT_WIDTH: f32 = 240.0;
/// 命令再长也只占这么高，多出来的在里面滚。
const COMMAND_HEIGHT: f32 = 120.0;

pub(super) fn advanced_page(shell: &MainShell, state: &ConvertState) -> Element<MainShell> {
    let back = icon_button(shell.pictures.symbol(IconSymbol::ArrowLeft))
        .on_press(dispatching(edit(ConvertEdit::Page(ConvertPage::Main))));
    let heading = row![
        tooltip(back, tr!("Back")),
        text(tr!("Advanced")).size(TextSize::Title),
    ]
    .gap(8.0)
    .align(Align::Center);

    let input_error = state.input_error();
    let ready = input_error.is_none();
    let mut buttons: Vec<Element<MainShell>> = Vec::new();
    if state.advanced_count() > 0 {
        buttons.push(
            button(tr!("Restore defaults"))
                .plain()
                .on_press(dispatching(edit(ConvertEdit::AdvancedReset)))
                .into(),
        );
    }
    buttons.push(submit_button(ready));

    let body = scroll(gathering(cards(state)).gap(10.0))
        .height(Length::Shrink)
        .flush();
    let mut page: Vec<Element<MainShell>> = vec![heading.into(), body];
    page.extend(command_preview(state));
    page.extend(
        input_error
            .and_then(|problem| input_error_text(state, problem))
            .map(error),
    );
    page.push(space(0, 4).into());
    page.push(actions(buttons));
    column(page).gap(12.0).height(Length::Shrink).into()
}

fn cards(state: &ConvertState) -> Vec<Element<MainShell>> {
    // 有哪些项要看编码器。
    let Some(encoders) = state.probed_encoders() else {
        return vec![text(tr!("Checking encoders...")).tone(Tone::Muted).into()];
    };
    let mut cards = Vec::new();
    if let Some(section) = &state.image {
        let options = &section.options;
        cards.extend(section_cards(
            section,
            options.knob_groups(encoders),
            image_edit,
            |kind| match kind {
                KnobGroupKind::Picture if options.target_format.carries_photo_metadata() => {
                    vec![photo_metadata_row(options.metadata)]
                }
                _ => Vec::new(),
            },
        ));
    }
    if let Some(section) = &state.video {
        let options = &section.options;
        let single = section.sources.paths.len() == 1;
        cards.extend(section_cards(
            section,
            options.knob_groups(encoders),
            video_edit,
            |kind| {
                let video = matches!(options.target, VideoTarget::Video(_));
                let has_sound_choice = matches!(
                    options.target,
                    VideoTarget::Video(format) if format != file_core::VideoTargetFormat::Gif
                );
                let mut extra = Vec::new();
                if kind == KnobGroupKind::Picture && video {
                    extra.push(rotation_row(options.clip.rotation));
                }
                if kind == KnobGroupKind::Container {
                    if has_sound_choice {
                        extra.push(sound_row(options.clip.sound));
                    }
                    if single {
                        extra.push(trim_row(&options.clip));
                    }
                }
                extra
            },
        ));
    }
    if let Some(section) = &state.audio {
        let single = section.sources.paths.len() == 1;
        let mut groups = section.options.knob_groups(encoders);
        // 几段不一样的声音共用一组时间没意义。
        if !single {
            for group in &mut groups {
                group
                    .rows
                    .retain(|row| !matches!(row.knob, Knob::TrimStart | Knob::TrimEnd));
            }
        }
        cards.extend(section_cards(section, groups, audio_edit, |_| Vec::new()));
    }
    cards
}

/// 一类媒体的几张卡片。`own` 是对话框原有、和这一组放一起的行。
fn section_cards<O: MediaOptions>(
    section: &MediaSection<O>,
    groups: Vec<KnobGroup>,
    wrap: fn(SectionEdit<O::Edit>) -> Message,
    own: impl Fn(KnobGroupKind) -> Vec<Row>,
) -> Vec<Element<MainShell>>
where
    O::Edit: 'static,
{
    let choices = section.options.advanced();
    groups
        .into_iter()
        .filter_map(|group| {
            let mut rows: Vec<Row> = group
                .rows
                .into_iter()
                .map(|row| {
                    let value = choices.get(row.knob).to_owned();
                    let knob = row.knob;
                    knob_row(row, value, move |value| {
                        wrap(SectionEdit::Advanced(knob, value))
                    })
                })
                .collect();
            rows.extend(own(group.kind));
            (!rows.is_empty()).then(|| card(group.title.clone(), rows).key(group.title))
        })
        .collect()
}

fn knob_row(spec: KnobRow, value: String, message: impl Fn(String) -> Message + 'static) -> Row {
    match spec.control {
        // 附加参数很长，独占一行。
        KnobControl::Text { placeholder } if spec.knob == Knob::ExtraArgs => {
            let input = text_field(&value, placeholder, fill(), message);
            let mut words = vec![Element::from(text(spec.label.as_str()))];
            words.extend(spec.caption.map(|caption| {
                paragraph(caption)
                    .size(TextSize::Caption)
                    .tone(Tone::Muted)
                    .into()
            }));
            words.push(container(input).named(spec.label.clone()).into());
            let line = tondo_ui::column(words)
                .gap(6.0)
                .padding(Edges::symmetric(8.0, 0.0));
            (spec.label, line.into())
        }
        KnobControl::Text { placeholder } => {
            let input = text_field(&value, placeholder, CONTROL_WIDTH.into(), message);
            control_row(spec.label, spec.caption, input)
        }
        KnobControl::Number(range) => {
            let placeholder = format!("{}–{}", range.start(), range.end());
            let input = text_field(&value, placeholder, CONTROL_WIDTH.into(), message);
            control_row(spec.label, spec.caption, input)
        }
        KnobControl::Choice(options) => {
            let chosen = options
                .iter()
                .position(|(key, _)| *key == value)
                .map_or(0, |index| index + 1);
            let (keys, labels): (Vec<&'static str>, Vec<String>) = options.into_iter().unzip();
            let labels = std::iter::once(tr!("Default")).chain(labels);
            let pick = select(labels, chosen)
                .on_select(move |shell: &mut MainShell, index| {
                    let key = index.checked_sub(1).map_or("", |index| keys[index]);
                    shell.dispatch(message(key.to_owned()));
                })
                .width(SELECT_WIDTH);
            control_row(spec.label, spec.caption, pick)
        }
    }
}

fn text_field(
    value: &str,
    placeholder: String,
    width: Length,
    message: impl Fn(String) -> Message + 'static,
) -> Element<MainShell> {
    text_input(value)
        .placeholder(placeholder)
        .on_change(move |shell: &mut MainShell, typed| shell.dispatch(message(typed)))
        .width(width)
        .into()
}

/// 每类第一个文件将要跑的命令，能选中复制。
fn command_preview(state: &ConvertState) -> Option<Element<MainShell>> {
    let previews = state.previews();
    if previews.is_empty() {
        return None;
    }
    let command = |line: String| -> Element<MainShell> {
        paragraph(line)
            .size(TextSize::Caption)
            .selectable(true)
            .width(fill())
            .into()
    };
    let note = |words: String| -> Element<MainShell> {
        paragraph(words)
            .size(TextSize::Caption)
            .tone(Tone::Muted)
            .into()
    };
    let mut lines = Vec::new();
    for preview in previews {
        match preview {
            Ok(ConversionPreview::Commands(commands)) => {
                lines.extend(commands.into_iter().map(command));
            }
            Ok(ConversionPreview::SizeSearch(first)) => {
                lines.push(note(tr!(
                    "Converting by size encodes several times with different quality values."
                )));
                lines.push(command(first));
            }
            Ok(ConversionPreview::BuiltInEncoder) => lines.push(note(tr!(
                "This image format is written by the built-in encoder, without ffmpeg."
            ))),
            Ok(ConversionPreview::NeedsDuration) => lines.push(note(tr!(
                "The bitrate is worked out from the duration, which is not known yet."
            ))),
            Err(problem) => lines.push(error(problem)),
        }
    }
    let shown = container(scroll(tondo_ui::column(lines).gap(6.0)).height(Length::Shrink))
        .background(Tone::Raised)
        .corner(Corner::Control)
        .padding(Edges::symmetric(8.0, 12.0))
        .max_height(COMMAND_HEIGHT)
        .width(fill());
    Some(field(tr!("Command for the first file"), shown.into()))
}

#[cfg(test)]
mod tests {
    use tondo::{Application, Canvas, Damage, FrameContext, Size};
    use tondo_ui::{Button, Runtime, TextBlock, MAIN_WINDOW};

    use super::*;
    use crate::model::{
        ConvertDefaults, ConvertSource, ConvertibleMediaKind, PresetEdit, PresetNaming,
    };
    use crate::tondo_main::preview_window::tests::shell;
    use file_core::ConversionEncoderAvailability;

    /// 三类文件一起转时项最多：矮窗口里中间滚，命令和“转换”按钮仍在窗口里。
    #[test]
    fn the_advanced_page_keeps_its_command_and_buttons_inside_a_short_window() {
        let sources = [
            ("/p/a.png", ConvertibleMediaKind::Image),
            ("/p/clip.mkv", ConvertibleMediaKind::Video),
            ("/p/song.flac", ConvertibleMediaKind::Audio),
        ]
        .map(|(path, kind)| ConvertSource {
            path: path.into(),
            kind,
            bytes: 1000,
        });
        let mut state = ConvertState::new(sources.into(), &ConvertDefaults::default(), &[])
            .expect("convertible");
        state.accept_encoder_probe(ConversionEncoderAvailability::from_encoder_names([
            "libx264",
            "libmp3lame",
            "aac",
            "libwebp",
            "gif",
        ]));
        for change in [
            PresetEdit::NameRequested(PresetNaming::New),
            PresetEdit::NameTyped("mine".to_owned()),
            PresetEdit::NameConfirmed,
        ] {
            state.apply(ConvertEdit::Preset(change));
        }
        state.apply(ConvertEdit::Page(ConvertPage::Advanced));
        let mut shell = shell();
        shell.browser.convert = Some(state);
        let mut runtime = Runtime::new(shell);
        let size = Size {
            width: 900,
            height: 600,
        };
        runtime.configure(MAIN_WINDOW, size, 1.0);
        let mut canvas = Canvas::new(size.width, size.height);
        let frame = FrameContext {
            now: std::time::Instant::now(),
            previous_frame: std::time::Duration::ZERO,
        };
        runtime.paint(MAIN_WINDOW, frame, &mut canvas, &mut Damage::default());

        let commands = runtime.bounds_of::<TextBlock>(MAIN_WINDOW);
        assert!(!commands.is_empty());
        let buttons = runtime.bounds_of::<Button<MainShell>>(MAIN_WINDOW);
        let submit = buttons.last().expect("convert button");
        assert!(submit.bottom() <= 600, "{submit:?}");
    }
}
