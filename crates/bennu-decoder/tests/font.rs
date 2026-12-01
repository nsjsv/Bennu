//! 字体样张经真 `bennu-decoder` 进程（锁死以后）：映射字体、排版、渲染用到的系统调用都在允许表里，
//! 字体之外一个文件也开不了。

use std::path::PathBuf;

use sandboxed_decoding::protocol::{FontOutlines, FONT_SPECIMEN_MAX_HEIGHT};
use sandboxed_decoding::{DecodeError, DecoderPool, SourceFile};

fn pool() -> DecoderPool {
    DecoderPool::with_program(Ok(PathBuf::from(env!("CARGO_BIN_EXE_bennu-decoder"))))
}

const FIRA_SANS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../vendor/iced_graphics/fonts/FiraSans-Regular.ttf"
);

#[tokio::test(flavor = "multi_thread")]
async fn a_font_is_laid_out_and_drawn_in_the_locked_down_process() {
    let font = SourceFile::open(std::path::Path::new(FIRA_SANS)).unwrap();

    let specimen = pool().font_specimen(&font, 900).await.unwrap();

    assert_eq!(specimen.facts.family, "Fira Sans");
    assert_eq!(specimen.facts.outlines, FontOutlines::TrueType);
    assert_eq!(specimen.ink.width(), 900);
    assert!(specimen.ink.height() > 200 && specimen.ink.height() <= FONT_SPECIMEN_MAX_HEIGHT);
    let drawn = specimen
        .ink
        .as_bytes()
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|pixel| pixel[3] > 0)
        .count();
    assert!(drawn > 3_000, "the sample text is drawn ({drawn} pixels)");
}

#[tokio::test(flavor = "multi_thread")]
async fn something_that_is_not_a_font_fails_without_hurting_the_pool() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("fake.ttf");
    std::fs::write(&path, b"not a font").unwrap();
    let pool = pool();

    let outcome = pool
        .font_specimen(&SourceFile::open(&path).unwrap(), 900)
        .await;
    assert!(
        matches!(outcome, Err(DecodeError::Failed(_))),
        "{outcome:?}"
    );

    let font = SourceFile::open(std::path::Path::new(FIRA_SANS)).unwrap();
    assert!(pool.font_specimen(&font, 900).await.is_ok());
}
