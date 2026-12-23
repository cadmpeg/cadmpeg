// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeSet;

use cadmpeg_ir::math::{Point3, Vector3};

use super::{read, Sources};
use crate::design::dimensions::{
    MeasuredMembers, RepeatedMeasure, ReplacedMeasures, TypedFrameConflicts,
};
use crate::design::sketches::SketchConstraintDefinition;
use crate::loss::F3dLossCode;
use crate::records::references::DesignClassTag;
use crate::records::sketch_geometry::{SketchCurveGeometry, SketchCurveIdentity};
use crate::records::sketch_placement::{
    DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
};

mod typed_frames;

fn placement(scope: &str) -> DesignSketchPlacement {
    DesignSketchPlacement {
        display_name: None,
        frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
        id: format!("{scope}:placement#0"),
        scope_record_index: None,
        entity_id: "Sketch_42".to_owned().try_into().unwrap(),
        visibility: None,
        class_tag: DesignClassTag::try_from("256".to_owned()).unwrap(),
        record_index: 1,
        paired_class_tag: DesignClassTag::try_from("257".to_owned()).unwrap(),
    }
}

fn line(scope: &str, record_index: u32, owner: u32, fixed: bool) -> SketchCurveIdentity {
    SketchCurveIdentity {
        id: format!("{scope}:curve#{record_index}"),
        record_index,
        owner_reference: Some(owner),
        geometry_group: None,
        class_tag: DesignClassTag::try_from("375".to_owned()).unwrap(),
        byte_offset: 0,
        geometry_offset: 0,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::new(u64::from(record_index)).unwrap(),
        secondary_id: 0,
        geometry: Some(
            SketchCurveGeometry::line(
                Point3::new(0.0, f64::from(record_index), 0.0),
                Point3::new(10.0, f64::from(record_index), 0.0),
                Vector3::new(1.0, 0.0, 0.0).unit().unwrap(),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        ),
        planar_z_noise: None,
        tail_marker: Some(0),
        construction: Some(false),
        fixed: Some(fixed),
    }
}

fn read_curves(
    placements: &[DesignSketchPlacement],
    curves: &[SketchCurveIdentity],
) -> (super::Sketches, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let foot_origin = BTreeSet::new();
    let sources = Sources {
        features: &[],
        placements,
        foot_origin: &foot_origin,
        points: &[],
        curves,
        texts: &[],
        surfaces: &[],
        relations: &[],
        parameters: &[],
        owners: &[],
        companions: &[],
        pairs: &[],
        null_pairs: &[],
        groups: &[],
        annotation_frames: &[],
        presentation_frames: &[],
        recipe_records: &[],
        linear_tolerance: 1.0e-6,
    };
    let mut losses = Vec::new();
    let sketches = crate::test_support::with_decode_context(|ctx| read(ctx, &sources, &mut losses))
        .expect("sketches read");
    (sketches, losses)
}

#[test]
fn a_fixed_line_states_a_fixed_relation_of_its_entity() {
    let scope = crate::ids::native_scope("FusionAssetName[Active]/Design1/BulkStream.dat");
    let curves = [line(&scope, 10, 42, true), line(&scope, 11, 42, false)];
    let (sketches, losses) = read_curves(&[placement(&scope)], &curves);
    let fixed = format!("{scope}:curve#10");
    let entity = sketches
        .entities
        .iter()
        .find(|entity| entity.native_ref.as_deref() == Some(fixed.as_str()))
        .expect("fixed line entity");
    let stated = sketches
        .constraints
        .iter()
        .filter_map(|constraint| match &constraint.definition {
            SketchConstraintDefinition::Fixed { entity } => {
                Some((entity, constraint.native_ref.as_deref()))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(stated, [(entity.id(), Some(fixed.as_str()))]);
    assert!(losses
        .iter()
        .all(|loss| loss.code != F3dLossCode::SketchFixedLineUnprojected.kind()));
    let assumed = losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::SketchFixedLineAssumed.kind())
        .collect::<Vec<_>>();
    assert_eq!(assumed.len(), 1, "{losses:?}");
    assert!(assumed[0]
        .message
        .starts_with(&format!("1 planar sketch line(s) in {scope} store")));
}

#[test]
fn a_fixed_line_without_a_planar_entity_keeps_its_unprojected_loss() {
    let scope = crate::ids::native_scope("FusionAssetName[Active]/Design1/BulkStream.dat");
    let curves = [line(&scope, 10, 43, true)];
    let (sketches, losses) = read_curves(&[placement(&scope)], &curves);
    assert!(sketches.constraints.is_empty());
    assert!(losses
        .iter()
        .all(|loss| loss.code != F3dLossCode::SketchFixedLineAssumed.kind()));
    let unprojected = losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::SketchFixedLineUnprojected.kind())
        .collect::<Vec<_>>();
    assert_eq!(unprojected.len(), 1);
    assert!(unprojected[0]
        .message
        .starts_with(&format!("1 planar sketch line(s) in {scope} store")));
}

fn circle(scope: &str, record_index: u32, owner: u32, fixed: bool) -> SketchCurveIdentity {
    SketchCurveIdentity {
        geometry: Some(
            SketchCurveGeometry::arc(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                f64::from(record_index),
                0.0,
                std::f64::consts::TAU,
            )
            .unwrap(),
        ),
        ..line(scope, record_index, owner, fixed)
    }
}

#[test]
fn a_fixed_circle_states_a_fixed_relation_of_its_entity() {
    let scope = crate::ids::native_scope("FusionAssetName[Active]/Design1/BulkStream.dat");
    let curves = [circle(&scope, 10, 42, true), circle(&scope, 11, 42, false)];
    let (sketches, losses) = read_curves(&[placement(&scope)], &curves);
    let fixed = format!("{scope}:curve#10");
    let entity = sketches
        .entities
        .iter()
        .find(|entity| entity.native_ref.as_deref() == Some(fixed.as_str()))
        .expect("the circle projects");
    let stated = sketches
        .constraints
        .iter()
        .filter_map(|constraint| match &constraint.definition {
            SketchConstraintDefinition::Fixed { entity } => {
                Some((entity, constraint.native_ref.as_deref()))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(stated, [(entity.id(), Some(fixed.as_str()))]);
    assert!(losses
        .iter()
        .all(|loss| loss.code != F3dLossCode::SketchFixedLineUnprojected.kind()));
    let assumed = losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::SketchFixedArcAssumed.kind())
        .collect::<Vec<_>>();
    assert_eq!(assumed.len(), 1, "{losses:?}");
    assert!(assumed[0]
        .message
        .starts_with(&format!("1 circular sketch curve(s) in {scope} store")));
}

#[test]
fn a_fixed_circle_without_a_planar_entity_keeps_its_unprojected_loss() {
    let scope = crate::ids::native_scope("FusionAssetName[Active]/Design1/BulkStream.dat");
    let curves = [circle(&scope, 10, 43, true)];
    let (sketches, losses) = read_curves(&[placement(&scope)], &curves);
    assert!(sketches.constraints.is_empty());
    assert!(losses
        .iter()
        .all(|loss| loss.code != F3dLossCode::SketchFixedArcAssumed.kind()));
    let unprojected = losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::SketchFixedLineUnprojected.kind())
        .collect::<Vec<_>>();
    assert_eq!(unprojected.len(), 1);
    assert!(unprojected[0]
        .message
        .starts_with(&format!("1 circular sketch curve(s) in {scope} store")));
}

#[test]
fn typed_frame_notes_name_each_frame_up_to_the_bound() {
    let all = (0..=super::TYPED_FRAME_NOTES)
        .map(|ordinal| format!("frame#{ordinal}"))
        .collect::<Vec<_>>();
    let charge = |conflicts: &TypedFrameConflicts| {
        let mut losses = Vec::new();
        super::charge_typed_frame_conflicts(conflicts, &mut losses);
        losses
    };
    let kept = |frames: &[String]| TypedFrameConflicts {
        kept: frames.to_vec(),
        replaced: Vec::new(),
    };
    let replaced = |frames: &[String]| TypedFrameConflicts {
        kept: Vec::new(),
        replaced: frames
            .iter()
            .map(|frame| ReplacedMeasures {
                frame: frame.clone(),
                measures: [
                    RepeatedMeasure {
                        constraint: "constraint#1".to_owned(),
                        members: MeasuredMembers::Lines(2),
                    },
                    RepeatedMeasure {
                        constraint: "constraint#2".to_owned(),
                        members: MeasuredMembers::CarrierLines(3),
                    },
                ]
                .into(),
            })
            .collect(),
    };
    for (code, keeps, note, rest) in [
        (
            F3dLossCode::DimensionCompanionRelationAssumed,
            true,
            "states a relation other than the kept relation of its parameter; the companion relation is kept.",
            "state a relation other than the kept relation of their parameter; the companion relation is kept.",
        ),
        (
            F3dLossCode::DimensionFrameRelationAssumed,
            false,
            "states one relation of its parameter, which replaces the repeated relation constraint#1 over 2 lines that are each as long as the value and the repeated relation constraint#2 over 3 lines on two parallel carriers that are the value apart.",
            "each state one relation of their parameter, which replaces a repeated relation.",
        ),
    ] {
        let conflicts = |frames: &[String]| {
            if keeps {
                kept(frames)
            } else {
                replaced(frames)
            }
        };
        let losses = charge(&conflicts(&all[..super::TYPED_FRAME_NOTES]));
        assert_eq!(losses.len(), super::TYPED_FRAME_NOTES);
        assert!(losses
            .iter()
            .zip(&all)
            .all(|(loss, frame)| loss.code == code.kind()
                && loss.message == format!("Typed-reference dimension frame {frame} {note}")));
        let losses = charge(&conflicts(&all));
        assert_eq!(losses.len(), super::TYPED_FRAME_NOTES + 1);
        assert_eq!(
            losses[super::TYPED_FRAME_NOTES].message,
            format!("1 further typed-reference dimension frame(s) {rest}")
        );
    }
    assert!(charge(&TypedFrameConflicts::default()).is_empty());
}
