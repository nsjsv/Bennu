//! 一个变了的文件怎么进索引：先名字和信息，再看要不要读正文。

use std::path::{Path, PathBuf};

use file_core::Tag;
use file_search::mime::{MimeDatabase, NameType};
use tokio_util::sync::CancellationToken;

use crate::database::{
    EntryStageProgress, FileSignature, IndexedEntryStageState, IndexedFile, KnownEntryState,
    ObservedFileMetadata, ScanFileMutation,
};
use crate::error::SearchResult;
use crate::extractor::{
    execute_extraction_plan_cancelled, plan_content_extraction, DurableContentStageState,
    ExtractionExecutionMode, ExtractionPlan, ExtractionStatus,
};
use crate::filesystem::{display_name, ensure_not_cancelled, file_time_ms};
use crate::model::SearchFileKind;

use super::{
    content_type_for, indexed_tags, name_type_for, observed_metadata, RebuildStats, SearchIndexer,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Stage1VisibleFields {
    pub(super) path: PathBuf,
    pub(super) parent_path: PathBuf,
    pub(super) display_name: String,
    pub(super) kind: SearchFileKind,
    pub(super) modified_ms: Option<i64>,
    pub(super) accessed_ms: Option<i64>,
    pub(super) created_ms: Option<i64>,
    pub(super) signature: FileSignature,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ChangedFilePipelinePlan {
    pub(super) stage1_visible_fields: Stage1VisibleFields,
    pub(super) stage2_metadata_shape: Stage2MetadataShape,
    pub(super) stage3_content_plan: Stage3ContentPlan,
    /// 认类型、读正文，有一样要打开它。
    pub(super) opens_file: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Stage2MetadataShape {
    pub(super) mime_type: Option<String>,
    pub(super) tags: Vec<Tag>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Stage3ContentPlan {
    pub(super) extraction_plan: ExtractionPlan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Stage3ContentOutcome {
    pub(super) content: Option<String>,
    pub(super) extraction_status: ExtractionStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ChangedFilePipelineOutcome {
    Observable(IndexedFile),
    Inaccessible { scope: PathBuf, file: IndexedFile },
}

fn content_stage_progress_for_extraction_status(
    extraction_status: &ExtractionStatus,
) -> EntryStageProgress {
    // ponytail: 当前 quarantine 只靠 durable `Skipped` + signature diff 表示“unchanged 继续跳过、changed 再重试”，
    // ceiling 是还没有 retry budget、backoff 和 bad-entry journal；后续 recovery 子任务再把失败恢复策略独立出来。
    match extraction_status.durable_content_stage_state() {
        DurableContentStageState::Complete => EntryStageProgress::Complete,
        DurableContentStageState::Skipped => EntryStageProgress::Skipped,
    }
}

fn materialize_indexed_file(
    stage1_visible_fields: Stage1VisibleFields,
    stage2_metadata_shape: Stage2MetadataShape,
    stage3_content_outcome: Stage3ContentOutcome,
) -> IndexedFile {
    // ponytail: 现在只是把 Stage1/2/3 的内部边界先显式化；由于 durable schema 仍要求
    // `IndexedFile` 一次性 upsert，ceiling 是 Stage2/3 还不能独立补写，后续 child task
    // 异步化 Stage2/3 时再拆成多步 writer command。
    IndexedFile {
        path: stage1_visible_fields.path,
        parent_path: stage1_visible_fields.parent_path,
        display_name: stage1_visible_fields.display_name,
        kind: stage1_visible_fields.kind,
        size: stage1_visible_fields.signature.size,
        modified_ms: stage1_visible_fields.modified_ms,
        accessed_ms: stage1_visible_fields.accessed_ms,
        created_ms: stage1_visible_fields.created_ms,
        mime_type: stage2_metadata_shape.mime_type,
        stage_state: IndexedEntryStageState {
            metadata: EntryStageProgress::Complete,
            content: content_stage_progress_for_extraction_status(
                &stage3_content_outcome.extraction_status,
            ),
        },
        content: stage3_content_outcome.content,
        extraction_status: stage3_content_outcome.extraction_status,
        mtime_ns: stage1_visible_fields.signature.mtime_ns,
        ctime_ns: stage1_visible_fields.signature.ctime_ns,
        tags: stage2_metadata_shape.tags,
    }
}

fn materialize_inaccessible_file(
    stage1_visible_fields: Stage1VisibleFields,
    stage2_metadata_shape: Stage2MetadataShape,
    message: String,
) -> IndexedFile {
    IndexedFile {
        path: stage1_visible_fields.path,
        parent_path: stage1_visible_fields.parent_path,
        display_name: stage1_visible_fields.display_name,
        kind: stage1_visible_fields.kind,
        size: stage1_visible_fields.signature.size,
        modified_ms: stage1_visible_fields.modified_ms,
        accessed_ms: stage1_visible_fields.accessed_ms,
        created_ms: stage1_visible_fields.created_ms,
        mime_type: stage2_metadata_shape.mime_type,
        stage_state: IndexedEntryStageState {
            metadata: EntryStageProgress::Complete,
            content: EntryStageProgress::Pending,
        },
        content: None,
        extraction_status: ExtractionStatus::ReadFailed { message },
        mtime_ns: stage1_visible_fields.signature.mtime_ns,
        ctime_ns: stage1_visible_fields.signature.ctime_ns,
        tags: stage2_metadata_shape.tags,
    }
}

fn extraction_plan_reads_content(plan: &Stage3ContentPlan) -> bool {
    !matches!(
        plan.extraction_plan.execution_mode,
        ExtractionExecutionMode::SkipNow { .. }
    )
}

impl SearchIndexer {
    /// 名字定不下类型时要读文件开头，所以计划本身是异步的。
    pub(super) async fn plan_changed_file_pipeline(
        &self,
        path: &Path,
        metadata: &std::fs::Metadata,
        observed_signature: FileSignature,
        types: &MimeDatabase,
    ) -> ChangedFilePipelinePlan {
        let stage1_visible_fields =
            self.plan_stage1_visible_fields(path, metadata, observed_signature);
        let size = stage1_visible_fields.signature.size;
        let stage2_metadata_shape = Stage2MetadataShape {
            mime_type: content_type_for(path, size, types).await,
            tags: indexed_tags(path),
        };
        let stage3_content_plan =
            self.plan_stage3_content(stage2_metadata_shape.mime_type.as_deref(), size, types);
        let opens_file = extraction_plan_reads_content(&stage3_content_plan)
            || !matches!(name_type_for(path, types), NameType::Known(_));

        ChangedFilePipelinePlan {
            stage1_visible_fields,
            stage2_metadata_shape,
            stage3_content_plan,
            opens_file,
        }
    }

    fn plan_stage1_visible_fields(
        &self,
        path: &Path,
        metadata: &std::fs::Metadata,
        observed_signature: FileSignature,
    ) -> Stage1VisibleFields {
        Stage1VisibleFields {
            path: path.to_path_buf(),
            parent_path: path.parent().unwrap_or(Path::new("")).to_path_buf(),
            display_name: display_name(path),
            kind: SearchFileKind::File,
            modified_ms: file_time_ms(metadata.modified().ok()),
            accessed_ms: file_time_ms(metadata.accessed().ok()),
            created_ms: file_time_ms(metadata.created().ok()),
            signature: observed_signature,
        }
    }

    fn plan_stage3_content(
        &self,
        content_type: Option<&str>,
        len: u64,
        types: &MimeDatabase,
    ) -> Stage3ContentPlan {
        Stage3ContentPlan {
            extraction_plan: plan_content_extraction(
                content_type,
                len,
                self.config.max_extract_bytes,
                self.config.content_indexing_enabled,
                types,
            ),
        }
    }

    /// 内容和类型都没变的已入库文件（改的是标签、权限，或者升级前入库的还没读过标签）：
    /// 只记元数据，不定类型、不读正文。只差 ctime 时可能是改了权限，得这次就确认还能打开；打不开的返回
    /// None，交给流水线标成不可访问。
    pub(super) fn unchanged_content_mutation(
        &self,
        path: &Path,
        metadata: &std::fs::Metadata,
        observed_signature: FileSignature,
        known_entry: &KnownEntryState,
        name_type: &NameType,
    ) -> Option<ScanFileMutation> {
        if !known_entry.content_unchanged(observed_signature, name_type) {
            return None;
        }
        if !known_entry.signature.matches(observed_signature) && std::fs::File::open(path).is_err()
        {
            return None;
        }
        let visible_fields = self.plan_stage1_visible_fields(path, metadata, observed_signature);
        Some(ScanFileMutation::MetadataChanged(ObservedFileMetadata {
            path: visible_fields.path,
            signature: visible_fields.signature,
            modified_ms: visible_fields.modified_ms,
            accessed_ms: visible_fields.accessed_ms,
            created_ms: visible_fields.created_ms,
            mime_type: known_entry.mime_type.clone(),
            tags: indexed_tags(path),
        }))
    }

    /// 签名变了的文件要交给写库线程的变更：已入索引的正文还在冷却就只记元数据，
    /// 否则走完整条流水线。
    pub(super) async fn changed_file_mutation(
        &self,
        path: &Path,
        changed_file_pipeline: ChangedFilePipelinePlan,
        known_entry: Option<&KnownEntryState>,
        now_ms: i64,
        stats: &mut RebuildStats,
        cancellation: &CancellationToken,
    ) -> SearchResult<ScanFileMutation> {
        let reads_content =
            extraction_plan_reads_content(&changed_file_pipeline.stage3_content_plan);
        // 冷却只省掉读正文；文件还能不能读要这次就看清，读不了的要马上隐藏，交给流水线。
        if reads_content
            && known_entry.is_some_and(|known| known.content_is_cooling(now_ms))
            && std::fs::File::open(path).is_ok()
        {
            return Ok(ScanFileMutation::ContentCooling(observed_metadata(
                changed_file_pipeline,
            )));
        }
        if reads_content {
            stats.content_reads += 1;
        }
        let pipeline_outcome = self
            .execute_changed_file_pipeline(path, changed_file_pipeline, cancellation)
            .await?;
        ensure_not_cancelled(cancellation)?;
        stats.reindexed += 1;
        Ok(match pipeline_outcome {
            ChangedFilePipelineOutcome::Observable(file) => ScanFileMutation::Observable(file),
            ChangedFilePipelineOutcome::Inaccessible { scope, file } => {
                ScanFileMutation::Inaccessible { scope, file }
            }
        })
    }

    async fn execute_changed_file_pipeline(
        &self,
        path: &Path,
        changed_file_pipeline: ChangedFilePipelinePlan,
        cancellation: &CancellationToken,
    ) -> SearchResult<ChangedFilePipelineOutcome> {
        // 没权限的先挑出来：放给认类型、取正文的各自去碰，记下的是「认不出」「工具失败」，放开权限以后内容没变就
        // 不会再来读。
        if changed_file_pipeline.opens_file {
            let denied = std::fs::File::open(path)
                .err()
                .filter(|error| error.kind() == std::io::ErrorKind::PermissionDenied);
            if let Some(denied) = denied {
                return Ok(ChangedFilePipelineOutcome::Inaccessible {
                    scope: path.to_path_buf(),
                    file: materialize_inaccessible_file(
                        changed_file_pipeline.stage1_visible_fields,
                        changed_file_pipeline.stage2_metadata_shape,
                        denied.to_string(),
                    ),
                });
            }
        }
        let stage3_content_outcome = self
            .execute_stage3_content_plan(
                path,
                &changed_file_pipeline.stage3_content_plan,
                cancellation,
            )
            .await?;

        Ok(ChangedFilePipelineOutcome::Observable(
            materialize_indexed_file(
                changed_file_pipeline.stage1_visible_fields,
                changed_file_pipeline.stage2_metadata_shape,
                stage3_content_outcome,
            ),
        ))
    }

    async fn execute_stage3_content_plan(
        &self,
        path: &Path,
        stage3_content_plan: &Stage3ContentPlan,
        cancellation: &CancellationToken,
    ) -> SearchResult<Stage3ContentOutcome> {
        let extraction = execute_extraction_plan_cancelled(
            path,
            &stage3_content_plan.extraction_plan,
            cancellation,
        )
        .await?;

        Ok(Stage3ContentOutcome {
            content: extraction.text,
            extraction_status: extraction.status,
        })
    }
}
