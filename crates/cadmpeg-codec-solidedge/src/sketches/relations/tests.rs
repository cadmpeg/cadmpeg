// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use std::f64::consts::FRAC_PI_2;

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::ops::sketch::{DefiningRole, Operand, PlanarCurve, SketchRelation};
use cadmpeg_ir::report::Severity;

use crate::test_support::{
    cluster_and_map, decode, document, messages, profile_2d_body, profile_body, type_table, Object,
    ProfileFrame,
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
];

fn form(name: &str) -> u16 {
    u16::try_from(CLASSES.iter().position(|c| *c == name).unwrap()).unwrap()
}

fn build_doc(members: &[u32], extra: Vec<(u32, &str, Vec<u8>)>) -> Vec<u8> {
    let mut part = vec![0_u8; 136 - 8];
    part[132 - 8..136 - 8].copy_from_slice(&0_u32.to_le_bytes());
    let name = b"JMProtrusionFunction\0";
    part.extend_from_slice(&u32::try_from(name.len()).unwrap().to_le_bytes());
    part.extend_from_slice(name);
    let mut after = vec![0_u8; 76];
    after[72..76].copy_from_slice(&101_u32.to_le_bytes());
    part.extend_from_slice(&after);

    let mut owner = vec![0_u8; 40];
    owner.extend_from_slice(b"JMTransmigrateAssocFunction\0");
    owner.extend_from_slice(&[0_u8; 80]);

    let mut nav = vec![0_u8; 20];
    nav[4..20].copy_from_slice(&[
        0x50, 0x6d, 0xf6, 0x44, 0xd1, 0x4d, 0xce, 0x11, 0xbf, 0x4e, 0x08, 0x00, 0x36, 0x01, 0xc7,
        0x2a,
    ]);
    nav.extend_from_slice(&0_u32.to_le_bytes());
    nav.extend_from_slice(&0_u32.to_le_bytes());
    nav.extend_from_slice(&[0_u8; 147]);
    let nav_name = b"JMFeatureNavigatorPartModified\0";
    nav.extend_from_slice(&u32::try_from(nav_name.len()).unwrap().to_le_bytes());
    nav.extend_from_slice(nav_name);
    nav.extend_from_slice(&[0_u8; 68]);
    for word in [0_u32, 0, 1, 1, 5, 10, 4] {
        nav.extend_from_slice(&word.to_le_bytes());
    }
    for id in [1_u32, 2, 3, 10] {
        nav.extend_from_slice(&0_u32.to_le_bytes());
        nav.extend_from_slice(&id.to_le_bytes());
    }
    nav.extend_from_slice(&0_u32.to_le_bytes());

    let frame = ProfileFrame {
        origin: [0.0, 0.0, 0.0],
        normal: [0.0, 0.0, 1.0],
        x_axis: [1.0, 0.0, 0.0],
    };

    let mut raw = vec![
        (1, "ReferencePlaneObject", vec![0_u8; 16]),
        (2, "ReferencePlaneObject", vec![0_u8; 16]),
        (3, "ReferencePlaneObject", vec![0_u8; 16]),
        (4, "FeatureNavigatorObject", nav),
        (5, "CLSID_JMPartOwner", owner),
        (10, "CLSID_JMPart", part),
        (100, "CLSID_JProfileSet", vec![0_u8; 16]),
        (101, "CLSID_JProfile", profile_body(&frame, 102, 1)),
        (102, "CLSID_JProfile2d", profile_2d_body(members)),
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
    let report = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    let errors: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.severity >= Severity::Error)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn keypoint_joins_raw_end_of_clockwise_arc_to_line_start() {
    // Clockwise arc runs from stored 0 to pi/2, so CADIR swaps start and end.
    let mut kp = vec![0_u8; 46 - 8];
    put_u32(&mut kp, 8, 200);
    put_u32(&mut kp, 12, 201);
    put_u32(&mut kp, 34, 0x1);
    put_u32(&mut kp, 42, 0x1);
    let doc = build_doc(
        &[200, 201, 300],
        vec![
            (
                200,
                "CLSID_JArc2d",
                arc_body(0.0, 0.0, 0.01, 0, 0.0, FRAC_PI_2),
            ),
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
fn proxy_and_unknown_selector_stay_unread_by_class_without_orphan_points() {
    let mut kp_proxy = vec![0_u8; 46 - 8];
    put_u32(&mut kp_proxy, 8, 200);
    put_u32(&mut kp_proxy, 12, 250);
    put_u32(&mut kp_proxy, 34, 0x20);
    put_u32(&mut kp_proxy, 42, 0x1);
    let mut kp_bad_sel = vec![0_u8; 46 - 8];
    put_u32(&mut kp_bad_sel, 8, 200);
    put_u32(&mut kp_bad_sel, 12, 201);
    put_u32(&mut kp_bad_sel, 34, 0x40);
    put_u32(&mut kp_bad_sel, 42, 0x1);
    let doc = build_doc(
        &[200, 201, 300, 301],
        vec![
            (200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.01, 0.0)),
            (201, "CLSID_JLine2d", line_body(0.01, 0.0, 0.01, 0.01)),
            (250, "CLSID_JMTopologyProxy", vec![0_u8; 24]),
            (300, "CLSID_JKeyPoint2d", kp_proxy),
            (301, "CLSID_JKeyPoint2d", kp_bad_sel),
        ],
    );
    let result = decode(doc);
    assert_checks(&result);
    assert_eq!(result.ir().design.sketch_entities.len(), 2);
    assert!(result.ir().design.sketch_constraints.is_empty());
    let unread = messages(&result, "sketch.relations-unread");
    assert_eq!(
        unread,
        vec!["2 profile member(s) of class CLSID_JKeyPoint2d are not read"]
    );
}
