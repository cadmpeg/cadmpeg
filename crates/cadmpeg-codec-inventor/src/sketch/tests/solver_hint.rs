// SPDX-License-Identifier: Apache-2.0
//! Solver hints in the constraint maps of perpendicular relations.

use super::hinted_relation;
use super::native_fallback::project_square_with;
use crate::sketch::SketchProjection as Projected;
use crate::sketch::{PmDcSketchConstraint, PERPENDICULAR_TYPE};
use crate::test_support::sketch_relations::rewired;

fn as_perpendicular(relation: &PmDcSketchConstraint, second: u32) -> PmDcSketchConstraint {
    rewired(relation, "perpendicular wire", |wire| {
        wire["kind"] = cadmpeg_core::json!({
            "form": "perpendicular",
            "first": wire["kind"]["first"].clone(),
            "second": {"index": second, "qualified": true},
            "orientation": 0,
        });
    })
}

fn project_square_with_hinted_perpendicular(code: u32) -> Projected {
    let mut relation = as_perpendicular(&hinted_relation(code), 9);
    relation.identity.type_id =
        crate::record_identity::RecordTypeId::from_bytes(PERPENDICULAR_TYPE);
    project_square_with(relation)
}

#[test]
fn a_perpendicular_relation_with_an_unknown_hint_code_transfers_as_a_native_relation() {
    let projected = project_square_with_hinted_perpendicular(3);
    assert_eq!(projected.unresolved_sketches, 0);
    assert_eq!(projected.unresolved_constraints, 0);
    assert_eq!(projected.relation_map_native, 1);
    assert_eq!(projected.reads.constraints.len(), 1);
    let relation = &projected.reads.constraints[0].design.relation;
    let cadmpeg_ir::design::ops::sketch::SketchRelation::Native { kind, .. } = relation else {
        panic!("native relation")
    };
    assert_eq!(kind.as_str(), "inventor:perpendicular");
}

fn with_perpendicular_kind(relation: &PmDcSketchConstraint) -> PmDcSketchConstraint {
    rewired(relation, "perpendicular wire", |wire| {
        wire["kind"] = cadmpeg_core::json!({
            "form": "perpendicular",
            "first": wire["kind"]["first"].clone(),
            "second": wire["kind"]["second"].clone(),
            "orientation": 0,
        });
    })
}

fn with_parallel_kind(relation: &PmDcSketchConstraint) -> PmDcSketchConstraint {
    rewired(relation, "parallel wire", |wire| {
        wire["kind"] = cadmpeg_core::json!({
            "form": "parallel",
            "first": wire["kind"]["first"].clone(),
            "second": wire["kind"]["second"].clone(),
            "orientation": 0,
        });
    })
}

#[test]
fn end_hint_codes_are_not_validated_as_references() {
    let coincident = hinted_relation(2);
    let perpendicular = with_perpendicular_kind(&coincident);
    let parallel = with_parallel_kind(&coincident);
    let references = crate::validate::sketch_constraint_references;
    assert_eq!(
        references(&parallel).len(),
        references(&perpendicular).len() + 1
    );
    assert_eq!(references(&coincident), references(&perpendicular));
}

#[test]
fn a_coincident_spline_hint_projects_only_when_the_parameter_evaluates_to_the_point() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::design::ops::sketch::{Operand, PlanarCurve, SketchRelation};
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::FinitePoint2;

    let spline_curve = PcurveNurbs::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            Point2::new(0.0, 0.0),
            Point2::new(10.0, 20.0),
            Point2::new(20.0, 0.0),
        ],
        None,
        false,
    )
    .expect("quadratic polynomial spline");
    let spline = super::test_entity(7, PlanarCurve::Nurbs(spline_curve));
    let start_point = super::test_entity(
        3,
        PlanarCurve::Point(FinitePoint2::new(Point2::new(0.0, 0.0)).expect("point")),
    );
    let mid_point = super::test_entity(
        3,
        PlanarCurve::Point(FinitePoint2::new(Point2::new(10.0, 10.0)).expect("point")),
    );
    let off_point = super::test_entity(
        3,
        PlanarCurve::Point(FinitePoint2::new(Point2::new(10.0, 11.0)).expect("point")),
    );
    let with_hint = |parameter: f64, code: u32| {
        rewired(&hinted_relation(code), "coincident hint", |wire| {
            let first = wire["kind"]["first"].clone();
            wire["header"]["scalar_map"]["entries"] = cadmpeg_core::json!([[first, parameter]]);
        })
    };
    let project = |constraint: &PmDcSketchConstraint, point: &crate::sketch::read::ReadEntity| {
        let entities =
            std::collections::HashMap::from([(("segment", 7), &spline), (("segment", 3), point)]);
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        crate::sketch::project_constraint(
            &ctx,
            constraint,
            &entities,
            &std::collections::HashMap::new(),
            &std::collections::BTreeMap::new(),
            &std::collections::HashSet::new(),
        )
        .expect("operands resolve")
        .expect("projection")
    };

    let at_start = project(&with_hint(0.0, 1), &start_point);
    assert_eq!(at_start.fallback, None);
    let crate::sketch::read::RelationDecision::Typed(relation) = &at_start.relation.decision else {
        panic!("expected typed coincident relation");
    };
    assert_eq!(
        *relation,
        SketchRelation::Coincident {
            a: Operand::Entity(spline.id.clone()),
            b: Operand::Entity(start_point.id.clone()),
        }
    );

    let at_mid = project(&with_hint(0.5, 2), &mid_point);
    assert_eq!(at_mid.fallback, None);
    assert!(matches!(
        at_mid.relation.decision,
        crate::sketch::read::RelationDecision::Typed(SketchRelation::Coincident { .. })
    ));

    let off_curve = project(&with_hint(0.5, 2), &off_point);
    assert_eq!(off_curve.fallback, Some(crate::sketch::NativeFallback::Map));

    let out_of_domain = project(&with_hint(1.5, 2), &start_point);
    assert_eq!(
        out_of_domain.fallback,
        Some(crate::sketch::NativeFallback::Map)
    );

    let line_entity = super::test_entity(7, super::test_line());
    let non_spline_entities = std::collections::HashMap::from([
        (("segment", 7), &line_entity),
        (("segment", 3), &start_point),
    ]);
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("projection context");
    let non_spline = crate::sketch::project_constraint(
        &ctx,
        &with_hint(0.0, 1),
        &non_spline_entities,
        &std::collections::HashMap::new(),
        &std::collections::BTreeMap::new(),
        &std::collections::HashSet::new(),
    )
    .expect("operands resolve")
    .expect("projection");
    assert_eq!(
        non_spline.fallback,
        Some(crate::sketch::NativeFallback::Map)
    );
}
