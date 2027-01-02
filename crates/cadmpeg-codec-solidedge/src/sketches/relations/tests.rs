// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use std::f64::consts::FRAC_PI_2;

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::ops::sketch::{DefiningRole, Operand, Planar, PlanarCurve, SketchRelation};
use cadmpeg_ir::report::Severity;

use crate::test_support::arcs::ArcRecord;
use crate::test_support::{
    cluster_and_map, cluster_table, decode, document, messages, navigator_body, profile_2d_body,
    profile_body, profile_set_body, second_member_table, type_table, Object, ProfileFrame,
};

const CLASSES: &[&str] = &[
    "ReferencePlaneObject",
    "CLSID_JMPart",
    "CLSID_JMPartOwner",
    "FeatureNavigatorObject",
    "CLSID_JProfileSet",
    "CLSID_JProfile",
    "CLSID_JProfile2d",
    "CLSID_JLine2d",
    "CLSID_JCircle2d",
    "CLSID_JArc2d",
    "CLSID_JKeyPoint2d",
    "CLSID_JPointOn2d",
    "CLSID_JAlignHz2d",
    "CLSID_JAlignVt2d",
    "CLSID_JIntersect2d",
    "CLSID_JMTopologyProxy",
    "CLSID_JHoriz2d",
    "CLSID_JVert2d",
    "CLSID_JPerpendicular2d",
    "CLSID_JTangent2d",
    "CLSID_JEqual2d",
    "CLSID_JConcentric2d",
    "CLSID_JParallel2d",
    "CLSID_JColinear2d",
    "CLSID_JFix2d",
    "CLSID_JSymmetric2d",
    "CLSID_JFilletCns2d",
    "CLSID_JOffsetCns2d",
    "CLSID_JDim",
    "CLSID_JHole2d",
    "CLSID_JEllipArc2d",
    "CLSID_JBspCurve2d",
    "CLSID_JPoint2d",
    "Concentric Constraint",
    "Equal Constraint",
    "Parallel Constraint",
    "Tangent Constraint",
    "KeyPoint Constraint",
    "Horizontal Constraint",
    "Vertical Constraint",
    "OnElement Constraint",
    "AlignHorizontal Constraint",
    "AlignVertical Constraint",
    "Perpendicular Constraint",
    "CLSID_JBspCurve2d",
    "Name Manager object",
    "Double Value Object",
    "Assoc subsystem Standard Relation implementation",
    "LinkCns",
    "CLSID_JLinkCns2d",
    "TopologyProxyObject",
    "CLSID_JExtRefObject",
    "CLSID_JReverseSite",
    "CLSID_JInterPartNode",
    "Line Object",
    "Circle Object",
    "Arc Object",
    "Point Object",
    "BspCurve Object",
    "FilletCns",
];

fn form(name: &str) -> u16 {
    u16::try_from(CLASSES.iter().position(|c| *c == name).unwrap()).unwrap()
}

fn build_doc(members: &[u32], extra: Vec<(u32, &str, Vec<u8>)>) -> Vec<u8> {
    build_listed(&[10], members, extra)
}

/// An extrusion of the profile object 101.
fn extrusion_part() -> Vec<u8> {
    let mut part = vec![0_u8; 136 - 8];
    part[132 - 8..136 - 8].copy_from_slice(&0_u32.to_le_bytes());
    let name = b"JMProtrusionFunction\0";
    part.extend_from_slice(&u32::try_from(name.len()).unwrap().to_le_bytes());
    part.extend_from_slice(name);
    let mut after = vec![0_u8; 76];
    after[72..76].copy_from_slice(&101_u32.to_le_bytes());
    part.extend_from_slice(&after);

    part
}

fn build_listed(listed: &[u32], members: &[u32], extra: Vec<(u32, &str, Vec<u8>)>) -> Vec<u8> {
    let mut owner = vec![0_u8; 40];
    owner.extend_from_slice(b"JMTransmigrateAssocFunction\0");
    owner.extend_from_slice(&[0_u8; 80]);

    let frame = ProfileFrame {
        origin: [0.0, 0.0, 0.0],
        normal: [0.0, 0.0, 1.0],
        x_axis: [1.0, 0.0, 0.0],
    };

    let mut list_body = profile_2d_body(members);
    list_body.extend(second_member_table(members, 1));
    let mut raw = vec![
        (1, "ReferencePlaneObject", vec![0_u8; 16]),
        (2, "ReferencePlaneObject", vec![0_u8; 16]),
        (3, "ReferencePlaneObject", vec![0_u8; 16]),
        (
            4,
            "FeatureNavigatorObject",
            navigator_body([1, 2, 3], listed),
        ),
        (5, "CLSID_JMPartOwner", owner),
        (10, "CLSID_JMPart", extrusion_part()),
        (
            100,
            "CLSID_JProfileSet",
            profile_set_body(&[101], &[], true),
        ),
        (101, "CLSID_JProfile", profile_body(&frame, 102, 1)),
        (102, "CLSID_JProfile2d", list_body),
    ];
    raw.extend(extra);
    raw.sort_by_key(|(id, _, _)| *id);

    let objects: Vec<Object> = raw
        .into_iter()
        .map(|(id, class, body)| Object {
            id,
            form: form(class),
            flags: 0,
            body,
        })
        .collect();
    let (cluster, space_map) = cluster_and_map(&objects);
    let types = type_table(CLASSES, &[]);
    document(&[
        ("PSMtypetable", types),
        ("PSMclustertable", cluster_table(&[0])),
        ("PSMspacemap/0x00000000", space_map),
        ("PSMcluster0", cluster),
    ])
}

fn line_body(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<u8> {
    let mut b = vec![0_u8; 42 - 8];
    for (i, v) in [x0, y0, x1, y1].into_iter().enumerate() {
        b[2 + i * 8..10 + i * 8].copy_from_slice(&v.to_le_bytes());
    }
    b
}

fn arc_body(cx: f64, cy: f64, r: f64, dir: u8, start: f64, end: f64) -> Vec<u8> {
    let mut b = vec![0_u8; 51 - 8];
    for (i, v) in [cx, cy, r].into_iter().enumerate() {
        b[2 + i * 8..10 + i * 8].copy_from_slice(&v.to_le_bytes());
    }
    b[34 - 8] = dir;
    b[35 - 8..43 - 8].copy_from_slice(&start.to_le_bytes());
    b[43 - 8..51 - 8].copy_from_slice(&end.to_le_bytes());
    b
}

fn circle_body(cx: f64, cy: f64, r: f64) -> Vec<u8> {
    let mut b = vec![0_u8; 34 - 8];
    for (i, v) in [cx, cy, r].into_iter().enumerate() {
        b[2 + i * 8..10 + i * 8].copy_from_slice(&v.to_le_bytes());
    }
    b
}

fn put_u32(body: &mut [u8], obj_offset: usize, value: u32) {
    let at = obj_offset - 8;
    body[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn put_f64(body: &mut [u8], obj_offset: usize, value: f64) {
    let at = obj_offset - 8;
    body[at..at + 8].copy_from_slice(&value.to_le_bytes());
}

fn assert_checks(result: &DecodeResult) {
    let report = cadmpeg_check::validate::validate_neutral(result.ir()).unwrap();
    let errors: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.severity >= Severity::Error)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn keypoint_joins_raw_end_of_clockwise_arc_to_line_start() {
    let values = [0.0, 0.0, 0.01, 0.0, FRAC_PI_2];
    for record in [
        ArcRecord::without_flags(values, 0),
        ArcRecord::short(values, 0),
        ArcRecord::long(values, 0),
    ] {
        assert_keypoint_joins_arc_start(record.body());
    }
}

fn assert_keypoint_joins_arc_start(arc: Vec<u8>) {
    let mut kp = vec![0_u8; 46 - 8];
    put_u32(&mut kp, 8, 200);
    put_u32(&mut kp, 12, 201);
    put_u32(&mut kp, 34, 0x1);
    put_u32(&mut kp, 42, 0x1);
    let doc = build_doc(
        &[200, 201, 300],
        vec![
            (200, "CLSID_JArc2d", arc),
            (201, "CLSID_JLine2d", line_body(0.01, 0.0, 0.02, 0.0)),
            (300, "CLSID_JKeyPoint2d", kp),
        ],
    );
    let result = decode(doc);
    assert_checks(&result);
    assert!(messages(&result, "sketch.relations-unread").is_empty());
    let design = &result.ir().design;
    assert_eq!(design.sketch_constraints.len(), 1);
    let SketchRelation::Coincident {
        a: Operand::Entity(a),
        b: Operand::Entity(b),
    } = &design.sketch_constraints[0].relation
    else {
        panic!("expected coincident");
    };
    let ea = design.sketch_entities.iter().find(|e| &e.id == a).unwrap();
    let eb = design.sketch_entities.iter().find(|e| &e.id == b).unwrap();
    assert_eq!(ea.roles[0].role, DefiningRole::End);
    assert_eq!(eb.roles[0].role, DefiningRole::Start);
    let (PlanarCurve::Point(pa), PlanarCurve::Point(pb)) = (
        ea.definition.solved_curve().unwrap(),
        eb.definition.solved_curve().unwrap(),
    ) else {
        panic!("expected point entities");
    };
    assert!((pa.get().u - 10.0).abs() < 1e-6 && pa.get().v.abs() < 1e-6);
    assert!((pb.get().u - 10.0).abs() < 1e-6 && pb.get().v.abs() < 1e-6);
}

#[test]
fn keypoint_midpoint_mints_midpoint_constraint_once() {
    let mut kp1 = vec![0_u8; 46 - 8];
    put_u32(&mut kp1, 8, 200);
    put_u32(&mut kp1, 12, 201);
    put_u32(&mut kp1, 34, 0x20);
    put_u32(&mut kp1, 42, 0x4);
    let mut kp2 = vec![0_u8; 46 - 8];
    put_u32(&mut kp2, 8, 200);
    put_u32(&mut kp2, 12, 202);
    put_u32(&mut kp2, 34, 0x20);
    put_u32(&mut kp2, 42, 0x1);
    let doc = build_doc(
        &[200, 201, 202, 300, 301],
        vec![
            (200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.02, 0.0)),
            (201, "CLSID_JCircle2d", circle_body(0.01, 0.0, 0.005)),
            (202, "CLSID_JLine2d", line_body(0.01, 0.0, 0.01, 0.01)),
            (300, "CLSID_JKeyPoint2d", kp1),
            (301, "CLSID_JKeyPoint2d", kp2),
        ],
    );
    let result = decode(doc);
    assert_checks(&result);
    let midpoints: Vec<_> = result
        .ir()
        .design
        .sketch_constraints
        .iter()
        .filter(|c| matches!(c.relation, SketchRelation::Midpoint { .. }))
        .collect();
    assert_eq!(midpoints.len(), 1);
    assert_eq!(result.ir().design.sketch_constraints.len(), 3);
}

#[test]
fn point_on_align_and_intersect_emit_constraints() {
    let mut po = vec![0_u8; 34 - 8];
    put_u32(&mut po, 8, 200);
    put_u32(&mut po, 12, 201);
    put_u32(&mut po, 30, 0x2);

    let mut ah = vec![0_u8; 74 - 8];
    put_u32(&mut ah, 12, 200);
    put_u32(&mut ah, 16, 201);
    put_u32(&mut ah, 46, 0x1);
    put_u32(&mut ah, 54, 0x4);
    put_f64(&mut ah, 58, 1.0);
    put_f64(&mut ah, 66, 0.0);

    let mut av = vec![0_u8; 74 - 8];
    put_u32(&mut av, 12, 200);
    put_u32(&mut av, 16, 202);
    put_u32(&mut av, 46, 0x2);
    put_u32(&mut av, 54, 0x1);
    put_f64(&mut av, 58, 1.0);
    put_f64(&mut av, 66, 0.0);

    let mut inter = vec![0_u8; 38 - 8];
    put_u32(&mut inter, 8, 202);
    put_u32(&mut inter, 12, 200);
    put_u32(&mut inter, 16, 201);
    put_u32(&mut inter, 34, 0x1);

    let doc = build_doc(
        &[200, 201, 202, 300, 301, 302, 303],
        vec![
            (200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.01, 0.0)),
            (201, "CLSID_JCircle2d", circle_body(0.02, 0.0, 0.01)),
            (202, "CLSID_JLine2d", line_body(0.01, 0.0, 0.01, 0.02)),
            (300, "CLSID_JPointOn2d", po),
            (301, "CLSID_JAlignHz2d", ah),
            (302, "CLSID_JAlignVt2d", av),
            (303, "CLSID_JIntersect2d", inter),
        ],
    );
    let result = decode(doc);
    assert_checks(&result);
    assert!(messages(&result, "sketch.relations-unread").is_empty());
    let rels = &result.ir().design.sketch_constraints;
    assert_eq!(rels.len(), 5);
    assert!(rels
        .iter()
        .any(|c| matches!(c.relation, SketchRelation::Horizontal { b: Some(_), .. })));
    assert!(rels
        .iter()
        .any(|c| matches!(c.relation, SketchRelation::Vertical { b: Some(_), .. })));
    assert_eq!(
        rels.iter()
            .filter(|c| matches!(c.relation, SketchRelation::Coincident { .. }))
            .count(),
        3
    );
}

#[test]
fn orientation_and_pair_constraints_emit_expected_relations() {
    let orient = |id: u32, dx: f64, dy: f64| {
        let mut b = vec![0_u8; 38 - 8];
        put_u32(&mut b, 8, id);
        put_f64(&mut b, 22, dx);
        put_f64(&mut b, 30, dy);
        b
    };
    let pair = |a: u32, c: u32| {
        let mut b = vec![0_u8; 22 - 8];
        put_u32(&mut b, 8, a);
        put_u32(&mut b, 12, c);
        b
    };
    let mut fix = vec![0_u8; 30 - 8];
    put_u32(&mut fix, 8, 200);
    fix[12 - 8..30 - 8].copy_from_slice(&[
        0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00,
        0x40, 0x00, 0x00,
    ]);
    let rotated = orient(
        200,
        std::f64::consts::FRAC_1_SQRT_2,
        std::f64::consts::FRAC_1_SQRT_2,
    );
    let doc = build_doc(
        &[
            200, 201, 202, 203, 204, 300, 301, 302, 303, 304, 305, 306, 307, 308,
        ],
        vec![
            (200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.01, 0.0)),
            (201, "CLSID_JLine2d", line_body(0.01, 0.0, 0.01, 0.01)),
            (202, "CLSID_JLine2d", line_body(0.0, 0.02, 0.01, 0.02)),
            (203, "CLSID_JCircle2d", circle_body(0.015, 0.01, 0.005)),
            (204, "CLSID_JCircle2d", circle_body(0.015, 0.01, 0.008)),
            (300, "CLSID_JHoriz2d", orient(200, 1.0, 0.0)),
            (301, "CLSID_JVert2d", orient(201, 1.0, 0.0)),
            (302, "CLSID_JPerpendicular2d", pair(200, 201)),
            (303, "CLSID_JTangent2d", pair(201, 203)),
            (304, "CLSID_JEqual2d", pair(200, 202)),
            (305, "CLSID_JConcentric2d", pair(203, 204)),
            (306, "CLSID_JParallel2d", pair(200, 202)),
            (307, "CLSID_JFix2d", fix),
            (308, "CLSID_JHoriz2d", rotated),
        ],
    );
    let result = decode(doc);
    assert_checks(&result);
    assert_eq!(result.ir().design.sketch_constraints.len(), 8);
    assert_eq!(
        messages(&result, "sketch.relations-unread"),
        vec![
            "1 profile member(s) of class CLSID_JHoriz2d are not read: rotated reference direction"
        ]
    );
}

#[test]
fn fillet_and_offset_constraints_emit_tangent_and_signed_offset() {
    let mut fillet = vec![0_u8; 62 - 8];
    put_u32(&mut fillet, 8, 200);
    put_u32(&mut fillet, 12, 201);
    put_u32(&mut fillet, 16, 202);
    let mut offset = vec![0_u8; 42 + 12 * 2 - 8];
    put_u32(&mut offset, 8, 2);
    put_u32(&mut offset, 40, 203);
    put_u32(&mut offset, 44, 204);
    put_u32(&mut offset, 52, 205);
    put_u32(&mut offset, 56, 206);
    let mut bad_offset = vec![0_u8; 42 + 12 * 2 - 8];
    put_u32(&mut bad_offset, 8, 2);
    put_u32(&mut bad_offset, 40, 203);
    put_u32(&mut bad_offset, 44, 204);
    put_u32(&mut bad_offset, 52, 206);
    put_u32(&mut bad_offset, 56, 205);

    let doc = build_doc(
        &[200, 201, 202, 203, 204, 205, 206, 300, 301, 302],
        vec![
            (200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.01, 0.0)),
            (
                201,
                "CLSID_JArc2d",
                arc_body(0.01, 0.005, 0.005, 0, 0.0, -FRAC_PI_2),
            ),
            (202, "CLSID_JLine2d", line_body(0.015, 0.005, 0.015, 0.02)),
            (203, "CLSID_JLine2d", line_body(0.0, 0.0, 0.01, 0.0)),
            (204, "CLSID_JLine2d", line_body(0.0, 0.005, 0.01, 0.005)),
            (205, "CLSID_JLine2d", line_body(0.01, 0.0, 0.01, 0.01)),
            (206, "CLSID_JLine2d", line_body(0.005, 0.0, 0.005, 0.01)),
            (300, "CLSID_JFilletCns2d", fillet),
            (301, "CLSID_JOffsetCns2d", offset),
            (302, "CLSID_JOffsetCns2d", bad_offset),
        ],
    );
    let result = decode(doc);
    assert_checks(&result);
    assert!(messages(&result, "sketch.relations-unread").is_empty());
    let rels = &result.ir().design.sketch_constraints;
    let tangents: Vec<_> = rels
        .iter()
        .filter(|c| matches!(c.relation, SketchRelation::Tangent { .. }))
        .collect();
    assert_eq!(tangents.len(), 2);
    for t in tangents {
        assert!(matches!(
            t.relation,
            SketchRelation::Tangent {
                contact: Some(cadmpeg_ir::design::ops::sketch::Contact::Ends(_)),
                ..
            }
        ));
    }
    let offsets: Vec<_> = rels
        .iter()
        .filter_map(|c| match &c.relation {
            SketchRelation::Offset(off) => Some(off),
            _ => None,
        })
        .collect();
    assert_eq!(offsets.len(), 3);
    let mut split: Vec<(usize, f64)> = offsets
        .iter()
        .map(|off| {
            let cadmpeg_ir::design::dimension::Dimension::Literal(dist) = off.distance else {
                panic!("expected literal offset distance");
            };
            (off.pairs.len(), dist.get())
        })
        .collect();
    split.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    assert_eq!(split.len(), 3);
    assert_eq!(split[0].0, 1);
    assert!((split[0].1 + 5.0).abs() < 1e-6);
    assert_eq!(split[1].0, 1);
    assert!((split[1].1 - 5.0).abs() < 1e-6);
    assert_eq!(split[2].0, 2);
    assert!((split[2].1 - 5.0).abs() < 1e-6);
}

#[test]
fn both_class_names_of_a_fillet_state_two_tangencies_at_shared_ends() {
    let mut fillet = vec![0_u8; 62 - 8];
    put_u32(&mut fillet, 8, 200);
    put_u32(&mut fillet, 12, 201);
    put_u32(&mut fillet, 16, 202);
    // The arc about (10, 5) mm with radius 5 mm runs from (10, 0) to (15, 5) mm.
    let curves = |u: f64| {
        vec![
            (200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.01, 0.0)),
            (
                201,
                "CLSID_JArc2d",
                arc_body(0.01, 0.005, 0.005, 0, 0.0, -FRAC_PI_2),
            ),
            (202, "CLSID_JLine2d", line_body(0.015, 0.005, u, 0.02)),
        ]
    };
    for class in ["CLSID_JFilletCns2d", "FilletCns"] {
        let (relations, disagrees) = relations_of(curves(0.015), class, fillet.clone());
        assert_eq!(relations.len(), 2, "{class}");
        assert!(disagrees.is_empty(), "{class}");
        for relation in relations {
            assert!(matches!(
                relation,
                SketchRelation::Tangent {
                    contact: Some(cadmpeg_ir::design::ops::sketch::Contact::Ends(_)),
                    ..
                }
            ));
        }
        let (relations, disagrees) = relations_of(curves(0.02), class, fillet.clone());
        assert_eq!(relations, [], "{class}");
        assert_eq!(disagrees.len(), 1, "{class}");
    }
}

/// The relations of one member `(class, body)` over the lines `lines`, in
/// millimetres, and the reasons the report gives for a disagreement.
fn relations_of(
    curves: Vec<(u32, &'static str, Vec<u8>)>,
    class: &'static str,
    body: Vec<u8>,
) -> (Vec<SketchRelation<Planar>>, Vec<String>) {
    let mut members = curves.iter().map(|(id, _, _)| *id).collect::<Vec<_>>();
    members.push(300);
    let mut extra = curves;
    extra.push((300, class, body));
    let result = decode(build_doc(&members, extra));
    assert_checks(&result);
    let relations = result
        .ir()
        .design
        .sketch_constraints
        .iter()
        .map(|constraint| constraint.relation.clone())
        .collect();
    (relations, messages(&result, "sketch.relation-disagrees"))
}

/// Two lines of 1000 mm that are 5 mm apart at one end and 5.009 mm at the
/// other.
fn skewed_lines() -> Vec<(u32, &'static str, Vec<u8>)> {
    vec![
        (200, "CLSID_JLine2d", line_body(0.0, 0.0, 1.0, 0.0)),
        (201, "CLSID_JLine2d", line_body(0.0, 0.005, 1.0, 0.005_009)),
    ]
}

fn pair_body(a: u32, b: u32) -> Vec<u8> {
    let mut body = vec![0_u8; 22 - 8];
    put_u32(&mut body, 8, a);
    put_u32(&mut body, 12, b);
    body
}

fn offset_body(source: u32, result: u32) -> Vec<u8> {
    let mut body = vec![0_u8; 42 + 12 - 8];
    put_u32(&mut body, 8, 1);
    put_u32(&mut body, 40, source);
    put_u32(&mut body, 44, result);
    body
}

#[test]
fn a_distance_of_two_lines_holds_at_both_ends_of_each() {
    let distance = dim_body(1, 144, &[(200, 0), (201, 0)], 0.005, 466);
    let (relations, _) = relations_of(skewed_lines(), "CLSID_JDim", distance);
    assert_eq!(relations, []);
}

#[test]
fn an_offset_of_two_lines_holds_at_both_ends() {
    let (relations, disagrees) =
        relations_of(skewed_lines(), "CLSID_JOffsetCns2d", offset_body(200, 201));
    assert_eq!(relations, []);
    assert_eq!(disagrees.len(), 1);
}

/// The tilt of the short line is 0.09 µm at its own ends and 9 µm at the ends
/// of the long one.
#[test]
fn an_offset_of_a_short_and_a_long_line_holds_at_the_ends_of_both() {
    let lines = vec![
        (200, "CLSID_JLine2d", line_body(0.0, 0.0, 1.0, 0.0)),
        (
            201,
            "CLSID_JLine2d",
            line_body(0.0, 0.005, 0.010, 0.005_000_09),
        ),
    ];
    for (source, result) in [(200, 201), (201, 200)] {
        let (relations, disagrees) = relations_of(
            lines.clone(),
            "CLSID_JOffsetCns2d",
            offset_body(source, result),
        );
        assert_eq!(relations, []);
        assert_eq!(disagrees.len(), 1);
    }
}

#[test]
fn an_offset_of_two_arcs_needs_a_common_angle() {
    use std::f64::consts::PI;
    let arcs = |start: f64, end: f64| {
        vec![
            (
                200,
                "CLSID_JArc2d",
                arc_body(0.0, 0.0, 0.010, 1, 0.0, FRAC_PI_2),
            ),
            (
                201,
                "CLSID_JArc2d",
                arc_body(0.0, 0.0, 0.005, 1, start, end),
            ),
        ]
    };
    let opposite = arcs(PI, 1.5 * PI);
    let (relations, disagrees) =
        relations_of(opposite, "CLSID_JOffsetCns2d", offset_body(200, 201));
    assert_eq!(relations, []);
    assert_eq!(disagrees.len(), 1);
    // A trimmed offset arc keeps a part of the angle of its source.
    let trimmed = arcs(0.1, FRAC_PI_2);
    let (relations, _) = relations_of(trimmed, "CLSID_JOffsetCns2d", offset_body(200, 201));
    assert_eq!(relations.len(), 1);
}

/// §5.5: a member whose geometry disagrees with the saved sketch is reported.
#[test]
fn an_orientation_or_pair_relation_that_the_saved_curves_miss_disagrees() {
    let lines = || {
        vec![
            (200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.010, 0.005)),
            (201, "CLSID_JLine2d", line_body(0.0, 0.002, 0.020, 0.002)),
            (202, "CLSID_JCircle2d", circle_body(0.030, 0.030, 0.005)),
            (203, "CLSID_JCircle2d", circle_body(0.031, 0.030, 0.004)),
        ]
    };
    let orientation = || {
        let mut body = vec![0_u8; 38 - 8];
        put_u32(&mut body, 8, 200);
        put_f64(&mut body, 22, 1.0);
        body
    };
    for (class, body) in [
        ("CLSID_JHoriz2d", orientation()),
        ("CLSID_JVert2d", orientation()),
        ("CLSID_JPerpendicular2d", pair_body(200, 201)),
        ("CLSID_JParallel2d", pair_body(200, 201)),
        ("CLSID_JColinear2d", pair_body(200, 201)),
        ("CLSID_JEqual2d", pair_body(200, 201)),
        ("CLSID_JEqual2d", pair_body(202, 203)),
        ("CLSID_JConcentric2d", pair_body(202, 203)),
        ("CLSID_JTangent2d", pair_body(201, 202)),
    ] {
        let (relations, disagrees) = relations_of(lines(), class, body);
        assert_eq!(relations, [], "{class}");
        assert_eq!(disagrees.len(), 1, "{class}");
    }
}

/// A selected point that is not where a coincidence, an alignment or an
/// intersection puts it.
#[test]
fn a_point_relation_that_the_saved_points_miss_disagrees() {
    let lines = || {
        vec![
            (200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.010, 0.005)),
            (201, "CLSID_JLine2d", line_body(0.020, 0.030, 0.020, 0.040)),
        ]
    };
    let mut keypoint = vec![0_u8; 46 - 8];
    put_u32(&mut keypoint, 8, 200);
    put_u32(&mut keypoint, 12, 201);
    put_u32(&mut keypoint, 34, 0x1);
    put_u32(&mut keypoint, 42, 0x1);
    let mut align = vec![0_u8; 74 - 8];
    put_u32(&mut align, 12, 200);
    put_u32(&mut align, 16, 201);
    put_u32(&mut align, 46, 0x1);
    put_u32(&mut align, 54, 0x1);
    put_f64(&mut align, 58, 1.0);
    let mut on = vec![0_u8; 34 - 8];
    put_u32(&mut on, 8, 200);
    put_u32(&mut on, 12, 201);
    put_u32(&mut on, 30, 0x1);
    for (class, body) in [
        ("CLSID_JKeyPoint2d", keypoint),
        ("CLSID_JAlignHz2d", align.clone()),
        ("CLSID_JAlignVt2d", align),
        ("CLSID_JPointOn2d", on),
    ] {
        let (relations, disagrees) = relations_of(lines(), class, body);
        assert_eq!(relations, [], "{class}");
        assert_eq!(disagrees.len(), 1, "{class}");
    }
}

/// §5.5: without a trailing value the circle tells whether the header value is
/// the radius, whatever byte 15 holds. Bit `0x01` of that byte tells whether the
/// dimension drives the circle.
#[test]
fn a_diameter_header_can_hold_the_radius_or_the_diameter_of_the_circle() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::sketch::RadialMeasure;
    for (kind, form, header) in [
        (4, 0x01, 0.005),
        (4, 0x11, 0.005),
        (4, 0x10, 0.010),
        (5, 0x01, 0.005),
        (5, 0x00, 0.010),
        (4, 0x00, 0.005),
        (5, 0x01, 0.010),
    ] {
        let mut body = dim_body(kind, 140, &[(200, 0)], header, 439);
        body[15 - 8] = form;
        let result = decode(build_doc(
            &[200, 300],
            vec![
                (200, "CLSID_JCircle2d", circle_body(0.0, 0.0, 0.005)),
                (300, "CLSID_JDim", body),
            ],
        ));
        assert_checks(&result);
        let [constraint] = result.ir().design.sketch_constraints.as_slice() else {
            panic!("expected one relation for kind {kind} and byte {form:#x}");
        };
        let SketchRelation::Radial {
            measure: RadialMeasure::Diameter,
            value,
            ..
        } = &constraint.relation
        else {
            panic!("expected a diameter, found {:?}", constraint.relation);
        };
        // A driven dimension states its value through its parameter.
        let driving = form & 0x01 != 0;
        assert_eq!(matches!(value, Dimension::Literal(_)), driving);
        let stated = result.ir().dimension_value(value).unwrap().unwrap();
        assert!((stated.get() - 10.0).abs() < 1e-6);
    }
}

#[test]
fn a_trailing_diameter_that_is_not_positive_is_unread() {
    for tail in [0.0, -0.010] {
        let mut body = dim_body(4, 140, &[(200, 0)], 0.005, 439);
        let mark = body.len() - 4;
        put_f64(&mut body, mark, tail);
        body[mark..].copy_from_slice(&[0x01, 0x00, 0x01, 0x00]);
        let result = decode(build_doc(
            &[200, 300],
            vec![
                (200, "CLSID_JCircle2d", circle_body(0.0, 0.0, 0.005)),
                (300, "CLSID_JDim", body),
            ],
        ));
        assert_eq!(result.ir().design.sketch_constraints.len(), 0);
        assert_eq!(messages(&result, "sketch.relations-unread").len(), 1);
        assert!(messages(&result, "sketch.relation-disagrees").is_empty());
    }
}

fn dim_body(
    kind: u8,
    base: usize,
    operands: &[(u32, u32)],
    value: f64,
    total_len: usize,
) -> Vec<u8> {
    let mut b = vec![0_u8; total_len - 8];
    b[0] = kind;
    b[15 - 8] = 1;
    put_u32(&mut b, base, u32::try_from(operands.len()).unwrap());
    for (i, &(entity, selector)) in operands.iter().enumerate() {
        let entry = base + 4 + i * 38;
        put_u32(&mut b, entry, entity);
        put_u32(&mut b, entry + 26, selector);
    }
    let val_off = base + 20 + 38 * operands.len();
    put_f64(&mut b, val_off, value);
    b
}

#[test]
fn dimension_constraints_emit_linear_radial_diameter_and_angle() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::sketch::{DistanceAxis, RadialMeasure};

    let line_len = dim_body(1, 144, &[(200, 1), (200, 2)], 0.01, 466);
    let par_dist = dim_body(1, 144, &[(200, 0), (202, 0)], 0.02, 466);
    let kp_dx = dim_body(1, 144, &[(201, 2), (200, 1)], 0.01, 466);
    let radius = dim_body(2, 140, &[(203, 0)], 0.005, 455);
    let diam4 = dim_body(4, 140, &[(203, 0)], 0.005, 439);
    let diam5 = dim_body(5, 144, &[(203, 0)], 0.005, 443);
    let angle = dim_body(3, 144, &[(200, 0), (204, 0)], FRAC_PI_2, 466);
    let mismatch = dim_body(2, 140, &[(203, 0)], 0.099, 455);

    let doc = build_doc(
        &[
            200, 201, 202, 203, 204, 300, 301, 302, 303, 304, 305, 306, 307,
        ],
        vec![
            (200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.01, 0.0)),
            (201, "CLSID_JLine2d", line_body(0.01, 0.0, 0.01, 0.02)),
            (202, "CLSID_JLine2d", line_body(0.0, 0.02, 0.01, 0.02)),
            (203, "CLSID_JCircle2d", circle_body(0.01, 0.01, 0.005)),
            (204, "CLSID_JLine2d", line_body(0.0, 0.0, 0.0, 0.01)),
            (300, "CLSID_JDim", line_len),
            (301, "CLSID_JDim", par_dist),
            (302, "CLSID_JDim", kp_dx),
            (303, "CLSID_JDim", radius),
            (304, "CLSID_JDim", diam4),
            (305, "CLSID_JDim", diam5),
            (306, "CLSID_JDim", angle),
            (307, "CLSID_JDim", mismatch),
        ],
    );
    let result = decode(doc);
    assert_checks(&result);
    assert!(messages(&result, "sketch.relations-unread").is_empty());
    assert_eq!(
        messages(&result, "sketch.relation-disagrees"),
        vec![
            "1 profile member(s) of class CLSID_JDim disagree with the saved sketch geometry: \
             stored radius disagrees with circle radius"
        ]
    );
    let rels = &result.ir().design.sketch_constraints;
    assert_eq!(rels.len(), 7);
    assert_eq!(
        rels.iter()
            .filter(|c| matches!(
                c.relation,
                SketchRelation::Distance {
                    along: Some(DistanceAxis::Aligned),
                    value: Dimension::Literal(_),
                    ..
                }
            ))
            .count(),
        2
    );
    assert_eq!(
        rels.iter()
            .filter(|c| matches!(
                c.relation,
                SketchRelation::Distance {
                    along: Some(DistanceAxis::Horizontal),
                    value: Dimension::Literal(_),
                    ..
                }
            ))
            .count(),
        1
    );
    assert_eq!(
        rels.iter()
            .filter(|c| matches!(
                c.relation,
                SketchRelation::Radial {
                    measure: RadialMeasure::Radius,
                    ..
                }
            ))
            .count(),
        1
    );
    assert_eq!(
        rels.iter()
            .filter(|c| matches!(
                c.relation,
                SketchRelation::Radial {
                    measure: RadialMeasure::Diameter,
                    ..
                }
            ))
            .count(),
        2
    );
    for c in rels {
        if let SketchRelation::Radial {
            measure: RadialMeasure::Diameter,
            value: Dimension::Literal(v),
            ..
        } = &c.relation
        {
            assert!((v.get() - 10.0).abs() < 1e-6);
        }
    }
    assert!(rels.iter().any(|c| matches!(
        c.relation,
        SketchRelation::Angle {
            sector: None,
            value: Dimension::Literal(a),
            ..
        } if (a.get() - FRAC_PI_2).abs() < 1e-6
    )));
}

#[test]
fn symmetric_constraint_rejects_complementary_arcs_and_mismatched_ellipses() {
    let sym = |axis: u32, a: u32, b: u32, selector: u32| {
        let mut rec = vec![0_u8; 26 - 8];
        put_u32(&mut rec, 8, axis);
        put_u32(&mut rec, 12, a);
        put_u32(&mut rec, 16, b);
        put_u32(&mut rec, 22, selector);
        rec
    };
    let ell_arc = |cx: f64, cy: f64, ax: f64, ay: f64, ratio: f64, dir: u8, s: f64, e: f64| {
        let mut body = vec![0_u8; 71 - 8];
        for (i, val) in [cx, cy, ax, ay, ratio].into_iter().enumerate() {
            put_f64(&mut body, 10 + i * 8, val);
        }
        body[50 - 8] = dir;
        put_f64(&mut body, 51, s);
        put_f64(&mut body, 59, e);
        body
    };
    let doc = build_doc(
        &[200, 201, 202, 203, 204, 205, 300, 301, 302],
        vec![
            (200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.0, 0.02)),
            (
                201,
                "CLSID_JArc2d",
                arc_body(0.01, 0.0, 0.005, 1, 0.0, FRAC_PI_2),
            ),
            (
                202,
                "CLSID_JArc2d",
                arc_body(-0.01, 0.0, 0.005, 1, FRAC_PI_2, std::f64::consts::TAU),
            ),
            (
                203,
                "CLSID_JEllipArc2d",
                ell_arc(0.01, 0.0, 0.004, 0.0, 0.5, 1, 0.0, FRAC_PI_2),
            ),
            (
                204,
                "CLSID_JEllipArc2d",
                ell_arc(
                    -0.01,
                    0.0,
                    0.005,
                    0.0,
                    0.5,
                    0,
                    std::f64::consts::PI,
                    FRAC_PI_2,
                ),
            ),
            (
                205,
                "CLSID_JEllipArc2d",
                ell_arc(
                    -0.01,
                    0.0,
                    0.004,
                    0.0,
                    0.5,
                    0,
                    std::f64::consts::PI,
                    FRAC_PI_2,
                ),
            ),
            (300, "CLSID_JSymmetric2d", sym(200, 201, 202, 0x4)),
            (301, "CLSID_JSymmetric2d", sym(200, 203, 204, 0x4)),
            (302, "CLSID_JSymmetric2d", sym(200, 203, 205, 0x4)),
        ],
    );
    let result = decode(doc);
    assert_checks(&result);
    let syms = result
        .ir()
        .design
        .sketch_constraints
        .iter()
        .filter(|c| matches!(c.relation, SketchRelation::Symmetric { .. }))
        .count();
    assert_eq!(syms, 1);
    assert_eq!(
        messages(&result, "sketch.relation-disagrees"),
        vec![
            "2 profile member(s) of class CLSID_JSymmetric2d disagree with the saved sketch \
             geometry: operands are not symmetric about axis"
        ]
    );
}

#[test]
fn older_named_constraint_classes_decode_at_current_and_shorter_lengths() {
    let mut horiz = vec![0_u8; 38 - 8];
    put_u32(&mut horiz, 8, 200);
    put_f64(&mut horiz, 22, 1.0);
    put_f64(&mut horiz, 30, 0.0);
    let mut short_vert = vec![0_u8; 18 - 8];
    put_u32(&mut short_vert, 8, 201);
    let mut eq = vec![0_u8; 22 - 8];
    put_u32(&mut eq, 8, 200);
    put_u32(&mut eq, 12, 202);
    let mut kp = vec![0_u8; 46 - 8];
    put_u32(&mut kp, 8, 200);
    put_u32(&mut kp, 12, 201);
    put_u32(&mut kp, 34, 0x2);
    put_u32(&mut kp, 42, 0x1);

    let doc = build_doc(
        &[200, 201, 202, 300, 301, 302, 303],
        vec![
            (200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.01, 0.0)),
            (201, "CLSID_JLine2d", line_body(0.01, 0.0, 0.01, 0.01)),
            (202, "CLSID_JLine2d", line_body(0.0, 0.02, 0.01, 0.02)),
            (300, "Horizontal Constraint", horiz),
            (301, "Vertical Constraint", short_vert),
            (302, "Equal Constraint", eq),
            (303, "KeyPoint Constraint", kp),
        ],
    );
    let result = decode(doc);
    assert_checks(&result);
    assert_eq!(result.ir().design.sketch_constraints.len(), 4);
    assert!(!messages(&result, "feature.legacy-operands-assumed").is_empty());
    assert!(messages(&result, "sketch.relations-unread").is_empty());
}

#[test]
fn ref_plane_proxy_projects_collinear_point_on_tangent_and_linear_dim() {
    use cadmpeg_ir::design::selection::PrincipalEntity;

    let mut xz_plane = [0_u8; 100];
    // origin (0,0,0), normal (0,-1,0) => intersects XY sketch plane on XAxis (v = 0).
    xz_plane[37 + 8..37 + 16].copy_from_slice(&(-1.0_f64).to_le_bytes());

    let mut proxy = [0_u8; 673];
    proxy[8..12].copy_from_slice(&0x8000_0025_u32.to_le_bytes());
    proxy[20..25].copy_from_slice(&[0xC8, 0x04, 0x93, 0x48, 0x00]);
    for from_end in [176usize, 148usize] {
        let slot = 673 - from_end;
        proxy[slot..slot + 4].copy_from_slice(&0x10_u32.to_le_bytes());
        proxy[slot + 4..slot + 8].copy_from_slice(&0x8000_0000_u32.to_le_bytes());
        proxy[slot + 8..slot + 12].copy_from_slice(&400_u32.to_le_bytes());
    }

    // Collinear line 200 on v=0 with proxy 401.
    let mut col = vec![0_u8; 22 - 8];
    put_u32(&mut col, 8, 200);
    put_u32(&mut col, 12, 401);

    // Point-on: midpoint of line 201 (from (0,-10) to (0,10)) lies on v=0.
    let mut po = vec![0_u8; 34 - 8];
    put_u32(&mut po, 8, 201);
    put_u32(&mut po, 12, 401);
    put_u32(&mut po, 30, 0x20);

    // Tangent: circle 202 centered at (0, 5 mm) with radius 5 mm tangent to v=0.
    let mut tan = vec![0_u8; 22 - 8];
    put_u32(&mut tan, 8, 202);
    put_u32(&mut tan, 12, 401);

    // Linear dim: parallel line 203 at v=12 mm with stored distance 0.012 m.
    let mut dim = vec![0_u8; 260 - 8];
    dim[8 - 8] = 1; // KIND_LINEAR
    put_u32(&mut dim, 144, 2);
    put_u32(&mut dim, 148, 203);
    put_u32(&mut dim, 148 + 26, 0x1);
    put_u32(&mut dim, 148 + 38, 401);
    put_u32(&mut dim, 148 + 38 + 26, 0);
    put_f64(&mut dim, 144 + 20 + 76, 0.012);

    // Refusal case: line 203 is NOT collinear with v=0, so this collinear must stay unread.
    let mut bad_col = vec![0_u8; 22 - 8];
    put_u32(&mut bad_col, 8, 203);
    put_u32(&mut bad_col, 12, 401);

    let doc = build_doc(
        &[200, 201, 202, 203, 300, 301, 302, 303, 304],
        vec![
            (200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.02, 0.0)),
            (201, "CLSID_JLine2d", line_body(0.0, -0.01, 0.0, 0.01)),
            (202, "CLSID_JCircle2d", circle_body(0.0, 0.005, 0.005)),
            (203, "CLSID_JLine2d", line_body(0.0, 0.012, 0.02, 0.012)),
            (300, "CLSID_JColinear2d", col),
            (301, "CLSID_JPointOn2d", po),
            (302, "CLSID_JTangent2d", tan),
            (303, "CLSID_JDim", dim),
            (304, "CLSID_JColinear2d", bad_col),
            (400, "ReferencePlaneObject", xz_plane[8..].to_vec()),
            (401, "CLSID_JMTopologyProxy", proxy[8..].to_vec()),
        ],
    );
    let result = decode(doc);
    assert_checks(&result);
    let rels = &result.ir().design.sketch_constraints;
    assert!(rels.iter().any(|c| matches!(
        c.relation,
        SketchRelation::Collinear {
            b: Operand::Frame(PrincipalEntity::XAxis),
            ..
        }
    )));
    assert!(rels.iter().any(|c| matches!(
        c.relation,
        SketchRelation::Coincident {
            b: Operand::Frame(PrincipalEntity::XAxis),
            ..
        }
    )));
    assert!(rels.iter().any(|c| matches!(
        c.relation,
        SketchRelation::Tangent {
            b: Operand::Frame(PrincipalEntity::XAxis),
            ..
        }
    )));
    assert!(rels.iter().any(|c| matches!(
        c.relation,
        SketchRelation::Distance {
            b: Operand::Frame(PrincipalEntity::XAxis),
            ..
        }
    )));
    assert_eq!(
        messages(&result, "sketch.relations-unread"),
        vec!["1 profile member(s) of class CLSID_JColinear2d are not read: proxy operand"]
    );
}

mod extreme_points;
mod hole_on_line;
mod point_fix;
mod projected;
mod projected_dimensions;
mod projected_links;
mod projected_splines;
mod radial_difference;
mod shorter_projected;
mod shorter_records;
mod sketch_dimensions;

#[test]
fn a_shared_sketch_picks_only_a_plane_listed_before_its_first_user() {
    let mut plane = [0_u8; 100];
    plane[37 + 8..37 + 16].copy_from_slice(&(-1.0_f64).to_le_bytes());
    plane[13 + 8..13 + 16].copy_from_slice(&0.012_f64.to_le_bytes());
    let mut proxy = [0_u8; 673];
    proxy[8..12].copy_from_slice(&0x8000_0025_u32.to_le_bytes());
    proxy[20..25].copy_from_slice(&[0xC8, 0x04, 0x93, 0x48, 0x00]);
    for slot in [673 - 176, 673 - 148] {
        proxy[slot..slot + 4].copy_from_slice(&0x10_u32.to_le_bytes());
        proxy[slot + 4..slot + 8].copy_from_slice(&0x8000_0000_u32.to_le_bytes());
        proxy[slot + 8..slot + 12].copy_from_slice(&20_u32.to_le_bytes());
    }
    let mut collinear = vec![0_u8; 22 - 8];
    put_u32(&mut collinear, 8, 200);
    put_u32(&mut collinear, 12, 401);
    for (listed, picked) in [([20, 10, 11], 1), ([10, 20, 11], 0)] {
        let result = decode(build_listed(
            &listed,
            &[200, 300],
            vec![
                (11, "CLSID_JMPart", extrusion_part()),
                (20, "ReferencePlaneObject", plane[8..].to_vec()),
                (200, "CLSID_JLine2d", line_body(0.0, 0.012, 0.02, 0.012)),
                (300, "CLSID_JColinear2d", collinear.clone()),
                (401, "CLSID_JMTopologyProxy", proxy[8..].to_vec()),
            ],
        ));
        let relations = &result.ir().design.sketch_constraints;
        let models = relations.iter().filter(|constraint| {
            matches!(
                constraint.relation,
                SketchRelation::Collinear {
                    b: Operand::Model(_),
                    ..
                }
            )
        });
        assert_eq!(models.count(), picked, "{listed:?}");
        assert_eq!(
            messages(&result, "sketch.relations-unread").len(),
            1 - picked
        );
    }
}

#[test]
fn projected_edge_proxy_projects_keypoint_and_linear_dim_with_witness() {
    let line_marker: [u8; 19] = [
        0x02, 0xC0, 0x13, 0x4E, 0x2D, 0xD1, 0xD3, 0xCD, 0x11, 0x8A, 0xEA, 0x08, 0x00, 0x36, 0x01,
        0xB4, 0x4A, 0x00, 0x00,
    ];
    let circle_marker: [u8; 19] = [
        0x02, 0x80, 0xD2, 0x2A, 0x90, 0xE1, 0xD3, 0xCD, 0x11, 0x8A, 0xEA, 0x08, 0x00, 0x36, 0x01,
        0xB4, 0x4A, 0x00, 0x00,
    ];
    let make_edge_proxy = |marker: &[u8], vals: &[f64]| {
        let mut raw = vec![0_u8; 220];
        raw[8..12].copy_from_slice(&0x0020_0025_u32.to_le_bytes());
        raw[16..21].copy_from_slice(&[0xC8, 0x02, 0x93, 0x42, 0x02]);
        raw[100..100 + marker.len()].copy_from_slice(marker);
        let mut at = 100 + marker.len();
        for &v in vals {
            raw[at..at + 8].copy_from_slice(&v.to_le_bytes());
            at += 8;
        }
        raw[8..].to_vec()
    };

    // Keypoint: line 200 end at (10 mm, 0) == midpoint of proxy line 400 ((10,-20)->(10,20)).
    let mut kp_line = vec![0_u8; 46 - 8];
    put_u32(&mut kp_line, 8, 200);
    put_u32(&mut kp_line, 12, 400);
    put_u32(&mut kp_line, 34, 0x2);
    put_u32(&mut kp_line, 42, 0x20);

    // Keypoint: circle 201 center at (30 mm, 5 mm) == center of proxy circle 401.
    let mut kp_circle = vec![0_u8; 46 - 8];
    put_u32(&mut kp_circle, 8, 201);
    put_u32(&mut kp_circle, 12, 401);
    put_u32(&mut kp_circle, 34, 0x4);
    put_u32(&mut kp_circle, 42, 0x4);

    // Linear dim: circle 201 center at u=30 mm to proxy line 400 at u=10 mm => 20 mm.
    let mut dim = vec![0_u8; 260 - 8];
    dim[0] = 1;
    put_u32(&mut dim, 144, 2);
    put_u32(&mut dim, 148, 201);
    put_u32(&mut dim, 148 + 26, 0x4);
    put_u32(&mut dim, 148 + 38, 400);
    put_u32(&mut dim, 148 + 38 + 26, 0);
    put_f64(&mut dim, 144 + 20 + 76, 0.02);

    // A distance of 25 mm instead of 20 mm disagrees with the projected line.
    let mut bad_dim = dim.clone();
    put_f64(&mut bad_dim, 144 + 20 + 76, 0.025);

    let doc = build_doc(
        &[200, 201, 300, 301, 302, 303],
        vec![
            (200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.01, 0.0)),
            (201, "CLSID_JCircle2d", circle_body(0.03, 0.005, 0.004)),
            (300, "CLSID_JKeyPoint2d", kp_line),
            (301, "CLSID_JKeyPoint2d", kp_circle),
            (302, "CLSID_JDim", dim),
            (303, "CLSID_JDim", bad_dim),
            (
                400,
                "CLSID_JMTopologyProxy",
                make_edge_proxy(&line_marker, &[0.01, -0.02, 0.01, 0.02]),
            ),
            (
                401,
                "CLSID_JMTopologyProxy",
                make_edge_proxy(&circle_marker, &[0.03, 0.005, 0.004]),
            ),
        ],
    );
    let result = decode(doc);
    assert_checks(&result);
    let rels = &result.ir().design.sketch_constraints;
    let coins = rels
        .iter()
        .filter(|c| {
            matches!(
                c.relation,
                SketchRelation::Coincident {
                    b: Operand::Model(_),
                    ..
                }
            )
        })
        .count();
    assert_eq!(coins, 2);
    let dists = rels
        .iter()
        .filter(|c| {
            matches!(
                c.relation,
                SketchRelation::Distance {
                    b: Operand::Model(_),
                    ..
                }
            )
        })
        .count();
    assert_eq!(dists, 1);
    assert!(messages(&result, "sketch.relations-unread").is_empty());
    assert_eq!(messages(&result, "sketch.relation-disagrees").len(), 1);
}

fn make_g2d_proxy(
    header: [u8; 5],
    marker: &[u8],
    values: &[f64],
    arc_tail: Option<(u8, f64, f64)>,
) -> Vec<u8> {
    let mut raw = vec![0_u8; 220];
    raw[16..21].copy_from_slice(&header);
    raw[100..100 + marker.len()].copy_from_slice(marker);
    let mut at = 100 + marker.len();
    for &v in values {
        raw[at..at + 8].copy_from_slice(&v.to_le_bytes());
        at += 8;
    }
    if let Some((dir, start, end)) = arc_tail {
        raw[at] = dir;
        at += 1;
        raw[at..at + 8].copy_from_slice(&start.to_le_bytes());
        at += 8;
        raw[at..at + 8].copy_from_slice(&end.to_le_bytes());
    }
    raw[8..].to_vec()
}

fn make_offset_record(pairs: &[(u32, u32)]) -> Vec<u8> {
    let mut raw = vec![0_u8; 42 + 12 * pairs.len() - 8];
    put_u32(&mut raw, 8, u32::try_from(pairs.len()).unwrap());
    for (idx, &(src, dst)) in pairs.iter().enumerate() {
        let base = 40 + 12 * idx;
        put_u32(&mut raw, base, src);
        put_u32(&mut raw, base + 4, dst);
    }
    raw
}

#[test]
fn proxy_offset_constraints_emit_derived_project_and_offset_entities() {
    use cadmpeg_ir::design::ops::sketch::{DerivationMode, EntityDefinition, EntityForm};

    let line_marker = [
        0x02, 0xC0, 0x13, 0x4E, 0x2D, 0xD1, 0xD3, 0xCD, 0x11, 0x8A, 0xEA, 0x08, 0x00, 0x36, 0x01,
        0xB4, 0x4A, 0x00, 0x00,
    ];
    let circle_marker = [
        0x02, 0x80, 0xD2, 0x2A, 0x90, 0xE1, 0xD3, 0xCD, 0x11, 0x8A, 0xEA, 0x08, 0x00, 0x36, 0x01,
        0xB4, 0x4A, 0x00, 0x00,
    ];
    let arc_marker = [
        0x02, 0x00, 0x0A, 0x65, 0x9D, 0xE1, 0xD3, 0xCD, 0x11, 0x8A, 0xEA, 0x08, 0x00, 0x36, 0x01,
        0xB4, 0x4A, 0x00, 0x00,
    ];

    let doc = build_doc(
        &[200, 201, 202, 203, 204, 300, 301],
        vec![
            (200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.02, 0.0)),
            (201, "CLSID_JCircle2d", circle_body(0.01, 0.01, 0.005)),
            (
                202,
                "CLSID_JArc2d",
                arc_body(0.0, 0.0, 0.004, 0, 3.0 * FRAC_PI_2, FRAC_PI_2),
            ),
            (203, "CLSID_JLine2d", line_body(0.0, 0.003, 0.02, 0.003)),
            (204, "CLSID_JLine2d", line_body(0.01, 0.0, 0.01, 0.02)),
            (
                400,
                "CLSID_JMTopologyProxy",
                make_g2d_proxy(
                    [0xC8, 0x02, 0x93, 0x47, 0x02],
                    &line_marker,
                    &[0.0, 0.0, 0.02, 0.0],
                    None,
                ),
            ),
            (
                401,
                "CLSID_JMTopologyProxy",
                make_g2d_proxy(
                    [0xC8, 0x04, 0x93, 0x49, 0x02],
                    &circle_marker,
                    &[0.01, 0.01, 0.005],
                    None,
                ),
            ),
            (
                402,
                "CLSID_JMTopologyProxy",
                make_g2d_proxy(
                    [0xC8, 0x04, 0x93, 0x49, 0x02],
                    &arc_marker,
                    &[0.0, 0.0, 0.004],
                    Some((0, 3.0 * FRAC_PI_2, FRAC_PI_2)),
                ),
            ),
            (
                403,
                "CLSID_JMTopologyProxy",
                make_g2d_proxy(
                    [0xC8, 0x02, 0x93, 0x43, 0x02],
                    &line_marker,
                    &[0.0, 0.0, 0.02, 0.0],
                    None,
                ),
            ),
            (
                404,
                "CLSID_JMTopologyProxy",
                make_g2d_proxy(
                    [0xC8, 0x02, 0x93, 0x43, 0x02],
                    &line_marker,
                    &[0.013, 0.0, 0.013, 0.02],
                    None,
                ),
            ),
            // Exact projected copies (line, circle, CW arc).
            (
                300,
                "CLSID_JOffsetCns2d",
                make_offset_record(&[(400, 200), (401, 201), (402, 202)]),
            ),
            // Uniform +3 mm left-normal offset pair.
            (
                301,
                "CLSID_JOffsetCns2d",
                make_offset_record(&[(403, 203), (404, 204)]),
            ),
        ],
    );
    let result = decode(doc);
    assert_checks(&result);
    assert!(messages(&result, "sketch.relations-unread").is_empty());
    assert!(messages(&result, "sketch.relation-disagrees").is_empty());

    let mode_of = |member: &str| {
        result
            .ir()
            .design
            .sketch_entities
            .iter()
            .find(|e| e.id.as_str().ends_with(member))
            .map(|e| match &e.definition {
                EntityDefinition::Defined { form, solved } => {
                    assert!(solved.is_some());
                    match form.as_ref() {
                        EntityForm::Derived(d) => d.mode.clone(),
                        other => panic!("expected derived form, got {other:?}"),
                    }
                }
                other @ EntityDefinition::Free(_) => {
                    panic!("expected defined entity, got {other:?}")
                }
            })
            .expect("entity present")
    };
    for member in ["#200", "#201", "#202"] {
        assert!(matches!(mode_of(member), DerivationMode::Project));
    }
    for member in ["#203", "#204"] {
        match mode_of(member) {
            DerivationMode::Offset {
                distance: cadmpeg_ir::design::dimension::Dimension::Literal(len),
            } => assert!((len.get() - 3.0).abs() < 1e-6),
            other => panic!("expected +3 mm offset derivation, got {other:?}"),
        }
    }
}

#[test]
fn proxy_offset_constraints_refuse_mixed_conflicting_and_mismatched() {
    let line_marker = [
        0x02, 0xC0, 0x13, 0x4E, 0x2D, 0xD1, 0xD3, 0xCD, 0x11, 0x8A, 0xEA, 0x08, 0x00, 0x36, 0x01,
        0xB4, 0x4A, 0x00, 0x00,
    ];
    let doc = build_doc(
        &[200, 201, 202, 300, 301, 302, 303],
        vec![
            (200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.02, 0.0)),
            (201, "CLSID_JLine2d", line_body(0.0, 0.005, 0.02, 0.005)),
            (202, "CLSID_JLine2d", line_body(0.0, 0.0, 0.02, 0.01)),
            (
                400,
                "CLSID_JMTopologyProxy",
                make_g2d_proxy(
                    [0xC8, 0x04, 0x93, 0x49, 0x02],
                    &line_marker,
                    &[0.0, 0.0, 0.02, 0.0],
                    None,
                ),
            ),
            // Valid derived target for 200.
            (300, "CLSID_JOffsetCns2d", make_offset_record(&[(400, 200)])),
            // Conflicting second derivation on 200.
            (301, "CLSID_JOffsetCns2d", make_offset_record(&[(400, 200)])),
            // Mixed proxy + sketch curve sources.
            (
                302,
                "CLSID_JOffsetCns2d",
                make_offset_record(&[(400, 201), (200, 202)]),
            ),
            // Skewed / non-parallel proxy -> disagrees.
            (303, "CLSID_JOffsetCns2d", make_offset_record(&[(400, 202)])),
        ],
    );
    let result = decode(doc);
    assert_checks(&result);
    assert_eq!(
        messages(&result, "sketch.relations-unread"),
        vec![
            "1 profile member(s) of class CLSID_JOffsetCns2d are not read: conflicting derived \
             operand",
            "1 profile member(s) of class CLSID_JOffsetCns2d are not read: proxy operand",
        ]
    );
    assert_eq!(
        messages(&result, "sketch.relation-disagrees"),
        vec![
            "1 profile member(s) of class CLSID_JOffsetCns2d disagree with the saved sketch \
             geometry: offset pair is not parallel or concentric"
        ]
    );
}
