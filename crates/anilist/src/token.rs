//! Token storage: secret wrapper, records and backends.
//!
//! Backends (R17 mitigation): keyring 3.6.3 (`Entry::new(service, user)`) is
//! the preferred store, but every keyring call runs on a dedicated
//! `std::thread` with a 3 s timeout because Secret Service/dbus calls can
//! hang. On error or timeout the vault falls back to a 0600 `token.bin`
//! file and remembers the chosen backend for the session. The file store is
//! honestly documented as protection against accidental disclosure, **not**
//! against local malware.

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::RwLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::model::ids::UserId;

/// How long a keyring operation may run before the vault gives up on it.
const KEYRING_TIMEOUT: Duration = Duration::from_secs(3);

/// An access token that never appears in `Debug`/`Display` output and is
/// zeroized on drop.
#[derive(Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub struct SecretToken(String);

impl SecretToken {
    pub fn new(token: String) -> Self {
        Self(token)
    }

    /// The only accessor for the raw value; callers must not log it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

impl fmt::Display for SecretToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

/// A persisted token with expiry and provenance metadata (unix seconds).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TokenRecord {
    pub access_token: SecretToken,
    pub expires_at: u64,
    pub account_name: Option<String>,
    pub saved_at: u64,
}

/// Token storage failures.
#[derive(Debug, thiserror::Error)]
pub enum TokenError {
    #[error("keyring backend error: {0}")]
    Keyring(String),
    #[error("file io error: {0}")]
    Io(String),
    #[error("codec error: {0}")]
    Codec(String),
    #[error("operation timed out")]
    Timeout,
}

/// A backend able to persist tokens per user.
#[async_trait::async_trait]
pub trait TokenStore: Send + Sync {
    async fn load(&self, user: UserId) -> Result<Option<TokenRecord>, TokenError>;
    async fn save(&self, user: UserId, token: &TokenRecord) -> Result<(), TokenError>;
    async fn delete(&self, user: UserId) -> Result<(), TokenError>;
}

/// Which backend the vault is currently using.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreKind {
    Keyring,
    File,
}

/// OS keychain backend. Keyring entries are
/// `Entry::new(service, "token/{user_id}")` with a JSON `TokenRecord`
/// payload.
///
/// Renaming the app renames the keyring service, which would otherwise
/// orphan every stored token. [`KeyringStore::with_legacy_fallback`] makes
/// the pre-rename service a read-only fallback: loads consult it when the
/// current service has no entry, the next save writes through to the
/// current service, and deletes remove both. Read failures under the
/// legacy name never mask the current service's own result.
#[derive(Clone, Debug)]
pub struct KeyringStore {
    service: String,
    /// The pre-rename service name, consulted on load when `service` has no
    /// entry, and removed alongside `service` on delete. `None` in tests
    /// and for stores created without a rename in their history.
    legacy: Option<String>,
}

impl KeyringStore {
    pub fn new(service: &str) -> Self {
        Self {
            service: service.to_string(),
            legacy: None,
        }
    }

    /// Builds a store for the renamed service that still reads tokens saved
    /// under `legacy` until the next save migrates them forward.
    pub fn with_legacy_fallback(service: &str, legacy: &str) -> Self {
        Self {
            service: service.to_string(),
            legacy: Some(legacy.to_string()),
        }
    }

    fn entry(&self, service: &str, user: UserId) -> Result<keyring::Entry, TokenError> {
        let user_key = format!("token/{}", user.get());
        keyring::Entry::new(service, &user_key)
            .map_err(|error| TokenError::Keyring(format!("entry creation: {error}")))
    }

    /// Reads one entry's credential and decodes it. A missing entry is
    /// `Ok(None)`.
    async fn read(entry: keyring::Entry) -> Result<Option<TokenRecord>, TokenError> {
        let password = run_keyring(move || entry.get_password().map(Some)).await?;
        match password {
            Some(json) => serde_json::from_str::<TokenRecord>(&json)
                .map(Some)
                .map_err(|error| TokenError::Codec(error.to_string())),
            None => Ok(None),
        }
    }
}

#[async_trait::async_trait]
impl TokenStore for KeyringStore {
    async fn load(&self, user: UserId) -> Result<Option<TokenRecord>, TokenError> {
        let primary = Self::read(self.entry(&self.service, user)?).await;
        let migrated = match &primary {
            // The current service still holds the token.
            Ok(Some(_)) => None,
            // No entry yet under the current name: the token may still live
            // under the pre-rename service. Reading it from there keeps the
            // session alive; the next save writes it through to the current
            // service, completing the migration.
            _ if self.legacy.is_some() => {
                let legacy = self.legacy.clone().expect("checked above");
                match self.entry(&legacy, user) {
                    Ok(entry) => match Self::read(entry).await {
                        Ok(found @ Some(_)) => Some(Ok(found)),
                        _ => None,
                    },
                    Err(_) => None,
                }
            }
            _ => None,
        };
        migrated.unwrap_or(primary)
    }

    async fn save(&self, user: UserId, token: &TokenRecord) -> Result<(), TokenError> {
        // Only the current service is written: the legacy entry is retired,
        // not refreshed, so the migration completes on the next save.
        let entry = self.entry(&self.service, user)?;
        let json =
            serde_json::to_string(token).map_err(|error| TokenError::Codec(error.to_string()))?;
        run_keyring(move || entry.set_password(&json)).await
    }

    async fn delete(&self, user: UserId) -> Result<(), TokenError> {
        let entry = self.entry(&self.service, user)?;
        let primary = run_keyring(move || entry.delete_credential()).await;
        if let Some(legacy) = self.legacy.clone() {
            // Best effort: sign-out must not fail because a stale legacy
            // entry is unreachable, but a reachable one must not survive.
            if let Ok(entry) = self.entry(&legacy, user) {
                let _ = run_keyring(move || entry.delete_credential()).await;
            }
        }
        primary
    }
}

/// Runs a blocking keyring call on a dedicated thread with a 3 s timeout so
/// a hung dbus/Secret Service can never block the async runtime or the UI
/// thread.
async fn run_keyring<T, F>(work: F) -> Result<T, TokenError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, keyring::Error> + Send + 'static,
{
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(work());
    });
    let result = tokio::task::spawn_blocking(move || receiver.recv_timeout(KEYRING_TIMEOUT))
        .await
        .map_err(|error| TokenError::Keyring(error.to_string()))?;
    match result {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(map_keyring_error(error)),
        Err(_) => Err(TokenError::Timeout),
    }
}

/// Maps keyring failures; a missing entry is `None`-equivalent, represented
/// as [`TokenError::Keyring`] with the `no entry` marker handled by callers.
fn map_keyring_error(error: keyring::Error) -> TokenError {
    if is_not_found(&error) {
        return TokenError::Keyring("no entry".to_string());
    }
    TokenError::Keyring(error.to_string())
}

/// Detects "the credential does not exist" across keyring error shapes
/// without hard-matching the enum across versions.
fn is_not_found(error: &keyring::Error) -> bool {
    let text = error.to_string();
    let lower = text.to_ascii_lowercase();
    text.contains("NoEntry")
        || lower.contains("no entry")
        || lower.contains("no matching entry")
        || lower.contains("not found")
        || lower.contains("no such")
}

impl KeyringStore {
    /// True when the error means "the credential simply does not exist".
    pub(crate) fn error_is_not_found(error: &TokenError) -> bool {
        match error {
            TokenError::Keyring(message) => {
                message.contains("no entry")
                    || message.contains("not found")
                    || message.contains("no such")
            }
            TokenError::Io(message) => message.contains("not found"),
            _ => false,
        }
    }
}

/// File fallback store: one JSON file mapping `"{user_id}"` → `TokenRecord`,
/// written atomically (uniquely named temp file + rename) with unix mode
/// `0600` applied at creation time. This protects against casual disclosure
/// only — not against local malware. On platforms without POSIX modes the
/// temp file is still created exclusively, but no ACL is set (limitation).
#[derive(Clone, Debug)]
pub struct FileStore {
    path: PathBuf,
}

/// How many unique temp names to try before giving up (random collisions
/// or a hostile directory should never make saves fail permanently).
const TEMP_CREATE_ATTEMPTS: usize = 5;

impl FileStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    fn read_all(&self) -> Result<HashMap<String, TokenRecord>, TokenError> {
        match std::fs::read(&self.path) {
            Ok(bytes) => {
                serde_json::from_slice(&bytes).map_err(|error| TokenError::Codec(error.to_string()))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(HashMap::new()),
            Err(error) => Err(TokenError::Io(error.to_string())),
        }
    }

    fn write_all(&self, records: &HashMap<String, TokenRecord>) -> Result<(), TokenError> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| TokenError::Io(error.to_string()))?;
        }
        let bytes = serde_json::to_vec_pretty(records)
            .map_err(|error| TokenError::Codec(error.to_string()))?;
        let temp = self.create_temp_file(&bytes)?;
        // The final file inherits the temp file's 0600 mode: rename swaps
        // the inode, so a pre-existing looser-permission file is replaced
        // wholesale (a pre-existing symlink is replaced, not followed).
        std::fs::rename(&temp, &self.path).map_err(|error| TokenError::Io(error.to_string()))
    }

    /// Writes `bytes` into a freshly created temp file and returns its path.
    ///
    /// The temp name embeds the pid plus random bytes, so it is never
    /// predictable, and `open_exclusive` refuses existing names — a
    /// same-user attacker pre-planting a file or symlink at a guessed path
    /// can never get it opened, truncated and renamed onto the token store.
    fn create_temp_file(&self, bytes: &[u8]) -> Result<PathBuf, TokenError> {
        for _ in 0..TEMP_CREATE_ATTEMPTS {
            let path = self.unique_temp_path()?;
            match open_exclusive(&path) {
                Ok(mut file) => {
                    use std::io::Write;
                    let written = file
                        .write_all(bytes)
                        .and_then(|()| file.flush())
                        .map_err(|error| TokenError::Io(error.to_string()));
                    return match written {
                        Ok(()) => Ok(path),
                        Err(error) => {
                            let _ = std::fs::remove_file(&path);
                            Err(error)
                        }
                    };
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(TokenError::Io(error.to_string())),
            }
        }
        Err(TokenError::Io(
            "could not create a unique temp file for the token store".to_string(),
        ))
    }

    fn unique_temp_path(&self) -> Result<PathBuf, TokenError> {
        let mut bytes = [0u8; 8];
        crate::auth::random_bytes(&mut bytes).map_err(|error| TokenError::Io(error.to_string()))?;
        let mut name = self.path.clone().into_os_string();
        name.push(format!(
            ".tmp.{}-{:016x}",
            std::process::id(),
            u64::from_le_bytes(bytes)
        ));
        Ok(PathBuf::from(name))
    }
}

/// Creates a brand-new file for writing, refusing to open any existing path,
/// with unix mode `0600` applied at creation time (no world-readable window
/// between creation and chmod). On platforms without POSIX modes this only
/// guarantees exclusivity; no ACL is set.
fn open_exclusive(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
    }
    #[cfg(not(unix))]
    {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
    }
}

fn user_key(user: UserId) -> String {
    user.get().to_string()
}

#[async_trait::async_trait]
impl TokenStore for FileStore {
    async fn load(&self, user: UserId) -> Result<Option<TokenRecord>, TokenError> {
        let records = self.read_all()?;
        Ok(records.get(&user_key(user)).cloned())
    }

    async fn save(&self, user: UserId, token: &TokenRecord) -> Result<(), TokenError> {
        let mut records = self.read_all()?;
        records.insert(user_key(user), token.clone());
        self.write_all(&records)
    }

    async fn delete(&self, user: UserId) -> Result<(), TokenError> {
        let mut records = self.read_all()?;
        if records.remove(&user_key(user)).is_some() {
            self.write_all(&records)?;
        }
        Ok(())
    }
}

/// Facade over both backends: tries the keyring first, falls back to the
/// file store on error/timeout/missing backend, and remembers the choice
/// for the remainder of the process.
pub struct TokenVault {
    keyring: KeyringStore,
    file: FileStore,
    preferred: RwLock<StoreKind>,
}

impl TokenVault {
    pub fn new(keyring: KeyringStore, file: FileStore) -> Self {
        // Android has no keyring backend: `keyring` falls back to its
        // in-process mock, which reports saves as successful but loses the
        // token on restart. Use the app-private file store on Android for
        // every operation, including preferences restored from disk.
        #[cfg(target_os = "android")]
        let preferred = StoreKind::File;
        #[cfg(not(target_os = "android"))]
        let preferred = StoreKind::Keyring;
        Self {
            keyring,
            file,
            preferred: RwLock::new(preferred),
        }
    }

    pub fn storage_kind(&self) -> StoreKind {
        #[cfg(target_os = "android")]
        {
            return StoreKind::File;
        }
        #[cfg(not(target_os = "android"))]
        {
            self.preferred
                .read()
                .map(|kind| *kind)
                .unwrap_or(StoreKind::Keyring)
        }
    }

    /// Sets the backend the vault starts with, before any call runs. Used
    /// at restore to honour the `auth.storage` preference persisted at
    /// sign-in; runtime keyring failures still demote to the file store.
    pub fn set_preferred(&self, kind: StoreKind) {
        #[cfg(target_os = "android")]
        let kind = {
            let _ = kind;
            StoreKind::File
        };
        if let Ok(mut preferred) = self.preferred.write() {
            *preferred = kind;
        }
    }

    fn demote_to_file(&self) {
        if let Ok(mut preferred) = self.preferred.write() {
            *preferred = StoreKind::File;
        }
    }

    pub async fn load(&self, user: UserId) -> Result<Option<TokenRecord>, TokenError> {
        match self.storage_kind() {
            StoreKind::Keyring => match self.keyring.load(user).await {
                Ok(record) => Ok(record),
                Err(error) if KeyringStore::error_is_not_found(&error) => Ok(None),
                Err(error) => {
                    tracing::warn!(error = %error, "keyring load failed; falling back to file store");
                    self.demote_to_file();
                    self.file.load(user).await
                }
            },
            StoreKind::File => self.file.load(user).await,
        }
    }

    pub async fn save(&self, user: UserId, token: &TokenRecord) -> Result<(), TokenError> {
        match self.storage_kind() {
            StoreKind::Keyring => match self.keyring.save(user, token).await {
                Ok(()) => {
                    // Clean up any stale file fallback copy.
                    let _ = self.file.delete(user).await;
                    Ok(())
                }
                Err(error) => {
                    tracing::warn!(error = %error, "keyring save failed; falling back to file store");
                    self.demote_to_file();
                    self.file.save(user, token).await
                }
            },
            StoreKind::File => self.file.save(user, token).await,
        }
    }

    pub async fn delete(&self, user: UserId) -> Result<(), TokenError> {
        match self.storage_kind() {
            StoreKind::Keyring => {
                let keyring = self.keyring.delete(user).await;
                let file = self.file.delete(user).await;
                match (keyring, file) {
                    (Ok(()), _) | (_, Ok(())) => Ok(()),
                    (Err(keyring_error), Err(file_error)) => {
                        tracing::warn!(
                            keyring = %keyring_error,
                            file = %file_error,
                            "token deletion failed on both backends"
                        );
                        Err(keyring_error)
                    }
                }
            }
            StoreKind::File => self.file.delete(user).await,
        }
    }
}

impl fmt::Debug for TokenVault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenVault")
            .field("storage_kind", &self.storage_kind())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_honours_restored_preference() {
        let vault = TokenVault::new(
            KeyringStore::new("anilist-desktop-test"),
            FileStore::new(std::env::temp_dir().join("anilist-token-test.json")),
        );
        // Desktop starts on the keyring; Android always uses the file store
        // because keyring has no persisted Android backend.
        #[cfg(not(target_os = "android"))]
        {
            assert_eq!(vault.storage_kind(), StoreKind::Keyring);
            vault.set_preferred(StoreKind::File);
            assert_eq!(vault.storage_kind(), StoreKind::File);
            vault.set_preferred(StoreKind::Keyring);
            assert_eq!(vault.storage_kind(), StoreKind::Keyring);
        }
        #[cfg(target_os = "android")]
        {
            assert_eq!(vault.storage_kind(), StoreKind::File);
            vault.set_preferred(StoreKind::Keyring);
            assert_eq!(vault.storage_kind(), StoreKind::File);
        }
    }
}
