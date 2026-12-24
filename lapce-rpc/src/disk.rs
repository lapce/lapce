//! What is on disk under a file's name, and what a save can write over.

use serde::{Deserialize, Serialize};

/// Tells one state of a file from another. A session stores it, so what it is written as cannot
/// change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiskStamp {
    NoFile,
    /// The SHA-256 of the file's bytes, in lower case hexadecimal.
    Bytes(String),
    /// Of a file that is too large to be read at each save.
    Large {
        len: u64,
        /// Seconds and nanoseconds since 1970.
        modified: Option<(u64, u32)>,
    },
}

/// What a save can write over, beside what its text comes from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Overwrite {
    /// An app that does not say reads no refusal either.
    #[default]
    Anything,
    Nothing,
    Only(DiskStamp),
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{DiskStamp, Overwrite};
    use crate::{
        core::CoreNotification,
        proxy::{ProxyRequest, ProxyResponse},
    };

    #[test]
    fn messages_without_the_new_fields_are_read() {
        let save = json!({
            "method": "save",
            "params": { "rev": 1, "path": "/a.txt", "create_parents": true },
        });
        let ProxyRequest::Save { over, .. } = serde_json::from_value(save).unwrap()
        else {
            panic!("a save");
        };
        assert_eq!(over, Overwrite::Anything, "an older app expects no refusal");

        let saved = json!({ "method": "save_response", "params": {} });
        let saved = serde_json::from_value(saved).unwrap();
        assert!(matches!(
            saved,
            ProxyResponse::SaveResponse { on_disk: None }
        ));

        let opened = json!({
            "method": "new_buffer_response",
            "params": { "content": "text", "read_only": false },
        });
        let opened = serde_json::from_value(opened).unwrap();
        assert!(matches!(
            opened,
            ProxyResponse::NewBufferResponse {
                text_from: None,
                on_disk: true,
                ..
            }
        ));

        let changed = json!({
            "method": "open_file_changed",
            "params": { "path": "/a.txt", "content": { "change": "text" } },
        });
        let changed = serde_json::from_value(changed).unwrap();
        assert!(matches!(
            changed,
            CoreNotification::OpenFileChanged { on_disk: None, .. }
        ));
    }

    /// What an older app or proxy reads of the new messages: it looks for its own fields alone.
    #[test]
    fn the_new_fields_stand_beside_the_old_ones() {
        let save = ProxyRequest::Save {
            rev: 1,
            path: "/a.txt".into(),
            create_parents: true,
            autosave: false,
            over: Overwrite::Only(DiskStamp::NoFile),
        };
        let save = serde_json::to_value(save).unwrap();
        assert_eq!(save["method"], "save");
        assert_eq!(save["params"]["rev"], 1);
        assert_eq!(save["params"]["over"], json!({ "only": "no_file" }));
        let on_disk = Some(DiskStamp::Bytes("00ff".to_string()));
        let saved =
            serde_json::to_value(ProxyResponse::SaveResponse { on_disk }).unwrap();
        assert_eq!(saved["method"], "save_response");
        assert_eq!(saved["params"], json!({ "on_disk": { "bytes": "00ff" } }));
    }
}
