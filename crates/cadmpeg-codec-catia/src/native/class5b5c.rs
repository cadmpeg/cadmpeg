// SPDX-License-Identifier: Apache-2.0
//! Native class-0x5b/0x5c frames and their byte-string wire projection.

use cadmpeg_ir::native::bytes::NativeBytes;

use super::wire_views::ConsolidatedFrameHeaderWire;
use crate::families::b2::records::CatiaClass5b5c;
use crate::wire::records::ConsolidatedRawFrame;
use serde::{Deserialize, Serialize};

/// Complete consolidated class-`0x5b` or class-`0x5c` source-local control record.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "Class5b5cWire")]
pub(crate) struct CatiaConsolidatedClass5b5cRecord {
    /// Stable native-record identity.
    pub(super) id: String,
    /// Complete framed record.
    pub(super) frame: ConsolidatedRawFrame<u64>,
    /// Zero-based bounded record-source ordinal.
    pub(super) source_index: u64,
    /// Logical offset within the bounded record source.
    pub(super) source_offset: u64,
    /// Record class.
    pub(super) class: CatiaClass5b5c,
}

impl CatiaConsolidatedClass5b5cRecord {
    fn byte_len(&self) -> Option<u64> {
        self.frame.byte_len()
    }
}

#[derive(Serialize, Deserialize)]
struct Class5b5cWire {
    id: String,
    #[serde(flatten)]
    header: ConsolidatedFrameHeaderWire,
    source_index: u64,
    source_offset: u64,
    byte_len: u64,
    class: CatiaClass5b5c,
    payload: NativeBytes<Vec<u8>>,
}

#[derive(Serialize)]
struct Class5b5cWireRef<'a> {
    id: &'a str,
    #[serde(flatten)]
    header: ConsolidatedFrameHeaderWire,
    source_index: u64,
    source_offset: u64,
    byte_len: u64,
    class: CatiaClass5b5c,
    payload: NativeBytes<&'a [u8]>,
}

impl Serialize for CatiaConsolidatedClass5b5cRecord {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let byte_len = self
            .byte_len()
            .ok_or_else(|| serde::ser::Error::custom("consolidated frame byte length overflow"))?;
        Class5b5cWireRef {
            id: &self.id,
            header: ConsolidatedFrameHeaderWire::from_frame(&self.frame),
            source_index: self.source_index,
            source_offset: self.source_offset,
            byte_len,
            class: self.class,
            payload: (&self.frame.payload).into(),
        }
        .serialize(serializer)
    }
}

#[cfg(test)]
impl From<CatiaConsolidatedClass5b5cRecord> for Class5b5cWire {
    fn from(record: CatiaConsolidatedClass5b5cRecord) -> Self {
        Self {
            byte_len: record.byte_len().unwrap_or(0),
            header: ConsolidatedFrameHeaderWire::from_frame(&record.frame),
            id: record.id,
            source_index: record.source_index,
            source_offset: record.source_offset,
            class: record.class,
            payload: record.frame.payload,
        }
    }
}

impl TryFrom<Class5b5cWire> for CatiaConsolidatedClass5b5cRecord {
    type Error = String;
    fn try_from(wire: Class5b5cWire) -> Result<Self, Self::Error> {
        let record = Self {
            id: wire.id,
            frame: ConsolidatedRawFrame::new(
                wire.header.byte_offset,
                wire.header.width,
                wire.header.flag,
                wire.header.header_token,
                wire.payload.into_inner(),
            )?,
            source_index: wire.source_index,
            source_offset: wire.source_offset,
            class: wire.class,
        };
        if record.byte_len() != Some(wire.byte_len) {
            return Err("class-0x5b/0x5c byte_len differs from the complete frame".to_owned());
        }
        Ok(record)
    }
}

#[cfg(test)]
mod tests {
    use super::CatiaConsolidatedClass5b5cRecord;
    use crate::families::b2::records::CatiaClass5b5c;
    use crate::wire::records::ConsolidatedFrameFlag;
    use crate::wire::records::ConsolidatedFrameWidth;
    use crate::wire::records::ConsolidatedRawFrame;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn frame_wire_preserves_byte_payload_and_checks_derived_length() {
        let record = CatiaConsolidatedClass5b5cRecord {
            id: "catia:consolidated:class5b5c-record#0".to_owned(),
            frame: ConsolidatedRawFrame::new(
                42,
                ConsolidatedFrameWidth::Two,
                ConsolidatedFrameFlag::Flag03,
                5,
                vec![0, 0, 0],
            )
            .expect("checked fixture frame"),
            source_index: 0,
            source_offset: 42,
            class: CatiaClass5b5c::Class5b,
        };
        let mut wire = json::to_value(&record).expect("serialize raw frame");
        assert_eq!(wire["byte_offset"], cadmpeg_core::json!(42));
        assert_eq!(wire["byte_len"], cadmpeg_core::json!(9));
        assert_eq!(wire["payload"], cadmpeg_core::json!("000000"));
        assert_eq!(
            json::from_value::<CatiaConsolidatedClass5b5cRecord>(wire.clone())
                .expect("load raw frame"),
            record
        );
        wire["byte_len"] = cadmpeg_core::json!(8);
        assert!(json::from_value::<CatiaConsolidatedClass5b5cRecord>(wire)
            .expect_err("reject truncated declared frame")
            .to_string()
            .contains("byte_len differs"));
    }
}
