// SPDX-License-Identifier: Apache-2.0

use super::{Feature, Object, SketchPattern};
use crate::resolved_features::selections::component_profile_path_record_at;
use crate::resolved_features::sweeps::read::class_body;
use crate::sole::sole;
use crate::stored;
use cadmpeg_core::decode::View;
use cadmpeg_ir::scalar::FinitePoint3;

pub(super) fn layouts<'a>(object: &Object<'a>, records: &[&'a Feature]) -> Vec<SketchPattern<'a>> {
    let payload = &object.lane.native_payload[..object.end];
    let mut layouts = Vec::new();
    for at in object.start..object.end {
        let Some(profile) = class_body(payload, at, "moProfileRef_w") else {
            continue;
        };
        // A class token alone cannot establish the wrapper's class.
        if at.checked_add(2).and_then(|end| payload.get(at..end)) != Some(&[0xff, 0xff]) {
            continue;
        }
        // The component of a declared wrapper can have a class token. Its record then shows its class.
        let declared = profile
            .checked_add(2)
            .and_then(|end| payload.get(profile..end))
            == Some(&[0xff, 0xff]);
        let Some(prefix) = class_body(payload, profile, "moCompProfile_c") else {
            return Vec::new();
        };
        let read = component_profile_path_record_at(payload, prefix)
            .and_then(|(source, end, _)| Some((source, reference(&payload[end..])?)));
        let Some((source, (kind, reference))) = read else {
            if declared {
                return Vec::new();
            }
            continue;
        };
        let Some(sketch) = unique_sketch(records, &object.record.parent, source) else {
            return Vec::new();
        };
        layouts.push(SketchPattern {
            at,
            sketch,
            reference,
            kind,
        });
    }
    layouts
}

fn unique_sketch<'a>(records: &[&'a Feature], parent: &str, source: u32) -> Option<&'a Feature> {
    let matching = records.iter().copied().filter(|record| {
        record.parent == parent
            && record.source_value() == Some(source)
            && record.input_class.as_deref() == Some("moProfileFeature_c")
    });
    sole(matching)
}

/// The u32 kind and the position of the reference point of a sketch-driven
/// pattern. After a component with three handles, i32 `-1` stands before the kind.
fn reference(bytes: &[u8]) -> Option<(u32, FinitePoint3)> {
    use crate::layout::{
        sketch_pattern_reference_tail as tail, sketch_pattern_signed_tail as signed,
    };
    let kind = if bytes.get(signed::MINUS_ONE..signed::KIND) == Some(&signed::MINUS_ONE_VALUE) {
        signed::KIND
    } else {
        tail::KIND
    };
    let after = |offset: usize| kind.checked_add(offset)?.checked_sub(tail::KIND);
    let frame = bytes.get(..after(tail::LEN)?)?;
    if frame[..tail::KIND] != [0; 12]
        || View::u16_le_at(frame, after(tail::SEPARATOR)?)? != 0
        || frame[after(tail::ZERO_TAIL)?..] != [0; 12]
    {
        return None;
    }
    let position = stored::millimetres(stored::triple(frame, after(tail::POINT)?)?)?;
    Some((View::u32_le_at(frame, kind)?, position))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{
        component_profile_source_placements as placement,
        component_source_two_handle_record as source, sketch_pattern_reference_tail as tail,
        sweep_component_profile_extended_prefix as sweep_profile,
    };
    use cadmpeg_ir::math::Point3;

    #[test]
    fn a_profile_source_requires_one_matching_sketch() {
        let sketch = super::super::tests::feature(7, "moProfileFeature_c");
        let mut other = sketch.clone();
        other.id = "another-sketch".into();
        let neighbour = super::super::tests::feature(8, "moExtrusion_c");
        assert_eq!(
            unique_sketch(&[&sketch, &neighbour], "history", 7),
            Some(&sketch)
        );
        assert!(unique_sketch(&[&sketch, &other], "history", 7).is_none());
        assert!(unique_sketch(&[&sketch], "history", 9).is_none());
        assert!(unique_sketch(&[&neighbour], "history", 8).is_none());
    }

    #[test]
    fn the_stored_reference_position_does_not_require_a_known_selection_kind() {
        let mut bytes = vec![0; tail::LEN];
        bytes[tail::KIND..tail::KIND + 4].copy_from_slice(&987_u32.to_le_bytes());
        let point = [0.002_f64, -0.003, 0.004].map(f64::to_le_bytes);
        bytes[tail::POINT..tail::ZERO_TAIL].copy_from_slice(point.as_flattened());
        let (kind, position) = reference(&bytes).unwrap();
        assert_eq!(kind, 987);
        assert_eq!(position.get(), Point3::new(2.0, -3.0, 4.0));
        let signed = [&bytes[..tail::KIND], &[0xff; 4], &bytes[tail::KIND..]].concat();
        assert_eq!(reference(&signed), Some((kind, position)));
        bytes[tail::SEPARATOR] = 1;
        assert!(reference(&bytes).is_none());
    }

    #[test]
    fn the_profile_component_requires_one_complete_source_placement() {
        let mut bytes = vec![0; placement::SOURCE + source::LEN];
        bytes[..2].copy_from_slice(&0x8001_u16.to_le_bytes());
        bytes[placement::CHILD_KIND..placement::CHILD_KIND + 8]
            .copy_from_slice(&placement::CHILD_KIND_VALUE);
        let at = placement::SOURCE;
        bytes[at..at + 4].copy_from_slice(&7_u32.to_le_bytes());
        bytes[at + source::STAMP..at + source::STAMP + 4].copy_from_slice(&1_u32.to_le_bytes());
        for offset in [source::FIRST_HANDLE, source::SECOND_HANDLE] {
            bytes[at + offset..at + offset + 4].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
        }
        assert_eq!(
            component_profile_path_record_at(&bytes, 0),
            Some((7, bytes.len(), false))
        );
        // The record can follow a u32 header word instead.
        let mut headed = bytes[..at].to_vec();
        headed.resize(sweep_profile::LEN, 0);
        let sentinel = sweep_profile::REFERENCE_SENTINEL_VALUE;
        let from = sweep_profile::REFERENCE_SENTINEL;
        headed[from..from + sentinel.len()].copy_from_slice(&sentinel);
        headed.extend(&bytes[at..]);
        let read = component_profile_path_record_at(&headed, 0);
        assert_eq!(read, Some((7, headed.len(), true)));
        bytes[at + source::FIRST_HANDLE] = 0;
        assert!(component_profile_path_record_at(&bytes, 0).is_none());
    }
}
