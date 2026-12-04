//! OS credential store (Windows Credential Manager through `keyring`).
//! SQLite only keeps `keyring:<account>` references, never the secret value.
use super::util::{AppError, Res};

const SERVICE: &str = "APIstein";
pub const REF_PREFIX: &str = "keyring:";

pub fn is_ref(v: &str) -> bool {
    v.starts_with(REF_PREFIX)
}

pub fn make_ref(account: &str) -> String {
    format!("{}{}", REF_PREFIX, account)
}

fn entry(account: &str) -> Res<keyring::Entry> {
    keyring::Entry::new(SERVICE, account).map_err(|e| AppError::new("keyring", e.to_string()))
}

pub fn put(account: &str, value: &str) -> Res<()> {
    entry(account)?.set_password(value).map_err(|e| AppError::new("keyring", e.to_string()))
}

pub fn get(account: &str) -> Option<String> {
    entry(account).ok().and_then(|e| e.get_password().ok())
}

pub fn delete(account: &str) {
    if let Ok(e) = entry(account) {
        let _ = e.delete_credential();
    }
}

/// Resolves a stored value: `keyring:` refs are looked up, anything else is returned unchanged.
pub fn resolve(stored: &str) -> String {
    match stored.strip_prefix(REF_PREFIX) {
        Some(acc) => get(acc).unwrap_or_default(),
        None => stored.to_string(),
    }
}

/// Stores `value` under `account` and returns the reference to keep in SQLite.
/// An empty value or an existing reference is returned untouched.
pub fn store_if_literal(account: &str, value: &str) -> Res<String> {
    if value.is_empty() || is_ref(value) || value.contains("{{") {
        return Ok(value.to_string());
    }
    put(account, value)?;
    Ok(make_ref(account))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credential_round_trip_and_literal_hand_off() {
        let acc = format!("test/{}", uuid::Uuid::new_v4());
        let r = store_if_literal(&acc, "s3cret-value").unwrap();
        assert_eq!(r, make_ref(&acc));
        assert_eq!(resolve(&r), "s3cret-value");
        // variables and refs are not re-stored
        assert_eq!(store_if_literal(&acc, "{{token}}").unwrap(), "{{token}}");
        assert_eq!(store_if_literal(&acc, &r).unwrap(), r);
        delete(&acc);
        assert_eq!(resolve(&r), "");
    }
}
