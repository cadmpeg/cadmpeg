// SPDX-License-Identifier: Apache-2.0
//! Pattern reference framing, fixed slots, and derived token positions.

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
    offset: usize,
    body: Body,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Body {
    Graph {
        framing: GraphFraming,
        required: [PayloadIndexToken; 9],
        terminal: Option<PayloadIndexToken>,
    },
    Instance(PayloadIndexToken),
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
        let decode = |start: usize| {
            let mut r = Reader { bytes, at: start };
            let body = match record.name() {
                "Pattern Feature" | "Pattern Geometry" => {
                    let framing = match r.byte()? {
                        0x61 => GraphFraming::Canonical,
                        0x3b => GraphFraming::Compact,
                        _ => return None,
                    };
                    let first = r.payload()?;
                    r.fixed(framing.separator())?;
                    let second = r.payload()?;
                    let third = r.payload()?;
                    r.fixed(&[framing.marker()])?;
                    let fourth = r.payload()?;
                    r.fixed(framing.separator())?;
                    let fifth = r.payload()?;
                    let sixth = r.payload()?;
                    r.fixed(framing.middle())?;
                    let seventh = r.payload()?;
                    let eighth = r.payload()?;
                    r.fixed(&TAIL_PREFIX)?;
                    let ninth = r.payload()?;
                    let terminal = if r.bytes.get(r.at) == Some(&0xff) {
                        r.byte()?;
                        None
                    } else {
                        Some(r.payload()?)
                    };
                    r.fixed(&SUFFIX)?;
                    Body::Graph {
                        framing,
                        required: [
                            first, second, third, fourth, fifth, sixth, seventh, eighth, ninth,
                        ],
                        terminal,
                    }
                }
                "Geometry Instance" => {
                    r.fixed(&INSTANCE_PREFIX)?;
                    let reference = r.payload()?;
                    r.fixed(&INSTANCE_SUFFIX)?;
                    Body::Instance(reference)
                }
                _ => return None,
            };
            Some(Self {
                offset: record.payload_offset() + start,
                body,
            })
        };
        super::unique_candidate((0..bytes.len()).filter_map(decode))
    }

    pub(crate) fn layout(&self) -> PatternPayloadReferenceLayout {
        match &self.body {
            Body::Graph {
                framing: GraphFraming::Canonical,
                ..
            } => PatternPayloadReferenceLayout::CanonicalGraph,
            Body::Graph {
                framing: GraphFraming::Compact,
                ..
            } => PatternPayloadReferenceLayout::CompactGraph,
            Body::Instance(_) => PatternPayloadReferenceLayout::GeometryInstance,
        }
    }

    pub(crate) fn into_references(self) -> Vec<PayloadObjectReference<PayloadIndexToken>> {
        match self.body {
            Body::Instance(token) => vec![PayloadObjectReference {
                offset: self.offset + INSTANCE_PREFIX.len(),
                token,
            }],
            Body::Graph {
                framing,
                required,
                terminal,
            } => {
                let mut at = self.offset + 1;
                required
                    .into_iter()
                    .chain(terminal)
                    .enumerate()
                    .map(|(ordinal, token)| {
                        at += match ordinal {
                            1 | 4 => framing.separator().len(),
                            3 => 1,
                            6 => framing.middle().len(),
                            8 => TAIL_PREFIX.len(),
                            _ => 0,
                        };
                        let offset = at;
                        at += token.raw().len();
                        PayloadObjectReference { offset, token }
                    })
                    .collect()
            }
        }
    }
}
