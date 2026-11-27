//! 真 GVfs 的 admin 后端：只在测试虚拟机里手动跑，默认跳过。虚拟机里有一条 polkit 规则放行
//! arch 用户（`/etc/polkit-1/rules.d/49-bennu-test-gvfs-admin.rules`），和一个只有 root 能进的
//! `/srv/locked`（里面 `secret.txt` 内容是 `top`、子文件夹 `sub`）。
//!
//! ```sh
//! DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus ./admin_files_gvfs --ignored --nocapture
//! ```

use std::path::PathBuf;

use desktop_linux::{list_admin_directory, read_only_copy_of_admin_file, AdminEntryKind};

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs GVfs, a polkit rule and /srv/locked in the test VM, see the module docs"]
async fn a_root_only_folder_is_listed_and_a_file_copied_out() {
    let locked = PathBuf::from("/srv/locked");
    assert!(
        std::fs::read_dir(&locked).is_err(),
        "the folder is root-only"
    );

    let entries = list_admin_directory(locked.clone()).await.expect("listed");
    println!("{entries:?}");
    let secret = entries
        .iter()
        .find(|entry| entry.name == "secret.txt")
        .expect("secret.txt");
    assert_eq!(secret.kind, AdminEntryKind::File);
    assert_eq!(secret.owner.as_deref(), Some("root"));
    assert!(entries
        .iter()
        .any(|entry| entry.name == "sub" && entry.kind == AdminEntryKind::Directory));

    let copy = read_only_copy_of_admin_file(locked.join("secret.txt"))
        .await
        .expect("copied out");
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), "top\n");
    assert!(std::fs::metadata(&copy).unwrap().permissions().readonly());
    // 再拷一次换掉上一份（上一份是只读的）。
    let again = read_only_copy_of_admin_file(locked.join("secret.txt"))
        .await
        .expect("copied again");
    assert_eq!(again, copy);
}
