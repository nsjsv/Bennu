use super::*;
use crate::audio_preview::pcm_stream::{PcmChunk, PcmStream};

const FRAMES: usize = 2048;

/// 立体声音源：左 0.5、右 -0.5，够放很久。
fn filler() -> (Filler, Arc<Knobs>, Arc<PlaybackExchange>) {
    let exchange = Arc::new(PlaybackExchange::new());
    let (sender, chunks) = std::sync::mpsc::sync_channel(1);
    let samples = [0.5, -0.5].repeat(FRAMES * 16);
    sender.send(PcmChunk::Samples(samples)).expect("queue");
    exchange.replace_stream(PcmStream::of_chunks(chunks));
    let format = PcmFormat {
        channels: 2,
        sample_rate: 48_000,
    };
    let knobs = Arc::new(Knobs {
        playing: AtomicBool::new(true),
        volume: AtomicU32::new(1.0_f32.to_bits()),
    });
    let filler = Filler {
        source: FfmpegPcmSource::new(Arc::clone(&exchange), format),
        knobs: Arc::clone(&knobs),
        gain: 0.0,
    };
    (filler, knobs, exchange)
}

fn left(block: &[f32]) -> Vec<f32> {
    block.iter().copied().step_by(2).collect()
}

/// 音量、暂停、继续都是一块之内匀着变过去，相邻两个采样不跳；停稳了就不再取声音，进度也不走。
#[test]
fn volume_and_pausing_glide_and_a_paused_card_takes_nothing() {
    let (mut filler, knobs, exchange) = filler();
    let now = Instant::now();
    let mut block = vec![0.0_f32; FRAMES * 2];
    let mut heard = Vec::new();
    for volume in [1.0_f32, 1.0, 0.4, 0.0] {
        knobs.volume.store(volume.to_bits(), Ordering::Release);
        filler.fill(&mut block, 2, now);
        heard.extend(left(&block));
    }
    assert!((heard[FRAMES * 2 - 1] - 0.5).abs() < 1e-4);
    assert!((heard[FRAMES * 3 - 1] - 0.2).abs() < 1e-4);
    assert!(heard
        .windows(2)
        .all(|pair| (pair[0] - pair[1]).abs() < 0.001));

    knobs.volume.store(1.0_f32.to_bits(), Ordering::Release);
    filler.fill(&mut block, 2, now);
    knobs.playing.store(false, Ordering::Release);
    filler.fill(&mut block, 2, now);
    assert!(left(&block)[0] > 0.49 && left(&block)[FRAMES - 1].abs() < 1e-4);
    let after = now + Duration::from_secs(1);
    let stopped_at = exchange.sound_position(after).position;
    filler.fill(&mut block, 2, now);
    assert!(block.iter().all(|sample| *sample == 0.0));
    assert_eq!(exchange.sound_position(after).position, stopped_at);
}

/// 六声道、整数采样的声卡：左右放在前两个声道，别的不出声。
#[test]
fn a_card_with_more_channels_gets_silence_in_the_rest() {
    let (mut filler, ..) = filler();
    filler.gain = 1.0;
    let mut block = vec![7_i16; 16 * 6];
    filler.fill(&mut block, 6, Instant::now());
    for frame in block.as_chunks().0 {
        assert_eq!(*frame, [16384, -16384, 0, 0, 0, 0]);
    }
}

/// 真声卡上放一段，看报的位置匀不匀（`cargo test real_sound_card -- --ignored --nocapture`，要有声音服务；会出声）。
#[tokio::test]
#[ignore = "要有声音服务，会出声"]
async fn a_real_sound_card_reports_an_even_position() {
    let path = std::env::var("SOUND").expect("SOUND 指一个声音文件");
    let runtime = crate::audio_preview::start_audio_preview_at(
        path.into(),
        0,
        Duration::ZERO,
        crate::preview_config::PlaybackSpeed::NORMAL,
    )
    .await
    .expect("sound");
    let start = Instant::now();
    let mut offsets = Vec::new();
    let mut waited = None;
    while start.elapsed() < Duration::from_secs(5) {
        tokio::time::sleep(Duration::from_millis(5)).await;
        let now = Instant::now();
        let sound = runtime.exchange().sound_position(now);
        if sound.advancing {
            waited.get_or_insert(now - start);
            let offset = sound.position.as_secs_f64() - (now - start).as_secs_f64();
            offsets.push(offset * 1000.0);
        }
    }
    // 开头那几块声卡还在攒，不算。
    let settled = &offsets[offsets.len() / 5..];
    let mean = settled.iter().sum::<f64>() / settled.len() as f64;
    let worst = settled
        .iter()
        .map(|offset| (offset - mean).abs())
        .fold(0.0, f64::max);
    println!(
        "开始出声 {waited:?}，之后比墙钟晚 {:.1} ms，最多抖 {worst:.2} ms，{} 次里有 {} 次在走",
        -mean,
        1000,
        offsets.len()
    );
}
