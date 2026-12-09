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

#[cfg(test)]
mod tests {
    use super::EnvGuard;

    #[test]
    #[serial_test::serial]
    fn guard_restores_a_set_value_and_an_absent_one() {
        let key_set = "ASSAY_REGISTRY_TEST_ENV_GUARD_SET";
        let key_absent = "ASSAY_REGISTRY_TEST_ENV_GUARD_ABSENT";
        std::env::set_var(key_set, "before");
        std::env::remove_var(key_absent);
        {
            let _guard = EnvGuard::new(&[key_set, key_absent]);
            std::env::remove_var(key_set);
            std::env::set_var(key_absent, "during");
        }
        assert_eq!(std::env::var(key_set).as_deref(), Ok("before"));
        assert!(std::env::var_os(key_absent).is_none());
        std::env::remove_var(key_set);
    }
}
