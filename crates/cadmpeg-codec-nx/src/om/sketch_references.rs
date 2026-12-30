// SPDX-License-Identifier: Apache-2.0
//! Sketch reference counts and positions with a distinguished terminal reference.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::operation_record::OperationPayload;
use super::reference_index::ReferenceIndexToken;
use super::PayloadObjectReference;
use std::num::NonZeroU8;

#[derive(Debug, Clone, PartialEq, Eq)]
enum References {
    Implicit(PayloadObjectReference),
    Explicit {
        count: NonZeroU8,
        references: Vec<PayloadObjectReference>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SketchReferenceCount {
    Implicit,
    Declared(NonZeroU8),
}

impl SketchReferenceCount {
    pub(crate) fn effective(self) -> NonZeroU8 {
        match self {
            Self::Implicit => NonZeroU8::MIN,
            Self::Declared(count) => count,
        }
    }

    fn count_byte(self) -> u8 {
        match self {
            Self::Implicit => 0,
            Self::Declared(count) => count.get(),
        }
    }

    pub(crate) fn from_count_byte(value: u8) -> Self {
        match NonZeroU8::new(value) {
            None => Self::Implicit,
            Some(count) => Self::Declared(count),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SketchReferenceField(References);

impl SketchReferenceField {
    pub(super) fn read(record: OperationPayload<'_>, start: usize) -> Option<Self> {
        let bytes = record.payload().get(start..)?;
        let source_offset = record.payload_offset().checked_add(start)?;
        let (count, mut at): (_, usize) = match *bytes.get(2)? {
            0 => (None, 3),
            1 => (Some(NonZeroU8::new(*bytes.get(3)?)?), 4),
            _ => return None,
        };
        let leading_count = match count {
            None => 0_usize,
            Some(count) => usize::from(count.get().checked_sub(1_u8)?),
        };
        let mut references = Vec::new();
        for _ in 0..leading_count {
            let token = ReferenceIndexToken::read_payload(bytes.get(at..)?)?;
            let width = token.raw().len();
            references.push(PayloadObjectReference {
                offset: source_offset.checked_add(at)?,
                token,
            });
            at = at.checked_add(width)?;
        }
        let sep_end = at.checked_add(2_usize)?;
        (bytes.get(at..sep_end) == Some(&[0, 0])).then_some(())?;
        at = sep_end;
        let token = ReferenceIndexToken::read_payload(bytes.get(at..)?)?;
        let width = token.raw().len();
        let terminal = PayloadObjectReference {
            offset: source_offset.checked_add(at)?,
            token,
        };
        at = at.checked_add(width)?;
        let end = at.checked_add(4_usize)?;
        (bytes.get(at..end) == Some(&[1, 0, 0, 0])).then_some(())?;
        Some(Self(match count {
            None => References::Implicit(terminal),
            Some(count) => {
                references.push(terminal);
                References::Explicit { count, references }
            }
        }))
    }

    pub(super) fn declared_count(&self) -> SketchReferenceCount {
        match &self.0 {
            References::Implicit(_) => SketchReferenceCount::Implicit,
            References::Explicit { count, .. } => SketchReferenceCount::Declared(*count),
        }
    }

    pub(crate) fn into_positioned(
        self,
    ) -> impl Iterator<Item = (SketchReferencePosition, PayloadObjectReference)> {
        let declared_count = self.declared_count();
        let references = match self.0 {
            References::Implicit(terminal) => vec![terminal],
            References::Explicit { references, .. } => references,
        };
        references
            .into_iter()
            .zip(0u8..=u8::MAX)
            .map(move |(reference, ordinal)| {
                (
                    SketchReferencePosition {
                        declared_count,
                        ordinal,
                    },
                    reference,
                )
            })
    }
}

/// A position within the effective count; terminal status follows from its position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "PositionWire", into = "PositionWire")]
pub(crate) struct SketchReferencePosition {
    declared_count: SketchReferenceCount,
    ordinal: u8,
}

impl SketchReferencePosition {
    pub(crate) fn new(
        declared_count: SketchReferenceCount,
        ordinal: u32,
    ) -> Result<Self, &'static str> {
        if ordinal >= u32::from(declared_count.effective().get()) {
            return Err(
                "ordinal/declared_count: ordinal must be within the effective reference count",
            );
        }
        let ordinal = u8::try_from(ordinal).map_err(|_| {
            "ordinal/declared_count: ordinal must be within the effective reference count"
        })?;
        Ok(Self {
            declared_count,
            ordinal,
        })
    }
    pub(crate) fn ordinal(self) -> u32 {
        u32::from(self.ordinal)
    }
    pub(crate) fn declared_count(self) -> SketchReferenceCount {
        self.declared_count
    }
    fn terminal(self) -> bool {
        self.declared_count
            .effective()
            .get()
            .checked_sub(1_u8)
            .is_some_and(|last| self.ordinal == last)
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct PositionWire {
    ordinal: u32,
    declared_count: u8,
    terminal: bool,
}

impl From<SketchReferencePosition> for PositionWire {
    fn from(position: SketchReferencePosition) -> Self {
        Self {
            ordinal: position.ordinal(),
            declared_count: position.declared_count().count_byte(),
            terminal: position.terminal(),
        }
    }
}

impl TryFrom<PositionWire> for SketchReferencePosition {
    type Error = &'static str;
    fn try_from(wire: PositionWire) -> Result<Self, Self::Error> {
        let position = Self::new(
            SketchReferenceCount::from_count_byte(wire.declared_count),
            wire.ordinal,
        )?;
        if wire.terminal != position.terminal() {
            return Err("terminal: must match ordinal within declared_count");
        }
        Ok(position)
    }
}

#[cfg(test)]
mod tests {
    use super::{SketchReferenceCount, SketchReferencePosition};
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn sketch_position_wire_rejects_out_of_range_ordinals_and_wrong_terminals() {
        for (count, ordinal, terminal) in [
            (0, 0, true),
            (1, 0, true),
            (2, 0, false),
            (2, 1, true),
            (255, 254, true),
        ] {
            let wire = format!(
                r#"{{"ordinal":{ordinal},"declared_count":{count},"terminal":{terminal}}}"#
            );
            let position: SketchReferencePosition = serde_json::from_str(&wire).unwrap();
            assert_eq!(json::to_string(&position).unwrap(), wire);
            let mut invalid = json::to_value(position).unwrap();
            invalid["terminal"] = cadmpeg_core::json!(!terminal);
            assert!(json::from_value::<SketchReferencePosition>(invalid)
                .unwrap_err()
                .to_string()
                .contains("terminal"));
            for ordinal in [
                u32::from(
                    SketchReferenceCount::from_count_byte(count)
                        .effective()
                        .get(),
                ),
                u32::MAX,
            ] {
                assert!(SketchReferencePosition::new(
                    SketchReferenceCount::from_count_byte(count),
                    ordinal
                )
                .unwrap_err()
                .contains("ordinal"));
            }
        }
    }
}
