//! Persistent token storage backed by the OS Keychain / Credential Manager via `keyring`
//! in release builds, and a private local file in debug builds to avoid macOS Keychain prompts
//! when ad-hoc debug signatures change across rebuilds.

use std::{
    collections::HashMap,
    sync::atomic::{AtomicU64, Ordering},
};

#[cfg(any(test, debug_assertions))]
use std::{
    fs::{self, OpenOptions},
    io::{ErrorKind, Write},
    path::Path,
};

#[cfg(any(test, debug_assertions))]
use keyring as _;
#[cfg(all(not(test), debug_assertions))]
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::Service;
pub use crate::features::unix_now;

#[cfg(all(not(test), not(debug_assertions)))]
const KEYRING_SERVICE: &str = "com.superbrainz.app";
#[cfg(all(not(test), not(debug_assertions)))]
const KEYRING_USER: &str = "metabrainz-sessions";

#[cfg(not(test))]
static WRITE_LOCK: std::sync::Mutex<u64> = std::sync::Mutex::new(0);
static NEXT_SEQ: AtomicU64 = AtomicU64::new(1);

/// Returns a monotonic sequence number so out-of-order background saves never overwrite newer state.
pub fn next_save_seq() -> u64 {
    NEXT_SEQ.fetch_add(1, Ordering::Relaxed)
}

/// Persisted OAuth or User Token session for a MetaBrainz service.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionToken {
    pub access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_unix: Option<i64>,
    pub username: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
}

impl SessionToken {
    /// Returns true if the token has an expiration timestamp that is past or within `leeway_secs`.
    pub fn is_expired_or_expiring(&self, now_unix: i64, leeway_secs: i64) -> bool {
        self.expires_at_unix
            .is_some_and(|expires_at| now_unix.saturating_add(leeway_secs) >= expires_at)
    }
}

fn encode(tokens: &HashMap<Service, SessionToken>) -> Result<String, String> {
    serde_json::to_string(tokens).map_err(|error| format!("Failed to serialize sessions: {error}"))
}

fn decode(raw: &str) -> HashMap<Service, SessionToken> {
    match serde_json::from_str(raw) {
        Ok(tokens) => tokens,
        Err(error) => {
            log::warn!("ignoring malformed saved sessions: {error}");
            HashMap::new()
        }
    }
}

#[cfg(all(not(test), debug_assertions))]
fn dev_store_path() -> Result<PathBuf, String> {
    let dir = dirs::data_dir()
        .ok_or_else(|| "Application data directory is unavailable.".to_owned())?
        .join("com.superbrainz.app");
    Ok(dir.join("sessions.dev.json"))
}

#[cfg(any(test, debug_assertions))]
fn load_file(path: &Path) -> Result<HashMap<Service, SessionToken>, String> {
    match fs::read_to_string(path) {
        Ok(raw) => Ok(decode(&raw)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(HashMap::new()),
        Err(error) => Err(format!("Session file read failed: {error}")),
    }
}

#[cfg(any(test, debug_assertions))]
fn save_file(path: &Path, tokens: &HashMap<Service, SessionToken>) -> Result<(), String> {
    if tokens.is_empty() {
        match fs::remove_file(path) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(format!("Session file delete failed: {error}")),
        }
    }

    let Some(parent) = path.parent() else {
        return Err("Session file path has no parent directory.".to_owned());
    };
    fs::create_dir_all(parent)
        .map_err(|error| format!("Failed to create session directory: {error}"))?;

    let payload = encode(tokens)?;
    let tmp_path = path.with_extension("json.tmp");

    let write_res = (|| -> std::io::Result<()> {
        let mut opts = OpenOptions::new();
        opts.create(true).write(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp_path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(payload.as_bytes())?;
        file.sync_all()?;
        fs::rename(&tmp_path, path)?;
        Ok(())
    })();

    if let Err(error) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("Session file write failed: {error}"));
    }
    Ok(())
}

/// Loads saved sessions from the OS Keychain (release) or private dev file (debug). Must run off the UI thread.
pub fn load() -> Result<HashMap<Service, SessionToken>, String> {
    #[cfg(test)]
    {
        Ok(HashMap::new())
    }
    #[cfg(all(not(test), debug_assertions))]
    {
        let _guard = WRITE_LOCK
            .lock()
            .map_err(|_| "Session store lock poisoned.".to_owned())?;
        let path = dev_store_path()?;
        load_file(&path)
    }
    #[cfg(all(not(test), not(debug_assertions)))]
    {
        let _guard = WRITE_LOCK
            .lock()
            .map_err(|_| "Keychain lock poisoned.".to_owned())?;
        let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER)
            .map_err(|error| format!("Keychain entry unavailable: {error}"))?;
        match entry.get_password() {
            Ok(raw) => Ok(decode(&raw)),
            Err(keyring::Error::NoEntry) => Ok(HashMap::new()),
            Err(error) => Err(format!("Keychain read failed: {error}")),
        }
    }
}

/// Saves or deletes the session snapshot. Must run off the UI thread.
///
/// shortcut: saves snapshot directly; if user signs in before slow initial store read finishes,
/// unloaded entries in store would be overwritten until reloaded.
pub fn save(tokens: &HashMap<Service, SessionToken>, seq: u64) -> Result<(), String> {
    #[cfg(test)]
    {
        let _ = (tokens, seq);
        Ok(())
    }
    #[cfg(all(not(test), debug_assertions))]
    {
        let mut last = WRITE_LOCK
            .lock()
            .map_err(|_| "Session store lock poisoned.".to_owned())?;
        if seq < *last {
            return Ok(());
        }
        let path = dev_store_path()?;
        save_file(&path, tokens)?;
        *last = seq;
        Ok(())
    }
    #[cfg(all(not(test), not(debug_assertions)))]
    {
        let mut last = WRITE_LOCK
            .lock()
            .map_err(|_| "Keychain lock poisoned.".to_owned())?;
        if seq < *last {
            return Ok(());
        }
        let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER)
            .map_err(|error| format!("Keychain entry unavailable: {error}"))?;
        if tokens.is_empty() {
            match entry.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => {}
                Err(error) => return Err(format!("Keychain delete failed: {error}")),
            }
        } else {
            let payload = encode(tokens)?;
            entry
                .set_password(&payload)
                .map_err(|error| format!("Keychain write failed: {error}"))?;
        }
        *last = seq;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_decode_round_trips_all_services_and_recovers_from_bad_json() {
        let mut sessions = HashMap::new();
        sessions.insert(
            Service::MusicBrainz,
            SessionToken {
                access_token: "mb-acc".to_owned(),
                refresh_token: Some("mb-ref".to_owned()),
                expires_at_unix: Some(2_000_000_000),
                username: "alice".to_owned(),
                user_id: None,
            },
        );
        sessions.insert(
            Service::CritiqueBrainz,
            SessionToken {
                access_token: "cb-acc".to_owned(),
                refresh_token: Some("cb-ref".to_owned()),
                expires_at_unix: Some(2_000_003_600),
                username: "alice".to_owned(),
                user_id: Some("cb-user-123".to_owned()),
            },
        );
        sessions.insert(
            Service::ListenBrainz,
            SessionToken {
                access_token: "lb-tok".to_owned(),
                refresh_token: None,
                expires_at_unix: None,
                username: "alice".to_owned(),
                user_id: None,
            },
        );

        let encoded = encode(&sessions).unwrap();
        assert_eq!(decode(&encoded), sessions);
        assert!(decode("{not valid json").is_empty());

        let legacy_json = r#"{"critiquebrainz":{"access_token":"cb-old","username":"alice"}}"#;
        let legacy = decode(legacy_json);
        assert_eq!(
            legacy.get(&Service::CritiqueBrainz),
            Some(&SessionToken {
                access_token: "cb-old".to_owned(),
                refresh_token: None,
                expires_at_unix: None,
                username: "alice".to_owned(),
                user_id: None,
            })
        );
    }

    #[test]
    fn expiry_checks_honor_leeway_and_boundaries() {
        let no_exp = SessionToken {
            access_token: "lb".to_owned(),
            refresh_token: None,
            expires_at_unix: None,
            username: "alice".to_owned(),
            user_id: None,
        };
        assert!(!no_exp.is_expired_or_expiring(10_000, 300));

        let exp = SessionToken {
            expires_at_unix: Some(1_000),
            ..no_exp
        };
        assert!(!exp.is_expired_or_expiring(699, 300));
        assert!(exp.is_expired_or_expiring(700, 300));
        assert!(exp.is_expired_or_expiring(1_000, 300));
    }

    #[test]
    fn file_store_round_trips_sets_private_permissions_recovers_and_deletes() {
        let dir = std::env::temp_dir().join(format!(
            "superbrainz-store-test-{}-{}",
            std::process::id(),
            unix_now()
        ));
        let path = dir.join("sessions.dev.json");

        // Missing file loads as empty map
        assert!(load_file(&path).unwrap().is_empty());

        let mut sessions = HashMap::new();
        sessions.insert(
            Service::MusicBrainz,
            SessionToken {
                access_token: "mb-acc".to_owned(),
                refresh_token: Some("mb-ref".to_owned()),
                expires_at_unix: Some(2_000_000_000),
                username: "alice".to_owned(),
                user_id: None,
            },
        );
        save_file(&path, &sessions).unwrap();
        assert_eq!(load_file(&path).unwrap(), sessions);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Malformed JSON recovers cleanly to an empty map
        fs::write(&path, "{broken json").unwrap();
        assert!(load_file(&path).unwrap().is_empty());

        // Saving empty map removes the file (and is idempotent)
        save_file(&path, &HashMap::new()).unwrap();
        assert!(!path.exists());
        save_file(&path, &HashMap::new()).unwrap();

        let _ = fs::remove_dir_all(&dir);
    }
}
