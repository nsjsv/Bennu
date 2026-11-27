use std::collections::HashMap;

use udisks2::zbus::names::OwnedInterfaceName;
use udisks2::zbus::zvariant::{ObjectPath, OwnedValue, Value};

use super::*;

fn path_value(path: &str) -> OwnedValue {
    OwnedValue::try_from(Value::from(ObjectPath::try_from(path).unwrap())).unwrap()
}

fn object(interfaces: &[(&str, &[(&str, &str)])]) -> ManagedInterfaces {
    interfaces
        .iter()
        .map(|(name, properties)| {
            (
                OwnedInterfaceName::try_from(*name).unwrap(),
                properties
                    .iter()
                    .map(|(key, path)| ((*key).to_owned(), path_value(path)))
                    .collect::<HashMap<_, _>>(),
            )
        })
        .collect()
}

#[test]
fn a_locked_encrypted_partition_is_one_row_without_cleartext() {
    let locked = object(&[
        (BLOCK_INTERFACE, &[("CryptoBackingDevice", "/")]),
        (ENCRYPTED_INTERFACE, &[("CleartextDevice", "/")]),
    ]);

    assert_eq!(
        udisks_row_kind(&locked),
        UdisksRowKind::Encrypted { cleartext: None }
    );
}

#[test]
fn an_unlocked_partition_is_shown_by_its_encrypted_row_not_by_its_cleartext() {
    let cleartext_path = "/org/freedesktop/UDisks2/block_devices/dm_2d0";
    let encrypted = object(&[
        (BLOCK_INTERFACE, &[("CryptoBackingDevice", "/")]),
        (ENCRYPTED_INTERFACE, &[("CleartextDevice", cleartext_path)]),
    ]);
    let cleartext = object(&[
        (
            BLOCK_INTERFACE,
            &[(
                "CryptoBackingDevice",
                "/org/freedesktop/UDisks2/block_devices/sdb1",
            )],
        ),
        (FILESYSTEM_INTERFACE, &[]),
    ]);

    assert_eq!(
        udisks_row_kind(&encrypted),
        UdisksRowKind::Encrypted {
            cleartext: Some(ObjectPath::try_from(cleartext_path).unwrap().into())
        }
    );
    assert_eq!(udisks_row_kind(&cleartext), UdisksRowKind::Skipped);
    assert!(has_filesystem(&cleartext));
}

#[test]
fn plain_filesystems_are_rows_and_other_blocks_are_not() {
    let filesystem = object(&[
        (BLOCK_INTERFACE, &[("CryptoBackingDevice", "/")]),
        (FILESYSTEM_INTERFACE, &[]),
    ]);
    let whole_disk = object(&[(BLOCK_INTERFACE, &[("CryptoBackingDevice", "/")])]);

    assert_eq!(udisks_row_kind(&filesystem), UdisksRowKind::Filesystem);
    assert_eq!(udisks_row_kind(&whole_disk), UdisksRowKind::Skipped);
}
