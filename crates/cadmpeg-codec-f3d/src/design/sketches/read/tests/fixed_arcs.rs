// SPDX-License-Identifier: Apache-2.0
//! Circular curves that store the fixed state, and the points on them
//! (`f3d.md` §3.1, DR-4486).

use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;

use super::{line, placement, read_geometry};
use crate::design::sketches::SketchConstraintDefinition;
use crate::loss::F3dLossCode;
use crate::records::references::DesignClassTag;
use crate::records::sketch_geometry::{
    SketchCurveGeometry, SketchCurveIdentity, SketchPoint, SketchPointClosure,
    SketchPointCompanion, SketchPointDraft, SketchPointRecordForm,
};

fn scope() -> String {
    crate::ids::native_scope("FusionAssetName[Active]/Design1/BulkStream.dat")
}

fn circle(scope: &str, record_index: u32, owner: u32, fixed: Option<bool>) -> SketchCurveIdentity {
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
        fixed,
        ..line(scope, record_index, owner, false)
    }
}

/// A point at `u` on the U axis that sets flag lanes 3 and 4 and names
/// `curves`.
fn flagged_point(scope: &str, record_index: u32, u: f64, curves: &[u32]) -> SketchPoint {
    let mut record_form = SketchPointRecordForm::version11(
        u64::from(record_index),
        SketchPointClosure::Selector0State1,
        None,
        0.0,
    );
    if let SketchPointRecordForm::Version11 { flags, .. } = &mut record_form {
        flags[3] = true;
        flags[4] = true;
    }
    SketchPoint::try_from(SketchPointDraft {
        id: format!("{scope}:sketch-point#{record_index}"),
        record_index,
        owner_reference: Some(42),
        geometry_group: None,
        class_tag: DesignClassTag::try_from("256".to_owned()).unwrap(),
        byte_offset: u64::from(record_index),
        coordinate_offset: 141,
        companion: SketchPointCompanion {
            incident_curves: curves.to_vec(),
        },
        record_form,
        paired_reference: 0,
        coordinates: Point2::new(u, 0.0),
    })
    .unwrap()
}

fn notes(losses: &[LossNote], code: F3dLossCode) -> Vec<&str> {
    losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .map(|loss| loss.message.as_str())
        .collect()
}

#[test]
fn a_fixed_circle_states_a_fixed_relation_of_its_entity() {
    let scope = scope();
    let curves = [
        circle(&scope, 10, 42, Some(true)),
        circle(&scope, 11, 42, None),
    ];
    let (sketches, losses) = read_geometry(&[placement(&scope)], &[], &curves);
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
    assert!(notes(&losses, F3dLossCode::SketchFixedLineAssumed).is_empty());
    assert!(notes(&losses, F3dLossCode::SketchFixedLineUnprojected).is_empty());
}

#[test]
fn a_fixed_circle_without_a_planar_entity_states_its_unprojected_loss() {
    let scope = scope();
    let point = flagged_point(&scope, 20, 0.0, &[10]);
    let curves = [circle(&scope, 10, 43, Some(true))];
    let (sketches, losses) = read_geometry(&[placement(&scope)], &[point], &curves);
    assert!(sketches.constraints.is_empty());
    let [unprojected] = notes(&losses, F3dLossCode::SketchFixedLineUnprojected)[..] else {
        panic!("one loss: {losses:#?}");
    };
    assert!(unprojected.starts_with(&format!("1 circular sketch curve(s) in {scope} store")));
    assert_eq!(
        notes(&losses, F3dLossCode::SketchFixedLaneUnassigned).len(),
        1
    );
}

#[test]
fn the_flagged_centre_of_a_fixed_circle_is_not_counted() {
    let scope = scope();
    let curves = [
        circle(&scope, 10, 42, Some(true)),
        circle(&scope, 11, 42, None),
    ];
    let points = [
        flagged_point(&scope, 20, 0.0, &[10]),
        flagged_point(&scope, 21, 0.0, &[11, 10]),
    ];
    let (_, losses) = read_geometry(&[placement(&scope)], &points, &curves);
    assert!(notes(&losses, F3dLossCode::SketchFixedLaneUnassigned).is_empty());
}

/// Fixing a circular curve flags its centre point only, and fixing a line
/// flags no point.
#[test]
fn another_flagged_point_keeps_its_unassigned_loss() {
    let scope = scope();
    let curves = [
        circle(&scope, 10, 42, Some(true)),
        circle(&scope, 12, 42, None),
        line(&scope, 13, 42, true),
    ];
    for (case, point) in [
        (
            "on the fixed circle",
            flagged_point(&scope, 20, 10.0, &[10]),
        ),
        ("on no curve", flagged_point(&scope, 21, 0.0, &[])),
        (
            "a free circle's centre",
            flagged_point(&scope, 22, 0.0, &[12]),
        ),
        (
            "the end of a fixed line",
            flagged_point(&scope, 23, 0.0, &[13]),
        ),
    ] {
        let points = [flagged_point(&scope, 30, 0.0, &[10]), point];
        let (_, losses) = read_geometry(&[placement(&scope)], &points, &curves);
        let [unassigned] = notes(&losses, F3dLossCode::SketchFixedLaneUnassigned)[..] else {
            panic!("{case}: {losses:#?}");
        };
        assert!(
            unassigned.starts_with(&format!("1 sketch point(s) in {scope} store")),
            "{case}"
        );
    }
}

#[test]
fn a_fixed_curve_accounts_for_no_point_of_another_stream() {
    let first = scope();
    let second = crate::ids::native_scope("FusionAssetName[Active]/Design2/BulkStream.dat");
    let curves = [circle(&first, 10, 42, Some(true))];
    let points = [flagged_point(&second, 20, 0.0, &[10])];
    let (_, losses) = read_geometry(&[placement(&first)], &points, &curves);
    let [unassigned] = notes(&losses, F3dLossCode::SketchFixedLaneUnassigned)[..] else {
        panic!("one loss: {losses:#?}");
    };
    assert!(unassigned.starts_with(&format!("1 sketch point(s) in {second} store")));
}
