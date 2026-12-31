// SPDX-License-Identifier: Apache-2.0
//! Record patchers that apply validated edit sets to archive bytes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::u64_from_index;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::typed_local_reference;
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveGeometry;

use super::edits::{member_offset, BodyMemberEdit, ByteEdit, HistoryEdits, SketchCurveEdit};
use crate::writer::primitives::sketch_curve_scalars;
use cadmpeg_asm::edit::AsmEditSet;
use cadmpeg_asm::sab::Record;
use cadmpeg_asm::units::LEN_TO_MM;

const EPS_RECORDS_LINE_SCALAR_COUNT_E9: f64 = 1.0e-9;

pub(crate) fn native_stream(id: &str, delimiter: &str) -> Result<String, CodecError> {
    id.rsplit_once(delimiter)
        .and_then(|(stream, _)| cadmpeg_f3d_native::ids::stream_entry_name(stream))
        .ok_or_else(|| CodecError::malformed(format_args!("invalid native record id {id}")))
}

pub(super) fn patch_byte_edits(bytes: &mut [u8], edits: &[ByteEdit]) -> Result<(), CodecError> {
    for edit in edits {
        patch_bytes_at(bytes, edit.offset, &edit.value, edit.field)?;
    }
    Ok(())
}

fn payload_at<'a>(
    bytes: &'a mut [u8],
    offset: u64,
    len: usize,
    field: &str,
) -> Result<&'a mut [u8], CodecError> {
    usize::try_from(offset)
        .map_err(|_| cadmpeg_core::bytes::RangeError::AddressSpace)
        .and_then(|start| cadmpeg_core::bytes::slot_mut(bytes, start, len))
        .map_err(|_| CodecError::malformed(format_args!("{field} is outside its stream")))
}

fn patch_bytes_at(
    bytes: &mut [u8],
    offset: u64,
    encoded: &[u8],
    field: &str,
) -> Result<(), CodecError> {
    cadmpeg_core::bytes::overwrite_at(bytes, offset, encoded)
        .map_err(|_| CodecError::malformed(format_args!("{field} is outside its stream")))
}

pub(super) fn patch_body_members(
    bytes: &mut [u8],
    edits: &[BodyMemberEdit],
) -> Result<(), CodecError> {
    for edit in edits {
        let is_typed = usize::try_from(edit.offset)
            .is_ok_and(|offset| typed_local_reference(bytes, offset).is_some());
        let member = payload_at(bytes, edit.offset, 11, "design-body member")?;
        if member[0] != 1 {
            return Err(CodecError::malformed(format_args!(
                "design-body-member at byte {} has no presence marker",
                edit.offset
            )));
        }
        if is_typed && edit.flags != 0 {
            return Err(CodecError::malformed(format_args!(
                "design-body-member at byte {} is a typed reference, which stores no flags",
                edit.offset
            )));
        }
        member[1..9].copy_from_slice(&edit.entity_suffix.to_le_bytes());
        if !is_typed {
            member[9..].copy_from_slice(&edit.flags.to_le_bytes());
        }
    }
    Ok(())
}

pub(super) fn patch_body_visibilities(
    bytes: &mut [u8],
    edits: &[super::edits::BodyVisibilityEdit],
) -> Result<(), CodecError> {
    for edit in edits {
        let node = (edit.hidden_flag, !edit.visible);
        let flags = match edit.display {
            Some(display) if edit.visible || !display.is_settled() => {
                vec![node, (display.flag_offset, edit.visible)]
            }
            Some(display) => vec![(display.flag_offset, false)],
            None => vec![node],
        };
        for (offset, value) in flags {
            let flag = payload_at(bytes, offset, 1, "body-visibility flag")?;
            if flag[0] > 1 {
                return Err(CodecError::Malformed(
                    "body-visibility flag is invalid".into(),
                ));
            }
            flag[0] = u8::from(value);
        }
    }
    Ok(())
}

pub(super) fn patch_design_body_keys(
    bytes: &mut [u8],
    edits: &BTreeSet<(u64, u64)>,
) -> Result<(), CodecError> {
    for &(offset, key) in edits {
        patch_bytes_at(bytes, offset, &key.to_le_bytes(), "Design body-map key")?;
    }
    Ok(())
}

/// Patches the ASM records that `edits` name by their index. `family` names
/// the edit in a refusal, and `heads` the records that can take it.
fn patch_asm_records<T>(
    bytes: &mut [u8],
    edits: &BTreeMap<usize, T>,
    family: &str,
    heads: &[&str],
    patch: impl Fn(&mut [u8], &AsmEditSet, &Record, &T) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    if edits.is_empty() {
        return Ok(());
    }
    AsmEditSet::apply(bytes, |bytes, asm_edits| {
        for (record_index, edit) in edits {
            let record = asm_edits.record(*record_index).ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "F3D {family} record {record_index} is missing"
                ))
            })?;
            if !heads.contains(&record.head()) {
                return Err(CodecError::malformed(format_args!(
                    "F3D {family} record {record_index} is {}",
                    record.head()
                )));
            }
            patch(bytes, asm_edits, record, edit)?;
        }
        Ok(())
    })
}

pub(super) fn patch_body_native_keys(
    bytes: &mut [u8],
    edits: &BTreeMap<usize, i64>,
) -> Result<(), CodecError> {
    patch_asm_records(
        bytes,
        edits,
        "body-key",
        &["body"],
        |bytes, asm_edits, record, key| {
            asm_edits.patch_integer_field(bytes, record, 1, 0x04, *key)?;
            Ok(())
        },
    )
}

pub(super) fn patch_transform_hints(
    bytes: &mut [u8],
    edits: &BTreeMap<usize, [bool; 3]>,
) -> Result<(), CodecError> {
    patch_asm_records(
        bytes,
        edits,
        "transform-hint",
        &["transform"],
        |bytes, asm_edits, record, flags| {
            for (index, flag) in (5usize..=7).zip(flags) {
                asm_edits.patch_boolean_field(bytes, record, index, *flag)?;
            }
            Ok(())
        },
    )
}

pub(super) fn patch_tolerant_coedge_parameters(
    bytes: &mut [u8],
    edits: &BTreeMap<usize, [f64; 2]>,
) -> Result<(), CodecError> {
    patch_asm_records(
        bytes,
        edits,
        "tolerant-coedge",
        &["tcoedge"],
        |bytes, asm_edits, record, range| {
            for (index, value) in [(11usize, range[0]), (12, range[1])] {
                let offset = asm_edits.required_payload_field(bytes, record, index, 0x06)?;
                let payload_at = offset.checked_add(1_usize).ok_or_else(|| {
                    CodecError::Malformed("tolerant-coedge payload offset overflows usize".into())
                })?;
                AsmEditSet::patch_f64_payload(bytes, payload_at, value)?;
            }
            Ok(())
        },
    )
}

pub(super) fn patch_wire_topologies(
    bytes: &mut [u8],
    edits: &BTreeMap<usize, cadmpeg_asm::brep::records::WireSide>,
) -> Result<(), CodecError> {
    patch_asm_records(
        bytes,
        edits,
        "wire",
        &["wire"],
        |bytes, asm_edits, record, side| {
            let is_in = matches!(side, cadmpeg_asm::brep::records::WireSide::In);
            asm_edits.patch_boolean_field(bytes, record, 7, is_in)?;
            Ok(())
        },
    )
}

pub(super) fn patch_edge_ownerships(
    bytes: &mut [u8],
    edits: &BTreeMap<usize, i64>,
) -> Result<(), CodecError> {
    patch_asm_records(
        bytes,
        edits,
        "edge-ownership",
        &["edge", "tedge"],
        |bytes, asm_edits, record, owner| {
            asm_edits.patch_integer_field(bytes, record, 7, 0x0c, *owner)?;
            Ok(())
        },
    )
}

pub(super) fn patch_history_states(
    bytes: &mut [u8],
    edits: &HistoryEdits,
) -> Result<(), CodecError> {
    const DELTA_HEADER_LEN: usize = b"\x11\x0d\x0bdelta_state".len();
    const PREAMBLE_LEN: usize = b"\x0d\x0ehistory_stream".len();
    if let Some(history) = &edits.preamble {
        let start = history
            .byte_offset
            .checked_add(u64_from_index(PREAMBLE_LEN))
            .ok_or_else(|| {
                CodecError::Malformed("ASM preamble offset exceeds address space".into())
            })?;
        for (ordinal, value) in (0..).zip(history.preamble.words()) {
            AsmEditSet::patch_tagged_i64(bytes, start, ordinal, 0x04, value)?;
        }
    }
    for state in &edits.states {
        let first_tag = state
            .byte_offset
            .checked_add(u64_from_index(DELTA_HEADER_LEN))
            .ok_or_else(|| {
                CodecError::Malformed("ASM history offset exceeds address space".into())
            })?;
        let values = [
            (0, 0x04, state.state_id),
            (1, 0x04, state.version_flag),
            (2, 0x04, state.state_flag),
            (3, 0x0c, state.previous_ref.unwrap_or(-1)),
            (4, 0x0c, state.next_ref.unwrap_or(-1)),
            (5, 0x0c, state.node_index),
            (6, 0x0c, state.partner_ref.unwrap_or(-1)),
            (7, 0x0c, state.owner_ref),
        ];
        for (ordinal, expected_tag, value) in values {
            AsmEditSet::patch_tagged_i64(bytes, first_tag, ordinal, expected_tag, value)?;
        }
    }
    for board in &edits.boards {
        AsmEditSet::patch_tagged_i64(bytes, board.byte_offset, 1, 0x0c, board.owner_ref)?;
        AsmEditSet::patch_tagged_i64(bytes, board.byte_offset, 2, 0x04, board.number)?;
    }
    for change in &edits.changes {
        AsmEditSet::patch_tagged_i64(
            bytes,
            change.byte_offset,
            1,
            0x0c,
            change.old_ref().unwrap_or(-1),
        )?;
        AsmEditSet::patch_tagged_i64(
            bytes,
            change.byte_offset,
            2,
            0x0c,
            change.new_ref().unwrap_or(-1),
        )?;
    }
    Ok(())
}

pub(crate) fn patch_sketch_curves(
    bytes: &mut [u8],
    edits: &[SketchCurveEdit],
) -> Result<(), CodecError> {
    for edit in edits {
        let start =
            usize::try_from(member_offset(edit.offset, edit.geometry_offset)?).map_err(|_| {
                CodecError::Malformed("sketch-curve offset exceeds address space".into())
            })?;
        if let SketchCurveGeometry::Nurbs { geometry, .. } = &edit.geometry {
            patch_sketch_nurbs(
                bytes,
                start,
                geometry.fit_tolerance().get(),
                geometry.knots(),
                geometry.poles(),
            )?;
            continue;
        }
        let values = sketch_curve_scalars(&edit.geometry).ok_or_else(|| {
            CodecError::NotImplemented("F3D sketch conic and ellipse edits have no writer".into())
        })?;
        let mut scalar_count = values.len();
        if let SketchCurveGeometry::Line { normal, .. } = &edit.geometry {
            let normal = normal.as_raw();
            scalar_count = line_scalar_count(bytes, start)?;
            if scalar_count == 9 && [normal.x, normal.y, normal.z] != [0.0, 0.0, 1.0] {
                return Err(CodecError::NotImplemented(
                    "F3D compact planar-line edits require the implicit +Z normal".into(),
                ));
            }
        }
        for (ordinal, value) in values.into_iter().take(scalar_count).enumerate() {
            let at = ordinal
                .checked_mul(8_usize)
                .and_then(|step| start.checked_add(step))
                .ok_or_else(|| {
                    CodecError::Malformed("sketch-curve scalar offset overflows usize".into())
                })?;
            AsmEditSet::patch_f64_payload(bytes, at, value)?;
        }
    }
    Ok(())
}

fn line_scalar_count(bytes: &[u8], values_at: usize) -> Result<usize, CodecError> {
    let Some(marker_at) = values_at.checked_add(72_usize) else {
        return Err(CodecError::Malformed(
            "sketch-line scalar offset exceeds address space".into(),
        ));
    };
    let mut view = View::over_retained(bytes);
    let full_normal = view
        .seek(marker_at)
        .and_then(|()| Some([view.f64_le()?, view.f64_le()?, view.f64_le()?]));
    if let Some(normal) = full_normal {
        let length = (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
        if normal.iter().all(|value| value.is_finite())
            && (length - 1.0).abs() <= EPS_RECORDS_LINE_SCALAR_COUNT_E9
        {
            return Ok(12);
        }
    }
    if [false, true].iter().any(|&typed| {
        cadmpeg_f3d_native::bytes::local_reference_target(bytes, marker_at, typed).is_some()
    }) {
        return Ok(9);
    }
    Err(CodecError::Malformed(
        "sketch-line payload matches neither full nor compact planar layout".into(),
    ))
}

fn patch_sketch_nurbs(
    bytes: &mut [u8],
    start: usize,
    fit_tolerance: f64,
    knots: &[f64],
    poles: &cadmpeg_f3d_native::records::sketch_geometry::SketchNurbsPoles,
) -> Result<(), CodecError> {
    let shift = start
        .checked_sub(133)
        .ok_or_else(|| CodecError::Malformed("sketch NURBS starts before its record".into()))?;
    let (_, _, members) = crate::design::decode::sketch::read_sketch_nurbs(&bytes[shift..], shift)?
        .ok_or_else(|| CodecError::Malformed("sketch NURBS payload has no form".into()))?;
    let oob = || CodecError::Malformed("sketch NURBS arrays extend beyond BulkStream".into());
    let array_at = |prev: usize, len: usize| prev.checked_add(len)?.checked_add(12);
    let fit_at = shift.checked_add(members.fit_tolerance).ok_or_else(oob)?;
    let knots_at = array_at(shift, members.knots).ok_or_else(oob)?;
    let knots_len = knots.len().checked_mul(8).ok_or_else(oob)?;
    let weights_at = array_at(knots_at, knots_len).ok_or_else(oob)?;
    let weights_len = poles.weights().len().checked_mul(8).ok_or_else(oob)?;
    let points_at = array_at(weights_at, weights_len).ok_or_else(oob)?;
    let points_len = poles.point_count().checked_mul(24).ok_or_else(oob)?;
    if points_at
        .checked_add(points_len)
        .is_none_or(|end| end > bytes.len())
    {
        return Err(oob());
    }
    cadmpeg_core::bytes::overwrite(bytes, fit_at, &(fit_tolerance / LEN_TO_MM).to_le_bytes())
        .map_err(|_| oob())?;
    write_le_f64s(bytes, knots_at, knots_len, knots.iter().copied(), oob)?;
    write_le_f64s(bytes, weights_at, weights_len, poles.weights(), oob)?;
    write_le_f64s(
        bytes,
        points_at,
        points_len,
        poles
            .points()
            .flat_map(|p| [p.x, p.y, p.z].map(|c| c / LEN_TO_MM)),
        oob,
    )
}

fn write_le_f64s(
    bytes: &mut [u8],
    at: usize,
    len: usize,
    vals: impl IntoIterator<Item = f64>,
    oob: fn() -> CodecError,
) -> Result<(), CodecError> {
    let slots = cadmpeg_core::bytes::slot_mut(bytes, at, len).map_err(|_| oob())?;
    for (slot, value) in slots.chunks_exact_mut(8).zip(vals) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{patch_body_members, patch_bytes_at, BodyMemberEdit};
    use crate::test_support::typed_reference_scopes::typed_reference;
    use cadmpeg_core::CodecError;

    #[test]
    fn a_typed_body_member_takes_another_target_and_no_flags() {
        let member = |target| {
            let mut bytes = Vec::new();
            typed_reference(&mut bytes, target);
            bytes
        };
        let edit = |flags| BodyMemberEdit {
            offset: 0,
            entity_suffix: 12,
            flags,
        };
        let mut bytes = member(9);
        patch_body_members(&mut bytes, &[edit(0)]).unwrap();
        assert_eq!(bytes, member(12));
        let error = patch_body_members(&mut bytes, &[edit(7)]).unwrap_err();
        assert!(matches!(error, CodecError::Malformed(_)));
        assert_eq!(bytes, member(12));
    }

    #[test]
    fn patch_bytes_at_refuses_u64_max_without_panicking() {
        let mut bytes = [0_u8; 8];
        let error = patch_bytes_at(&mut bytes, u64::MAX, &[1, 2], "field")
            .expect_err("u64::MAX offset must fail");
        assert!(matches!(error, CodecError::Malformed(_)));
    }
}
