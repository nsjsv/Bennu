use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::database::{SearchDatabase, SearchRootMount};
use crate::error::{SearchError, SearchResult};
use crate::model::{SearchPathConfigurationPhase, SearchRootAvailability, SearchRootStatus};
use crate::search_path_store::SearchPathStore;
use crate::{
    SearchIndexConfig, SearchPathPolicy, SearchPathPreferences, VersionedSearchPathPreferences,
};

use super::root_mount::observe_root_mounts;

/// 搜索位置的所有者状态，只由 `DaemonState` 在操作锁下改。
pub(super) struct PathConfigurationRuntime {
    pub(super) desired: VersionedSearchPathPreferences,
    pub(super) effective: VersionedSearchPathPreferences,
    pub(super) policy: Option<SearchPathPolicy>,
    pub(super) effective_config: SearchIndexConfig,
    pub(super) mounts: Vec<SearchRootMount>,
    pub(super) unavailable_roots: Vec<PathBuf>,
    pub(super) root_identities: Vec<(PathBuf, RootIdentity)>,
    pub(super) pending_frontiers: Vec<PathBuf>,
    /// 最近一次挂载观测得出的各自定义位置状态；查状态只读它，不自己观测。
    pub(super) root_statuses: Vec<SearchRootStatus>,
}

impl PathConfigurationRuntime {
    pub(super) fn roots(&self) -> Vec<PathBuf> {
        self.policy
            .as_ref()
            .map(|policy| policy.roots().to_vec())
            .unwrap_or_default()
    }

    pub(super) fn refresh_root_statuses(
        &mut self,
        mount_observation: &SearchResult<Vec<SearchRootMount>>,
    ) {
        self.root_statuses = self
            .policy
            .as_ref()
            .map(|policy| {
                root_statuses_from_mount_observation_with_identities(
                    &policy.preferences().custom_roots,
                    &self.mounts,
                    mount_observation,
                    &self.root_identities,
                )
            })
            .unwrap_or_default();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct RootIdentity {
    pub(super) device: u64,
    pub(super) inode: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RootObservation {
    Available {
        identity: RootIdentity,
        empty: bool,
    },
    Missing {
        message: String,
    },
    Inaccessible {
        message: String,
    },
}

#[derive(Debug, Default)]
pub(super) struct RootAvailabilityTransition {
    pub(super) unavailable_roots: Vec<PathBuf>,
    pub(super) invalidated_roots: Vec<PathBuf>,
    pub(super) removed_roots: Vec<PathBuf>,
    pub(super) root_identities: Vec<(PathBuf, RootIdentity)>,
}

pub(super) fn initialize_path_configuration(
    database: &SearchDatabase,
    base_config: &SearchIndexConfig,
    home_directory: Option<&Path>,
    path_store: Option<&SearchPathStore>,
) -> SearchResult<(PathConfigurationRuntime, SearchPathConfigurationPhase)> {
    let Some(home_directory) = home_directory else {
        let initial = VersionedSearchPathPreferences {
            revision: 0,
            preferences: SearchPathPreferences::default(),
        };
        let effective = database.initialize_search_path_configuration(&initial)?;
        database.replace_search_root_states(&base_config.roots, &base_config.unavailable_roots)?;
        return Ok((
            PathConfigurationRuntime {
                desired: effective.clone(),
                effective,
                policy: None,
                effective_config: base_config.clone(),
                mounts: Vec::new(),
                unavailable_roots: Vec::new(),
                root_identities: base_config
                    .roots
                    .iter()
                    .filter_map(|root| {
                        let metadata = fs::symlink_metadata(root).ok()?;
                        metadata
                            .is_dir()
                            .then_some((
                                root.clone(),
                                RootIdentity {
                                    device: metadata.dev(),
                                    inode: metadata.ino(),
                                },
                            ))
                    })
                    .collect(),
                pending_frontiers: Vec::new(),
                root_statuses: Vec::new(),
            },
            SearchPathConfigurationPhase::Ready,
        ));
    };
    let existing = database.read_search_path_configuration()?;
    let previous_mounts = database.read_search_root_mounts()?;
    let path_store = path_store.expect("Home-backed daemon must own a search path sidecar");
    let desired = match path_store.load() {
        Ok(Some(desired)) => desired,
        Ok(None) => VersionedSearchPathPreferences {
            revision: 0,
            preferences: SearchPathPreferences::default(),
        },
        Err(error) => {
            return failed_path_configuration_runtime(
                database,
                base_config,
                home_directory,
                None,
                existing,
                previous_mounts,
                error.to_string(),
            );
        }
    };
    let desired = match existing.as_ref() {
        Some(effective) if desired.revision <= effective.revision && desired != *effective => {
            if let Err(error) = path_store.replace(effective) {
                return failed_path_configuration_runtime(
                    database,
                    base_config,
                    home_directory,
                    Some(effective.clone()),
                    existing,
                    previous_mounts,
                    error.to_string(),
                );
            }
            effective.clone()
        }
        _ => desired,
    };
    let policy =
        match SearchPathPolicy::new(home_directory.to_path_buf(), desired.preferences.clone()) {
            Ok(policy) => policy,
            Err(message) => {
                return failed_path_configuration_runtime(
                    database,
                    base_config,
                    home_directory,
                    Some(desired),
                    existing,
                    previous_mounts,
                    message,
                );
            }
        };
    let previous_effective = existing.clone().unwrap_or(VersionedSearchPathPreferences {
        revision: 0,
        preferences: SearchPathPreferences::default(),
    });
    let previous_policy = SearchPathPolicy::new(
        home_directory.to_path_buf(),
        previous_effective.preferences.clone(),
    )
    .map_err(SearchError::InvalidConfiguration)?;
    let policy_change = previous_policy.change_to(&policy);
    let observed_mounts = observe_root_mounts(policy.roots())?;
    let transition = root_availability_transition(
        policy.roots(),
        &previous_mounts,
        &observed_mounts,
        &[],
    );
    let mounts = retained_root_mounts(policy.roots(), &previous_mounts, &observed_mounts);
    // 设备号不存库，只比存下的部分，否则每次启动都要重写一遍挂载记录。
    let recorded = |mounts: &[SearchRootMount]| {
        mounts
            .iter()
            .map(|mount| (mount.root_path.clone(), mount.mount_point.clone()))
            .collect::<Vec<_>>()
    };
    if existing.as_ref() != Some(&desired)
        || recorded(&previous_mounts) != recorded(&mounts)
        || !transition.unavailable_roots.is_empty()
        || !transition.invalidated_roots.is_empty()
        || !transition.removed_roots.is_empty()
    {
        database.apply_search_path_transition(
            &desired,
            &policy,
            &mounts,
            &transition.unavailable_roots,
            &transition.invalidated_roots,
            &transition.removed_roots,
            &policy_change.affected_scopes,
        )?;
    } else {
        database.replace_search_root_states(
            policy.roots(),
            &transition.unavailable_roots,
        )?;
    }
    let unavailable = transition.unavailable_roots;
    let mut runtime = PathConfigurationRuntime {
        desired: desired.clone(),
        effective: desired,
        effective_config: index_config_for_policy(base_config, &policy, unavailable.clone()),
        policy: Some(policy),
        mounts,
        unavailable_roots: unavailable,
        root_identities: transition.root_identities,
        pending_frontiers: policy_change.newly_included_frontiers,
        root_statuses: Vec::new(),
    };
    runtime.refresh_root_statuses(&Ok(observed_mounts));
    Ok((runtime, SearchPathConfigurationPhase::Ready))
}

fn failed_path_configuration_runtime(
    database: &SearchDatabase,
    base_config: &SearchIndexConfig,
    home_directory: &Path,
    desired: Option<VersionedSearchPathPreferences>,
    effective: Option<VersionedSearchPathPreferences>,
    previous_mounts: Vec<SearchRootMount>,
    message: String,
) -> SearchResult<(PathConfigurationRuntime, SearchPathConfigurationPhase)> {
    let Some(effective) = effective else {
        return Err(SearchError::InvalidConfiguration(message));
    };
    let policy = SearchPathPolicy::new(home_directory.to_path_buf(), effective.preferences.clone())
        .map_err(SearchError::InvalidConfiguration)?;
    let observed_mounts = observe_root_mounts(policy.roots())?;
    let mounts = if previous_mounts.is_empty() {
        observed_mounts.clone()
    } else {
        retained_root_mounts(policy.roots(), &previous_mounts, &observed_mounts)
    };
    let transition = root_availability_transition(
        policy.roots(),
        &previous_mounts,
        &observed_mounts,
        &[],
    );
    let unavailable = transition.unavailable_roots;
    database.replace_search_root_states(policy.roots(), &unavailable)?;
    let mut runtime = PathConfigurationRuntime {
        desired: desired.unwrap_or_else(|| effective.clone()),
        effective,
        effective_config: index_config_for_policy(base_config, &policy, unavailable.clone()),
        policy: Some(policy),
        mounts,
        unavailable_roots: unavailable,
        root_identities: transition.root_identities,
        pending_frontiers: Vec::new(),
        root_statuses: Vec::new(),
    };
    runtime.refresh_root_statuses(&Ok(observed_mounts));
    Ok((runtime, SearchPathConfigurationPhase::Failed { message }))
}

pub(super) fn index_config_for_policy(
    base_config: &SearchIndexConfig,
    policy: &SearchPathPolicy,
    unavailable_roots: Vec<PathBuf>,
) -> SearchIndexConfig {
    let mut config = base_config.clone();
    config.roots = policy.roots().to_vec();
    config.excluded_paths = policy.preferences().exclusions.clone();
    config.content_indexing_enabled = policy.preferences().content_indexing_enabled;
    config.unavailable_roots = unavailable_roots;
    config
}

fn observe_root(root: &Path) -> RootObservation {
    let metadata = match fs::symlink_metadata(root) {
        Ok(metadata) => metadata,
        Err(error) => return root_observation_from_error(error),
    };
    if !metadata.file_type().is_dir() {
        return RootObservation::Missing {
            message: "configured search root is not a no-follow directory".to_owned(),
        };
    }
    let mut entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) => return root_observation_from_error(error),
    };
    match entries.next() {
        None => RootObservation::Available {
            identity: RootIdentity {
                device: metadata.dev(),
                inode: metadata.ino(),
            },
            empty: true,
        },
        Some(Ok(_)) => RootObservation::Available {
            identity: RootIdentity {
                device: metadata.dev(),
                inode: metadata.ino(),
            },
            empty: false,
        },
        Some(Err(error)) => RootObservation::Inaccessible {
            message: error.to_string(),
        },
    }
}

fn root_observation_from_error(error: std::io::Error) -> RootObservation {
    match error.kind() {
        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory => {
            RootObservation::Missing {
                message: error.to_string(),
            }
        }
        _ => RootObservation::Inaccessible {
            message: error.to_string(),
        },
    }
}

fn previous_root_identity(
    root: &Path,
    previous_identities: &[(PathBuf, RootIdentity)],
) -> Option<RootIdentity> {
    previous_identities
        .iter()
        .find_map(|(candidate, identity)| (candidate == root).then_some(*identity))
}

fn mount_is_shallower(
    root: &Path,
    previous_mounts: &[SearchRootMount],
    observed_mounts: &[SearchRootMount],
) -> bool {
    previous_mounts
        .iter()
        .find(|mount| mount.root_path == root)
        .zip(
            observed_mounts
                .iter()
                .find(|mount| mount.root_path == root),
        )
        .is_some_and(|(previous, observed)| {
            observed.mount_point.components().count() < previous.mount_point.components().count()
        })
}

fn mount_changed(
    root: &Path,
    previous_mounts: &[SearchRootMount],
    observed_mounts: &[SearchRootMount],
) -> bool {
    previous_mounts
        .iter()
        .find(|mount| mount.root_path == root)
        .zip(
            observed_mounts
                .iter()
                .find(|mount| mount.root_path == root),
        )
        .is_some_and(|(previous, observed)| !previous.same_mount(observed))
}

pub(super) fn root_availability_transition(
    roots: &[PathBuf],
    previous_mounts: &[SearchRootMount],
    observed_mounts: &[SearchRootMount],
    previous_identities: &[(PathBuf, RootIdentity)],
) -> RootAvailabilityTransition {
    let mut transition = RootAvailabilityTransition::default();
    for root in roots {
        let observation = observe_root(root);
        let previous_identity = previous_root_identity(root, previous_identities);
        let root_mount_is_shallower = mount_is_shallower(root, previous_mounts, observed_mounts);
        let root_mount_changed = mount_changed(root, previous_mounts, observed_mounts);
        match observation {
            RootObservation::Available { identity, empty }
                if root_mount_is_shallower
                    || (!root_mount_changed
                        && previous_identity.is_some_and(|previous| previous != identity)
                        && empty) =>
            {
                transition.unavailable_roots.push(root.clone());
                if let Some(previous_identity) = previous_identity {
                    transition
                        .root_identities
                        .push((root.clone(), previous_identity));
                }
            }
            RootObservation::Available { identity, .. } => {
                if root_mount_changed
                    || previous_identity.is_some_and(|previous| previous != identity)
                {
                    transition.invalidated_roots.push(root.clone());
                }
                transition.root_identities.push((root.clone(), identity));
            }
            RootObservation::Missing { .. }
                if root_mount_is_shallower || root_mount_changed =>
            {
                transition.unavailable_roots.push(root.clone());
                if let Some(previous_identity) = previous_identity {
                    transition
                        .root_identities
                        .push((root.clone(), previous_identity));
                }
            }
            RootObservation::Missing { .. } => {
                transition.unavailable_roots.push(root.clone());
                transition.removed_roots.push(root.clone());
            }
            RootObservation::Inaccessible { .. } => {
                transition.unavailable_roots.push(root.clone());
                if let Some(previous_identity) = previous_identity {
                    transition
                        .root_identities
                        .push((root.clone(), previous_identity));
                }
            }
        }
    }
    transition
}

fn root_is_unavailable(root: &Path) -> bool {
    std::fs::symlink_metadata(root)
        .map(|metadata| !metadata.file_type().is_dir())
        .unwrap_or(true)
}

pub(super) fn retained_root_mounts(
    roots: &[PathBuf],
    previous_mounts: &[SearchRootMount],
    observed_mounts: &[SearchRootMount],
) -> Vec<SearchRootMount> {
    roots
        .iter()
        .filter_map(|root| {
            let observed = observed_mounts
                .iter()
                .find(|mount| &mount.root_path == root)?;
            let Some(previous) = previous_mounts
                .iter()
                .find(|mount| &mount.root_path == root)
            else {
                return Some(observed.clone());
            };
            let root_unavailable = root_is_unavailable(root);
            let observed_is_shallower = observed.mount_point.components().count()
                < previous.mount_point.components().count();
            Some(if root_unavailable || observed_is_shallower {
                previous.clone()
            } else {
                observed.clone()
            })
        })
        .collect()
}

pub(super) fn root_statuses_from_mount_observation_with_identities(
    roots: &[PathBuf],
    expected_mounts: &[SearchRootMount],
    mount_observation: &SearchResult<Vec<SearchRootMount>>,
    expected_identities: &[(PathBuf, RootIdentity)],
) -> Vec<SearchRootStatus> {
    let observed_mounts = match mount_observation {
        Ok(mounts) => mounts,
        Err(error) => {
            let message = format!("storage identity could not be verified: {error}");
            return roots
                .iter()
                .map(|root| SearchRootStatus {
                    path: root.clone(),
                    availability: SearchRootAvailability::Unavailable {
                        message: message.clone(),
                    },
                })
                .collect();
        }
    };
    roots
        .iter()
        .map(|root| {
            let availability = match observe_root(root) {
                RootObservation::Missing { message } | RootObservation::Inaccessible { message } => {
                    SearchRootAvailability::Unavailable { message }
                }
                RootObservation::Available { identity, empty } => {
                    let expected = expected_mounts
                        .iter()
                        .find(|mount| mount.root_path == *root);
                    let observed = observed_mounts
                        .iter()
                        .find(|mount| mount.root_path == *root);
                    match expected.zip(observed) {
                        Some((expected, observed)) if !expected.same_mount(observed) => {
                            SearchRootAvailability::MountChanged {
                                message:
                                    "configured search root now resolves to a different filesystem"
                                        .to_owned(),
                            }
                        }
                        Some(_) if empty && previous_root_identity(root, expected_identities)
                            .is_some_and(|expected| expected != identity) =>
                        {
                            SearchRootAvailability::Unavailable {
                                message: "storage identity has not been confirmed".to_owned(),
                            }
                        }
                        Some(_) => SearchRootAvailability::Available,
                        None => SearchRootAvailability::Unavailable {
                            message: "storage identity has not been confirmed".to_owned(),
                        },
                    }
                }
            };
            SearchRootStatus {
                path: root.clone(),
                availability,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mount_at(root: &Path, device: Option<u64>) -> SearchRootMount {
        SearchRootMount {
            root_path: root.to_path_buf(),
            mount_point: root.to_path_buf(),
            device,
        }
    }

    /// 库里的记录不带设备号：开机后同一挂载点的设备号变了（btrfs 子卷每次开机重新分配），
    /// 不算换盘，位置不被藏起来重查。
    #[test]
    fn a_recorded_mount_accepts_whatever_device_this_boot_assigned() {
        let root = tempfile::tempdir().unwrap();
        let roots = [root.path().to_path_buf()];
        let recorded = [mount_at(root.path(), None)];
        let observed = [mount_at(root.path(), Some(40))];

        let transition = root_availability_transition(&roots, &recorded, &observed, &[]);
        assert!(transition.invalidated_roots.is_empty());
        assert!(transition.unavailable_roots.is_empty());
    }

    /// 同一次运行里同一挂载点换了设备号：中间的卸载没被看到，照样认作换了盘。
    #[test]
    fn a_device_change_seen_within_one_run_is_a_different_filesystem() {
        let root = tempfile::tempdir().unwrap();
        let roots = [root.path().to_path_buf()];

        let identity = match observe_root(root.path()) {
            RootObservation::Available { identity, .. } => identity,
            observation => panic!("unexpected root observation: {observation:?}"),
        };
        let changed = root_availability_transition(
            &roots,
            &[mount_at(root.path(), Some(39))],
            &[mount_at(root.path(), Some(40))],
            &[(root.path().to_path_buf(), identity)],
        );
        assert_eq!(changed.invalidated_roots, roots);

        let unchanged = root_availability_transition(
            &roots,
            &[mount_at(root.path(), Some(40))],
            &[mount_at(root.path(), Some(40))],
            &[(root.path().to_path_buf(), identity)],
        );
        assert!(unchanged.invalidated_roots.is_empty());
    }

    #[test]
    fn an_empty_root_replacement_waits_for_the_previous_identity_to_return() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("root");
        let saved = directory.path().join("saved");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("kept.txt"), "kept").unwrap();
        let identity = match observe_root(&root) {
            RootObservation::Available { identity, empty: false } => identity,
            observation => panic!("unexpected root observation: {observation:?}"),
        };
        let roots = [root.clone()];
        let mounts = [mount_at(&root, Some(1))];

        fs::rename(&root, &saved).unwrap();
        fs::create_dir(&root).unwrap();
        let unavailable = root_availability_transition(
            &roots,
            &mounts,
            &mounts,
            &[(root.clone(), identity)],
        );
        assert_eq!(unavailable.unavailable_roots, roots);
        assert!(unavailable.invalidated_roots.is_empty());
        assert!(unavailable.removed_roots.is_empty());
        assert_eq!(unavailable.root_identities, vec![(root.clone(), identity)]);

        fs::remove_dir(&root).unwrap();
        fs::rename(&saved, &root).unwrap();
        let restored = root_availability_transition(
            &roots,
            &mounts,
            &mounts,
            &[(root.clone(), identity)],
        );
        assert!(restored.unavailable_roots.is_empty());
        assert!(restored.invalidated_roots.is_empty());
        assert!(restored.removed_roots.is_empty());
        assert_eq!(restored.root_identities, vec![(root, identity)]);
    }
}
