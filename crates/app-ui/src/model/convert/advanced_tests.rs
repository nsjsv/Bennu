use super::*;
use file_core::{ConversionPreview, Dimensions, VideoRotation};

fn encoders() -> ConversionEncoderAvailability {
    ConversionEncoderAvailability::from_encoder_names([
        "libx264",
        "libx265",
        "libsvtav1",
        "libvpx-vp9",
        "libmp3lame",
        "aac",
        "libopus",
        "libwebp",
        "mpeg4",
        "gif",
    ])
}

fn video_state(presets: &[ConvertPreset]) -> ConvertState {
    let mut state = ConvertState::new(
        vec![ConvertSource {
            path: PathBuf::from("/p/talk.mkv"),
            kind: ConvertibleMediaKind::Video,
            bytes: 1000,
        }],
        &ConvertDefaults::default(),
        presets,
    )
    .expect("convertible");
    state.accept_encoder_probe(encoders());
    state
}

fn set(state: &mut ConvertState, knob: Knob, value: &str) {
    state.apply(ConvertEdit::Video(SectionEdit::Advanced(
        knob,
        value.to_owned(),
    )));
}

fn format(state: &mut ConvertState, format: VideoTargetFormat) {
    state.apply(ConvertEdit::Video(SectionEdit::Options(VideoEdit::Target(
        VideoTarget::Video(format),
    ))));
}

fn tuning(state: &ConvertState) -> EncodeTuning {
    state.requests().expect("valid")[0].tuning.clone()
}

fn preset(state: &mut ConvertState, edit: PresetEdit) {
    state.apply(ConvertEdit::Preset(edit));
}

fn save_as(state: &mut ConvertState, name: &str) {
    preset(state, PresetEdit::NameRequested(PresetNaming::New));
    preset(state, PresetEdit::NameTyped(name.to_owned()));
    preset(state, PresetEdit::NameConfirmed);
}

#[test]
fn an_untouched_advanced_page_adds_nothing_to_the_request() {
    let state = video_state(&[]);
    assert_eq!(tuning(&state), EncodeTuning::default());
    assert_eq!(state.advanced_count(), 0);
}

#[test]
fn only_settings_the_chosen_encoder_has_reach_the_request() {
    let mut state = video_state(&[]);
    set(&mut state, Knob::Profile, "high");
    set(&mut state, Knob::Speed, "slower");
    assert_eq!(tuning(&state).profile, Some("high"));
    assert_eq!(state.advanced_count(), 2);

    format(&mut state, VideoTargetFormat::WebmVp9);
    assert_eq!(tuning(&state).profile, None);
    assert_eq!(tuning(&state).speed, None);
    assert_eq!(state.advanced_count(), 0);
}

#[test]
fn a_mistyped_value_blocks_converting_and_names_the_setting() {
    let mut state = video_state(&[]);
    set(&mut state, Knob::Width, "wide");
    assert_eq!(
        state.input_error(),
        Some(ConvertInputError::Advanced(Knob::Width))
    );
    assert_eq!(state.knob_label(Knob::Width), "Width");

    set(&mut state, Knob::Width, "640");
    assert!(matches!(
        tuning(&state).dimensions,
        Some(Dimensions::Width(_))
    ));
}

#[test]
fn a_quality_number_outside_what_the_encoder_takes_is_refused() {
    let mut state = video_state(&[]);
    set(&mut state, Knob::RateMode, "quality");
    set(&mut state, Knob::RateValue, "60");
    assert_eq!(
        state.input_error(),
        Some(ConvertInputError::Advanced(Knob::RateValue))
    );
    // 同一个数，VP9 收。
    format(&mut state, VideoTargetFormat::WebmVp9);
    assert_eq!(
        tuning(&state).rate,
        Some(file_core::RateControl::ConstantQuality(60))
    );
}

#[test]
fn choices_tied_to_one_file_are_not_remembered_for_the_next() {
    let mut state = video_state(&[]);
    set(&mut state, Knob::Crop, "100:100");
    set(&mut state, Knob::ExtraArgs, "-tag:v hvc1");
    set(&mut state, Knob::Speed, "slower");

    let remembered = state.remembered(&ConvertDefaults::default());
    let kept: Vec<Knob> = remembered
        .video
        .advanced
        .iter()
        .map(|(knob, _)| knob)
        .collect();
    assert_eq!(kept, [Knob::Speed]);
}

#[test]
fn a_quick_setting_clears_the_advanced_page() {
    let mut state = video_state(&[]);
    set(&mut state, Knob::Speed, "slower");
    state.apply(ConvertEdit::Scene(ConvertScene::MostCompatible));
    assert_eq!(tuning(&state), EncodeTuning::default());
}

#[test]
fn a_preset_brings_every_choice_back() {
    let mut state = video_state(&[]);
    format(&mut state, VideoTargetFormat::Mp4H265);
    set(&mut state, Knob::Speed, "slower");
    state.apply(ConvertEdit::Video(SectionEdit::Options(
        VideoEdit::Rotation(VideoRotation::Clockwise),
    )));
    save_as(&mut state, "  archive ");
    assert_eq!(state.presets[0].name, "archive");

    // 下一次打开，填了自己的截取时间再套预设。
    let mut next = video_state(&state.presets);
    next.apply(ConvertEdit::Video(SectionEdit::Options(
        VideoEdit::TrimStart("0:05".to_owned()),
    )));
    assert!(!next.matches_preset(0));
    preset(&mut next, PresetEdit::Apply(0));
    assert!(next.matches_preset(0));
    let options = &next.video.as_ref().expect("video").options;
    assert_eq!(
        options.target,
        VideoTarget::Video(VideoTargetFormat::Mp4H265)
    );
    assert_eq!(options.clip.rotation, VideoRotation::Clockwise);
    assert_eq!(options.clip.trim_start_text, "0:05");
    assert_eq!(tuning(&next).speed, Some("slower"));
}

#[test]
fn a_preset_can_be_renamed_overwritten_deleted_and_restored() {
    let mut state = video_state(&[]);
    save_as(&mut state, "one");
    preset(
        &mut state,
        PresetEdit::NameRequested(PresetNaming::Rename(0)),
    );
    preset(&mut state, PresetEdit::NameTyped("two".to_owned()));
    preset(&mut state, PresetEdit::NameConfirmed);
    assert_eq!(state.presets[0].name, "two");

    set(&mut state, Knob::Speed, "slower");
    assert!(!state.matches_preset(0));
    preset(&mut state, PresetEdit::Overwrite(0));
    assert!(state.matches_preset(0));

    let saved = state.presets[0].clone();
    preset(&mut state, PresetEdit::Delete(0));
    assert!(state.presets.is_empty());
    preset(&mut state, PresetEdit::UndoDelete);
    assert_eq!(state.presets, [saved]);
}

#[test]
fn preset_names_are_neither_blank_nor_taken() {
    let mut state = video_state(&[]);
    save_as(&mut state, "one");
    save_as(&mut state, "one");
    assert_eq!(state.presets.len(), 1);
    assert_eq!(
        state.preset_name_problem(PresetNaming::New, "one"),
        Some(PresetNameProblem::Taken)
    );
    assert_eq!(
        state.preset_name_problem(PresetNaming::New, "  "),
        Some(PresetNameProblem::Empty)
    );
    // 改名时自己现在的名字不算撞。
    assert_eq!(
        state.preset_name_problem(PresetNaming::Rename(0), "one"),
        None
    );
}

#[test]
fn the_preview_shows_the_command_the_settings_produce() {
    let mut state = video_state(&[]);
    set(&mut state, Knob::ExtraArgs, "-tag:v 'h v'");
    let previews = state.previews();
    let [Ok(ConversionPreview::Commands(commands))] = &previews[..] else {
        panic!("one command: {previews:?}");
    };
    assert!(commands[0].contains("-tag:v 'h v'"), "{}", commands[0]);
}
