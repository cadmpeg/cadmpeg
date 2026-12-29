// SPDX-License-Identifier: Apache-2.0
//! Exact `EXTRACT_FACE` construction lanes with checked wire admission.

use super::collect_parameter_class_envelopes;
use crate::container::Container;
use crate::om::extract_face::{ExtractFaceEnvelope, ExtractFaceLane, PARAMETER_CLASS};
use crate::om::reference_index::FeatureReferenceToken;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::CodecError;
use serde::{Deserialize, Serialize};
use std::num::NonZeroU8;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "EnvelopeWire")]
pub(in crate::native) struct FeatureExtractFaceConstructionEnvelope {
    id: String,
    operation_label: String,
    field: ExtractFaceEnvelope,
    source_offset: u64,
}

#[derive(Deserialize)]
struct EnvelopeWire {
    id: String,
    operation_label: String,
    parameter_class_index: NonZeroU8,
    control_words: [u32; 4],
    lanes: [ExtractFaceLane; 2],
    terminal: FeatureReferenceToken,
    navigator_text: String,
    byte_len: u64,
    source_offset: u64,
}

impl TryFrom<EnvelopeWire> for FeatureExtractFaceConstructionEnvelope {
    type Error = &'static str;

    fn try_from(wire: EnvelopeWire) -> Result<Self, Self::Error> {
        let field = ExtractFaceEnvelope::new(
            wire.parameter_class_index,
            wire.control_words,
            wire.lanes,
            wire.terminal,
            wire.navigator_text,
        )?;
        if wire.byte_len != u64_from_index(field.byte_len())
            || wire.source_offset.checked_add(wire.byte_len).is_none()
        {
            return Err(
                "byte_len/source_offset must describe the complete bounded EXTRACT_FACE envelope",
            );
        }
        Ok(Self {
            id: wire.id,
            operation_label: wire.operation_label,
            field,
            source_offset: wire.source_offset,
        })
    }
}

impl Serialize for FeatureExtractFaceConstructionEnvelope {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct EnvelopeRef<'a> {
            id: &'a str,
            operation_label: &'a str,
            parameter_class_index: NonZeroU8,
            control_words: [u32; 4],
            lanes: &'a [ExtractFaceLane; 2],
            terminal: &'a FeatureReferenceToken,
            navigator_text: &'a str,
            byte_len: u64,
            source_offset: u64,
        }
        EnvelopeRef {
            id: &self.id,
            operation_label: &self.operation_label,
            parameter_class_index: self.field.parameter_class_index,
            control_words: self.field.control_words,
            lanes: &self.field.lanes,
            terminal: &self.field.terminal,
            navigator_text: self.field.navigator_text(),
            byte_len: u64_from_index(self.field.byte_len()),
            source_offset: self.source_offset,
        }
        .serialize(serializer)
    }
}

pub(in crate::native) fn feature_extract_face_construction_envelopes(
    container: &Container,
) -> Result<Vec<FeatureExtractFaceConstructionEnvelope>, CodecError> {
    collect_parameter_class_envelopes(
        container,
        "extract-face-construction-envelope",
        PARAMETER_CLASS,
        |payload| {
            let field = ExtractFaceEnvelope::read(payload)?;
            let class_index = field.parameter_class_index;
            let byte_len = field.byte_len();
            Some((field, class_index, byte_len))
        },
        |id, operation_label, field, source_offset| FeatureExtractFaceConstructionEnvelope {
            id,
            operation_label,
            field,
            source_offset,
        },
    )
}

#[cfg(test)]
mod tests;
