// SPDX-License-Identifier: Apache-2.0
use super::CarrierSource;
use crate::brep::Emitted;
use crate::carrier::Nodes;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;
use cadmpeg_parasolid::records::PrimaryRecords;
use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;

fn construct(
    ctx: &DecodeContext<'_>,
    nodes: &Nodes<'_>,
    ir: &mut CadIr,
    emitted: &mut Emitted,
    losses: &mut Vec<LossNote>,
    index: u32,
) -> bool {
    super::construction_surface(
        ctx,
        CarrierSource { nodes, stream: 0 },
        ir,
        emitted,
        index,
        0,
        losses,
    )
    .unwrap()
}

#[test]
fn blend_and_offset_carriers_use_shared_evaluation() {
    let mut builder = XtNodes::new();
    builder
        .plane(20, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .plane(21, [0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0])
        .line(22, [0.0, 2.0, 2.0], [1.0, 0.0, 0.0])
        .blend_surface(23, [20, 21], 22, 2.0)
        .offset_surface(24, 20, 3.0)
        .blend_bound(25, 23)
        .blend_surface(26, [20, 21], 99, 2.0);
    let bytes = crate::test_support::carrier_partition(builder.stream_body());
    let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
    let nodes: Nodes<'_> = records.nodes().map(|n| (n.index(), n)).collect();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let mut ir = CadIr::empty();
    let mut emitted = Emitted::default();
    assert!(construct(
        &ctx,
        &nodes,
        &mut ir,
        &mut emitted,
        &mut Vec::new(),
        23
    ));
    let point = cadmpeg_parasolid::xt::carrier::blend::decoded_surface_point(
        &ctx,
        &ir,
        &super::surface_id(0, 23),
        0.0,
        0.5,
    )
    .unwrap()
    .unwrap();
    let expected = (2.0 - 2.0_f64.sqrt()) * super::MM_PER_M;
    assert!(point.x.abs() < 1.0e-10);
    assert!((point.y - expected).abs() < 1.0e-10);
    assert!((point.z - expected).abs() < 1.0e-10);
    assert!(construct(
        &ctx,
        &nodes,
        &mut ir,
        &mut emitted,
        &mut Vec::new(),
        24
    ));
    let point = cadmpeg_parasolid::xt::carrier::blend::decoded_surface_point(
        &ctx,
        &ir,
        &super::surface_id(0, 24),
        0.0,
        0.0,
    )
    .unwrap()
    .unwrap();
    assert!((point.z - 3.0 * super::MM_PER_M).abs() < 1.0e-10);
    assert!(!construct(
        &ctx,
        &nodes,
        &mut ir,
        &mut emitted,
        &mut Vec::new(),
        99
    ));
    assert!(construct(
        &ctx,
        &nodes,
        &mut ir,
        &mut emitted,
        &mut Vec::new(),
        25
    ));
    assert!(!ir
        .geometry
        .surfaces
        .iter()
        .any(|s| s.id == super::surface_id(0, 25)));
    assert_eq!(
        super::resolved_surface(&nodes, 0, 25),
        super::surface_id(0, 23)
    );
    let before = (
        ir.geometry.surfaces.len(),
        ir.geometry.curves.len(),
        ir.geometry.procedural_surfaces.len(),
    );
    assert!(!construct(
        &ctx,
        &nodes,
        &mut ir,
        &mut emitted,
        &mut Vec::new(),
        26
    ));
    assert_eq!(
        before,
        (
            ir.geometry.surfaces.len(),
            ir.geometry.curves.len(),
            ir.geometry.procedural_surfaces.len()
        )
    );
}

#[test]
fn spun_surface_revolves_line_and_arc_and_keeps_unreadable_profile_unknown() {
    for (arc, profile) in [(false, 9), (true, 9), (false, 1), (false, 99)] {
        let bytes = crate::test_support::spun_partition(arc, profile);
        let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
        let nodes: Nodes<'_> = records.nodes().map(|node| (node.index(), node)).collect();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let mut ir = CadIr::empty();
        let mut emitted = Emitted::default();
        let mut losses = Vec::new();
        super::spun_surface(
            &ctx,
            CarrierSource {
                nodes: &nodes,
                stream: 0,
            },
            &mut ir,
            &mut emitted,
            5,
            nodes[&5],
            &mut losses,
        )
        .unwrap();
        if profile != 9 {
            assert!(matches!(
                ir.geometry.surfaces[0].geometry.solved(),
                Some(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Unknown { .. })
            ));
            assert_eq!(losses.len(), 1);
            assert!(ir.geometry.curves.is_empty());
            continue;
        }
        assert!(losses.is_empty(), "{losses:?}");

        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let index = cadmpeg_ir::index::ModelIndex::build(&ir);
        for (u, radius, height) in if arc {
            [(0.0, 6.0, 3.0), (std::f64::consts::FRAC_PI_2, 4.0, 5.0)]
        } else {
            [(0.0, 4.0, 3.0), (2.0, 4.0, 5.0)]
        } {
            for v in [0.0_f64, std::f64::consts::FRAC_PI_2, std::f64::consts::PI] {
                let point = cadmpeg_ir::eval::model_surface_point(
                    (&ctx).into(),
                    &index,
                    &ir.geometry.surfaces[0].geometry,
                    v,
                    u,
                )
                .unwrap()
                .get();
                let expected = Point3::new(1.0 + radius * v.cos(), 2.0 + radius * v.sin(), height);
                assert!(point.distance(expected) < 1.0e-10);
            }
        }
    }
}

#[test]
fn subtype_e_uses_shared_canal_and_unknown_subtype_is_refused() {
    for subtype in *b"E?" {
        let mut builder = XtNodes::new();
        builder
            .plane(20, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
            .plane(21, [0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0])
            .line(22, [0.0, 2.0, 2.0], [1.0, 0.0, 0.0])
            .blend_surface(23, [20, 21], 22, 2.0);
        let mut bytes = crate::test_support::carrier_partition(builder.stream_body());
        let field = {
            let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
            let blend = records.nodes().find(|node| node.index() == 23).unwrap();
            blend.field_range("blend_type").unwrap()
        };
        bytes[field.start] = subtype;
        let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
        let nodes: Nodes<'_> = records.nodes().map(|node| (node.index(), node)).collect();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        let read = construct(
            &ctx,
            &nodes,
            &mut ir,
            &mut Emitted::default(),
            &mut losses,
            23,
        );
        assert_eq!(read, subtype == b'E');
        if read {
            assert_eq!(losses.len(), 1);
            assert_eq!(
                losses[0].code,
                crate::loss::SolidEdgeLossCode::SurfaceBlendSubtypeAssumed
                    .note("")
                    .code
            );
            let point = cadmpeg_parasolid::xt::carrier::blend::decoded_surface_point(
                &ctx,
                &ir,
                &super::surface_id(0, 23),
                0.0,
                0.5,
            )
            .unwrap()
            .unwrap();
            let expected = (2.0 - 2.0_f64.sqrt()) * super::MM_PER_M;
            assert!((point.y - expected).abs() < 1.0e-10);
            assert!((point.z - expected).abs() < 1.0e-10);
        } else {
            assert!(ir.geometry.surfaces.is_empty());
            assert!(losses.is_empty());
        }
    }
}

#[test]
fn subtype_e_rolls_on_the_zero_radius_canal_of_an_edge() {
    let mut builder = XtNodes::new();
    builder
        .plane(20, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .plane(21, [0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0])
        .line(24, [0.0; 3], [1.0, 0.0, 0.0])
        .blend_surface(25, [20, 21], 24, 0.0)
        .plane(26, [0.0, 1.5, 0.0], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0])
        .line(22, [0.0, 0.5, 0.75_f64.sqrt()], [1.0, 0.0, 0.0])
        .blend_surface(23, [26, 25], 22, 1.0);
    let mut bytes = crate::test_support::carrier_partition(builder.stream_body());
    let field = {
        let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
        let blend = records.nodes().find(|node| node.index() == 23).unwrap();
        blend.field_range("blend_type").unwrap()
    };
    bytes[field.start] = b'E';
    let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
    let nodes: Nodes<'_> = records.nodes().map(|node| (node.index(), node)).collect();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    assert!(construct(
        &ctx,
        &nodes,
        &mut ir,
        &mut Emitted::default(),
        &mut losses,
        23
    ));
    assert!(losses.is_empty());
    let canal = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == super::surface_id(0, 25))
        .unwrap();
    assert!(canal.geometry.procedural_construction().is_some());
    for v in [0.0, 0.5, 1.0] {
        let point = cadmpeg_parasolid::xt::carrier::blend::decoded_surface_point(
            &ctx,
            &ir,
            &super::surface_id(0, 23),
            0.0,
            v,
        )
        .unwrap()
        .unwrap();
        let centre = [0.5 * super::MM_PER_M, 0.75_f64.sqrt() * super::MM_PER_M];
        let distance = (point.y - centre[0]).hypot(point.z - centre[1]);
        assert!((distance - super::MM_PER_M).abs() < 1.0e-6);
    }
}

#[test]
fn offset_resolves_swept_support_before_face_emission() {
    let mut builder = XtNodes::new();
    builder
        .line(20, [0.0; 3], [1.0, 0.0, 0.0])
        .swept_surface(21, 20, [0.0, 1.0, 0.0])
        .offset_surface(22, 21, 3.0);
    let bytes = crate::test_support::carrier_partition(builder.stream_body());
    let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
    let nodes: Nodes<'_> = records.nodes().map(|node| (node.index(), node)).collect();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let mut ir = CadIr::empty();
    assert!(construct(
        &ctx,
        &nodes,
        &mut ir,
        &mut Emitted::default(),
        &mut Vec::new(),
        22
    ));
    let point = cadmpeg_parasolid::xt::carrier::blend::decoded_surface_point(
        &ctx,
        &ir,
        &super::surface_id(0, 22),
        0.0,
        0.0,
    )
    .unwrap()
    .unwrap();
    assert!((point.z.abs() - 3.0 * super::MM_PER_M).abs() < 1.0e-10);
}

#[test]
fn an_offset_chain_over_a_spun_surface_has_spun_lineage() {
    let mut builder = XtNodes::new();
    builder
        .line(9, [0.005, 0.002, 0.003], [0.0, 0.0, 1.0])
        .spun_surface(5, 9, [0.001, 0.002, 0.003], [0.0, 0.0, 1.0])
        .plane(1020, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .offset_surface(1030, 5, 0.001)
        .offset_surface(1031, 1030, 0.001)
        .offset_surface(1032, 1020, 0.001)
        .offset_surface(1033, 1099, 0.001);
    let bytes = crate::test_support::carrier_partition(builder.stream_body());
    let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
    let nodes: Nodes<'_> = records.nodes().map(|node| (node.index(), node)).collect();
    for (surface, expected) in [
        (5, true),
        (1030, true),
        (1031, true),
        (1020, false),
        (1032, false),
        (1033, false),
    ] {
        assert_eq!(super::spun_lineage(&nodes, nodes[&surface]), expected);
    }
}

#[test]
fn a_spun_surface_with_revolution_limits_reports_the_full_revolution() {
    for limit in [None, Some("start_param"), Some("end_param")] {
        let mut bytes = crate::test_support::spun_partition(false, 9);
        if let Some(limit) = limit {
            let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
            let spun = records.nodes().find(|node| node.index() == 5).unwrap();
            let target = spun.field_range(limit).unwrap();
            let one = spun.field_range("x_axis").unwrap().start;
            let value = bytes[one..one + target.len()].to_vec();
            bytes[target].copy_from_slice(&value);
        }
        let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
        let nodes: Nodes<'_> = records.nodes().map(|node| (node.index(), node)).collect();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let mut ir = CadIr::empty();
        let mut emitted = Emitted::default();
        let mut losses = Vec::new();
        super::spun_surface(
            &ctx,
            CarrierSource {
                nodes: &nodes,
                stream: 0,
            },
            &mut ir,
            &mut emitted,
            5,
            nodes[&5],
            &mut losses,
        )
        .unwrap();
        assert!(ir.geometry.surfaces[0]
            .geometry
            .procedural_construction()
            .is_some());
        let limits = losses
            .iter()
            .filter(|loss| {
                loss.code
                    == crate::loss::SolidEdgeLossCode::SurfaceSpunLimitsAssumed
                        .note("")
                        .code
            })
            .count();
        assert_eq!(limits, usize::from(limit.is_some()));
    }
}

#[test]
fn an_offset_follows_the_sense_of_its_b_surface_support() {
    use cadmpeg_parasolid::records::node_type as kind;
    for (sense, side) in [(b'+', 1.0), (b'-', -1.0)] {
        let mut builder = XtNodes::new();
        builder
            .nurbs_surface(
                30,
                31,
                ([1, 1], [2, 2]),
                &[
                    [0.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0],
                    [1.0, 0.0, 0.0],
                    [1.0, 1.0, 0.0],
                ],
                [&[0.0, 1.0], &[0.0, 1.0]],
                [&[2, 2], &[2, 2]],
            )
            .offset_surface(40, 30, 1.0);
        let mut bytes = crate::test_support::carrier_partition(builder.stream_body());
        let at = {
            let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
            let surface = records
                .nodes()
                .find(|node| node.kind() == kind::B_SURFACE)
                .unwrap();
            surface.field_range("sense").unwrap().start
        };
        bytes[at] = sense;
        let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
        let nodes: Nodes<'_> = records.nodes().map(|n| (n.index(), n)).collect();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let mut ir = CadIr::empty();
        let mut emitted = Emitted::default();
        assert!(construct(
            &ctx,
            &nodes,
            &mut ir,
            &mut emitted,
            &mut Vec::new(),
            40
        ));
        let point = cadmpeg_parasolid::xt::carrier::blend::decoded_surface_point(
            &ctx,
            &ir,
            &super::surface_id(0, 40),
            0.5,
            0.5,
        )
        .unwrap()
        .unwrap();
        assert!((point.z - side * super::MM_PER_M).abs() < 1.0e-9);
    }
}

#[test]
fn offset_chain_longer_than_eight_preserves_spun_lineage() {
    let mut builder = XtNodes::new();
    builder
        .line(20, [1.0, 0.0, 0.0], [0.0, 0.0, 1.0])
        .spun_surface(21, 20, [0.0; 3], [0.0, 0.0, 1.0]);
    let mut prev = 21_u16;
    for step in 0..9_u16 {
        let next = 22 + step;
        builder.offset_surface(next, prev, 0.1);
        prev = next;
    }
    let bytes = crate::test_support::carrier_partition(builder.stream_body());
    let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
    let nodes: Nodes<'_> = records.nodes().map(|node| (node.index(), node)).collect();
    assert!(super::spun_lineage(&nodes, nodes[&u32::from(prev)]));
}

/// A face on the surface 23 and the intersection curve 22 of `supports` with a
/// chart of `points` that ends at the second one.
fn chart_face(supports: [u16; 2], points: &[[f64; 3]]) -> XtNodes {
    let mut builder = XtNodes::new();
    builder
        .body(2, 1, 1, 3)
        .region(3, 2, 4, (1, 1), b'S')
        .shell(4, 2, 3, 6)
        .face(6, 4, 1, 23, true, (1, 1), 1)
        .plane(20, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .plane(21, [0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0])
        .cylinder(30, [0.0; 3], [0.0, 0.0, 1.0], 1.0, [1.0, 0.0, 0.0])
        .cylinder(31, [0.0; 3], [0.0, 1.0, 0.0], 2.0, [1.0, 0.0, 0.0])
        .chart(32, (0.0, 1.0), 1.0e-6, points)
        .limit(33, b'H', points[0])
        .limit(34, b'H', points[1])
        .intersection(22, supports, 32, (33, 34));
    builder
}

#[test]
fn a_chart_with_more_rows_than_its_count_is_charged() {
    let points = [[0.0, 2.0, 2.0], [1.0, 2.0, 2.0], [2.0, 2.0, 2.0]];
    let partition = |rows: &[[f64; 3]]| {
        let mut builder = chart_face([30, 31], rows);
        builder.swept_surface(23, 22, [0.0, 1.0, 0.0]);
        crate::test_support::carrier_partition(builder.stream_body())
    };
    let assumed = crate::loss::SolidEdgeLossCode::IntersectionChartCountAssumed.note("");
    let charged = |bytes: &[u8]| {
        let (ir, losses) = crate::test_support::project_partition(bytes);
        assert_eq!(ir.geometry.procedural_curves.len(), 1);
        losses
            .iter()
            .filter(|loss| loss.code == assumed.code)
            .count()
    };
    assert_eq!(charged(&partition(&points[..2])), 0);
    let mut bytes = partition(&points);
    let count = {
        let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
        let chart = records.nodes().find(|node| node.index() == 32).unwrap();
        chart.field_range("chart_count").unwrap()
    };
    bytes[count].copy_from_slice(&2_u32.to_be_bytes());
    assert_eq!(charged(&bytes), 1);
}

#[test]
fn a_chart_that_only_a_face_surface_names_keeps_its_construction() {
    type Surface = fn(&mut XtNodes);
    let blend: Surface = |nodes| {
        nodes.blend_surface(23, [20, 21], 22, 2.0);
    };
    let swept: Surface = |nodes| {
        nodes.swept_surface(23, 22, [0.0, 1.0, 0.0]);
    };
    let spun: Surface = |nodes| {
        nodes.spun_surface(23, 22, [0.0; 3], [0.0, 0.0, 1.0]);
    };
    for (supports, surface) in [
        ([30, 31], blend),
        ([30, 31], swept),
        ([30, 23], swept),
        ([30, 31], spun),
        ([30, 23], spun),
    ] {
        let mut builder = chart_face(supports, &[[0.0, 2.0, 2.0], [1.0, 2.0, 2.0]]);
        surface(&mut builder);
        let bytes = crate::test_support::carrier_partition(builder.stream_body());
        let (ir, losses) = crate::test_support::project_partition(&bytes);
        let geometry = ir.geometry;
        let reduced = crate::loss::SolidEdgeLossCode::IntersectionChartReduced.note("");
        assert_eq!(
            losses
                .iter()
                .filter(|loss| loss.code == reduced.code)
                .count(),
            1,
            "{supports:?}"
        );
        assert_eq!(geometry.procedural_curves.len(), 1, "{supports:?}");
        for support in supports {
            let id = super::surface_id(0, u32::from(support));
            assert!(
                geometry.surfaces.iter().any(|surface| surface.id == id),
                "{supports:?}"
            );
        }
    }
}

#[test]
fn blend_surf_signed_radius_follows_stated_support_offset() {
    let mut builder = XtNodes::new();
    builder
        .plane(20, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .plane(21, [0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0])
        .line(22, [0.0, 2.0, 2.0], [1.0, 0.0, 0.0])
        .blend_surface(23, [20, 21], 22, 2.0);
    let mut bytes = crate::test_support::carrier_partition(builder.stream_body());
    let thumb0 = {
        let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
        let blend = records.nodes().find(|n| n.index() == 23).unwrap();
        blend.field_range("thumb_weight").unwrap().start
    };
    bytes[thumb0..thumb0 + 8].copy_from_slice(&(-1.0_f64).to_be_bytes());
    let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
    let nodes: Nodes<'_> = records.nodes().map(|n| (n.index(), n)).collect();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let mut ir = CadIr::empty();
    let mut emitted = Emitted::default();
    assert!(construct(
        &ctx,
        &nodes,
        &mut ir,
        &mut emitted,
        &mut Vec::new(),
        23
    ));
    let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Blend(payload) =
        ir.geometry.procedural_surfaces[0].definition()
    else {
        panic!("expected blend surface");
    };
    assert_eq!(payload.supports()[0].as_ref().unwrap().reversed, true);
    assert_eq!(payload.supports()[1].as_ref().unwrap().reversed, false);
    let cadmpeg_ir::geometry::blends::BlendRadiusLaw::Constant { signed_radius } = payload.radius()
    else {
        panic!("expected constant radius law");
    };
    assert!((signed_radius.get() + 2.0 * super::MM_PER_M).abs() < 1.0e-9);
}
