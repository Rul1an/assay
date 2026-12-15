//! Duplicate key detection for strict JSON object validation.

use std::collections::HashSet;

use super::errors::{StrictJsonError, MAX_KEYS_PER_OBJECT};

/// Tracks keys per object scope for duplicate detection.
pub(crate) struct ObjectKeyTracker {
    stack: Vec<HashSet<String>>,
}

impl ObjectKeyTracker {
    pub fn new() -> Self {
        Self { stack: Vec::new() }
    }

    pub fn enter_object(&mut self) {
        self.stack.push(HashSet::new());
    }

    pub fn push_key(&mut self, key: &str, path: &str) -> Result<(), StrictJsonError> {
        if let Some(keys) = self.stack.last_mut() {
            if keys.len() >= MAX_KEYS_PER_OBJECT {
                return Err(StrictJsonError::TooManyKeys {
                    count: keys.len() + 1,
                });
            }
            if !keys.insert(key.to_owned()) {
                return Err(StrictJsonError::DuplicateKey {
                    key: key.to_owned(),
                    path: if path.is_empty() {
                        "/".to_string()
                    } else {
                        path.to_owned()
                    },
                });
            }
        }
        Ok(())
    }

    pub fn exit_object(&mut self) {
        self.stack.pop();
    }
}
