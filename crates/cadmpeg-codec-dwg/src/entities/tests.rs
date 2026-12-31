// SPDX-License-Identifier: Apache-2.0
//! Synthetic unit and validation tests for curves, meshes, hatches, and wipeouts.

use std::f64::consts::{FRAC_PI_2, PI};

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::{CadIr, ExternalDocument};

use crate::bits::DwgColor;
use crate::dialect::DwgVersion;
use crate::entities::curves::map::map_all;
use crate::entities::curves::{
    ArcEntity, CircleEntity, EllipseEntity, HelixEntity, LineEntity, LwPolylineEntity, MlineEntity,
    MlineLineParams, MlineVertex, OwnedVertices, PointEntity, Polyline2dEntity, Polyline3dEntity,
    RayEntity, SplineData, SplineEntity, Vertex2dEntity, Vertex3dEntity, WipeoutEntity,
    XlineEntity,
};
use crate::entities::hatch::{
    HatchDefLine, HatchEdge, HatchEntity, HatchGradient, HatchGradientColor, HatchPath,
    HatchPathKind, HatchPolylineVertex, MPolygonEntity, MPolygonLoop,
};
use crate::entities::mesh::{
    Face3dEntity, PolylineMeshEntity, PolylinePfaceEntity, SolidTraceEntity, SubdMeshEntity,
    VertexMeshEntity, VertexPfaceEntity, VertexPfaceFaceEntity,
};
use crate::ids::{self, ObjectKey};
use crate::loss::DwgLossCode;
use crate::model::{DwgDatabase, ObjectPayload, ObjectRecord};
use crate::record::{CommonData, CommonEntityData};

fn entity_record(
    handle: u64,
    type_code: u16,
    _label: &'static str,
    payload: ObjectPayload,
) -> ObjectRecord {
    let common = CommonEntityData {
        handle,
        entmode: 2,
        owner: Some(1),
        layer: None,
        color: DwgColor::default(),
        color_book_handle: None,
        ltype_scale: 1.0,
        ltype_flags: 0,
        ltype: None,
        plotstyle_flags: 0,
        plotstyle: None,
        material_flags: 0,
        material: None,
        shadow_flags: 0,
        shadow: None,
        full_visualstyle: None,
        face_visualstyle: None,
        edge_visualstyle: None,
        linewt: None,
        invisible: 0,
        num_reactors: 0,
        reactors: Vec::new(),
        preview: Vec::new(),
        is_xdic_missing: true,
        xdic: None,
        has_ds_data: false,
        prev_entity: None,
        next_entity: None,
        preview_exists: false,
        preview_bytes: 0,
        eed: Vec::new(),
    };
    ObjectRecord {
        key: ObjectKey::Handle(handle),
        handle,
        type_code,
        is_entity: true,
        common: CommonData::Entity(Box::new(common)),
        payload,
        unconsumed_bits: 0,
    }
}

fn new_db_and_ir() -> (DwgDatabase, CadIr) {
    let mut db = DwgDatabase::new(DwgVersion::Ac1032, 30);
    db.header.block_record_mspace = Some(1);
    let mut ir = CadIr::empty();
    ir.model.product_definitions.push(ProductDefinition::root(
        ids::root_definition_id(),
        ExternalDocument::default(),
    ));
    (db, ir)
}

fn push(
    db: &mut DwgDatabase,
    ctx: &DecodeContext<'_>,
    handle: u64,
    type_code: u16,
    label: &'static str,
    payload: ObjectPayload,
) {
    db.push_object(ctx, entity_record(handle, type_code, label, payload))
        .expect("push synthetic object");
}

fn assert_valid_ir(ir: &CadIr) {
    let report = validate_neutral(ir).expect("validate_neutral runs");
    assert_eq!(
        report.error_count(),
        0,
        "neutral validation errors: {:#?}",
        report.findings
    );
}

#[test]
fn maps_all_curve_entities_with_exact_geometry_and_thickness_sheets() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();
    let (mut db, mut ir) = new_db_and_ir();

    // 1. Plain line and extruded line (sheet).
    push(
        &mut db,
        &ctx,
        0x10,
        0x13,
        "LINE",
        ObjectPayload::Slice(Box::new(LineEntity {
            start: [0.0, 0.0, 0.0],
            end: [10.0, 0.0, 0.0],
            thickness: 0.0,
            extrusion: [0.0, 0.0, 1.0],
        })),
    );
    push(
        &mut db,
        &ctx,
        0x11,
        0x13,
        "LINE",
        ObjectPayload::Slice(Box::new(LineEntity {
            start: [0.0, 5.0, 0.0],
            end: [10.0, 5.0, 0.0],
            thickness: 4.0,
            extrusion: [0.0, 0.0, 1.0],
        })),
    );
    // 2. Point and thickened point.
    push(
        &mut db,
        &ctx,
        0x12,
        0x1B,
        "POINT",
        ObjectPayload::Slice(Box::new(PointEntity {
            position: [1.0, 2.0, 3.0],
            thickness: 0.0,
            extrusion: [0.0, 0.0, 1.0],
            x_angle: 0.0,
        })),
    );
    push(
        &mut db,
        &ctx,
        0x13,
        0x1B,
        "POINT",
        ObjectPayload::Slice(Box::new(PointEntity {
            position: [2.0, 2.0, 0.0],
            thickness: 5.0,
            extrusion: [0.0, 0.0, 1.0],
            x_angle: 0.0,
        })),
    );
    // 3. Ray & Xline.
    push(
        &mut db,
        &ctx,
        0x14,
        0x28,
        "RAY",
        ObjectPayload::Slice(Box::new(RayEntity {
            origin: [0.0, 0.0, 0.0],
            direction: [1.0, 0.0, 0.0],
        })),
    );
    push(
        &mut db,
        &ctx,
        0x15,
        0x29,
        "XLINE",
        ObjectPayload::Slice(Box::new(XlineEntity {
            origin: [0.0, 1.0, 0.0],
            direction: [0.0, 1.0, 0.0],
        })),
    );
    // 4. Circle (normal + mirrored with thickness -> cylinder sheet) & Arc (mirrored + thickness).
    push(
        &mut db,
        &ctx,
        0x16,
        0x12,
        "CIRCLE",
        ObjectPayload::Slice(Box::new(CircleEntity {
            center_ocs: [3.0, 4.0, 1.0],
            radius: 5.0,
            thickness: 0.0,
            extrusion: [0.0, 0.0, -1.0],
        })),
    );
    push(
        &mut db,
        &ctx,
        0x17,
        0x12,
        "CIRCLE",
        ObjectPayload::Slice(Box::new(CircleEntity {
            center_ocs: [0.0, 0.0, 0.0],
            radius: 2.0,
            thickness: 6.0,
            extrusion: [0.0, 0.0, 1.0],
        })),
    );
    push(
        &mut db,
        &ctx,
        0x18,
        0x11,
        "ARC",
        ObjectPayload::Slice(Box::new(ArcEntity {
            center_ocs: [1.0, 0.0, 2.0],
            radius: 3.0,
            thickness: -4.0,
            extrusion: [0.0, 0.0, -1.0],
            start_angle: 0.0,
            end_angle: FRAC_PI_2,
        })),
    );
    // 5. Ellipse (mirrored extrusion + partial arc).
    push(
        &mut db,
        &ctx,
        0x19,
        0x23,
        "ELLIPSE",
        ObjectPayload::Slice(Box::new(EllipseEntity {
            center: [0.0, 0.0, 0.0],
            major_axis: [4.0, 0.0, 0.0],
            extrusion: [0.0, 0.0, -1.0],
            axis_ratio: 0.5,
            start_param: 0.0,
            end_param: PI,
        })),
    );
    // 6. Rational control-point spline, fit-point spline with fit_tol > 0, and helix.
    push(
        &mut db,
        &ctx,
        0x1A,
        0x24,
        "SPLINE",
        ObjectPayload::Slice(Box::new(SplineEntity {
            data: SplineData::Control {
                degree: 2,
                rational: true,
                closed: false,
                periodic: false,
                knot_tol: 1e-10,
                ctrl_tol: 1e-10,
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                ctrl_pts: vec![[0.0, 0.0, 0.0], [1.0, 1.0, 0.0], [2.0, 0.0, 0.0]],
                weights: Some(vec![1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0]),
            },
        })),
    );
    let fit_data = SplineData::Fit {
        degree: 3,
        knot_param: 0,
        spline_flags: 0,
        fit_tol: 0.5,
        beg_tangent: [0.0, 1.0, 0.0],
        end_tangent: [1.0, 0.0, 0.0],
        fit_pts: vec![
            [0.0, 0.0, 0.0],
            [1.0, 2.0, 0.0],
            [3.0, 2.0, 0.0],
            [4.0, 0.0, 0.0],
        ],
    };
    push(
        &mut db,
        &ctx,
        0x1B,
        0x24,
        "SPLINE",
        ObjectPayload::Slice(Box::new(SplineEntity {
            data: fit_data.clone(),
        })),
    );
    push(
        &mut db,
        &ctx,
        0x1C,
        500,
        "HELIX",
        ObjectPayload::Slice(Box::new(HelixEntity {
            spline: fit_data,
            major_version: 29,
            maint_version: 0,
            axis_base_pt: [0.0, 0.0, 0.0],
            start_pt: [2.0, 0.0, 0.0],
            axis_vector: [0.0, 0.0, 1.0],
            top_radius: 1.0,
            turns: 2.0,
            turn_height: 5.0,
            handedness: true,
            constraint_type: 0,
        })),
    );
    // 7. LWPOLYLINE with bulge, width, elevation, and thickness -> multi-face sheet.
    push(
        &mut db,
        &ctx,
        0x1D,
        0x4D,
        "LWPOLYLINE",
        ObjectPayload::Slice(Box::new(LwPolylineEntity {
            flags: 512,
            const_width: 0.5,
            elevation: 2.0,
            thickness: 3.0,
            extrusion: [0.0, 0.0, 1.0],
            points: vec![[0.0, 0.0], [10.0, 0.0], [10.0, 5.0]],
            bulges: vec![1.0, 0.0, 0.0],
            vertex_ids: Vec::new(),
            widths: Vec::new(),
        })),
    );
    // 8. POLYLINE_2D with spline-fit vertices and separate control frame.
    push(
        &mut db,
        &ctx,
        0x20,
        0x0A,
        "VERTEX_2D",
        ObjectPayload::Slice(Box::new(Vertex2dEntity {
            flags: 0x10,
            point_ocs: [0.0, 0.0, 0.0],
            start_width: 0.0,
            end_width: 0.0,
            bulge: 0.0,
            id: 0,
            tangent_dir: 0.0,
        })),
    );
    push(
        &mut db,
        &ctx,
        0x21,
        0x0A,
        "VERTEX_2D",
        ObjectPayload::Slice(Box::new(Vertex2dEntity {
            flags: 0x10,
            point_ocs: [5.0, 5.0, 0.0],
            start_width: 0.0,
            end_width: 0.0,
            bulge: 0.0,
            id: 0,
            tangent_dir: 0.0,
        })),
    );
    push(
        &mut db,
        &ctx,
        0x22,
        0x0A,
        "VERTEX_2D",
        ObjectPayload::Slice(Box::new(Vertex2dEntity {
            flags: 0x08,
            point_ocs: [0.0, 0.0, 0.0],
            start_width: 0.0,
            end_width: 0.0,
            bulge: 0.5,
            id: 0,
            tangent_dir: 0.0,
        })),
    );
    push(
        &mut db,
        &ctx,
        0x23,
        0x0A,
        "VERTEX_2D",
        ObjectPayload::Slice(Box::new(Vertex2dEntity {
            flags: 0x08,
            point_ocs: [4.0, 2.0, 0.0],
            start_width: 0.0,
            end_width: 0.0,
            bulge: 0.0,
            id: 0,
            tangent_dir: 0.0,
        })),
    );
    push(
        &mut db,
        &ctx,
        0x24,
        0x0F,
        "POLYLINE_2D",
        ObjectPayload::Slice(Box::new(Polyline2dEntity {
            flags: 0x04,
            curve_type: 5,
            start_width: 0.0,
            end_width: 0.0,
            thickness: 2.0,
            elevation: 1.0,
            extrusion: [0.0, 0.0, 1.0],
            vertices: OwnedVertices::List {
                handles: vec![0x20, 0x21, 0x22, 0x23],
                seqend: 0,
            },
        })),
    );
    // 9. POLYLINE_3D with control frame separated.
    push(
        &mut db,
        &ctx,
        0x25,
        0x0B,
        "VERTEX_3D",
        ObjectPayload::Slice(Box::new(Vertex3dEntity {
            flags: 0,
            point: [0.0, 0.0, 0.0],
        })),
    );
    push(
        &mut db,
        &ctx,
        0x26,
        0x0B,
        "VERTEX_3D",
        ObjectPayload::Slice(Box::new(Vertex3dEntity {
            flags: 0,
            point: [1.0, 2.0, 3.0],
        })),
    );
    push(
        &mut db,
        &ctx,
        0x27,
        0x10,
        "POLYLINE_3D",
        ObjectPayload::Slice(Box::new(Polyline3dEntity {
            curve_type: 0,
            flags: 0,
            vertices: OwnedVertices::List {
                handles: vec![0x25, 0x26],
                seqend: 0,
            },
        })),
    );
    // 10. MLINE & WIPEOUT.
    push(
        &mut db,
        &ctx,
        0x28,
        0x2F,
        "MLINE",
        ObjectPayload::Slice(Box::new(MlineEntity {
            scale: 2.0,
            justification: 0,
            base_point: [0.0, 0.0, 0.0],
            extrusion: [0.0, 0.0, 1.0],
            flags: 1,
            num_lines: 2,
            vertices: vec![
                MlineVertex {
                    point: [0.0, 0.0, 0.0],
                    direction: [1.0, 0.0, 0.0],
                    miter: [0.0, 1.0, 0.0],
                    lines: vec![
                        MlineLineParams {
                            seg_params: vec![0.0, 0.0],
                            area_fill_params: Vec::new(),
                        },
                        MlineLineParams {
                            seg_params: vec![2.0, 0.0, 3.0, 5.0],
                            area_fill_params: Vec::new(),
                        },
                    ],
                },
                MlineVertex {
                    point: [10.0, 0.0, 0.0],
                    direction: [1.0, 0.0, 0.0],
                    miter: [0.0, 1.0, 0.0],
                    lines: vec![
                        MlineLineParams {
                            seg_params: vec![0.0, 0.0],
                            area_fill_params: Vec::new(),
                        },
                        MlineLineParams {
                            seg_params: vec![2.0, 0.0, 3.0, 5.0],
                            area_fill_params: Vec::new(),
                        },
                    ],
                },
            ],
            style_handle: None,
        })),
    );
    push(
        &mut db,
        &ctx,
        0x29,
        501,
        "WIPEOUT",
        ObjectPayload::Slice(Box::new(WipeoutEntity {
            class_version: 0,
            origin: [1.0, 2.0, 0.0],
            uvec: [10.0, 0.0, 0.0],
            vvec: [0.0, 5.0, 0.0],
            image_size: [1.0, 1.0],
            display_props: 7,
            clipping: true,
            brightness: 50,
            contrast: 50,
            fade: 0,
            clip_mode: false,
            clip_boundary_type: 2,
            clip_verts: vec![[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]],
            imagedef_handle: None,
            imagedef_reactor_handle: None,
        })),
    );

    let mut losses = Vec::new();
    let mapped = map_all(
        &db,
        &std::collections::BTreeSet::new(),
        &mut ir,
        1.0,
        &mut losses,
    )
    .unwrap();
    assert_eq!(mapped, 18);
    // Mirrored circle center flips X from +3 to -3 and Z from +1 to -1.
    let mirrored_circle = ir
        .geometry
        .curves
        .iter()
        .find(|c| {
            c.source_object
                .as_ref()
                .is_some_and(|s| s.object_id.as_str() == "h16")
        })
        .expect("mirrored circle");
    if let CurveGeometry::Solved(SolvedCurveGeometry::Circle(cc)) = &mirrored_circle.geometry {
        assert!((cc.center().get().x + 3.0).abs() < 1e-12);
        assert!((cc.center().get().z + 1.0).abs() < 1e-12);
    } else {
        panic!("expected Circle curve");
    }
    // Thickness extrusions produced Plane and Cylinder Sheet bodies.
    let sheet_count = ir
        .geometry
        .bodies
        .iter()
        .filter(|b| b.kind == BodyKind::Sheet)
        .count();
    assert_eq!(sheet_count, 5);
    assert!(ir.geometry.surfaces.iter().any(|s| matches!(
        s.geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_))
    )));
    assert!(ir.geometry.surfaces.iter().any(|s| matches!(
        s.geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
    )));
    // Curve control frame was emitted as a separate wire body.
    assert!(ir
        .geometry
        .bodies
        .iter()
        .any(|b| b.name.as_deref() == Some("control-frame")));
    // Explicit losses emitted for ray, width, fit tolerance, mline fill, wipeout mask.
    for code in [
        DwgLossCode::CurveRayUnbounded,
        DwgLossCode::CurveWidthNotTransferred,
        DwgLossCode::CurveSplineFitToleranceNotReplicated,
        DwgLossCode::MlineFillNotTransferred,
        DwgLossCode::WipeoutMaskNotTransferred,
    ] {
        assert!(losses.iter().any(|n| code.matches(n)), "missing {code:?}");
    }
    assert!(!losses
        .iter()
        .any(|n| DwgLossCode::CurveThicknessNotExtruded.matches(n)));

    assert_valid_ir(&ir);
    ctx.finish_session().unwrap();
}

#[test]
fn maps_mesh_entities_with_invisible_edges_subd_and_fallback() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();
    let (mut db, mut ir) = new_db_and_ir();

    // 3DFACE quad with edge 1 (bit 2) and edge 3 (bit 8) invisible -> 2 visible feature edges.
    push(
        &mut db,
        &ctx,
        0x30,
        0x1C,
        "3DFACE",
        ObjectPayload::Slice(Box::new(Face3dEntity {
            corners: [
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.0],
                [0.0, 1.0, 0.0],
            ],
            invis_flags: 0x0A,
        })),
    );
    // SOLID with bowtie corners and negative thickness prism.
    push(
        &mut db,
        &ctx,
        0x31,
        0x1F,
        "SOLID",
        ObjectPayload::Slice(Box::new(SolidTraceEntity {
            is_trace: false,
            thickness: -2.0,
            elevation: 0.0,
            corners_ocs: [[0.0, 0.0], [2.0, 0.0], [0.0, 2.0], [2.0, 2.0]],
            extrusion: [0.0, 0.0, 1.0],
        })),
    );
    // TRACE triangle (c2 == c3).
    push(
        &mut db,
        &ctx,
        0x32,
        0x20,
        "TRACE",
        ObjectPayload::Slice(Box::new(SolidTraceEntity {
            is_trace: true,
            thickness: 0.0,
            elevation: 1.0,
            corners_ocs: [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [0.0, 1.0]],
            extrusion: [0.0, 0.0, 1.0],
        })),
    );
    // POLYLINE_MESH 2x2 grid.
    for (h, p) in [
        (0x40, [0.0, 0.0, 0.0]),
        (0x41, [1.0, 0.0, 0.0]),
        (0x42, [0.0, 1.0, 0.0]),
        (0x43, [1.0, 1.0, 0.0]),
    ] {
        push(
            &mut db,
            &ctx,
            h,
            0x0C,
            "VERTEX_MESH",
            ObjectPayload::Slice(Box::new(VertexMeshEntity { flags: 0, point: p })),
        );
    }
    push(
        &mut db,
        &ctx,
        0x44,
        0x1E,
        "POLYLINE_MESH",
        ObjectPayload::Slice(Box::new(PolylineMeshEntity {
            flags: 0,
            curve_type: 0,
            num_m: 2,
            num_n: 2,
            m_density: 0,
            n_density: 0,
            vertices: OwnedVertices::List {
                handles: vec![0x40, 0x41, 0x42, 0x43],
                seqend: 0,
            },
        })),
    );
    // POLYLINE_PFACE with negative (invisible) edge index and degenerate face ignored.
    for (h, p) in [
        (0x50, [0.0, 0.0, 0.0]),
        (0x51, [2.0, 0.0, 0.0]),
        (0x52, [2.0, 2.0, 0.0]),
        (0x53, [0.0, 2.0, 0.0]),
    ] {
        push(
            &mut db,
            &ctx,
            h,
            0x0D,
            "VERTEX_PFACE",
            ObjectPayload::Slice(Box::new(VertexPfaceEntity { flags: 0, point: p })),
        );
    }
    push(
        &mut db,
        &ctx,
        0x54,
        0x0E,
        "VERTEX_PFACE_FACE",
        ObjectPayload::Slice(Box::new(VertexPfaceFaceEntity {
            indices: [1, -2, 3, 4],
        })),
    );
    push(
        &mut db,
        &ctx,
        0x55,
        0x0E,
        "VERTEX_PFACE_FACE",
        ObjectPayload::Slice(Box::new(VertexPfaceFaceEntity {
            indices: [1, 1, 2, 0],
        })),
    );
    push(
        &mut db,
        &ctx,
        0x56,
        0x1D,
        "POLYLINE_PFACE",
        ObjectPayload::Slice(Box::new(PolylinePfaceEntity {
            num_verts: 4,
            num_faces: 2,
            vertices: OwnedVertices::List {
                handles: vec![0x50, 0x51, 0x52, 0x53, 0x54, 0x55],
                seqend: 0,
            },
        })),
    );
    // Valid closed unit cube MESH -> SubdSurface (Catmull-Clark).
    push(
        &mut db,
        &ctx,
        0x60,
        502,
        "MESH",
        ObjectPayload::Slice(Box::new(SubdMeshEntity {
            subdiv_level: 1,
            is_watertight: true,
            num_subdiv_vertex: 8,
            vertices: vec![
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 1.0],
                [1.0, 1.0, 1.0],
                [0.0, 1.0, 1.0],
            ],
            faces: vec![
                4, 0, 3, 2, 1, 4, 4, 5, 6, 7, 4, 0, 1, 5, 4, 4, 1, 2, 6, 5, 4, 2, 3, 7, 6, 4, 3, 0,
                4, 7,
            ],
            edges: vec![[0, 1]],
            creases: vec![1.0],
            num_subent_overrides: 1,
        })),
    );
    // Non-manifold MESH (3 faces sharing edge (0,1)) -> Tessellation fallback + loss.
    push(
        &mut db,
        &ctx,
        0x61,
        502,
        "MESH",
        ObjectPayload::Slice(Box::new(SubdMeshEntity {
            subdiv_level: 0,
            is_watertight: false,
            num_subdiv_vertex: 5,
            vertices: vec![
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.5, 1.0, 0.0],
                [0.5, 0.0, 1.0],
                [0.5, -1.0, 0.0],
            ],
            faces: vec![3, 0, 1, 2, 3, 0, 1, 3, 3, 0, 1, 4],
            edges: Vec::new(),
            creases: Vec::new(),
            num_subent_overrides: 0,
        })),
    );

    let mut losses = Vec::new();
    let mapped = map_all(
        &db,
        &std::collections::BTreeSet::new(),
        &mut ir,
        1.0,
        &mut losses,
    )
    .unwrap();
    assert_eq!(mapped, 7);
    assert_eq!(ir.geometry.subds.len(), 1);
    assert_eq!(ir.model.tessellations.len(), 6);
    // 3DFACE retained exactly the 2 visible edges.
    let face3d = ir
        .model
        .tessellations
        .iter()
        .find(|t| {
            t.source_object
                .as_ref()
                .is_some_and(|s| s.object_id.as_str() == "h30")
        })
        .expect("3dface tessellation");
    assert_eq!(face3d.feature_edges().len(), 2);
    // PFACE omitted the negative edge (3 visible edges) and skipped degenerate face.
    let pface = ir
        .model
        .tessellations
        .iter()
        .find(|t| {
            t.source_object
                .as_ref()
                .is_some_and(|s| s.object_id.as_str() == "h56")
        })
        .expect("pface tessellation");
    assert_eq!(pface.feature_edges().len(), 3);
    assert!(losses
        .iter()
        .any(|n| DwgLossCode::MeshSubdFallbackToTessellation.matches(n)));
    assert!(losses
        .iter()
        .any(|n| DwgLossCode::MeshSubentOverridesNotTransferred.matches(n)));

    assert_valid_ir(&ir);
    ctx.finish_session().unwrap();
}

#[test]
fn self_crossing_mesh_faces_are_not_reported_as_bad_indices() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();
    let (mut db, mut ir) = new_db_and_ir();
    let bowtie = [
        [0.0, 0.0, 0.0],
        [4.0, 4.0, 0.0],
        [4.0, 0.0, 0.0],
        [0.0, 2.0, 0.0],
    ];
    for (h, p) in (0x50..).zip(bowtie) {
        push(
            &mut db,
            &ctx,
            h,
            0x0D,
            "VERTEX_PFACE",
            ObjectPayload::Slice(Box::new(VertexPfaceEntity { flags: 0, point: p })),
        );
    }
    push(
        &mut db,
        &ctx,
        0x54,
        0x0E,
        "VERTEX_PFACE_FACE",
        ObjectPayload::Slice(Box::new(VertexPfaceFaceEntity {
            indices: [1, 2, 3, 4],
        })),
    );
    push(
        &mut db,
        &ctx,
        0x56,
        0x1D,
        "POLYLINE_PFACE",
        ObjectPayload::Slice(Box::new(PolylinePfaceEntity {
            num_verts: 4,
            num_faces: 1,
            vertices: OwnedVertices::List {
                handles: vec![0x50, 0x51, 0x52, 0x53, 0x54],
                seqend: 0,
            },
        })),
    );
    // Three faces on the edge (0,1) keep the mesh from being a subdivision cage.
    let mut vertices = bowtie.to_vec();
    vertices.extend([[0.0, 0.0, 1.0], [0.0, 0.0, -1.0]]);
    push(
        &mut db,
        &ctx,
        0x60,
        502,
        "MESH",
        ObjectPayload::Slice(Box::new(SubdMeshEntity {
            subdiv_level: 0,
            is_watertight: false,
            num_subdiv_vertex: 6,
            vertices,
            faces: vec![4, 0, 1, 2, 3, 3, 0, 1, 4, 3, 0, 1, 5],
            edges: Vec::new(),
            creases: Vec::new(),
            num_subent_overrides: 0,
        })),
    );
    let mut losses = Vec::new();
    map_all(
        &db,
        &std::collections::BTreeSet::new(),
        &mut ir,
        1.0,
        &mut losses,
    )
    .unwrap();
    assert!(losses
        .iter()
        .any(|loss| loss.message == "2 polygon(s) have triangles outside their outline"));
    assert!(!losses
        .iter()
        .any(|loss| loss.message.contains("named no vertex")));
}

#[test]
fn maps_hatch_all_edge_types_islands_and_mpolygon() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();
    let (mut db, mut ir) = new_db_and_ir();

    push(
        &mut db,
        &ctx,
        0x70,
        0x4E,
        "HATCH",
        ObjectPayload::Slice(Box::new(HatchEntity {
            gradient: Some(HatchGradient {
                is_gradient_fill: true,
                angle: 0.0,
                shift: 0.0,
                single_color: false,
                tint: 0.0,
                colors: vec![HatchGradientColor {
                    shift_value: 0.0,
                    color: DwgColor::default(),
                }],
                name: "LINEAR".to_owned(),
            }),
            elevation: 0.0,
            extrusion: [0.0, 0.0, -1.0],
            name: "ANSI31".to_owned(),
            is_solid_fill: false,
            is_associative: false,
            paths: vec![
                HatchPath {
                    flags: 1,
                    kind: HatchPathKind::Edges(vec![
                        HatchEdge::Line {
                            start: [0.0, 0.0],
                            end: [10.0, 0.0],
                        },
                        HatchEdge::CircularArc {
                            center: [10.0, 5.0],
                            radius: 5.0,
                            start_angle: -FRAC_PI_2,
                            end_angle: FRAC_PI_2,
                            ccw: true,
                        },
                        HatchEdge::EllipticalArc {
                            center: [5.0, 10.0],
                            major_endpoint: [5.0, 0.0],
                            minor_major_ratio: 0.4,
                            start_param: 0.0,
                            end_param: PI,
                            ccw: false,
                        },
                        HatchEdge::Spline {
                            degree: 3,
                            rational: false,
                            periodic: false,
                            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                            ctrl_pts: vec![[0.0, 10.0], [0.0, 7.0], [0.0, 3.0], [0.0, 0.0]],
                            weights: None,
                            fit_pts: Vec::new(),
                            start_tangent: None,
                            end_tangent: None,
                        },
                    ]),
                    boundary_handles: Vec::new(),
                },
                HatchPath {
                    flags: 16,
                    kind: HatchPathKind::Polyline {
                        has_bulges: true,
                        closed: true,
                        vertices: vec![
                            HatchPolylineVertex {
                                point: [2.0, 2.0],
                                bulge: 0.0,
                            },
                            HatchPolylineVertex {
                                point: [4.0, 2.0],
                                bulge: 0.5,
                            },
                            HatchPolylineVertex {
                                point: [4.0, 4.0],
                                bulge: 0.0,
                            },
                        ],
                    },
                    boundary_handles: Vec::new(),
                },
            ],
            style: 0,
            pattern_type: 1,
            angle: 0.0,
            scale_spacing: 1.0,
            double_flag: false,
            def_lines: vec![HatchDefLine {
                angle: 0.785,
                base_point: [0.0, 0.0],
                offset: [0.0, 1.0],
                dashes: vec![0.5, -0.25],
            }],
            pixel_size: None,
            seeds: vec![[1.0, 1.0]],
        })),
    );
    push(
        &mut db,
        &ctx,
        0x71,
        503,
        "MPOLYGON",
        ObjectPayload::Slice(Box::new(MPolygonEntity {
            class_version: 2,
            gradient: None,
            elevation: 0.0,
            extrusion: [0.0, 0.0, 1.0],
            name: "SOLID".to_owned(),
            is_solid_fill: true,
            loops: vec![MPolygonLoop {
                closed: true,
                has_bulges: false,
                vertices: vec![
                    HatchPolylineVertex {
                        point: [0.0, 0.0],
                        bulge: 0.0,
                    },
                    HatchPolylineVertex {
                        point: [5.0, 0.0],
                        bulge: 0.0,
                    },
                    HatchPolylineVertex {
                        point: [5.0, 5.0],
                        bulge: 0.0,
                    },
                ],
            }],
            pattern_type: 1,
            angle: 0.0,
            scale_spacing: 1.0,
            double_flag: false,
            def_lines: Vec::new(),
            pattern_color: DwgColor::default(),
            offset_vector: [0.0, 0.0],
            degenerate_loops: Vec::new(),
        })),
    );

    let mut losses = Vec::new();
    let mapped = map_all(
        &db,
        &std::collections::BTreeSet::new(),
        &mut ir,
        1.0,
        &mut losses,
    )
    .unwrap();
    assert_eq!(mapped, 2);
    assert_eq!(ir.geometry.bodies.len(), 3);
    assert!(losses
        .iter()
        .any(|n| DwgLossCode::HatchFillNotTransferred.matches(n)));
    assert_valid_ir(&ir);
    ctx.finish_session().unwrap();
}

#[test]
fn xline_emits_unbounded_loss() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let (mut db, mut ir) = new_db_and_ir();
    db.push_object(
        &ctx,
        entity_record(
            0x8C,
            0x15,
            "XLINE",
            ObjectPayload::Slice(Box::new(XlineEntity {
                origin: [1.0, 2.0, 3.0],
                direction: [1.0, 0.0, 0.0],
            })),
        ),
    )
    .unwrap();
    let mut losses = Vec::new();
    let mapped = map_all(
        &db,
        &std::collections::BTreeSet::new(),
        &mut ir,
        1.0,
        &mut losses,
    )
    .unwrap();
    assert_eq!(mapped, 1);
    assert!(losses
        .iter()
        .any(|n| DwgLossCode::CurveXlineUnbounded.matches(n)));
    assert_valid_ir(&ir);
    ctx.finish_session().unwrap();
}
