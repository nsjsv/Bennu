use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use file_search::mime::MimeDatabase;
use tokio_util::sync::CancellationToken;

use crate::database::{
    wall_clock_ms, DirectorySnapshot, EntryObservationState, KnownFileEntry, ObservedFile,
    ScanFileMutation, MAX_KNOWN_ENTRY_PAGE_ENTRIES,
};
use crate::error::{SearchError, SearchResult};
use crate::filesystem::{
    ensure_not_cancelled, observe_path, FilesystemEntry, FilesystemObservation,
    LocalFilesystemBoundary, TraversalDepth, TraversalEvent,
};
use crate::model::SearchFileKind;
use crate::writer::{scan_file_mutation_bytes, MAX_WRITER_FILE_PAYLOAD_BYTES};

use super::{
    containing_directory, directory_listing_row, directory_signature, name_type_for,
    observed_file_signature, report_progress_if_due, IndexMaintenanceProgress,
    PendingClassificationBatch, RebuildStats, RootIdentity, SearchIndexer,
};

impl SearchIndexer {
    pub(super) async fn startup_check_scopes(
        &self,
        scopes: Vec<PathBuf>,
        stats: &mut RebuildStats,
        cancellation: &CancellationToken,
        on_progress: &mut impl FnMut(IndexMaintenanceProgress),
    ) -> SearchResult<()> {
        for scope in self.collapse_paths_by_owning_root(scopes) {
            ensure_not_cancelled(cancellation)?;
            if self.writer.directory_snapshot(scope.clone())?.is_some() {
                self.warm_check_scope(&scope, stats, cancellation, on_progress)
                    .await?;
            } else {
                self.cold_scan_scope(&scope, stats, cancellation, on_progress)
                    .await?;
            }
        }
        Ok(())
    }

    pub(super) async fn warm_check_scope(
        &self,
        scope: &Path,
        stats: &mut RebuildStats,
        cancellation: &CancellationToken,
        on_progress: &mut impl FnMut(IndexMaintenanceProgress),
    ) -> SearchResult<()> {
        on_progress(stats.progress(scope));

        let mut after_directory = None;
        loop {
            ensure_not_cancelled(cancellation)?;
            let page = self.writer.directory_snapshots_page(
                scope.to_path_buf(),
                after_directory.clone(),
                MAX_KNOWN_ENTRY_PAGE_ENTRIES,
            )?;
            if page.is_empty() {
                break;
            }
            after_directory = page.last().map(|known| known.snapshot.path.clone());
            let page_snapshot_epoch = stats.directory_snapshots_changed;
            for known in page {
                ensure_not_cancelled(cancellation)?;
                let (snapshot, listing_row_current) =
                    if stats.directory_snapshots_changed == page_snapshot_epoch {
                        (known.snapshot, known.listing_row_current)
                    } else {
                        // 父目录核对可能删除本页后续子树；继续使用页内旧快照会误删刚替换的新条目。
                        let Some(current_snapshot) = self
                            .writer
                            .directory_snapshot(known.snapshot.path.clone())?
                        else {
                            continue;
                        };
                        let listing_row_current = self
                            .writer
                            .directory_listing_row_current(current_snapshot.path.clone())?;
                        (current_snapshot, listing_row_current)
                    };
                stats.checked += 1;
                match self.observe_index_path(&snapshot.path)? {
                    FilesystemObservation::Complete(entry)
                        if entry.kind() == SearchFileKind::Directory =>
                    {
                        let signature = directory_signature(entry.metadata());
                        if snapshot.observation_state == EntryObservationState::Observable
                            && snapshot.signature == signature
                        {
                            // 升级前入库的目录没有搜索结果里的那一行：补上，不重新列子项。
                            if !listing_row_current && snapshot.path != snapshot.root_path {
                                self.persist_directory_snapshot(
                                    &snapshot.path,
                                    &snapshot.root_path,
                                    EntryObservationState::Observable,
                                    stats,
                                )?;
                            }
                            report_progress_if_due(stats, &snapshot.path, on_progress);
                            continue;
                        }
                        stats.changed += 1;
                        self.reconcile_directory(&snapshot.path, stats, cancellation, on_progress)
                            .await?;
                    }
                    FilesystemObservation::Complete(_) => {
                        self.delete_scope(&snapshot.path, true, stats)?;
                    }
                    FilesystemObservation::Inaccessible { scope } => {
                        self.mark_scope_inaccessible(&scope, true, stats)?;
                    }
                    FilesystemObservation::Missing { scope }
                    | FilesystemObservation::PolicyExcluded { scope } => {
                        self.delete_scope(&scope, true, stats)?;
                    }
                    FilesystemObservation::DelegatedToNestedRoot { .. } => {}
                }
                report_progress_if_due(stats, &snapshot.path, on_progress);
            }
        }

        let mut after_file = None;
        loop {
            ensure_not_cancelled(cancellation)?;
            let page = self.writer.known_files_page(
                scope.to_path_buf(),
                after_file.clone(),
                MAX_KNOWN_ENTRY_PAGE_ENTRIES,
            )?;
            if page.is_empty() {
                break;
            }
            after_file = page.last().map(|entry| entry.path.clone());
            for known_file in page {
                ensure_not_cancelled(cancellation)?;
                self.check_known_file(known_file, stats, cancellation, on_progress)
                    .await?;
            }
        }
        Ok(())
    }

    /// 一批里既有文件夹又有它里面的东西时各核对各的：已知的文件夹只列它自己那一层，里面深处变了什么要靠它们自己的
    /// 路径。只有整个没了的、进不去的、头一次整棵扫过的，里面的才不用再看。
    pub(super) async fn reconcile_changed_paths(
        &self,
        changed_paths: Vec<PathBuf>,
        stats: &mut RebuildStats,
        cancellation: &CancellationToken,
        on_progress: &mut impl FnMut(IndexMaintenanceProgress),
    ) -> SearchResult<()> {
        ensure_not_cancelled(cancellation)?;
        for root in self.config.available_roots() {
            let mut owned: Vec<&PathBuf> = changed_paths
                .iter()
                .filter(|path| self.config.owning_root(path) == Some(root.as_path()))
                .collect();
            // 排好以后文件夹在前，它里面的都紧跟着它。
            owned.sort_unstable();
            owned.dedup();
            let mut settled: Option<PathBuf> = None;
            for changed_path in owned {
                if (settled.as_ref()).is_some_and(|above| changed_path.starts_with(above)) {
                    continue;
                }
                report_progress_if_due(stats, containing_directory(changed_path), on_progress);
                ensure_not_cancelled(cancellation)?;
                match self.observe_index_path(changed_path)? {
                    FilesystemObservation::Complete(entry)
                        if entry.kind() == SearchFileKind::Directory =>
                    {
                        if self
                            .writer
                            .directory_snapshot(changed_path.clone())?
                            .is_some()
                        {
                            self.reconcile_directory(
                                changed_path,
                                stats,
                                cancellation,
                                on_progress,
                            )
                            .await?;
                        } else {
                            self.delete_scope(changed_path, false, stats)?;
                            self.cold_scan_scope(changed_path, stats, cancellation, on_progress)
                                .await?;
                            settled = Some(changed_path.clone());
                        }
                    }
                    FilesystemObservation::Complete(entry)
                        if entry.kind() == SearchFileKind::File =>
                    {
                        if self
                            .writer
                            .directory_snapshot(changed_path.clone())?
                            .is_some()
                        {
                            self.delete_scope(changed_path, true, stats)?;
                        }
                        self.index_observed_batch(vec![entry], stats, cancellation, on_progress)
                            .await?;
                    }
                    FilesystemObservation::Complete(_) => {
                        self.delete_scope(changed_path, false, stats)?;
                    }
                    FilesystemObservation::Inaccessible { scope } => {
                        self.mark_scope_inaccessible(&scope, false, stats)?;
                        settled = Some(scope);
                    }
                    FilesystemObservation::Missing { scope }
                    | FilesystemObservation::PolicyExcluded { scope } => {
                        let directory_changed =
                            self.writer.directory_snapshot(scope.clone())?.is_some();
                        self.delete_scope(&scope, directory_changed, stats)?;
                        settled = Some(scope);
                    }
                    FilesystemObservation::DelegatedToNestedRoot { .. } => {}
                }
            }
        }
        Ok(())
    }

    async fn check_known_file(
        &self,
        known_file: KnownFileEntry,
        stats: &mut RebuildStats,
        cancellation: &CancellationToken,
        on_progress: &mut impl FnMut(IndexMaintenanceProgress),
    ) -> SearchResult<()> {
        stats.checked += 1;
        match self.observe_index_path(&known_file.path)? {
            FilesystemObservation::Complete(entry) if entry.kind() == SearchFileKind::File => {
                let observed_signature = observed_file_signature(entry.metadata());
                let name_type = name_type_for(&known_file.path, &MimeDatabase::system());
                if known_file
                    .state
                    .allows_signature_skip(observed_signature, &name_type)
                {
                    stats.skipped += 1;
                } else {
                    self.index_observed_batch(vec![entry], stats, cancellation, on_progress)
                        .await?;
                }
            }
            FilesystemObservation::Complete(entry) if entry.kind() == SearchFileKind::Directory => {
                self.delete_scope(&known_file.path, false, stats)?;
                self.cold_scan_scope(&known_file.path, stats, cancellation, on_progress)
                    .await?;
            }
            FilesystemObservation::Complete(_) => {
                self.delete_scope(&known_file.path, false, stats)?;
            }
            FilesystemObservation::Inaccessible { scope } => {
                self.mark_scope_inaccessible(&scope, false, stats)?;
            }
            FilesystemObservation::Missing { scope }
            | FilesystemObservation::PolicyExcluded { scope } => {
                self.delete_scope(&scope, false, stats)?;
            }
            FilesystemObservation::DelegatedToNestedRoot { .. } => {}
        }
        report_progress_if_due(stats, containing_directory(&known_file.path), on_progress);
        Ok(())
    }

    async fn cold_scan_scope(
        &self,
        scope: &Path,
        stats: &mut RebuildStats,
        cancellation: &CancellationToken,
        on_progress: &mut impl FnMut(IndexMaintenanceProgress),
    ) -> SearchResult<()> {
        let Some((root, boundary)) = self.observable_boundary_for_path(scope)? else {
            return Ok(());
        };
        match self.observe_index_path(scope)? {
            FilesystemObservation::Complete(entry) if entry.kind() == SearchFileKind::Directory => {
                self.crawl_directory_tree(&boundary, &root, scope, stats, cancellation, on_progress)
                    .await
            }
            FilesystemObservation::Complete(entry) if entry.kind() == SearchFileKind::File => {
                self.index_observed_batch(vec![entry], stats, cancellation, on_progress)
                    .await
            }
            FilesystemObservation::Complete(_) => self.delete_scope(scope, false, stats),
            FilesystemObservation::Inaccessible { scope } => {
                self.mark_scope_inaccessible(&scope, true, stats)
            }
            FilesystemObservation::Missing { scope }
            | FilesystemObservation::PolicyExcluded { scope } => {
                self.delete_scope(&scope, true, stats)
            }
            FilesystemObservation::DelegatedToNestedRoot { .. } => Ok(()),
        }
    }

    async fn crawl_directory_tree(
        &self,
        boundary: &LocalFilesystemBoundary,
        root: &Path,
        scope: &Path,
        stats: &mut RebuildStats,
        cancellation: &CancellationToken,
        on_progress: &mut impl FnMut(IndexMaintenanceProgress),
    ) -> SearchResult<()> {
        let mut walker =
            match boundary.walk_directory(scope, TraversalDepth::Recursive, cancellation)? {
                FilesystemObservation::Complete(walker) => walker,
                FilesystemObservation::Inaccessible { scope } => {
                    self.mark_scope_inaccessible(&scope, true, stats)?;
                    return Ok(());
                }
                FilesystemObservation::Missing { scope }
                | FilesystemObservation::PolicyExcluded { scope } => {
                    self.delete_scope(&scope, true, stats)?;
                    return Ok(());
                }
                FilesystemObservation::DelegatedToNestedRoot { .. } => return Ok(()),
            };
        let mut pending_batch = PendingClassificationBatch::new();

        while let Some(event) = walker.next_event()? {
            ensure_not_cancelled(cancellation)?;
            match event {
                TraversalEvent::Entry(entry) if entry.kind() == SearchFileKind::File => {
                    pending_batch
                        .push(self, entry, stats, cancellation, on_progress)
                        .await?;
                }
                TraversalEvent::Entry(_) => {}
                TraversalEvent::Observation(FilesystemObservation::Complete(directory)) => {
                    self.index_observed_batch(
                        pending_batch.take_entries(),
                        stats,
                        cancellation,
                        on_progress,
                    )
                    .await?;
                    stats.directories_enumerated += 1;
                    self.reconcile_known_direct_children(&directory, stats)?;
                    self.persist_directory_snapshot(
                        &directory,
                        root,
                        EntryObservationState::Observable,
                        stats,
                    )?;
                    on_progress(stats.progress(&directory));
                }
                TraversalEvent::Observation(FilesystemObservation::Inaccessible { scope }) => {
                    if scope != root {
                        self.persist_directory_snapshot(
                            &scope,
                            root,
                            EntryObservationState::Inaccessible,
                            stats,
                        )?;
                        self.mark_scope_inaccessible(&scope, true, stats)?;
                    }
                }
                TraversalEvent::Observation(FilesystemObservation::Missing { scope })
                | TraversalEvent::Observation(FilesystemObservation::PolicyExcluded { scope }) => {
                    self.delete_scope(&scope, true, stats)?;
                }
                TraversalEvent::Observation(FilesystemObservation::DelegatedToNestedRoot {
                    ..
                }) => {}
            }
        }

        self.index_observed_batch(
            pending_batch.into_entries(),
            stats,
            cancellation,
            on_progress,
        )
        .await
    }

    /// 重新列一个已知的文件夹。里面还记着进不去的子文件夹（它跟着上级一起藏起来的）也一层层重新列。
    async fn reconcile_directory(
        &self,
        directory: &Path,
        stats: &mut RebuildStats,
        cancellation: &CancellationToken,
        on_progress: &mut impl FnMut(IndexMaintenanceProgress),
    ) -> SearchResult<()> {
        let mut waiting = vec![directory.to_path_buf()];
        while let Some(directory) = waiting.pop() {
            let hidden = self.list_known_directory(&directory, stats, cancellation, on_progress);
            waiting.extend(hidden.await?);
        }
        Ok(())
    }

    /// 列 `directory` 这一层，交回里面还记着进不去的子文件夹。
    async fn list_known_directory(
        &self,
        directory: &Path,
        stats: &mut RebuildStats,
        cancellation: &CancellationToken,
        on_progress: &mut impl FnMut(IndexMaintenanceProgress),
    ) -> SearchResult<Vec<PathBuf>> {
        let Some((root, boundary)) = self.observable_boundary_for_path(directory)? else {
            return Ok(Vec::new());
        };
        let mut walker = match boundary.walk_directory(
            directory,
            TraversalDepth::DirectChildren,
            cancellation,
        )? {
            FilesystemObservation::Complete(walker) => walker,
            FilesystemObservation::Inaccessible { scope } => {
                self.mark_scope_inaccessible(&scope, true, stats)?;
                return Ok(Vec::new());
            }
            FilesystemObservation::Missing { scope }
            | FilesystemObservation::PolicyExcluded { scope } => {
                self.delete_scope(&scope, true, stats)?;
                return Ok(Vec::new());
            }
            FilesystemObservation::DelegatedToNestedRoot { .. } => return Ok(Vec::new()),
        };
        let mut pending_batch = PendingClassificationBatch::new();
        let mut hidden = Vec::new();

        while let Some(event) = walker.next_event()? {
            ensure_not_cancelled(cancellation)?;
            match event {
                TraversalEvent::Entry(entry) if entry.kind() == SearchFileKind::File => {
                    if self
                        .writer
                        .directory_snapshot(entry.path().to_path_buf())?
                        .is_some()
                    {
                        self.delete_scope(entry.path(), true, stats)?;
                    }
                    pending_batch
                        .push(self, entry, stats, cancellation, on_progress)
                        .await?;
                }
                TraversalEvent::Entry(entry) if entry.kind() == SearchFileKind::Directory => {
                    match self.writer.directory_snapshot(entry.path().to_path_buf())? {
                        None => {
                            self.delete_scope(entry.path(), false, stats)?;
                            self.crawl_directory_tree(
                                &boundary,
                                &root,
                                entry.path(),
                                stats,
                                cancellation,
                                on_progress,
                            )
                            .await?;
                        }
                        Some(known) => match known.observation_state {
                            EntryObservationState::Observable => {}
                            EntryObservationState::Inaccessible => {
                                hidden.push(entry.path().to_path_buf());
                            }
                        },
                    }
                }
                TraversalEvent::Entry(_) => {}
                TraversalEvent::Observation(FilesystemObservation::Complete(scope)) => {
                    self.index_observed_batch(
                        pending_batch.take_entries(),
                        stats,
                        cancellation,
                        on_progress,
                    )
                    .await?;
                    stats.directories_enumerated += 1;
                    self.reconcile_known_direct_children(&scope, stats)?;
                    self.persist_directory_snapshot(
                        &scope,
                        &root,
                        EntryObservationState::Observable,
                        stats,
                    )?;
                }
                TraversalEvent::Observation(FilesystemObservation::Inaccessible { scope }) => {
                    self.mark_scope_inaccessible(&scope, true, stats)?;
                }
                TraversalEvent::Observation(FilesystemObservation::Missing { scope })
                | TraversalEvent::Observation(FilesystemObservation::PolicyExcluded { scope }) => {
                    self.delete_scope(&scope, true, stats)?;
                }
                TraversalEvent::Observation(FilesystemObservation::DelegatedToNestedRoot {
                    ..
                }) => {}
            }
        }

        self.index_observed_batch(
            pending_batch.into_entries(),
            stats,
            cancellation,
            on_progress,
        )
        .await?;
        Ok(hidden)
    }

    fn reconcile_known_direct_children(
        &self,
        directory: &Path,
        stats: &mut RebuildStats,
    ) -> SearchResult<()> {
        let mut after_path = None;
        loop {
            let page = self.writer.direct_children_page(
                directory.to_path_buf(),
                after_path.clone(),
                MAX_KNOWN_ENTRY_PAGE_ENTRIES,
            )?;
            if page.is_empty() {
                break;
            }
            after_path = page.last().map(|child| child.path.clone());
            for child in page {
                match self.observe_index_path(&child.path)? {
                    FilesystemObservation::Complete(entry) if entry.kind() == child.kind => {}
                    FilesystemObservation::Complete(_) => {
                        self.delete_scope(
                            &child.path,
                            child.kind == SearchFileKind::Directory,
                            stats,
                        )?;
                    }
                    FilesystemObservation::Inaccessible { scope } => {
                        self.mark_scope_inaccessible(
                            &scope,
                            child.kind == SearchFileKind::Directory,
                            stats,
                        )?;
                    }
                    FilesystemObservation::Missing { scope }
                    | FilesystemObservation::PolicyExcluded { scope } => {
                        self.delete_scope(&scope, child.kind == SearchFileKind::Directory, stats)?;
                    }
                    FilesystemObservation::DelegatedToNestedRoot { .. } => {}
                }
            }
        }
        Ok(())
    }

    pub(super) async fn index_observed_batch(
        &self,
        entries: Vec<FilesystemEntry>,
        stats: &mut RebuildStats,
        cancellation: &CancellationToken,
        on_progress: &mut impl FnMut(IndexMaintenanceProgress),
    ) -> SearchResult<()> {
        if entries.is_empty() {
            return Ok(());
        }
        ensure_not_cancelled(cancellation)?;

        let observed_files = entries
            .iter()
            .map(|entry| ObservedFile {
                path: entry.path().to_path_buf(),
                signature: observed_file_signature(entry.metadata()),
            })
            .collect::<Vec<_>>();
        let classifications = self.writer.classify_observed(observed_files)?;
        if classifications.len() != entries.len() {
            return Err(SearchError::WorkerFailed(
                "writer returned an incomplete classification batch".to_owned(),
            ));
        }

        // 一批用同一个类型库：库在批中途被换掉时，这批仍按同一套规则判断。
        let types = MimeDatabase::system();
        let now_ms = wall_clock_ms();
        let mut pending_mutations = Vec::new();
        let mut pending_mutation_bytes = 0_usize;
        for (entry, classification) in entries.into_iter().zip(classifications) {
            ensure_not_cancelled(cancellation)?;
            let observed_signature = observed_file_signature(entry.metadata());
            let name_type = name_type_for(entry.path(), &types);
            stats.scanned += 1;
            if classification
                .known_entry
                .as_ref()
                .is_some_and(|known_entry| {
                    known_entry.allows_signature_skip(observed_signature, &name_type)
                })
            {
                stats.skipped += 1;
                report_progress_if_due(stats, containing_directory(entry.path()), on_progress);
                continue;
            }

            let unchanged_content = classification.known_entry.as_ref().and_then(|known_entry| {
                self.unchanged_content_mutation(
                    entry.path(),
                    entry.metadata(),
                    observed_signature,
                    known_entry,
                    &name_type,
                )
            });
            let mutation = match unchanged_content {
                Some(mutation) => mutation,
                None => {
                    let changed_file_pipeline = self
                        .plan_changed_file_pipeline(
                            entry.path(),
                            entry.metadata(),
                            observed_signature,
                            &types,
                        )
                        .await;
                    self.changed_file_mutation(
                        entry.path(),
                        changed_file_pipeline,
                        classification.known_entry.as_ref(),
                        now_ms,
                        stats,
                        cancellation,
                    )
                    .await?
                }
            };
            let mutation_bytes = scan_file_mutation_bytes(&mutation);
            if !pending_mutations.is_empty()
                && pending_mutation_bytes.saturating_add(mutation_bytes)
                    > MAX_WRITER_FILE_PAYLOAD_BYTES
            {
                self.apply_file_mutations(std::mem::take(&mut pending_mutations), stats)?;
                pending_mutation_bytes = 0;
            }
            pending_mutation_bytes = pending_mutation_bytes.saturating_add(mutation_bytes);
            pending_mutations.push(mutation);
            stats.changed += 1;
            report_progress_if_due(stats, containing_directory(entry.path()), on_progress);
        }

        self.apply_file_mutations(pending_mutations, stats)
    }

    fn apply_file_mutations(
        &self,
        mutations: Vec<ScanFileMutation>,
        stats: &mut RebuildStats,
    ) -> SearchResult<()> {
        if mutations.is_empty() {
            return Ok(());
        }
        stats.database_mutations = stats
            .database_mutations
            .saturating_add(mutations.len() as u64);
        self.writer.apply_file_batch(mutations)
    }

    fn persist_directory_snapshot(
        &self,
        directory: &Path,
        root: &Path,
        observation_state: EntryObservationState,
        stats: &mut RebuildStats,
    ) -> SearchResult<()> {
        let FilesystemObservation::Complete(entry) = observe_path(directory) else {
            return Ok(());
        };
        if entry.kind() != SearchFileKind::Directory {
            return Ok(());
        }
        let next_snapshot = DirectorySnapshot {
            path: directory.to_path_buf(),
            parent_path: directory.parent().unwrap_or(Path::new("")).to_path_buf(),
            root_path: root.to_path_buf(),
            signature: directory_signature(entry.metadata()),
            observation_state,
        };
        let snapshot_changed = self
            .writer
            .directory_snapshot(directory.to_path_buf())?
            .as_ref()
            != Some(&next_snapshot);
        // 根目录自己不是搜索结果；不可访问的目录由范围标记藏起来。
        let has_listing_row =
            observation_state == EntryObservationState::Observable && directory != root;
        let listing_row_due = has_listing_row
            && (snapshot_changed
                || !self
                    .writer
                    .directory_listing_row_current(directory.to_path_buf())?);
        if !snapshot_changed && !listing_row_due {
            return Ok(());
        }
        self.writer.upsert_directory(
            next_snapshot,
            listing_row_due.then(|| directory_listing_row(directory, entry.metadata())),
        )?;
        stats.database_mutations += 1;
        if snapshot_changed {
            stats.directory_snapshots_changed += 1;
        }
        Ok(())
    }

    fn mark_scope_inaccessible(
        &self,
        scope: &Path,
        directory_changed: bool,
        stats: &mut RebuildStats,
    ) -> SearchResult<()> {
        if self
            .config
            .owning_root(scope)
            .is_some_and(|root| root == scope)
        {
            return Ok(());
        }
        if !self.writer.mark_scope_inaccessible(scope.to_path_buf())? {
            return Ok(());
        }
        stats.changed += 1;
        stats.database_mutations += 1;
        if directory_changed {
            stats.directory_snapshots_changed += 1;
        }
        Ok(())
    }

    fn delete_scope(
        &self,
        scope: &Path,
        directory_changed: bool,
        stats: &mut RebuildStats,
    ) -> SearchResult<()> {
        self.delete_owned_scope(scope)?;
        stats.changed += 1;
        stats.database_mutations += 1;
        if directory_changed {
            stats.directory_snapshots_changed += 1;
        }
        Ok(())
    }

    /// 被跳过的目录（隐藏、.nomedia）里可以有用户另加的搜索位置：外层删这棵子树时只删自己的行。
    fn delete_owned_scope(&self, scope: &Path) -> SearchResult<()> {
        let nested_roots = self
            .config
            .roots
            .iter()
            .filter(|root| root.starts_with(scope) && root.as_path() != scope)
            .cloned()
            .collect();
        self.writer.delete_scope(scope.to_path_buf(), nested_roots)
    }

    fn observe_index_path(
        &self,
        path: &Path,
    ) -> SearchResult<FilesystemObservation<FilesystemEntry>> {
        let Some(root) = self.config.owning_root(path) else {
            return Ok(FilesystemObservation::PolicyExcluded {
                scope: path.to_path_buf(),
            });
        };
        if !self.config.path_is_available(path) {
            return Ok(FilesystemObservation::Inaccessible {
                scope: root.to_path_buf(),
            });
        }
        let Some(root_identity) = self.unchanged_root_identity(root) else {
            return Ok(FilesystemObservation::Inaccessible {
                scope: root.to_path_buf(),
            });
        };
        match observe_path(path) {
            FilesystemObservation::Complete(entry) => {
                let policy_excluded = entry.metadata().dev() != root_identity.device
                    || (path != root
                        && match entry.kind() {
                            SearchFileKind::Directory => self.rules.should_skip_directory(path),
                            SearchFileKind::File => self.rules.should_skip_path(path),
                            _ => true,
                        });
                if policy_excluded {
                    Ok(FilesystemObservation::PolicyExcluded {
                        scope: path.to_path_buf(),
                    })
                } else {
                    Ok(FilesystemObservation::Complete(entry))
                }
            }
            observation => Ok(observation),
        }
    }

    fn observable_boundary_for_path(
        &self,
        path: &Path,
    ) -> SearchResult<Option<(PathBuf, LocalFilesystemBoundary)>> {
        let Some(root) = self.config.owning_root(path).map(Path::to_path_buf) else {
            return Ok(None);
        };
        if !self.config.path_is_available(path) {
            return Ok(None);
        }
        if self.unchanged_root_identity(&root).is_none() {
            return Ok(None);
        }
        match LocalFilesystemBoundary::observe(&root, &self.rules)? {
            FilesystemObservation::Complete(boundary) => Ok(Some((root, boundary))),
            FilesystemObservation::Inaccessible { .. } => Ok(None),
            FilesystemObservation::Missing { scope }
            | FilesystemObservation::PolicyExcluded { scope } => {
                self.delete_owned_scope(&scope)?;
                Ok(None)
            }
            FilesystemObservation::DelegatedToNestedRoot { .. } => Ok(None),
        }
    }

    /// 根还是这次维护开始时的那个目录才有：卸掉挂载露出来的底层目录、换成的别的目录都不算，
    /// 那时根「暂时读不了」，已有的索引不动。
    fn unchanged_root_identity(&self, root: &Path) -> Option<RootIdentity> {
        let expected = self
            .root_identities
            .iter()
            .find_map(|(candidate, identity)| (candidate == root).then_some(*identity))?;
        (RootIdentity::of_directory(root)? == expected).then_some(expected)
    }
}
