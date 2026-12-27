// SPDX-License-Identifier: Apache-2.0
//! Persistent object frames with exact non-null compact identity tokens.

use crate::om::reference_index::WireLocatedCompactIndex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::native) struct DataBlockObjectFrame {
    pub(in crate::native) id: String,
    pub(super) data_block: String,
    pub(super) ordinal: u32,
    #[serde(flatten)]
    pub(in crate::native) object: WireLocatedCompactIndex<u64>,
}

#[cfg(test)]
mod tests {
    use super::DataBlockObjectFrame;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn object_frames_derive_identity_from_the_exact_non_null_token() {
        for (value, raw) in [
            (0, "\"00\""),
            (115, "\"73\""),
            (370, "\"8172\""),
            (0, "\"8000\""),
            (32511, "\"feff\""),
        ] {
            let wire = format!(
                r#"{{"id":"frame","data_block":"block","ordinal":1,"object_id":{value},"raw_object_id":{raw},"source_offset":100}}"#
            );
            let frame: DataBlockObjectFrame = serde_json::from_str(&wire).unwrap();
            assert_eq!(frame.object.atom.value(), value);
            assert_eq!(json::to_string(&frame).unwrap(), wire);
            let mut invalid = json::to_value(frame).unwrap();
            invalid["object_id"] = cadmpeg_core::json!(value + 1);
            assert!(json::from_value::<DataBlockObjectFrame>(invalid)
                .unwrap_err()
                .to_string()
                .contains("object_id/raw_object_id"));
        }
        for raw in ["\"\"", "\"ff\"", "\"80\"", "\"0000\""] {
            let wire = format!(
                r#"{{"id":"frame","data_block":"block","ordinal":1,"object_id":0,"raw_object_id":{raw},"source_offset":100}}"#
            );
            assert!(serde_json::from_str::<DataBlockObjectFrame>(&wire)
                .unwrap_err()
                .to_string()
                .contains("object_id/raw_object_id"));
        }
    }
}
