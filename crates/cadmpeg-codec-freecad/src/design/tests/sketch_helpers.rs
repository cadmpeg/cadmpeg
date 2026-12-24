// SPDX-License-Identifier: Apache-2.0
//! The poles and knots that internal alignments name on a sketch spline.

use std::fmt::Write as _;

use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityDefinition, Planar, PlanarCurve, SketchEntity, SketchRelation,
};
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::CadIr;

use crate::test_support::decode_valid;
use crate::test_support::test_archive::archive;

const POINT_TOLERANCE: f64 = 1.0e-12;

/// A sketch with the spline of `poles` and `knots`, each knot a value and a
/// multiplicity, and a point aligned to each of the knots `aligned`.
fn spline(periodic: bool, poles: &[[f64; 2]], knots: &[(f64, usize)], aligned: &[usize]) -> CadIr {
    let mut lanes = String::new();
    for [x, y] in poles {
        write!(lanes, r#"<Pole X="{x}" Y="{y}" Z="0" Weight="1"/>"#).unwrap();
    }
    for (value, multiplicity) in knots {
        write!(lanes, r#"<Knot Value="{value}" Mult="{multiplicity}"/>"#).unwrap();
    }
    let mut points = String::new();
    let mut constraints = String::new();
    for (entity, knot) in aligned.iter().enumerate() {
        points.push_str(
            r#"<Geometry type="Part::GeomPoint"><GeomPoint X="0" Y="0" Z="0"/><Construction value="1"/></Geometry>"#,
        );
        write!(
            constraints,
            r#"<Constrain Name="" Type="15" InternalAlignmentType="10" InternalAlignmentIndex="{knot}" First="{}" FirstPos="1" Second="0" SecondPos="0"/>"#,
            entity + 1
        )
        .unwrap();
    }
    decode_valid(&archive(&format!(
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="{}">
<Geometry type="Part::GeomBSplineCurve"><BSplineCurve PolesCount="{}" KnotsCount="{}" Degree="2" IsPeriodic="{}">{lanes}</BSplineCurve></Geometry>
{points}</GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="{}">{constraints}</ConstraintList></Property>
</Properties></Object></ObjectData></Document>"#,
        1 + aligned.len(),
        poles.len(),
        knots.len(),
        u8::from(periodic),
        aligned.len(),
    )))
}

/// The spline of `ir` that `of` names.
fn curve_of<'a>(ir: &'a CadIr, of: &cadmpeg_ir::design::ids::SketchEntityId) -> &'a PcurveNurbs {
    let entity = ir
        .design
        .sketch_entities
        .iter()
        .find(|entity| entity.id == *of)
        .expect("the parent of a helper");
    let EntityDefinition::Free(PlanarCurve::Nurbs(curve)) = &entity.definition else {
        panic!("{:?}", entity.definition)
    };
    curve
}

/// The knot values that the helpers of `ir` name, in the order of their
/// entities.
fn knot_values(ir: &CadIr) -> Vec<f64> {
    ir.design
        .sketch_entities
        .iter()
        .flat_map(|entity| &entity.roles)
        .filter_map(|role| match role.role {
            DefiningRole::Knot(index) => {
                Some(curve_of(ir, &role.of).knots().as_slice()[usize::try_from(index).unwrap()])
            }
            _ => None,
        })
        .collect()
}

fn native_alignments(ir: &CadIr) -> usize {
    ir.design
        .sketch_constraints
        .iter()
        .filter(|constraint| {
            matches!(&constraint.relation, SketchRelation::Native { kind, .. }
                if kind.as_str() == "fcstd:internal_alignment")
        })
        .count()
}

#[test]
fn a_knot_alignment_counts_the_distinct_knots() {
    let ir = spline(
        false,
        &[[0.0, 0.0], [1.0, 2.0], [2.0, 2.0], [3.0, 1.0], [4.0, 0.0]],
        &[(0.0, 3), (1.0, 2), (2.0, 3)],
        &[0, 1, 2],
    );
    assert_eq!(knot_values(&ir), [0.0, 1.0, 2.0]);
}

#[test]
fn a_knot_alignment_of_a_periodic_spline_counts_from_its_start() {
    let ir = spline(
        true,
        &[[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]],
        &[(0.0, 1), (1.0, 1), (2.0, 1), (3.0, 1), (4.0, 1)],
        &[0, 1, 4],
    );
    assert_eq!(knot_values(&ir), [0.0, 1.0, 4.0]);
}

#[test]
fn a_knot_alignment_past_the_stored_knots_stays_native() {
    for periodic in [false, true] {
        let knots: &[(f64, usize)] = if periodic {
            &[(0.0, 1), (1.0, 1), (2.0, 1), (3.0, 1)]
        } else {
            &[(0.0, 3), (1.0, 3)]
        };
        let ir = spline(
            periodic,
            &[[0.0, 0.0], [1.0, 2.0], [2.0, 0.0]],
            knots,
            &[knots.len()],
        );
        assert!(knot_values(&ir).is_empty());
        assert_eq!(native_alignments(&ir), 1);
    }
}

/// The helpers that the application stored lie on the poles and the knots
/// that their roles name, and each pole circle has the pole's weight as its
/// radius.
#[test]
fn stored_helpers_lie_at_the_poles_and_knots_they_name() {
    let ir = decode_valid(include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../corpus/freecad_fcstd/fixtures/sketch_constraints.FCStd"
    )));
    let near = |a: cadmpeg_ir::math::Point2, b: cadmpeg_ir::math::Point2| {
        (a.u - b.u).abs() < POINT_TOLERANCE && (a.v - b.v).abs() < POINT_TOLERANCE
    };
    let held = |entity: &SketchEntity<Planar>| {
        let EntityDefinition::Free(curve) = &entity.definition else {
            panic!("{:?}", entity.definition)
        };
        curve.clone()
    };
    let (mut poles, mut knots) = (0, 0);
    for entity in &ir.design.sketch_entities {
        for role in &entity.roles {
            match role.role {
                DefiningRole::Pole(index) => {
                    let index = usize::try_from(index).unwrap();
                    let curve = curve_of(&ir, &role.of);
                    let PlanarCurve::Circle { center, radius } = held(entity) else {
                        panic!("a pole circle")
                    };
                    assert!(near(center.get(), curve.control_points()[index].get()));
                    let weights = curve.pole_rows().weights().expect("a rational spline");
                    assert!((radius.get() - weights[index]).abs() < POINT_TOLERANCE);
                    poles += 1;
                }
                DefiningRole::Knot(index) => {
                    let curve = curve_of(&ir, &role.of);
                    let all = curve.knots().as_slice();
                    let control_points = curve.control_points();
                    let PlanarCurve::Point(point) = held(entity) else {
                        panic!("a knot point")
                    };
                    let value = all[usize::try_from(index).unwrap()];
                    let expected = if value == all[0] {
                        control_points[0]
                    } else {
                        assert_eq!(value, all[all.len() - 1]);
                        control_points[control_points.len() - 1]
                    };
                    assert!(near(point.get(), expected.get()));
                    knots += 1;
                }
                _ => {}
            }
        }
    }
    assert_eq!((poles, knots), (4, 2));
}
