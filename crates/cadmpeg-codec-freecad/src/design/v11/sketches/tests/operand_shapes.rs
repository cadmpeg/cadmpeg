// SPDX-License-Identifier: Apache-2.0
//! Constraints whose operands do not have the shapes of a typed relation.

use cadmpeg_ir::design::ops::sketch::SketchRelation;

use super::{charges, decode, relations, with_constraint};

/// A relation whose operands do not have the shapes that its typed form needs
/// stays native with its operands and its parameter, and the document is
/// valid.
#[test]
fn a_constraint_on_curves_its_typed_relation_does_not_hold_stays_native() {
    let ellipse = |x: u32| {
        format!(
            r#"<Geometry type="Part::GeomEllipse"><Ellipse CenterX="{x}" CenterY="0" MajorRadius="4" MinorRadius="2" MajorAxisX="1" MajorAxisY="0"/><Construction value="0"/></Geometry>"#
        )
    };
    let (first, second) = (ellipse(20), ellipse(40));
    let point = r#"<Geometry type="Part::GeomCircle"><Circle CenterX="1" CenterY="2" Radius="0"/><Construction value="1"/></Geometry>"#;
    for (constraint, kind, fact, valued) in [
        (
            r#"<Constrain Name="" Type="12" First="3" FirstPos="0" Second="4" SecondPos="0"/>"#,
            "fcstd:equal",
            "equates operands",
            false,
        ),
        (
            r#"<Constrain Name="" Type="12" First="0" FirstPos="0" Second="2" SecondPos="0"/>"#,
            "fcstd:equal",
            "equates operands",
            false,
        ),
        (
            r#"<Constrain Name="" Type="11" First="5" FirstPos="0" Value="3"/>"#,
            "fcstd:radius",
            "measures the radius",
            true,
        ),
        (
            r#"<Constrain Name="" Type="2" First="2" FirstPos="0"/>"#,
            "fcstd:horizontal",
            "orients neither",
            false,
        ),
        (
            r#"<Constrain Name="" Type="5" First="2" FirstPos="3" Second="3" SecondPos="3"/>"#,
            "fcstd:tangent",
            "is a tangency of operands",
            false,
        ),
        (
            r#"<Constrain Name="" Type="5" First="0" FirstPos="0" Second="5" SecondPos="0"/>"#,
            "fcstd:tangent",
            "is a tangency of operands",
            false,
        ),
        (
            r#"<Constrain Name="" Type="9" First="0" FirstPos="0" Second="2" SecondPos="0" Value="1.5"/>"#,
            "fcstd:angle",
            "measures an angle of curves that are not lines",
            true,
        ),
    ] {
        let document = with_constraint(&[&first, &second, point], constraint);
        assert!(
            charges(
                &document,
                crate::loss::FreecadLossCode::DesignSketchRelationNative,
                &format!("fcstd:design:sketch-constraint#Sketch:8 {fact}")
            ),
            "{constraint}"
        );
        let ir = decode(&document);
        let relation = relations(&ir)
            .into_iter()
            .next_back()
            .expect("the added constraint");
        let SketchRelation::Native {
            kind: held, values, ..
        } = relation
        else {
            panic!("{relation:?}")
        };
        assert_eq!(held.as_str(), kind);
        assert_eq!(!values.is_empty(), valued, "{constraint}");
    }
}
