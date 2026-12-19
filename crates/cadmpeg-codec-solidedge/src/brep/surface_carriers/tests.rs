// SPDX-License-Identifier: Apache-2.0
use super::CarrierSource;
use crate::brep::Emitted;
use crate::geometry::Nodes;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::CadIr;
use cadmpeg_parasolid::records::PrimaryRecords;

#[test]
fn blend_and_offset_carriers_use_shared_evaluation() {
    use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;
    let mut builder = XtNodes::new();
    builder
        .plane(20, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .plane(21, [0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0])
        .line(22, [0.0, 2.0, 2.0], [1.0, 0.0, 0.0])
        .blend_surface(23, [20, 21], 22, 2.0)
        .offset_surface(24, 20, 3.0)
        .blend_bound(25, 23)
        .blend_surface(26, [20, 21], 99, 2.0);
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"PS");
    for text in [
        b": TRANSMIT FILE (partition) node sequence".as_slice(),
        b"SCH_999_999_13006",
    ] {
        bytes.extend_from_slice(&u32::try_from(text.len()).unwrap().to_be_bytes());
        bytes.extend_from_slice(text);
    }
    bytes.extend(builder.stream_body());
    let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
    let nodes: Nodes<'_> = records.nodes().map(|n| (n.index(), n)).collect();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let mut ir = CadIr::empty();
    let mut emitted = Emitted::default();
    assert!(super::construction_surface(
        &ctx,
        CarrierSource {
            nodes: &nodes,
            stream: 0
        },
        &mut ir,
        &mut emitted,
        23,
        0,
        &mut Vec::new()
    )
    .unwrap());
    let point = cadmpeg_parasolid::xt::carrier::blend::decoded_surface_point(
        &ctx,
        &ir,
        &super::surface_id(0, 23),
        0.0,
        0.5,
    )
    .unwrap()
    .unwrap();
    let expected = (2.0 - 2.0_f64.sqrt()) * super::MM_PER_METRE;
    assert!(point.x.abs() < 1.0e-10);
    assert!((point.y - expected).abs() < 1.0e-10);
    assert!((point.z - expected).abs() < 1.0e-10);
    assert!(super::construction_surface(
        &ctx,
        CarrierSource {
            nodes: &nodes,
            stream: 0
        },
        &mut ir,
        &mut emitted,
        24,
        0,
        &mut Vec::new()
    )
    .unwrap());
    let point = cadmpeg_parasolid::xt::carrier::blend::decoded_surface_point(
        &ctx,
        &ir,
        &super::surface_id(0, 24),
        0.0,
        0.0,
    )
    .unwrap()
    .unwrap();
    assert!((point.z - 3.0 * super::MM_PER_METRE).abs() < 1.0e-10);
    assert!(!super::construction_surface(
        &ctx,
        CarrierSource {
            nodes: &nodes,
            stream: 0
        },
        &mut ir,
        &mut emitted,
        99,
        0,
        &mut Vec::new()
    )
    .unwrap());
    assert!(super::construction_surface(
        &ctx,
        CarrierSource {
            nodes: &nodes,
            stream: 0
        },
        &mut ir,
        &mut emitted,
        25,
        0,
        &mut Vec::new()
    )
    .unwrap());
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
    assert!(!super::construction_surface(
        &ctx,
        CarrierSource {
            nodes: &nodes,
            stream: 0
        },
        &mut ir,
        &mut emitted,
        26,
        0,
        &mut Vec::new()
    )
    .unwrap());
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
        let mut ir = CadIr::empty();
        let mut emitted = Emitted::default();
        let mut losses = Vec::new();
        super::spun_surface(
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
        assert_eq!(losses.len(), 1);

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
        use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;
        let mut builder = XtNodes::new();
        builder
            .plane(20, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
            .plane(21, [0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0])
            .line(22, [0.0, 2.0, 2.0], [1.0, 0.0, 0.0])
            .blend_surface(23, [20, 21], 22, 2.0);
        let mut bytes = carrier_partition(builder.stream_body());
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
        let read = super::construction_surface(
            &ctx,
            CarrierSource {
                nodes: &nodes,
                stream: 0,
            },
            &mut ir,
            &mut Emitted::default(),
            23,
            0,
            &mut losses,
        )
        .unwrap();
        assert_eq!(read, subtype == b'E');
        if read {
            assert_eq!(losses.len(), 1);
            let point = cadmpeg_parasolid::xt::carrier::blend::decoded_surface_point(
                &ctx,
                &ir,
                &super::surface_id(0, 23),
                0.0,
                0.5,
            )
            .unwrap()
            .unwrap();
            let expected = (2.0 - 2.0_f64.sqrt()) * super::MM_PER_METRE;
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
    use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;
    let mut builder = XtNodes::new();
    builder
        .plane(20, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .plane(21, [0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0])
        .line(24, [0.0; 3], [1.0, 0.0, 0.0])
        .blend_surface(25, [20, 21], 24, 0.0)
        .plane(26, [0.0, 1.5, 0.0], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0])
        .line(22, [0.0, 0.5, 0.75_f64.sqrt()], [1.0, 0.0, 0.0])
        .blend_surface(23, [26, 25], 22, 1.0);
    let mut bytes = carrier_partition(builder.stream_body());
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
    assert!(super::construction_surface(
        &ctx,
        CarrierSource {
            nodes: &nodes,
            stream: 0,
        },
        &mut ir,
        &mut Emitted::default(),
        23,
        0,
        &mut losses,
    )
    .unwrap());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::SolidEdgeLossCode::SurfaceBlendSubtypeAssumed
            .note("")
            .code
    );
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
        let centre = [
            0.5 * super::MM_PER_METRE,
            0.75_f64.sqrt() * super::MM_PER_METRE,
        ];
        let distance = (point.y - centre[0]).hypot(point.z - centre[1]);
        assert!((distance - super::MM_PER_METRE).abs() < 1.0e-6);
    }
}

#[test]
fn a_blend_with_one_zero_range_is_refused() {
    use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;
    let mut builder = XtNodes::new();
    builder
        .plane(20, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .plane(21, [0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0])
        .line(22, [0.0, 2.0, 2.0], [1.0, 0.0, 0.0])
        .blend_surface(23, [20, 21], 22, 2.0);
    let mut bytes = carrier_partition(builder.stream_body());
    let field = {
        let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
        let blend = records.nodes().find(|node| node.index() == 23).unwrap();
        blend.field_range("range").unwrap()
    };
    bytes[field.start + 8..field.start + 16].copy_from_slice(&0.0_f64.to_be_bytes());
    let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
    let nodes: Nodes<'_> = records.nodes().map(|node| (node.index(), node)).collect();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let mut ir = CadIr::empty();
    assert!(!super::construction_surface(
        &ctx,
        CarrierSource {
            nodes: &nodes,
            stream: 0,
        },
        &mut ir,
        &mut Emitted::default(),
        23,
        0,
        &mut Vec::new(),
    )
    .unwrap());
}

#[test]
fn offset_resolves_swept_support_before_face_emission() {
    use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;
    let mut builder = XtNodes::new();
    builder
        .line(20, [0.0; 3], [1.0, 0.0, 0.0])
        .swept_surface(21, 20, [0.0, 1.0, 0.0])
        .offset_surface(22, 21, 3.0);
    let bytes = carrier_partition(builder.stream_body());
    let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
    let nodes: Nodes<'_> = records.nodes().map(|node| (node.index(), node)).collect();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let mut ir = CadIr::empty();
    assert!(super::construction_surface(
        &ctx,
        CarrierSource {
            nodes: &nodes,
            stream: 0
        },
        &mut ir,
        &mut Emitted::default(),
        22,
        0,
        &mut Vec::new()
    )
    .unwrap());
    let point = cadmpeg_parasolid::xt::carrier::blend::decoded_surface_point(
        &ctx,
        &ir,
        &super::surface_id(0, 22),
        0.0,
        0.0,
    )
    .unwrap()
    .unwrap();
    assert!((point.z.abs() - 3.0 * super::MM_PER_METRE).abs() < 1.0e-10);
}

fn carrier_partition(body: Vec<u8>) -> Vec<u8> {
    let mut bytes = b"PS".to_vec();
    for text in [
        b": TRANSMIT FILE (partition) node sequence".as_slice(),
        b"SCH_999_999_13006",
    ] {
        bytes.extend_from_slice(&u32::try_from(text.len()).unwrap().to_be_bytes());
        bytes.extend_from_slice(text);
    }
    bytes.extend(body);
    bytes
}

#[test]
fn an_offset_chain_over_a_spun_surface_has_spun_lineage() {
    use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;
    let mut builder = XtNodes::new();
    builder
        .line(9, [0.005, 0.002, 0.003], [0.0, 0.0, 1.0])
        .spun_surface(5, 9, [0.001, 0.002, 0.003], [0.0, 0.0, 1.0])
        .plane(1020, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .offset_surface(1030, 5, 0.001)
        .offset_surface(1031, 1030, 0.001)
        .offset_surface(1032, 1020, 0.001)
        .offset_surface(1033, 1099, 0.001);
    let mut bytes = b"PS".to_vec();
    for text in [
        b": TRANSMIT FILE (partition) node sequence".as_slice(),
        b"SCH_999_999_13006",
    ] {
        bytes.extend_from_slice(&u32::try_from(text.len()).unwrap().to_be_bytes());
        bytes.extend_from_slice(text);
    }
    bytes.extend(builder.stream_body());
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
fn a_chart_spine_is_evaluated_at_a_stored_point_first() {
    use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
    let points = [0.0, 1.0, 3.0, 4.0].map(|x| Point3::new(x, 0.0, 0.0));
    let spine = cadmpeg_ir::geometry::Curve {
        id: super::curve_id(0, 1),
        geometry: cadmpeg_ir::geometry::CurveGeometry::Solved(
            cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(
                NurbsCurve::new(
                    1,
                    vec![0.0, 0.0, 1.0, 3.0, 4.0, 4.0],
                    NurbsPoles3::Polynomial {
                        points: points.to_vec(),
                    },
                    false,
                )
                .unwrap(),
            ),
        ),
        parameter_range: None,
        source_object: None,
    };
    assert_eq!(super::spine_stations(&spine), Some([1.0, 2.0]));
}

#[test]
fn an_offset_resolves_a_spun_support_that_follows_it() {
    use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;
    let mut builder = XtNodes::new();
    builder
        .line(9, [0.005, 0.002, 0.003], [0.0, 0.0, 1.0])
        .offset_surface(4, 5, 0.001)
        .spun_surface(5, 9, [0.001, 0.002, 0.003], [0.0, 0.0, 1.0]);
    let bytes = carrier_partition(builder.stream_body());
    let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
    let nodes: Nodes<'_> = records.nodes().map(|node| (node.index(), node)).collect();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let mut ir = CadIr::empty();
    assert!(super::construction_surface(
        &ctx,
        CarrierSource {
            nodes: &nodes,
            stream: 0
        },
        &mut ir,
        &mut Emitted::default(),
        4,
        0,
        &mut Vec::new()
    )
    .unwrap());
    assert!(ir
        .geometry
        .surfaces
        .iter()
        .any(|surface| surface.id == super::surface_id(0, 5)));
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
        let mut ir = CadIr::empty();
        let mut emitted = Emitted::default();
        let mut losses = Vec::new();
        super::spun_surface(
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
    use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;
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
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"PS");
        for text in [
            b": TRANSMIT FILE (partition) node sequence".as_slice(),
            b"SCH_999_999_13006",
        ] {
            bytes.extend_from_slice(&u32::try_from(text.len()).unwrap().to_be_bytes());
            bytes.extend_from_slice(text);
        }
        bytes.extend(builder.stream_body());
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
        assert!(super::construction_surface(
            &ctx,
            CarrierSource {
                nodes: &nodes,
                stream: 0
            },
            &mut ir,
            &mut emitted,
            40,
            0,
            &mut Vec::new()
        )
        .unwrap());
        let point = cadmpeg_parasolid::xt::carrier::blend::decoded_surface_point(
            &ctx,
            &ir,
            &super::surface_id(0, 40),
            0.5,
            0.5,
        )
        .unwrap()
        .unwrap();
        assert!((point.z - side * super::MM_PER_METRE).abs() < 1.0e-9);
    }
}
