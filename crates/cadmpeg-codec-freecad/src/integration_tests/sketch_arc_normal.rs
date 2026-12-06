// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityDefinition, Operand, PlanarCurve, SketchRelation,
};
use cadmpeg_ir::{Codec, DecodeOptions, DecodeResult};

use crate::test_support::test_archive::{archive, assert_valid_document};
use crate::FcstdCodec;

const POINT_TOLERANCE: f64 = 1.0e-12;

/// A closed profile: a bottom line, the given arc carrier from (40, 0) to
/// (40, 20) through (50, 10), a top line, and a left line, joined end to
/// start by coincident constraints.
fn decode_profile(arc: &str) -> DecodeResult {
    let document = format!(
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Profile" id="1"/></Objects>
<ObjectData Count="1"><Object name="Profile"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="4">
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="40" EndY="0"/></Geometry>
<Geometry type="Part::GeomArcOfCircle">{arc}</Geometry>
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="40" StartY="20" EndX="0" EndY="20"/></Geometry>
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="20" EndX="0" EndY="0"/></Geometry>
</GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="4">
<Constrain Type="1" First="0" FirstPos="2" Second="1" SecondPos="1"/>
<Constrain Type="1" First="1" FirstPos="2" Second="2" SecondPos="1"/>
<Constrain Type="1" First="2" FirstPos="2" Second="3" SecondPos="1"/>
<Constrain Type="1" First="3" FirstPos="2" Second="0" SecondPos="1"/>
</ConstraintList></Property>
</Properties></Object></ObjectData></Document>"#
    );
    FcstdCodec
        .decode(
            &mut Cursor::new(archive(&document)),
            &DecodeOptions::default(),
        )
        .expect("arc sketch")
}

fn assert_right_semicircle_profile(decoded: &DecodeResult) {
    let design = &decoded.ir().design;
    assert_eq!(design.sketches.len(), 1);
    let curves: Vec<_> = design
        .sketch_entities
        .iter()
        .filter_map(|entity| match &entity.definition {
            EntityDefinition::Free(curve) if !matches!(curve, PlanarCurve::Point(_)) => {
                Some((&entity.id, curve))
            }
            _ => None,
        })
        .collect();
    assert_eq!(curves.len(), 4);
    assert_eq!(design.sketch_constraints.len(), 4);
    let (line, _) = curves[0];
    let Some((
        arc,
        PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        },
    )) = curves
        .iter()
        .find(|(_, curve)| matches!(curve, PlanarCurve::Arc { .. }))
        .copied()
    else {
        panic!("circular arc")
    };
    assert!((start.get() + std::f64::consts::FRAC_PI_2).abs() < POINT_TOLERANCE);
    assert!((end.get() - std::f64::consts::FRAC_PI_2).abs() < POINT_TOLERANCE);
    for (angle, expected) in [
        (start.get(), [40.0, 0.0]),
        (f64::midpoint(start.get(), end.get()), [50.0, 10.0]),
        (end.get(), [40.0, 20.0]),
    ] {
        assert!(
            (center.get().u + radius.get() * angle.cos() - expected[0]).abs() < POINT_TOLERANCE
        );
        assert!(
            (center.get().v + radius.get() * angle.sin() - expected[1]).abs() < POINT_TOLERANCE
        );
    }

    let point = |id: &SketchEntityId| {
        let entity = design
            .sketch_entities
            .iter()
            .find(|entity| &entity.id == id)
            .expect("constraint operand entity");
        let EntityDefinition::Free(PlanarCurve::Point(position)) = &entity.definition else {
            panic!("coincident operand is a point")
        };
        (entity, position.get())
    };
    let has_role = |entity: &cadmpeg_ir::design::ops::sketch::SketchEntity<_>,
                    of: &SketchEntityId,
                    role: DefiningRole| {
        entity
            .roles
            .iter()
            .any(|candidate| &candidate.of == of && candidate.role == role)
    };
    let joint = design
        .sketch_constraints
        .iter()
        .find_map(|constraint| {
            let SketchRelation::Coincident {
                a: Operand::Entity(a),
                b: Operand::Entity(b),
            } = &constraint.relation
            else {
                return None;
            };
            let (a, a_position) = point(a);
            has_role(a, line, DefiningRole::End).then(|| (point(b), a_position))
        })
        .expect("coincident constraint at the end of the bottom line");
    let ((arc_start, arc_start_position), line_end_position) = joint;
    assert!(has_role(arc_start, arc, DefiningRole::Start));
    assert!((line_end_position.u - 40.0).abs() < POINT_TOLERANCE);
    assert!(line_end_position.v.abs() < POINT_TOLERANCE);
    assert!((arc_start_position.u - line_end_position.u).abs() < POINT_TOLERANCE);
    assert!((arc_start_position.v - line_end_position.v).abs() < POINT_TOLERANCE);

    assert!(decoded.report().losses.is_empty());
    assert_valid_document(decoded.ir());
}

#[test]
fn negative_z_arc_keeps_right_semicircle_and_connected_sketch() {
    let decoded = decode_profile(
        r#"<ArcOfCircle CenterX="40" CenterY="10" CenterZ="0" NormalX="0" NormalY="0" NormalZ="-1" AngleXU="-0" Radius="10" StartAngle="1.5707963267948966" EndAngle="4.7123889803846897"/>"#,
    );
    assert_right_semicircle_profile(&decoded);
}

#[test]
fn absent_normal_arc_with_parameter_bounds_keeps_right_semicircle() {
    let decoded = decode_profile(
        r#"<ArcOfCircle CenterX="40" CenterY="10" Radius="10" FirstParameter="-1.5707963267948966" LastParameter="1.5707963267948966"/>"#,
    );
    assert_right_semicircle_profile(&decoded);
}

#[test]
fn malformed_or_off_axis_arc_normal_keeps_arc_with_assumed_sense() {
    for normal in [
        r#"NormalX="0" NormalY="0" NormalZ="nan""#,
        r#"NormalX="0" NormalY="0" NormalZ="-1x""#,
        r#"NormalX="1" NormalY="0" NormalZ="0""#,
        r#"NormalX="bad" NormalY="0" NormalZ="-1""#,
        r#"NormalX="0.6" NormalY="0" NormalZ="-0.8""#,
    ] {
        let decoded = decode_profile(&format!(
            r#"<ArcOfCircle CenterX="40" CenterY="10" CenterZ="0" {normal} AngleXU="0" Radius="10" StartAngle="1.5707963267948966" EndAngle="4.7123889803846897"/>"#
        ));
        let design = &decoded.ir().design;
        let (center, radius, start, end) = design
            .sketch_entities
            .iter()
            .find_map(|entity| match &entity.definition {
                EntityDefinition::Free(PlanarCurve::Arc {
                    center,
                    radius,
                    start,
                    end,
                }) => Some((center, radius, start, end)),
                _ => None,
            })
            .expect("arc with assumed normal");
        assert!((center.get().u - 40.0).abs() < POINT_TOLERANCE);
        assert!((center.get().v - 10.0).abs() < POINT_TOLERANCE);
        assert!((radius.get() - 10.0).abs() < POINT_TOLERANCE);
        let expected = if normal.contains("-0.8") || normal.contains("NormalZ=\"-1\"") {
            [-std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2]
        } else {
            [
                std::f64::consts::FRAC_PI_2,
                3.0 * std::f64::consts::FRAC_PI_2,
            ]
        };
        assert!(
            (start.get() - expected[0]).abs() < POINT_TOLERANCE,
            "{normal}"
        );
        assert!(
            (end.get() - expected[1]).abs() < POINT_TOLERANCE,
            "{normal}"
        );
        let losses: Vec<_> = decoded
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code.local_code() == "sketch.conic-normal-assumed")
            .collect();
        assert_eq!(losses.len(), 1, "{normal}");
        assert!(losses[0].message.contains("Normal"));
        assert!(losses[0]
            .message
            .contains(if expected[0] < 0.0 { "-Z" } else { "+Z" }));
        assert!(!decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == "sketch.native-geometry"));
        assert_valid_document(decoded.ir());
    }
}
