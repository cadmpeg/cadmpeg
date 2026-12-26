// SPDX-License-Identifier: Apache-2.0

use super::{Feature, Object, SketchPattern};
use crate::resolved_features::selections::component_profile_record_at;
use crate::resolved_features::sweeps::read::class_body;
use cadmpeg_core::decode::View;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::units::FinitePoint3;

pub(super) fn layouts<'a>(object: &Object<'a>, records: &[&'a Feature]) -> Vec<SketchPattern<'a>> {
    let payload = &object.lane.native_payload[..object.end];
    let mut layouts = Vec::new();
    for at in object.start..object.end {
        let Some(profile) = class_body(payload, at, "moProfileRef_w") else {
            continue;
        };
        // A class token alone cannot establish the wrapper's class.
        if payload.get(at..at + 2) != Some(&[0xff, 0xff]) {
            continue;
        }
        if payload.get(profile..profile + 2) != Some(&[0xff, 0xff]) {
            continue;
        }
        let Some(prefix) = class_body(payload, profile, "moCompProfile_c") else {
            return Vec::new();
        };
        let Some((source, end)) = component_profile_record_at(payload, prefix) else {
            return Vec::new();
        };
        let Some(reference) = reference(&payload[end..]) else {
            return Vec::new();
        };
        let Some(sketch) = unique_sketch(records, &object.record.parent, source) else {
            return Vec::new();
        };
        layouts.push(SketchPattern {
            at,
            sketch,
            reference,
            stored_instances: None,
        });
    }
    layouts
}

fn unique_sketch<'a>(records: &[&'a Feature], parent: &str, source: u32) -> Option<&'a Feature> {
    let mut matching = records.iter().copied().filter(|record| {
        record.parent == parent
            && record.source_value() == Some(source)
            && record.input_class.as_deref() == Some("moProfileFeature_c")
    });
    matching.next().filter(|_| matching.next().is_none())
}

fn reference(bytes: &[u8]) -> Option<FinitePoint3> {
    use crate::layout::sketch_pattern_reference_tail as tail;
    let frame = bytes.get(..tail::LEN)?;
    if frame[..tail::KIND] != [0; 12]
        || View::u16_le_at(frame, tail::SEPARATOR)? != 0
        || frame[tail::ZERO_TAIL..] != [0; 12]
    {
        return None;
    }
    FinitePoint3::new(Point3::new(
        View::f64_le_at(frame, tail::X)? * 1000.0,
        View::f64_le_at(frame, tail::Y)? * 1000.0,
        View::f64_le_at(frame, tail::Z)? * 1000.0,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{
        component_profile_source_placements as placement,
        component_source_two_handle_record as source, sketch_pattern_reference_tail as tail,
    };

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
        for (offset, value) in [(tail::X, 0.002_f64), (tail::Y, -0.003), (tail::Z, 0.004)] {
            bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        }
        let position = reference(&bytes).unwrap();
        assert_eq!(position.get(), Point3::new(2.0, -3.0, 4.0));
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
            component_profile_record_at(&bytes, 0),
            Some((7, bytes.len()))
        );
        bytes[at + source::FIRST_HANDLE] = 0;
        assert!(component_profile_record_at(&bytes, 0).is_none());
    }
}
