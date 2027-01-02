// SPDX-License-Identifier: Apache-2.0
//! Focused tests for solid/region/surface mapping, unit scaling, transforms,
//! multi-lump bodies, wires, empty solids, block ownership, and loss codes.

use std::collections::BTreeSet;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::{CadIr, ExternalDocument};

use super::history::{SolidHistoryData, SolidHistoryKind};
use super::map_solids;
use super::parser::{AcisPayload, SolidEntityData, SolidEntityKind};
use crate::dialect::DwgVersion;
use crate::ids::{self, ObjectKey};
use crate::loss::DwgLossCode;
use crate::model::{BlockHeaderEntry, DwgDatabase, ObjectPayload, ObjectRecord};
use crate::record::{CommonData, CommonEntityData, CommonObjectData};
use cadmpeg_asm::brep::unit_scale::{scale_asm_brep, ScaleOutcome};

fn disk_region_sat(header_lines: &str, radius: f64, with_transform: bool) -> Vec<u8> {
    let body_xf = if with_transform { "$11" } else { "$-1" };
    let xf_line = if with_transform {
        "transform $-1 1 0 0 0 1 0 0 0 1 10 20 30 1 no_rotate no_reflect no_shear #\n"
    } else {
        ""
    };
    format!(
        "{header_lines}\
body $-1 $1 $-1 {body_xf} #\n\
lump $-1 $-1 $2 $0 #\n\
shell $-1 $-1 $-1 $3 $-1 $1 #\n\
face $-1 $-1 $4 $2 $-1 $5 forward double out #\n\
loop $-1 $-1 $6 $3 #\n\
plane-surface $-1 0 0 0 0 0 1 1 0 0 forward_v I I I I #\n\
coedge $-1 $6 $6 $-1 $7 forward $4 $-1 #\n\
edge $-1 $8 $8 $6 $9 forward #\n\
vertex $-1 $7 $10 #\n\
ellipse-curve $-1 0 0 0 0 0 1 {radius} 0 0 1 I I #\n\
point $-1 {radius} 0 0 #\n\
{xf_line}End-of-ACIS-data\n"
    )
    .into_bytes()
}

fn disk_region_sat_106(radius: f64) -> Vec<u8> {
    format!(
        "106 0 1 0\n\
body $-1 $1 $-1 $-1 #\n\
lump $-1 $-1 $2 $0 #\n\
shell $-1 $-1 $-1 $3 $1 #\n\
face $-1 $-1 $4 $2 $-1 $5 0 1 0 #\n\
loop $-1 $-1 $6 $3 #\n\
plane-surface $-1 0 0 0 0 0 1 1 0 0 0 0 0 0 0 #\n\
coedge $-1 $6 $6 $-1 $7 0 $4 $-1 #\n\
edge $-1 $8 $8 $6 $9 0 #\n\
vertex $-1 $7 $10 #\n\
ellipse-curve $-1 0 0 0 0 0 1 {radius} 0 0 1 0 0 #\n\
point $-1 {radius} 0 0 #\n\
End-of-ACIS-data\n"
    )
    .into_bytes()
}

fn two_lump_region_sat() -> Vec<u8> {
    b"400 0 1 0\n1 T 4 ACIS 1 D\n1 1e-6 1e-10\n\
body $-1 $1 $-1 $-1 #\n\
lump $-1 $7 $2 $0 #\n\
shell $-1 $-1 $-1 $3 $-1 $1 #\n\
face $-1 $-1 $4 $2 $-1 $5 forward single #\n\
loop $-1 $-1 $6 $3 #\n\
plane-surface $-1 0 0 0 0 0 1 1 0 0 forward_v I I I I #\n\
coedge $-1 $6 $6 $-1 $12 forward $4 $-1 #\n\
lump $-1 $-1 $8 $0 #\n\
shell $-1 $-1 $-1 $9 $-1 $7 #\n\
face $-1 $-1 $10 $8 $-1 $11 forward single #\n\
loop $-1 $-1 $13 $9 #\n\
plane-surface $-1 0 0 5 0 0 1 1 0 0 forward_v I I I I #\n\
edge $-1 $14 $14 $6 $15 forward #\n\
coedge $-1 $13 $13 $-1 $16 forward $10 $-1 #\n\
vertex $-1 $12 $17 #\n\
ellipse-curve $-1 0 0 0 0 0 1 4 0 0 1 I I #\n\
edge $-1 $18 $18 $13 $19 forward #\n\
point $-1 4 0 0 #\n\
vertex $-1 $16 $20 #\n\
ellipse-curve $-1 0 0 5 0 0 1 2 0 0 1 I I #\n\
point $-1 2 0 5 #\n\
End-of-ACIS-data\n"
        .to_vec()
}

fn wire_body_sat() -> Vec<u8> {
    b"23200 0 1 0\n14 cadmpeg-tests 4 ACIS 0\n1 1e-6 1e-10\n\
body $-1 -1 $-1 $1 $-1 $-1 #\n\
lump $-1 -1 $-1 $-1 $2 $0 #\n\
shell $-1 -1 $-1 $-1 $-1 $-1 $3 $1 #\n\
wire $-1 -1 $-1 $-1 $4 $2 $-1 #\n\
coedge $-1 -1 $-1 $4 $4 $-1 $5 forward $3 0 $-1 #\n\
edge $-1 -1 $-1 $6 0 $7 10 $4 $8 forward @7 unknown #\n\
vertex $-1 -1 $-1 $5 0 $9 #\n\
vertex $-1 -1 $-1 $5 0 $10 #\n\
straight-curve $-1 -1 $-1 0 0 0 1 0 0 I I #\n\
point $-1 -1 $-1 0 0 0 #\n\
point $-1 -1 $-1 10 0 0 #\n\
End-of-ASM-data\n"
        .to_vec()
}

fn make_solid_record(
    handle: u64,
    owner: Option<u64>,
    kind: SolidEntityKind,
    acis: AcisPayload,
) -> ObjectRecord {
    ObjectRecord {
        key: ObjectKey::Handle(handle),
        handle,
        type_code: match kind {
            SolidEntityKind::Region => 0x25,
            SolidEntityKind::Body => 0x27,
            _ => 0x26,
        },
        is_entity: true,
        common: CommonData::Entity(Box::new(CommonEntityData {
            handle,
            owner,
            ..CommonEntityData::default()
        })),
        payload: ObjectPayload::Slice(Box::new(SolidEntityData {
            handle,
            kind,
            owner_handle: owner,
            acis,
            surface_tail_unparsed: false,
        })),
        unconsumed_bits: 0,
    }
}

fn make_history_record(handle: u64, kind: SolidHistoryKind) -> ObjectRecord {
    ObjectRecord {
        key: ObjectKey::Handle(handle),
        handle,
        type_code: 501,
        is_entity: false,
        common: CommonData::Object(Box::new(CommonObjectData {
            handle,
            ..CommonObjectData::default()
        })),
        payload: ObjectPayload::Slice(Box::new(SolidHistoryData { kind })),
        unconsumed_bits: 0,
    }
}

fn base_ir() -> CadIr {
    let mut ir = CadIr::empty();
    ir.model.product_definitions.push(ProductDefinition::root(
        ids::root_definition_id(),
        ExternalDocument::default(),
    ));
    ir
}

#[test]
fn decodes_regions_units_transforms_multilump_wires_and_ownership_once() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();

    let mut db = DwgDatabase::new(DwgVersion::Ac1015, 30);
    db.header.insunits = Some(1); // inches (25.4 mm)
    db.header.block_record_mspace = Some(0x10);

    // Block header 0x20 representing a named component block.
    db.push_object(
        &ctx,
        ObjectRecord {
            key: ObjectKey::Handle(0x20),
            handle: 0x20,
            type_code: 0x31,
            is_entity: false,
            common: CommonData::Object(Box::new(CommonObjectData {
                handle: 0x20,
                ..CommonObjectData::default()
            })),
            payload: ObjectPayload::BlockHeader(Box::new(BlockHeaderEntry {
                key: Some(ObjectKey::Handle(0x20)),
                name: "PartBlock".to_owned(),
                ..BlockHeaderEntry::default()
            })),
            unconsumed_bits: 0,
        },
    )
    .unwrap();

    // 1. Inch SAT 400 planar REGION in model space with transform (10, 20, 30) in -> (254, 508, 762) mm.
    db.push_object(
        &ctx,
        make_solid_record(
            0x100,
            Some(0x10),
            SolidEntityKind::Region,
            AcisPayload::SatV1(disk_region_sat(
                "400 0 1 0\n1 T 4 ACIS 1 D\n25.4 1e-6 1e-10\n",
                5.0,
                true,
            )),
        ),
    )
    .unwrap();

    // 2. Unitless SAT 106 planar REGION in PartBlock (uses INSUNITS = 1 -> 25.4 mm).
    db.push_object(
        &ctx,
        make_solid_record(
            0x101,
            Some(0x20),
            SolidEntityKind::Region,
            AcisPayload::SatV1(disk_region_sat_106(2.0)),
        ),
    )
    .unwrap();

    // 3. Multi-lump region (2 regions in 1 body).
    db.push_object(
        &ctx,
        make_solid_record(
            0x102,
            Some(0x10),
            SolidEntityKind::Region,
            AcisPayload::SatV1(two_lump_region_sat()),
        ),
    )
    .unwrap();

    // 4. Wire body.
    db.push_object(
        &ctx,
        make_solid_record(
            0x103,
            Some(0x10),
            SolidEntityKind::Body,
            AcisPayload::SatV1(wire_body_sat()),
        ),
    )
    .unwrap();

    // 5. Empty solid + malformed solid + history + assoc surface.
    db.push_object(
        &ctx,
        make_solid_record(
            0x104,
            Some(0x10),
            SolidEntityKind::Solid3d,
            AcisPayload::Empty,
        ),
    )
    .unwrap();
    db.push_object(
        &ctx,
        make_solid_record(
            0x105,
            Some(0x10),
            SolidEntityKind::Solid3d,
            AcisPayload::SatV1(b"not valid sat".to_vec()),
        ),
    )
    .unwrap();
    db.push_object(&ctx, make_history_record(0x200, SolidHistoryKind::Box))
        .unwrap();
    db.push_object(
        &ctx,
        make_history_record(0x201, SolidHistoryKind::AssocPlaneSurface),
    )
    .unwrap();

    let mut ir = base_ir();
    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    let stats = map_solids(
        &ctx,
        &mut ir,
        &db,
        None,
        &std::collections::BTreeSet::new(),
        &mut losses,
        &mut given_up,
    )
    .unwrap();

    assert_eq!(stats.entities_seen, 6);
    assert_eq!(stats.bodies_emitted, 4);
    assert_eq!(stats.regions_emitted, 3);
    assert_eq!(stats.wire_bodies, 1);
    assert_eq!(stats.empty_entities, 1);
    assert_eq!(stats.failed_entities, 1);
    assert_eq!(stats.history_records, 1);
    assert_eq!(stats.assoc_surface_records, 1);

    // Every emitted body is owned once across all product definitions.
    let all_owned: Vec<&str> = ir
        .model
        .product_definitions
        .iter()
        .flat_map(|pd| pd.bodies.iter().map(cadmpeg_ir::ids::BodyId::as_str))
        .collect();
    let unique_count = {
        let mut s = all_owned.clone();
        s.sort_unstable();
        s.dedup();
        s.len()
    };
    assert_eq!(all_owned.len(), 4);
    assert_eq!(unique_count, 4);

    let root_pd = ir
        .model
        .product_definitions
        .iter()
        .find(|pd| pd.id == ids::root_definition_id())
        .unwrap();
    let block_pd = ir
        .model
        .product_definitions
        .iter()
        .find(|pd| pd.id == ids::block_definition_id(ObjectKey::Handle(0x20)))
        .unwrap();
    assert_eq!(root_pd.bodies.len(), 3);
    assert_eq!(block_pd.bodies.len(), 1);

    // Check transform translation on h100 (inches -> mm: 10, 20, 30 * 25.4).
    let b100 = ir
        .geometry
        .bodies
        .iter()
        .find(|b| b.id.as_str().contains("brep/h100/"))
        .unwrap();
    assert_eq!(b100.kind, BodyKind::Sheet);
    let xf = b100.transform.as_ref().unwrap();
    let t = xf.translation().get();
    assert!((t.x - 254.0).abs() < 1e-6);
    assert!((t.y - 508.0).abs() < 1e-6);
    assert!((t.z - 762.0).abs() < 1e-6);

    // Check multi-lump body h102 has 2 regions.
    let b102 = ir
        .geometry
        .bodies
        .iter()
        .find(|b| b.id.as_str().contains("brep/h102/"))
        .unwrap();
    let regions_102 = ir
        .geometry
        .regions
        .iter()
        .filter(|r| r.body == b102.id)
        .count();
    assert_eq!(regions_102, 2);

    // Check wire body h103 is classified as BodyKind::Wire.
    let b103 = ir
        .geometry
        .bodies
        .iter()
        .find(|b| b.id.as_str().contains("brep/h103/"))
        .unwrap();
    assert_eq!(b103.kind, BodyKind::Wire);

    // Verify expected loss codes were emitted.
    assert!(losses.iter().any(|n| DwgLossCode::SolidEmpty.matches(n)));
    assert!(losses
        .iter()
        .any(|n| DwgLossCode::AcisDecodeFailed.matches(n)));
    assert!(losses
        .iter()
        .any(|n| DwgLossCode::SolidHistoryNotTransferred.matches(n)));
    assert!(losses
        .iter()
        .any(|n| DwgLossCode::AssocSurfaceNotTransferred.matches(n)));

    ir.finalize();
    let report = cadmpeg_check::validate::validate_neutral(&ir).unwrap();
    assert_eq!(
        report.error_count(),
        0,
        "check findings: {:?}",
        report.findings
    );

    ctx.finish_session().unwrap();
}
#[test]
fn scale_asm_brep_rescales_line_ranges_points_and_transforms() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();
    let bytes = wire_body_sat();
    let stream = cadmpeg_asm::sat::parse(&ctx, &bytes).unwrap();
    let hdr = stream.header.as_kernel_header();
    let mut brep = cadmpeg_asm::brep::decode_with_header(
        &ctx,
        &stream.records,
        &bytes,
        Some(&hdr),
        "stream",
        cadmpeg_asm::asm_format!("dwg"),
        cadmpeg_asm::brep::DecodePurpose::Neutral,
    )
    .unwrap();
    let outcome = scale_asm_brep(&ctx, &mut brep, 0.1).unwrap();
    assert_eq!(outcome, ScaleOutcome::Scaled);
    // Original wire edge ran from 0..10 mm; scaled by 0.1 -> 0..1 mm.
    let end_pt = brep
        .points
        .iter()
        .map(|p| p.position().get().x)
        .fold(f64::NEG_INFINITY, f64::max);
    assert!((end_pt - 1.0).abs() < 1e-9, "end_pt={end_pt}");
    let range = brep.edges[0].param_range().unwrap().get();
    assert!((range[1] - 1.0).abs() < 1e-9, "range={range:?}");
    ctx.finish_session().unwrap();
}
#[test]
fn scale_asm_brep_scales_cylinder_cone_and_procedural_pcurves_and_matches_3d_edges() {
    use cadmpeg_ir::eval::decode::{curve_point, pcurve_uv, surface_point};
    use cadmpeg_ir::geometry::analytic::{ConeSurface, CylinderSurface, LineCurve, PlaneSurface};
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
    use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs};
    use cadmpeg_ir::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
    use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
        SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{
        CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, ProceduralCurveId, ShellId,
        SurfaceId, VertexId,
    };
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_ir::scalar::{DirectedParameterRange, ParameterInterval};
    use cadmpeg_ir::topology::{
        Coedge, CoedgeUseCurve, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
        LoopRing, PcurveUse, Point, Sense, Vertex,
    };

    let build_brep = |unit: f64| -> cadmpeg_asm::brep::AsmBrep {
        let mut brep = cadmpeg_asm::brep::AsmBrep::default();
        let cyl_id = SurfaceId::mint("dwg:test:surface#cyl").unwrap();
        let cone_id = SurfaceId::mint("dwg:test:surface#cone").unwrap();
        let plane_id = SurfaceId::mint("dwg:test:surface#plane").unwrap();
        brep.surfaces.push(Surface::new(
            cyl_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                CylinderSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    2.0 * unit,
                )
                .unwrap(),
            )),
        ));
        brep.surfaces.push(Surface::new(
            cone_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
                ConeSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    2.0 * unit,
                    1.0,
                    0.25,
                )
                .unwrap(),
            )),
        ));
        brep.surfaces.push(Surface::new(
            plane_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(5.0 * unit, 0.0, 0.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                )
                .unwrap(),
            )),
        ));

        let line_id = CurveId::mint("dwg:test:curve#line").unwrap();
        let proc_curve_id = CurveId::mint("dwg:test:curve#proc").unwrap();
        let proc_def_id = ProceduralCurveId::mint("dwg:test:proccurve#proc").unwrap();
        brep.curves.push(Curve::new(
            line_id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                LineCurve::try_new(
                    Point3::new(5.0 * unit, 0.0, 1.0 * unit),
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .unwrap(),
            )),
        ));
        brep.curves.push(Curve::new(
            proc_curve_id.clone(),
            CurveGeometry::Procedural {
                construction: proc_def_id.clone(),
                cache: Some(SolvedCurveGeometry::Line(
                    LineCurve::try_new(
                        Point3::new(5.0 * unit, 0.0, 2.0 * unit),
                        Vector3::new(0.0, 0.0, 1.0),
                    )
                    .unwrap(),
                )),
            },
        ));
        let inline_pc = PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![Point2::new(0.0, 2.0 * unit), Point2::new(0.0, 4.0 * unit)],
                None,
                false,
            )
            .unwrap(),
        };
        let proc_ctx = IntcurveSupportContext::without_discontinuities(
            [
                IntcurveSupportSide {
                    surface: Some(plane_id.clone()),
                    pcurve: Some(SupportPcurve::new(
                        inline_pc,
                        Some(DirectedParameterRange::new([0.0, 1.0]).unwrap()),
                    )),
                    ..IntcurveSupportSide::new()
                },
                IntcurveSupportSide::new(),
            ],
            [0.0, 1.0],
        )
        .unwrap();
        brep.procedural_curves.push((
            proc_curve_id.clone(),
            ProceduralCurve::new(
                proc_def_id,
                ProceduralCurveDefinition::SurfaceCurve {
                    family: SurfaceCurveFamily::Parametric {
                        context: proc_ctx,
                        tail: None,
                    },
                    fit_tolerance: Some(FitTolerance::try_new(0.01 * unit).unwrap()),
                },
            ),
        ));

        let cyl_pc_id = PcurveId::mint("dwg:test:pcurve#cyl").unwrap();
        let cone_pc_id = PcurveId::mint("dwg:test:pcurve#cone").unwrap();
        let mut cyl_meta = PcurveMetadata::default();
        if let PcurveMetadata::General { form } = &mut cyl_meta {
            form.uv_offset =
                Some(cadmpeg_ir::scalar::FiniteVector::new([0.0, 0.5 * unit]).unwrap());
            form.set_fit_tolerance(Some(FitTolerance::try_new(0.02 * unit).unwrap()));
        }
        brep.pcurves.push(Pcurve {
            id: cyl_pc_id.clone(),
            geometry: PcurveGeometry::Nurbs {
                nurbs: PcurveNurbs::from_lanes(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    vec![Point2::new(0.25, 1.0 * unit), Point2::new(1.25, 3.0 * unit)],
                    None,
                    false,
                )
                .unwrap(),
            },
            metadata: cyl_meta,
        });
        brep.pcurves.push(Pcurve {
            id: cone_pc_id.clone(),
            geometry: PcurveGeometry::Nurbs {
                nurbs: PcurveNurbs::from_lanes(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    vec![Point2::new(0.5, 0.5 * unit), Point2::new(1.0, 2.5 * unit)],
                    None,
                    false,
                )
                .unwrap(),
            },
            metadata: PcurveMetadata::default(),
        });

        let p0 = PointId::mint("dwg:test:point#0").unwrap();
        let v0 = VertexId::mint("dwg:test:vertex#0").unwrap();
        let e0 = EdgeId::mint("dwg:test:edge#0").unwrap();
        brep.points.push(Point::new(
            p0.clone(),
            cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(5.0 * unit, 0.0, 1.0 * unit))
                .unwrap(),
            None,
        ));
        brep.vertices.push(Vertex::new(v0.clone(), p0));
        brep.edges.push(Edge {
            ends: Some(EdgeEnds {
                start: v0.clone(),
                end: v0,
            }),
            ..Edge::new(
                e0.clone(),
                EdgeCarrier::Bounded(
                    line_id.clone(),
                    ParameterInterval::new([0.0, 2.0 * unit]).unwrap(),
                ),
            )
        });

        for (tag, sid, pc_id, uc) in [
            ("cyl", cyl_id, cyl_pc_id, Some((line_id, [0.0, 2.0 * unit]))),
            ("cone", cone_id, cone_pc_id, None),
        ] {
            let sid_shell = ShellId::mint("dwg:test:shell#0").unwrap();
            let fid = FaceId::mint(format!("dwg:test:face#{tag}")).unwrap();
            let lid = LoopId::mint(format!("dwg:test:loop#{tag}")).unwrap();
            let ceid = CoedgeId::mint(format!("dwg:test:coedge#{tag}")).unwrap();
            brep.faces.push(Face {
                tolerance: Some(cadmpeg_ir::scalar::PositiveLength::new(0.05 * unit).unwrap()),
                ..Face::new(
                    fid.clone(),
                    sid_shell,
                    sid,
                    Sense::Forward,
                    FaceLoops::unspecified(vec![lid.clone()]),
                )
            });
            brep.loops.push(Loop {
                id: lid.clone(),
                face: fid,
                boundary: LoopBoundary::Ring(LoopRing::single(ceid.clone())),
            });
            brep.coedges.push(Coedge {
                pcurves: vec![PcurveUse::new(pc_id)],
                use_curve: uc.map(|(curve, r)| CoedgeUseCurve {
                    curve,
                    parameter_range: ParameterInterval::new(r).unwrap(),
                }),
                ..Coedge::new(ceid.clone(), lid, e0.clone(), ceid, Sense::Forward)
            });
        }
        brep
    };

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();

    // Scale an inch-authored B-rep (unit=10 -> 10 mm) by 2.54 and compare to the
    // directly authored 25.4 mm equivalent.
    let mut scaled_inch = build_brep(10.0);
    let expected_mm = build_brep(25.4);
    let outcome = scale_asm_brep(&ctx, &mut scaled_inch, 2.54).unwrap();
    assert_eq!(outcome, ScaleOutcome::Scaled);

    // Cylinder and cone pcurves preserve angle `u` and scale axial `v` by 2.54.
    for i in 0..2 {
        let s_a = &scaled_inch.surfaces[i].geometry;
        let s_b = &expected_mm.surfaces[i].geometry;
        let pc_a = &scaled_inch.pcurves[i].geometry;
        let pc_b = &expected_mm.pcurves[i].geometry;
        for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let uv_a = pcurve_uv(&ctx, pc_a, t).unwrap().get();
            let uv_b = pcurve_uv(&ctx, pc_b, t).unwrap().get();
            assert!((uv_a.u - uv_b.u).abs() < 1e-12, "i={i} t={t} u mismatch");
            assert!((uv_a.v - uv_b.v).abs() < 1e-12, "i={i} t={t} v mismatch");
            let p_a = surface_point(&ctx, s_a, uv_a.u, uv_a.v).unwrap().get();
            let p_b = surface_point(&ctx, s_b, uv_b.u, uv_b.v).unwrap().get();
            assert!(cadmpeg_ir::math::Point3::distance(p_a, p_b) < 1e-11);
        }
    }
    let cyl_off = scaled_inch.pcurves[0].uv_offset().unwrap().get();
    assert!((cyl_off[0] - 0.0).abs() < 1e-12);
    assert!((cyl_off[1] - 0.5 * 25.4).abs() < 1e-12);
    assert!((scaled_inch.pcurves[0].fit_tolerance().unwrap().get() - 0.02 * 25.4).abs() < 1e-12);

    // Inline pcurve inside `SurfaceCurve::Parametric` lands on its 3D edge curve.
    let ProceduralCurveDefinition::SurfaceCurve { family, .. } =
        scaled_inch.procedural_curves[0].1.definition()
    else {
        panic!("expected SurfaceCurve");
    };
    let inline_pc = &family.context().sides()[0]
        .pcurve
        .as_ref()
        .unwrap()
        .geometry;
    let plane_surf = &scaled_inch.surfaces[2].geometry;
    let proc_3d = &scaled_inch.curves[1].geometry;
    for t in [0.0, 0.5, 1.0] {
        let uv = pcurve_uv(&ctx, inline_pc, t).unwrap().get();
        let on_surf = surface_point(&ctx, plane_surf, uv.u, uv.v).unwrap().get();
        let on_curve = curve_point(&ctx, proc_3d, t * 2.0 * 25.4).unwrap().get();
        assert!(cadmpeg_ir::math::Point3::distance(on_surf, on_curve) < 1e-11);
    }
    assert!(
        (scaled_inch.procedural_curves[0]
            .1
            .cache_fit_tolerance()
            .unwrap()
            .get()
            - 0.01 * 25.4)
            .abs()
            < 1e-12
    );

    // Face tolerance and line `use_curve` parameter range are scaled.
    assert!((scaled_inch.faces[0].tolerance.unwrap().get() - 0.05 * 25.4).abs() < 1e-12);
    let uc_range = scaled_inch.coedges[0]
        .use_curve
        .as_ref()
        .unwrap()
        .parameter_range
        .endpoints();
    assert!((uc_range[1] - 2.0 * 25.4).abs() < 1e-12);

    // Unknown procedural curves keep scaling honest by returning `Partial` while
    // still scaling their cache fit tolerance.
    let mut partial_brep = build_brep(10.0);
    partial_brep.procedural_curves[0]
        .1
        .replace_definition(ProceduralCurveDefinition::Unknown {
            native_kind: Some("unmodeled".to_owned()),
            record: None,
            cache: Some(cadmpeg_ir::geometry::legacy_cache::LegacyCache::try_new(0.1).unwrap()),
        });
    let partial_outcome = scale_asm_brep(&ctx, &mut partial_brep, 2.54).unwrap();
    assert_eq!(partial_outcome, ScaleOutcome::Partial);
    assert!(
        (partial_brep.procedural_curves[0]
            .1
            .cache_fit_tolerance()
            .unwrap()
            .get()
            - 0.254)
            .abs()
            < 1e-12
    );

    ctx.finish_session().unwrap();
}

#[test]
fn omits_contradictory_plane_pcurves_and_keeps_valid_pcurves_and_3d_edges() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();

    // Planar rectangle on X=18 with N=(-1,0,0), U=(0,0,-1), V=(0,-1,0) and
    // vertices (0,0), (18,0), (18,11), (0,11) in plane coordinates:
    // - coedge 6 (v0->v1): valid exppc (0,0)->(18,0)
    // - coedge 8 (v1->v2): wrong-length exppc (18,-1495)->(18,-1417), 78 mm for an 11 mm edge
    // - coedge 10 (v2->v3, reversed): shifted exppc (9,12)->(-9,12), off by (9,-1)
    // - coedge 12 (v3->v0, reversed): valid exppc (0,11)->(0,0)
    let sat = b"106 26 1 0\n\
body $-1 $1 $-1 $-1 #\n\
lump $-1 $-1 $2 $0 #\n\
shell $-1 $-1 $-1 $3 $1 #\n\
face $-1 $-1 $4 $2 $-1 $5 0 0 #\n\
loop $-1 $-1 $6 $3 #\n\
plane-surface $-1 18 127 0 -1 0 0 0 0 -1 0 0 0 0 0 #\n\
coedge $-1 $8 $12 $-1 $14 0 $4 $7 #\n\
pcurve $-1 0 0 { exppc nubs 1 open 2 0 1 18 1 0 0 18 0 0 plane 18 127 0 -1 0 0 0 0 -1 0 0 0 0 0 } 0 0 #\n\
coedge $-1 $10 $6 $-1 $16 0 $4 $9 #\n\
pcurve $-1 0 0 { exppc nubs 1 open 2 -1495 1 -1417 1 18 -1495 18 -1417 0 plane 18 127 0 -1 0 0 0 0 -1 0 0 0 0 0 } 0 0 #\n\
coedge $-1 $12 $8 $-1 $18 1 $4 $11 #\n\
pcurve $-1 0 0 { exppc nurbs 1 open 2 -18 1 0 1 9 12 1 -9 12 1 0 plane 18 127 0 -1 0 0 0 0 -1 0 0 0 0 0 } 0 0 #\n\
coedge $-1 $6 $10 $-1 $20 1 $4 $13 #\n\
pcurve $-1 0 0 { exppc nubs 1 open 2 1417 1 1428 1 0 11 0 0 0 plane 18 127 0 -1 0 0 0 0 -1 0 0 0 0 0 } 0 0 #\n\
edge $-1 $22 $23 $6 $15 0 #\n\
intcurve-curve $-1 0 { exactcur nubs 1 open 2 0 1 18 1 18 127 0 18 127 -18 0 null_surface null_surface nullbs nullbs } 1 0 1 18 #\n\
edge $-1 $23 $24 $8 $17 0 #\n\
intcurve-curve $-1 0 { exactcur nubs 1 open 2 -1495 1 -1417 1 18 127 -18 18 116 -18 0 null_surface null_surface nullbs nullbs } 1 -1495 1 -1417 #\n\
edge $-1 $25 $24 $10 $19 0 #\n\
intcurve-curve $-1 0 { exactcur nubs 1 open 2 0 1 18 1 18 116 0 18 116 -18 0 null_surface null_surface nullbs nullbs } 1 0 1 18 #\n\
edge $-1 $22 $25 $12 $21 0 #\n\
intcurve-curve $-1 0 { exactcur nubs 1 open 2 -1428 1 -1417 1 18 127 0 18 116 0 0 null_surface null_surface nullbs nullbs } 1 -1428 1 -1417 #\n\
vertex $-1 $14 $26 #\n\
vertex $-1 $14 $27 #\n\
vertex $-1 $16 $28 #\n\
vertex $-1 $18 $29 #\n\
point $-1 18 127 0 #\n\
point $-1 18 127 -18 #\n\
point $-1 18 116 -18 #\n\
point $-1 18 116 0 #\n\
End-of-ACIS-data\n"
        .to_vec();

    let mut db = DwgDatabase::new(DwgVersion::Ac1014, 30);
    db.header.insunits = Some(4); // millimetres
    db.header.block_record_mspace = Some(0x10);
    db.push_object(
        &ctx,
        make_solid_record(
            0x200,
            Some(0x10),
            SolidEntityKind::Solid3d,
            AcisPayload::SatV1(sat),
        ),
    )
    .unwrap();

    let mut ir = base_ir();
    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    let display_only = BTreeSet::new();
    let stats = map_solids(
        &ctx,
        &mut ir,
        &db,
        None,
        &display_only,
        &mut losses,
        &mut given_up,
    )
    .unwrap();
    assert_eq!(stats.bodies_emitted, 1);
    assert_eq!(ir.geometry.edges.len(), 4);
    assert_eq!(ir.geometry.curves.len(), 4);
    assert!(ir.geometry.edges.iter().all(|edge| edge.curve().is_some()));
    assert_eq!(ir.geometry.pcurves.len(), 2);
    assert_eq!(
        ir.geometry
            .coedges
            .iter()
            .filter(|coedge| coedge.pcurves.is_empty())
            .count(),
        2
    );

    let omitted = losses
        .iter()
        .find(|note| {
            DwgLossCode::AcisDecodePartial.matches(note) && note.message.contains("omitted")
        })
        .expect("partial loss for omitted contradictory pcurves");
    assert!(omitted.message.contains("0x200"), "{}", omitted.message);
    assert!(
        omitted
            .message
            .contains("omitted 2 coedge pcurve use(s) (2 pcurve carrier(s))"),
        "{}",
        omitted.message
    );

    ir.finalize();
    let report = cadmpeg_check::validate::validate_neutral(&ir).unwrap();
    assert!(
        report.findings.is_empty(),
        "expected clean neutral validation, got: {:?}",
        report.findings
    );

    ctx.finish_session().unwrap();
}

#[test]
fn omits_only_failing_use_of_a_shared_pcurve_and_keeps_carrier() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();

    // Two coedges share pcurve $7 on X=0 plane: coedge $6 matches (0,0,0)->(0,10,0);
    // coedge $8 sits at (0,0,5)->(0,10,5), so only coedge $8 misses and $7 stays alive.
    let sat = b"106 16 1 0\n\
body $-1 $1 $-1 $-1 #\n\
lump $-1 $-1 $2 $0 #\n\
shell $-1 $-1 $-1 $3 $1 #\n\
face $-1 $-1 $4 $2 $-1 $5 0 0 #\n\
loop $-1 $-1 $6 $3 #\n\
plane-surface $-1 0 0 0 1 0 0 0 1 0 0 0 0 0 0 #\n\
coedge $-1 $8 $8 $-1 $9 0 $4 $7 #\n\
pcurve $-1 0 0 { exppc nubs 1 open 2 0 1 10 1 0 0 10 0 0 plane 0 0 0 1 0 0 0 1 0 0 0 0 0 0 } 0 0 #\n\
coedge $-1 $6 $6 $-1 $11 0 $4 $7 #\n\
edge $-1 $13 $14 $6 $10 0 #\n\
intcurve-curve $-1 0 { exactcur nubs 1 open 2 0 1 10 1 0 0 0 0 10 0 0 null_surface null_surface nullbs nullbs } 1 0 1 10 #\n\
edge $-1 $15 $16 $8 $12 0 #\n\
intcurve-curve $-1 0 { exactcur nubs 1 open 2 0 1 10 1 0 0 5 0 10 5 0 null_surface null_surface nullbs nullbs } 1 0 1 10 #\n\
vertex $-1 $9 $17 #\n\
vertex $-1 $9 $18 #\n\
vertex $-1 $11 $19 #\n\
vertex $-1 $11 $20 #\n\
point $-1 0 0 0 #\n\
point $-1 0 10 0 #\n\
point $-1 0 0 5 #\n\
point $-1 0 10 5 #\n\
End-of-ACIS-data\n"
        .to_vec();

    let mut db = DwgDatabase::new(DwgVersion::Ac1014, 30);
    db.header.insunits = Some(4);
    db.header.block_record_mspace = Some(0x10);
    db.push_object(
        &ctx,
        make_solid_record(
            0x201,
            Some(0x10),
            SolidEntityKind::Solid3d,
            AcisPayload::SatV1(sat),
        ),
    )
    .unwrap();

    let mut ir = base_ir();
    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    let display_only = BTreeSet::new();
    let stats = map_solids(
        &ctx,
        &mut ir,
        &db,
        None,
        &display_only,
        &mut losses,
        &mut given_up,
    )
    .unwrap();
    assert_eq!(stats.bodies_emitted, 1);
    assert_eq!(ir.geometry.pcurves.len(), 1);
    assert_eq!(
        ir.geometry
            .coedges
            .iter()
            .filter(|coedge| coedge.pcurves.is_empty())
            .count(),
        1
    );
    assert_eq!(
        ir.geometry
            .coedges
            .iter()
            .filter(|coedge| coedge.pcurves.len() == 1)
            .count(),
        1
    );
    let omitted = losses
        .iter()
        .find(|note| {
            DwgLossCode::AcisDecodePartial.matches(note) && note.message.contains("omitted")
        })
        .expect("partial loss for omitted shared pcurve use");
    assert!(
        omitted
            .message
            .contains("omitted 1 coedge pcurve use(s) (0 pcurve carrier(s))"),
        "{}",
        omitted.message
    );
    assert!(ir.geometry.edges.iter().all(|edge| edge.curve().is_some()));

    ctx.finish_session().unwrap();
}

#[test]
fn text_sat_without_terminator_reports_partial_framing_loss() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let sat = b"400 0 1 0\n\
5 test 5 test 16 Thu Jan  1 00:00\n\
10 1e-6 1e-10\n\
body $-1 $1 $-1 $-1 #\n\
lump $-1 $-1 $2 $0 #\n\
shell $-1 $-1 $-1 $3 $-1 $1 #\n\
face $-1 $-1 $-1 $2 $-1 $4 forward single #\n\
sphere-surface $-1 0 0 0 5 1 0 0 0 0 1 forward_v I I I I #\n"
        .to_vec();

    let mut db = DwgDatabase::new(DwgVersion::Ac1014, 30);
    db.header.insunits = Some(4);
    db.header.block_record_mspace = Some(0x10);
    db.push_object(
        &ctx,
        make_solid_record(
            0x202,
            Some(0x10),
            SolidEntityKind::Solid3d,
            AcisPayload::SatV1(sat),
        ),
    )
    .unwrap();

    let mut ir = base_ir();
    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    let display_only = BTreeSet::new();
    let stats = map_solids(
        &ctx,
        &mut ir,
        &db,
        None,
        &display_only,
        &mut losses,
        &mut given_up,
    )
    .unwrap();
    assert_eq!(stats.bodies_emitted, 1);
    assert!(
        losses
            .iter()
            .any(|note| DwgLossCode::AcisDecodePartial.matches(note)),
        "losses: {losses:?}"
    );
    ctx.finish_session().unwrap();
}
