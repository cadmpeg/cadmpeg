//! Tests for the `typed_relations` module.

use super::{typed_marker_relation_definition, MarkerLoci};
use crate::design_read::relations::SketchConstraintDefinitionInput;
use crate::records::{SketchInputEntity, SketchInputKind, SketchInputLink};
use cadmpeg_test_support::ids::mint;
use std::collections::HashMap;

#[test]
fn ellipse_membership_rejects_nonfinite_intermediates() {
    use crate::design_read::sketches::{SketchEntity, SketchGeometryDefinition};
    use cadmpeg_ir::{
        design::ids::{SketchEntityId, SketchId},
        math::Point2,
        scalar::{Angle, Length},
    };
    let ellipse = |center| {
        SketchEntity::new(
            mint::<SketchEntityId>("sldprt:model:sketch-entity#ellipse-regression"),
            mint::<SketchId>("sldprt:model:sketch#ellipse-regression"),
            SketchGeometryDefinition::Ellipse {
                center,
                major_angle: Angle::new(0.).unwrap(),
                radii: crate::design_read::sketches::EllipseRadii {
                    major_radius: Length::new(1.).unwrap(),
                    minor_radius: Length::new(0.5).unwrap(),
                },
                bounds: None,
            }
            .try_into()
            .unwrap(),
        )
    };
    assert!(!super::sketch_entity_contains_point(
        &ellipse(Point2::new(-1e308, 0.)),
        Point2::new(1e308, 0.)
    ));
    assert!(super::sketch_entity_contains_point(
        &ellipse(Point2::new(0., 0.)),
        Point2::new(1., 0.)
    ));
    assert!(!super::sketch_entity_contains_point(
        &ellipse(Point2::new(0., 0.)),
        Point2::new(2., 0.)
    ));
}

#[test]
fn numerical_followup_membership_preserves_large_finite_geometry() {
    use crate::design_read::sketches::{SketchEntity, SketchGeometryDefinition};
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::math::Point2;
    let entity = |geometry: SketchGeometryDefinition| {
        SketchEntity::new(
            mint::<SketchEntityId>("sldprt:test:entity#numeric"),
            mint::<SketchId>("sldprt:test:sketch#numeric"),
            geometry.try_into().unwrap(),
        )
    };
    let line = entity(SketchGeometryDefinition::Line {
        start: Point2::new(0., 0.),
        end: Point2::new(1e200, 0.),
    });
    assert!(super::sketch_entity_contains_point(
        &line,
        Point2::new(5e199, 0.)
    ));
    assert!(!super::sketch_entity_contains_point(
        &line,
        Point2::new(5e199, 1.)
    ));
}

#[test]
fn both_ends_of_a_bounded_conic_lie_on_it() {
    use crate::design_read::sketches::{EllipseRadii, SketchEntity, SketchGeometryDefinition};
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::{Angle, Length};
    let entity = |geometry: SketchGeometryDefinition| {
        SketchEntity::new(
            mint::<SketchEntityId>("sldprt:test:entity#ends"),
            mint::<SketchId>("sldprt:test:sketch#ends"),
            geometry.try_into().unwrap(),
        )
    };
    let center = Point2::new(12.5, -3.25);
    let (major, minor) = (7.3_f64, 4.1_f64);
    let angle = |value| Angle::new(value).unwrap();
    let length = |value| Length::new(value).unwrap();
    let end = 1.5_f64;
    for step in 1..1000 {
        let start = 0.001 * f64::from(step);
        let arc = entity(SketchGeometryDefinition::Arc {
            center,
            radius: length(major),
            start_angle: angle(start),
            end_angle: angle(end),
        });
        let ellipse = entity(SketchGeometryDefinition::Ellipse {
            center,
            major_angle: angle(0.0),
            radii: EllipseRadii {
                major_radius: length(major),
                minor_radius: length(minor),
            },
            bounds: Some([angle(start), angle(end)]),
        });
        for (curve, across) in [(&arc, major), (&ellipse, minor)] {
            let at = |t: f64| Point2::new(center.u + major * t.cos(), center.v + across * t.sin());
            let on = |t| super::sketch_entity_contains_point(curve, at(t));
            assert!(on(start) && on(end), "start {start}");
            assert!(!on(start - 1.0e-6) && !on(end + 1.0e-6), "start {start}");
        }
    }
}

#[test]
fn binary_curve_relation_does_not_replace_point_handles_by_incident_curves() {
    use crate::records::{SketchInputLinks, SketchRelationKind};
    use cadmpeg_ir::design::ids::SketchEntityId;
    use cadmpeg_ir::design::stated_relation::SketchLocus;
    let context = cadmpeg_core::decode::test_support::service_decode_context();
    let mut relation = SketchInputEntity::new(
        "relation",
        "lane",
        0,
        0,
        SketchInputKind::Relation(SketchRelationKind::Tangent),
    );
    relation.links = SketchInputLinks::new(
        0,
        vec![
            SketchInputLink {
                local_id: 8,
                entity_ref: "first".into(),
            },
            SketchInputLink {
                local_id: 10,
                entity_ref: "second".into(),
            },
        ],
    );
    let first_curve = mint::<SketchEntityId>("synthetic:test:curve#first");
    let second_curve = mint::<SketchEntityId>("synthetic:test:curve#second");
    let loci = HashMap::from([
        (
            "first".into(),
            vec![SketchLocus::Start(first_curve.clone())],
        ),
        (
            "second".into(),
            vec![SketchLocus::End(second_curve.clone())],
        ),
    ]);
    for point_kind in [SketchInputKind::Point, SketchInputKind::ConstrainedPoint] {
        let first = SketchInputEntity::new("first", "lane", 1, 1, point_kind);
        let second = SketchInputEntity::new("second", "lane", 2, 2, point_kind);
        let markers = HashMap::from([
            (relation.id(), &relation),
            (first.id(), &first),
            (second.id(), &second),
        ]);
        let Some(SketchConstraintDefinitionInput::Native { operands, .. }) =
            typed_marker_relation_definition(
                &context,
                &relation,
                &markers,
                &MarkerLoci::new(loci.clone(), &markers),
            )
            .unwrap()
        else {
            panic!("point operands remain native");
        };
        assert_eq!(
            operands.iter().map(|x| x.object_index).collect::<Vec<_>>(),
            vec![Some(8), Some(10)]
        );
    }
    let first = SketchInputEntity::new("first", "lane", 1, 1, SketchInputKind::LineOrCircle);
    let second = SketchInputEntity::new("second", "lane", 2, 2, SketchInputKind::LineOrCircle);
    let markers = HashMap::from([
        (relation.id(), &relation),
        (first.id(), &first),
        (second.id(), &second),
    ]);
    assert!(matches!(typed_marker_relation_definition(
            &context,
            &relation,
            &markers,
            &MarkerLoci::new(loci.clone(), &markers),
        ).unwrap(),
        Some(SketchConstraintDefinitionInput::Tangent { first, second })
            if first == first_curve && second == second_curve));
}

#[test]
fn coincident_distinct_endpoint_markers_are_rejected() {
    let mut payload = vec![0_u8; 89];
    payload[..5].copy_from_slice(crate::resolved_features::SKETCH_MARKER);
    payload[5..13].fill(0xff);
    payload[13..17].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    payload[17..21].copy_from_slice(&1_u32.to_le_bytes());
    payload[23..27].copy_from_slice(&[0x04, 0x00, 0x02, 0x00]);
    payload[27..29].copy_from_slice(&1_u16.to_le_bytes());
    payload[29..31].copy_from_slice(&1_u16.to_le_bytes());
    payload[31..39].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00]);
    payload[48..56].copy_from_slice(&1.0_f64.to_le_bytes());
    payload[56..58].copy_from_slice(&1_u16.to_le_bytes());
    payload[58..60].copy_from_slice(&2_u16.to_le_bytes());
    payload[60..64].copy_from_slice(&1_u32.to_le_bytes());
    payload[64..72].copy_from_slice(&(-1.0_f64).to_le_bytes());
    payload[84..89].copy_from_slice(crate::resolved_features::SKETCH_MARKER);

    let mut curve = SketchInputEntity::new("curve", "lane", 0, 0, SketchInputKind::LineOrCircle);
    curve.feature_ref = Some("feat".into());
    let mut p1 = SketchInputEntity::new("p1", "lane", 1, 1, SketchInputKind::Point);
    p1.feature_ref = Some("feat".into());
    p1.coordinates_m = cadmpeg_ir::scalar::FiniteVector::new([1.0, 2.0]);
    let mut p2_same = SketchInputEntity::new("p2", "lane", 2, 2, SketchInputKind::Point);
    p2_same.feature_ref = Some("feat".into());
    p2_same.coordinates_m = cadmpeg_ir::scalar::FiniteVector::new([1.0, 2.0]);
    let mut p2_diff = p2_same.clone();
    p2_diff.coordinates_m = cadmpeg_ir::scalar::FiniteVector::new([3.0, 2.0]);

    assert_eq!(super::distinct_endpoints([&p1, &p2_same]), None);
    assert_eq!(
        super::distinct_endpoints([&p1, &p2_diff]),
        Some([&p1, &p2_diff])
    );
    assert_eq!(
        super::one_based_point_roster_line_endpoint_markers(&payload, &curve, &[&p1, &p2_same]),
        None
    );
    assert_eq!(
        super::one_based_point_roster_line_endpoint_markers(&payload, &curve, &[&p1, &p2_diff]),
        Some([&p1, &p2_diff])
    );
}
