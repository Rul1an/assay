//! Test-only guard for process environment variables.
//!
//! A test that sets or removes a variable records its previous value first and restores it on
//! drop, so a value the developer or CI exported survives the test and a failing assertion cannot
//! leave the process environment changed for the tests that run after it.

use std::ffi::OsString;

pub(crate) struct EnvGuard {
    saved: Vec<(&'static str, Option<OsString>)>,
}

impl EnvGuard {
    pub(crate) fn new(keys: &[&'static str]) -> Self {
        Self {
            saved: keys
                .iter()
                .map(|key| (*key, std::env::var_os(key)))
                .collect(),
        }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (key, value) in &self.saved {
            match value {
                Some(value) => std::env::set_var(key, value),
                None => std::env::remove_var(key),
            }
        }
    }
}
