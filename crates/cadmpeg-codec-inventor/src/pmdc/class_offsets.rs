// SPDX-License-Identifier: Apache-2.0
//! Class-offset words of `PmDc` and `PmBRep` records in segment major
//! versions 10, 11, 12, and 13.
//!
//! In these versions each class layer of a record stores a u32 word
//! whose value is its own payload offset. The words occupy fixed positions of
//! each record type. Without the words, the records of the types in
//! [`LAYOUTS`] have the grammar of segment major version 15. Section 12 of
//! `docs/formats/inventor.md` states the positions.

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

/// Whether `PmDc` records of segment major version `version` store
/// class-offset words.
pub(crate) const fn stores_class_offsets(version: u8) -> bool {
    matches!(version, 10..=13)
}

/// The class-offset word positions of one record type.
struct ClassOffsetLayout {
    /// The record type identifier.
    type_id: [u8; 16],
    /// The segment major versions that use this layout.
    versions: &'static [u8],
    /// Word offsets from the payload start.
    leading: &'static [usize],
    /// Word offsets from the payload end, measured to the word start.
    trailing: &'static [usize],
}

/// Decodes 32 lowercase hexadecimal digits. A non-hexadecimal digit decodes
/// as zero; the layout table test proves every identifier round-trips.
const fn type_id(hex: &str) -> [u8; 16] {
    let digits = hex.as_bytes();
    let mut result = [0_u8; 16];
    let mut index = 0;
    while index < 16 && 2 * index + 1 < digits.len() {
        result[index] = (nibble(digits[2 * index]) << 4) | nibble(digits[2 * index + 1]);
        index += 1;
    }
    result
}

const fn nibble(digit: u8) -> u8 {
    match digit {
        b'0'..=b'9' => digit - b'0',
        b'a'..=b'f' => digit - b'a' + 10,
        _ => 0,
    }
}

const BOTH: &[u8] = &[10, 12, 13];
/// Rows whose word positions hold in versions 10, 11, 12, and 13.
const BOTH_11: &[u8] = &[10, 11, 12, 13];
/// Rows whose word positions hold in versions 10 and 13 but have no evidence
/// in version 12.
const BOTH_NO_12: &[u8] = &[10, 13];
const V10: &[u8] = &[10];
/// Rows whose word positions hold in versions 10 and 12.
const V10_V12: &[u8] = &[10, 12];
/// The model-root row whose word positions hold in versions 11 and 12.
const V11_V12: &[u8] = &[11, 12];
const V12_V13: &[u8] = &[12, 13];
const V13: &[u8] = &[13];

/// Content-header words: after `header_id` and after `flags`.
const HEADER: [usize; 2] = [6, 18];

/// Enumeration property records: content header, three class layers, and a
/// closing word after `value`.
const ENUMERATION: &[usize] = &[HEADER[0], HEADER[1], 30, 34, 38, 46];

/// Property records with a content header and three class layers.
const PROPERTY: &[usize] = &[HEADER[0], HEADER[1], 30, 34, 38];

/// Planar sketch: content header, one word before `state`, and three words
/// after it.
const SKETCH: &[usize] = &[HEADER[0], HEADER[1], 30, 38, 42, 46];

/// Planar point, line, and circle records: content header, three class
/// layers, and one word after each of `entity_flags` and the sketch
/// reference.
const SKETCH_ENTITY: &[usize] = &[HEADER[0], HEADER[1], 30, 34, 38, 46, 54];

/// Sketch constraints: content header, one word before `state`, one before
/// the group reference, and two before the parameter reference.
const CONSTRAINT: &[usize] = &[HEADER[0], HEADER[1], 30, 38, 46, 50];

/// Expression records: one word after `header_id` and one after the unit
/// reference. Unary and binary expressions add one word after each operand
/// reference.
const EXPRESSION: &[usize] = &[6, 14];
const UNARY_EXPRESSION: &[usize] = &[6, 14, 22];
const BINARY_EXPRESSION: &[usize] = &[6, 14, 22, 30];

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
    layout(
        "2ba4482bd2115864600074b79b49ebb0",
        BOTH_11,
        &[6, 18, 34],
        &[],
    ),
    // End of features.
    layout(
        "24fd418fd211ac6e00082aab32a3dc09",
        BOTH_11,
        &[6, 18, 30, 38, 42],
        &[],
    ),
    // Enumeration properties: part operation, extent, hole form, chamfer
    // form, auxiliary enumeration, fillet edge selection, fillet form.
    layout("28be9a72d111440900084eba32a3dc09", BOTH, ENUMERATION, &[]),
    layout("297d6392d1113cb9000831bd0663dc09", BOTH, ENUMERATION, &[]),
    layout("117ccd43d2119658a00021803603c8c9", BOTH, ENUMERATION, &[]),
    layout("3200aa7dd2112b836000f3a89dccefb0", BOTH, ENUMERATION, &[]),
    layout("7339fdce7a4e4011bee343897908ba92", BOTH, ENUMERATION, &[]),
    layout("4a374949d211001d00083bab1b14dc09", BOTH, ENUMERATION, &[]),
    layout(
        "2788f278c54dd7be4313b3986039b52e",
        V12_V13,
        ENUMERATION,
        &[],
    ),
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
    layout(
        "896cf08ed1113c0460007cb801f31bb0",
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
    layout(
        "1641d6aad211db2c00083eab1b14dc09",
        BOTH,
        &[6, 18, 30, 34, 38],
        &[],
    ),
    layout(
        "dae9481bd211dc2c00083eab1b14dc09",
        BOTH,
        &[6, 18, 30, 34, 38],
        &[],
    ),
    layout(
        "82695c37d111516b0008a1ba32a3dc09",
        BOTH,
        &[6, 18, 30, 34, 38],
        &[],
    ),
    layout(
        "ccb59f50d1114f6b0008a1ba32a3dc09",
        BOTH,
        &[6, 18, 30, 34, 38],
        &[],
    ),
    // Kernel-entity link: one word after `header_id`.
    layout("21750fccd1112780e38619962259017a", BOTH_11, &[6], &[]),
    // Base units: millimetre, inch, degree, grad.
    layout(
        "bc204162d2119b0b60006ab760fec3b0",
        BOTH,
        &[6, 10, 30, 34],
        &[],
    ),
    layout(
        "f679a7f8d2118f09c0005a9a2378d04f",
        BOTH_NO_12,
        &[6, 10, 30, 34],
        &[],
    ),
    layout(
        "f0cd305cd2113f0d60006ab760fec3b0",
        BOTH,
        &[6, 10, 30, 34],
        &[],
    ),
    layout(
        "f6cd305cd2113f0d60006ab760fec3b0",
        BOTH,
        &[6, 10, 30, 34],
        &[],
    ),
    // Dimensionless base unit: the base-unit word positions.
    layout(
        "23009d5fd2118e09c0005a9a2378d04f",
        V10_V12,
        &[6, 10, 30, 34],
        &[],
    ),
    // Unitless base unit: no word after `factor`.
    layout(
        "22009d5fd2118e09c0005a9a2378d04f",
        V10_V12,
        &[6, 10, 30],
        &[],
    ),
    // Unit definition: after `header_id` and after the numerator array marker.
    layout("fd79a7f8d2118f09c0005a9a2378d04f", BOTH, &[6, 10], &[]),
    // Parameter: three layer words before `name`, and one word after `name`.
    layout("264d8790d011f8d10008cabc0663dc09", BOTH, PROPERTY, &[32]),
    // Boolean property.
    layout("284d8790d011f8d10008cabc0663dc09", BOTH, PROPERTY, &[]),
    // Boundary patch and feature dimensions.
    layout("91739422d11107cf000835bd0663dc09", BOTH, PROPERTY, &[]),
    layout(
        "71f23ed8d2115094a00049803603c8c9",
        BOTH,
        &[6, 18, 30, 34],
        &[],
    ),
    // Direction: one word before the vector.
    layout(
        "40df52ced011d0d20008ccbc0663dc09",
        BOTH,
        &[6, 18, 30, 34, 38, 46],
        &[28],
    ),
    // RDx variable: one word after `name`.
    layout("dfd51dbbd1116e72000817bd0663dc09", BOTH_11, PROPERTY, &[12]),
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
    layout(
        "3b2477a4d1118f96000826bd0663dc09",
        BOTH,
        &[6, 18, 30, 34, 42],
        &[4],
    ),
    // Split Boolean: three layer words before the value byte, and one word
    // after it.
    layout(
        "9f8f2a40d21120e66000aaabc8433cb0",
        V10,
        &[6, 18, 30, 34, 38],
        &[4],
    ),
    // Feature dimension: one word after `header_id`.
    layout("b1377779d2116794a00049803603c8c9", BOTH, &[6], &[]),
    // Edge collection and hole center-point selection.
    layout("514d8790d011f8d10008cabc0663dc09", BOTH, PROPERTY, &[]),
    layout("b1226593d2115359a00021803603c8c9", BOTH, PROPERTY, &[]),
    // Hole placement.
    layout(
        "2c9256724d4d6d709427fd964d84df16",
        V10,
        &[6, 18, 30, 34],
        &[],
    ),
    layout("634d8790d011f8d10008cabc0663dc09", BOTH_11, &[6, 18], &[]),
    // Polygon: the planar-entity word positions.
    layout(
        "384853529f445255e1e1dab410eb06c4",
        V10_V12,
        SKETCH_ENTITY,
        &[],
    ),
    // Sketch constraints: coincident, parallel, perpendicular, tangent,
    // horizontal, vertical, circle center, equal radius, radius, diameter,
    // midpoint, and angle.
    layout("944d8790d011f8d10008cabc0663dc09", BOTH, CONSTRAINT, &[]),
    layout("954d8790d011f8d10008cabc0663dc09", BOTH, CONSTRAINT, &[]),
    layout("964d8790d011f8d10008cabc0663dc09", BOTH, CONSTRAINT, &[]),
    layout("974d8790d011f8d10008cabc0663dc09", BOTH, CONSTRAINT, &[]),
    layout("984d8790d011f8d10008cabc0663dc09", BOTH, CONSTRAINT, &[]),
    layout("994d8790d011f8d10008cabc0663dc09", BOTH, CONSTRAINT, &[]),
    layout("008c10e1d11102e680006db1e13554c7", BOTH, CONSTRAINT, &[]),
    layout("d07d2c44d11189e680006fb1e13554c7", BOTH, CONSTRAINT, &[]),
    layout("00b71b67d11168e0800066b1e13554c7", BOTH, CONSTRAINT, &[]),
    layout("e096df74d11169e0800066b1e13554c7", BOTH, CONSTRAINT, &[]),
    layout("bf70e821d011d0d20008ccbc0663dc09", BOTH, CONSTRAINT, &[]),
    layout("100a0d59d111cae680006fb1e13554c7", BOTH, CONSTRAINT, &[]),
    // Fix, symmetric, equal length, equal distance, and polygon relation.
    layout("b07b170fd11196e680006fb1e13554c7", V10_V12, CONSTRAINT, &[]),
    layout("107cdd0dd1119ce680006fb1e13554c7", V10, CONSTRAINT, &[]),
    layout("e0c281c6d11110e680006eb1e13554c7", V10_V12, CONSTRAINT, &[]),
    layout("bc144b4ed211fea4600010b38932edb0", V10, CONSTRAINT, &[]),
    layout("1f89dbfbd84778b6b0967285c7ec8bb9", V10_V12, CONSTRAINT, &[]),
    // Horizontal and vertical distance: one more word before the parameter
    // reference.
    layout("00c0ac00d1115fe0800066b1e13554c7", V10, CONSTRAINT, &[24]),
    layout("40ff8336d1115fe0800066b1e13554c7", BOTH, CONSTRAINT, &[24]),
    // Distance dimension: one more word after the second value.
    layout("58850511d211e39560000cb38932edb0", BOTH, CONSTRAINT, &[36]),
];

fn layout_of(type_id: [u8; 16], version: u8) -> Option<&'static ClassOffsetLayout> {
    LAYOUTS
        .iter()
        .find(|layout| layout.type_id == type_id && layout.versions.contains(&version))
}

/// The ascending class-offset word positions of a `len`-byte payload.
fn positions(layout: &ClassOffsetLayout, len: usize) -> Option<Vec<usize>> {
    let mut positions = layout.leading.to_vec();
    for distance in layout.trailing {
        positions.push(len.checked_sub(*distance)?);
    }
    positions.sort_unstable();
    Some(positions)
}

/// The payload ranges that remain after the class-offset words of a record
/// of type `type_id` in segment major version `version`.
///
/// `None` states that the type has no class-offset layout in this version,
/// or that a layout position does not hold a word equal to its own offset.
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
    let mut ranges = Vec::with_capacity(words.len().checked_add(1)?);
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

/// The record payload without its class-offset words, or `None` when the
/// record keeps its stored bytes.
///
/// # Errors
///
/// Returns the resource refusal of the retained copy.
pub(crate) fn without_class_offsets<'a>(
    ctx: &cadmpeg_core::decode::DecodeContext<'a>,
    type_id: [u8; 16],
    version: u8,
    payload: View<'_>,
) -> Result<Option<View<'a>>, CodecError> {
    let Some(ranges) = retained_ranges(type_id, version, payload.window()) else {
        return Ok(None);
    };
    let mut pieces = Vec::with_capacity(ranges.len());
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

/// Removes the record issues of segments whose major version stores
/// class-offset words and returns how many it removed.
///
/// A record of these versions that does not parse after its words are removed
/// keeps its stored bytes. It is a loss of the typed read, not a malformed
/// record.
pub(crate) fn take_derived_issues(
    document: &crate::rse::RseInventory<'_>,
    issues: &mut Vec<crate::record_issue::RecordIssue>,
) -> usize {
    let derived = document
        .segments
        .iter()
        .filter(|segment| {
            segment
                .registry
                .is_some_and(|join| stores_class_offsets(join.version_major))
        })
        .map(|segment| segment.pair.token.key())
        .collect::<Vec<_>>();
    let before = issues.len();
    issues.retain(|issue| !derived.contains(&&issue.segment_token));
    before - issues.len()
}

/// The type identifiers of the class-offset layout table, as hexadecimal
/// text, with the segment major versions of each row, for the table test.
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
