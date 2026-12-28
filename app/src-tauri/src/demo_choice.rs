//! The vehicle pack chosen for the next demo connection.

use std::sync::Mutex;

static CHOICE: Mutex<(Option<String>, Option<String>)> = Mutex::new((None, None));
static RESOLVED: Mutex<Option<String>> = Mutex::new(None);

pub(crate) fn set(pack: Option<String>, seed: Option<String>) {
    let mut slot = CHOICE.lock().unwrap_or_else(|e| e.into_inner());
    let pack = pack.filter(|s| !s.is_empty());
    // A seed belongs to a pack. Without a pack the built-in demo car runs,
    // and a seed left over from a pack is ignored.
    let seed = seed.filter(|s| !s.is_empty() && pack.is_some());
    *slot = (pack, seed);
}

pub(crate) fn get() -> (Option<String>, Option<String>) {
    CHOICE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub(crate) fn set_resolved(seed: Option<u64>) {
    *RESOLVED.lock().unwrap_or_else(|e| e.into_inner()) = seed.map(|n| n.to_string());
}

pub(crate) fn resolved() -> Option<String> {
    RESOLVED.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seed_without_a_pack_is_ignored() {
        set(Some("j1850-vpw".into()), Some("5".into()));
        assert_eq!(get(), (Some("j1850-vpw".into()), Some("5".into())));
        // The built-in demo car, with a seed left over from a pack.
        set(None, Some("abc".into()));
        assert_eq!(get(), (None, None));
        set(Some(String::new()), Some("abc".into()));
        assert_eq!(get(), (None, None));
    }
}
