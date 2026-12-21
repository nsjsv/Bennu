use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Observed UDisks facts a visibility decision is made from. Kept free of
/// udisks/zbus types so the rules below stay unit-testable in isolation.
pub(super) struct UdisksVisibilityFacts {
    pub(super) hint_ignore: bool,
    pub(super) mount_points: Vec<PathBuf>,
    pub(super) fstab_entries: Vec<UdisksFstabEntry>,
    /// 加密分区在 `/etc/crypttab` 里写了 `x-gvfs-show` / `x-gvfs-hide`。
    pub(super) crypttab_visibility: Option<bool>,
    pub(super) loop_setup_by_uid: Option<u32>,
    /// 可移动介质（U 盘、移动硬盘等）：检测到就进侧栏，不受挂载位置限制。
    pub(super) is_removable: bool,
}

/// One `/etc/fstab` row tracked by UDisks (`Block.Configuration`), with the
/// `x-gvfs-show` / `x-gvfs-hide` options collapsed to a tri-state override.
pub(super) struct UdisksFstabEntry {
    pub(super) dir: PathBuf,
    pub(super) visibility_override: Option<bool>,
}

/// Identity of the desktop user running this session; mirrors what GVfs
/// resolves from `g_get_home_dir()` / `g_get_user_name()` / `getuid()`.
pub(super) struct DesktopUserContext {
    pub(super) home_dir: PathBuf,
    pub(super) user_name: String,
    pub(super) uid: Option<u32>,
}

impl DesktopUserContext {
    pub(super) fn from_process_environment() -> Self {
        Self {
            home_dir: std::env::var_os("HOME").unwrap_or_default().into(),
            user_name: std::env::var("USER").unwrap_or_default(),
            uid: current_uid(),
        }
    }
}

#[cfg(unix)]
fn current_uid() -> Option<u32> {
    fs::metadata("/proc/self").ok().map(|stat| stat.uid())
}

#[cfg(not(unix))]
fn current_uid() -> Option<u32> {
    None
}

/// 侧栏磁盘的可见性：本机检测到的数据磁盘和可移动介质（U 盘、移动硬盘）
/// 默认都列出来，不再照搬 GVfs 只允许 `$HOME` / `/media` 的白名单，所以挂载在
/// `/mnt/...`、`/srv/...` 的数据盘也会自动出现在侧栏。
/// 仍会隐藏系统自身占用的挂载点、伪文件系统、点目录和 snap 的 loop 挂载；
/// fstab / crypttab 的 `x-gvfs-show` / `x-gvfs-hide` 仍可显式覆盖。
pub(super) fn udisks_device_is_visible(
    facts: &UdisksVisibilityFacts,
    user: &DesktopUserContext,
) -> bool {
    if facts.hint_ignore {
        return false;
    }
    // Loop devices set up by another non-root user stay private to that user.
    if let Some(setup_uid) = facts.loop_setup_by_uid {
        if user
            .uid
            .is_some_and(|uid| setup_uid != 0 && setup_uid != uid)
        {
            return false;
        }
    }
    // 根文件系统常有 /nix/store 之类的 bind mount；只要有一处挂在 /，整块系统盘都不进侧栏。
    if facts.mount_points.iter().any(|path| path == Path::new("/")) {
        return false;
    }
    if facts.mount_points.is_empty() {
        if let Some(visible) = facts.crypttab_visibility {
            return visible;
        }
        // No fstab reference means an unmounted data volume, which stays
        // listed so it can be mounted from the sidebar.
        facts
            .fstab_entries
            .iter()
            .all(|entry| fstab_entry_is_visible(entry, facts, user))
    } else {
        // An fstab row's options only speak for the place it mounts the
        // volume at; a manual mount elsewhere is judged by its path alone.
        facts.mount_points.iter().any(|path| {
            match facts.fstab_entries.iter().find(|entry| entry.dir == *path) {
                Some(entry) => fstab_entry_is_visible(entry, facts, user),
                None => mount_point_is_visible(
                    path,
                    facts.is_removable,
                    facts.loop_setup_by_uid.is_some(),
                    user,
                ),
            }
        })
    }
}

fn fstab_entry_is_visible(
    entry: &UdisksFstabEntry,
    facts: &UdisksVisibilityFacts,
    user: &DesktopUserContext,
) -> bool {
    match entry.visibility_override {
        Some(visible) => visible,
        None => mount_point_is_visible(
            &entry.dir,
            facts.is_removable,
            facts.loop_setup_by_uid.is_some(),
            user,
        ),
    }
}

fn mount_point_is_visible(
    path: &Path,
    is_removable: bool,
    is_loop_device: bool,
    user: &DesktopUserContext,
) -> bool {
    // 可移动介质只要检测到就显示，即使被手动挂到了系统目录下。
    if is_removable {
        return true;
    }
    // Loop devices (snap images, mounted ISO files) keep the narrower user
    // location allowlist so snap revisions do not flood the sidebar.
    if is_loop_device {
        return mount_point_is_in_user_location(path, user);
    }
    mount_point_is_user_visible(path, user)
}

/// 普通数据磁盘：除系统自身占用的挂载点、伪文件系统、点目录和 snap 目录外
/// 都显示。这样 `/mnt/<disk>`、`/srv/<disk>` 一类数据盘会自动进侧栏。
pub(super) fn mount_point_is_user_visible(path: &Path, user: &DesktopUserContext) -> bool {
    let bytes = path.as_os_str().as_bytes();
    if mount_path_is_system_internal(bytes) {
        return false;
    }
    if bytes.windows(2).any(|window| window == b"/.") {
        return false;
    }
    if bytes.starts_with(b"/snap/") || bytes == b"/snap" {
        return false;
    }
    let home = user.home_dir.as_os_str().as_bytes();
    if !home.is_empty() && bytes == home {
        return false;
    }
    true
}

/// Loop 设备仍按用户位置白名单判断：`$HOME` 下、`/media/<direct child>`、
/// `/run/media/$USER/...` 可见，其它（如 `/snap/...`）隐藏。
fn mount_point_is_in_user_location(path: &Path, user: &DesktopUserContext) -> bool {
    let path = path.as_os_str().as_bytes();
    if mount_path_is_system_internal(path) {
        return false;
    }
    // Mounts inside a dot directory were hidden on purpose.
    if path.windows(2).any(|window| window == b"/.") {
        return false;
    }
    let home = user.home_dir.as_os_str().as_bytes();
    if !home.is_empty() && path.starts_with(home) && path.get(home.len()) == Some(&b'/') {
        return true;
    }
    // GVfs removes only the "/run" component (keeping the separator) so
    // /run/media/$USER/... shares the /media rule; a bare second path
    // segment (/media/usb0) is also accepted.
    let without_run = path.strip_prefix(b"/run").unwrap_or(path);
    let after_media = without_run.strip_prefix(b"/media/");
    if let Some(rest) = after_media {
        let user_name = user.user_name.as_bytes();
        if !rest.contains(&b'/') {
            return true;
        }
        if !user_name.is_empty()
            && rest.starts_with(user_name)
            && rest.get(user_name.len()) == Some(&b'/')
        {
            return true;
        }
    }
    false
}

/// GLib `g_unix_is_mount_path_system_internal()`: exact FHS matches plus
/// pseudo-filesystem parents and the legacy GVfs FUSE suffix.
fn mount_path_is_system_internal(path: &[u8]) -> bool {
    if SYSTEM_MOUNT_PATHS.binary_search(&path).is_ok() {
        return true;
    }
    for prefix in [b"/dev/" as &[u8], b"/proc/", b"/sys/", b"/nix/"] {
        if path.starts_with(prefix) {
            return true;
        }
    }
    if path.ends_with(b"/.gvfs") {
        return true;
    }
    false
}

/// GLib `system_mount_paths` (gio/gunixmounts-private.h) with `/run` for
/// GLIB_RUNSTATEDIR; kept sorted for `binary_search`.
const SYSTEM_MOUNT_PATHS: &[&[u8]] = &[
    b"/",
    b"/bin",
    b"/boot",
    b"/compat/linux/proc",
    b"/compat/linux/sys",
    b"/dev",
    b"/etc",
    b"/home",
    b"/lib",
    b"/lib64",
    b"/libexec",
    b"/live/cow",
    b"/live/image",
    b"/media",
    b"/mnt",
    b"/net",
    b"/opt",
    b"/proc",
    b"/rescue",
    b"/root",
    b"/run",
    b"/sbin",
    b"/srv",
    b"/sys",
    b"/tmp",
    b"/usr",
    b"/usr/X11R6",
    b"/usr/local",
    b"/usr/obj",
    b"/usr/ports",
    b"/usr/src",
    b"/usr/xobj",
    b"/var",
    b"/var/crash",
    b"/var/local",
    b"/var/log",
    b"/var/log/audit",
    b"/var/mail",
    b"/var/run",
    b"/var/tmp",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn user() -> DesktopUserContext {
        DesktopUserContext {
            home_dir: PathBuf::from("/home/yuanming"),
            user_name: "yuanming".to_owned(),
            uid: Some(1000),
        }
    }

    fn mounted_facts(paths: &[&str], loop_setup_by_uid: Option<u32>) -> UdisksVisibilityFacts {
        UdisksVisibilityFacts {
            hint_ignore: false,
            mount_points: paths.iter().map(PathBuf::from).collect(),
            fstab_entries: Vec::new(),
            crypttab_visibility: None,
            loop_setup_by_uid,
            is_removable: false,
        }
    }

    fn unmounted_facts(fstab_entries: Vec<UdisksFstabEntry>) -> UdisksVisibilityFacts {
        UdisksVisibilityFacts {
            hint_ignore: false,
            mount_points: Vec::new(),
            fstab_entries,
            crypttab_visibility: None,
            loop_setup_by_uid: None,
            is_removable: false,
        }
    }

    fn removable_mounted(path: &str) -> UdisksVisibilityFacts {
        UdisksVisibilityFacts {
            is_removable: true,
            ..mounted_facts(&[path], None)
        }
    }

    fn fstab_entry(dir: &str, visibility_override: Option<bool>) -> UdisksFstabEntry {
        UdisksFstabEntry {
            dir: PathBuf::from(dir),
            visibility_override,
        }
    }

    #[test]
    fn system_mount_paths_stay_sorted_for_binary_search() {
        assert!(SYSTEM_MOUNT_PATHS.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn snap_loop_mount_is_hidden_by_system_path_rule() {
        let facts = mounted_facts(&["/snap/firefox/4921"], Some(0));

        assert!(!udisks_device_is_visible(&facts, &user()));
    }

    #[test]
    fn user_loop_image_under_home_stays_visible() {
        let facts = mounted_facts(&["/home/yuanming/images/backup.img"], Some(1000));

        assert!(udisks_device_is_visible(&facts, &user()));
    }

    #[test]
    fn loop_of_another_user_is_hidden_but_root_setup_is_not() {
        let by_other_user = mounted_facts(&["/media/shared-disk"], Some(1001));
        let by_root = mounted_facts(&["/media/shared-disk"], Some(0));

        assert!(!udisks_device_is_visible(&by_other_user, &user()));
        assert!(udisks_device_is_visible(&by_root, &user()));
    }

    #[test]
    fn system_mount_locations_are_hidden() {
        for path in ["/", "/boot", "/home", "/var/log", "/var"] {
            let facts = mounted_facts(&[path], None);
            assert!(
                !udisks_device_is_visible(&facts, &user()),
                "{path} must stay hidden"
            );
        }
    }

    #[test]
    fn root_filesystem_with_bind_mounts_stays_hidden() {
        let facts = mounted_facts(&["/", "/nix/store"], None);

        assert!(!udisks_device_is_visible(&facts, &user()));

        let bind_only = mounted_facts(&["/nix/store"], None);
        assert!(!udisks_device_is_visible(&bind_only, &user()));
    }

    #[test]
    fn data_disks_mounted_outside_home_stay_visible() {
        for path in ["/mnt/data", "/mnt/_disk1", "/srv/backup", "/opt/data"] {
            let facts = mounted_facts(&[path], None);
            assert!(
                udisks_device_is_visible(&facts, &user()),
                "{path} must be listed"
            );
        }
    }

    #[test]
    fn removable_drives_stay_visible_wherever_they_are_mounted() {
        for path in [
            "/run/media/yuanming/USB",
            "/media/yuanming/USB",
            "/mnt/usb",
            "/mnt",
        ] {
            let facts = removable_mounted(path);
            assert!(
                udisks_device_is_visible(&facts, &user()),
                "removable drive at {path} must be listed"
            );
        }
    }

    #[test]
    fn removable_drive_honors_explicit_hide_override() {
        let facts = UdisksVisibilityFacts {
            is_removable: true,
            fstab_entries: vec![fstab_entry("/mnt/usb", Some(false))],
            ..mounted_facts(&["/mnt/usb"], None)
        };

        assert!(!udisks_device_is_visible(&facts, &user()));
    }

    #[test]
    fn pseudo_filesystem_parents_are_hidden() {
        for path in ["/dev/shm/data", "/proc/1/root", "/sys/kernel/debug"] {
            let facts = mounted_facts(&[path], None);
            assert!(
                !udisks_device_is_visible(&facts, &user()),
                "{path} must stay hidden"
            );
        }
    }

    #[test]
    fn media_locations_are_visible() {
        let visible = [
            "/media/usb0",
            "/media/yuanming/disk",
            "/run/media/yuanming/disk",
            "/media/otheruser/disk",
        ];
        for path in visible {
            let facts = mounted_facts(&[path], None);
            assert!(udisks_device_is_visible(&facts, &user()), "{path}");
        }
    }

    #[test]
    fn dot_directory_mounts_are_hidden_even_under_home() {
        for path in [
            "/media/yuanming/.hidden-mount",
            "/home/yuanming/.cache/mount",
        ] {
            let facts = mounted_facts(&[path], None);
            assert!(
                !udisks_device_is_visible(&facts, &user()),
                "{path} must stay hidden"
            );
        }
    }

    #[test]
    fn mount_exactly_at_home_requires_trailing_separator_upstream() {
        let facts = mounted_facts(&["/home/yuanming"], None);

        assert!(!udisks_device_is_visible(&facts, &user()));
    }

    #[test]
    fn ignore_hint_hides_even_user_visible_locations() {
        let facts = UdisksVisibilityFacts {
            hint_ignore: true,
            ..mounted_facts(&["/media/usb0"], None)
        };

        assert!(!udisks_device_is_visible(&facts, &user()));
    }

    #[test]
    fn crypttab_show_and_hide_decide_a_locked_volume() {
        let hidden = UdisksVisibilityFacts {
            crypttab_visibility: Some(false),
            ..unmounted_facts(Vec::new())
        };
        let shown = UdisksVisibilityFacts {
            crypttab_visibility: Some(true),
            ..unmounted_facts(vec![UdisksFstabEntry {
                dir: PathBuf::from("/srv/data"),
                visibility_override: None,
            }])
        };

        assert!(!udisks_device_is_visible(&hidden, &user()));
        assert!(udisks_device_is_visible(&shown, &user()));
    }

    #[test]
    fn crypttab_options_do_not_override_where_the_volume_is_mounted() {
        let hidden = UdisksVisibilityFacts {
            crypttab_visibility: Some(true),
            fstab_entries: vec![fstab_entry("/srv/data", Some(false))],
            ..mounted_facts(&["/srv/data"], None)
        };
        let shown = UdisksVisibilityFacts {
            crypttab_visibility: Some(false),
            ..mounted_facts(&["/srv/data"], None)
        };

        assert!(!udisks_device_is_visible(&hidden, &user()));
        assert!(udisks_device_is_visible(&shown, &user()));
    }

    #[test]
    fn unmounted_volume_without_fstab_stays_listed() {
        let facts = unmounted_facts(Vec::new());

        assert!(udisks_device_is_visible(&facts, &user()));
    }

    #[test]
    fn unmounted_volume_with_system_fstab_entry_is_hidden() {
        let hidden = unmounted_facts(vec![fstab_entry("/boot", None)]);
        let shown_in_mnt = unmounted_facts(vec![fstab_entry("/mnt/backup-disk", None)]);
        let shown = unmounted_facts(vec![fstab_entry("/media/backup-disk", None)]);
        let forced_show = unmounted_facts(vec![fstab_entry("/var/backups", Some(true))]);
        let forced_hide = unmounted_facts(vec![fstab_entry("/media/usb0", Some(false))]);

        assert!(!udisks_device_is_visible(&hidden, &user()));
        assert!(udisks_device_is_visible(&shown_in_mnt, &user()));
        assert!(udisks_device_is_visible(&shown, &user()));
        assert!(udisks_device_is_visible(&forced_show, &user()));
        assert!(!udisks_device_is_visible(&forced_hide, &user()));
    }

    #[test]
    fn fstab_options_judge_a_place_the_same_mounted_or_not() {
        for (dir, visibility_override, expected) in [
            ("/mnt/06E4A61CE4A60DCD", Some(true), true),
            ("/mnt/06E4A61CE4A60DCD", None, true),
            ("/media/usb0", Some(false), false),
            ("/media/usb0", None, true),
        ] {
            let listed = unmounted_facts(vec![fstab_entry(dir, visibility_override)]);
            let mounted = UdisksVisibilityFacts {
                fstab_entries: vec![fstab_entry(dir, visibility_override)],
                ..mounted_facts(&[dir], None)
            };

            assert_eq!(
                udisks_device_is_visible(&listed, &user()),
                expected,
                "listed at {dir} with {visibility_override:?}"
            );
            assert_eq!(
                udisks_device_is_visible(&mounted, &user()),
                expected,
                "mounted at {dir} with {visibility_override:?}"
            );
        }
    }

    #[test]
    fn fstab_options_do_not_follow_a_volume_mounted_elsewhere() {
        let shown_in_fstab = UdisksVisibilityFacts {
            fstab_entries: vec![fstab_entry("/mnt/data", Some(false))],
            ..mounted_facts(&["/srv/data"], None)
        };
        let hidden_in_fstab = UdisksVisibilityFacts {
            fstab_entries: vec![fstab_entry("/mnt/data", Some(false))],
            ..mounted_facts(&["/run/media/yuanming/data"], None)
        };

        assert!(udisks_device_is_visible(&shown_in_fstab, &user()));
        assert!(udisks_device_is_visible(&hidden_in_fstab, &user()));

        let hidden_at_its_fstab_place = UdisksVisibilityFacts {
            fstab_entries: vec![fstab_entry("/mnt/data", Some(false))],
            ..mounted_facts(&["/mnt/data"], None)
        };
        assert!(!udisks_device_is_visible(
            &hidden_at_its_fstab_place,
            &user()
        ));
    }

    #[test]
    fn any_visible_mount_point_surfaces_the_device() {
        let facts = mounted_facts(&["/var/lib/data", "/media/usb0"], None);

        assert!(udisks_device_is_visible(&facts, &user()));
    }
}
