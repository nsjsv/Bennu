//! 真 UDisks 上的加密分区：只在测试虚拟机里手动跑，默认跳过。
//!
//! 准备（虚拟机里）：
//! ```sh
//! truncate -s 64M ~/luks.img
//! printf 'secret' | cryptsetup luksFormat --batch-mode --pbkdf pbkdf2 ~/luks.img -
//! printf 'secret' | sudo cryptsetup open ~/luks.img luks-test -
//! sudo mkfs.ext4 -q -L Backup /dev/mapper/luks-test && sudo cryptsetup close luks-test
//! udisksctl loop-setup -f ~/luks.img   # 记下 /dev/loopN
//! BENNU_LUKS_TEST_OBJECT=/org/freedesktop/UDisks2/block_devices/loopN \
//!   BENNU_LUKS_TEST_PASSPHRASE=secret ./encrypted_volume_udisks --ignored --nocapture
//! ```

use desktop_linux::{
    load_storage_devices, unlock_storage_device, unlock_storage_device_with_saved_passphrase,
    unmount_storage_device, PassphraseRetention, SavedPassphraseUnlock, StorageDeviceError,
    StorageDeviceId, StorageDeviceMountState,
};

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("set {name}"))
}

async fn listed_state(id: &StorageDeviceId) -> Vec<StorageDeviceMountState> {
    load_storage_devices()
        .await
        .devices
        .into_iter()
        .filter(|device| &device.id == id)
        .map(|device| device.mount_state)
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a LUKS loop device in the test VM, see the module docs"]
async fn a_real_encrypted_volume_unlocks_mounts_and_locks_again_as_one_row() {
    let id = StorageDeviceId::new(env("BENNU_LUKS_TEST_OBJECT"));
    let passphrase = env("BENNU_LUKS_TEST_PASSPHRASE");

    assert_eq!(listed_state(&id).await, [StorageDeviceMountState::Locked]);

    let wrong = unlock_storage_device(id.clone(), "wrong".to_owned(), PassphraseRetention::Forget)
        .await
        .expect_err("a wrong passphrase must fail");
    println!("wrong passphrase: {wrong}");
    assert!(matches!(wrong, StorageDeviceError::Unlock(_)), "{wrong:?}");
    assert_eq!(listed_state(&id).await, [StorageDeviceMountState::Locked]);

    let unlocked =
        unlock_storage_device(id.clone(), passphrase.clone(), PassphraseRetention::Forget)
            .await
            .expect("unlock");
    let mount_path = unlocked.mount_path.expect("ext4 inside is mounted");
    println!("mounted at {}", mount_path.display());
    assert_eq!(
        listed_state(&id).await,
        [StorageDeviceMountState::Mounted(vec![mount_path.clone()])],
        "one row, showing the filesystem inside"
    );
    assert!(
        !load_storage_devices().await.devices.iter().any(
            |device| device.id != id && device.mount_state.mount_points().contains(&mount_path)
        ),
        "the cleartext device has no row of its own"
    );

    unmount_storage_device(id.clone()).await.expect("unmount");
    assert_eq!(
        listed_state(&id).await,
        [StorageDeviceMountState::Locked],
        "unmounting locks the volume again"
    );

    // 记住密码：有钥匙串时下次直接用存的解开；没有钥匙串时解锁照样成功，只报没存上。
    let remembered = unlock_storage_device(id.clone(), passphrase, PassphraseRetention::Remember)
        .await
        .expect("unlock and remember");
    unmount_storage_device(id.clone()).await.expect("unmount");
    let saved = unlock_storage_device_with_saved_passphrase(id.clone())
        .await
        .expect("no keyring is no reason to give up: the password can still be typed");
    match remembered.retention_failure {
        Some(reason) => {
            println!("no keyring here, password not saved: {reason}");
            assert!(
                matches!(
                    saved,
                    SavedPassphraseUnlock::NotSaved | SavedPassphraseUnlock::KeyringUnavailable(_)
                ),
                "{saved:?}"
            );
        }
        None => {
            assert!(
                matches!(saved, SavedPassphraseUnlock::Unlocked(Some(_))),
                "{saved:?}"
            );
            unmount_storage_device(id.clone()).await.expect("unmount");
        }
    }
    assert_eq!(listed_state(&id).await, [StorageDeviceMountState::Locked]);
}
