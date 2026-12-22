// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use std::rc::Rc;

pub(in crate::feature::loft_sweep) fn model() -> CadIr {
    let mut partial = json!({
        "bodies": [{"id":"test:model:body#b", "kind":"solid"}],
        "regions": [{"id":"test:model:region#r", "body":"test:model:body#b", "shells":["test:model:shell#s"]}],
        "shells": [{"id":"test:model:shell#s", "region":"test:model:region#r", "members":[]}],
        "faces": (0..3).map(|i| json!({"id":format!("test:model:face#f{i}"),"shell":"test:model:shell#s", "surface":format!("test:model:surface#g{i}"), "sense":"forward", "loops":{"kind":"unspecified","loops":if i<2 {vec![format!("test:model:loop#l{i}")]} else {vec![]}}, "non_boundary_wires":[]})).collect::<Vec<_>>(),
        "loops": (0..2).map(|i|json!({"id":format!("test:model:loop#l{i}"), "face":format!("test:model:face#f{i}"), "boundary":{"kind":"ring","coedges":[format!("test:model:coedge#c{i}")], "vertex_uses": []}})).collect::<Vec<_>>(),
        "coedges": (0..2).map(|i|json!({"id":format!("test:model:coedge#c{i}"),"owner_loop":format!("test:model:loop#l{i}"), "edge":format!("test:model:edge#e{i}"), "radial_next":format!("test:model:coedge#c{i}"), "sense":"forward", "pcurves": []})).collect::<Vec<_>>(),
        "edges": (0..2).map(|i|json!({"id":format!("test:model:edge#e{i}"), "carrier":{"curve":format!("test:model:curve#c{i}"),"param_range":[0.0,std::f64::consts::TAU]}, "ends":{"start":format!("test:model:vertex#v{i}"), "end":format!("test:model:vertex#v{i}")}})).collect::<Vec<_>>(),
        "curves": (0..2).map(|i|json!({"id":format!("test:model:curve#c{i}"), "geometry":{"kind": "solved", "value": {"kind":"circle", "center":{"x":0.0,"y":0.0,"z":f64::from(i)*5.0},"axis":{"x":0.0,"y":0.0,"z":1.0},"ref_direction":{"x":1.0,"y":0.0,"z":0.0},"radius":2.0}}})).collect::<Vec<_>>(),
        "surfaces": [
            {"id":"test:model:surface#g0", "geometry":{"kind": "solved", "value": {"kind":"plane","origin":{"x":0.0,"y":0.0,"z":0.0},"normal":{"x":0.0,"y":0.0,"z":1.0},"u_axis":{"x":1.0,"y":0.0,"z":0.0}}}},
            {"id":"test:model:surface#g1", "geometry":{"kind": "solved", "value": {"kind":"plane","origin":{"x":0.0,"y":0.0,"z":5.0},"normal":{"x":0.0,"y":0.0,"z":1.0},"u_axis":{"x":1.0,"y":0.0,"z":0.0}}}},
            {"id":"test:model:surface#g2", "geometry":{"kind": "solved", "value": {"kind":"cylinder","origin":{"x":0.0,"y":0.0,"z":0.0},"axis":{"x":0.0,"y":0.0,"z":1.0},"ref_direction":{"x":1.0,"y":0.0,"z":0.0},"radius":2.0}}}
        ],
        "attributes": (0..3).map(|i| {
            let mut values = vec![json!({"kind":"reference","value":"x"});5];
            values.push(json!({"kind":"string","value":"INV_NMX_SWEEPGENERATED_TAG"}));
            values.extend([1,44,1,17,-1].into_iter().map(|value|json!({"kind":"integer","value":value})));
            values.extend(match i {0=>vec![0,0,4],1=>vec![0,0,12],_=>vec![8,9,20]}.into_iter().chain([0;7]).map(|value|json!({"kind":"integer","value":value})));
            json!({"id":format!("test:model:attribute#a{i}"),"name":"ATTRIB_CUSTOM-attrib","target":{"entity":{"kind":"face","value":format!("test:model:face#f{i}")}},"values":values})
        }).collect::<Vec<_>>()
    });
    let partial = partial.as_object_mut().expect("partial model");
    let attributes = partial.remove("attributes").expect("attributes");
    let mut ir = CadIr::empty();
    let mut geometry = json::to_value(&ir.geometry).expect("empty topology");
    geometry
        .as_object_mut()
        .expect("topology object")
        .extend(partial.clone());
    ir.geometry = json::from_value(geometry).expect("synthetic owned solid");
    ir.model.attributes = json::from_value(attributes).expect("synthetic attributes");
    ir
}

#[test]
fn sweep_requires_its_own_caps_complete_spans_and_unchanged_radius() {
    let model = model();
    let ends = [Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 0.0, 5.0)];
    assert!(sweep(&model, 17, false, 2.0, 8, &[(9, None)], ends).is_some());
    assert!(sweep(&model, 18, false, 2.0, 8, &[(9, None)], ends).is_none());
    assert!(sweep(&model, 17, false, 3.0, 8, &[(9, None)], ends).is_none());
    assert!(sweep(&cylinder_model(3.0), 17, false, 2.0, 8, &[(9, None)], ends).is_none());
    assert!(sweep(&model, 17, false, 2.0, 7, &[(9, None)], ends).is_none());
    assert!(sweep(&model, 17, false, 2.0, 8, &[(9, None), (10, None)], ends).is_none());
    assert!(sweep(
        &model,
        17,
        false,
        2.0,
        8,
        &[(9, None)],
        [ends[0], Point3::new(0.0, 0.0, 4.0)]
    )
    .is_none());
    assert!(loft(&model, 17, [19, 23], |section, name| [(0, 8), (1, 3)]
        .contains(&(section, name)))
    .is_none());
    let mut shifted = model.clone();
    shifted.geometry.curves[1].geometry =
        cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(1.0, 0.0, 5.0),
                cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                2.0,
            )
            .expect("shifted circle"),
        ));
    assert!(sweep(&shifted, 17, false, 2.0, 8, &[(9, None)], ends).is_none());

    let mut missing = model.clone();
    missing.model.attributes.pop();
    assert!(sweep(&missing, 17, false, 2.0, 8, &[(9, None)], ends).is_none());
    let mut duplicate = model;
    duplicate
        .model
        .attributes
        .push(duplicate.model.attributes[0].clone());
    assert!(sweep(&duplicate, 17, false, 2.0, 8, &[(9, None)], ends).is_none());
}

#[test]
fn a_joined_sweep_admits_faces_that_the_sweep_does_not_name() {
    let ends = [Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 0.0, 5.0)];
    let mut model = model();
    let mut foreign = model.geometry.faces[2].clone();
    foreign.id = cadmpeg_ir::ids::FaceId::mint("test:model:face#foreign").expect("face id");
    model.geometry.faces.push(foreign);
    // A new body holds only the faces of the sweep.
    assert!(sweep(&model, 17, false, 2.0, 8, &[(9, None)], ends).is_none());
    assert!(sweep(&model, 17, true, 2.0, 8, &[(9, None)], ends).is_some());
    // The named faces still decide: a missing cap refuses the joined form.
    model.model.attributes.remove(1);
    assert!(sweep(&model, 17, true, 2.0, 8, &[(9, None)], ends).is_none());
}

fn cylinder_model(radius: f64) -> CadIr {
    let mut model = model();
    model.geometry.surfaces[2].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .expect("cylinder"),
    ));
    model
}

fn line_span() -> PathCurve {
    PathCurve::Line {
        start: Point3::new(0.0, 0.0, 0.0),
        end: Point3::new(0.0, 0.0, 5.0),
    }
}

fn torus_model(center: Point3) -> CadIr {
    torus_model_with_minor(center, 2.0)
}

fn torus_model_with_minor(center: Point3, minor: f64) -> CadIr {
    let mut model = model();
    model.geometry.surfaces[2].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
        cadmpeg_ir::geometry::analytic::TorusSurface::try_new(
            center,
            cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
            6.0,
            minor,
        )
        .expect("torus"),
    ));
    model
}

#[test]
fn a_line_joined_span_requires_a_cylinder_on_the_line() {
    let ends = [Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 0.0, 5.0)];
    let model = model();
    assert!(sweep(&model, 17, false, 2.0, 8, &[(9, Some(line_span()))], ends).is_some());
    let off_axis = Some(PathCurve::Line {
        start: Point3::new(1.0, 0.0, 0.0),
        end: Point3::new(1.0, 0.0, 5.0),
    });
    assert!(sweep(&model, 17, false, 2.0, 8, &[(9, off_axis)], ends).is_none());
    let skew = Some(PathCurve::Line {
        start: Point3::new(0.0, 0.0, 0.0),
        end: Point3::new(1.0, 0.0, 5.0),
    });
    assert!(sweep(&model, 17, false, 2.0, 8, &[(9, skew)], ends).is_none());
    let arc = Some(PathCurve::Arc {
        center: Point3::new(0.0, 0.0, 0.0),
        radius: 6.0,
    });
    assert!(sweep(&model, 17, false, 2.0, 8, &[(9, arc)], ends).is_none());
    let torus = torus_model(Point3::new(0.0, 0.0, 0.0));
    assert!(sweep(&torus, 17, false, 2.0, 8, &[(9, Some(line_span()))], ends).is_none());
}

#[test]
fn an_arc_joined_span_requires_a_torus_about_the_arc() {
    let ends = [Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 0.0, 5.0)];
    let arc = |center: Point3, radius: f64| Some(PathCurve::Arc { center, radius });
    let torus = torus_model(Point3::new(1.0, 2.0, 3.0));
    let center = Point3::new(1.0, 2.0, 3.0);
    assert!(sweep(&torus, 17, false, 2.0, 8, &[(9, arc(center, 6.0))], ends).is_some());
    assert!(sweep(
        &torus,
        17,
        false,
        2.0,
        8,
        &[(9, arc(Point3::new(1.0, 2.0, 4.0), 6.0))],
        ends
    )
    .is_none());
    assert!(sweep(&torus, 17, false, 2.0, 8, &[(9, arc(center, 5.0))], ends).is_none());
    assert!(sweep(&model(), 17, false, 2.0, 8, &[(9, arc(center, 6.0))], ends).is_none());
}

#[test]
fn a_span_without_a_joined_curve_keeps_only_the_radius_check() {
    let ends = [Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 0.0, 5.0)];
    let unjoined = [(9, None)];
    let torus = torus_model(Point3::new(1.0, 2.0, 3.0));
    assert!(sweep(&torus, 17, false, 2.0, 8, &unjoined, ends).is_some());
    assert!(sweep(&model(), 17, false, 2.0, 8, &unjoined, ends).is_some());
    // The caps keep the section radius; only the side surface differs.
    let wide_torus = torus_model_with_minor(Point3::new(1.0, 2.0, 3.0), 2.5);
    assert!(sweep(&wide_torus, 17, false, 2.0, 8, &unjoined, ends).is_none());
    assert!(sweep(&cylinder_model(2.5), 17, false, 2.0, 8, &unjoined, ends).is_none());
    // A joined span on the same faces applies the curve checks.
    let line = [(9, Some(line_span()))];
    assert!(sweep(&torus, 17, false, 2.0, 8, &line, ends).is_none());
}

#[test]
fn loft_result_requires_two_positional_sections_without_support_or_guidance() {
    let mut revision = loft_payload();
    revision["layout"] = json!({
        "kind": "revision",
        "closures": [{"kind": "open"}, {"kind": "open"}],
        "form": {
            "revision": 1,
            "flags": [false, false, false, false],
            "ints": [0, 0],
            "cache": {"kind": "solved_cache", "fit_tolerance": 0.0},
            "discontinuities": [[], [], [], [], [], []],
            "tail_flag": false
        }
    });
    let admitted = |value| {
        json::from_value::<cadmpeg_ir::geometry::surface_payloads::LoftSurfacePayload>(value)
            .expect("synthetic loft payload")
    };
    for base in [loft_payload(), revision] {
        assert!(unconstrained_loft(&admitted(base.clone())));
        for field in ["surface", "direction", "first_flag"] {
            let mut value = base.clone();
            value["sections"][0]["entries"][0]["profile"][0]["form"][field] = match field {
                "surface" => json!("test:model:surface#support"),
                "direction" => json!({"x":0.0,"y":0.0,"z":1.0}),
                _ => json!(true),
            };
            assert!(!unconstrained_loft(&admitted(value)));
        }
        let mut guided = base;
        guided["sections"][0]["entries"][0]["path"]["path"] =
            json!({"curve":"test:model:curve#guide"});
        assert!(!unconstrained_loft(&admitted(guided)));
    }
    let mut closed = loft_payload();
    closed["layout"]["closures"][1] = json!({"kind": "closed"});
    assert!(!unconstrained_loft(&admitted(closed)));
}

fn loft_payload() -> serde_json::Value {
    let member = json!({
        "profile":{"curve":"test:model:curve#curve"},
        "form":{"kind":"support", "type_code":1, "support_bounds":[null,null,null,null], "first_flag":false,
            "subdata":{"kind":"type211", "dimensions":[1,1], "row":[0.0,1.0]}}
    });
    let entry = json!({"parameter":0.0, "profile":[member], "path":{"auxiliaries":[], "flag":-1}});
    json!({
        "sections":[{"entries":[entry,entry]}, {"entries":[]}],
        "layout":{"kind":"legacy","ranges":[[0.0,1.0],[0.0,1.0]],"closures":[{"kind":"open"},{"kind":"open"}],"singularities":[0,0],"mode":0,"bridge":[]}
    })
}

#[test]
fn loft_caps_and_side_members_must_name_the_ordered_section_sketches() {
    use cadmpeg_ir::geometry::{
        nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis},
        ProceduralSurface, SurfaceGeometry,
    };
    let mut model = model();
    for (i, attribute) in model.model.attributes.iter_mut().enumerate() {
        attribute.values.truncate(11);
        let (family, values) = match i {
            0 => ("INV_NMX_GEN_TAG", vec![0, 19, 260]),
            1 => ("INV_NMX_GEN_TAG", vec![0, 23, 260]),
            _ => (
                "INV_NMX_ORDERED_GEN_TAG",
                vec![2, 8, 19, 258, 0, 0, 3, 23, 258, 4, 1],
            ),
        };
        attribute.values[5] = Some(AttributeValue::String(family.into()));
        attribute.values.extend(
            values
                .into_iter()
                .map(|value| Some(AttributeValue::Integer(value))),
        );
    }
    let axis = || NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
    let poles = NurbsPoleGrid::from_lanes(
        vec![
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
            vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 1.0)],
        ],
        None,
    )
    .expect("grid");
    let nurbs = NurbsSurface::new(axis(), axis(), poles, false).expect("surface");
    let id = cadmpeg_ir::ids::ProceduralSurfaceId::mint("test:model:procedural-surface#loft")
        .expect("id");
    let payload = json::from_value(loft_payload()).expect("payload");
    model
        .geometry
        .procedural_surfaces
        .push(ProceduralSurface::new(
            id.clone(),
            ProceduralSurfaceDefinition::Loft(payload),
            None,
        ));
    model.geometry.surfaces[2].geometry = SurfaceGeometry::Procedural {
        construction: id,
        cache: Some(SolvedSurfaceGeometry::Nurbs(nurbs)),
    };
    assert!(loft(&model, 17, [19, 23], |section, name| [(0, 8), (1, 3)]
        .contains(&(section, name)))
    .is_some());
    assert!(loft(&model, 17, [23, 19], |section, name| [(0, 8), (1, 3)]
        .contains(&(section, name)))
    .is_none());
    assert!(loft(&model, 17, [19, 24], |section, name| [(0, 8), (1, 3)]
        .contains(&(section, name)))
    .is_none());
    let mut different_last_curve = model.clone();
    different_last_curve.model.attributes[2].values[17] = Some(AttributeValue::Integer(5));
    assert!(loft(&different_last_curve, 17, [19, 23], |section, name| [
        (0, 8),
        (1, 5)
    ]
    .contains(&(section, name)))
    .is_some());
    assert!(loft(&different_last_curve, 17, [19, 23], |section, name| [
        (0, 8),
        (1, 3)
    ]
    .contains(&(section, name)))
    .is_none());
    let side_values = |values: [i64; 11]| {
        let mut swapped = model.clone();
        for (slot, value) in swapped.model.attributes[2].values[11..]
            .iter_mut()
            .zip(values)
        {
            *slot = Some(AttributeValue::Integer(value));
        }
        swapped
    };
    let member_tail_first = side_values([2, 3, 23, 258, 4, 1, 8, 19, 258, 0, 0]);
    assert!(loft(&member_tail_first, 17, [23, 19], |section, name| [
        (0, 3),
        (1, 8)
    ]
    .contains(&(section, name)))
    .is_some());
    assert!(loft(&member_tail_first, 17, [19, 23], |section, name| [
        (0, 8),
        (1, 3)
    ]
    .contains(&(section, name)))
    .is_none());
    for tails in [[4, 1, 4, 1], [0, 0, 0, 0]] {
        let unpaired = side_values([
            2, 3, 23, 258, tails[0], tails[1], 8, 19, 258, tails[2], tails[3],
        ]);
        assert!(
            loft(&unpaired, 17, [23, 19], |section, name| [(0, 3), (1, 8)]
                .contains(&(section, name)))
            .is_none()
        );
    }
    let mut wrong_curve = model.clone();
    wrong_curve.model.attributes[2].values[12] = Some(AttributeValue::Integer(99));
    assert!(
        loft(&wrong_curve, 17, [19, 23], |section, name| [(0, 8), (1, 3)]
            .contains(&(section, name)))
        .is_none()
    );
    model.model.attributes[2].values[21] = Some(AttributeValue::Integer(2));
    assert!(loft(&model, 17, [19, 23], |section, name| [(0, 8), (1, 3)]
        .contains(&(section, name)))
    .is_none());
}

const CAP_CLASS: &str =
    "NMx_Generated_Brep_tag-NMx_Brep_Name_tag-NMx_Brep_tag-NamingMatching-attrib";
const SIDE_CLASS: &str =
    "NMx_Loft_Surface_Brep_tag-NMx_Brep_Name_tag-NMx_Brep_tag-NamingMatching-attrib";

/// Two caps and one planar side of generator 17, plus one planar face named
/// by a later generator 99.
pub(super) fn legacy_model() -> CadIr {
    let mut model = model();
    model.geometry.surfaces[2].geometry = json::from_value(json!({"kind":"solved","value":{
        "kind":"plane","origin":{"x":0.0,"y":0.0,"z":0.0},
        "normal":{"x":1.0,"y":0.0,"z":0.0},"u_axis":{"x":0.0,"y":1.0,"z":0.0}
    }}))
    .expect("plane");
    let mut later = model.geometry.faces[2].clone();
    later.id = json::from_value(json!("test:model:face#f3")).expect("id");
    model.geometry.faces.push(later);
    model
        .model
        .attributes
        .push(model.model.attributes[2].clone());
    let face = |i: usize| {
        AttributeTarget::Face(
            json::from_value(json!(format!("test:model:face#f{i}"))).expect("face id"),
        )
    };
    let attributes = [
        (CAP_CLASS, 0, 17, vec![0, 19, 260]),
        (CAP_CLASS, 1, 17, vec![0, 23, 260]),
        (
            SIDE_CLASS,
            2,
            17,
            vec![2, 8, 19, 258, 0, 0, 3, 23, 258, 0, 0],
        ),
        (
            SIDE_CLASS,
            3,
            99,
            vec![2, 5, 19, 258, 0, 0, 5, 23, 258, 0, 0],
        ),
    ];
    for (attribute, (class, target, generator, tail)) in
        model.model.attributes.iter_mut().zip(attributes)
    {
        attribute.name = class.into();
        attribute.target = face(target).into();
        attribute.values.truncate(5);
        attribute.values.extend(
            [38, 1, generator, -1]
                .into_iter()
                .chain(tail)
                .map(|value| Some(AttributeValue::Integer(value))),
        );
    }
    model
}

pub(super) fn legacy_curves(section: usize) -> Vec<i64> {
    [vec![8], vec![3]][section].clone()
}

pub(super) fn no_points(_: usize, _: i64) -> Vec<Point3> {
    Vec::new()
}

#[test]
fn legacy_loft_requires_both_caps_and_one_side_for_each_section_curve() {
    let model = legacy_model();
    assert!(legacy_loft(&model, 17, [19, 23], legacy_curves).is_some());
    assert!(loft_result(&model, 17, [19, 23], legacy_curves, no_points).is_some());
    // A later generator owns its own faces.
    assert!(legacy_loft(&model, 99, [19, 23], |_| vec![5]).is_none());
    assert!(legacy_loft(&model, 17, [23, 19], legacy_curves).is_none());
    assert!(legacy_loft(&model, 17, [19, 19], legacy_curves).is_none());
    assert!(legacy_loft(&model, 18, [19, 23], legacy_curves).is_none());
    // A section boundary with another curve has no side face for it.
    assert!(legacy_loft(&model, 17, [19, 23], |section| {
        if section == 0 {
            vec![8, 9]
        } else {
            vec![3]
        }
    })
    .is_none());
    assert!(legacy_loft(&model, 17, [19, 23], |_| Vec::new()).is_none());
    assert!(
        legacy_loft(&model, 17, [19, 23], |section| [vec![8], vec![4]][section]
            .clone())
        .is_none()
    );
}

#[test]
fn legacy_loft_refuses_a_cap_side_or_name_that_is_not_the_positional_form() {
    let base = legacy_model();
    let check = |model: &CadIr| legacy_loft(model, 17, [19, 23], legacy_curves);
    let mut missing_cap = base.clone();
    missing_cap.model.attributes.remove(1);
    assert!(check(&missing_cap).is_none());
    let mut duplicate_cap = base.clone();
    duplicate_cap.model.attributes[1].values[11] = Some(AttributeValue::Integer(19));
    assert!(check(&duplicate_cap).is_none());
    let mut foreign_cap = base.clone();
    foreign_cap.model.attributes[1].values[11] = Some(AttributeValue::Integer(40));
    assert!(check(&foreign_cap).is_none());
    // The side tail carries no member index; a member tail is the other carrier's form.
    let mut member = base.clone();
    member.model.attributes[2].values[18] = Some(AttributeValue::Integer(4));
    member.model.attributes[2].values[19] = Some(AttributeValue::Integer(1));
    assert!(check(&member).is_none());
    let mut curve_tail = base.clone();
    curve_tail.model.attributes[2].values[14] = Some(AttributeValue::Integer(257));
    assert!(check(&curve_tail).is_none());
    let mut duplicate_side = base.clone();
    let mut side = duplicate_side.model.attributes[2].clone();
    side.target =
        AttributeTarget::Face(json::from_value(json!("test:model:face#f3")).expect("face id"))
            .into();
    side.values[7] = Some(AttributeValue::Integer(17));
    duplicate_side.model.attributes[3] = side;
    assert!(check(&duplicate_side).is_none());
    // Two names on one face: the face is not solely the generator's.
    let mut shared = base.clone();
    shared.model.attributes[2].values[6] = Some(AttributeValue::Integer(2));
    shared.model.attributes[2]
        .values
        .insert(9, Some(AttributeValue::Integer(5)));
    shared.model.attributes[2]
        .values
        .insert(10, Some(AttributeValue::Integer(-1)));
    assert!(check(&shared).is_none());
    // A side face on a non-planar surface.
    let mut curved = base.clone();
    curved.geometry.surfaces[2].geometry = model().geometry.surfaces[2].geometry.clone();
    assert!(check(&curved).is_none());
    // The generator names a face on a second body.
    let mut other_body = base.clone();
    let mut body = other_body.geometry.bodies[0].clone();
    body.id = json::from_value(json!("test:model:body#b2")).expect("id");
    let mut region = other_body.geometry.regions[0].clone();
    region.id = json::from_value(json!("test:model:region#r2")).expect("id");
    region.body = body.id.clone();
    let mut shell = other_body.geometry.shells[0].clone();
    shell.id = json::from_value(json!("test:model:shell#s2")).expect("id");
    shell.region = region.id.clone();
    other_body.geometry.faces[3].shell = shell.id.clone();
    other_body.model.attributes[3].values[7] = Some(AttributeValue::Integer(17));
    other_body.model.attributes[3].values[11] = Some(AttributeValue::Integer(0));
    other_body.geometry.bodies.push(body);
    other_body.geometry.regions.push(region);
    other_body.geometry.shells.push(shell);
    assert!(check(&other_body).is_none());
}

/// `legacy_model` with the tail of its side face replaced by `tail`.
fn legacy_side(tail: &[i64]) -> CadIr {
    let mut model = legacy_model();
    let values = &mut model.model.attributes[2].values;
    values.truncate(9);
    values.extend(
        tail.iter()
            .map(|value| Some(AttributeValue::Integer(*value))),
    );
    model
}

/// The side tail of one face between a first-section boundary of curves 8
/// and 9 and a last-section boundary of curve 3: two groups of the first
/// section, then one of the last.
const MERGED_SIDE: [i64; 16] = [3, 8, 19, 258, 0, 0, 9, 19, 258, 0, 0, 3, 23, 258, 0, 0];

fn merged_curves(section: usize) -> Vec<i64> {
    [vec![8, 9], vec![3]][section].clone()
}

#[test]
fn a_legacy_side_face_can_join_several_curves_of_one_section() {
    let model = legacy_side(&MERGED_SIDE);
    assert!(legacy_loft(&model, 17, [19, 23], merged_curves).is_some());
    assert!(loft_result(&model, 17, [19, 23], merged_curves, no_points).is_some());
    // The side face names both curves of the first boundary, so a boundary
    // with only one of them, or with a third curve, is not complete.
    assert!(legacy_loft(&model, 17, [19, 23], legacy_curves).is_none());
    assert!(legacy_loft(&model, 17, [19, 23], |section| {
        [vec![8, 9, 10], vec![3]][section].clone()
    })
    .is_none());
    // Two groups of the last section after one of the first section (ABB)
    // are outside the stated form.
    let last = legacy_side(&[3, 8, 19, 258, 0, 0, 3, 23, 258, 0, 0, 4, 23, 258, 0, 0]);
    assert!(legacy_loft(&last, 17, [19, 23], |section| {
        [vec![8], vec![3, 4]][section].clone()
    })
    .is_none());
    // Four groups are outside the stated form.
    let four = legacy_side(&[
        4, 8, 19, 258, 0, 0, 9, 19, 258, 0, 0, 10, 19, 258, 0, 0, 3, 23, 258, 0, 0,
    ]);
    assert!(legacy_loft(&four, 17, [19, 23], |section| {
        [vec![8, 9, 10], vec![3]][section].clone()
    })
    .is_none());
}

#[test]
fn a_legacy_side_tail_with_more_than_two_groups_keeps_the_group_form() {
    let check = |tail: &[i64]| legacy_loft(&legacy_side(tail), 17, [19, 23], merged_curves);
    assert!(check(&MERGED_SIDE).is_some());
    // The group count disagrees with the groups.
    let mut count = MERGED_SIDE;
    count[0] = 2;
    assert!(check(&count).is_none());
    count[0] = 4;
    assert!(check(&count).is_none());
    // A group of the last section comes before a group of the first section.
    assert!(check(&[3, 8, 19, 258, 0, 0, 3, 23, 258, 0, 0, 9, 19, 258, 0, 0]).is_none());
    // A section that the loft does not use.
    assert!(check(&[3, 8, 19, 258, 0, 0, 9, 40, 258, 0, 0, 3, 23, 258, 0, 0]).is_none());
    // Every group of the face joins one section.
    assert!(check(&[3, 8, 19, 258, 0, 0, 9, 19, 258, 0, 0, 3, 19, 258, 0, 0]).is_none());
    assert!(check(&[3, 8, 23, 258, 0, 0, 9, 23, 258, 0, 0, 3, 23, 258, 0, 0]).is_none());
    // A group tail other than 0, 0.
    let mut member = MERGED_SIDE;
    member[4] = 4;
    member[5] = 1;
    assert!(check(&member).is_none());
    let mut curve_tail = MERGED_SIDE;
    curve_tail[8] = 257;
    assert!(check(&curve_tail).is_none());
    // One group, no group, or a negative count.
    assert!(check(&[1, 8, 19, 258, 0, 0]).is_none());
    assert!(check(&[0]).is_none());
    assert!(check(&[-3, 8, 19, 258, 0, 0, 9, 19, 258, 0, 0, 3, 23, 258, 0, 0]).is_none());
    // A curve that two faces name, or that one face names twice.
    let mut repeated = MERGED_SIDE;
    repeated[6] = 8;
    assert!(check(&repeated).is_none());
    let mut duplicate = legacy_side(&MERGED_SIDE);
    let mut other = duplicate.model.attributes[2].clone();
    other.target =
        AttributeTarget::Face(json::from_value(json!("test:model:face#f3")).expect("face id"))
            .into();
    other.values[7] = Some(AttributeValue::Integer(17));
    duplicate.model.attributes[3] = other;
    assert!(legacy_loft(&duplicate, 17, [19, 23], merged_curves).is_none());
}

#[test]
fn the_screen_reads_a_merged_side_tail_like_the_two_group_form() {
    let model = |tail: &[i64]| {
        let mut model = legacy_side(tail);
        model.model.attributes.remove(0);
        model
    };
    let screen = |tail: &[i64]| loft_owned_consistent(&model(tail), 17, [19, 23], merged_curves);
    assert!(screen(&MERGED_SIDE));
    assert!(!screen(&[
        3, 8, 19, 258, 0, 0, 3, 23, 258, 0, 0, 9, 19, 258, 0, 0
    ]));
    assert!(!screen(&[
        3, 8, 19, 258, 0, 0, 99, 19, 258, 0, 0, 3, 23, 258, 0, 0
    ]));
    assert!(!screen(&[
        3, 8, 19, 258, 0, 0, 9, 19, 258, 0, 0, 99, 23, 258, 0, 0
    ]));
}

/// A source of history-state models that answers every request with one
/// fixed outcome and records the source indices it was asked for.
struct FixedStates {
    outcome: fn(&CadIr) -> StateModel,
    model: CadIr,
    asked: std::cell::RefCell<Vec<u32>>,
}

impl FixedStates {
    fn new(model: CadIr, outcome: fn(&CadIr) -> StateModel) -> Self {
        Self {
            outcome,
            model,
            asked: std::cell::RefCell::default(),
        }
    }

    fn holding(model: CadIr) -> Self {
        Self::new(model, |model| {
            StateModel::Model(crate::test_support::history_carrier::state_evidence(model))
        })
    }
}

impl ResultStates for FixedStates {
    fn after(
        &self,
        _: &DecodeContext<'_>,
        source_index: u32,
    ) -> Result<Rc<StateModel>, CodecError> {
        self.asked.borrow_mut().push(source_index);
        Ok(Rc::new((self.outcome)(&self.model)))
    }

    fn introduces(&self, _: u32, _: i64) -> bool {
        false
    }
}

fn proof(final_model: Option<&CadIr>, states: Option<&dyn ResultStates>) -> Result<(), Unproved> {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    loft_proof(
        &ctx,
        final_model,
        states,
        17,
        [19, 23],
        legacy_curves,
        no_points,
    )
}

/// The legacy loft of `legacy_model` after a later feature consumed the cap
/// of the first section: no face carries that cap name.
fn consumed_cap() -> CadIr {
    let mut model = legacy_model();
    model.model.attributes.remove(0);
    model
}

/// The legacy loft after a later feature copied its first cap: a second face
/// carries the name of the cap.
fn copied_cap() -> CadIr {
    let mut model = legacy_model();
    let mut copy = model.model.attributes[0].clone();
    copy.target =
        AttributeTarget::Face(json::from_value(json!("test:model:face#f3")).expect("face id"))
            .into();
    model.model.attributes[3] = copy;
    model
}

#[test]
fn a_complete_final_model_proves_the_loft_without_a_state() {
    let complete = legacy_model();
    assert!(proof(Some(&complete), None).is_ok());
    let states = FixedStates::new(CadIr::empty(), |_| StateModel::Unavailable);
    assert!(proof(Some(&complete), Some(&states)).is_ok());
    assert!(states.asked.borrow().is_empty());
}

#[test]
fn a_loft_whose_cap_a_later_feature_consumed_or_copied_is_proved_by_its_state() {
    for later in [consumed_cap(), copied_cap()] {
        assert!(loft_result(&later, 17, [19, 23], legacy_curves, no_points).is_none());
        assert!(matches!(proof(Some(&later), None), Err(Unproved::Result)));
        assert!(matches!(proof(None, None), Err(Unproved::Result)));
        let states = FixedStates::holding(legacy_model());
        assert!(proof(Some(&later), Some(&states)).is_ok());
        assert!(proof(None, Some(&states)).is_ok());
        assert_eq!(*states.asked.borrow(), [17, 17]);
    }
}

#[test]
fn the_state_must_hold_the_complete_result_itself() {
    let later = consumed_cap();
    let incomplete = FixedStates::holding(consumed_cap());
    assert!(matches!(
        proof(Some(&later), Some(&incomplete)),
        Err(Unproved::Result)
    ));
    let unavailable = FixedStates::new(CadIr::empty(), |_| StateModel::Unavailable);
    assert!(matches!(
        proof(Some(&later), Some(&unavailable)),
        Err(Unproved::Result)
    ));
}

#[test]
fn a_state_view_over_its_work_cap_keeps_the_loft_unproved_as_bounded() {
    let later = consumed_cap();
    let bounded = FixedStates::new(CadIr::empty(), |_| StateModel::Bounded(StateLimit::Work));
    assert!(matches!(
        proof(Some(&later), Some(&bounded)),
        Err(Unproved::Bounded(StateLimit::Work))
    ));
    // A final model that proves the loft never reads the state.
    assert!(proof(Some(&legacy_model()), Some(&bounded)).is_ok());
}

#[test]
fn a_failed_state_is_its_own_refusal() {
    let later = consumed_cap();
    let failed = FixedStates::new(CadIr::empty(), |_| StateModel::Failed);
    assert!(matches!(
        proof(Some(&later), Some(&failed)),
        Err(Unproved::StateFailed)
    ));
}

fn reported(model: &CadIr, generator: u32, sections: [u32; 2]) -> bool {
    let loss = final_model_loss(
        model,
        "synthetic-loft",
        generator,
        sections,
        legacy_curves,
        no_points,
    );
    if let Some(loss) = &loss {
        assert_eq!(
            loss.code.local_code(),
            InventorLossCode::FeatureLoftFinalModelContradicts.code()
        );
    }
    loss.is_some()
}

fn contradicted(model: &CadIr) -> bool {
    reported(model, 17, [19, 23])
}

#[test]
fn a_loft_whose_cap_a_later_feature_consumed_or_copied_is_not_contradicted() {
    for later in [consumed_cap(), copied_cap()] {
        assert!(loft_result(&later, 17, [19, 23], legacy_curves, no_points).is_none());
        assert!(!contradicted(&later));
    }
    // A complete final model.
    assert!(!contradicted(&legacy_model()));
}

#[test]
fn an_owned_face_that_the_sections_do_not_give_contradicts_the_loft() {
    let check = |edit: &dyn Fn(&mut CadIr)| {
        let mut model = consumed_cap();
        edit(&mut model);
        assert!(contradicted(&model));
    };
    // A cap of a section that the loft does not use.
    check(&|model| model.model.attributes[0].values[10] = Some(AttributeValue::Integer(40)));
    // A side face whose last section differs from the loft.
    check(&|model| model.model.attributes[1].values[16] = Some(AttributeValue::Integer(40)));
    // A side face whose curve is not on the section boundary.
    check(&|model| model.model.attributes[1].values[10] = Some(AttributeValue::Integer(99)));
    // A cap in a form that no loft writes.
    check(&|model| model.model.attributes[0].values[11] = Some(AttributeValue::Integer(261)));
    // A name of another family on a face of the generator.
    let sweep = self::model();
    assert!(contradicted(&sweep));
}

#[test]
fn a_final_model_that_holds_no_face_of_the_loft_does_not_contradict_it() {
    // Generator 18 names no face: every face of the loft is gone.
    assert!(!reported(&legacy_model(), 18, [19, 23]));
    assert!(reported(&legacy_model(), 17, [19, 19]));
}

#[test]
fn a_face_that_a_later_feature_re_surfaced_does_not_contradict_the_loft() {
    // The projector proves the surface of each face on the state after the
    // loft. The final model can hold another surface under the same name.
    let cylinder = || self::model().geometry.surfaces[2].geometry.clone();
    let mut cap = consumed_cap();
    cap.geometry.surfaces[1].geometry = cylinder();
    assert!(!contradicted(&cap));
    // The side face of the legacy form.
    let mut side = consumed_cap();
    side.geometry.surfaces[2].geometry = cylinder();
    assert!(!contradicted(&side));
    // The caps and the side face of the schema-44 form, with the side face
    // on a surface that is no loft surface.
    let mut modern = self::model();
    for (i, attribute) in modern.model.attributes.iter_mut().enumerate() {
        attribute.values.truncate(11);
        let (family, values) = match i {
            0 => ("INV_NMX_GEN_TAG", vec![0, 19, 260]),
            1 => ("INV_NMX_GEN_TAG", vec![0, 23, 260]),
            _ => (
                "INV_NMX_ORDERED_GEN_TAG",
                vec![2, 8, 19, 258, 0, 0, 3, 23, 258, 4, 1],
            ),
        };
        attribute.values[5] = Some(AttributeValue::String(family.into()));
        attribute.values.extend(
            values
                .into_iter()
                .map(|value| Some(AttributeValue::Integer(value))),
        );
    }
    modern.geometry.surfaces[0].geometry = cylinder();
    assert!(loft_result(&modern, 17, [19, 23], legacy_curves, no_points).is_none());
    assert!(!contradicted(&modern));
    // A name that no loft writes is still a contradiction.
    modern.model.attributes[2].values[21] = Some(AttributeValue::Integer(0));
    assert!(contradicted(&modern));
}

#[test]
fn a_legacy_attribute_that_the_projector_refuses_refuses_the_screen() {
    // `legacy_owned_faces` refuses the whole loft for these forms, whichever
    // generator the attribute names, and so does the screen.
    let refused = |edit: &dyn Fn(&mut CadIr)| {
        let mut model = consumed_cap();
        edit(&mut model);
        assert!(legacy_loft(&model, 17, [19, 23], legacy_curves).is_none());
        assert!(contradicted(&model));
    };
    // The attribute of the later generator, count 0.
    refused(&|model| model.model.attributes[2].values[6] = Some(AttributeValue::Integer(0)));
    // The attribute of the loft itself, count 0 and a negative count.
    refused(&|model| model.model.attributes[1].values[6] = Some(AttributeValue::Integer(0)));
    refused(&|model| model.model.attributes[1].values[6] = Some(AttributeValue::Integer(-1)));
    // A count that the pairs do not fit.
    refused(&|model| model.model.attributes[2].values[6] = Some(AttributeValue::Integer(40)));
    // A tail that holds a value other than an integer.
    refused(&|model| model.model.attributes[2].values[10] = None);
    // A record too short to hold the count.
    refused(&|model| model.model.attributes[2].values.truncate(6));
}

#[test]
fn a_naming_tag_of_a_real_carrier_reaches_a_typed_loft_through_the_state_index() {
    use crate::feature::history_states::{
        frame_chain, index_chain, prepare, Closed, Framing, Prepared, Reading,
    };
    use crate::feature::history_views::StateViews;
    use crate::feature::loft_sweep::controls::NativeReason;
    use crate::kernel::parse_carrier;
    use crate::test_support::history_carrier::{
        framed_carrier, lofted_carrier_bytes, LATER_GENERATOR, LOFT_CURVES, LOFT_GENERATOR,
        LOFT_SECTIONS,
    };
    use cadmpeg_asm::kernel_header::RefWidth;
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy, ResourceDimension};
    let name = "n".repeat(1200);
    let payload = framed_carrier(&lofted_carrier_bytes(RefWidth::Eight, &name));
    let arena = DecodeArena::new();
    let (ctx, view) = DecodeContext::from_root_bytes(&payload, &arena, &DecodePolicy::default())
        .expect("carrier fits policy");
    let carrier =
        parse_carrier(view, &cadmpeg_ir::identity_key!("token"), 1, 0, 18).expect("carrier parses");
    let header = carrier.header.as_ref().expect("header parses");
    let window = carrier.bytes.window();
    let Framing::Framed(framed) = frame_chain(&ctx, window, header.width).expect("frame") else {
        panic!("the chain frames");
    };
    let Prepared::Ready(chain) =
        prepare(&ctx, &framed, window, header.width, None).expect("prepare")
    else {
        panic!("the chain closes");
    };
    let Reading::Read(index) = index_chain(&chain, carrier.schema, 1 << 20) else {
        panic!("the chain reads");
    };
    // The index comes from the tags of the stream: the older state holds the
    // tags of the loft, and only the head state holds the later tag.
    let loft_source = u32::try_from(LOFT_GENERATOR).expect("source");
    let later_source = u32::try_from(LATER_GENERATOR).expect("source");
    assert_eq!(index.first.get(&loft_source), Some(&0));
    assert_eq!(index.first.get(&later_source), Some(&1));
    let closed = Closed::new(*chain, index);
    let views = StateViews::new(&carrier, &closed, 1 << 20);
    let curves = |section: usize| vec![LOFT_CURVES[section]];
    // The head state is the final model of the part; the loft is proved from
    // the state after it alone.
    assert!(loft_proof(
        &ctx,
        None,
        Some(&views),
        loft_source,
        LOFT_SECTIONS,
        curves,
        no_points,
    )
    .is_ok());
    // The tag of the later feature names one cap only, and no state names a
    // source that no tag lists.
    for source in [later_source, 99] {
        assert!(matches!(
            loft_proof(
                &ctx,
                None,
                Some(&views),
                source,
                LOFT_SECTIONS,
                curves,
                no_points,
            ),
            Err(Unproved::Result)
        ));
    }
    // The sections must be the ones that the tags name.
    assert!(matches!(
        loft_proof(
            &ctx,
            None,
            Some(&views),
            loft_source,
            [23, 19],
            curves,
            no_points,
        ),
        Err(Unproved::Result)
    ));

    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = 8192;
    let (bounded, _) =
        DecodeContext::from_root_bytes(&payload, &arena, &policy).expect("document context");
    bounded
        .retain_bytes(8191, "active body")
        .expect("active model fits");
    let views = StateViews::new(&carrier, &closed, 1 << 20);
    let Err(Unproved::Bounded(cause @ StateLimit::Resource(limit))) = loft_proof(
        &bounded,
        Some(&consumed_cap()),
        Some(&views),
        loft_source,
        LOFT_SECTIONS,
        curves,
        no_points,
    ) else {
        panic!("the named state exceeds the remaining retained bytes");
    };
    assert_eq!(limit.dimension, ResourceDimension::RetainedBytes);
    assert_eq!(limit.operation, "keep Inventor history state evidence");
    let loss = NativeReason::ResultStateBounded(cause).note();
    assert!(loss.message.contains("RetainedBytes"), "{}", loss.message);
    assert!(loss.message.contains(limit.operation), "{}", loss.message);
    assert!(!loss.message.contains("work cap"), "{}", loss.message);
    assert!(bounded.resource_refusal().is_none());
}

const GENERATOR: u32 = 17;

/// The sweep tags `(section, span, role)` of a face and its surface.
type TaggedFace = ((i64, i64, i64), serde_json::Value);

fn plane_json(origin: [f64; 3], normal: [f64; 3], u_axis: [f64; 3]) -> serde_json::Value {
    json!({"kind":"plane","origin":{"x":origin[0],"y":origin[1],"z":origin[2]},"normal":{"x":normal[0],"y":normal[1],"z":normal[2]},"u_axis":{"x":u_axis[0],"y":u_axis[1],"z":u_axis[2]}})
}

fn cylinder_json(origin: [f64; 3], radius: f64) -> serde_json::Value {
    json!({"kind":"cylinder","origin":{"x":origin[0],"y":origin[1],"z":origin[2]},"axis":{"x":0.0,"y":0.0,"z":1.0},"ref_direction":{"x":1.0,"y":0.0,"z":0.0},"radius":radius})
}

/// A solid whose faces carry the sweep tags `(section, span, role)` of the
/// generator `GENERATOR`, each with the given surface.
fn tagged_model(faces: &[TaggedFace]) -> CadIr {
    let name = |kind: &str, i: usize| format!("test:model:{kind}#{kind}{i}");
    let mut partial = json!({
        "bodies": [{"id":"test:model:body#b", "kind":"solid"}],
        "regions": [{"id":"test:model:region#r", "body":"test:model:body#b", "shells":["test:model:shell#s"]}],
        "shells": [{"id":"test:model:shell#s", "region":"test:model:region#r", "members":[]}],
        "faces": (0..faces.len()).map(|i| json!({"id":name("face", i),"shell":"test:model:shell#s", "surface":name("surface", i), "sense":"forward", "loops":{"kind":"unspecified","loops":[]}, "non_boundary_wires":[]})).collect::<Vec<_>>(),
        "surfaces": faces.iter().enumerate().map(|(i, (_, geometry))| json!({"id":name("surface", i), "geometry":{"kind":"solved","value":geometry}})).collect::<Vec<_>>(),
    });
    let attributes = faces.iter().enumerate().map(|(i, ((section, span, role), _))| {
        let mut values = vec![json!({"kind":"reference","value":"x"});5];
        values.push(json!({"kind":"string","value":"INV_NMX_SWEEPGENERATED_TAG"}));
        values.extend([1,44,1,i64::from(GENERATOR),-1].into_iter().map(|value|json!({"kind":"integer","value":value})));
        values.extend([*section, *span, *role].into_iter().chain([0;7]).map(|value|json!({"kind":"integer","value":value})));
        json!({"id":format!("test:model:attribute#a{i}"),"name":"ATTRIB_CUSTOM-attrib","target":{"entity":{"kind":"face","value":name("face", i)}},"values":values})
    }).collect::<Vec<_>>();
    let partial = partial.as_object_mut().expect("partial model");
    let mut ir = CadIr::empty();
    let mut geometry =
        cadmpeg_core::serde_erase::json::to_value(&ir.geometry).expect("empty topology");
    geometry
        .as_object_mut()
        .expect("topology object")
        .extend(partial.clone());
    ir.geometry =
        cadmpeg_core::serde_erase::json::from_value(geometry).expect("synthetic owned solid");
    ir.model.attributes = cadmpeg_core::serde_erase::json::from_value(attributes.into())
        .expect("synthetic attributes");
    ir
}

fn model_line(start: [f64; 3], end: [f64; 3]) -> SweepCurve {
    SweepCurve::Line {
        start: Point3::new(start[0], start[1], start[2]),
        end: Point3::new(end[0], end[1], end[2]),
    }
}

/// The rectangle with corners (2, 0, 0), (4, 0, 0), (4, 0, 5), (2, 0, 5) in
/// the plane y = 0, as four section curves named 1 to 4.
fn rectangle() -> Vec<(i64, SweepCurve)> {
    vec![
        (1, model_line([2.0, 0.0, 0.0], [4.0, 0.0, 0.0])),
        (2, model_line([4.0, 0.0, 0.0], [4.0, 0.0, 5.0])),
        (3, model_line([4.0, 0.0, 5.0], [2.0, 0.0, 5.0])),
        (4, model_line([2.0, 0.0, 5.0], [2.0, 0.0, 0.0])),
    ]
}

fn pt(x: f64, y: f64, z: f64) -> Point3 {
    Point3::new(x, y, z)
}

/// The plane y = 0 of the rectangle, as a point and a normal.
fn rectangle_plane() -> (Point3, cadmpeg_ir::math::Vector3) {
    (
        pt(0.0, 0.0, 0.0),
        cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0),
    )
}

/// A counterclockwise arc about the z axis as the path span `name`.
fn path_arc(name: i64, center: Point3, from: Point3, quarter: bool) -> PathSpan {
    let radius = from.vector_from(center).norm();
    let (x, y) = (from.x - center.x, from.y - center.y);
    // A quarter turn carries (x, y) to (-y, x); the middle is the eighth turn.
    let (to, half) = if quarter {
        let eighth = std::f64::consts::FRAC_PI_4;
        let (sin, cos) = eighth.sin_cos();
        (
            pt(center.x - y, center.y + x, from.z),
            pt(
                center.x + x * cos - y * sin,
                center.y + x * sin + y * cos,
                from.z,
            ),
        )
    } else {
        (from, from)
    };
    PathSpan {
        name,
        curve: SweepCurve::Arc {
            center,
            radius,
            normal: cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
        },
        from,
        to,
        middle: Some(half),
    }
}

fn path_line(name: i64, from: Point3, to: Point3) -> PathSpan {
    PathSpan {
        name,
        curve: SweepCurve::Line {
            start: from,
            end: to,
        },
        from,
        to,
        middle: None,
    }
}

/// A quarter turn of radius 3 about the z axis, as the one path span 9.
fn quarter_turn() -> Vec<PathSpan> {
    vec![path_arc(9, pt(0.0, 0.0, 0.0), pt(3.0, 0.0, 0.0), true)]
}

/// The faces of the rectangle turned a quarter about the z axis: the annulus
/// planes z = 0 and z = 5 from the horizontal sides, the cylinders of radius 4
/// and 2 from the vertical sides, and the two cap planes that hold the axis.
fn rectangle_faces(axis_x: f64) -> Vec<TaggedFace> {
    let x = [1.0, 0.0, 0.0];
    vec![
        ((0, 0, 4), plane_json([0.0; 3], [0.0, 1.0, 0.0], x)),
        (
            (0, 0, 12),
            plane_json([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ),
        ((1, 9, 20), plane_json([0.0; 3], [0.0, 0.0, 1.0], x)),
        ((2, 9, 20), cylinder_json([axis_x, 0.0, 0.0], 4.0)),
        ((3, 9, 20), plane_json([0.0, 0.0, 5.0], [0.0, 0.0, 1.0], x)),
        ((4, 9, 20), cylinder_json([axis_x, 0.0, 0.0], 2.0)),
    ]
}

fn partition(faces: &[TaggedFace], op: BodyBoolean) -> Option<()> {
    partition_of(&tagged_model(faces), op)
}

fn partition_of(model: &CadIr, op: BodyBoolean) -> Option<()> {
    sweep_partition(
        model,
        GENERATOR,
        op,
        &rectangle(),
        rectangle_plane(),
        &quarter_turn(),
    )
}

#[test]
fn a_rectangle_turned_about_an_arc_axis_is_two_planes_and_two_coaxial_cylinders() {
    // A vertical line at distance r from the axis sweeps the cylinder of
    // radius r about it; a horizontal line sweeps the plane through it.
    assert!(partition(&rectangle_faces(0.0), BodyBoolean::NewBody).is_some());
    // A cylinder whose axis is translated off the arc axis is refused.
    assert!(partition(&rectangle_faces(0.5), BodyBoolean::NewBody).is_none());
    assert!(partition(&rectangle_faces(0.5), BodyBoolean::Cut).is_none());
}

#[test]
fn a_cut_or_join_can_own_a_subset_of_the_pairs_and_no_caps() {
    let side = rectangle_faces(0.0)[2..].to_vec();
    assert!(partition(&side, BodyBoolean::Cut).is_some());
    assert!(partition(&side, BodyBoolean::Join).is_some());
    assert!(partition(&side[..2], BodyBoolean::Cut).is_some());
    // A new body owns every pair and both caps.
    assert!(partition(&side, BodyBoolean::NewBody).is_none());
    let mut missing_pair = rectangle_faces(0.0);
    missing_pair.pop();
    assert!(partition(&missing_pair, BodyBoolean::NewBody).is_none());
    let mut one_cap = rectangle_faces(0.0);
    one_cap.remove(1);
    assert!(partition(&one_cap, BodyBoolean::NewBody).is_none());
    assert!(partition(&one_cap, BodyBoolean::Join).is_some());
    // No cap of a new body holds the section.
    let mut apart = rectangle_faces(0.0);
    apart[0].1 = plane_json([0.0, 1.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
    apart[1].1 = plane_json([0.0, 2.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
    assert!(partition(&apart, BodyBoolean::NewBody).is_none());
    // A cut or join splits faces: a pair or a cap role can have two faces.
    let mut split = rectangle_faces(0.0);
    split.push(split[3].clone());
    split.push(split[0].clone());
    assert!(partition(&split, BodyBoolean::Join).is_some());
    assert!(partition(&split, BodyBoolean::NewBody).is_none());
    // No side face proves nothing, and an intersection is not a sweep form.
    assert!(partition(&rectangle_faces(0.0)[..2], BodyBoolean::Cut).is_none());
    assert!(partition(&rectangle_faces(0.0), BodyBoolean::Intersect).is_none());
}

#[test]
fn a_face_that_matches_no_pair_refuses_the_whole_result() {
    // The vertical line 2 is at distance 4 from the axis, not 2.
    let mut swapped = rectangle_faces(0.0);
    swapped[3].1 = cylinder_json([0.0; 3], 2.0);
    assert!(partition(&swapped, BodyBoolean::Cut).is_none());
    // An unknown section curve or span.
    let mut unknown = rectangle_faces(0.0);
    unknown[3].0 = (7, 9, 20);
    assert!(partition(&unknown, BodyBoolean::Cut).is_none());
    unknown[3].0 = (2, 8, 20);
    assert!(partition(&unknown, BodyBoolean::Cut).is_none());
    // A face that repeats a pair with a surface of another kind.
    let mut twice = rectangle_faces(0.0);
    twice[4].0 = (2, 9, 20);
    assert!(partition(&twice, BodyBoolean::Cut).is_none());
    // A horizontal line sweeps a plane, never a cylinder; an unknown role.
    let mut wrong_kind = rectangle_faces(0.0);
    wrong_kind[2].1 = cylinder_json([0.0; 3], 4.0);
    assert!(partition(&wrong_kind, BodyBoolean::Cut).is_none());
    let mut role = rectangle_faces(0.0);
    role[2].0 = (1, 9, 21);
    assert!(partition(&role, BodyBoolean::Cut).is_none());
}

#[test]
fn line_and_arc_sections_along_line_and_arc_paths_generate_their_pair_surfaces() {
    let z = cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0);
    let x_axis = [1.0, 0.0, 0.0];
    // The section plane holds the start of the path span.
    let check = |section: SweepCurve,
                 plane: (Point3, cadmpeg_ir::math::Vector3),
                 span: PathSpan,
                 geometry: serde_json::Value| {
        let model = tagged_model(&[((1, 9, 20), geometry)]);
        sweep_partition(
            &model,
            GENERATOR,
            BodyBoolean::Cut,
            &[(1, section)],
            plane,
            &[span],
        )
        .is_some()
    };
    let y_plane = rectangle_plane();
    let z_plane = (pt(0.0, 0.0, 0.0), z);
    // The segment from (0, 0, 0) to (2, 0, 0) swept along the segment from
    // (0, 0, 0) to (0, 3, 0) spans the plane z = 0.
    let flat = plane_json([0.0; 3], [0.0, 0.0, 1.0], x_axis);
    let along_x = model_line([0.0; 3], [2.0, 0.0, 0.0]);
    let along_y = path_line(9, pt(0.0, 0.0, 0.0), pt(0.0, 3.0, 0.0));
    assert!(check(along_x, y_plane, along_y, flat.clone()));
    // A path along the section line leaves no area between them.
    let along_x_path = path_line(9, pt(0.0, 0.0, 0.0), pt(5.0, 0.0, 0.0));
    assert!(!check(along_x, y_plane, along_x_path, flat.clone()));
    assert!(!check(
        along_x,
        y_plane,
        along_y,
        plane_json([0.0, 0.0, 1.0], [0.0, 0.0, 1.0], x_axis)
    ));
    // A circle of radius 2 about the origin in the plane z = 0 swept along
    // the z segment spans the cylinder of radius 2 about the z axis.
    let circle = SweepCurve::Arc {
        center: pt(0.0, 0.0, 0.0),
        radius: 2.0,
        normal: z,
    };
    let rising = path_line(9, pt(0.0, 0.0, 0.0), pt(0.0, 0.0, 4.0));
    assert!(check(circle, z_plane, rising, cylinder_json([0.0; 3], 2.0)));
    assert!(!check(
        circle,
        z_plane,
        rising,
        cylinder_json([0.0; 3], 2.5)
    ));
    assert!(!check(
        circle,
        z_plane,
        rising,
        cylinder_json([1.0, 0.0, 0.0], 2.0)
    ));
    // A circle of radius 1 centered at (5, 0, 0) in the plane y = 0, swept a
    // quarter turn about the z axis through the origin, spans the torus with
    // major radius 5 and minor radius 1 about that axis.
    let minor = SweepCurve::Arc {
        center: pt(5.0, 0.0, 0.0),
        radius: 1.0,
        normal: cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0),
    };
    let turn = path_arc(9, pt(0.0, 0.0, 0.0), pt(5.0, 0.0, 0.0), true);
    let torus = |major: f64| json!({"kind":"torus","center":{"x":0.0,"y":0.0,"z":0.0},"axis":{"x":0.0,"y":0.0,"z":1.0},"ref_direction":{"x":1.0,"y":0.0,"z":0.0},"major_radius":major,"minor_radius":1.0});
    assert!(check(minor, y_plane, turn, torus(5.0)));
    assert!(!check(minor, y_plane, turn, torus(4.0)));
    assert!(!check(minor, y_plane, turn, cylinder_json([0.0; 3], 5.0)));
}

/// The rectangle swept 10 along +y from (3, 0, 2.5), then a quarter turn of
/// radius 4 about the axis through (-1, 10) along z. The faces are the
/// planes of the line span, then the planes z = 0 and z = 5 and the
/// cylinders of radius 5 and 3 about that axis.
fn line_then_arc() -> (Vec<PathSpan>, Vec<TaggedFace>) {
    let line = path_line(12, pt(3.0, 0.0, 2.5), pt(3.0, 10.0, 2.5));
    let arc = path_arc(15, pt(-1.0, 10.0, 2.5), pt(3.0, 10.0, 2.5), true);
    let x = [1.0, 0.0, 0.0];
    let faces = vec![
        ((0, 0, 4), plane_json([0.0; 3], [0.0, 1.0, 0.0], x)),
        (
            (0, 0, 12),
            plane_json([-1.0, 10.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ),
        ((1, 12, 20), plane_json([0.0; 3], [0.0, 0.0, 1.0], x)),
        (
            (2, 12, 20),
            plane_json([4.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ),
        ((3, 12, 20), plane_json([0.0, 0.0, 5.0], [0.0, 0.0, 1.0], x)),
        (
            (4, 12, 20),
            plane_json([2.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ),
        ((1, 15, 20), plane_json([0.0; 3], [0.0, 0.0, 1.0], x)),
        ((2, 15, 20), cylinder_json([-1.0, 10.0, 0.0], 5.0)),
        ((3, 15, 20), plane_json([0.0, 0.0, 5.0], [0.0, 0.0, 1.0], x)),
        ((4, 15, 20), cylinder_json([-1.0, 10.0, 0.0], 3.0)),
    ];
    (vec![line, arc], faces)
}

#[test]
fn the_section_follows_the_path_frame_over_the_spans_before_each_span() {
    let (path, faces) = line_then_arc();
    let check = |faces: &[TaggedFace], path: &[PathSpan], op| {
        sweep_partition(
            &tagged_model(faces),
            GENERATOR,
            op,
            &rectangle(),
            rectangle_plane(),
            path,
        )
        .is_some()
    };
    assert!(check(&faces, &path, BodyBoolean::NewBody));
    // The same path from its other end gives the same result: the end that
    // lies in the section plane is the start.
    let backward: Vec<PathSpan> = path
        .iter()
        .rev()
        .map(|span| PathSpan {
            from: span.to,
            to: span.from,
            ..*span
        })
        .collect();
    assert!(check(&faces, &backward, BodyBoolean::NewBody));
    // The cylinders hold only for the section moved 10 along the line: the
    // section edge at x = 4 is 5 from the axis, not 5.4 or the unmoved 6.
    let mut unmoved = faces.clone();
    unmoved[7].1 = cylinder_json([-1.0, 0.0, 0.0], 5.0);
    assert!(!check(&unmoved, &path, BodyBoolean::Cut));
    let mut swapped = faces.clone();
    swapped[7].1 = cylinder_json([-1.0, 10.0, 0.0], 3.0);
    assert!(!check(&swapped, &path, BodyBoolean::Cut));
    // The end cap holds the section at the path end, not at the start.
    let mut early = faces.clone();
    early[1].1 = plane_json([0.0, 10.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
    assert!(!check(&early, &path, BodyBoolean::NewBody));
    assert!(!check(&early, &path, BodyBoolean::Join));
    // No end of the path lies in the section plane.
    let away = (
        pt(0.0, -5.0, 0.0),
        cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0),
    );
    let in_plane = |plane, path: &[PathSpan]| {
        sweep_partition(
            &tagged_model(&faces),
            GENERATOR,
            BodyBoolean::NewBody,
            &rectangle(),
            plane,
            path,
        )
        .is_some()
    };
    assert!(!in_plane(away, &path));
}

#[test]
fn a_cut_or_join_result_can_keep_faces_of_the_bodies_it_works_on() {
    let mut model = tagged_model(&rectangle_faces(0.0));
    let mut other = model.geometry.faces[2].clone();
    other.id = cadmpeg_core::serde_erase::json::from_value(json!("test:model:face#other"))
        .expect("face id");
    model.geometry.faces.push(other);
    let check = |op| partition_of(&model, op);
    assert!(check(BodyBoolean::Cut).is_some());
    assert!(check(BodyBoolean::Join).is_some());
    // A new body is made of the faces of its own sweep alone.
    assert!(check(BodyBoolean::NewBody).is_none());
}

/// The model with each sweep naming attribute in the legacy class chain of a
/// schema-40 carrier: five common fields, the schema, one source name with
/// name value -1, and the same tail.
fn legacy_sweep_model(faces: &[TaggedFace]) -> CadIr {
    let mut model = tagged_model(faces);
    for attribute in &mut model.model.attributes {
        let tail = attribute.values.split_off(11);
        attribute.values.truncate(5);
        attribute.name = LEGACY_SWEEP_CLASS.to_owned();
        let integer = |value: i64| Some(AttributeValue::Integer(value));
        attribute
            .values
            .extend([40, 1, i64::from(GENERATOR), -1].map(integer));
        attribute.values.extend(tail);
    }
    model
}

#[test]
fn a_legacy_sweep_name_is_the_schema_44_name_with_the_class_chain_prefix() {
    let faces = rectangle_faces(0.0);
    let check = partition_of;
    let legacy = legacy_sweep_model(&faces);
    assert!(check(&legacy, BodyBoolean::NewBody).is_some());
    assert!(sweep_partition(
        &legacy,
        GENERATOR + 1,
        BodyBoolean::Cut,
        &rectangle(),
        rectangle_plane(),
        &quarter_turn()
    )
    .is_none());
    // The tail belongs to the first source name. A face that names another
    // feature first is not owned, and a name after the generator is allowed.
    let integer = |value: i64| Some(AttributeValue::Integer(value));
    let mut after = legacy.clone();
    after.model.attributes[0]
        .values
        .splice(6..9, [2, i64::from(GENERATOR), -1, 99, 5].map(integer));
    assert!(check(&after, BodyBoolean::NewBody).is_some());
    let mut before = legacy.clone();
    before.model.attributes[0]
        .values
        .splice(6..9, [2, 99, 5, i64::from(GENERATOR), -1].map(integer));
    assert!(check(&before, BodyBoolean::NewBody).is_none());
    assert!(check(&before, BodyBoolean::Cut).is_some());
    // A name value other than -1 is not a name of the sweep.
    let mut positive = legacy;
    positive.model.attributes[0].values[8] = Some(AttributeValue::Integer(3));
    assert!(check(&positive, BodyBoolean::Cut).is_none());
}

#[test]
fn a_cap_holds_the_section_only_in_the_plane_of_the_section() {
    // A half disc of radius 2 in the plane y = 0: the diameter along x and the
    // arc about the origin.
    let y = cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0);
    let half_disc = vec![
        (1, model_line([-2.0, 0.0, 0.0], [2.0, 0.0, 0.0])),
        (
            2,
            SweepCurve::Arc {
                center: pt(0.0, 0.0, 0.0),
                radius: 2.0,
                normal: y,
            },
        ),
    ];
    let x = [1.0, 0.0, 0.0];
    let path = [path_line(9, pt(0.0, 0.0, 0.0), pt(0.0, 3.0, 0.0))];
    let check = |cap: serde_json::Value| {
        let faces = [
            ((0, 0, 4), cap),
            // The diameter swept along y spans the plane z = 0.
            ((1, 9, 20), plane_json([0.0; 3], [0.0, 0.0, 1.0], x)),
        ];
        sweep_partition(
            &tagged_model(&faces),
            GENERATOR,
            BodyBoolean::Cut,
            &half_disc,
            (pt(0.0, 0.0, 0.0), y),
            &path,
        )
        .is_some()
    };
    // The plane of the section holds it.
    assert!(check(plane_json([0.0; 3], [0.0, 1.0, 0.0], x)));
    // The plane z = 0 is perpendicular to the section. It holds both ends of
    // the diameter and the center of the arc, and not the arc.
    assert!(!check(plane_json([0.0; 3], [0.0, 0.0, 1.0], x)));
    // A plane through the section line that is turned about it holds the
    // diameter only.
    assert!(!check(plane_json(
        [0.0; 3],
        [0.0, 0.6, 0.8],
        [1.0, 0.0, 0.0]
    )));
}

#[test]
fn a_cap_holds_every_edge_of_a_section_curve_cut_by_other_curves() {
    let y = cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0);
    let x = [1.0, 0.0, 0.0];
    let path = [path_line(9, pt(0.0, 0.0, 0.0), pt(0.0, 3.0, 0.0))];
    let cap = plane_json([0.0; 3], [0.0, 1.0, 0.0], x);
    let check = |section: &[(i64, SweepCurve)]| {
        let faces = [((0, 0, 4), cap.clone())];
        // The one cap and one side face of a cut.
        let mut faces = faces.to_vec();
        faces.push(((1, 9, 20), plane_json([0.0; 3], [0.0, 0.0, 1.0], x)));
        sweep_partition(
            &tagged_model(&faces),
            GENERATOR,
            BodyBoolean::Cut,
            section,
            (pt(0.0, 0.0, 0.0), y),
            &path,
        )
        .is_some()
    };
    // Both edges of the one curve 1 lie in the plane of the cap.
    let first = model_line([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
    let second = model_line([1.0, 0.0, 0.0], [2.0, 0.0, 0.0]);
    assert!(check(&[(1, first), (1, second)]));
    // The second edge leaves the plane of the cap.
    let off = model_line([1.0, 0.0, 0.0], [2.0, 1.0, 0.0]);
    assert!(!check(&[(1, first), (1, off)]));
}

#[test]
fn a_line_that_skews_the_arc_axis_does_not_span_a_cone() {
    let z = cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0);
    // The segment from (2, 0, 0) to (3, 0, 1) turned about the z axis spans the
    // cone of half angle 45 degrees that holds radius 2 at the origin.
    let cone = json!({"kind":"cone","origin":{"x":0.0,"y":0.0,"z":0.0},"axis":{"x":0.0,"y":0.0,"z":1.0},"ref_direction":{"x":1.0,"y":0.0,"z":0.0},"radius":2.0,"ratio":1.0,"half_angle":std::f64::consts::FRAC_PI_4});
    let check = |line: SweepCurve| {
        sweep_partition(
            &tagged_model(&[((1, 9, 20), cone.clone())]),
            GENERATOR,
            BodyBoolean::Cut,
            &[(1, line)],
            rectangle_plane(),
            &[path_arc(9, pt(0.0, 0.0, 0.0), pt(5.0, 0.0, 0.0), true)],
        )
        .is_some()
    };
    assert!(check(model_line([2.0, 0.0, 0.0], [3.0, 0.0, 1.0])));
    // The ends (2, 0, 0) and (1.8, 2.4, 1) both lie on the cone, but the line
    // between them misses the axis.
    assert!(!check(model_line([2.0, 0.0, 0.0], [1.8, 2.4, 1.0])));
    // The ends (2, 0, 0) and (-3, 0, 1) lie on opposite generators in the one
    // axial plane y = 0, but the line between them misses the apex (0, 0, -2).
    assert!(!check(model_line([2.0, 0.0, 0.0], [-3.0, 0.0, 1.0])));
    let _ = z;
}

#[test]
fn a_malformed_legacy_name_leaves_its_face_unowned_unless_it_names_the_sweep() {
    let faces = rectangle_faces(0.0);
    let legacy = legacy_sweep_model(&faces);
    let check = partition_of;
    assert!(check(&legacy, BodyBoolean::NewBody).is_some());
    let integer = |value: i64| Some(AttributeValue::Integer(value));
    // A record of another face that is too short or has no integer source
    // name stays unowned and the sweep stays proved.
    let mut other = legacy.clone();
    let mut stray = other.model.attributes[0].clone();
    stray.id = cadmpeg_core::serde_erase::json::from_value(json!("test:model:attribute#stray"))
        .expect("id");
    stray.target.entity = AttributeTarget::Face(
        cadmpeg_core::serde_erase::json::from_value(json!("test:model:face#stray"))
            .expect("face id"),
    );
    other.model.attributes.push(stray.clone());
    for malformed in [
        vec![integer(0), integer(0)],
        // The count is below one.
        {
            let mut values = stray.values.clone();
            values[6] = integer(0);
            values
        },
        // The count runs past the integers.
        {
            let mut values = stray.values.clone();
            values.truncate(8);
            values[6] = integer(5);
            values[7] = integer(99);
            values
        },
        // A source name that is not an integer.
        {
            let mut values = stray.values.clone();
            values[7] = None;
            values
        },
    ] {
        let mut model = other.clone();
        model.model.attributes.last_mut().expect("stray").values = malformed;
        assert!(
            check(&model, BodyBoolean::Cut).is_some(),
            "unrelated malformed record"
        );
    }
    // A tail of more or fewer than ten integers, or with a nonzero value after
    // the role, is not the sweep tail: the record refuses the sweep.
    for edit in [
        |values: &mut Vec<Option<AttributeValue>>| values.push(Some(AttributeValue::Integer(0))),
        |values: &mut Vec<Option<AttributeValue>>| {
            values.pop();
        },
        |values: &mut Vec<Option<AttributeValue>>| {
            let last = values.len() - 1;
            values[last] = Some(AttributeValue::Integer(1));
        },
    ] {
        let mut model = legacy.clone();
        edit(&mut model.model.attributes[0].values);
        assert!(check(&model, BodyBoolean::Cut).is_none());
    }
    // A record whose first source name is the sweep but that lacks the owned
    // form refuses the sweep.
    let mut truncated = legacy.clone();
    truncated.model.attributes[0].values.truncate(8);
    truncated.model.attributes[0].values[6] = integer(2);
    assert!(check(&truncated, BodyBoolean::Cut).is_none());
}

#[test]
fn a_path_with_both_ends_in_the_section_plane_proves_from_either_end() {
    // The rectangle swept 10 along +y from (3, 0, 2.5), a half turn of radius 4
    // about the axis through (-1, 10) along z as two quarter turns, and 10
    // back along -y: both ends lie in the plane y = 0.
    let path = vec![
        path_line(12, pt(3.0, 0.0, 2.5), pt(3.0, 10.0, 2.5)),
        path_arc(15, pt(-1.0, 10.0, 2.5), pt(3.0, 10.0, 2.5), true),
        path_arc(16, pt(-1.0, 10.0, 2.5), pt(-1.0, 14.0, 2.5), true),
        path_line(18, pt(-5.0, 10.0, 2.5), pt(-5.0, 0.0, 2.5)),
    ];
    let x = [1.0, 0.0, 0.0];
    let faces = |x_side: f64| {
        vec![
            ((0, 0, 4), plane_json([0.0; 3], [0.0, 1.0, 0.0], x)),
            ((1, 12, 20), plane_json([0.0; 3], [0.0, 0.0, 1.0], x)),
            (
                (2, 12, 20),
                plane_json([x_side, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ),
        ]
    };
    let check = |faces: &[TaggedFace], path: &[PathSpan]| {
        sweep_partition(
            &tagged_model(faces),
            GENERATOR,
            BodyBoolean::Cut,
            &rectangle(),
            rectangle_plane(),
            path,
        )
        .is_some()
    };
    let backward: Vec<PathSpan> = path
        .iter()
        .rev()
        .map(|span| PathSpan {
            from: span.to,
            to: span.from,
            ..*span
        })
        .collect();
    assert!(check(&faces(4.0), &path));
    assert!(check(&faces(4.0), &backward));
    // The side at x = 4 is not at x = 3 from either end.
    assert!(!check(&faces(3.0), &path));
    assert!(!check(&faces(3.0), &backward));
}

/// History states of a joined loft: the state after it and the state before
/// it, each with its own outcome.
pub(super) struct PairStates {
    pub(super) after: (CadIr, fn(&CadIr) -> StateModel),
    pub(super) before: (CadIr, fn(&CadIr) -> StateModel),
}

pub(super) fn held(model: &CadIr) -> StateModel {
    StateModel::Model(crate::test_support::history_carrier::state_evidence(model))
}

impl ResultStates for PairStates {
    fn after(&self, _: &DecodeContext<'_>, _: u32) -> Result<Rc<StateModel>, CodecError> {
        Ok(Rc::new((self.after.1)(&self.after.0)))
    }

    fn before(&self, _: &DecodeContext<'_>, _: u32) -> Result<Rc<StateModel>, CodecError> {
        Ok(Rc::new((self.before.1)(&self.before.0)))
    }

    fn introduces(&self, _: u32, _: i64) -> bool {
        false
    }
}

fn join_proof(states: Option<&dyn ResultStates>) -> Result<(), Unproved> {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    loft_join_proof(&ctx, states, 17, [19, 23], legacy_curves, no_points)
}

/// The complete legacy loft with its foreign face removed: the result body
/// holds the faces of the loft only.
fn unmerged() -> CadIr {
    let mut model = legacy_model();
    model.geometry.faces.pop();
    model.model.attributes.pop();
    model
}

#[test]
fn a_joined_loft_is_proved_by_its_foreign_face_and_a_solid_before_it() {
    let states = PairStates {
        after: (legacy_model(), held),
        before: (model(), held),
    };
    assert!(join_proof(Some(&states)).is_ok());
    assert!(matches!(join_proof(None), Err(Unproved::Result)));
}

#[test]
fn a_result_body_of_the_loft_faces_alone_is_not_a_join() {
    let states = PairStates {
        after: (unmerged(), held),
        before: (model(), held),
    };
    assert!(matches!(
        join_proof(Some(&states)),
        Err(Unproved::NotJoined)
    ));
}

#[test]
fn a_joined_loft_admits_a_state_after_it_with_one_cap_merged_away() {
    // `consumed_cap` names the cap of the last section and both curves. The
    // join merges the other cap into the joined body.
    let states = PairStates {
        after: (consumed_cap(), held),
        before: (model(), held),
    };
    assert!(join_proof(Some(&states)).is_ok());
}

#[test]
fn a_joined_loft_requires_the_named_result_in_the_state_after_it() {
    let joined = |after: CadIr, curves: fn(usize) -> Vec<i64>| {
        let states = PairStates {
            after: (after, held),
            before: (model(), held),
        };
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        loft_join_proof(&ctx, Some(&states), 17, [19, 23], curves, no_points)
    };
    // No named cap face.
    let mut capless = legacy_cap(0, 99, [0, 19, 260]);
    capless.model.attributes[1] = legacy_cap(1, 99, [0, 23, 260]).model.attributes[1].clone();
    assert!(matches!(
        joined(capless, legacy_curves),
        Err(Unproved::Result)
    ));
    // A named curve that the section boundary does not hold.
    assert!(matches!(
        joined(legacy_model(), |section| [vec![9], vec![3]][section]
            .clone()),
        Err(Unproved::Result)
    ));
    // Two curves of one section without a side face.
    assert!(matches!(
        joined(legacy_model(), |section| [vec![8, 9, 10], vec![3]][section]
            .clone()),
        Err(Unproved::Result)
    ));
    // Another generator names no face.
    let states = PairStates {
        after: (legacy_model(), held),
        before: (model(), held),
    };
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    assert!(matches!(
        loft_join_proof(&ctx, Some(&states), 99, [19, 23], legacy_curves, no_points),
        Err(Unproved::Result)
    ));
}

/// A state model read for a test history state.
type StateRead = fn(&CadIr) -> StateModel;

#[test]
fn a_joined_loft_requires_a_solid_with_enough_faces_in_the_state_before_it() {
    let cases: [(CadIr, StateRead); 2] = [
        (CadIr::empty(), held),
        (model(), |_| StateModel::Unavailable),
    ];
    for (before, outcome) in cases {
        let states = PairStates {
            after: (legacy_model(), held),
            before: (before, outcome),
        };
        assert!(matches!(
            join_proof(Some(&states)),
            Err(Unproved::NotJoined)
        ));
    }
    let failed = PairStates {
        after: (legacy_model(), held),
        before: (model(), |_| StateModel::Failed),
    };
    assert!(matches!(
        join_proof(Some(&failed)),
        Err(Unproved::StateFailed)
    ));
    let bounded = PairStates {
        after: (legacy_model(), held),
        before: (model(), |_| StateModel::Bounded(StateLimit::Work)),
    };
    assert!(matches!(
        join_proof(Some(&bounded)),
        Err(Unproved::Bounded(StateLimit::Work))
    ));
    let after_failed = PairStates {
        after: (legacy_model(), |_| StateModel::Failed),
        before: (model(), held),
    };
    assert!(matches!(
        join_proof(Some(&after_failed)),
        Err(Unproved::StateFailed)
    ));
}

/// `legacy_model` with the attribute of the cap face `index` replaced by the
/// generator `generator` and the tail `tail`.
fn legacy_cap(index: usize, generator: i64, tail: [i64; 3]) -> CadIr {
    let mut model = legacy_model();
    let values = &mut model.model.attributes[index].values;
    values[7] = Some(AttributeValue::Integer(generator));
    values.truncate(9);
    values.extend(tail.map(|value| Some(AttributeValue::Integer(value))));
    model
}

#[test]
fn a_joined_legacy_loft_admits_split_caps_and_one_unnamed_curve_per_section() {
    let joined = |model: &CadIr, curves: fn(usize) -> Vec<i64>| {
        legacy_loft_in(model.into(), 17, [19, 23], curves, no_points, true).is_some()
    };
    let strict = |model: &CadIr, curves: fn(usize) -> Vec<i64>| {
        legacy_loft(model, 17, [19, 23], curves).is_some()
    };
    // Two named faces of one section and none of the other.
    let split = legacy_cap(1, 17, [0, 19, 260]);
    assert!(joined(&split, legacy_curves));
    assert!(!strict(&split, legacy_curves));
    // One cap face, one curve of each section without a side face.
    let one_cap = legacy_cap(1, 99, [0, 23, 260]);
    let extra = |section: usize| [vec![8, 9], vec![3, 4]][section].clone();
    assert!(joined(&one_cap, extra));
    assert!(!strict(&one_cap, extra));
    assert!(!strict(&legacy_model(), extra));
    // Two unnamed curves of a section exceed the merged end.
    assert!(!joined(&one_cap, |section| [vec![8, 9, 10], vec![3]]
        [section]
        .clone()));
    // A cap of another section or no cap at all is not a loft cap.
    assert!(!joined(&legacy_cap(1, 17, [0, 31, 260]), legacy_curves));
    let mut capless = legacy_cap(0, 99, [0, 19, 260]);
    capless.model.attributes[1] = legacy_cap(1, 99, [0, 23, 260]).model.attributes[1].clone();
    assert!(!joined(&capless, legacy_curves));
    // A named curve outside the section boundary is a face of another loft.
    assert!(!joined(&one_cap, |section| [vec![9], vec![3]][section].clone()));
    // A joined loft of another generator is not this loft.
    assert!(legacy_loft_in(
        (&split).into(),
        99,
        [19, 23],
        legacy_curves,
        no_points,
        true
    )
    .is_none());
}

#[test]
fn a_joined_loft_with_split_caps_is_proved_by_the_preceding_state() {
    let states = PairStates {
        after: (legacy_cap(1, 17, [0, 19, 260]), held),
        before: (model(), held),
    };
    assert!(join_proof(Some(&states)).is_ok());
}

/// `model()` with its last face moved into a second solid body.
fn two_bodies() -> CadIr {
    let mut model = model();
    let mut geometry = json::to_value(&model.geometry).expect("topology");
    let object = geometry.as_object_mut().expect("topology object");
    let push = |object: &mut serde_json::Map<String, serde_json::Value>, key: &str, value| {
        object
            .get_mut(key)
            .and_then(|array| array.as_array_mut())
            .expect("arena")
            .push(value);
    };
    push(
        object,
        "bodies",
        json!({"id":"test:model:body#b2", "kind":"solid"}),
    );
    push(
        object,
        "regions",
        json!({"id":"test:model:region#r2", "body":"test:model:body#b2", "shells":["test:model:shell#s2"]}),
    );
    push(
        object,
        "shells",
        json!({"id":"test:model:shell#s2", "region":"test:model:region#r2", "members":[]}),
    );
    object["faces"][2]["shell"] = json!("test:model:shell#s2");
    model.geometry = json::from_value(geometry).expect("two bodies");
    model
}

/// `legacy_model` with two more faces that the loft does not name.
fn three_foreign_faces() -> CadIr {
    let mut model = legacy_model();
    for id in ["f4", "f5"] {
        let mut face = model.geometry.faces[3].clone();
        face.id = json::from_value(json!(format!("test:model:face#{id}"))).expect("id");
        model.geometry.faces.push(face);
    }
    model
}

#[test]
fn a_joined_loft_needs_one_solid_before_it_with_the_foreign_faces() {
    let proof = |before: CadIr| {
        join_proof(Some(&PairStates {
            after: (three_foreign_faces(), held),
            before: (before, held),
        }))
    };
    assert!(proof(model()).is_ok());
    // Two solid bodies of two and one faces hold three faces together, and
    // neither holds the three foreign faces.
    assert!(matches!(proof(two_bodies()), Err(Unproved::NotJoined)));
}

#[test]
fn a_joined_loft_whose_source_no_state_lists_stays_unproved() {
    struct Unlisted;
    impl ResultStates for Unlisted {
        fn after(&self, _: &DecodeContext<'_>, _: u32) -> Result<Rc<StateModel>, CodecError> {
            Ok(Rc::new(StateModel::Unavailable))
        }

        fn introduces(&self, _: u32, _: i64) -> bool {
            false
        }
    }
    assert!(matches!(join_proof(Some(&Unlisted)), Err(Unproved::Result)));
}
