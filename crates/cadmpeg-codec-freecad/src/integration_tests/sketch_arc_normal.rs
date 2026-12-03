// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::test_archive::{archive, assert_valid_document};
use crate::FcstdCodec;

const POINT_TOLERANCE: f64 = 1.0e-12;

#[test]
fn negative_z_arc_keeps_right_semicircle_and_connected_sketch() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Profile" id="1"/></Objects>
<ObjectData Count="1"><Object name="Profile"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="4">
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="40" EndY="0"/></Geometry>
<Geometry type="Part::GeomArcOfCircle"><ArcOfCircle CenterX="40" CenterY="10" CenterZ="0" NormalX="0" NormalY="0" NormalZ="-1" AngleXU="-0" Radius="10" StartAngle="1.5707963267948966" EndAngle="4.7123889803846897"/></Geometry>
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="40" StartY="20" EndX="0" EndY="20"/></Geometry>
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="20" EndX="0" EndY="0"/></Geometry>
</GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="4">
<Constrain Type="1" First="0" FirstPos="2" Second="1" SecondPos="1"/>
<Constrain Type="1" First="1" FirstPos="2" Second="2" SecondPos="1"/>
<Constrain Type="1" First="2" FirstPos="2" Second="3" SecondPos="1"/>
<Constrain Type="1" First="3" FirstPos="2" Second="0" SecondPos="1"/>
</ConstraintList></Property>
</Properties></Object></ObjectData></Document>"#;
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("negative Z arc sketch");
    let design = &decoded.ir().design;
    assert_eq!(design.sketches.len(), 1);
    let curves: Vec<_> = design
        .sketch_entities
        .iter()
        .filter_map(|entity| {
            if let EntityDefinition::Free(curve) = &entity.definition {
                (!matches!(curve, PlanarCurve::Point(_))).then_some(curve)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(curves.len(), 4);
    assert_eq!(design.sketch_constraints.len(), 4);
    let Some(PlanarCurve::Arc {
        center,
        radius,
        start,
        end,
    }) = curves
        .iter()
        .find(|curve| matches!(curve, PlanarCurve::Arc { .. }))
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
    assert!(decoded.report().losses.is_empty());
    assert_valid_document(decoded.ir());
}
