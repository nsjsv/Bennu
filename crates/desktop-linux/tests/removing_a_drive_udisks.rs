//! 真 UDisks 上「安全移除」一个有两个分区的 U 盘：只在测试虚拟机里手动跑，默认跳过。
//!
//! 准备（虚拟机里，U 盘是 `/dev/sda`）：
//! ```sh
//! printf 'label: dos\n,64M,c\n,,83\n' | sudo sfdisk -q /dev/sda
//! sudo mkfs.vfat -n PHOTOS /dev/sda1
//! printf 'secret' | sudo cryptsetup luksFormat --batch-mode --pbkdf pbkdf2 /dev/sda2 -
//! printf 'secret' | sudo cryptsetup open /dev/sda2 stick-test -
//! sudo mkfs.ext4 -q -L Backup /dev/mapper/stick-test && sudo cryptsetup close stick-test
//! BENNU_STICK_TEST_DISK=/dev/sda BENNU_STICK_TEST_PASSPHRASE=secret \
//!   ./removing_a_drive_udisks --ignored --nocapture
//! ```

use std::process::Command;

use desktop_linux::{
    eject_or_power_off_storage_device, load_storage_devices, mount_storage_device,
    unlock_storage_device, PassphraseRetention, StorageDevice, StorageDeviceError,
    StorageDeviceMountState,
};

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("set {name}"))
}

/// U 盘上的分区，按分区号排。
async fn partitions(disk: &str) -> Vec<StorageDevice> {
    let mut devices = load_storage_devices().await.devices;
    devices.retain(|device| {
        let path = device.device_path.as_deref();
        path.is_some_and(|path| path.to_string_lossy().starts_with(disk))
    });
    devices.sort_by(|left, right| left.device_path.cmp(&right.device_path));
    devices
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a USB stick with two partitions in the test VM, see the module docs"]
async fn a_stick_with_two_open_partitions_is_removed_whole_or_says_who_uses_it() {
    let disk = env("BENNU_STICK_TEST_DISK");
    let [photos, backup] = partitions(&disk).await.try_into().expect("two partitions");
    mount_storage_device(photos.id.clone())
        .await
        .expect("mount the plain one");
    let backup_folder = unlock_storage_device(
        backup.id,
        env("BENNU_STICK_TEST_PASSPHRASE"),
        PassphraseRetention::Forget,
    )
    .await
    .expect("unlock the encrypted one")
    .mount_path
    .expect("it has a filesystem");

    let mut program = Command::new("sleep")
        .arg("60")
        .current_dir(&backup_folder)
        .spawn()
        .unwrap();
    let busy = eject_or_power_off_storage_device(photos.id.clone()).await;
    program.kill().unwrap();
    program.wait().unwrap();
    assert!(
        matches!(&busy, Err(StorageDeviceError::Busy { programs }) if programs == &["sleep"]),
        "{busy:?}"
    );

    eject_or_power_off_storage_device(photos.id)
        .await
        .expect("nothing uses it any more");
    let left = partitions(&disk).await;
    assert!(
        left.iter()
            .all(|device| !matches!(device.mount_state, StorageDeviceMountState::Mounted(_))),
        "{left:?}"
    );
}
