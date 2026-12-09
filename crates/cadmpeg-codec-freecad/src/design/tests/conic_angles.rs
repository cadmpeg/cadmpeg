// SPDX-License-Identifier: Apache-2.0
//! Sketch conic angle keys stored under a negative Z normal.

use super::sketches::conic_attributes;
use crate::design::sketch_curve::SketchCurve;

#[test]
fn negative_z_conic_angle_keys_other_than_angle_xu_charge_the_unreflected_reading() {
    type Case<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a str);
    let cases: [Case; 4] = [
        ("Part::GeomEllipse", &[("MajorAngle", "0.25")], "MajorAngle"),
        (
            "Part::GeomEllipse",
            &[("MajorAxisX", "1"), ("MajorAxisY", "1")],
            "MajorAxisX, MajorAxisY",
        ),
        (
            "Part::GeomArcOfHyperbola",
            &[("MajorAngle", "0.25")],
            "MajorAngle",
        ),
        (
            "Part::GeomArcOfParabola",
            &[("AxisAngle", "0.25")],
            "AxisAngle",
        ),
    ];
    for (kind, keys, named) in cases {
        let mut attributes = conic_attributes(&[
            ("CenterX", "0"),
            ("CenterY", "0"),
            ("MajorRadius", "2"),
            ("MinorRadius", "1"),
            ("Focal", "1"),
            ("StartAngle", "0.1"),
            ("EndAngle", "0.9"),
        ]);
        attributes.extend(conic_attributes(keys));
        let mut losses = Vec::new();
        assert!(!matches!(
            super::super::sketch_geometry(kind, &attributes, &mut losses),
            Ok(SketchCurve::Native { .. }) | Err(_)
        ));
        assert!(losses.is_empty(), "{kind} {named} under +Z");
        attributes.insert("NormalZ".to_owned(), "-1".to_owned());
        assert!(!matches!(
            super::super::sketch_geometry(kind, &attributes, &mut losses),
            Ok(SketchCurve::Native { .. }) | Err(_)
        ));
        assert_eq!(losses.len(), 1, "{kind} {named}");
        assert_eq!(losses[0].code.local_code(), "sketch.conic-normal-assumed");
        assert!(
            losses[0].message.starts_with(named),
            "{}",
            losses[0].message
        );
    }
    let mut attributes = conic_attributes(&[
        ("CenterX", "0"),
        ("CenterY", "0"),
        ("MajorRadius", "2"),
        ("MinorRadius", "1"),
        ("AngleXU", "0.25"),
        ("NormalZ", "-1"),
    ]);
    let mut losses = Vec::new();
    super::super::sketch_geometry("Part::GeomEllipse", &attributes, &mut losses).expect("ellipse");
    assert!(losses.is_empty());
    attributes.insert("MajorAngle".to_owned(), "0.25".to_owned());
    super::super::sketch_geometry("Part::GeomEllipse", &attributes, &mut losses).expect("ellipse");
    assert_eq!(losses.len(), 1);
}
