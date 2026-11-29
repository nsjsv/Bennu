use std::num::NonZero;

use super::*;
use crate::audio_preview::test_fixtures::sine_fixture;

const STEREO_48K: PcmFormat = PcmFormat {
    channels: NonZero::new(2).unwrap(),
    sample_rate: NonZero::new(48_000).unwrap(),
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

fn source_with(exchange: &Arc<PlaybackExchange>) -> FfmpegPcmSource {
    FfmpegPcmSource::new(Arc::clone(exchange), STEREO_48K)
}

#[test]
fn position_counts_consumed_frames_from_the_stream_start() {
    let exchange = Arc::new(PlaybackExchange::new(STEREO_48K.sample_rate));
    // 两块各 24 000 帧（半秒）。
    let half_second = vec![0.5_f32; 48_000];
    exchange.replace_stream(stream_from_chunks(
        Duration::from_secs(10),
        vec![half_second.clone(), half_second],
    ));
    let mut source = source_with(&exchange);

    // 交换生效前按目标位置算。
    assert_eq!(exchange.position(), Duration::from_secs(10));
    for _ in 0..48_000 * 2 {
        assert_eq!(source.next(), Some(0.5));
    }
    // 第二块取空后再取一次才把它记进进度。
    let _ = source.next();
    assert_eq!(exchange.position(), Duration::from_secs(11));
    assert!(exchange.has_ended());
}

#[test]
fn position_advances_by_the_speed_of_the_stream_being_played() {
    let exchange = Arc::new(PlaybackExchange::new(STEREO_48K.sample_rate));
    let mut double = stream_from_chunks(Duration::from_secs(10), vec![vec![0.5; 96_000]]);
    double.speed = DOUBLE_SPEED;
    exchange.replace_stream(double);
    let mut source = source_with(&exchange);
    for _ in 0..96_000 {
        assert_eq!(source.next(), Some(0.5));
    }
    let _ = source.next();
    // 放了一秒声音，两倍速走过原文件两秒。
    assert_eq!(exchange.position(), Duration::from_secs(12));

    // 换回一倍速的流：按新流的倍速数。
    exchange.replace_stream(stream_from_chunks(
        Duration::from_secs(12),
        vec![vec![0.5; 96_000]],
    ));
    for _ in 0..96_000 * 2 {
        let _ = source.next();
    }
    assert_eq!(exchange.position(), Duration::from_secs(13));
}

#[test]
fn underrun_outputs_whole_silent_frames_without_advancing_position() {
    let exchange = Arc::new(PlaybackExchange::new(STEREO_48K.sample_rate));
    let (_sender, receiver) = sync_channel::<PcmChunk>(1);
    exchange.replace_stream(PcmStream {
        start: Duration::ZERO,
        speed: PlaybackSpeed::NORMAL,
        first_chunk: None,
        chunks: receiver,
    });
    let mut source = source_with(&exchange);

    for _ in 0..8 {
        assert_eq!(source.next(), Some(0.0));
    }
    assert_eq!(exchange.position(), Duration::ZERO);
    // 发送端还在：是欠载，不是播完。
    assert!(!exchange.has_ended());
}

#[test]
fn replacing_the_stream_switches_on_a_frame_boundary_and_clears_the_end() {
    let exchange = Arc::new(PlaybackExchange::new(STEREO_48K.sample_rate));
    exchange.replace_stream(stream_from_chunks(Duration::ZERO, vec![vec![1.0, -1.0]]));
    let mut source = source_with(&exchange);
    assert_eq!(source.next(), Some(1.0));

    // 帧中间来了新流：先把这帧的右声道输出完再换。
    exchange.replace_stream(stream_from_chunks(
        Duration::from_secs(30),
        vec![vec![0.25, 0.75]],
    ));
    assert_eq!(source.next(), Some(-1.0));
    assert_eq!(source.next(), Some(0.25));
    assert_eq!(source.next(), Some(0.75));
    assert_eq!(exchange.position(), Duration::from_secs(30));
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
    let exchange = Arc::new(PlaybackExchange::new(STEREO_48K.sample_rate));
    let (sender, receiver) = sync_channel(4);
    sender
        .send(PcmChunk::Samples(vec![0.5; 48_000]))
        .expect("queue");
    sender.send(PcmChunk::Restart).expect("queue");
    sender
        .send(PcmChunk::Samples(vec![0.25; 4]))
        .expect("queue");
    exchange.replace_stream(PcmStream {
        start: Duration::from_secs(100),
        speed: PlaybackSpeed::NORMAL,
        first_chunk: None,
        chunks: receiver,
    });
    let mut source = source_with(&exchange);
    for _ in 0..48_000 {
        assert_eq!(source.next(), Some(0.5));
    }
    // 下一遍的第一个采样直接接上，进度归零。
    assert_eq!(source.next(), Some(0.25));
    assert_eq!(exchange.position(), Duration::ZERO);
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
