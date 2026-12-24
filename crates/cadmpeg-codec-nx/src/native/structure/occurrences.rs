// SPDX-License-Identifier: Apache-2.0
//! Roster-owned occurrence lane admission.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::native::{NativeConvertError, NativeNamespace};
use serde::{Deserialize, Serialize, Serializer};

use super::{
    FastLoadComponentOccurrence, FastLoadComponentOccurrenceWire, OccurrenceLaneFlags,
    OccurrenceLaneForm,
};

/// Occurrences sharing one roster-level lane form.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(try_from = "Vec<FastLoadComponentOccurrenceWire>")]
pub(crate) struct FastLoadOccurrences(Option<OccurrenceLane>);

#[derive(Debug, Clone, PartialEq, Eq)]
struct OccurrenceLane {
    form: OccurrenceLaneForm,
    flags: OccurrenceLaneFlags,
    /// At least one occurrence.
    records: Vec<FastLoadComponentOccurrence>,
}

impl FastLoadOccurrences {
    pub(super) fn from_decoded(
        form: OccurrenceLaneForm,
        flags: OccurrenceLaneFlags,
        records: Vec<FastLoadComponentOccurrence>,
    ) -> Result<Self, cadmpeg_core::CodecError> {
        if records.is_empty() {
            return Err(cadmpeg_core::CodecError::malformed(
                "empty NX fast-load occurrence lane",
            ));
        }
        Ok(Self(Some(OccurrenceLane {
            form,
            flags,
            records,
        })))
    }

    pub(in crate::native) fn as_slice(&self) -> &[FastLoadComponentOccurrence] {
        self.0.as_ref().map_or(&[], |lane| lane.records.as_slice())
    }

    pub(in crate::native) fn wire_records(
        &self,
    ) -> impl Iterator<Item = FastLoadComponentOccurrenceWire> + '_ {
        self.0.iter().flat_map(|lane| {
            lane.records.iter().map(move |record| {
                FastLoadComponentOccurrenceWire::from((record, lane.form, &lane.flags))
            })
        })
    }

    pub(crate) fn from_namespace(
        ctx: &DecodeContext<'_>,
        namespace: &NativeNamespace,
    ) -> Result<Self, NativeConvertError> {
        let wire: Vec<FastLoadComponentOccurrenceWire> =
            namespace.arena_as_for_decode(ctx, "fast_load_component_occurrences")?;
        Self::from_wire(wire)
    }

    fn from_wire(wire: Vec<FastLoadComponentOccurrenceWire>) -> Result<Self, NativeConvertError> {
        let Some(first) = wire.first() else {
            return Ok(Self::default());
        };
        let form = first.occurrence_lane_form;
        let flags = first.occurrence_lane_flags.clone();
        if wire
            .iter()
            .any(|record| record.occurrence_lane_form != form)
        {
            return Err(NativeConvertError::InvalidCollection(
                "fast_load_component_occurrences.occurrence_lane_form disagrees across the roster"
                    .into(),
            ));
        }
        if wire
            .iter()
            .any(|record| record.occurrence_lane_flags != flags)
        {
            return Err(NativeConvertError::InvalidCollection(
                "fast_load_component_occurrences.occurrence_lane_flags disagrees across the roster"
                    .into(),
            ));
        }
        let mut records = Vec::new();
        for record in wire {
            records.push(
                FastLoadComponentOccurrence::try_from(record)
                    .map_err(|error| NativeConvertError::InvalidCollection(error.into()))?,
            );
        }
        Ok(Self(Some(OccurrenceLane {
            form,
            flags,
            records,
        })))
    }
}

impl TryFrom<Vec<FastLoadComponentOccurrenceWire>> for FastLoadOccurrences {
    type Error = NativeConvertError;

    fn try_from(wire: Vec<FastLoadComponentOccurrenceWire>) -> Result<Self, Self::Error> {
        Self::from_wire(wire)
    }
}

impl Serialize for FastLoadOccurrences {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.wire_records())
    }
}

impl TryFrom<&NativeNamespace> for FastLoadOccurrences {
    type Error = NativeConvertError;

    fn try_from(namespace: &NativeNamespace) -> Result<Self, Self::Error> {
        namespace
            .arena_as("fast_load_component_occurrences")?
            .try_into()
    }
}

#[cfg(test)]
mod tests;
