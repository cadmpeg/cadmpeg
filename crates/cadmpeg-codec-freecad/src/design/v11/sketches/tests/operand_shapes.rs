// SPDX-License-Identifier: Apache-2.0
//! Constraints whose operands do not have the shapes of a typed relation.

use cadmpeg_ir::design::ops::sketch::{
    Contact, DefiningRole, EntityDefinition, Operand, PlanarCurve, SketchRelation,
};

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

const PARABOLA: &str = r#"<Geometry type="Part::GeomParabola"><Parabola CenterX="3" CenterY="4" AngleXU="0" Focal="2"/><Construction value="0"/></Geometry>"#;

/// The center position of a parabola is its vertex, where a line can touch it.
#[test]
fn a_tangency_at_the_vertex_of_a_parabola_states_the_vertex() {
    for constraint in [
        r#"<Constrain Name="" Type="5" First="0" FirstPos="0" Second="3" SecondPos="3"/>"#,
        r#"<Constrain Name="" Type="5" First="3" FirstPos="3" Second="0" SecondPos="0"/>"#,
    ] {
        let document = with_constraint(&[PARABOLA], constraint);
        assert!(
            !charges(
                &document,
                crate::loss::FreecadLossCode::DesignSketchRelationNative,
                "fcstd:design:sketch-constraint#Sketch:8 "
            ),
            "{constraint}"
        );
        let ir = decode(&document);
        let SketchRelation::Tangent {
            a: Operand::Entity(a),
            b: Operand::Entity(b),
            contact: Some(Contact::Via(vertex)),
        } = relations(&ir)
            .into_iter()
            .next_back()
            .expect("the added constraint")
        else {
            panic!("{constraint}")
        };
        assert_ne!(a, b);
        let point = ir
            .design
            .sketch_entities
            .iter()
            .find(|entity| entity.id == *vertex)
            .expect("the vertex");
        let EntityDefinition::Free(PlanarCurve::Point(place)) = &point.definition else {
            panic!("{point:?}")
        };
        assert_eq!((place.get().u, place.get().v), (3.0, 4.0));
        assert!(
            point.roles.iter().any(|held| matches!(
                &held.role,
                DefiningRole::Native(role) if role.as_str() == "fcstd:parabola_vertex"
            )),
            "{point:?}"
        );
    }
}

/// A vertex does not bound its curve, so it is no end that two curves share.
#[test]
fn a_tangency_of_a_vertex_and_a_second_point_stays_native() {
    for constraint in [
        r#"<Constrain Name="" Type="5" First="0" FirstPos="1" Second="3" SecondPos="3"/>"#,
        r#"<Constrain Name="" Type="5" First="3" FirstPos="3" Second="4" SecondPos="3"/>"#,
    ] {
        let document = with_constraint(&[PARABOLA, PARABOLA], constraint);
        assert!(
            charges(
                &document,
                crate::loss::FreecadLossCode::DesignSketchRelationNative,
                "fcstd:design:sketch-constraint#Sketch:8 is a tangency of operands"
            ),
            "{constraint}"
        );
        let ir = decode(&document);
        let relation = relations(&ir)
            .into_iter()
            .next_back()
            .expect("the added constraint");
        assert!(
            matches!(relation, SketchRelation::Native { .. }),
            "{relation:?}"
        );
    }
}
