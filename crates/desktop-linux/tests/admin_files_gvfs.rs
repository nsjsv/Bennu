//! 真 GVfs 的 admin 后端：只在测试虚拟机里手动跑，默认跳过。虚拟机里有一条 polkit 规则放行
//! arch 用户（`/etc/polkit-1/rules.d/49-bennu-test-gvfs-admin.rules`），和一个只有 root 能进的
//! `/srv/locked`（里面 `secret.txt` 内容是 `top`、子文件夹 `sub`）。
//!
//! ```sh
//! DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus ./admin_files_gvfs --ignored --nocapture
//! ```

use std::path::PathBuf;

use desktop_linux::{
    access_copy_file, access_delete, access_entry_info, access_make_directory, access_rename_over,
    access_rename_to, list_admin_directory, read_only_copy_of_admin_file, AccessEntryInfo,
    AdminEntryKind, FileAccess, FileAccessError,
};
use tokio_util::sync::CancellationToken;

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

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs GVfs, a polkit rule and /srv/locked in the test VM, see the module docs"]
async fn files_go_in_and_out_of_a_root_only_folder() {
    let admin = FileAccess::Administrator;
    let locked = PathBuf::from("/srv/locked");
    let own = tempfile::tempdir().unwrap();
    let mine = own.path().join("mine.txt");
    std::fs::write(&mine, "mine").unwrap();

    // 拷进去：新文件归 root。
    let inside = locked.join("bennu-test");
    let _ = access_delete(inside.join("renamed.txt"), admin).await;
    let _ = access_delete(inside.clone(), admin).await;
    access_make_directory(inside.clone(), admin)
        .await
        .expect("mkdir");
    assert!(matches!(
        access_make_directory(inside.clone(), admin).await,
        Err(FileAccessError::Exists(_))
    ));
    access_copy_file(
        (mine.clone(), FileAccess::Own),
        (inside.join("mine.txt"), admin),
        |_| {},
        CancellationToken::new(),
    )
    .await
    .expect("copied in");
    assert!(matches!(
        access_copy_file(
            (mine.clone(), FileAccess::Own),
            (inside.join("mine.txt"), admin),
            |_| {},
            CancellationToken::new(),
        )
        .await,
        Err(FileAccessError::Exists(_))
    ));
    access_rename_to(inside.join("mine.txt"), inside.join("renamed.txt"), admin)
        .await
        .expect("renamed");
    assert!(access_entry_info(inside.join("mine.txt"), admin)
        .await
        .unwrap()
        .is_none());
    // 换掉已有的一步换好；两头看同一个东西，认出来是同一个。
    access_copy_file(
        (mine.clone(), FileAccess::Own),
        (inside.join("newer.txt"), admin),
        |_| {},
        CancellationToken::new(),
    )
    .await
    .expect("copied in again");
    access_rename_over(inside.join("newer.txt"), inside.join("renamed.txt"), admin)
        .await
        .expect("renamed over");
    assert!(access_entry_info(inside.join("newer.txt"), admin)
        .await
        .unwrap()
        .is_none());
    let identity = |info: Option<AccessEntryInfo>| info.unwrap().identity;
    assert_eq!(
        identity(access_entry_info(mine.clone(), admin).await.unwrap()),
        identity(
            access_entry_info(mine.clone(), FileAccess::Own)
                .await
                .unwrap()
        ),
    );
    let listed = list_admin_directory(inside.clone()).await.unwrap();
    assert_eq!(listed[0].owner.as_deref(), Some("root"));

    // 拷出来：归自己。
    let back = own.path().join("back.txt");
    access_copy_file(
        (inside.join("renamed.txt"), admin),
        (back.clone(), FileAccess::Own),
        |_| {},
        CancellationToken::new(),
    )
    .await
    .expect("copied out");
    assert_eq!(std::fs::read_to_string(&back).unwrap(), "mine");

    access_delete(inside.join("renamed.txt"), admin)
        .await
        .unwrap();
    access_delete(inside.clone(), admin).await.unwrap();
    assert!(access_entry_info(inside, admin).await.unwrap().is_none());
}
