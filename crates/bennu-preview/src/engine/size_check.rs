//! 预览开始前唯一的一道大小关：有上限的类型（图片、文档、SQLite）先量文件，超过上限显示文件
//! 卡片，不超过才交宿主去下载、解码。之后的各类加载不再各查一遍。

use std::path::PathBuf;

use file_core::FileKind;
use iced::Task;

use crate::preview::PreviewState;
use crate::preview_loading::PreviewPathKind;
use crate::preview_message::PreviewMessage;

/// 量完的结果，回宿主（宿主交给 [`super::PreviewEngine::accept_file_size`]）。
#[derive(Debug, Clone)]
pub struct FileSizeMeasured {
    pub generation: u64,
    pub path: PathBuf,
    pub classification: PreviewPathKind,
    pub limit: u64,
    /// 量不到（文件没了、没权限）是 None。
    pub size: Option<u64>,
}

pub enum SizeCheck {
    /// 没超过上限，宿主照类型分派。
    Fits {
        path: PathBuf,
        classification: PreviewPathKind,
    },
    /// 超过了，引擎已开始显示文件卡片。
    TooLarge(Task<PreviewMessage>),
}

impl super::PreviewEngine {
    /// `limit` 非 0。量的时候图片垫着上一张（←/→ 不闪），其余回到加载中。
    pub fn check_size_before_preview(
        &mut self,
        path: PathBuf,
        classification: PreviewPathKind,
        limit: u64,
    ) -> Task<PreviewMessage> {
        if classification == PreviewPathKind::Image {
            self.show_image_loading(path.clone());
        } else {
            self.clear_preview();
            self.preview = Some(PreviewState::Loading(path.clone()));
        }
        self.size_check_generation = self.size_check_generation.wrapping_add(1);
        let generation = self.size_check_generation;
        let measured_path = path.clone();
        let (task, handle) = Task::perform(
            async move {
                tokio::fs::metadata(&measured_path)
                    .await
                    .ok()
                    .map(|metadata| metadata.len())
            },
            move |size| {
                PreviewMessage::FileSizeMeasured(FileSizeMeasured {
                    generation,
                    path: path.clone(),
                    classification,
                    limit,
                    size,
                })
            },
        )
        .abortable();
        self.preview_load = Some(handle.abort_on_drop());
        task
    }

    /// 号对不上、或这期间换了文件（不再是在加载它）的结果作废。量不到算没超过：真正的错误
    /// 由随后的加载报出来，这一道只管大小。
    pub fn accept_file_size(&mut self, measured: FileSizeMeasured) -> Option<SizeCheck> {
        let current = measured.generation == self.size_check_generation
            && matches!(&self.preview, Some(PreviewState::Loading(path)) if *path == measured.path);
        if !current {
            return None;
        }
        Some(match measured.size {
            Some(size) if size > measured.limit => {
                SizeCheck::TooLarge(self.show_file_facts(measured.path, FileKind::File))
            }
            _ => SizeCheck::Fits {
                path: measured.path,
                classification: measured.classification,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::engine::test_support::test_engine;
    use crate::engine::{PreviewEngine, PreviewLoadSurface};
    use crate::preview::PreviewContent;

    fn engine() -> PreviewEngine {
        test_engine(PreviewLoadSurface::RightDockedPanel)
    }

    fn measured(engine: &PreviewEngine, path: &Path, size: Option<u64>) -> FileSizeMeasured {
        FileSizeMeasured {
            generation: engine.size_check_generation,
            path: path.to_path_buf(),
            classification: PreviewPathKind::Document,
            limit: 100,
            size,
        }
    }

    #[test]
    fn a_file_over_the_limit_shows_the_file_card_instead_of_loading() {
        let mut engine = engine();
        let path = Path::new("/tmp/big.pdf");
        drop(engine.check_size_before_preview(path.to_path_buf(), PreviewPathKind::Document, 100));

        let check = engine.accept_file_size(measured(&engine, path, Some(101)));

        assert!(matches!(check, Some(SizeCheck::TooLarge(_))));
        assert!(matches!(&engine.preview, Some(PreviewState::Loading(loading)) if loading == path));
    }

    #[test]
    fn a_file_within_the_limit_or_unmeasurable_goes_on_to_load() {
        for size in [Some(100), None] {
            let mut engine = engine();
            let path = Path::new("/tmp/small.pdf");
            drop(engine.check_size_before_preview(
                path.to_path_buf(),
                PreviewPathKind::Document,
                100,
            ));

            let check = engine.accept_file_size(measured(&engine, path, size));

            assert!(matches!(
                check,
                Some(SizeCheck::Fits { path: fits, classification: PreviewPathKind::Document })
                    if fits == path
            ));
        }
    }

    #[test]
    fn a_measurement_for_a_file_no_longer_loading_is_dropped() {
        let mut engine = engine();
        let first = Path::new("/tmp/first.pdf");
        drop(engine.check_size_before_preview(first.to_path_buf(), PreviewPathKind::Document, 100));
        let stale = measured(&engine, first, Some(1));
        // 量的时候换成了别的文件（这里是一个不用量的视频）。
        engine.preview = Some(PreviewState::Loading("/tmp/clip.mp4".into()));
        assert!(engine.accept_file_size(stale).is_none());

        // 同一个文件又开了一次：旧号作废，只认新号。
        drop(engine.check_size_before_preview(first.to_path_buf(), PreviewPathKind::Document, 100));
        let old = FileSizeMeasured {
            generation: engine.size_check_generation - 1,
            ..measured(&engine, first, Some(1))
        };
        assert!(engine.accept_file_size(old).is_none());
        assert!(!matches!(
            engine.preview,
            Some(PreviewState::Ready(PreviewContent::FileFacts(_)))
        ));
    }
}
