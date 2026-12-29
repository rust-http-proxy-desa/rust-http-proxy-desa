//! What the refresh mode does with an answer of the server, given what is
//! recorded (specs/010-refresh-cache-mode, data-model.md). It reads and writes
//! nothing, so every case can be tested directly.

use crate::api::NotStoredReason;
use crate::store::StoredResponse;

/// What to do with the recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Nothing is recorded: record the answer.
    Store,
    /// The answer takes the place of the recording.
    Replace,
    /// An error must not take the place of a good recording.
    Keep,
    /// `304`: the recording is still what the server has.
    NotModified,
    /// The answer cannot be recorded.
    Skip(NotStoredReason),
}

/// Decides for an answer with `status`; `current` is the recording, never an
/// edit.
pub fn decide(status: u16, current: Option<&StoredResponse>) -> Decision {
    match (status, current) {
        (206, _) => Decision::Skip(NotStoredReason::Partial),
        (304, Some(_)) => Decision::NotModified,
        (304, None) => Decision::Skip(NotStoredReason::NotModified),
        // An informational status is not a whole answer.
        (..=199, _) => Decision::Skip(NotStoredReason::Partial),
        (_, None) => Decision::Store,
        (400.., Some(stored)) if stored.response.status < 400 => Decision::Keep,
        (_, Some(_)) => Decision::Replace,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{RequestInfo, ResponseData};

    fn recorded(status: u16) -> StoredResponse {
        StoredResponse {
            schema_version: 1,
            key: "a".repeat(64),
            request: RequestInfo {
                method: "GET".into(),
                url: "http://h/x".into(),
                body_sha256: "0".repeat(64),
            },
            response: ResponseData::from_parts(status, Vec::new(), b""),
            recorded_at: None,
            edited_at: None,
            url_warning: false,
            refresh_failure: None,
        }
    }

    #[test]
    fn every_cell_of_the_table() {
        use Decision::{Keep, NotModified, Replace, Skip, Store};
        let partial = Skip(NotStoredReason::Partial);
        // (answer, nothing recorded, error recorded, good recorded)
        let table = [
            (200, Store, Replace, Replace),
            (302, Store, Replace, Replace),
            (404, Store, Replace, Keep),
            (500, Store, Replace, Keep),
            (
                304,
                Skip(NotStoredReason::NotModified),
                NotModified,
                NotModified,
            ),
            (206, partial, partial, partial),
            (101, partial, partial, partial),
        ];
        for (status, none, error, good) in table {
            assert_eq!(decide(status, None), none, "{status}");
            assert_eq!(decide(status, Some(&recorded(500))), error, "{status}");
            for stored in [200, 206, 304] {
                assert_eq!(decide(status, Some(&recorded(stored))), good, "{status}");
            }
        }
    }
}
