// SPDX-License-Identifier: Apache-2.0

use super::tests::{held, legacy_curves, legacy_model, model, no_points, PairStates};
use super::*;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;

fn cone_circle_points(z: f64, radius: f64) -> Vec<Point3> {
    vec![
        Point3::new(radius, 0.0, z),
        Point3::new(-radius, 0.0, z),
        Point3::new(0.0, radius, z),
    ]
}

fn cone_side_surface(ratio: f64) -> cadmpeg_ir::geometry::Surface {
    json::from_value(json!({
        "id": "test:model:surface#g2",
        "geometry": {
            "kind": "solved",
            "value": {
                "kind": "cone",
                "origin": {"x": 0.0, "y": 0.0, "z": 0.0},
                "axis": {"x": 0.0, "y": 0.0, "z": 1.0},
                "ref_direction": {"x": 1.0, "y": 0.0, "z": 0.0},
                "radius": 10.0,
                "half_angle": 0.5_f64.atan(),
                "ratio": ratio
            }
        }
    }))
    .expect("cone surface")
}

fn schema44_cone_loft(joined: bool) -> CadIr {
    let mut base = model();
    base.geometry.surfaces[2] = cone_side_surface(1.0);
    base.model.attributes.clear();
    let tag = |face_index: usize, family: &str, values: &[i64]| {
        let mut raw = vec![json!({"kind": "reference", "value": "x"}); 5];
        raw.push(json!({"kind": "string", "value": family}));
        raw.extend(
            [1, 44, 1, 17, -1]
                .into_iter()
                .chain(values.iter().copied())
                .map(|value| json!({"kind": "integer", "value": value})),
        );
        json::from_value::<SourceAttribute>(json!({
            "id": format!("test:model:attribute#a{face_index}"),
            "name": "ATTRIB_CUSTOM-attrib",
            "target": {"entity": {"kind": "face", "value": format!("test:model:face#f{face_index}")}},
            "values": raw,
        }))
        .expect("attribute")
    };
    base.model
        .attributes
        .push(tag(0, "INV_NMX_GEN_TAG", &[0, 19, 260]));
    if !joined {
        base.model
            .attributes
            .push(tag(1, "INV_NMX_GEN_TAG", &[0, 23, 260]));
    }
    base.model.attributes.push(tag(
        2,
        "INV_NMX_ORDERED_GEN_TAG",
        &[2, 8, 19, 258, 0, 0, 3, 23, 258, 0, 0],
    ));
    if joined {
        let mut foreign = base.geometry.faces[0].clone();
        foreign.id = json::from_value(json!("test:model:face#f3")).expect("id");
        base.geometry.faces.push(foreign);
    }
    base
}

fn legacy_cone_joined_loft() -> CadIr {
    let mut base = legacy_model();
    base.model.attributes.remove(1);
    base.geometry.surfaces[2] = cone_side_surface(1.0);
    base
}

#[test]
fn analytic_cone_side_faces_close_joined_and_unjoined_solid_lofts() {
    let cone_points = |section: usize, curve: i64| match (section, curve) {
        (0, 8) => cone_circle_points(0.0, 10.0),
        (1, 3) => cone_circle_points(10.0, 15.0),
        _ => Vec::new(),
    };

    let unjoined = schema44_cone_loft(false);
    assert!(loft_result(&unjoined, 17, [19, 23], legacy_curves, cone_points).is_some());
    assert!(loft_result(&unjoined, 17, [19, 23], legacy_curves, no_points).is_none());
    let wrong_height = |section: usize, curve: i64| match (section, curve) {
        (0, 8) | (1, 3) => cone_circle_points(0.0, 10.0),
        _ => Vec::new(),
    };
    assert!(loft_result(&unjoined, 17, [19, 23], legacy_curves, wrong_height).is_none());
    let off_cone = |section: usize, curve: i64| match (section, curve) {
        (0, 8) => cone_circle_points(0.0, 10.0),
        (1, 3) => cone_circle_points(10.0, 20.0),
        _ => Vec::new(),
    };
    assert!(loft_result(&unjoined, 17, [19, 23], legacy_curves, off_cone).is_none());
    let mut elliptical = unjoined.clone();
    elliptical.geometry.surfaces[2] = cone_side_surface(1.5);
    assert!(loft_result(&elliptical, 17, [19, 23], legacy_curves, cone_points).is_none());
    assert!(final_model_loss(
        &unjoined,
        "synthetic-cone",
        17,
        [19, 23],
        legacy_curves,
        no_points,
    )
    .is_none());

    let joined = schema44_cone_loft(true);
    assert!(loft_result(&joined, 17, [19, 23], legacy_curves, cone_points).is_none());
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let states = PairStates {
        after: (joined.clone(), held),
        before: (model(), held),
    };
    assert!(loft_join_proof(
        &ctx,
        Some(&states),
        17,
        [19, 23],
        legacy_curves,
        cone_points
    )
    .is_ok());
    assert!(matches!(
        loft_join_proof(&ctx, Some(&states), 17, [19, 23], legacy_curves, no_points),
        Err(Unproved::Result)
    ));

    let legacy_cone = legacy_cone_joined_loft();
    let legacy_states = PairStates {
        after: (legacy_cone, held),
        before: (model(), held),
    };
    assert!(loft_join_proof(
        &ctx,
        Some(&legacy_states),
        17,
        [19, 23],
        legacy_curves,
        cone_points,
    )
    .is_ok());
    assert!(matches!(
        loft_join_proof(
            &ctx,
            Some(&legacy_states),
            17,
            [19, 23],
            legacy_curves,
            off_cone,
        ),
        Err(Unproved::Result)
    ));
}

#[test]
fn a_section_curve_names_one_cone_side_face() {
    let cone_points = |section: usize, curve: i64| match (section, curve) {
        (0, 8 | 9) => cone_circle_points(0.0, 10.0),
        (1, 3 | 4) => cone_circle_points(10.0, 15.0),
        _ => Vec::new(),
    };
    let curves = |section: usize| [vec![8, 9], vec![3, 4]][section].clone();
    let with_second_side = |first: i64, last: i64| {
        let mut ir = schema44_cone_loft(false);
        let mut face = ir.geometry.faces[2].clone();
        face.id = json::from_value(json!("test:model:face#f3")).expect("id");
        ir.geometry.faces.push(face);
        let mut tag = ir.model.attributes[2].clone();
        tag.id = json::from_value(json!("test:model:attribute#a3")).expect("id");
        tag.target =
            AttributeTarget::Face(json::from_value(json!("test:model:face#f3")).expect("face id"))
                .into();
        let tail = tag.values.len() - 11;
        tag.values[tail + 1] = Some(AttributeValue::Integer(first));
        tag.values[tail + 6] = Some(AttributeValue::Integer(last));
        ir.model.attributes.push(tag);
        ir
    };
    let proved = |curves: &dyn Fn(usize) -> Vec<i64>, ir: &CadIr| {
        loft_result(ir, 17, [19, 23], curves, cone_points).is_some()
    };
    assert!(proved(&curves, &with_second_side(9, 4)));
    assert!(!proved(&legacy_curves, &with_second_side(8, 3)));
}
