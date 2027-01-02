// SPDX-License-Identifier: Apache-2.0
//! Class-offset words of `PmDc` and `PmBRep` records in segment major
//! versions 10, 11, 12, and 13.
//!
//! In these versions each class layer of a record stores a u32 word
//! whose value is its own payload offset. The words occupy fixed positions of
//! each record type. Without the words, the records of the types in
//! [`LAYOUTS`] have the grammar of segment major version 15. Section 12 of
//! `docs/formats/inventor.md` states the positions.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

pub(crate) const fn stores_class_offsets(version: u8) -> bool {
    matches!(version, 10..=13)
}

struct ClassOffsetLayout {
    type_id: [u8; 16],
    versions: &'static [u8],
    leading: &'static [usize],
    trailing: &'static [usize],
}

pub(crate) const fn type_id(hex: &str) -> [u8; 16] {
    let mut digits = hex.as_bytes();
    let mut value = 0_u128;
    let mut index = 0_u8;
    while index < 16 {
        let [hi, lo, rest @ ..] = digits else {
            break;
        };
        let byte = (nibble(*hi) << 4) | nibble(*lo);
        let Some(shifted) = value.checked_shl(8) else {
            break;
        };
        // endian-exception: reconstructed-scalar
        value = shifted | u128::from_be_bytes([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, byte]);
        digits = rest;
        let Some(next) = index.checked_add(1) else {
            break;
        };
        index = next;
    }
    let Some(remaining) = 16_u8.checked_sub(index) else {
        return value.to_be_bytes();
    };
    // endian-exception: reconstructed-scalar
    let Some(bits) = u32::from_be_bytes([0, 0, 0, remaining]).checked_mul(8) else {
        return value.to_be_bytes();
    };
    match value.checked_shl(bits) {
        Some(aligned) => aligned.to_be_bytes(),
        None => [0_u8; 16],
    }
}

const fn nibble(digit: u8) -> u8 {
    match digit {
        b'0'..=b'9' => match digit.checked_sub(b'0') {
            Some(value) => value,
            None => 0,
        },
        b'a'..=b'f' => match digit.checked_sub(b'a') {
            Some(value) => match value.checked_add(10) {
                Some(n) => n,
                None => 0,
            },
            None => 0,
        },
        _ => 0,
    }
}

const BOTH: &[u8] = &[10, 12, 13];
const BOTH_11: &[u8] = &[10, 11, 12, 13];
/// Rows whose word positions hold in versions 10 and 13 but have no evidence
/// in version 12.
const BOTH_NO_12: &[u8] = &[10, 13];
const V10: &[u8] = &[10];
const V10_V12: &[u8] = &[10, 12];
const V11_V12: &[u8] = &[11, 12];
const V12_V13: &[u8] = &[12, 13];
const V13: &[u8] = &[13];

const HEADER: [usize; 2] = [6, 18];

const ENUMERATION: &[usize] = &[HEADER[0], HEADER[1], 30, 34, 38, 46];

const PROPERTY: &[usize] = &[HEADER[0], HEADER[1], 30, 34, 38];

const SKETCH: &[usize] = &[HEADER[0], HEADER[1], 30, 38, 42, 46];

const SKETCH_ENTITY: &[usize] = &[HEADER[0], HEADER[1], 30, 34, 38, 46, 54];

const CONSTRAINT: &[usize] = &[HEADER[0], HEADER[1], 30, 38, 46, 50];

const EXPRESSION: &[usize] = &[6, 14];
const UNARY_EXPRESSION: &[usize] = &[6, 14, 22];
const BINARY_EXPRESSION: &[usize] = &[6, 14, 22, 30];

const fn layout_id(
    type_id: [u8; 16],
    versions: &'static [u8],
    leading: &'static [usize],
    trailing: &'static [usize],
) -> ClassOffsetLayout {
    ClassOffsetLayout {
        type_id,
        versions,
        leading,
        trailing,
    }
}

pub(crate) const ANGLE_TYPE: [u8; 16] = [
    0x10, 0x0a, 0x0d, 0x59, 0xd1, 0x11, 0xca, 0xe6, 0x80, 0x00, 0x6f, 0xb1, 0xe1, 0x35, 0x54, 0xc7,
];
pub(crate) const AUXILIARY_ENUM_TYPE: [u8; 16] = [
    0x73, 0x39, 0xfd, 0xce, 0x7a, 0x4e, 0x40, 0x11, 0xbe, 0xe3, 0x43, 0x89, 0x79, 0x08, 0xba, 0x92,
];
pub(crate) const BOUNDARY_PATCH_TYPE: [u8; 16] = [
    0x91, 0x73, 0x94, 0x22, 0xd1, 0x11, 0x07, 0xcf, 0x00, 0x08, 0x35, 0xbd, 0x06, 0x63, 0xdc, 0x09,
];
pub(crate) const CENTERS_TYPE: [u8; 16] = [
    0xb1, 0x22, 0x65, 0x93, 0xd2, 0x11, 0x53, 0x59, 0xa0, 0x00, 0x21, 0x80, 0x36, 0x03, 0xc8, 0xc9,
];
pub(crate) const CHAMFER_TYPE: [u8; 16] = [
    0x32, 0x00, 0xaa, 0x7d, 0xd2, 0x11, 0x2b, 0x83, 0x60, 0x00, 0xf3, 0xa8, 0x9d, 0xcc, 0xef, 0xb0,
];
pub(crate) const CIRCLE_CENTER_TYPE: [u8; 16] = [
    0x00, 0x8c, 0x10, 0xe1, 0xd1, 0x11, 0x02, 0xe6, 0x80, 0x00, 0x6d, 0xb1, 0xe1, 0x35, 0x54, 0xc7,
];
pub(crate) const DEGREE_TYPE: [u8; 16] = [
    0xf0, 0xcd, 0x30, 0x5c, 0xd2, 0x11, 0x3f, 0x0d, 0x60, 0x00, 0x6a, 0xb7, 0x60, 0xfe, 0xc3, 0xb0,
];
pub(crate) const DIAMETER_TYPE: [u8; 16] = [
    0xe0, 0x96, 0xdf, 0x74, 0xd1, 0x11, 0x69, 0xe0, 0x80, 0x00, 0x66, 0xb1, 0xe1, 0x35, 0x54, 0xc7,
];
pub(crate) const DIMENSIONLESS_TYPE: [u8; 16] = [
    0x23, 0x00, 0x9d, 0x5f, 0xd2, 0x11, 0x8e, 0x09, 0xc0, 0x00, 0x5a, 0x9a, 0x23, 0x78, 0xd0, 0x4f,
];
pub(crate) const DIMENSION_TYPE: [u8; 16] = [
    0xb1, 0x37, 0x77, 0x79, 0xd2, 0x11, 0x67, 0x94, 0xa0, 0x00, 0x49, 0x80, 0x36, 0x03, 0xc8, 0xc9,
];
pub(crate) const DISTANCE_TYPE: [u8; 16] = [
    0x58, 0x85, 0x05, 0x11, 0xd2, 0x11, 0xe3, 0x95, 0x60, 0x00, 0x0c, 0xb3, 0x89, 0x32, 0xed, 0xb0,
];
pub(crate) const EDGE_ITEM_TYPE: [u8; 16] = [
    0x82, 0x69, 0x5c, 0x37, 0xd1, 0x11, 0x51, 0x6b, 0x00, 0x08, 0xa1, 0xba, 0x32, 0xa3, 0xdc, 0x09,
];
pub(crate) const END_OF_FEATURES_TYPE: [u8; 16] = [
    0x24, 0xfd, 0x41, 0x8f, 0xd2, 0x11, 0xac, 0x6e, 0x00, 0x08, 0x2a, 0xab, 0x32, 0xa3, 0xdc, 0x09,
];
pub(crate) const EQUAL_DISTANCE_TYPE: [u8; 16] = [
    0xbc, 0x14, 0x4b, 0x4e, 0xd2, 0x11, 0xfe, 0xa4, 0x60, 0x00, 0x10, 0xb3, 0x89, 0x32, 0xed, 0xb0,
];
pub(crate) const EQUAL_LENGTH_TYPE: [u8; 16] = [
    0xe0, 0xc2, 0x81, 0xc6, 0xd1, 0x11, 0x10, 0xe6, 0x80, 0x00, 0x6e, 0xb1, 0xe1, 0x35, 0x54, 0xc7,
];
pub(crate) const EQUAL_RADIUS_TYPE: [u8; 16] = [
    0xd0, 0x7d, 0x2c, 0x44, 0xd1, 0x11, 0x89, 0xe6, 0x80, 0x00, 0x6f, 0xb1, 0xe1, 0x35, 0x54, 0xc7,
];
pub(crate) const EXTENT_TYPE: [u8; 16] = [
    0x29, 0x7d, 0x63, 0x92, 0xd1, 0x11, 0x3c, 0xb9, 0x00, 0x08, 0x31, 0xbd, 0x06, 0x63, 0xdc, 0x09,
];
pub(crate) const FACE_ITEM_TYPE: [u8; 16] = [
    0xcc, 0xb5, 0x9f, 0x50, 0xd1, 0x11, 0x4f, 0x6b, 0x00, 0x08, 0xa1, 0xba, 0x32, 0xa3, 0xdc, 0x09,
];
pub(crate) const FEATURE_DIMENSIONS_TYPE: [u8; 16] = [
    0x71, 0xf2, 0x3e, 0xd8, 0xd2, 0x11, 0x50, 0x94, 0xa0, 0x00, 0x49, 0x80, 0x36, 0x03, 0xc8, 0xc9,
];
pub(crate) const FEATURE_LABEL_TYPE: [u8; 16] = [
    0x2b, 0xa4, 0x48, 0x2b, 0xd2, 0x11, 0x58, 0x64, 0x60, 0x00, 0x74, 0xb7, 0x9b, 0x49, 0xeb, 0xb0,
];
pub(crate) const FILLET_EDGE_SELECTION_TYPE: [u8; 16] = [
    0x4a, 0x37, 0x49, 0x49, 0xd2, 0x11, 0x00, 0x1d, 0x00, 0x08, 0x3b, 0xab, 0x1b, 0x14, 0xdc, 0x09,
];
pub(crate) const FILLET_EDGE_SETS_TYPE: [u8; 16] = [
    0xda, 0xe9, 0x48, 0x1b, 0xd2, 0x11, 0xdc, 0x2c, 0x00, 0x08, 0x3e, 0xab, 0x1b, 0x14, 0xdc, 0x09,
];
pub(crate) const FILLET_EDGE_SET_TYPE: [u8; 16] = [
    0x16, 0x41, 0xd6, 0xaa, 0xd2, 0x11, 0xdb, 0x2c, 0x00, 0x08, 0x3e, 0xab, 0x1b, 0x14, 0xdc, 0x09,
];
pub(crate) const FILLET_TYPE: [u8; 16] = [
    0x27, 0x88, 0xf2, 0x78, 0xc5, 0x4d, 0xd7, 0xbe, 0x43, 0x13, 0xb3, 0x98, 0x60, 0x39, 0xb5, 0x2e,
];
pub(crate) const FIX_TYPE: [u8; 16] = [
    0xb0, 0x7b, 0x17, 0x0f, 0xd1, 0x11, 0x96, 0xe6, 0x80, 0x00, 0x6f, 0xb1, 0xe1, 0x35, 0x54, 0xc7,
];
pub(crate) const HOLE_TYPE: [u8; 16] = [
    0x11, 0x7c, 0xcd, 0x43, 0xd2, 0x11, 0x96, 0x58, 0xa0, 0x00, 0x21, 0x80, 0x36, 0x03, 0xc8, 0xc9,
];
pub(crate) const HORIZONTAL_DISTANCE_TYPE: [u8; 16] = [
    0x00, 0xc0, 0xac, 0x00, 0xd1, 0x11, 0x5f, 0xe0, 0x80, 0x00, 0x66, 0xb1, 0xe1, 0x35, 0x54, 0xc7,
];
pub(crate) const KERNEL_ENTITY_LINK_TYPE: [u8; 16] = [
    0x21, 0x75, 0x0f, 0xcc, 0xd1, 0x11, 0x27, 0x80, 0xe3, 0x86, 0x19, 0x96, 0x22, 0x59, 0x01, 0x7a,
];
pub(crate) const MILLIMETRE_TYPE: [u8; 16] = [
    0xbc, 0x20, 0x41, 0x62, 0xd2, 0x11, 0x9b, 0x0b, 0x60, 0x00, 0x6a, 0xb7, 0x60, 0xfe, 0xc3, 0xb0,
];
pub(crate) const PARAMETER_UNIT_TYPE: [u8; 16] = [
    0xfd, 0x79, 0xa7, 0xf8, 0xd2, 0x11, 0x8f, 0x09, 0xc0, 0x00, 0x5a, 0x9a, 0x23, 0x78, 0xd0, 0x4f,
];
pub(crate) const PART_OPERATION_TYPE: [u8; 16] = [
    0x28, 0xbe, 0x9a, 0x72, 0xd1, 0x11, 0x44, 0x09, 0x00, 0x08, 0x4e, 0xba, 0x32, 0xa3, 0xdc, 0x09,
];
pub(crate) const PLACEMENT_TYPE: [u8; 16] = [
    0x2c, 0x92, 0x56, 0x72, 0x4d, 0x4d, 0x6d, 0x70, 0x94, 0x27, 0xfd, 0x96, 0x4d, 0x84, 0xdf, 0x16,
];
pub(crate) const POLYGON_RELATION_TYPE: [u8; 16] = [
    0x1f, 0x89, 0xdb, 0xfb, 0xd8, 0x47, 0x78, 0xb6, 0xb0, 0x96, 0x72, 0x85, 0xc7, 0xec, 0x8b, 0xb9,
];
pub(crate) const POLYGON_TYPE: [u8; 16] = [
    0x38, 0x48, 0x53, 0x52, 0x9f, 0x44, 0x52, 0x55, 0xe1, 0xe1, 0xda, 0xb4, 0x10, 0xeb, 0x06, 0xc4,
];
pub(crate) const PROFILE_SELECTION_TYPE: [u8; 16] = [
    0x3b, 0x24, 0x77, 0xa4, 0xd1, 0x11, 0x8f, 0x96, 0x00, 0x08, 0x26, 0xbd, 0x06, 0x63, 0xdc, 0x09,
];
pub(crate) const RADIUS_TYPE: [u8; 16] = [
    0x00, 0xb7, 0x1b, 0x67, 0xd1, 0x11, 0x68, 0xe0, 0x80, 0x00, 0x66, 0xb1, 0xe1, 0x35, 0x54, 0xc7,
];
pub(crate) const RDX_VARIABLE_TYPE: [u8; 16] = [
    0xdf, 0xd5, 0x1d, 0xbb, 0xd1, 0x11, 0x6e, 0x72, 0x00, 0x08, 0x17, 0xbd, 0x06, 0x63, 0xdc, 0x09,
];
pub(crate) const SECOND_DEGREE_TYPE: [u8; 16] = [
    0xf6, 0xcd, 0x30, 0x5c, 0xd2, 0x11, 0x3f, 0x0d, 0x60, 0x00, 0x6a, 0xb7, 0x60, 0xfe, 0xc3, 0xb0,
];
pub(crate) const SPLIT_BOOLEAN_TYPE: [u8; 16] = [
    0x9f, 0x8f, 0x2a, 0x40, 0xd2, 0x11, 0x20, 0xe6, 0x60, 0x00, 0xaa, 0xab, 0xc8, 0x43, 0x3c, 0xb0,
];
pub(crate) const SYMMETRIC_TYPE: [u8; 16] = [
    0x10, 0x7c, 0xdd, 0x0d, 0xd1, 0x11, 0x9c, 0xe6, 0x80, 0x00, 0x6f, 0xb1, 0xe1, 0x35, 0x54, 0xc7,
];
pub(crate) const UNITLESS_TYPE: [u8; 16] = [
    0x22, 0x00, 0x9d, 0x5f, 0xd2, 0x11, 0x8e, 0x09, 0xc0, 0x00, 0x5a, 0x9a, 0x23, 0x78, 0xd0, 0x4f,
];
pub(crate) const VERTICAL_DISTANCE_TYPE: [u8; 16] = [
    0x40, 0xff, 0x83, 0x36, 0xd1, 0x11, 0x5f, 0xe0, 0x80, 0x00, 0x66, 0xb1, 0xe1, 0x35, 0x54, 0xc7,
];
pub(crate) const WORK_AXIS_TYPE: [u8; 16] = [
    0x89, 0x6c, 0xf0, 0x8e, 0xd1, 0x11, 0x3c, 0x04, 0x60, 0x00, 0x7c, 0xb8, 0x01, 0xf3, 0x1b, 0xb0,
];

const fn layout(
    hex: &str,
    versions: &'static [u8],
    leading: &'static [usize],
    trailing: &'static [usize],
) -> ClassOffsetLayout {
    ClassOffsetLayout {
        type_id: type_id(hex),
        versions,
        leading,
        trailing,
    }
}

/// The record types whose payloads, without their class-offset words, have
/// the segment-major-15 grammar.
const LAYOUTS: &[ClassOffsetLayout] = &[
    // Feature: content header, three layer words before `state`, and one word
    // before the final u32.
    layout(
        "914d8790d011f8d10008cabc0663dc09",
        BOTH_11,
        &[6, 18, 30, 38, 42],
        &[8],
    ),
    // Feature label: after `header_id`, after `values`, and after `next`.
    layout_id(FEATURE_LABEL_TYPE, BOTH_11, &[6, 18, 34], &[]),
    // End of features.
    layout_id(END_OF_FEATURES_TYPE, BOTH_11, &[6, 18, 30, 38, 42], &[]),
    // Enumeration properties: part operation, extent, hole form, chamfer
    // form, auxiliary enumeration, fillet edge selection, fillet form.
    layout_id(PART_OPERATION_TYPE, BOTH, ENUMERATION, &[]),
    layout_id(EXTENT_TYPE, BOTH, ENUMERATION, &[]),
    layout_id(HOLE_TYPE, BOTH, ENUMERATION, &[]),
    layout_id(CHAMFER_TYPE, BOTH, ENUMERATION, &[]),
    layout_id(AUXILIARY_ENUM_TYPE, BOTH, ENUMERATION, &[]),
    layout_id(FILLET_EDGE_SELECTION_TYPE, BOTH, ENUMERATION, &[]),
    layout_id(FILLET_TYPE, V12_V13, ENUMERATION, &[]),
    // Body-reference property.
    layout(
        "474d8790d011f8d10008cabc0663dc09",
        BOTH_11,
        &[6, 18, 30, 34],
        &[],
    ),
    // Work plane, work axis, work point.
    layout(
        "42df52ced011d0d20008ccbc0663dc09",
        BOTH_11,
        &[6, 18, 30, 34, 38, 46, 58, 62],
        &[],
    ),
    layout_id(
        WORK_AXIS_TYPE,
        BOTH_11,
        &[6, 18, 30, 34, 38, 46, 58, 70],
        &[],
    ),
    layout(
        "3edf52ced011d0d20008ccbc0663dc09",
        BOTH_11,
        &[6, 18, 30, 34, 38, 46, 58],
        &[],
    ),
    // Fillet edge sets, edge collection, edge item, face item.
    layout_id(FILLET_EDGE_SET_TYPE, BOTH, &[6, 18, 30, 34, 38], &[]),
    layout_id(FILLET_EDGE_SETS_TYPE, BOTH, &[6, 18, 30, 34, 38], &[]),
    layout_id(EDGE_ITEM_TYPE, BOTH, &[6, 18, 30, 34, 38], &[]),
    layout_id(FACE_ITEM_TYPE, BOTH, &[6, 18, 30, 34, 38], &[]),
    // Kernel-entity link: one word after `header_id`.
    layout_id(KERNEL_ENTITY_LINK_TYPE, BOTH_11, &[6], &[]),
    // Base units: millimetre, inch, degree, grad.
    layout_id(MILLIMETRE_TYPE, BOTH, &[6, 10, 30, 34], &[]),
    layout(
        "f679a7f8d2118f09c0005a9a2378d04f",
        BOTH_NO_12,
        &[6, 10, 30, 34],
        &[],
    ),
    layout_id(DEGREE_TYPE, BOTH, &[6, 10, 30, 34], &[]),
    layout_id(SECOND_DEGREE_TYPE, BOTH, &[6, 10, 30, 34], &[]),
    // Dimensionless base unit: the base-unit word positions.
    layout_id(DIMENSIONLESS_TYPE, V10_V12, &[6, 10, 30, 34], &[]),
    // Unitless base unit: no word after `factor`.
    layout_id(UNITLESS_TYPE, V10_V12, &[6, 10, 30], &[]),
    // Unit definition: after `header_id` and after the numerator array marker.
    layout_id(PARAMETER_UNIT_TYPE, BOTH, &[6, 10], &[]),
    // Parameter: three layer words before `name`, and one word after `name`.
    layout("264d8790d011f8d10008cabc0663dc09", BOTH, PROPERTY, &[32]),
    // Boolean property.
    layout("284d8790d011f8d10008cabc0663dc09", BOTH, PROPERTY, &[]),
    // Boundary patch and feature dimensions.
    layout_id(BOUNDARY_PATCH_TYPE, BOTH, PROPERTY, &[]),
    layout_id(FEATURE_DIMENSIONS_TYPE, BOTH, &[6, 18, 30, 34], &[]),
    // Direction: one word before the vector.
    layout(
        "40df52ced011d0d20008ccbc0663dc09",
        BOTH,
        &[6, 18, 30, 34, 38, 46],
        &[28],
    ),
    // RDx variable: one word after `name`.
    layout_id(RDX_VARIABLE_TYPE, BOTH_11, PROPERTY, &[12]),
    // Value and parameter-reference expressions.
    layout("047aa7f8d2118f09c0005a9a2378d04f", BOTH, EXPRESSION, &[]),
    layout("057aa7f8d2118f09c0005a9a2378d04f", V10_V12, EXPRESSION, &[]),
    // Unary minus, multiplication and division expressions.
    layout(
        "0c7aa7f8d2118f09c0005a9a2378d04f",
        V10_V12,
        UNARY_EXPRESSION,
        &[],
    ),
    layout(
        "087aa7f8d2118f09c0005a9a2378d04f",
        V10_V12,
        BINARY_EXPRESSION,
        &[],
    ),
    layout(
        "097aa7f8d2118f09c0005a9a2378d04f",
        V10_V12,
        BINARY_EXPRESSION,
        &[],
    ),
    // Model root and parameter table. The segment-major-10 model root has its
    // own field layout after the words are removed, and so has the
    // segment-major-12 model root, whose trailing word distances differ.
    layout(
        "164d8790d011f8d10008cabc0663dc09",
        V13,
        &[6, 18],
        &[106, 94, 74, 50],
    ),
    layout(
        "164d8790d011f8d10008cabc0663dc09",
        V11_V12,
        &[6, 18],
        &[170, 162, 142, 54],
    ),
    layout(
        "164d8790d011f8d10008cabc0663dc09",
        V10,
        &[6, 18],
        &[170, 162, 142, 50],
    ),
    // Planar sketch: three layer words before `count_value`, and one word
    // before the transform reference.
    layout("114d8790d011f8d10008cabc0663dc09", BOTH, SKETCH, &[20]),
    // Sketch transform.
    layout(
        "184d8790d011f8d10008cabc0663dc09",
        BOTH,
        &[6, 18, 30, 34],
        &[],
    ),
    // Planar point, line, and circle: words around `entity_flags` and the
    // sketch reference. A line stores one word before its carrier vectors,
    // and a circle one word before its center reference.
    layout("35df52ced011d0d20008ccbc0663dc09", BOTH, SKETCH_ENTITY, &[]),
    layout(
        "3adf52ced011d0d20008ccbc0663dc09",
        BOTH,
        SKETCH_ENTITY,
        &[36],
    ),
    layout(
        "3bdf52ced011d0d20008ccbc0663dc09",
        BOTH,
        SKETCH_ENTITY,
        &[17],
    ),
    // Entity-style link: the feature-label word positions.
    layout("154d8790d011f8d10008cabc0663dc09", BOTH, &[6, 18, 34], &[]),
    // Profile selection: two layer words before the entity-link reference,
    // one word before the value byte, and one word after it.
    layout_id(PROFILE_SELECTION_TYPE, BOTH, &[6, 18, 30, 34, 42], &[4]),
    // Split Boolean: three layer words before the value byte, and one word
    // after it.
    layout_id(SPLIT_BOOLEAN_TYPE, V10, &[6, 18, 30, 34, 38], &[4]),
    // Feature dimension: one word after `header_id`.
    layout_id(DIMENSION_TYPE, BOTH, &[6], &[]),
    // Edge collection and hole center-point selection.
    layout("514d8790d011f8d10008cabc0663dc09", BOTH, PROPERTY, &[]),
    layout_id(CENTERS_TYPE, BOTH, PROPERTY, &[]),
    // Hole placement.
    layout_id(PLACEMENT_TYPE, V10, &[6, 18, 30, 34], &[]),
    layout("634d8790d011f8d10008cabc0663dc09", BOTH_11, &[6, 18], &[]),
    // Polygon: the planar-entity word positions.
    layout_id(POLYGON_TYPE, V10_V12, SKETCH_ENTITY, &[]),
    // Sketch constraints: coincident, parallel, perpendicular, tangent,
    // horizontal, vertical, circle center, equal radius, radius, diameter,
    // midpoint, and angle.
    layout("944d8790d011f8d10008cabc0663dc09", BOTH, CONSTRAINT, &[]),
    layout("954d8790d011f8d10008cabc0663dc09", BOTH, CONSTRAINT, &[]),
    layout("964d8790d011f8d10008cabc0663dc09", BOTH, CONSTRAINT, &[]),
    layout("974d8790d011f8d10008cabc0663dc09", BOTH, CONSTRAINT, &[]),
    layout("984d8790d011f8d10008cabc0663dc09", BOTH, CONSTRAINT, &[]),
    layout("994d8790d011f8d10008cabc0663dc09", BOTH, CONSTRAINT, &[]),
    layout_id(CIRCLE_CENTER_TYPE, BOTH, CONSTRAINT, &[]),
    layout_id(EQUAL_RADIUS_TYPE, BOTH, CONSTRAINT, &[]),
    layout_id(RADIUS_TYPE, BOTH, CONSTRAINT, &[]),
    layout_id(DIAMETER_TYPE, BOTH, CONSTRAINT, &[]),
    layout("bf70e821d011d0d20008ccbc0663dc09", BOTH, CONSTRAINT, &[]),
    layout_id(ANGLE_TYPE, BOTH, CONSTRAINT, &[]),
    // Fix, symmetric, equal length, equal distance, and polygon relation.
    layout_id(FIX_TYPE, V10_V12, CONSTRAINT, &[]),
    layout_id(SYMMETRIC_TYPE, V10, CONSTRAINT, &[]),
    layout_id(EQUAL_LENGTH_TYPE, V10_V12, CONSTRAINT, &[]),
    layout_id(EQUAL_DISTANCE_TYPE, V10, CONSTRAINT, &[]),
    layout_id(POLYGON_RELATION_TYPE, V10_V12, CONSTRAINT, &[]),
    // Horizontal and vertical distance: one more word before the parameter
    // reference.
    layout_id(HORIZONTAL_DISTANCE_TYPE, V10, CONSTRAINT, &[24]),
    layout_id(VERTICAL_DISTANCE_TYPE, BOTH, CONSTRAINT, &[24]),
    // Distance dimension: one more word after the second value.
    layout_id(DISTANCE_TYPE, BOTH, CONSTRAINT, &[36]),
];

fn layout_of(type_id: [u8; 16], version: u8) -> Option<&'static ClassOffsetLayout> {
    LAYOUTS
        .iter()
        .find(|layout| layout.type_id == type_id && layout.versions.contains(&version))
}

fn positions(layout: &ClassOffsetLayout, len: usize) -> Option<Vec<usize>> {
    let mut positions = layout.leading.to_vec();
    for distance in layout.trailing {
        positions.push(len.checked_sub(*distance)?);
    }
    positions.sort_unstable();
    Some(positions)
}

pub(crate) fn retained_ranges(
    type_id: [u8; 16],
    version: u8,
    payload: &[u8],
) -> Option<Vec<(usize, usize)>> {
    if !stores_class_offsets(version) {
        return None;
    }
    let layout = layout_of(type_id, version)?;
    let words = positions(layout, payload.len())?;
    let mut ranges = Vec::new();
    let mut start = 0_usize;
    for position in words {
        let value = View::u32_le_at(payload, position)?;
        if usize::try_from(value).ok()? != position || position < start {
            return None;
        }
        if position > start {
            ranges.push((start, position));
        }
        start = position.checked_add(4)?;
    }
    if start > payload.len() {
        return None;
    }
    if start < payload.len() {
        ranges.push((start, payload.len()));
    }
    Some(ranges)
}

pub(crate) fn without_class_offsets<'a>(
    ctx: &cadmpeg_core::decode::DecodeContext<'a>,
    type_id: [u8; 16],
    version: u8,
    payload: View<'_>,
) -> Result<Option<View<'a>>, CodecError> {
    let Some(ranges) = retained_ranges(type_id, version, payload.window()) else {
        return Ok(None);
    };
    let mut pieces = Vec::new();
    for (start, end) in ranges {
        let piece = payload
            .child(
                payload.start().checked_add(start).ok_or_else(|| {
                    CodecError::malformed("PmDc class-offset range exceeds usize")
                })?,
                payload.start().checked_add(end).ok_or_else(|| {
                    CodecError::malformed("PmDc class-offset range exceeds usize")
                })?,
            )
            .ok_or_else(|| CodecError::malformed("PmDc class-offset range escapes the payload"))?;
        pieces.push(piece);
    }
    if pieces.is_empty() {
        return Ok(None);
    }
    ctx.concat_views(&pieces).map(Some)
}

#[cfg(test)]
fn layout_type_ids() -> Vec<(String, &'static [u8])> {
    LAYOUTS
        .iter()
        .map(|layout| {
            let mut text = String::new();
            cadmpeg_core::text::push_lower_hex(&mut text, &layout.type_id);
            (text, layout.versions)
        })
        .collect()
}

#[cfg(test)]
mod tests;
