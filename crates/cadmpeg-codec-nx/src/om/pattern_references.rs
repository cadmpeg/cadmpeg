// SPDX-License-Identifier: Apache-2.0
//! Pattern reference framing, fixed slots, and derived token positions.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::core_reader::Reader;
use super::operation_record::OperationPayload;
use super::reference_index::PayloadIndexToken;
use super::PayloadObjectReference;

/// Byte layout selected by a pattern construction-reference field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PatternPayloadReferenceLayout {
    /// The `61`/`ff 00 ff 01`/`ff 62` graph framing.
    CanonicalGraph,
    /// The `3b`/`ff 00 01`/`ff 3c` graph framing.
    CompactGraph,
    /// The one-reference `Geometry Instance` framing.
    GeometryInstance,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PatternReferences {
    layout: PatternPayloadReferenceLayout,
    references: Vec<PayloadObjectReference<PayloadIndexToken>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GraphFraming {
    Canonical,
    Compact,
}

impl GraphFraming {
    fn marker(self) -> u8 {
        match self {
            Self::Canonical => 0x61,
            Self::Compact => 0x3b,
        }
    }
    fn separator(self) -> &'static [u8] {
        match self {
            Self::Canonical => &[0xff, 0, 0xff, 1],
            Self::Compact => &[0xff, 0, 1],
        }
    }
    fn middle(self) -> &'static [u8] {
        match self {
            Self::Canonical => &[0xff, 0x62],
            Self::Compact => &[0xff, 0x3c],
        }
    }
}

const TAIL_PREFIX: [u8; 4] = [0xff, 0, 0, 1];
const SUFFIX: [u8; 3] = [0xff, 0xff, 1];
const INSTANCE_PREFIX: [u8; 3] = [0, 0xff, 0xff];
const INSTANCE_SUFFIX: [u8; 17] = [
    1, 2, 0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 1, 2,
];

impl PatternReferences {
    pub(crate) fn read(record: OperationPayload<'_>) -> Option<Self> {
        let bytes = record.payload();
        let origin = record.payload_offset();
        let read_ref = |r: &mut Reader<'_>,
                        references: &mut Vec<PayloadObjectReference<PayloadIndexToken>>|
         -> Option<()> {
            let at = r.at;
            let token = r.payload()?;
            let offset = origin.checked_add(at)?;
            references.push(PayloadObjectReference { offset, token });
            Some(())
        };
        let decode = |start: usize| {
            let mut r = Reader { bytes, at: start };
            let mut references = Vec::new();
            let layout = match record.name() {
                "Pattern Feature" | "Pattern Geometry" => {
                    let framing = match r.byte()? {
                        0x61 => GraphFraming::Canonical,
                        0x3b => GraphFraming::Compact,
                        _ => return None,
                    };
                    read_ref(&mut r, &mut references)?;
                    r.fixed(framing.separator())?;
                    read_ref(&mut r, &mut references)?;
                    read_ref(&mut r, &mut references)?;
                    r.fixed(&[framing.marker()])?;
                    read_ref(&mut r, &mut references)?;
                    r.fixed(framing.separator())?;
                    read_ref(&mut r, &mut references)?;
                    read_ref(&mut r, &mut references)?;
                    r.fixed(framing.middle())?;
                    read_ref(&mut r, &mut references)?;
                    read_ref(&mut r, &mut references)?;
                    r.fixed(&TAIL_PREFIX)?;
                    read_ref(&mut r, &mut references)?;
                    if r.bytes.get(r.at) == Some(&0xff) {
                        r.byte()?;
                    } else {
                        read_ref(&mut r, &mut references)?;
                    }
                    r.fixed(&SUFFIX)?;
                    match framing {
                        GraphFraming::Canonical => PatternPayloadReferenceLayout::CanonicalGraph,
                        GraphFraming::Compact => PatternPayloadReferenceLayout::CompactGraph,
                    }
                }
                "Geometry Instance" => {
                    r.fixed(&INSTANCE_PREFIX)?;
                    read_ref(&mut r, &mut references)?;
                    r.fixed(&INSTANCE_SUFFIX)?;
                    PatternPayloadReferenceLayout::GeometryInstance
                }
                _ => return None,
            };
            Some(Self { layout, references })
        };
        super::unique_candidate((0..bytes.len()).filter_map(decode))
    }

    pub(crate) fn layout(&self) -> PatternPayloadReferenceLayout {
        self.layout
    }

    pub(crate) fn into_references(self) -> Vec<PayloadObjectReference<PayloadIndexToken>> {
        self.references
    }
}
