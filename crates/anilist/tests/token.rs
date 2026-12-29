//! FileStore persistence: round-trip, overwrite, corruption handling and
//! the 0600/unique-temp-file guarantees (security audit F-2).

use std::path::PathBuf;

use anilist::model::ids::UserId;
use anilist::token::{FileStore, SecretToken, TokenError, TokenRecord, TokenStore};

fn record(token: &str) -> TokenRecord {
    TokenRecord {
        access_token: SecretToken::new(token.to_string()),
        expires_at: 4_000_000_000,
        account_name: Some("tester".to_string()),
        saved_at: 1_700_000_000,
    }
}

fn store(dir: &std::path::Path) -> FileStore {
    FileStore::new(dir.join("token.bin"))
}

#[tokio::test]
async fn save_and_load_round_trip() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = store(dir.path());
    let user = UserId(1);

    store
        .save(user, &record("tok-a"))
        .await
        .expect("first save");

    let loaded = store.load(user).await.expect("load").expect("token saved");
    assert_eq!(loaded.access_token.expose(), "tok-a");
    assert_eq!(loaded.expires_at, 4_000_000_000);
    assert_eq!(loaded.account_name.as_deref(), Some("tester"));
    assert_eq!(loaded.saved_at, 1_700_000_000);

    // Other users are unaffected; deleting removes only the target user.
    store
        .save(UserId(2), &record("tok-b"))
        .await
        .expect("second user save");
    store.delete(user).await.expect("delete");
    assert!(store.load(user).await.expect("load after delete").is_none());
    let other = store
        .load(UserId(2))
        .await
        .expect("load other")
        .expect("other user kept");
    assert_eq!(other.access_token.expose(), "tok-b");
}

/// A second save overwrites the first record.
#[tokio::test]
async fn overwrite_replaces_previous_token() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = store(dir.path());
    let user = UserId(7);

    store.save(user, &record("old")).await.expect("first save");
    store.save(user, &record("new")).await.expect("second save");

    let loaded = store.load(user).await.expect("load").expect("token saved");
    assert_eq!(loaded.access_token.expose(), "new");
}

/// A corrupt store file yields an error, never a panic or a stale token.
#[tokio::test]
async fn corrupt_file_is_an_error_not_a_panic() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("token.bin");
    std::fs::write(&path, b"{ not json at all").expect("write garbage");
    let store = FileStore::new(path.clone());

    match store.load(UserId(1)).await {
        Err(TokenError::Codec(_)) => {}
        other => panic!("expected Codec error, got {other:?}"),
    }

    // Saving is a read-modify-write, so a corrupt store is reported the same
    // way (an error, never a panic) instead of silently clobbering it.
    match store.save(UserId(1), &record("fixed")).await {
        Err(TokenError::Codec(_)) => {}
        other => panic!("expected Codec error on save, got {other:?}"),
    }
}

/// The saved file exists, is a regular file, carries unix mode 0600, and no
/// temp file (which could hold the plaintext token) is left behind.
#[cfg(unix)]
#[tokio::test]
async fn saved_file_is_0600_and_no_temp_file_is_left_behind() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("tempdir");
    let store = store(dir.path());
    store
        .save(UserId(1), &record("secret"))
        .await
        .expect("save");

    let path = dir.path().join("token.bin");
    let mode = std::fs::metadata(&path)
        .expect("saved file")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600, "token file is owner-only: {mode:o}");

    let entries: Vec<PathBuf> = std::fs::read_dir(dir.path())
        .expect("read dir")
        .map(|entry| entry.expect("entry").path())
        .collect();
    assert_eq!(
        entries,
        vec![path],
        "exactly the token file remains (no tmp leftovers): {entries:?}"
    );
}

/// A symlink pre-planted at the store path is replaced (renamed over), not
/// followed: the canary target keeps its original content and the store
/// path becomes a regular file.
#[cfg(unix)]
#[tokio::test]
async fn save_replaces_a_pre_planted_symlink_without_touching_its_target() {
    let dir = tempfile::tempdir().expect("tempdir");
    let canary = dir.path().join("canary.json");
    // Valid JSON so the initial read_all does not fail.
    std::fs::write(&canary, b"{}").expect("canary");
    let store_path = dir.path().join("token.bin");
    std::os::unix::fs::symlink(&canary, &store_path).expect("symlink");

    let store = FileStore::new(store_path.clone());
    store.save(UserId(1), &record("tok")).await.expect("save");

    let metadata = std::fs::symlink_metadata(&store_path).expect("store path");
    assert!(!metadata.file_type().is_symlink(), "symlink was replaced");
    let canary_content = std::fs::read(&canary).expect("canary intact");
    assert_eq!(canary_content, b"{}", "canary target was not written");
    let loaded = store.load(UserId(1)).await.expect("load").expect("saved");
    assert_eq!(loaded.access_token.expose(), "tok");
}
