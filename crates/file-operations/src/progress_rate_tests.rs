use super::*;

const MB: u64 = 1_000_000;

/// 每 100 ms 一条进度：`bytes_at(i)`、`fraction_at(i)` 给第 i 条的值。
fn feed(
    rate: &mut ProgressRate,
    start: Instant,
    steps: std::ops::Range<u32>,
    bytes_at: impl Fn(u32) -> Option<u64>,
    fraction_at: impl Fn(u32) -> Option<f32>,
) {
    for step in steps {
        rate.observe(
            start + Duration::from_millis(100) * step,
            bytes_at(step),
            fraction_at(step),
        );
    }
}

fn close(actual: f64, expected: f64) -> bool {
    (actual - expected).abs() <= expected * 0.05
}

#[test]
fn a_steady_copy_reports_its_speed_and_what_is_left() {
    let start = Instant::now();
    let mut rate = ProgressRate::default();
    // 10 MB/s，一共 600 MB（60 s），量了 6 s。
    feed(
        &mut rate,
        start,
        0..61,
        |step| Some(u64::from(step) * MB),
        |step| Some(step as f32 / 600.0),
    );

    assert!(close(
        rate.bytes_per_second().unwrap() as f64,
        10.0 * MB as f64
    ));
    assert!(close(rate.remaining().unwrap().as_secs_f64(), 54.0));
}

#[test]
fn a_burst_is_spread_over_the_window_and_then_forgotten() {
    let start = Instant::now();
    let mut rate = ProgressRate::default();
    // 1 MB/s，第 30 条突然多了 50 MB（缓存里一下子写进去）。
    let bytes = |step: u32| Some(u64::from(step) * MB / 10 + if step >= 30 { 50 * MB } else { 0 });
    feed(&mut rate, start, 0..31, bytes, |_| None);
    let during = rate.bytes_per_second().unwrap();
    assert!(during < 20 * MB, "{during}");

    feed(&mut rate, start, 31..100, bytes, |_| None);
    assert!(close(rate.bytes_per_second().unwrap() as f64, MB as f64));
}

#[test]
fn nothing_is_said_right_after_starting_or_resuming() {
    let start = Instant::now();
    let mut rate = ProgressRate::default();
    feed(
        &mut rate,
        start,
        0..5,
        |step| Some(u64::from(step) * MB),
        |step| Some(step as f32 / 100.0),
    );
    assert_eq!(rate.bytes_per_second(), None);
    assert_eq!(rate.remaining(), None);

    // 量了 2 s：速度有了，剩余时间还不给。
    feed(
        &mut rate,
        start,
        5..21,
        |step| Some(u64::from(step) * MB),
        |step| Some(step as f32 / 100.0),
    );
    assert!(rate.bytes_per_second().is_some());
    assert_eq!(rate.remaining(), None);

    // 暂停了一分钟再继续：从头量，停着的那段不拉低速度。
    rate.restart();
    let resumed = start + Duration::from_secs(62);
    feed(
        &mut rate,
        resumed,
        0..15,
        |step| Some((20 + u64::from(step)) * MB),
        |step| Some((20 + step) as f32 / 100.0),
    );
    assert!(close(
        rate.bytes_per_second().unwrap() as f64,
        10.0 * MB as f64
    ));
    assert_eq!(rate.remaining(), None);
}

#[test]
fn without_a_total_there_is_no_time_left_and_without_bytes_no_speed() {
    let start = Instant::now();
    let mut counting_only = ProgressRate::default();
    feed(&mut counting_only, start, 0..50, |_| None, |_| None);
    assert_eq!(counting_only.bytes_per_second(), None);
    assert_eq!(counting_only.remaining(), None);

    let mut bytes_only = ProgressRate::default();
    feed(
        &mut bytes_only,
        start,
        0..50,
        |step| Some(u64::from(step) * MB),
        |_| None,
    );
    assert!(bytes_only.bytes_per_second().is_some());
    assert_eq!(bytes_only.remaining(), None);
}

#[test]
fn a_stalled_copy_gives_no_time_left() {
    let start = Instant::now();
    let mut rate = ProgressRate::default();
    feed(&mut rate, start, 0..60, |_| Some(5 * MB), |_| Some(0.5));
    assert_eq!(rate.bytes_per_second(), Some(0));
    assert_eq!(rate.remaining(), None);
}
