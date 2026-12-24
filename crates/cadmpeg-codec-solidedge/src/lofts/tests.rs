// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use std::f64::consts::FRAC_PI_2;

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::{Loft, SectionForm};
use cadmpeg_ir::design::options::{BodyForm, Boolean};
use cadmpeg_ir::design::selection::PickTarget;

use crate::features::feature_id;
use crate::sketches::sketch_id;
use crate::test_support::decode;
use crate::test_support::legacy;
use crate::test_support::loft::loft_document;
use crate::test_support::loft::loft_document_with;
use crate::test_support::loft::GuideForm;
use crate::test_support::loft::LOFT_SET;
use crate::test_support::picked_sketch;
use crate::test_support::{Member2d, ProfileFrame};

/// A section on the plane z = `height` metres, normal +Z.
fn frame(height: f64) -> ProfileFrame {
    ProfileFrame {
        origin: [0.0, 0.0, height],
        normal: [0.0, 0.0, 1.0],
        x_axis: [1.0, 0.0, 0.0],
    }
}

/// A circle section of radius `radius` metres, centre (`x`, 0).
fn circle(x: f64, radius: f64) -> Vec<Member2d> {
    vec![Member2d::Circle([x, 0.0, radius])]
}

fn codes(result: &DecodeResult) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .collect()
}

fn operation(result: &DecodeResult) -> &FeatureOperation {
    &result.ir().design.features[0].definition.operation
}

fn loft(result: &DecodeResult) -> &Loft {
    match operation(result) {
        FeatureOperation::Loft(loft) => loft,
        other => panic!("expected a loft, found {other:?}"),
    }
}

/// The sketch each section names, in loft order.
fn section_sketches(loft: &Loft) -> Vec<PickTarget> {
    loft.sections
        .iter()
        .map(|section| {
            let SectionForm::Profile(profile) = &section.form else {
                panic!("expected a profile section");
            };
            picked_sketch(profile)
        })
        .collect()
}

#[test]
fn two_sections_are_a_loft_in_stored_order() {
    let result = decode(loft_document(&[
        (frame(0.0), circle(0.0, 0.008)),
        (frame(0.020), circle(0.0, 0.005)),
    ]));
    let loft = loft(&result);
    assert_eq!(
        section_sketches(loft),
        vec![
            PickTarget::Sketch(sketch_id(LOFT_SET + 1)),
            PickTarget::Sketch(sketch_id(LOFT_SET + 11)),
        ]
    );
    assert_eq!(loft.output.body, Some(BodyForm::Solid));
    assert!(matches!(loft.output.boolean, Some(Boolean::NewBody)));
    assert!(loft.guides.is_empty() && loft.spine.is_none());
    let owner = feature_id(10);
    let design = &result.ir().design;
    assert_eq!(
        design
            .sketches
            .iter()
            .filter(|sketch| sketch.owner == owner)
            .count(),
        2
    );
    assert_eq!(design.sketch_entities.len(), 2);
    assert!(!codes(&result).contains(&"feature.extent-unread".to_owned()));
}

#[test]
fn three_sections_are_stated_in_stored_order() {
    let result = decode(loft_document(&[
        (frame(0.0), circle(0.0, 0.008)),
        (frame(0.020), circle(0.0, 0.005)),
        (frame(0.040), circle(0.0, 0.006)),
    ]));
    assert_eq!(
        section_sketches(loft(&result)),
        vec![
            PickTarget::Sketch(sketch_id(LOFT_SET + 1)),
            PickTarget::Sketch(sketch_id(LOFT_SET + 11)),
            PickTarget::Sketch(sketch_id(LOFT_SET + 21)),
        ]
    );
    assert_eq!(result.ir().design.sketches.len(), 3);
}

#[test]
fn a_moved_last_section_changes_its_sketch_entity_only() {
    let fixed = decode(loft_document(&[
        (frame(0.0), circle(0.0, 0.008)),
        (frame(0.020), circle(0.0, 0.005)),
        (frame(0.040), circle(0.0, 0.006)),
    ]));
    let moved = decode(loft_document(&[
        (frame(0.0), circle(0.0, 0.008)),
        (frame(0.020), circle(0.0, 0.005)),
        (frame(0.040), circle(0.006, 0.006)),
    ]));
    assert_eq!(
        section_sketches(loft(&fixed)),
        section_sketches(loft(&moved))
    );
    let before = &fixed.ir().design;
    let after = &moved.ir().design;
    let differing: Vec<_> = before
        .sketch_entities
        .iter()
        .zip(&after.sketch_entities)
        .filter(|(a, b)| format!("{:?}", a.definition) != format!("{:?}", b.definition))
        .map(|(a, _)| a.sketch.clone())
        .collect();
    assert_eq!(differing, vec![sketch_id(LOFT_SET + 21)]);
    assert_eq!(before.sketches, after.sketches);
}

#[test]
fn one_section_stays_unresolved() {
    let result = decode(loft_document(&[(frame(0.0), circle(0.0, 0.008))]));
    assert!(matches!(
        operation(&result),
        FeatureOperation::Unresolved { native_options, .. }
            if native_options.keys().any(|key| key.as_str() == "solidedge:profile")
    ));
    assert!(codes(&result).contains(&"feature.extent-unread".to_owned()));
}

/// A guide on the plane y = 0 (normal +Y).
fn guide_frame() -> ProfileFrame {
    ProfileFrame {
        origin: [0.0, 0.0, 0.0],
        normal: [0.0, 1.0, 0.0],
        x_axis: [1.0, 0.0, 0.0],
    }
}

/// A quarter arc of radius `radius` metres.
fn guide_arc(radius: f64) -> Vec<Member2d> {
    vec![Member2d::Arc([0.0, 0.0, radius, 0.0, FRAC_PI_2])]
}

fn two_sections() -> Vec<(ProfileFrame, Vec<Member2d>)> {
    vec![
        (frame(0.0), circle(0.0, 0.008)),
        (frame(0.020), circle(0.0, 0.005)),
    ]
}

fn guide_targets(loft: &Loft) -> Vec<PickTarget> {
    loft.guides
        .iter()
        .map(|guide| picked_sketch(&guide.path))
        .collect()
}

#[test]
fn a_loft_with_no_guide_count_states_no_guide() {
    let result = decode(loft_document(&two_sections()));
    assert!(loft(&result).guides.is_empty());
    assert_eq!(loft(&result).shape.closed, None);
}

#[test]
fn a_guide_profile_is_a_guide_sketch_after_the_sections() {
    let result = decode(loft_document_with(
        &two_sections(),
        &[(guide_frame(), guide_arc(0.009))],
        None,
    ));
    let loft = loft(&result);
    assert_eq!(
        guide_targets(loft),
        vec![PickTarget::Sketch(sketch_id(LOFT_SET + 21))]
    );
    assert_eq!(loft.sections.len(), 2);
    let design = &result.ir().design;
    let owner = feature_id(10);
    assert_eq!(
        design
            .sketches
            .iter()
            .filter(|sketch| sketch.owner == owner)
            .count(),
        3
    );
    assert!(!codes(&result).contains(&"feature.extent-unread".to_owned()));
}

#[test]
fn two_guides_are_stated_in_stored_order() {
    let result = decode(loft_document_with(
        &two_sections(),
        &[
            (guide_frame(), guide_arc(0.009)),
            (guide_frame(), guide_arc(0.011)),
        ],
        None,
    ));
    assert_eq!(
        guide_targets(loft(&result)),
        vec![
            PickTarget::Sketch(sketch_id(LOFT_SET + 21)),
            PickTarget::Sketch(sketch_id(LOFT_SET + 31)),
        ]
    );
}

#[test]
fn a_moved_guide_changes_its_sketch_entity_only() {
    let fixed = decode(loft_document_with(
        &two_sections(),
        &[(guide_frame(), guide_arc(0.009))],
        None,
    ));
    let moved = decode(loft_document_with(
        &two_sections(),
        &[(guide_frame(), guide_arc(0.010))],
        None,
    ));
    assert_eq!(guide_targets(loft(&fixed)), guide_targets(loft(&moved)));
    let before = &fixed.ir().design;
    let after = &moved.ir().design;
    let differing: Vec<_> = before
        .sketch_entities
        .iter()
        .zip(&after.sketch_entities)
        .filter(|(a, b)| format!("{:?}", a.definition) != format!("{:?}", b.definition))
        .map(|(a, _)| a.sketch.clone())
        .collect();
    assert_eq!(differing, vec![sketch_id(LOFT_SET + 21)]);
}

#[test]
fn extent_value_47_in_both_slots_is_a_closed_loft() {
    let result = decode(loft_document_with(&two_sections(), &[], Some(47.0)));
    assert_eq!(loft(&result).shape.closed, Some(Dimension::Literal(true)));
}

#[test]
fn extent_value_44_in_both_slots_is_an_open_loft() {
    let result = decode(loft_document_with(&two_sections(), &[], Some(44.0)));
    assert_eq!(loft(&result).shape.closed, Some(Dimension::Literal(false)));
}

#[test]
fn an_unknown_extent_value_states_no_closed_option() {
    let result = decode(loft_document_with(&two_sections(), &[], Some(13.0)));
    assert_eq!(loft(&result).shape.closed, None);
    assert_eq!(
        result.ir().design.features[0].unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
}

#[test]
fn extent_slots_of_a_three_section_loft_are_read_20_bytes_later() {
    let result = decode(loft_document_with(
        &[
            (frame(0.0), circle(0.0, 0.008)),
            (frame(0.020), circle(0.0, 0.005)),
            (frame(0.040), circle(0.0, 0.006)),
        ],
        &[],
        Some(47.0),
    ));
    assert_eq!(loft(&result).shape.closed, Some(Dimension::Literal(true)));
}

#[test]
fn unread_named_extent_marks_members() {
    let result = decode(loft_document_with(&two_sections(), &[], Some(f64::NAN)));
    assert_eq!(loft(&result).shape.closed, None);
    assert_eq!(
        result.ir().design.features[0].unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    assert!(codes(&result).contains(&"feature.extent-unread".to_owned()));
}

#[test]
fn legacy_profile_classes_keep_loft_section_order() {
    let result = decode(legacy::loft_document(
        &[
            (frame(0.0), circle(0.0, 0.006)),
            (frame(0.015), circle(0.0, 0.004)),
        ],
        &[],
        GuideForm::Counted,
    ));
    assert_eq!(
        section_sketches(loft(&result)),
        vec![
            PickTarget::Sketch(sketch_id(LOFT_SET + 1)),
            PickTarget::Sketch(sketch_id(LOFT_SET + 11)),
        ]
    );
    assert!(codes(&result).contains(&"feature.legacy-operands-assumed".to_owned()));
    assert!(!codes(&result).contains(&"feature.extent-unread".to_owned()));
}

#[test]
fn a_loft_whose_operands_end_at_the_guide_position_has_no_guide() {
    let result = decode(legacy::loft_document(
        &two_sections(),
        &[],
        GuideForm::Operands,
    ));
    let loft = loft(&result);
    assert_eq!(loft.sections.len(), 2);
    assert!(loft.guides.is_empty());
    assert_eq!(loft.shape.closed, Some(Dimension::Literal(false)));
    let codes = codes(&result);
    assert!(!codes.contains(&"feature.extent-unread".to_owned()));
    assert!(!codes.contains(&"feature.loft-guides-assumed".to_owned()));
    assert!(!codes.contains(&"sketch.unread".to_owned()));
}

#[test]
fn profiles_in_an_operand_list_are_assumed_guides() {
    for count in 1..=3_u8 {
        let guides: Vec<_> = (0..count)
            .map(|step| (guide_frame(), guide_arc(0.009 + 0.001 * f64::from(step))))
            .collect();
        let result = decode(legacy::loft_document(
            &two_sections(),
            &guides,
            GuideForm::Operands,
        ));
        let expected: Vec<_> = (0..u32::from(count))
            .map(|step| PickTarget::Sketch(sketch_id(LOFT_SET + 21 + 10 * step)))
            .collect();
        assert_eq!(guide_targets(loft(&result)), expected);
        assert_eq!(loft(&result).sections.len(), 2);
        let codes = codes(&result);
        assert!(codes.contains(&"feature.loft-guides-assumed".to_owned()));
        assert!(!codes.contains(&"feature.extent-unread".to_owned()));
    }
}

#[test]
fn operands_without_an_end_marker_leave_the_loft_unresolved() {
    let result = decode(legacy::loft_document(
        &two_sections(),
        &[],
        GuideForm::Unended,
    ));
    assert!(matches!(
        operation(&result),
        FeatureOperation::Unresolved { .. }
    ));
    assert!(codes(&result).contains(&"feature.extent-unread".to_owned()));
}

fn edge_proxy_bytes(with_edge: bool) -> Vec<u8> {
    let mut proxy = vec![0_u8; 64];
    if with_edge {
        proxy.extend_from_slice(&[0x74, 0x0c, 0x54, 0x25, 0x15, 0x3a]);
        proxy.extend_from_slice(&[0xce, 0x11, 0x9a, 0x5e, 0x08, 0x00, 0x36, 0x9b, 0x41, 0x02]);
        proxy.push(3);
        for v in [0.0_f64, 0.0, 0.0, 1.0, 0.0, 0.0] {
            proxy.extend_from_slice(&v.to_le_bytes());
        }
        proxy.extend_from_slice(&0.0_f64.to_le_bytes());
        proxy.extend_from_slice(&0.02_f64.to_le_bytes());
    }
    proxy
}

fn loft_cutout_or_proxy(function: &str, proxy_at: Option<(usize, bool)>) -> DecodeResult {
    use crate::test_support::{
        feature_with_groups, part_body, profile_group, slot_object, Object, Slot, EXTENT_CLASSES,
    };
    let mut body = part_body(function);
    let end = body.len();
    body.resize(end + 492, 0);
    body[end + 60..end + 64].copy_from_slice(&0x8000_0010_u32.to_le_bytes());
    body[end + 64..end + 68].copy_from_slice(&2_u32.to_le_bytes());
    body[end + 68..end + 72].copy_from_slice(&0x8000_0000_u32.to_le_bytes());
    let mut extra = Vec::new();
    for (index, height) in [0.0_f64, 0.020].into_iter().enumerate() {
        let at = end + 72 + 20 * index;
        if let Some((slot_index, with_edge)) = proxy_at.filter(|(s, _)| *s == index) {
            let pid = 310 + u32::try_from(slot_index).unwrap();
            body[at..at + 4].copy_from_slice(&pid.to_le_bytes());
            extra.push(Object {
                id: pid,
                form: 18,
                flags: 0,
                body: edge_proxy_bytes(with_edge),
            });
        } else {
            let set = LOFT_SET + 10 * u32::try_from(index).unwrap();
            body[at..at + 4].copy_from_slice(&(set + 1).to_le_bytes());
            extra.extend(profile_group(
                set,
                &frame(height),
                1,
                500 + 10 * u32::try_from(index).unwrap(),
                &circle(0.0, 0.005),
            ));
        }
    }
    let guide_count = end + 440 + 40;
    for (off, word) in [
        (guide_count - 4, 0x8000_0010_u32),
        (guide_count, 0),
        (guide_count + 4, 0x8000_0000),
    ] {
        body[off..off + 4].copy_from_slice(&word.to_le_bytes());
    }
    for (idx, off) in [140 + 40, 224 + 40].into_iter().enumerate() {
        let id = 400 + u32::try_from(idx).unwrap();
        body[end + off..end + off + 4].copy_from_slice(&id.to_le_bytes());
        extra.push(slot_object(id, Slot::Double(44.0)).unwrap());
    }
    decode(feature_with_groups(body, extra, &EXTENT_CLASSES))
}

#[test]
fn lofted_cutout_uses_cut_boolean_and_reports_assumed_loss() {
    let result = loft_cutout_or_proxy("JMLoftedCutoutFunction", None);
    let loft = loft(&result);
    assert!(matches!(
        loft.output.boolean,
        Some(Boolean::Apply {
            op: cadmpeg_ir::design::options::BooleanOp::Cut,
            ..
        })
    ));
    assert!(codes(&result).contains(
        &crate::loss::SolidEdgeLossCode::FeatureLoftCutoutAssumed
            .note("")
            .code
            .local_code()
            .to_owned()
    ));
}

#[test]
fn loft_accepts_edge_proxy_at_either_section_and_refuses_empty_proxy() {
    for index in [0, 1] {
        let result = loft_cutout_or_proxy("JMLoftedProtrusionFunction", Some((index, true)));
        let loft = loft(&result);
        assert_eq!(loft.sections.len(), 2);
        assert!(codes(&result).contains(
            &crate::loss::SolidEdgeLossCode::FeatureLoftProxySectionAssumed
                .note("")
                .code
                .local_code()
                .to_owned()
        ));
        let refused = loft_cutout_or_proxy("JMLoftedProtrusionFunction", Some((index, false)));
        assert!(matches!(
            operation(&refused),
            FeatureOperation::Unresolved { .. }
        ));
        assert!(codes(&refused).contains(&"feature.extent-unread".to_owned()));
    }
}
