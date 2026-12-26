// SPDX-License-Identifier: Apache-2.0
//! Typed Align scope and constructor records.

use crate::records::identity::Located;
use crate::records::references::DesignClassTag;
use cadmpeg_ir::scalar::FiniteReal;
use serde::{Deserialize, Serialize};

cadmpeg_core::named_optional_field!(
    deserialize_align_construction,
    DesignAlignConstruction,
    "construction"
);
cadmpeg_core::named_optional_field!(
    deserialize_align_motion,
    super::direct_face::DesignMoveOperation,
    "motion"
);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignAlignForm {
    Compact,
    Extended,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignAlignEnvelope {
    pub form: DesignAlignForm,
    pub first_reference: Located<u32>,
    pub source_code: Located<u32>,
    pub second_reference: Located<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_align_construction"
    )]
    pub construction: Option<DesignAlignConstruction>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_align_motion"
    )]
    pub motion: Option<super::direct_face::DesignMoveOperation>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignAlignConstruction {
    pub record_index: u32,
    pub byte_offset: u64,
    pub paired_byte_offset: u64,
    pub class_tag: DesignClassTag,
    pub paired_class_tag: DesignClassTag,
    pub marked_words: [Located<u32>; 8],
    pub codes: [Located<u32>; 5],
    pub matrix_scalars: Located<[FiniteReal; 16]>,
    pub scalar: Located<FiniteReal>,
}
