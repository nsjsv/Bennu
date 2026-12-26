use std::path::{Path, PathBuf};

use rusqlite::{params, OptionalExtension, Transaction};

use crate::error::{SearchError, SearchResult};
use crate::extractor::ExtractionStatus;
use crate::path_encoding::{path_from_storage, storage_bytes};
use crate::{SearchPathDecision, SearchPathPolicy, VersionedSearchPathPreferences};

use super::{recursive_storage_range, SearchDatabase};

/// 搜索位置所在的挂载点。库里只存挂载点：设备号是内核挂载时分配的，btrfs 子卷、tmpfs
/// 的号每次开机都变，跨开机拿来比会把没换过的盘当成换了，整个位置被藏起来再全部重查。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SearchRootMount {
    pub(crate) root_path: PathBuf,
    pub(crate) mount_point: PathBuf,
    /// 本次运行里观测到的设备号：同一挂载点换了盘、中间那次卸载没被看到时靠它认出来。
    /// 从库里读出的记录本次运行还没观测过，是 None。
    pub(crate) device: Option<u64>,
}

/// 搜索位置的一次变化：写进库的新配置和挂载记录，加上这次各个根怎么样了。暂时读不了的只记下、索引照留；
/// 真没了的清掉它自己的索引。盘拔了又插上（设备号可能变）的不在这里动：重启维护时逐个核对，没动过的一行不写。
#[derive(Debug, Clone)]
pub(crate) struct SearchPathTransition {
    pub(crate) effective: VersionedSearchPathPreferences,
    pub(crate) policy: SearchPathPolicy,
    pub(crate) mounts: Vec<SearchRootMount>,
    pub(crate) unavailable_roots: Vec<PathBuf>,
    pub(crate) removed_roots: Vec<PathBuf>,
    pub(crate) affected_scopes: Vec<PathBuf>,
}

impl SearchRootMount {
    /// `observed` 和这条记录是同一个挂载：挂载点相同，本次运行里看到过的设备号也没变。
    pub(crate) fn same_mount(&self, observed: &Self) -> bool {
        self.mount_point == observed.mount_point
            && self
                .device
                .zip(observed.device)
                .is_none_or(|(expected, seen)| expected == seen)
    }
}

impl SearchDatabase {
    pub(crate) fn initialize_search_path_configuration(
        &self,
        initial: &VersionedSearchPathPreferences,
    ) -> SearchResult<VersionedSearchPathPreferences> {
        let preferences = serde_json::to_vec(&initial.preferences)?;
        self.connection.execute(
            "INSERT INTO search_path_configuration(singleton, revision, preferences)
             VALUES (1, ?1, ?2)
             ON CONFLICT(singleton) DO NOTHING",
            params![revision_to_i64(initial.revision)?, preferences],
        )?;
        self.read_search_path_configuration()?
            .ok_or_else(|| SearchError::InvalidDatabaseSchema {
                message: "search path configuration snapshot is missing".to_owned(),
            })
    }

    pub(crate) fn read_search_path_configuration(
        &self,
    ) -> SearchResult<Option<VersionedSearchPathPreferences>> {
        self.connection
            .query_row(
                "SELECT revision, preferences
                 FROM search_path_configuration
                 WHERE singleton = 1",
                [],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?)),
            )
            .optional()?
            .map(|(revision, preferences)| {
                Ok(VersionedSearchPathPreferences {
                    revision: stored_revision(revision)?,
                    preferences: serde_json::from_slice(&preferences)?,
                })
            })
            .transpose()
    }

    pub(crate) fn read_search_root_mounts(&self) -> SearchResult<Vec<SearchRootMount>> {
        let mut statement = self.connection.prepare(
            "SELECT root_path, mount_point
             FROM search_root_mounts ORDER BY root_path",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(SearchRootMount {
                root_path: path_from_storage(row.get::<_, Vec<u8>>(0)?),
                mount_point: path_from_storage(row.get::<_, Vec<u8>>(1)?),
                device: None,
            })
        })?;
        rows.map(|row| row.map_err(Into::into)).collect()
    }

    pub(crate) fn replace_search_root_states(
        &self,
        roots: &[PathBuf],
        unavailable_roots: &[PathBuf],
    ) -> SearchResult<()> {
        let transaction = self.connection.unchecked_transaction()?;
        replace_search_root_states(&transaction, roots, unavailable_roots)?;
        transaction.commit()?;
        Ok(())
    }

    pub(crate) fn apply_search_path_transition(
        &self,
        transition: &SearchPathTransition,
    ) -> SearchResult<()> {
        let SearchPathTransition {
            effective,
            policy,
            mounts,
            unavailable_roots,
            removed_roots,
            affected_scopes,
        } = transition;
        // 还没有生效配置的库是正文开着时建的。
        let previous_content_indexing = self
            .read_search_path_configuration()?
            .map(|previous| previous.preferences)
            .unwrap_or_default()
            .content_indexing_enabled;
        let transaction = self.connection.unchecked_transaction()?;
        collect_path_transition_rows(&transaction, policy, removed_roots, affected_scopes)?;
        if previous_content_indexing != effective.preferences.content_indexing_enabled {
            requeue_content_after_switch(
                &transaction,
                effective.preferences.content_indexing_enabled,
            )?;
        }
        replace_search_path_snapshot(&transaction, effective)?;
        replace_search_root_mounts(&transaction, mounts)?;
        replace_search_root_states(&transaction, policy.roots(), unavailable_roots)?;
        transaction.execute_batch(
            "DELETE FROM file_search_snippets
                WHERE file_rowid IN (SELECT rowid FROM search_path_purge_files);
             DELETE FROM file_search_fts
                WHERE rowid IN (SELECT rowid FROM search_path_purge_files);
             DELETE FROM files
                WHERE rowid IN (SELECT rowid FROM search_path_purge_files);
             DELETE FROM directory_snapshots
                WHERE path IN (SELECT path FROM search_path_purge_directories);
             DROP TABLE search_path_purge_files;
             DROP TABLE search_path_purge_directories;",
        )?;
        transaction.commit()?;
        Ok(())
    }
}

/// 正文开关切换后，正文和新开关对不上的文件重新排队：关了的把已经入索引的正文清掉，开了的把
/// 因为关着而跳过的读进来。温核对只放过正文阶段不是 pending 的行，排队就是把阶段置回 pending；
/// 冷却一并清掉，关正文不读文件，不该等冷却到期。
fn requeue_content_after_switch(
    transaction: &Transaction<'_>,
    content_indexing_enabled: bool,
) -> SearchResult<()> {
    let mismatched_status = if content_indexing_enabled {
        ExtractionStatus::Disabled
    } else {
        ExtractionStatus::Indexed
    };
    transaction.execute(
        "UPDATE files
         SET content_stage_state = 'pending', content_cooldown_until_ms = NULL
         WHERE content_status = ?1 AND kind <> 'directory'",
        [serde_json::to_string(&mismatched_status)?],
    )?;
    Ok(())
}

fn replace_search_path_snapshot(
    transaction: &Transaction<'_>,
    versioned: &VersionedSearchPathPreferences,
) -> SearchResult<()> {
    let preferences = serde_json::to_vec(&versioned.preferences)?;
    transaction.execute(
        "INSERT INTO search_path_configuration(singleton, revision, preferences)
         VALUES (1, ?1, ?2)
         ON CONFLICT(singleton) DO UPDATE SET
             revision = excluded.revision,
             preferences = excluded.preferences",
        params![revision_to_i64(versioned.revision)?, preferences],
    )?;
    Ok(())
}

fn replace_search_root_mounts(
    transaction: &Transaction<'_>,
    mounts: &[SearchRootMount],
) -> SearchResult<()> {
    transaction.execute("DELETE FROM search_root_mounts", [])?;
    let mut statement = transaction
        .prepare("INSERT INTO search_root_mounts(root_path, mount_point) VALUES (?1, ?2)")?;
    for mount in mounts {
        statement.execute(params![
            storage_bytes(&mount.root_path),
            storage_bytes(&mount.mount_point),
        ])?;
    }
    Ok(())
}

fn replace_search_root_states(
    transaction: &Transaction<'_>,
    roots: &[PathBuf],
    unavailable_roots: &[PathBuf],
) -> SearchResult<()> {
    transaction.execute("DELETE FROM search_path_root_states", [])?;
    let mut statement = transaction.prepare(
        "INSERT INTO search_path_root_states(
            root_path, descendant_lower, descendant_upper, unavailable
         ) VALUES (?1, ?2, ?3, ?4)",
    )?;
    for root in roots {
        let range = recursive_storage_range(root);
        statement.execute(params![
            range.exact_path,
            range.descendant_lower,
            range.descendant_upper,
            i64::from(
                unavailable_roots
                    .iter()
                    .any(|unavailable| unavailable == root)
            ),
        ])?;
    }
    Ok(())
}

fn collect_path_transition_rows(
    transaction: &Transaction<'_>,
    policy: &SearchPathPolicy,
    removed_roots: &[PathBuf],
    affected_scopes: &[PathBuf],
) -> SearchResult<()> {
    transaction.execute_batch(
        "DROP TABLE IF EXISTS temp.search_path_purge_files;
         DROP TABLE IF EXISTS temp.search_path_purge_directories;
         CREATE TEMP TABLE search_path_purge_files(rowid INTEGER PRIMARY KEY);
         CREATE TEMP TABLE search_path_purge_directories(path BLOB PRIMARY KEY) WITHOUT ROWID;",
    )?;

    for scope in transition_scan_scopes(affected_scopes, removed_roots) {
        collect_file_transition_rows(transaction, policy, removed_roots, &scope)?;
        collect_directory_transition_rows(transaction, policy, removed_roots, &scope)?;
    }
    Ok(())
}

fn collect_file_transition_rows(
    transaction: &Transaction<'_>,
    policy: &SearchPathPolicy,
    removed_roots: &[PathBuf],
    scope: &Path,
) -> SearchResult<()> {
    let range = recursive_storage_range(scope);
    let mut after_path = Vec::<u8>::new();
    loop {
        let rows = {
            let mut statement = transaction.prepare(
                "SELECT rowid, path FROM files
                 WHERE path > ?4
                   AND (path = ?1 OR (path >= ?2 AND path < ?3))
                 ORDER BY path LIMIT ?5",
            )?;
            let rows = statement
                .query_map(
                    params![
                        range.exact_path,
                        range.descendant_lower,
                        range.descendant_upper,
                        after_path,
                        512_i64,
                    ],
                    |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?)),
                )?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };
        let Some((_, last_path)) = rows.last() else {
            break;
        };
        after_path = last_path.clone();
        for (rowid, path) in rows {
            match policy.decision(&path_from_storage(path)) {
                SearchPathDecision::Included { owning_root }
                    if removed_roots.iter().any(|root| root == owning_root) =>
                {
                    transaction.execute(
                        "INSERT OR IGNORE INTO search_path_purge_files(rowid) VALUES (?1)",
                        [rowid],
                    )?;
                }
                SearchPathDecision::Included { .. } => {}
                SearchPathDecision::Excluded { .. } | SearchPathDecision::OutsideIndex => {
                    transaction.execute(
                        "INSERT OR IGNORE INTO search_path_purge_files(rowid) VALUES (?1)",
                        [rowid],
                    )?;
                }
            }
        }
    }
    Ok(())
}

fn collect_directory_transition_rows(
    transaction: &Transaction<'_>,
    policy: &SearchPathPolicy,
    removed_roots: &[PathBuf],
    scope: &Path,
) -> SearchResult<()> {
    let range = recursive_storage_range(scope);
    let mut after_path = Vec::<u8>::new();
    loop {
        let paths = {
            let mut statement = transaction.prepare(
                "SELECT path FROM directory_snapshots
                 WHERE path > ?4
                   AND (path = ?1 OR (path >= ?2 AND path < ?3))
                 ORDER BY path LIMIT ?5",
            )?;
            let paths = statement
                .query_map(
                    params![
                        range.exact_path,
                        range.descendant_lower,
                        range.descendant_upper,
                        after_path,
                        512_i64,
                    ],
                    |row| row.get::<_, Vec<u8>>(0),
                )?
                .collect::<Result<Vec<_>, _>>()?;
            paths
        };
        let Some(last_path) = paths.last() else {
            break;
        };
        after_path = last_path.clone();
        for path in paths {
            match policy.decision(&path_from_storage(path.clone())) {
                SearchPathDecision::Included { owning_root }
                    if removed_roots.iter().any(|root| root == owning_root) =>
                {
                    transaction.execute(
                        "INSERT OR IGNORE INTO search_path_purge_directories(path) VALUES (?1)",
                        [path],
                    )?;
                }
                SearchPathDecision::Included { owning_root } => {
                    transaction.execute(
                        "UPDATE directory_snapshots SET root_path = ?1 WHERE path = ?2",
                        params![storage_bytes(owning_root), path],
                    )?;
                }
                SearchPathDecision::Excluded { .. } | SearchPathDecision::OutsideIndex => {
                    transaction.execute(
                        "INSERT OR IGNORE INTO search_path_purge_directories(path) VALUES (?1)",
                        [path],
                    )?;
                }
            }
        }
    }
    Ok(())
}

fn transition_scan_scopes(affected_scopes: &[PathBuf], removed_roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut scopes = affected_scopes
        .iter()
        .chain(removed_roots)
        .cloned()
        .collect::<Vec<_>>();
    scopes.sort_by(|left, right| {
        left.components()
            .count()
            .cmp(&right.components().count())
            .then_with(|| left.cmp(right))
    });
    let mut collapsed = Vec::<PathBuf>::new();
    for scope in scopes {
        if !collapsed.iter().any(|ancestor| scope.starts_with(ancestor)) {
            collapsed.push(scope);
        }
    }
    collapsed
}

fn stored_revision(revision: i64) -> SearchResult<u64> {
    u64::try_from(revision).map_err(|_| SearchError::InvalidDatabaseSchema {
        message: format!("negative search path configuration revision: {revision}"),
    })
}

fn revision_to_i64(revision: u64) -> SearchResult<i64> {
    i64::try_from(revision).map_err(|_| {
        SearchError::InvalidConfiguration(format!(
            "search path configuration revision exceeds SQLite range: {revision}"
        ))
    })
}

#[cfg(test)]
#[path = "path_configuration_tests.rs"]
mod tests;
