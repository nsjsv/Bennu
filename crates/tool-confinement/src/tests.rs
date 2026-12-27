use super::*;

#[test]
fn access_becomes_launcher_flags_before_the_tool() {
    let access = ToolAccess::reading("/videos/a.mp4")
        .and_reading("/videos/a.srt")
        .and_writing("/tmp/out")
        .and_listing("/videos")
        .with_gpu();
    let command = std_command("/bin/sh", &access);
    assert_eq!(
        command.get_args().collect::<Vec<_>>(),
        [
            "--read",
            "/videos/a.mp4",
            "--read",
            "/videos/a.srt",
            "--write",
            "/tmp/out",
            "--list",
            "/videos",
            "--gpu",
            "--",
            "/bin/sh",
        ]
        .map(OsStr::new)
    );
}

#[test]
fn a_missing_tool_still_fails_to_start_as_not_found() {
    let directory = tempfile::tempdir().unwrap();
    let tool = directory.path().join("missing");
    let mut command = std_command(&tool, &ToolAccess::system_only());
    std::os::unix::fs::symlink("/bin/true", &tool).unwrap();
    let error = command.spawn().unwrap_err();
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
