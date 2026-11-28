use std::io;

use tempfile::tempdir;
use tokio::fs;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::ops::copy::FileOperationControls;

#[tokio::test]
async fn verification_rejects_a_target_of_another_length() {
    let directory = tempdir().unwrap();
    let source_path = directory.path().join("source.bin");
    let target = directory.path().join("target.bin");

    fs::write(&source_path, b"source data").await.unwrap();
    fs::write(&target, b"cut").await.unwrap();

    let source_metadata = fs::metadata(&source_path).await.unwrap();
    let mut controls = FileOperationControls::running(CancellationToken::new());
    let error = verify_copied_file(&source_path, &target, &source_metadata, &mut controls)
        .await
        .unwrap_err();

    match error {
        FileError::Copy { from, to, source } => {
            assert_eq!(from, source_path);
            assert_eq!(to, target);
            assert_eq!(source.kind(), io::ErrorKind::InvalidData);
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[tokio::test]
async fn basic_verification_does_not_treat_permission_metadata_as_content() {
    let directory = tempdir().unwrap();
    let source_path = directory.path().join("source.txt");
    let target = directory.path().join("target.txt");

    fs::write(&source_path, b"same").await.unwrap();
    fs::write(&target, b"same").await.unwrap();
    let mut source_permissions = fs::metadata(&source_path).await.unwrap().permissions();
    source_permissions.set_readonly(true);
    fs::set_permissions(&source_path, source_permissions)
        .await
        .unwrap();

    let source_metadata = fs::metadata(&source_path).await.unwrap();
    let mut controls = FileOperationControls::running(CancellationToken::new());

    verify_copied_file(&source_path, &target, &source_metadata, &mut controls)
        .await
        .unwrap();
}
