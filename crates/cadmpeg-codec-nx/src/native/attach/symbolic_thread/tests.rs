// SPDX-License-Identifier: Apache-2.0
use super::{nominal, threads};
use crate::native::features::holes::FeatureSymbolicThread;
use crate::native::operation::{FaceOperand, SymbolicThread};
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, EdgeId, FaceId, LoopId, PointId, RegionId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, Face, FaceLoops, Loop, LoopBoundary, LoopRing,
    Point, Region, Sense, Shell, Vertex,
};

fn thread() -> FeatureSymbolicThread {
    json::from_value(cadmpeg_core::json!({
        "id":"thread","operation_label":"operation","operation_record":"record","source_offset":0,
        "text_frames":[{"id":"profile","symbolic_thread":"thread","ordinal":0,"marker":3,"value":"M Profile","source_offset":10},{"id":"designation","symbolic_thread":"thread","ordinal":1,"marker":3,"value":"M3_x_0.5","source_offset":22},{"id":"mode","symbolic_thread":"thread","ordinal":2,"marker":3,"value":"Cut","source_offset":34}],
        "construction":{"parameter_class_index":3,"coordinates":[{"value":0.0,"raw":"00"},{"value":0.0,"raw":"00"},{"value":0.1,"raw":"2fb999999999999a"}],"tail_references":[{"object_index":0,"raw_object_index":"f000"},{"object_index":255,"raw_object_index":"f0ff"},{"object_index":256,"raw_object_index":"f10100"}],"tail_sentinel":true,"source_offset":100,"byte_len":30}
    })).unwrap()
}

fn fixture(cylinders: &[(&str, &str, f64)]) -> CadIr {
    let mut ir = CadIr::empty();
    for &(name, owner, radius) in cylinders {
        let body = BodyId::mint(format!("test:thread:body#{owner}")).unwrap();
        let region = RegionId::mint(format!("test:thread:region#{owner}")).unwrap();
        let shell = ShellId::mint(format!("test:thread:shell#{owner}")).unwrap();
        let face = FaceId::mint(format!("test:thread:face#{name}")).unwrap();
        let surface = SurfaceId::mint(format!("test:thread:surface#{name}")).unwrap();
        let mut loops = Vec::new();
        for (ordinal, z) in [0., 50.].into_iter().enumerate() {
            let key = format!("{name}-{ordinal}");
            let point = PointId::mint(format!("test:thread:point#{key}")).unwrap();
            let vertex = VertexId::mint(format!("test:thread:vertex#{key}")).unwrap();
            let edge = EdgeId::mint(format!("test:thread:edge#{key}")).unwrap();
            let coedge = CoedgeId::mint(format!("test:thread:coedge#{key}")).unwrap();
            let boundary = LoopId::mint(format!("test:thread:loop#{key}")).unwrap();
            ir.geometry.points.push(Point::new(
                point.clone(),
                FinitePoint3::new(Point3::new(radius, 0., z)).unwrap(),
                None,
            ));
            ir.geometry
                .vertices
                .push(Vertex::new(vertex.clone(), point));
            ir.geometry.edges.push(Edge {
                ends: Some(cadmpeg_ir::topology::EdgeEnds::new(vertex.clone(), vertex)),
                ..Edge::new(edge.clone(), EdgeCarrier::Free)
            });
            ir.geometry.coedges.push(Coedge::new(
                coedge.clone(),
                boundary.clone(),
                edge,
                coedge.clone(),
                Sense::Forward,
            ));
            ir.geometry.loops.push(Loop {
                id: boundary.clone(),
                face: face.clone(),
                boundary: LoopBoundary::Ring(LoopRing::single(coedge)),
            });
            loops.push(boundary);
        }
        ir.geometry.surfaces.push(Surface::new(
            surface.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                    Point3::new(0., 0., 0.),
                    Vector3::new(0., 0., 1.),
                    Vector3::new(1., 0., 0.),
                    radius,
                )
                .unwrap(),
            )),
        ));
        ir.geometry.faces.push(Face::new(
            face.clone(),
            shell.clone(),
            surface,
            Sense::Forward,
            FaceLoops::unspecified(loops),
        ));
        if !ir.geometry.shells.iter().any(|s| s.id == shell) {
            ir.geometry
                .shells
                .push(Shell::new(shell.clone(), region.clone()));
            ir.geometry
                .regions
                .push(Region::new(region.clone(), body.clone(), vec![shell]));
            ir.geometry.bodies.push(Body::new(body, BodyKind::Sheet));
        }
    }
    ir
}

fn selected(ir: &CadIr) -> FaceOperand {
    crate::test_support::with_decode_context(|ctx| {
        let record = threads(ctx, ir, &[thread()])
            .unwrap()
            .remove("operation")
            .unwrap();
        assert_eq!(
            record.mode.as_ref().map(NonBlankString::as_str),
            Some("Cut")
        );
        let SymbolicThread { face, diameter, .. } = record;
        assert_eq!(diameter.unwrap().get(), 3.);
        face
    })
}

#[test]
fn symbolic_thread_nominal_designation_is_independent_of_brep_diameter() {
    for (text, diameter, pitch) in [
        ("M12_x_1.75", 12., 1.75),
        ("M3_X_0.5", 3., 0.5),
        ("1/2-13_UNC", 1.0 / 2.0 * 25.4, 25.4 / 13.0),
        ("3/8-16_UNC", 3.0 / 8.0 * 25.4, 25.4 / 16.0),
        ("10-24_UNC", (0.060 + 0.013 * 10.0) * 25.4, 25.4 / 24.0),
        ("1-64_UNC", (0.060 + 0.013 * 1.0) * 25.4, 25.4 / 64.0),
        ("1-8_UNC", 25.4, 25.4 / 8.0),
    ] {
        let size = nominal(text).unwrap();
        assert_eq!(
            [size.diameter, size.pitch].map(cadmpeg_ir::scalar::PositiveLength::get),
            [diameter, pitch]
        );
    }
    for text in [
        "M0_x_1",
        "M3_x_0",
        "M3e1_x_0.5",
        "M3_x_nan",
        "1/0-13_UNC",
        "1/2-0_UNC",
        "1/2-13_UNX",
        "0.75",
    ] {
        assert!(nominal(text).is_none(), "{text}");
    }
}

#[test]
fn symbolic_thread_selection_abstains_for_zero_multiple_or_incomplete_ownership() {
    assert_eq!(selected(&CadIr::empty()), FaceOperand::Unread);
    let ir = fixture(&[("small", "a", 1.), ("large", "a", 4.)]);
    let FaceOperand::Resolved { faces, native } = selected(&ir) else {
        panic!("unique radius-bounded candidate")
    };
    assert_eq!(faces, vec![ir.geometry.faces[0].id.clone()]);
    assert_eq!(native, "thread");
    assert_eq!(
        selected(&fixture(&[("first", "a", 1.), ("second", "b", 1.)])),
        FaceOperand::Unread
    );
    let seam = fixture(&[("first", "a", 1.), ("second", "a", 1.)]);
    let FaceOperand::Resolved { faces, .. } = selected(&seam) else {
        panic!("one physical cylinder")
    };
    assert_eq!(
        faces,
        seam.geometry
            .faces
            .iter()
            .map(|face| face.id.clone())
            .collect::<Vec<_>>()
    );
    let mut placed = fixture(&[("first", "a", 1.)]);
    placed.geometry.bodies[0].transform = Some(cadmpeg_ir::transform::Transform::identity());
    assert_eq!(selected(&placed), FaceOperand::Unread);
    let mut missing = fixture(&[("first", "a", 1.)]);
    missing.geometry.points.pop();
    assert_eq!(selected(&missing), FaceOperand::Unread);
}

#[test]
fn coaxial_split_cylinders_straddling_axis_sign_threshold_cluster_together() {
    let ir = {
        let mut ir = fixture(&[("first", "a", 1.), ("second", "a", 1.)]);
        for (index, axis) in [
            Vector3::new(1.01e-10, 0., -1.),
            Vector3::new(-0.99e-10, 0., 1.),
        ]
        .into_iter()
        .enumerate()
        {
            let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) =
                &mut ir.geometry.surfaces[index].geometry
            else {
                panic!("expected cylinder surface");
            };
            *cylinder = cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0., 0., 0.),
                axis,
                Vector3::new(0., 1., 0.),
                1.,
            )
            .unwrap();
        }
        ir
    };
    let FaceOperand::Resolved { faces, .. } = selected(&ir) else {
        panic!("coaxial split half-cylinders straddling |x|=1e-10 must cluster as one cylinder");
    };
    assert_eq!(faces.len(), 2);
}

fn thread_with(
    id: &str,
    op: &str,
    profile: &str,
    designation: &str,
    coords: [(f64, &str); 3],
) -> FeatureSymbolicThread {
    let byte_len = 2 * coords.iter().map(|(_, r)| r.len() / 2).sum::<usize>() + 10;
    json::from_value(cadmpeg_core::json!({
        "id": id, "operation_label": op, "operation_record": "record", "source_offset": 0,
        "text_frames": [
            {"id":"profile","symbolic_thread":id,"ordinal":0,"marker":3,"value":profile,"source_offset":10},
            {"id":"designation","symbolic_thread":id,"ordinal":1,"marker":3,"value":designation,"source_offset":22},
            {"id":"mode","symbolic_thread":id,"ordinal":2,"marker":3,"value":"Cut","source_offset":34}
        ],
        "construction": {
            "parameter_class_index": 3,
            "coordinates": [
                {"value": coords[0].0, "raw": coords[0].1},
                {"value": coords[1].0, "raw": coords[1].1},
                {"value": coords[2].0, "raw": coords[2].1}
            ],
            "tail_references": [
                {"object_index": 0, "raw_object_index": "f000"},
                {"object_index": 255, "raw_object_index": "f0ff"},
                {"object_index": 256, "raw_object_index": "f10100"}
            ],
            "tail_sentinel": true,
            "source_offset": 100,
            "byte_len": byte_len
        }
    })).unwrap()
}

#[test]
fn symbolic_thread_groups_coaxial_faces_across_axis_sign_flip() {
    let mut ir = fixture(&[("first", "a", 1.), ("second", "a", 1.)]);
    let axes = [
        Vector3::new(-0.9e-10, 1.0, 0.0),
        Vector3::new(-1.1e-10, 1.0, 0.0),
    ];
    for (surface, axis) in ir.geometry.surfaces.iter_mut().zip(axes) {
        let norm = (axis.x * axis.x + axis.y * axis.y + axis.z * axis.z).sqrt();
        let unit = Vector3::new(axis.x / norm, axis.y / norm, axis.z / norm);
        surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0., 0., 0.),
                unit,
                Vector3::new(0., 0., 1.),
                1.0,
            )
            .unwrap(),
        ));
    }
    let t = thread_with(
        "thread",
        "operation",
        "M Profile",
        "M3_x_0.5",
        [(0.0, "00"), (0.0, "00"), (0.0, "00")],
    );
    let FaceOperand::Resolved { faces, .. } = crate::test_support::with_decode_context(|ctx| {
        threads(ctx, &ir, &[t])
            .unwrap()
            .remove("operation")
            .unwrap()
            .face
    }) else {
        panic!("two coaxial faces straddling the sign flip must merge into one cylinder group");
    };
    assert_eq!(faces.len(), 2);
}

#[test]
fn symbolic_thread_retains_non_fraction_inch_designations() {
    for (designation, expected_diameter) in [
        ("1-8_UNC", Some(25.4)),
        ("#10-24_UNC", Some(0.190 * 25.4)),
        ("CUSTOM_THREAD", None),
    ] {
        let t = thread_with(
            "thread",
            "operation",
            "Unified",
            designation,
            [(0.0, "00"), (0.0, "00"), (0.1, "2fb999999999999a")],
        );
        let record = crate::test_support::with_decode_context(|ctx| {
            threads(ctx, &CadIr::empty(), &[t])
                .unwrap()
                .remove("operation")
        })
        .unwrap_or_else(|| panic!("thread {designation} must not be dropped"));
        assert_eq!(
            record.standard.as_ref().and_then(|s| match &s.size {
                Some(cadmpeg_ir::design::dimension::Dimension::Literal(v)) => Some(v.as_str()),
                _ => None,
            }),
            Some(designation)
        );
        assert_eq!(
            record.mode.as_ref().map(NonBlankString::as_str),
            Some("Cut")
        );
        assert_eq!(
            record.diameter.map(|d| (d.get() * 1e6).round() / 1e6),
            expected_diameter.map(|d: f64| (d * 1e6).round() / 1e6)
        );
    }
}

#[test]
fn symbolic_thread_ambiguity_in_unrelated_cylinders_does_not_drop_valid_threads() {
    let mut ir = fixture(&[
        ("good1", "g1", 1.0),
        ("good2", "g2", 1.0),
        ("amb1", "amb", 1.0),
        ("amb3", "amb", 1.0),
        ("amb2", "amb", 1.0),
    ]);
    // Place good1 at (0, 0, 0), good2 at (25, 0, 0), and amb1/amb3/amb2 at
    // x = 50.0, 50.0 + 1.6e-6, 50.0 + 0.8e-6 (so amb2 bridges amb1 and amb3).
    let xs = [0.0, 25.0, 50.0, 50.0 + 1.6e-6, 50.0 + 0.8e-6];
    for (i, x) in xs.into_iter().enumerate() {
        ir.geometry.surfaces[i].geometry =
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                    Point3::new(x, 0., 0.),
                    Vector3::new(0., 0., 1.),
                    Vector3::new(1., 0., 0.),
                    1.0,
                )
                .unwrap(),
            ));
        for pt in &mut ir.geometry.points[i * 2..i * 2 + 2] {
            let p = pt.position().get();
            *pt = Point::new(
                pt.id.clone(),
                FinitePoint3::new(Point3::new(x + 1.0, p.y, p.z)).unwrap(),
                None,
            );
        }
    }
    let items = [
        thread_with(
            "t1",
            "op1",
            "M Profile",
            "M3_x_0.5",
            [(0.0, "00"), (0.0, "00"), (0.1, "2fb999999999999a")],
        ),
        thread_with(
            "t2",
            "op2",
            "M Profile",
            "M3_x_0.5",
            [
                (0.1, "2fb999999999999a"),
                (0.0, "00"),
                (0.1, "2fb999999999999a"),
            ],
        ),
    ];
    let map = crate::test_support::with_decode_context(|ctx| threads(ctx, &ir, &items).unwrap());
    assert!(matches!(
        map.get("op1").map(|t| &t.face),
        Some(FaceOperand::Resolved { .. })
    ));
    assert!(matches!(
        map.get("op2").map(|t| &t.face),
        Some(FaceOperand::Resolved { .. })
    ));
}
