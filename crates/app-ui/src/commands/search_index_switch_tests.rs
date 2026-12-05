use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use file_search::{search_index_database_in, search_index_files, SearchRuntimeIdentity};
use tempfile::tempdir;

use super::turn_off_search_index_with;
use crate::commands::search_service_systemd::SearchUnitController;

fn unit_snapshot(active_state: &str, sub_state: &str, main_pid: u32) -> String {
    format!(
        "ActiveState={active_state}\nSubState={sub_state}\nMainPID={main_pid}\nControlGroup=\nMemoryHigh=512000000\nMemoryMax=640000000\nMemorySwapMax=0\nSlice=background.slice\nCPUQuotaPerSecUSec=infinity\nResult=success\nExecMainStatus=0\nNRestarts=0\nFragmentPath=/usr/lib/systemd/user/bennu-search.service\nDropInPaths=\nExecStart={{ path=/usr/lib/bennu/bennu-searchd ; argv[]=/usr/lib/bennu/bennu-searchd ; }}\n"
    )
}

/// 记下每次调用的参数；`stop` 按 `stop_exit` 退出，`show` 打出 `snapshot`。
fn fake_systemctl(
    directory: &Path,
    stop_exit: u8,
    snapshot: &str,
) -> (SearchUnitController, PathBuf) {
    let log = directory.join("systemctl.log");
    let snapshot_file = directory.join("snapshot");
    fs::write(&snapshot_file, snapshot).unwrap();
    let script = directory.join("systemctl");
    fs::write(
        &script,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >>'{log}'\ncase \"$*\" in\n  *' stop '*) exit {stop_exit} ;;\n  *' show '*) cat '{snapshot}' ;;\nesac\n",
            log = log.display(),
            snapshot = snapshot_file.display(),
        ),
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let controller = SearchUnitController {
        runtime_identity: SearchRuntimeIdentity::Release,
        systemctl_executable: script,
        cgroup_root: directory.join("cgroup"),
    };
    (controller, log)
}

fn index_in(directory: &Path) -> PathBuf {
    let database_path = search_index_database_in(&directory.join("data"));
    fs::create_dir_all(database_path.parent().unwrap()).unwrap();
    for path in search_index_files(&database_path) {
        fs::write(path, b"index").unwrap();
    }
    database_path
}

fn index_exists(database_path: &Path) -> bool {
    search_index_files(database_path)
        .iter()
        .any(|path| path.exists())
}

#[tokio::test]
async fn turning_off_stops_the_unit_then_removes_the_index() {
    let directory = tempdir().unwrap();
    let (controller, log) =
        fake_systemctl(directory.path(), 0, &unit_snapshot("inactive", "dead", 0));
    let database_path = index_in(directory.path());

    turn_off_search_index_with(&controller, database_path.clone())
        .await
        .unwrap();

    assert!(!index_exists(&database_path));
    let calls = fs::read_to_string(log).unwrap();
    let calls = calls.lines().collect::<Vec<_>>();
    assert_eq!(calls[0], "--user --no-pager stop bennu-search.service");
    assert!(calls[1].ends_with(" show bennu-search.service"));
}

#[tokio::test]
async fn turning_off_removes_the_index_when_the_unit_had_nothing_to_stop() {
    let directory = tempdir().unwrap();
    let (controller, _) =
        fake_systemctl(directory.path(), 5, &unit_snapshot("inactive", "dead", 0));
    let database_path = index_in(directory.path());

    turn_off_search_index_with(&controller, database_path.clone())
        .await
        .unwrap();

    assert!(!index_exists(&database_path));
}

#[tokio::test]
async fn turning_off_keeps_the_index_while_the_unit_still_has_a_process() {
    let directory = tempdir().unwrap();
    for stop_exit in [0, 1] {
        let (controller, _) = fake_systemctl(
            directory.path(),
            stop_exit,
            &unit_snapshot("active", "running", 42),
        );
        let database_path = index_in(directory.path());

        let error = turn_off_search_index_with(&controller, database_path.clone())
            .await
            .unwrap_err();

        assert!(error.contains("search index was kept"), "{error}");
        assert!(search_index_files(&database_path)
            .iter()
            .all(|path| path.exists()));
    }
}
