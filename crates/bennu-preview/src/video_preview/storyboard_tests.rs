use iced::futures::StreamExt;

use super::*;
use crate::video_preview::probe_video_preview;
use crate::video_preview::test_fixtures::video_fixture;

fn sheet(seconds: u64) -> StoryboardSheet {
    StoryboardSheet::for_duration(Duration::from_secs(seconds)).expect("long enough")
}

#[test]
fn about_one_cell_every_two_seconds_between_eight_and_forty_eight() {
    assert_eq!(
        StoryboardSheet::for_duration(Duration::from_millis(3900)),
        None
    );
    assert_eq!(sheet(4).count, 8);
    assert_eq!(sheet(60).count, 30);
    assert_eq!(sheet(2 * 60 * 60).count, 48);
}

#[test]
fn the_middle_comes_first_then_halves_and_every_cell_once() {
    let order = sheet(16).subdivision_order();
    assert_eq!(order, vec![4, 2, 6, 1, 3, 5, 7, 0]);
    let mut sorted = sheet(97).subdivision_order();
    sorted.sort_unstable();
    assert_eq!(sorted, (0..48).collect::<Vec<_>>());
}

#[tokio::test]
async fn cells_come_out_small_and_middle_first_from_a_real_video() {
    let directory = tempfile::tempdir().expect("temp dir");
    let Some(path) = video_fixture(directory.path(), "clip.mkv", "320x240", 6, &[]) else {
        return;
    };
    let probe = probe_video_preview(path.clone()).await.expect("probe");
    let video = probe.video.expect("picture");
    let plan = Arc::new(FramePlan::new(&video, Size::new(1920, 1080)).thumbnail(80));
    let sheet = StoryboardSheet::for_duration(probe.duration.expect("duration")).expect("sheet");

    let cells = storyboard_cells(path, plan, sheet)
        .collect::<Vec<_>>()
        .await;
    let indices = cells.iter().map(|(index, _)| *index).collect::<Vec<_>>();
    assert_eq!(indices, sheet.subdivision_order());
    for (_, picture) in &cells {
        let image::Handle::Rgba { width, height, .. } = picture else {
            panic!("RGBA cell");
        };
        assert_eq!((*width, *height), (80, 60));
    }
}
