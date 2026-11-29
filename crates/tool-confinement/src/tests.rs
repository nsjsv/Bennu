use super::*;

#[test]
fn access_becomes_launcher_flags_before_the_tool() {
    let access = ToolAccess::reading("/videos/a.mp4")
        .and_reading("/videos/a.srt")
        .and_writing("/tmp/out")
        .with_gpu();
    let arguments = access.launcher_arguments(Path::new("/usr/bin/ffmpeg"));
    assert_eq!(
        arguments,
        [
            "--read",
            "/videos/a.mp4",
            "--read",
            "/videos/a.srt",
            "--write",
            "/tmp/out",
            "--gpu",
            "--",
            "/usr/bin/ffmpeg",
        ]
        .map(OsString::from)
    );
}

/// 工具没装：命令就是工具本身的名字，`spawn` 以 `NotFound` 失败，界面照旧提示安装。
#[test]
fn a_missing_tool_still_fails_to_start_as_not_found() {
    let error = std_command(
        "bennu-tool-that-is-not-installed",
        &ToolAccess::system_only(),
    )
    .spawn()
    .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
}

#[test]
fn tools_are_found_on_the_path_and_given_paths_are_kept() {
    let directory = tempfile::tempdir().unwrap();
    let tool = directory.path().join("fake-tool");
    std::fs::write(&tool, "#!/bin/sh\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();

    assert_eq!(located_tool(tool.as_os_str()), Some(tool.clone()));
    assert_eq!(
        located_tool(OsStr::new("sh")).map(|found| found.is_absolute()),
        Some(true)
    );
    assert_eq!(
        located_tool(OsStr::new("bennu-tool-that-is-not-installed")),
        None
    );
    assert_eq!(
        located_tool(directory.path().join("missing-tool").as_os_str()),
        None
    );
}
