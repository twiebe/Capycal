//! Passwords in the platform credential store: the macOS Keychain, or the
//! Secret Service on Linux.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// The service of every capycal entry; the entry name is the account's.
pub const SERVICE: &str = "app.capycal";

/// Which store is the default, chosen once per process: the platform's or,
/// in tests, an in-memory one.
static STORE: OnceLock<Store> = OnceLock::new();

#[derive(Debug, PartialEq)]
enum Store {
    Native,
    #[cfg(test)]
    Test,
}

/// The passwords read so far in this process, once `remember_passwords`
/// switched it on (the desktop apps), so macOS asks at most once per entry
/// and run even when the user chose Allow instead of Always Allow. A refusal
/// (Deny) on macOS is kept too, as its message. The writes below keep it current.
/// The CLI reads the store at every reload.
type Read = HashMap<String, Result<String, String>>;
static READ: Mutex<Option<Read>> = Mutex::new(None);

/// Keep the passwords read for the rest of the process.
pub fn remember_passwords() {
    let mut read = READ.lock().unwrap_or_else(|e| e.into_inner());
    read.get_or_insert_with(HashMap::new);
}

/// Keep what reading `name` gave; None forgets it.
fn remember(name: &str, read: Option<Result<String, String>>) {
    let mut all = READ.lock().unwrap_or_else(|e| e.into_inner());
    let Some(all) = all.as_mut() else {
        return;
    };
    match read {
        Some(read) => all.insert(name.to_string(), read),
        None => all.remove(name),
    };
}

fn remembered(name: &str) -> Option<keyring_core::Result<String>> {
    let read = READ.lock().unwrap_or_else(|e| e.into_inner());
    let found = read.as_ref()?.get(name)?.clone();
    Some(found.map_err(|e| keyring_core::Error::NoStorageAccess(e.into())))
}

/// Make the platform store the default, unless a store was chosen already.
fn init() {
    STORE.get_or_init(|| {
        if let Err(e) = set_native_store() {
            tracing::debug!(error = %e, "no platform credential store");
        }
        Store::Native
    });
}

#[cfg(target_os = "macos")]
fn set_native_store() -> keyring_core::Result<()> {
    keyring_core::set_default_store(apple_native_keyring_store::keychain::Store::new()?);
    Ok(())
}

#[cfg(target_os = "linux")]
fn set_native_store() -> keyring_core::Result<()> {
    keyring_core::set_default_store(zbus_secret_service_keyring_store::Store::new()?);
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn set_native_store() -> keyring_core::Result<()> {
    Err(keyring_core::Error::NoDefaultStore)
}

/// The password stored under `name`; read from the store once per process.
pub fn password(name: &str) -> keyring_core::Result<String> {
    if let Some(read) = remembered(name) {
        return read;
    }
    init();
    let read = keyring_core::Entry::new(SERVICE, name)?.get_password();
    match &read {
        Ok(password) => remember(name, Some(Ok(password.clone()))),
        // A missing entry may be added by hand, and the Secret Service
        // may only be starting at login: only a macOS refusal is final
        Err(keyring_core::Error::NoEntry) => {}
        Err(e) if cfg!(target_os = "macos") => remember(name, Some(Err(e.to_string()))),
        Err(_) => {}
    }
    read
}

/// Store `password` under `name`, replacing an existing one.
pub fn set_password(name: &str, password: &str) -> keyring_core::Result<()> {
    init();
    keyring_core::Entry::new(SERVICE, name)?.set_password(password)?;
    remember(name, Some(Ok(password.to_string())));
    Ok(())
}

/// Remove the entry `name`. A missing entry is fine.
pub fn delete_password(name: &str) -> keyring_core::Result<()> {
    init();
    remember(name, None);
    match keyring_core::Entry::new(SERVICE, name)?.delete_credential() {
        Err(keyring_core::Error::NoEntry) => Ok(()),
        other => other,
    }
}

/// Move the password of `old` to `new` (for a renamed account).
pub fn rename_entry(old: &str, new: &str) -> keyring_core::Result<()> {
    if old == new {
        return Ok(());
    }
    let secret = password(old)?;
    set_password(new, &secret)?;
    delete_password(old)
}

/// Whether reading `name` would make macOS ask for permission: the entry
/// exists but this build of capycal is not on its access list (without a
/// Developer ID every build is a new app to the Keychain). Asks nothing
/// itself.
#[cfg(target_os = "macos")]
pub fn would_prompt(name: &str) -> bool {
    use security_framework::os::macos::keychain::{SecKeychain, SecPreferencesDomain};
    use security_framework::os::macos::passwords::find_generic_password;
    // errSecItemNotFound
    const NOT_FOUND: i32 = -25300;
    let Ok(keychain) = SecKeychain::default_for_domain(SecPreferencesDomain::User) else {
        return false;
    };
    let Ok(_quiet) = SecKeychain::disable_user_interaction() else {
        return false;
    };
    // Without interaction macOS answers with an error where it would ask
    // (errSecInteractionNotAllowed, errSecAuthFailed, a locked keychain)
    match find_generic_password(Some(&[keychain]), SERVICE, name) {
        Ok(_) => false,
        Err(e) => {
            tracing::debug!(
                entry = name,
                code = e.code(),
                "keychain entry not readable silently"
            );
            e.code() != NOT_FOUND
        }
    }
}

/// Other platforms have no per-app access list.
#[cfg(not(target_os = "macos"))]
pub fn would_prompt(_name: &str) -> bool {
    false
}

/// Whether there is no entry `name`. Never makes macOS ask: an entry it
/// would ask about exists. The Secret Service unlocks a locked collection
/// first, so a locked entry does not count as missing.
pub fn is_missing(name: &str) -> bool {
    !would_prompt(name) && matches!(password(name), Err(keyring_core::Error::NoEntry))
}

/// An in-memory store instead of the platform one, for tests. Panics if the
/// platform store was chosen first, so a test never writes to the real one.
#[cfg(test)]
pub(crate) fn use_test_store() {
    let store = STORE.get_or_init(|| {
        keyring_core::set_default_store(keyring_core::sample::Store::new().unwrap());
        Store::Test
    });
    assert_eq!(*store, Store::Test, "the platform store is in use");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_password_reads_the_entry_of_the_name() {
        use_test_store();
        keyring_core::Entry::new(SERVICE, "test-read")
            .unwrap()
            .set_password("s3cret")
            .unwrap();
        assert_eq!(password("test-read").unwrap(), "s3cret");
        assert!(matches!(
            password("test-missing"),
            Err(keyring_core::Error::NoEntry)
        ));
        assert!(!is_missing("test-read"));
        assert!(is_missing("test-missing"));
    }

    #[test]
    fn test_set_delete_and_rename_entries() {
        use_test_store();
        set_password("test-set", "one").unwrap();
        set_password("test-set", "two").unwrap();
        assert_eq!(password("test-set").unwrap(), "two");

        rename_entry("test-set", "test-renamed").unwrap();
        assert_eq!(password("test-renamed").unwrap(), "two");
        assert!(matches!(
            password("test-set"),
            Err(keyring_core::Error::NoEntry)
        ));
        assert!(matches!(
            rename_entry("test-set", "x"),
            Err(keyring_core::Error::NoEntry)
        ));

        rename_entry("test-renamed", "test-renamed").unwrap();
        assert_eq!(password("test-renamed").unwrap(), "two");

        delete_password("test-renamed").unwrap();
        delete_password("test-renamed").unwrap();
        assert!(matches!(
            password("test-renamed"),
            Err(keyring_core::Error::NoEntry)
        ));
    }

    #[test]
    fn test_remembered_passwords_follow_the_writes() {
        use_test_store();
        let store = |name: &str, p: &str| {
            keyring_core::Entry::new(SERVICE, name)
                .unwrap()
                .set_password(p)
                .unwrap()
        };
        remember_passwords();
        store("test-remember", "one");
        assert_eq!(password("test-remember").unwrap(), "one");
        // Read once: a change behind its back is not read again
        store("test-remember", "two");
        assert_eq!(password("test-remember").unwrap(), "one");
        // its own writes are
        set_password("test-remember", "three").unwrap();
        assert_eq!(password("test-remember").unwrap(), "three");
        rename_entry("test-remember", "test-remembered").unwrap();
        assert!(matches!(
            password("test-remember"),
            Err(keyring_core::Error::NoEntry)
        ));
        assert_eq!(password("test-remembered").unwrap(), "three");
        delete_password("test-remembered").unwrap();
        assert!(matches!(
            password("test-remembered"),
            Err(keyring_core::Error::NoEntry)
        ));
    }

    /// Reads an entry from the real platform store inside a tokio runtime,
    /// as the daemon does. `make test-keychain` sets the entry first.
    #[tokio::test]
    #[ignore]
    async fn live_password_from_the_platform_store() {
        assert_eq!(password("capycal-test-live").unwrap(), "capycal-test");
    }
}
