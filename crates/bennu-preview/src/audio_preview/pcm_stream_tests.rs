use super::*;
use crate::audio_preview::test_fixtures::sine_fixture;

const STEREO_48K: PcmFormat = PcmFormat {
    channels: 2,
    sample_rate: 48_000,
};
const DOUBLE_SPEED: PlaybackSpeed = PlaybackSpeed::STEPS[6];

fn stream_from_chunks(start: Duration, chunks: Vec<Vec<f32>>) -> PcmStream {
    let (sender, receiver) = sync_channel(chunks.len().max(1));
    for chunk in chunks {
        sender.send(PcmChunk::Samples(chunk)).expect("queue chunk");
    }
    PcmStream {
        start,
        speed: PlaybackSpeed::NORMAL,
        first_chunk: None,
        chunks: receiver,
    }
}

/// 音源取 `frames` 帧，取到的（没有数据的那几帧是 `None`）；都算在 `heard_out_at` 放完。
fn take(
    source: &mut FfmpegPcmSource,
    frames: usize,
    heard_out_at: Instant,
) -> Vec<Option<[f32; 2]>> {
    source.take_replacement(heard_out_at);
    let taken = (0..frames)
        .map(|_| source.next_frame().map(|frame| [frame[0], frame[1]]))
        .collect();
    source.report(heard_out_at);
    taken
}

#[test]
fn the_position_is_what_is_heard_not_what_was_handed_over() {
    let exchange = Arc::new(PlaybackExchange::new());
    let mut source = FfmpegPcmSource::new(Arc::clone(&exchange), STEREO_48K);
    // 两块各 24 000 帧（半秒）。
    let half_second = vec![0.5_f32; 48_000];
    exchange.replace_stream(stream_from_chunks(
        Duration::from_secs(10),
        vec![half_second.clone(), half_second],
    ));
    let start = Instant::now();
    let heard = |after| exchange.sound_position(start + Duration::from_millis(after));
    let at = |millis, advancing| SoundPosition {
        position: Duration::from_millis(millis),
        advancing,
    };

    // 还没换上：按目标位置算。
    assert_eq!(heard(0), at(10_000, false));
    // 一秒的声音全交出去了，前面压着 200 毫秒别的：到时候才听得到，之后跟着墙钟走，放完停在末尾。
    let taken = take(&mut source, 48_001, start + Duration::from_millis(1200));
    assert_eq!(taken[47_999], Some([0.5, 0.5]));
    assert_eq!(taken[48_000], None);
    assert_eq!(heard(100), at(10_000, false));
    assert_eq!(heard(700), at(10_500, true));
    assert_eq!(heard(5000), at(11_000, false));
    // 流断了，但最后一截还在放：放出来了才算播完。
    assert!(!exchange.has_ended(start + Duration::from_millis(1100)));
    assert!(exchange.has_ended(start + Duration::from_millis(1200)));
}

#[test]
fn position_advances_by_the_speed_of_the_stream_being_played() {
    let exchange = Arc::new(PlaybackExchange::new());
    let mut source = FfmpegPcmSource::new(Arc::clone(&exchange), STEREO_48K);
    let mut double = stream_from_chunks(Duration::from_secs(10), vec![vec![0.5; 96_000]]);
    double.speed = DOUBLE_SPEED;
    exchange.replace_stream(double);
    let end = Instant::now() + Duration::from_secs(1);
    take(&mut source, 48_000, end);
    // 一秒声音两倍速走过原文件两秒，还剩半秒没放就是一秒。
    let before_the_end = end - Duration::from_millis(500);
    assert_eq!(
        exchange.sound_position(before_the_end).position,
        Duration::from_secs(11)
    );
    assert_eq!(
        exchange.sound_position(end).position,
        Duration::from_secs(12)
    );

    // 换回一倍速的流：按新流的倍速数。
    exchange.replace_stream(stream_from_chunks(
        Duration::from_secs(12),
        vec![vec![0.5; 96_000]],
    ));
    take(&mut source, 48_000, end);
    assert_eq!(
        exchange.sound_position(end).position,
        Duration::from_secs(13)
    );
}

#[test]
fn a_starved_stream_is_silent_and_has_not_ended() {
    let exchange = Arc::new(PlaybackExchange::new());
    let mut source = FfmpegPcmSource::new(Arc::clone(&exchange), STEREO_48K);
    let (_sender, receiver) = sync_channel::<PcmChunk>(1);
    exchange.replace_stream(PcmStream {
        start: Duration::ZERO,
        speed: PlaybackSpeed::NORMAL,
        first_chunk: None,
        chunks: receiver,
    });
    let now = Instant::now();
    assert_eq!(take(&mut source, 4, now), [None; 4]);
    // 发送端还在：是没跟上，不是播完。
    assert!(!exchange.has_ended(now));
}

#[test]
fn a_replacement_takes_over_and_clears_the_end() {
    let exchange = Arc::new(PlaybackExchange::new());
    let mut source = FfmpegPcmSource::new(Arc::clone(&exchange), STEREO_48K);
    exchange.replace_stream(stream_from_chunks(Duration::ZERO, vec![vec![1.0, -1.0]]));
    let now = Instant::now();
    assert_eq!(take(&mut source, 2, now), [Some([1.0, -1.0]), None]);
    assert!(exchange.has_ended(now));

    exchange.replace_stream(stream_from_chunks(
        Duration::from_secs(30),
        vec![vec![0.25, 0.75]],
    ));
    assert!(!exchange.has_ended(now));
    assert_eq!(take(&mut source, 1, now), [Some([0.25, 0.75])]);
    assert!(!exchange.has_ended(now));
    assert!(exchange.sound_position(now).position >= Duration::from_secs(30));
}

#[test]
fn failure_message_keeps_the_last_ffmpeg_line() {
    assert_eq!(
        ffmpeg_failure_message(
            "[in#0] something\nStream map '0:a:0' matches no streams.\n",
            "exit status: 1"
        ),
        "Stream map '0:a:0' matches no streams."
    );
    assert_eq!(
        ffmpeg_failure_message("", "exit status: 1"),
        "ffmpeg exited with exit status: 1"
    );
}

fn drain_frames(mut stream: PcmStream) -> usize {
    let mut samples = stream.first_chunk.take().map_or(0, |chunk| chunk.len());
    while let Ok(chunk) = stream.chunks.recv() {
        if let PcmChunk::Samples(chunk) = chunk {
            samples += chunk.len();
        }
    }
    samples / STEREO_48K.channel_count()
}

fn no_repeat() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}

#[test]
fn ffmpeg_stream_decodes_any_format_and_starts_at_the_seek_position() {
    let directory = tempfile::tempdir().expect("temp dir");
    let Some(opus) = sine_fixture(directory.path(), "tone.opus", 2) else {
        return;
    };
    let failure = Arc::new(StreamFailure::default());

    let mut whole = spawn_pcm_stream(
        &opus,
        0,
        Duration::ZERO,
        PlaybackSpeed::NORMAL,
        STEREO_48K,
        Arc::clone(&failure),
        no_repeat(),
    )
    .expect("spawn ffmpeg");
    whole.wait_for_audio(&failure).expect("first chunk");
    let frames = drain_frames(whole);
    assert!((95_000..=97_000).contains(&frames), "{frames}");

    let mut tail = spawn_pcm_stream(
        &opus,
        0,
        Duration::from_secs(1),
        PlaybackSpeed::NORMAL,
        STEREO_48K,
        Arc::clone(&failure),
        no_repeat(),
    )
    .expect("spawn ffmpeg");
    tail.wait_for_audio(&failure).expect("first chunk");
    let frames = drain_frames(tail);
    assert!((47_000..=49_000).contains(&frames), "{frames}");
    assert!(failure.take().is_none());
}

#[test]
fn undecodable_file_fails_before_playback_starts() {
    let directory = tempfile::tempdir().expect("temp dir");
    if sine_fixture(directory.path(), "probe.wav", 1).is_none() {
        return;
    }
    let broken = directory.path().join("broken.opus");
    std::fs::write(&broken, b"not audio at all").expect("write fixture");
    let failure = Arc::new(StreamFailure::default());

    let mut stream = spawn_pcm_stream(
        &broken,
        0,
        Duration::ZERO,
        PlaybackSpeed::NORMAL,
        STEREO_48K,
        Arc::clone(&failure),
        no_repeat(),
    )
    .expect("spawn ffmpeg");
    let error = stream.wait_for_audio(&failure).expect_err("cannot decode");
    assert!(!error.is_empty());
}

#[test]
fn restart_marker_resets_the_position_to_the_start() {
    let exchange = Arc::new(PlaybackExchange::new());
    let (sender, receiver) = sync_channel(4);
    sender
        .send(PcmChunk::Samples(vec![0.5; 48_000]))
        .expect("queue");
    sender.send(PcmChunk::Restart).expect("queue");
    sender
        .send(PcmChunk::Samples(vec![0.25; 960]))
        .expect("queue");
    exchange.replace_stream(PcmStream {
        start: Duration::from_secs(100),
        speed: PlaybackSpeed::NORMAL,
        first_chunk: None,
        chunks: receiver,
    });
    let mut source = FfmpegPcmSource::new(Arc::clone(&exchange), STEREO_48K);
    let now = Instant::now();
    let taken = take(&mut source, 24_480, now);
    // 下一遍的第一个采样直接接上，进度从头数。
    assert_eq!(taken[23_999], Some([0.5, 0.5]));
    assert_eq!(taken[24_000], Some([0.25, 0.25]));
    assert_eq!(
        exchange.sound_position(now).position,
        Duration::from_millis(10)
    );
}

#[test]
fn repeating_stream_starts_the_next_pass_without_ending() {
    let directory = tempfile::tempdir().expect("temp dir");
    let Some(wav) = sine_fixture(directory.path(), "short.wav", 1) else {
        return;
    };
    let failure = Arc::new(StreamFailure::default());
    let repeat = Arc::new(AtomicBool::new(true));
    let mut stream = spawn_pcm_stream(
        &wav,
        0,
        Duration::ZERO,
        PlaybackSpeed::NORMAL,
        STEREO_48K,
        Arc::clone(&failure),
        Arc::clone(&repeat),
    )
    .expect("spawn ffmpeg");
    stream.wait_for_audio(&failure).expect("first chunk");
    let mut restarts = 0;
    let mut frames_after_restart = 0;
    while restarts < 2 {
        match stream.chunks.recv().expect("stream keeps going") {
            PcmChunk::Restart => restarts += 1,
            PcmChunk::Samples(chunk) if restarts > 0 => {
                frames_after_restart += chunk.len() / STEREO_48K.channel_count();
            }
            PcmChunk::Samples(_) => {}
        }
    }
    // 第二遍完整送到了第二个 Restart 之前。
    assert!(
        (47_000..=49_000).contains(&frames_after_restart),
        "{frames_after_restart}"
    );
    repeat.store(false, Ordering::Release);
}

/// 左声道过零的次数：440 Hz 每秒约 880 次。
fn left_zero_crossings(samples: &[f32]) -> usize {
    samples
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[left, _]| *left)
        .collect::<Vec<_>>()
        .windows(2)
        .filter(|pair| (pair[0] < 0.0) != (pair[1] < 0.0))
        .count()
}

#[test]
fn faster_stream_is_shorter_but_keeps_the_pitch() {
    let directory = tempfile::tempdir().expect("temp dir");
    let Some(wav) = sine_fixture(directory.path(), "tone.wav", 2) else {
        return;
    };
    let failure = Arc::new(StreamFailure::default());
    let mut stream = spawn_pcm_stream(
        &wav,
        0,
        Duration::ZERO,
        DOUBLE_SPEED,
        STEREO_48K,
        Arc::clone(&failure),
        no_repeat(),
    )
    .expect("spawn ffmpeg");
    stream.wait_for_audio(&failure).expect("first chunk");
    let mut samples = stream.first_chunk.take().unwrap_or_default();
    while let Ok(PcmChunk::Samples(chunk)) = stream.chunks.recv() {
        samples.extend(chunk);
    }
    // 两秒的文件两倍速放一秒；音高不变，一秒里还是约 880 次过零（重采样式的变速会翻倍）。
    let frames = samples.len() / STEREO_48K.channel_count();
    assert!((46_000..=50_000).contains(&frames), "{frames}");
    let crossings = left_zero_crossings(&samples);
    assert!((840..=920).contains(&crossings), "{crossings}");
}

#[test]
fn the_chosen_audio_track_is_the_one_decoded() {
    // 两条音轨：440 Hz 和 880 Hz；选第 1 条，过零次数应是第 0 条的两倍。
    let directory = tempfile::tempdir().expect("temp dir");
    if sine_fixture(directory.path(), "probe.wav", 1).is_none() {
        return;
    }
    let path = directory.path().join("tracks.mka");
    let status = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error"])
        .args(["-f", "lavfi", "-i", "sine=frequency=440:duration=1"])
        .args(["-f", "lavfi", "-i", "sine=frequency=880:duration=1"])
        .args(["-map", "0", "-map", "1", "-c:a", "flac"])
        .arg(&path)
        .status()
        .expect("run ffmpeg");
    assert!(status.success());
    let zero_crossings = |track| {
        let failure = Arc::new(StreamFailure::default());
        let mut stream = spawn_pcm_stream(
            &path,
            track,
            Duration::ZERO,
            PlaybackSpeed::NORMAL,
            STEREO_48K,
            Arc::clone(&failure),
            no_repeat(),
        )
        .expect("spawn ffmpeg");
        stream.wait_for_audio(&failure).expect("first chunk");
        let mut samples = stream.first_chunk.take().unwrap_or_default();
        while let Ok(PcmChunk::Samples(chunk)) = stream.chunks.recv() {
            samples.extend(chunk);
        }
        left_zero_crossings(&samples)
    };
    let low = zero_crossings(0);
    let high = zero_crossings(1);
    assert!((850..=910).contains(&low), "{low}");
    assert!((1720..=1800).contains(&high), "{high}");
}
