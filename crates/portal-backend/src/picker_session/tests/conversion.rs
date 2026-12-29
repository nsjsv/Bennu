//! 调用方只收某些格式时：能转换过去的文件照样列出、可选，确认时先转换，交回转换后的文件。

use super::spec;
use crate::dbus_file_chooser::PickerResolution;
use crate::picker_request::{FilePattern, FilterRule, PickerKind};
use crate::picker_session::conversion::{
    ConversionOutcome, ImageSize, PhotoLocation, Preparation, SHRUNK_LONG_EDGE,
};
use crate::picker_session::scan::{DirectoryScanOutcome, DirectoryScanResult};
use crate::picker_session::{
    DisplayChoices, PickerSession, PickerViewMode, SessionEffect, SessionMessage,
};
use file_core::entry::{DirectoryEntry, EntryMetadata, FileKind};
use file_core::{ConversionTarget, ImageTargetFormat};
use std::path::PathBuf;
use tokio::sync::oneshot;

fn picker_with_filter(
    multiple: bool,
    pattern: FilePattern,
) -> (PickerSession, oneshot::Receiver<PickerResolution>) {
    let (reply, receiver) = oneshot::channel();
    let base = tempfile::tempdir().unwrap();
    let mut session = PickerSession::new(
        &spec(
            PickerKind::OpenFile {
                multiple,
                directory: false,
            },
            vec![FilterRule {
                name: "Pictures".to_string(),
                patterns: vec![pattern],
            }],
        ),
        "/req/conversion".to_string(),
        base.keep(),
        DisplayChoices::viewing(PickerViewMode::List),
        reply,
    );
    let entries = ["a.jpg", "b.png", "notes.txt"]
        .iter()
        .map(|name| {
            DirectoryEntry::new(
                session.current_directory().unwrap().join(name),
                FileKind::File,
                EntryMetadata::default(),
                false,
            )
        })
        .collect();
    session.update(SessionMessage::ScanReady(Box::new(DirectoryScanResult {
        location: session.location().clone(),
        outcome: Ok(DirectoryScanOutcome {
            entries,
            ..Default::default()
        }),
    })));
    (session, receiver)
}

fn names(session: &PickerSession) -> Vec<String> {
    session
        .rows()
        .iter()
        .map(|row| row.entry.name().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn files_that_can_become_the_wanted_format_are_listed_and_marked() {
    let (session, _receiver) = picker_with_filter(false, FilePattern::Glob("*.jpg".into()));
    assert_eq!(names(&session), ["a.jpg", "b.png"]);
    assert_eq!(session.conversion_target(&session.rows()[0].entry), None);
    assert_eq!(
        session.conversion_target(&session.rows()[1].entry),
        Some(ConversionTarget::Image(ImageTargetFormat::Jpeg))
    );

    // `image/*` 什么图片都收：不用转换。
    let (session, _receiver) = picker_with_filter(false, FilePattern::Mime("image/*".into()));
    assert!(session
        .rows()
        .iter()
        .all(|row| session.conversion_target(&row.entry).is_none()));
}

#[test]
fn confirming_a_file_that_needs_converting_converts_before_replying() {
    let (mut session, mut receiver) = picker_with_filter(true, FilePattern::Glob("*.jpg".into()));
    let jpg = session.row_path(0);
    let png = session.row_path(1);
    session.update(session.entry_click(0, false, false));
    session.update(session.entry_click(1, true, false));
    let effect = session.update(SessionMessage::ConfirmPressed);
    let SessionEffect::PrepareFiles(pending) = effect else {
        panic!("应先转换");
    };
    assert_eq!(
        pending,
        vec![(
            png.clone(),
            Preparation::Convert {
                target: ConversionTarget::Image(ImageTargetFormat::Jpeg),
                photo_metadata: file_core::PhotoMetadata::Keep,
                resize: file_core::ResizeSpec::Keep,
            }
        )]
    );
    assert!(receiver.try_recv().is_err(), "转换完之前不回复");
    assert!(!session.can_confirm());
    assert_eq!(session.conversion_progress(), Some((0, 1)));

    let converted = PathBuf::from("/cache/b.jpg");
    let effect = session.update(SessionMessage::ConversionFinished {
        outcome: ConversionOutcome::Converted(vec![(png, converted.clone())]),
    });
    assert!(matches!(effect, SessionEffect::Confirmed(_)));
    let PickerResolution::Confirmed(payload) = receiver.try_recv().unwrap() else {
        panic!("应确认");
    };
    assert_eq!(payload.paths, vec![jpg, converted]);
}

#[test]
fn a_failed_conversion_stays_open_and_shows_why() {
    let (mut session, mut receiver) = picker_with_filter(false, FilePattern::Glob("*.jpg".into()));
    session.update(session.entry_click(1, false, false));
    session.update(SessionMessage::ConfirmPressed);
    let effect = session.update(SessionMessage::ConversionFinished {
        outcome: ConversionOutcome::Failed("broken".to_string()),
    });
    assert!(matches!(effect, SessionEffect::None));
    assert!(receiver.try_recv().is_err());
    assert_eq!(session.conversion_failure(), Some("broken"));
    assert!(session.can_confirm(), "可以再试");
}

/// 说的是那几个文件照那样转不成：换了文件、换了转法，说的就不是眼前这次了；别的事收不掉它。
#[test]
fn a_failed_conversion_is_only_about_what_was_tried() {
    let failed = || SessionMessage::ConversionFinished {
        outcome: ConversionOutcome::Failed("broken".to_string()),
    };
    let (mut session, _receiver) = picker_with_filter(true, FilePattern::Glob("*.jpg".into()));
    session.update(session.entry_click(1, false, false));
    session.update(SessionMessage::ConfirmPressed);
    session.update(failed());
    session.update(SessionMessage::ConversionProgressed { finished: 0 });
    assert_eq!(session.conversion_failure(), Some("broken"));
    session.update(session.entry_click(0, false, false));
    assert_eq!(session.conversion_failure(), None, "换了文件");

    session.update(SessionMessage::ImageSizeChosen(ImageSize::Shrunk));
    session.update(SessionMessage::ConfirmPressed);
    session.update(failed());
    assert_eq!(session.conversion_failure(), Some("broken"));
    session.update(SessionMessage::ImageSizeChosen(ImageSize::Original));
    assert_eq!(session.conversion_failure(), None, "不缩小了");
}

#[test]
fn cancel_during_a_conversion_stops_it_and_keeps_the_window() {
    let (mut session, mut receiver) = picker_with_filter(false, FilePattern::Glob("*.jpg".into()));
    session.update(session.entry_click(1, false, false));
    session.update(SessionMessage::ConfirmPressed);
    let effect = session.update(SessionMessage::DismissPressed);
    assert!(matches!(effect, SessionEffect::CancelConversion));
    session.update(SessionMessage::ConversionFinished {
        outcome: ConversionOutcome::Cancelled,
    });
    assert!(receiver.try_recv().is_err());
    assert!(session.conversion_progress().is_none());
    // 不在转换时取消 = 关窗。
    let effect = session.update(SessionMessage::DismissPressed);
    assert!(matches!(effect, SessionEffect::Dismissed));
}

#[test]
fn removing_the_location_prepares_every_selected_photo() {
    let (mut session, mut receiver) = picker_with_filter(true, FilePattern::Glob("*.jpg".into()));
    let jpg = session.row_path(0);
    let png = session.row_path(1);
    assert!(!session.offers_photo_options(), "没选中照片时不放勾选框");
    session.update(session.entry_click(0, false, false));
    session.update(session.entry_click(1, true, false));
    assert!(session.offers_photo_options());
    session.update(SessionMessage::PhotoLocationChosen(PhotoLocation::Remove));

    let SessionEffect::PrepareFiles(pending) = session.update(SessionMessage::ConfirmPressed)
    else {
        panic!("照片要先去掉拍摄地点");
    };
    assert_eq!(
        pending,
        vec![
            (
                jpg.clone(),
                Preparation::Photo {
                    kind: file_core::RasterSource::Picture,
                    shrink_into: None,
                    location: PhotoLocation::Remove,
                }
            ),
            (
                png.clone(),
                Preparation::Convert {
                    target: ConversionTarget::Image(ImageTargetFormat::Jpeg),
                    photo_metadata: file_core::PhotoMetadata::Strip,
                    resize: file_core::ResizeSpec::Keep,
                }
            ),
        ]
    );

    // a.jpg 本来没有地点（没换文件），b.png 转出来的换掉它。
    let converted = PathBuf::from("/cache/b.jpg");
    session.update(SessionMessage::ConversionFinished {
        outcome: ConversionOutcome::Converted(vec![(png, converted.clone())]),
    });
    let Ok(PickerResolution::Confirmed(payload)) = receiver.try_recv() else {
        panic!("处理完回复");
    };
    assert_eq!(payload.paths, vec![jpg, converted]);
}

/// 勾了缩小大图片：格式不用转的照片交出去前看大不大（大的缩小、写成原来的格式），要转换的转换时顺便
/// 缩小；两个勾选框各管各的。
#[test]
fn shrinking_prepares_every_selected_photo() {
    let (mut session, _receiver) = picker_with_filter(true, FilePattern::Glob("*.jpg".into()));
    let jpg = session.row_path(0);
    let png = session.row_path(1);
    session.update(session.entry_click(0, false, false));
    session.update(session.entry_click(1, true, false));
    session.update(SessionMessage::ImageSizeChosen(ImageSize::Shrunk));
    assert_eq!(session.photo_location(), PhotoLocation::Keep);

    let SessionEffect::PrepareFiles(pending) = session.update(SessionMessage::ConfirmPressed)
    else {
        panic!("照片要先看大不大");
    };
    assert_eq!(
        pending,
        vec![
            (
                jpg,
                Preparation::Photo {
                    kind: file_core::RasterSource::Picture,
                    shrink_into: Some(ConversionTarget::Image(ImageTargetFormat::Jpeg)),
                    location: PhotoLocation::Keep,
                }
            ),
            (
                png,
                Preparation::Convert {
                    target: ConversionTarget::Image(ImageTargetFormat::Jpeg),
                    photo_metadata: file_core::PhotoMetadata::Keep,
                    resize: file_core::ResizeSpec::LongEdge(SHRUNK_LONG_EDGE),
                }
            ),
        ]
    );
}
