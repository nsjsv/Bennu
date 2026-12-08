use super::*;

#[test]
fn only_programs_with_just_single_file_codes_start_once_per_file() {
    for exec in ["feh %f", "viewer --open %u", "editor %f %c"] {
        assert!(one_file_per_process(exec), "{exec}");
    }
    for exec in [
        "eog %U",
        "mpv -- %F",
        "vlc %f %F",
        "launcher",
        "printf 100%%f",
    ] {
        assert!(!one_file_per_process(exec), "{exec}");
    }
}

#[test]
fn a_command_takes_files_only_through_real_field_codes() {
    assert!(takes_files("mpv %f"));
    assert!(takes_files("gimp %U"));
    assert!(!takes_files("printf 100%%f"));
    assert!(!takes_files("htop"));
}
