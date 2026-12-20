// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the neutral-binary transmit writer.

use super::{write_transmit_stream, TRANSMIT_DESCRIPTION, TRANSMIT_SCHEMA};
use crate::records::{PrimaryRead, PrimaryRecords};
use offset_fixture::offset;

/// The emitter profile of the transmit writer tests.
fn transmit_profile() -> crate::xt::encode::EmitterProfile<'static> {
    crate::xt::encode::EmitterProfile {
        schema: crate::xt::encode::SchemaDiscriminant::SchSw33103,
        length_scale: 0.001,
        body_resolution_size: 1000.0,
        body_linear_resolution: 1.0e-8,
        first_use_marker: Some(0xff),
        terminator: None,
        refused_body_kinds: &[],
        color_attribute_family: "SDL/TYSA_COLOUR",
        color_attribute_code: 8001,
        product_label: "XT",
        derived_seam_curve_prefix: None,
        line_edge_trims: true,
    }
}

#[test]
fn a_written_length_reads_back_to_its_millimetre_value() {
    let profile = transmit_profile();
    let reader_scale = profile.length_scale.recip();
    let lengths = (1..=20_000_i32).map(|step| {
        let metres = f64::from(step) * 0.000_731_9 - 7.3;
        metres * reader_scale
    });
    let mut product_misses = 0_usize;
    for millimetres in lengths {
        assert_eq!(
            super::metres(millimetres, &profile) * reader_scale,
            millimetres
        );
        if millimetres * profile.length_scale * reader_scale != millimetres {
            product_misses += 1;
        }
    }
    assert!(product_misses > 0);
}

fn cube_stream() -> Vec<u8> {
    let ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let profile = transmit_profile();
    write_transmit_stream(&ir, &profile).expect("the cube states a transmit stream")
}

fn coloured_cube_stream() -> Vec<u8> {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    ir.geometry.faces[0].color = cadmpeg_ir::topology::Color::new(0.25, 0.5, 0.75, 1.0);
    let profile = transmit_profile();
    write_transmit_stream(&ir, &profile).expect("the cube states a transmit stream")
}

#[test]
fn a_transmit_stream_states_the_reference_header() {
    let stream = cube_stream();
    assert!(stream.starts_with(b"PS"));
    let description_length = u32::from_be_bytes(
        stream[2..6]
            .try_into()
            .expect("four description length bytes"),
    );
    assert_eq!(
        usize::try_from(description_length).expect("a positive description length"),
        TRANSMIT_DESCRIPTION.len()
    );
    let description_start = 6;
    let description_end = description_start + TRANSMIT_DESCRIPTION.len();
    assert_eq!(
        &stream[description_start..description_end],
        TRANSMIT_DESCRIPTION.as_bytes()
    );
    let schema_length = u32::from_be_bytes(
        stream[description_end..description_end + 4]
            .try_into()
            .expect("four schema length bytes"),
    );
    assert_eq!(
        usize::try_from(schema_length).expect("a positive schema length"),
        TRANSMIT_SCHEMA.len()
    );
    let schema_start = description_end + 4;
    let schema_end = schema_start + TRANSMIT_SCHEMA.len();
    assert_eq!(
        &stream[schema_start..schema_end],
        TRANSMIT_SCHEMA.as_bytes()
    );
    let user_fields = u32::from_be_bytes(
        stream[schema_end..schema_end + 4]
            .try_into()
            .expect("four user-field bytes"),
    );
    assert_eq!(user_fields, 0);
    assert_eq!(&stream[stream.len() - 4..], &[0, 1, 0, 1]);
}

#[test]
fn a_coloured_cube_writes_its_attribute_family() {
    let stream = coloured_cube_stream();
    let records = match PrimaryRecords::read_source(&stream).expect("the stream frames") {
        PrimaryRead::Framed(records) => records,
        PrimaryRead::UnestablishedBase { base, .. } => panic!("base {base} is unestablished"),
        PrimaryRead::NotPrimary => panic!("the transmit header is not primary"),
    };
    let framed: Vec<(u16, usize, usize)> = records
        .nodes()
        .map(|node| (node.kind(), node.range().start, node.range().end))
        .collect();
    assert_eq!(
        records.stop_offset(),
        None,
        "the attribute family frames: len {} tail {:?}",
        stream.len(),
        &framed[framed.len().saturating_sub(6)..]
    );
    let kinds: Vec<u16> = records.nodes().map(|node| node.kind()).collect();
    for expected in [79_u16, 80, 81, 83] {
        assert!(
            kinds.contains(&expected),
            "attribute node type {expected} is written: {kinds:?}"
        );
    }
}

/// One base-field encoding this walker consumes.
#[derive(Clone, Copy)]
enum Width {
    U32,
    Real,
    Char,
    ByteRun(usize),
    Interval,
    Short,
    Pointer,
    Vector,
}

/// The base field widths of every node kind this writer states.
fn widths(kind: u16) -> Option<Vec<Width>> {
    use Width::{ByteRun, Char, Interval, Pointer, Real, Short, Vector, U32};
    Some(match kind {
        12 => vec![
            U32,
            Pointer,
            Pointer,
            Pointer,
            Pointer,
            Pointer,
            Pointer,
            Real,
            Real,
            Pointer,
            Pointer,
            Pointer,
            ByteRun(1),
            Pointer,
            ByteRun(1),
            ByteRun(1),
            Pointer,
            Pointer,
            Pointer,
            Pointer,
            Pointer,
            Pointer,
            Pointer,
        ],
        13 => vec![
            U32, Pointer, Pointer, Pointer, Pointer, Pointer, Pointer, Pointer, Pointer,
        ],
        14 => vec![
            U32, Pointer, Real, Pointer, Pointer, Pointer, Pointer, Pointer, Char, Pointer,
            Pointer, Pointer, Pointer, Pointer,
        ],
        15 => vec![U32, Pointer, Pointer, Pointer, Pointer],
        16 => vec![
            U32, Pointer, Real, Pointer, Pointer, Pointer, Pointer, Pointer, Pointer, Pointer,
        ],
        17 => vec![
            Pointer, Pointer, Pointer, Pointer, Pointer, Pointer, Pointer, Pointer, Pointer, Char,
        ],
        18 => vec![
            U32, Pointer, Pointer, Pointer, Pointer, Pointer, Real, Pointer,
        ],
        19 => vec![U32, Pointer, Pointer, Pointer, Pointer, Pointer, Char],
        29 => vec![U32, Pointer, Pointer, Pointer, Pointer, Vector],
        30 => vec![
            U32, Pointer, Pointer, Pointer, Pointer, Pointer, Char, Vector, Vector,
        ],
        31 => vec![
            U32, Pointer, Pointer, Pointer, Pointer, Pointer, Char, Vector, Vector, Vector, Real,
        ],
        32 => vec![
            U32, Pointer, Pointer, Pointer, Pointer, Pointer, Char, Vector, Vector, Vector, Real,
            Real,
        ],
        50 => vec![
            U32, Pointer, Pointer, Pointer, Pointer, Pointer, Char, Vector, Vector, Vector,
        ],
        51 => vec![
            U32, Pointer, Pointer, Pointer, Pointer, Pointer, Char, Vector, Vector, Real, Vector,
        ],
        52 => vec![
            U32, Pointer, Pointer, Pointer, Pointer, Pointer, Char, Vector, Vector, Real, Real,
            Real, Vector,
        ],
        53 => vec![
            U32, Pointer, Pointer, Pointer, Pointer, Pointer, Char, Vector, Real, Vector, Vector,
        ],
        54 => vec![
            U32, Pointer, Pointer, Pointer, Pointer, Pointer, Char, Vector, Vector, Real, Real,
            Vector,
        ],
        124 | 134 => vec![
            U32, Pointer, Pointer, Pointer, Pointer, Pointer, Char, Pointer, Pointer,
        ],
        125 => vec![
            Interval,
            Interval,
            Interval,
            Interval,
            ByteRun(1),
            ByteRun(1),
            ByteRun(1),
            ByteRun(1),
            ByteRun(1),
            ByteRun(1),
            ByteRun(1),
            ByteRun(1),
            ByteRun(1),
            ByteRun(1),
            ByteRun(1),
            ByteRun(1),
            ByteRun(1),
            Pointer,
            Pointer,
            Pointer,
            Pointer,
        ],
        126 => vec![
            ByteRun(1),
            ByteRun(1),
            Short,
            Short,
            U32,
            U32,
            ByteRun(1),
            ByteRun(1),
            U32,
            U32,
            ByteRun(1),
            ByteRun(1),
            ByteRun(1),
            ByteRun(1),
            Short,
            Pointer,
            Pointer,
            Pointer,
            Pointer,
            Pointer,
        ],
        133 => vec![
            U32, Pointer, Pointer, Pointer, Pointer, Pointer, Char, Pointer, Vector, Vector, Real,
            Real,
        ],
        135 => vec![ByteRun(1), Pointer],
        136 => vec![
            Short,
            U32,
            Short,
            U32,
            ByteRun(1),
            ByteRun(1),
            ByteRun(1),
            ByteRun(1),
            ByteRun(1),
            Pointer,
            Pointer,
            Pointer,
        ],
        _ => return None,
    })
}

/// Consume one encoded pointer and return its value.
fn walk_pointer(stream: &[u8], at: &mut usize) -> u32 {
    let first = i16::from_be_bytes([stream[*at], stream[*at + 1]]);
    if first >= 0 {
        *at += 2;
        return u32::try_from(first).expect("a nonnegative short pointer");
    }
    let remainder = u32::from(first.unsigned_abs());
    let quotient = i16::from_be_bytes([stream[*at + 2], stream[*at + 3]]);
    *at += 4;
    u32::try_from(quotient).expect("a positive quotient") * 32_767 + remainder
}

#[test]
fn a_written_stream_walks_by_the_transmit_field_lists() {
    let stream = carrier_stream();
    assert_eq!(&stream[..2], b"PS");
    let description_length = u32::from_be_bytes(
        stream[2..6]
            .try_into()
            .expect("four description length bytes"),
    );
    let description_end =
        6 + usize::try_from(description_length).expect("a positive description length");
    let schema_length = u32::from_be_bytes(
        stream[description_end..description_end + 4]
            .try_into()
            .expect("four schema length bytes"),
    );
    let mut at =
        description_end + 4 + usize::try_from(schema_length).expect("a positive schema length") + 4;
    let mut identities = Vec::new();
    loop {
        let kind = u16::from_be_bytes([stream[at], stream[at + 1]]);
        at += 2;
        if kind == 1 {
            assert_eq!(
                walk_pointer(&stream, &mut at),
                1,
                "null terminator identity"
            );
            break;
        }
        let variable = matches!(kind, 45 | 79..=81 | 83 | 127 | 128);
        let count = if variable {
            let value = u32::from_be_bytes(
                stream[at..at + 4]
                    .try_into()
                    .expect("four variable count bytes"),
            );
            at += 4;
            Some(value)
        } else {
            None
        };
        let identity = walk_pointer(&stream, &mut at);
        identities.push(identity);
        match kind {
            79 => {
                let count = count.expect("an identifier states a length");
                at += usize::try_from(count).expect("a positive name length");
            }
            80 => {
                let _ = walk_pointer(&stream, &mut at);
                let _ = walk_pointer(&stream, &mut at);
                at += 4;
                at += 8;
                let _ = walk_pointer(&stream, &mut at);
                at += 14;
                let count = count.expect("a definition states its field count");
                at += usize::try_from(count).expect("a positive field count");
            }
            81 => {
                at += 4;
                for _ in 0..6 {
                    let _ = walk_pointer(&stream, &mut at);
                }
                let count = count.expect("an instance states its field count");
                for _ in 0..count {
                    let _ = walk_pointer(&stream, &mut at);
                }
            }
            45 | 83 | 128 => {
                let count = count.expect("a real lane states its value count");
                at += usize::try_from(count).expect("a positive value count") * 8;
            }
            127 => {
                let count = count.expect("a multiplicity lane states its value count");
                at += usize::try_from(count).expect("a positive value count") * 2;
            }
            _ => {
                for width in widths(kind)
                    .unwrap_or_else(|| panic!("unknown node type {kind} at offset {at}"))
                {
                    match width {
                        Width::U32 => at += 4,
                        Width::Short => at += 2,
                        Width::Interval => at += 16,
                        Width::Real => at += 8,
                        Width::Char | Width::ByteRun(1) => at += 1,
                        Width::ByteRun(count) => at += count,
                        Width::Pointer => {
                            let _ = walk_pointer(&stream, &mut at);
                        }
                        Width::Vector => at += 24,
                    }
                }
            }
        }
    }
    assert_eq!(at, stream.len(), "the walk ends at the terminator");
    let unique: std::collections::BTreeSet<u32> = identities.iter().copied().collect();
    assert_eq!(
        unique.len(),
        identities.len(),
        "identities are unique: {identities:?}"
    );
    assert!(
        identities.iter().all(|identity| *identity >= 2),
        "identities are non-null: {identities:?}"
    );
    assert!(widths(12).is_some());
}

fn pcurve_model() -> cadmpeg_ir::document::CadIr {
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry};
    use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
    use cadmpeg_ir::topology::PcurveUse;
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let pcurve_id =
        cadmpeg_ir::ids::PcurveId::mint("test:model:pcurve#line").expect("identity grammar");
    ir.geometry.pcurves.push(Pcurve {
        id: pcurve_id.clone(),
        geometry: PcurveGeometry::Line(
            LinePcurve::try_new(
                cadmpeg_ir::math::Point2::new(0.0, 0.0),
                cadmpeg_ir::math::Point2::new(10.0, 0.0),
            )
            .expect("line pcurve"),
        ),
        metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::default(),
    });
    ir.geometry.coedges[0].pcurves.push(PcurveUse {
        pcurve: pcurve_id,
        isoparametric: None,
        parameter_range: Some(
            DirectedParameterRange::new([0.0, 1.0]).expect("ordered parameter range"),
        ),
    });
    ir
}

fn pcurve_stream() -> Vec<u8> {
    let ir = pcurve_model();
    let profile = transmit_profile();
    write_transmit_stream(&ir, &profile).expect("the pcurve states a transmit stream")
}

fn carrier_model() -> cadmpeg_ir::document::CadIr {
    use cadmpeg_ir::geometry::analytic::{
        CircleCurve, ConeSurface, CylinderSurface, EllipseCurve, SphereSurface, TorusSurface,
    };
    use cadmpeg_ir::geometry::nurbs::{
        NurbsCurve, NurbsPoleGrid, NurbsPoles3, NurbsSurface, NurbsSurfaceAxis,
    };
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::math::{Point3, Vector3};
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let mut next_id = 0u32;
    let mut add_surface = |ir: &mut cadmpeg_ir::document::CadIr,
                           geometry: SolvedSurfaceGeometry| {
        let id = cadmpeg_ir::ids::SurfaceId::mint(format!("test:model:surf#carrier{next_id}"))
            .expect("identity grammar");
        next_id += 1;
        ir.geometry.surfaces.push(Surface {
            id,
            geometry: SurfaceGeometry::Solved(geometry),
            source_object: None,
        });
    };
    let origin = Point3::new(0.0, 0.0, 0.0);
    let axis = Vector3::new(0.0, 0.0, 1.0);
    let reference = Vector3::new(1.0, 0.0, 0.0);
    add_surface(
        &mut ir,
        SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(origin, axis, reference, 2.0).expect("cylinder"),
        ),
    );
    add_surface(
        &mut ir,
        SolvedSurfaceGeometry::Cone(
            ConeSurface::try_new(origin, axis, reference, 3.0, 1.0, 0.5).expect("cone"),
        ),
    );
    add_surface(
        &mut ir,
        SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(origin, axis, reference, 4.0).expect("sphere"),
        ),
    );
    add_surface(
        &mut ir,
        SolvedSurfaceGeometry::Torus(
            TorusSurface::try_new(origin, axis, reference, 5.0, 1.0).expect("torus"),
        ),
    );
    let rows = (0..4)
        .map(|u| {
            let angle = std::f64::consts::FRAC_PI_2 * f64::from(u);
            (0..3)
                .map(|v| Point3::new(angle.cos(), angle.sin(), f64::from(v)))
                .collect()
        })
        .collect();
    let nurbs_surface = NurbsSurface::new(
        NurbsSurfaceAxis::new(2, vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0], true),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 2.0, 3.0], true),
        NurbsPoleGrid::Polynomial { rows },
        false,
    )
    .expect("periodic surface");
    let surface_id =
        cadmpeg_ir::ids::SurfaceId::mint("test:model:surf#periodic").expect("identity grammar");
    ir.geometry.surfaces.push(Surface {
        id: surface_id.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs_surface)),
        source_object: None,
    });
    ir.geometry.faces[0].surface = surface_id;
    let mut add_curve = |ir: &mut cadmpeg_ir::document::CadIr, geometry: SolvedCurveGeometry| {
        let id = cadmpeg_ir::ids::CurveId::mint(format!("test:model:curve#carrier{next_id}"))
            .expect("identity grammar");
        next_id += 1;
        ir.geometry.curves.push(Curve {
            id,
            geometry: CurveGeometry::Solved(geometry),
            parameter_range: None,
            source_object: None,
        });
    };
    add_curve(
        &mut ir,
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(origin, axis, reference, 6.0).expect("circle"),
        ),
    );
    add_curve(
        &mut ir,
        SolvedCurveGeometry::Ellipse(
            EllipseCurve::try_new(origin, axis, reference, 7.0, 2.0).expect("ellipse"),
        ),
    );
    let poles = vec![
        cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("finite pole"),
        cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.0, 0.0, 0.0)).expect("finite pole"),
    ];
    let nurbs_curve = NurbsCurve::new(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        NurbsPoles3::Polynomial { points: poles },
        false,
    )
    .expect("line-like NURBS curve");
    let curve_id =
        cadmpeg_ir::ids::CurveId::mint("test:model:curve#nurbs").expect("identity grammar");
    ir.geometry.curves.push(Curve {
        id: curve_id,
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs_curve)),
        parameter_range: None,
        source_object: None,
    });
    ir
}

fn carrier_stream() -> Vec<u8> {
    let ir = carrier_model();
    let profile = transmit_profile();
    write_transmit_stream(&ir, &profile).expect("the carriers state a transmit stream")
}

fn circle_pcurve_stream() -> Vec<u8> {
    let ir = crate::test_support::pcurve::diameter_circle_pcurve_cube();
    let profile = transmit_profile();
    write_transmit_stream(&ir, &profile).expect("the circular pcurve states a transmit stream")
}

#[test]
fn a_circular_parameter_space_curve_states_its_record_family() {
    let stream = circle_pcurve_stream();
    let records = match PrimaryRecords::read_source(&stream).expect("the stream frames") {
        PrimaryRead::Framed(records) => records,
        PrimaryRead::UnestablishedBase { base, .. } => panic!("base {base} is unestablished"),
        PrimaryRead::NotPrimary => panic!("the transmit header is not primary"),
    };
    assert_eq!(
        records.stop_offset(),
        None,
        "the circular pcurve records frame"
    );
    let kinds: Vec<u16> = records.nodes().map(|node| node.kind()).collect();
    for expected in [134_u16, 135, 136, 137] {
        assert!(
            kinds.contains(&expected),
            "circular pcurve node type {expected} is written: {kinds:?}"
        );
    }
}

fn extended_model() -> cadmpeg_ir::document::CadIr {
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::{CurveId, PointId, ShellId, VertexId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{CoedgeUseCurve, ParameterInterval, Point, Shell, Vertex};
    use cadmpeg_ir::units::FinitePoint3;
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let curve_id = CurveId::mint("test:model:curve#local").expect("identity grammar");
    ir.geometry.curves.push(Curve {
        id: curve_id.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0))
                .expect("line carrier"),
        )),
        parameter_range: None,
        source_object: None,
    });
    ir.geometry.coedges[1].use_curve = Some(CoedgeUseCurve {
        curve: curve_id,
        parameter_range: ParameterInterval::new([0.0, 1.0]).expect("ordered interval"),
    });
    let region = ir.geometry.regions[0].id.clone();
    let mut free = Vec::new();
    for (ordinal, position) in [[0.0, 0.0, 12.0], [5.0, 0.0, 12.0]].into_iter().enumerate() {
        let point_id =
            PointId::mint(format!("test:model:point#free{ordinal}")).expect("identity grammar");
        ir.geometry.points.push(Point::new(
            point_id.clone(),
            FinitePoint3::new(Point3::new(position[0], position[1], position[2]))
                .expect("finite point"),
            None,
        ));
        let vertex_id =
            VertexId::mint(format!("test:model:vertex#free{ordinal}")).expect("identity grammar");
        ir.geometry.vertices.push(Vertex {
            id: vertex_id.clone(),
            point: point_id,
            tolerance: None,
        });
        free.push(vertex_id);
    }
    let shell = Shell::with_members(
        ShellId::mint("test:model:shell#free").expect("identity grammar"),
        region,
        Vec::new(),
        free,
    );
    ir.geometry.regions[0].push_shell(shell.id.clone());
    ir.geometry.shells.push(shell);
    ir
}

#[test]
fn a_free_vertex_shell_and_local_curve_state_their_records() {
    let ir = extended_model();
    let profile = transmit_profile();
    let stream = write_transmit_stream(&ir, &profile).expect("the extended model writes");
    let records = match PrimaryRecords::read_source(&stream).expect("the stream frames") {
        PrimaryRead::Framed(records) => records,
        PrimaryRead::UnestablishedBase { base, .. } => panic!("base {base} is unestablished"),
        PrimaryRead::NotPrimary => panic!("the transmit header is not primary"),
    };
    assert_eq!(records.stop_offset(), None, "every extended record frames");
    let kinds: Vec<u16> = records.nodes().map(|node| node.kind()).collect();
    assert!(
        kinds.contains(&133),
        "the local curve trim exists: {kinds:?}"
    );
    let shell_vertex = records
        .nodes()
        .filter(|node| node.kind() == 13)
        .any(|node| node.pointer("vertex").is_some());
    assert!(shell_vertex, "a SHELL states a free-vertex chain");
    let fin_curve = records
        .nodes()
        .filter(|node| node.kind() == 17)
        .any(|node| node.pointer("curve").is_some());
    assert!(fin_curve, "a FIN states a local curve reference");
    let vertex_chain = records
        .nodes()
        .filter(|node| node.kind() == 18)
        .any(|node| node.pointer("next").is_some());
    assert!(vertex_chain, "the free-vertex chain links its vertices");
}

#[test]
fn a_parameter_space_curve_states_its_record_family() {
    let stream = pcurve_stream();
    let records = match PrimaryRecords::read_source(&stream).expect("the stream frames") {
        PrimaryRead::Framed(records) => records,
        PrimaryRead::UnestablishedBase { base, .. } => panic!("base {base} is unestablished"),
        PrimaryRead::NotPrimary => panic!("the transmit header is not primary"),
    };
    assert_eq!(records.stop_offset(), None, "the pcurve records frame");
    let kinds: Vec<u16> = records.nodes().map(|node| node.kind()).collect();
    for expected in [133_u16, 134, 135, 136, 137] {
        assert!(
            kinds.contains(&expected),
            "pcurve node type {expected} is written: {kinds:?}"
        );
    }
}

#[test]
fn a_pcurve_range_trims_a_use_that_states_no_range() {
    let trimmed_count = |range: Option<[f64; 2]>| {
        let mut ir = pcurve_model();
        ir.geometry.coedges[0].pcurves[0].parameter_range = None;
        ir.geometry.pcurves.last_mut().expect("the pcurve").metadata =
            cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
                None,
                range.map(|range| {
                    cadmpeg_ir::units::FiniteVector::new(range).expect("finite range")
                }),
                None,
            );
        let stream = write_transmit_stream(&ir, &transmit_profile())
            .expect("the pcurve states a transmit stream");
        let records = match PrimaryRecords::read_source(&stream).expect("the stream frames") {
            PrimaryRead::Framed(records) => records,
            PrimaryRead::UnestablishedBase { base, .. } => panic!("base {base} is unestablished"),
            PrimaryRead::NotPrimary => panic!("the transmit header is not primary"),
        };
        records
            .nodes()
            .filter(|node| node.kind() == crate::records::node_type::TRIMMED_CURVE)
            .count()
    };
    assert_eq!(trimmed_count(Some([0.25, 0.75])), trimmed_count(None) + 1);
}

#[test]
fn a_nurbs_and_analytic_carrier_family_states_its_records() {
    let stream = carrier_stream();
    let records = match PrimaryRecords::read_source(&stream).expect("the stream frames") {
        PrimaryRead::Framed(records) => records,
        PrimaryRead::UnestablishedBase { base, .. } => panic!("base {base} is unestablished"),
        PrimaryRead::NotPrimary => panic!("the transmit header is not primary"),
    };
    assert_eq!(records.stop_offset(), None, "every carrier record frames");
    let kinds: Vec<u16> = records.nodes().map(|node| node.kind()).collect();
    for expected in [
        31_u16, 32, 45, 51, 52, 53, 54, 124, 125, 126, 127, 128, 134, 135, 136,
    ] {
        assert!(
            kinds.contains(&expected),
            "carrier node type {expected} is written: {kinds:?}"
        );
    }
}

#[test]
fn a_bounded_nurbs_edge_states_its_interval_as_a_trimmed_curve() {
    use crate::xt::node_kind::NodeKind;
    let ir = carrier_model();
    let curve = ir
        .geometry
        .curves
        .last()
        .expect("the NURBS curve")
        .id
        .clone();
    let (graph, trimmed) = bounded_edge_trim(ir, curve, [0.25, 0.75]);
    assert_eq!(trimmed.state.parameters(), [0.25, 0.75]);
    assert!(graph.get(NodeKind::BCurve, trimmed.state.basis()).is_some());
}

/// The trimmed curve that the first edge of `ir` states when it bounds the
/// curve `curve` over `interval`.
fn bounded_edge_trim(
    mut ir: cadmpeg_ir::document::CadIr,
    curve: cadmpeg_ir::ids::CurveId,
    interval: [f64; 2],
) -> (
    crate::xt::topology::Graph,
    crate::xt::topology::TrimmedCurve,
) {
    for edge in &mut ir.geometry.edges {
        edge.set_param_range(None);
    }
    ir.geometry.edges[0].carrier = cadmpeg_ir::topology::EdgeCarrier::Bounded(
        curve,
        cadmpeg_ir::topology::ParameterInterval::new(interval).expect("an interval"),
    );
    let stream = write_transmit_stream(&ir, &transmit_profile()).expect("the edge states a stream");
    let graph = read_back(&stream);
    let [trimmed] = graph.trimmed_curves()[..] else {
        panic!("one trimmed curve")
    };
    assert!(graph
        .of_kind(crate::xt::node_kind::NodeKind::Edge)
        .filter_map(crate::xt::topology::Node::edge_fields)
        .any(|edge| edge.curve.map(u32::from) == Some(trimmed.xmt)));
    (graph, trimmed)
}

#[test]
fn a_bounded_line_edge_states_its_interval_in_metres() {
    let ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let curve = ir.geometry.edges[0]
        .carrier
        .curve()
        .expect("a line")
        .clone();
    let (graph, trimmed) = bounded_edge_trim(ir, curve, [2.0, 10.0]);
    let parameters = trimmed.state.parameters();
    assert!((parameters[0] - 0.002).abs() <= 1.0e-15);
    assert!((parameters[1] - 0.010).abs() <= 1.0e-15);
    assert!(graph
        .get(crate::xt::node_kind::NodeKind::Line, trimmed.state.basis())
        .is_some());
}

#[test]
fn bounded_circle_and_ellipse_edges_state_their_intervals_in_radians() {
    use crate::xt::node_kind::NodeKind;
    let ir = carrier_model();
    let count = ir.geometry.curves.len();
    for (index, node_kind) in [
        (count - 3, NodeKind::Circle),
        (count - 2, NodeKind::Ellipse),
    ] {
        let curve = ir.geometry.curves[index].id.clone();
        let (graph, trimmed) = bounded_edge_trim(ir.clone(), curve, [-0.5, 2.0]);
        assert_eq!(trimmed.state.parameters(), [-0.5, 2.0]);
        assert!(graph.get(node_kind, trimmed.state.basis()).is_some());
    }
}

#[test]
fn an_unbounded_edge_states_no_trimmed_curve() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    for edge in &mut ir.geometry.edges {
        edge.set_param_range(None);
    }
    let stream = write_transmit_stream(&ir, &transmit_profile()).expect("the cube states a stream");
    assert!(read_back(&stream).trimmed_curves().is_empty());
}

#[test]
fn a_face_tolerance_states_its_metre_value() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    ir.geometry.faces[0].tolerance = cadmpeg_ir::scalar::PositiveLength::new(0.025);
    let stream = write_transmit_stream(&ir, &transmit_profile()).expect("the cube states a stream");
    let tolerances: Vec<f64> = read_back(&stream)
        .of_kind(crate::xt::node_kind::NodeKind::Face)
        .filter_map(crate::xt::topology::Node::face_fields)
        .map(crate::xt::topology::FaceFields::tolerance)
        .collect();
    assert_eq!(tolerances.len(), 6);
    assert_eq!(tolerances.iter().filter(|value| **value == 0.0).count(), 5);
    assert!(tolerances
        .iter()
        .any(|value| (value - 0.000_025).abs() <= 1.0e-18));
}

#[test]
fn a_point_node_states_its_base_fields() {
    let stream = cube_stream();
    let ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let records = match PrimaryRecords::read_source(&stream).expect("the stream frames") {
        PrimaryRead::Framed(records) => records,
        PrimaryRead::UnestablishedBase { .. } | PrimaryRead::NotPrimary => {
            panic!("the transmit header is not primary")
        }
    };
    let mut at = records
        .nodes()
        .next()
        .expect("a node follows the header")
        .range()
        .start;
    assert_eq!(&stream[at..at + 2], &[0, 29], "POINT type tag");
    at += 2;
    let identity = walk_pointer(&stream, &mut at);
    let node_id = u32::from_be_bytes(stream[at..at + 4].try_into().expect("four id bytes"));
    at += 4;
    assert_eq!(node_id, identity, "the node id repeats the identity");
    assert_eq!(
        walk_pointer(&stream, &mut at),
        1,
        "null attribute reference"
    );
    assert!(
        walk_pointer(&stream, &mut at) > 1,
        "the point names its owning vertex"
    );
    assert_eq!(walk_pointer(&stream, &mut at), 1, "null next reference");
    assert_eq!(walk_pointer(&stream, &mut at), 1, "null previous reference");
    let position = ir.geometry.points[0].position().get();
    for expected in [position.x, position.y, position.z] {
        let value = f64::from_be_bytes(stream[at..at + 8].try_into().expect("eight real bytes"));
        at += 8;
        assert_eq!(value, expected * 1.0e-3, "metre coordinate");
    }
}

#[test]
fn every_written_node_frames_under_the_base_schema() {
    let stream = cube_stream();
    let records = match PrimaryRecords::read_source(&stream).expect("the stream frames") {
        PrimaryRead::Framed(records) => records,
        PrimaryRead::UnestablishedBase { base, .. } => panic!("base {base} is unestablished"),
        PrimaryRead::NotPrimary => panic!("the transmit header is not primary"),
    };
    let framed: Vec<(u16, usize, usize)> = records
        .nodes()
        .map(|node| (node.kind(), node.range().start, node.range().end))
        .collect();
    assert_eq!(
        records.stop_offset(),
        None,
        "every node frames and the terminator ends the sequence: len {} tail {:?}",
        stream.len(),
        &framed[framed.len().saturating_sub(3)..]
    );
    let kinds: Vec<u16> = records.nodes().map(|node| node.kind()).collect();
    for expected in [12_u16, 13, 14, 15, 16, 17, 18, 19, 29, 30, 50] {
        assert!(
            kinds.contains(&expected),
            "node type {expected} is written: {kinds:?}"
        );
    }
    assert_eq!(
        records.nodes().last().map(|node| node.range().end),
        Some(stream.len() - 4)
    );
}

/// Tolerance of a parameter-space coordinate evaluated on a written circle.
const CIRCLE_UV_TOLERANCE: f64 = 1.0e-12;

#[test]
fn quarter_arcs_evaluate_the_circle_at_the_mapped_angle() {
    use super::{quarter_arc_poles, PcurveParameters};
    use cadmpeg_ir::math::Point2;

    let center = [0.5, -2.0];
    let axes = [[0.6, 0.8], [-0.8, 0.6]];
    let radius = 3.0;
    let quarter = std::f64::consts::FRAC_PI_2;
    for start in [0.0, -quarter, 3.0 * quarter] {
        let (points, weights): (Vec<Point2>, Vec<f64>) = quarter_arc_poles(
            center,
            axes.map(|axis| axis.map(|value| radius * value)),
            start,
            4,
        )
        .into_iter()
        .map(|([u, v], weight)| (Point2::new(u, v), weight))
        .unzip();
        let knots: Vec<f64> = [0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0]
            .into_iter()
            .map(|index| start + index * quarter)
            .collect();
        let parameters = PcurveParameters::QuarterArcs { start, arcs: 4 };
        for step in 0..=16_u8 {
            let angle = start + std::f64::consts::TAU * f64::from(step) / 16.0;
            let expected = [
                center[0] + radius * (angle.cos() * axes[0][0] + angle.sin() * axes[1][0]),
                center[1] + radius * (angle.cos() * axes[0][1] + angle.sin() * axes[1][1]),
            ];
            let arena = cadmpeg_core::decode::DecodeArena::new();
            let policy = cadmpeg_core::decode::DecodePolicy::service();
            let (ctx, _) =
                cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
                    .expect("a decode context");
            let point = cadmpeg_ir::eval::nurbs_pcurve_uv(
                &ctx,
                2,
                &knots,
                &points,
                Some(&weights),
                parameters.written(angle),
            )
            .expect("a circle point")
            .get();
            assert!(
                (point.u - expected[0]).abs() <= CIRCLE_UV_TOLERANCE
                    && (point.v - expected[1]).abs() <= CIRCLE_UV_TOLERANCE,
                "start {start}, angle {angle}: {point:?} != {expected:?}"
            );
        }
    }
}

/// Evaluate a parameter-space B-spline at `parameter`.
fn written_pcurve_uv(
    degree: u32,
    knots: &[f64],
    poles: &[([f64; 2], f64)],
    rational: bool,
    parameter: f64,
) -> cadmpeg_ir::math::Point2 {
    use cadmpeg_ir::math::Point2;

    let (points, weights): (Vec<Point2>, Vec<f64>) = poles
        .iter()
        .map(|([u, v], weight)| (Point2::new(*u, *v), *weight))
        .unzip();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
        .expect("a decode context");
    cadmpeg_ir::eval::nurbs_pcurve_uv(
        &ctx,
        degree,
        knots,
        &points,
        rational.then_some(weights.as_slice()),
        parameter,
    )
    .expect("a pcurve point")
    .get()
}

#[test]
fn quarter_arcs_evaluate_a_skew_harmonic_curve_at_the_mapped_angle() {
    use super::{quarter_arc_poles, PcurveParameters};

    let center = [1.5, 0.25];
    let axes = [[2.0, 0.5], [-0.3, 0.7]];
    let quarter = std::f64::consts::FRAC_PI_2;
    for start in [0.0, -quarter, 2.0 * quarter] {
        let poles = quarter_arc_poles(center, axes, start, 4);
        let knots: Vec<f64> = [0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0]
            .into_iter()
            .map(|index| start + index * quarter)
            .collect();
        let parameters = PcurveParameters::QuarterArcs { start, arcs: 4 };
        for step in 0..=16_u8 {
            let angle = start + std::f64::consts::TAU * f64::from(step) / 16.0;
            let expected = [
                center[0] + angle.cos() * axes[0][0] + angle.sin() * axes[1][0],
                center[1] + angle.cos() * axes[0][1] + angle.sin() * axes[1][1],
            ];
            let point = written_pcurve_uv(2, &knots, &poles, true, parameters.written(angle));
            assert!(
                (point.u - expected[0]).abs() <= CIRCLE_UV_TOLERANCE
                    && (point.v - expected[1]).abs() <= CIRCLE_UV_TOLERANCE,
                "start {start}, angle {angle}: {point:?} != {expected:?}"
            );
        }
    }
}

#[test]
fn a_parabola_segment_keeps_the_parabola_parameter() {
    use super::parabola_poles;

    let vertex = [0.5, -1.0];
    let axes = [[0.6, 0.8], [-0.8, 0.6]];
    let focal = 0.75;
    let extent = [-1.25, 2.5];
    let poles: Vec<([f64; 2], f64)> = parabola_poles(vertex, axes, focal, extent)
        .into_iter()
        .map(|pole| (pole, 1.0))
        .collect();
    let knots = [
        extent[0], extent[0], extent[0], extent[1], extent[1], extent[1],
    ];
    for step in 0..=8_u8 {
        let t = extent[0] + (extent[1] - extent[0]) * f64::from(step) / 8.0;
        let axial = t * t / (4.0 * focal);
        let expected = [
            vertex[0] + axial * axes[0][0] + t * axes[1][0],
            vertex[1] + axial * axes[0][1] + t * axes[1][1],
        ];
        let point = written_pcurve_uv(2, &knots, &poles, false, t);
        assert!(
            (point.u - expected[0]).abs() <= CIRCLE_UV_TOLERANCE
                && (point.v - expected[1]).abs() <= CIRCLE_UV_TOLERANCE,
            "t {t}: {point:?} != {expected:?}"
        );
    }
}

/// The unit cube with one rolling-ball blend of signed radius `radius` on its
/// first two plane surfaces about its first curve, the second support offset
/// on the reversed side, and `supports` replacing the support pair when given.
fn blend_model(
    radius: f64,
    supports: Option<[Option<cadmpeg_ir::geometry::blends::BlendSupport>; 2]>,
) -> cadmpeg_ir::document::CadIr {
    use cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload;
    use cadmpeg_ir::geometry::{
        blends::BlendCrossSection, blends::BlendRadiusLaw, blends::BlendSupport,
        legacy_cache::CacheContract, procedural_surfaces::ProceduralSurfaceDefinition,
        ProceduralSurface, Surface, SurfaceGeometry,
    };
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let supports = supports.unwrap_or_else(|| {
        [
            Some(BlendSupport {
                surface: ir.geometry.surfaces[0].id.clone(),
                reversed: radius.is_sign_negative(),
            }),
            Some(BlendSupport {
                surface: ir.geometry.surfaces[1].id.clone(),
                reversed: !radius.is_sign_negative(),
            }),
        ]
    });
    let construction =
        cadmpeg_ir::ids::ProceduralSurfaceId::mint("test:model:blend#0").expect("identity grammar");
    let surface =
        cadmpeg_ir::ids::SurfaceId::mint("test:model:blend-surf#0").expect("identity grammar");
    let blend = BlendSurfacePayload::try_new(
        supports,
        Some(ir.geometry.curves[0].id.clone()),
        BlendRadiusLaw::Constant {
            signed_radius: cadmpeg_ir::scalar::Length::new(radius).expect("a finite radius"),
        },
        BlendCrossSection::Circular,
        CacheContract::from_form(None),
    )
    .expect("a constant-radius blend");
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Blend(blend),
        None,
    ));
    ir.geometry.surfaces.push(Surface {
        id: surface,
        geometry: SurfaceGeometry::Procedural {
            construction,
            cache: None,
        },
        source_object: None,
    });
    ir
}

#[test]
fn a_rolling_ball_blend_states_its_blend_surf_fields() {
    let ir = blend_model(2.0, None);
    let stream =
        write_transmit_stream(&ir, &transmit_profile()).expect("the blend states a stream");
    let records = match PrimaryRecords::read_source(&stream).expect("the stream frames") {
        PrimaryRead::Framed(records) => records,
        PrimaryRead::UnestablishedBase { base, .. } => panic!("base {base} is unestablished"),
        PrimaryRead::NotPrimary => panic!("the transmit header is not primary"),
    };
    assert_eq!(records.stop_offset(), None, "every node frames");
    let blend = records
        .nodes()
        .find(|node| node.kind() == crate::records::node_type::BLEND_SURF)
        .expect("a BLEND_SURF node");
    assert_eq!(blend.char("blend_type"), Some(b'R'));
    assert_eq!(blend.char("sense"), Some(b'+'));
    let supports = blend.pointer_array::<2>("surface").expect("two supports");
    let planes: Vec<u32> = records
        .nodes()
        .filter(|node| node.kind() == crate::records::node_type::PLANE)
        .map(|node| node.index())
        .collect();
    assert_eq!(
        &planes[..2],
        &supports,
        "the supports name the first two planes"
    );
    let lines: Vec<u32> = records
        .nodes()
        .filter(|node| node.kind() == crate::records::node_type::LINE)
        .map(|node| node.index())
        .collect();
    assert_eq!(
        blend.pointer("spine"),
        Some(lines[0]),
        "the spine names the first line"
    );
    assert_eq!(
        blend.real_array::<2>("range"),
        Some([2.0e-3, -2.0e-3]),
        "signed metre offsets of the forward and reversed supports"
    );
    assert_eq!(blend.real_array::<2>("thumb_weight"), Some([1.0, 1.0]));
    assert_eq!(blend.pointer_array::<2>("boundary"), Some([1, 1]));
    assert_eq!(blend.pointer("start"), Some(1));
    assert_eq!(blend.pointer("end"), Some(1));
}

#[test]
fn a_negative_blend_radius_states_a_negative_first_range() {
    let ir = blend_model(-2.0, None);
    let stream =
        write_transmit_stream(&ir, &transmit_profile()).expect("the blend states a stream");
    let PrimaryRead::Framed(records) = PrimaryRecords::read_source(&stream).expect("frames") else {
        panic!("the transmit header is not primary");
    };
    let blend = records
        .nodes()
        .find(|node| node.kind() == crate::records::node_type::BLEND_SURF)
        .expect("a BLEND_SURF node");
    assert_eq!(blend.real_array::<2>("range"), Some([-2.0e-3, 2.0e-3]));
}

#[test]
fn a_zero_radius_blend_states_the_signed_zero_ranges_of_an_edge_canal() {
    let ir = blend_model(0.0, None);
    let stream =
        write_transmit_stream(&ir, &transmit_profile()).expect("the edge canal states a stream");
    let PrimaryRead::Framed(records) = PrimaryRecords::read_source(&stream).expect("frames") else {
        panic!("the transmit header is not primary");
    };
    let blend = records
        .nodes()
        .find(|node| node.kind() == crate::records::node_type::BLEND_SURF)
        .expect("a BLEND_SURF node");
    let range = blend.real_array::<2>("range").expect("two ranges");
    assert_eq!(range.map(f64::to_bits), [0.0_f64, -0.0].map(f64::to_bits));
}

#[test]
fn a_blend_without_a_support_surface_is_refused() {
    let ir = blend_model(2.0, Some([None, None]));
    let error = write_transmit_stream(&ir, &transmit_profile()).expect_err("no support surface");
    let cadmpeg_core::CodecError::NotImplemented(reason) = error else {
        panic!("the refusal is not a writer refusal: {error:?}");
    };
    assert!(
        reason.contains("states no surface for a support"),
        "the refusal names the missing support: {reason}"
    );
}

#[test]
fn a_blend_whose_radius_sign_disagrees_with_its_first_support_states_the_side_signs() {
    let base = blend_model(2.0, None);
    let supports = [0, 1].map(|index| {
        Some(cadmpeg_ir::geometry::blends::BlendSupport {
            surface: base.geometry.surfaces[index].id.clone(),
            reversed: true,
        })
    });
    let ir = blend_model(2.0, Some(supports));
    assert_eq!(
        crate::xt::encode::writable_model(&ir)
            .expect("the model is writable")
            .restated_blend_radii
            .len(),
        1
    );
    let stream =
        write_transmit_stream(&ir, &transmit_profile()).expect("the blend states its sides");
    let records = match PrimaryRecords::read_source(&stream).expect("the stream frames") {
        PrimaryRead::Framed(records) => records,
        PrimaryRead::UnestablishedBase { base, .. } => panic!("base {base} is unestablished"),
        PrimaryRead::NotPrimary => panic!("the transmit header is not primary"),
    };
    let blend = records
        .nodes()
        .find(|node| node.kind() == crate::records::node_type::BLEND_SURF)
        .expect("a BLEND_SURF node");
    let range = blend.real_array::<2>("range").expect("two ranges");
    assert!(
        range.iter().all(|value| value.is_sign_negative()),
        "{range:?}"
    );
}

/// The unit cube with its first edge on a parametric surface curve whose
/// degree-1 pcurve spans `[0, 2]` and whose construction states `range`.
fn surface_curve_model(range: [f64; 2]) -> cadmpeg_ir::document::CadIr {
    surface_curve_model_with(range, false, 1)
}

/// [`surface_curve_model`] with a periodic or open pcurve of `degree` 1 or 2
/// on the parameter domain `[0, 2]`.
fn surface_curve_model_with(
    range: [f64; 2],
    periodic: bool,
    degree: u32,
) -> cadmpeg_ir::document::CadIr {
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
    use cadmpeg_ir::geometry::{
        intersection_curves::IntcurveSupportContext, intersection_curves::IntcurveSupportSide,
        procedural_curves::ProceduralCurveDefinition, surface_curves::SurfaceCurveFamily, Curve,
        CurveGeometry, ProceduralCurve,
    };
    use cadmpeg_ir::math::Point2;
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let edge = ir.geometry.edges[0].id.clone();
    let owner_loop = ir
        .geometry
        .coedges
        .iter()
        .find(|coedge| coedge.edge == edge)
        .expect("a coedge of the edge")
        .owner_loop
        .clone();
    let surface = ir
        .geometry
        .faces
        .iter()
        .find(|face| face.loops.stated().any(|loop_id| *loop_id == owner_loop))
        .expect("the face of the coedge")
        .surface
        .clone();
    let (knots, poles) = if degree == 1 {
        (
            vec![0.0, 0.0, 2.0, 2.0],
            vec![Point2::new(0.0, 0.0), Point2::new(2.0, 0.0)],
        )
    } else {
        (
            vec![0.0, 0.0, 0.0, 2.0, 2.0, 2.0],
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 1.0),
                Point2::new(2.0, 0.0),
            ],
        )
    };
    let pcurve =
        PcurveNurbs::from_lanes(degree, knots, poles, None, periodic).expect("NURBS pcurve");
    let curve =
        cadmpeg_ir::ids::CurveId::mint("test:model:crv#surface-curve").expect("identity grammar");
    let construction =
        cadmpeg_ir::ids::ProceduralCurveId::mint("test:model:construction#surface-curve")
            .expect("identity grammar");
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: curve.clone(),
        geometry: CurveGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
        source_object: None,
    });
    ir.geometry
        .add_procedural_curve(
            &curve,
            ProceduralCurve::new(
                construction,
                ProceduralCurveDefinition::SurfaceCurve {
                    family: SurfaceCurveFamily::Parametric {
                        context: IntcurveSupportContext::try_new(
                            [
                                IntcurveSupportSide {
                                    surface: Some(surface),
                                    pcurve: Some(PcurveGeometry::Nurbs { nurbs: pcurve }.into()),
                                },
                                IntcurveSupportSide {
                                    surface: None,
                                    pcurve: None,
                                },
                            ],
                            range,
                            [Vec::new(), Vec::new(), Vec::new()],
                        )
                        .expect("support context"),
                        tail: None,
                    },
                    fit_tolerance: None,
                },
            ),
        )
        .expect("the construction attaches");
    ir.geometry.edges[0].carrier = cadmpeg_ir::topology::EdgeCarrier::unbounded(Some(curve));
    ir
}

#[test]
fn a_surface_curve_on_part_of_its_pcurve_states_a_trimmed_curve() {
    let kinds = |range: [f64; 2]| {
        let stream = write_transmit_stream(&surface_curve_model(range), &transmit_profile())
            .expect("the surface curve states a stream");
        let PrimaryRead::Framed(records) = PrimaryRecords::read_source(&stream).expect("frames")
        else {
            panic!("the transmit header is not primary");
        };
        let count = |kind: u16| records.nodes().filter(|node| node.kind() == kind).count();
        (
            count(crate::records::node_type::TRIMMED_CURVE),
            count(crate::records::node_type::SP_CURVE),
        )
    };
    let (full_trimmed, full_surface) = kinds([0.0, 2.0]);
    assert_eq!(kinds([0.5, 1.5]), (full_trimmed + 1, full_surface));
}

#[test]
fn a_pcurve_on_a_procedural_surface_states_unscaled_parameters() {
    use super::{pcurve_unit_class, serialized_pcurve_uv};
    let ir = blend_model(2.0, None);
    let blend = &ir
        .geometry
        .surfaces
        .last()
        .expect("the blend surface")
        .geometry;
    let plane = &ir.geometry.surfaces[0].geometry;
    let profile = transmit_profile();
    let uv = [0.25, 3.0];
    assert_eq!(
        serialized_pcurve_uv(pcurve_unit_class(blend), &profile, uv),
        uv
    );
    assert_eq!(
        serialized_pcurve_uv(pcurve_unit_class(plane), &profile, uv),
        [0.25e-3, 3.0e-3]
    );
}

/// Tolerance of a unit direction length the writer derives in binary64.
const DERIVED_UNIT_LENGTH_TOLERANCE: f64 = 1.0e-12;

/// Tolerance of a millimetre distance after the metre round trip.
const METRE_ROUND_TRIP_TOLERANCE: f64 = 1.0e-12;

fn example_cube() -> cadmpeg_ir::document::CadIr {
    cadmpeg_ir::examples::unit_cube().expect("the example cube")
}

/// `ir` with one more cacheless procedural surface over `definition`.
fn derived_model(
    mut ir: cadmpeg_ir::document::CadIr,
    definition: impl FnOnce(
        &cadmpeg_ir::document::CadIr,
    )
        -> cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition,
) -> cadmpeg_ir::document::CadIr {
    use cadmpeg_ir::geometry::{ProceduralSurface, Surface, SurfaceGeometry};
    let ordinal = ir.geometry.procedural_surfaces.len();
    let construction =
        cadmpeg_ir::ids::ProceduralSurfaceId::mint(format!("test:model:derived#{ordinal}"))
            .expect("identity grammar");
    let surface = cadmpeg_ir::ids::SurfaceId::mint(format!("test:model:derived-surf#{ordinal}"))
        .expect("identity grammar");
    let definition = definition(&ir);
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        definition,
        None,
    ));
    ir.geometry.surfaces.push(Surface {
        id: surface,
        geometry: SurfaceGeometry::Procedural {
            construction,
            cache: None,
        },
        source_object: None,
    });
    ir
}

fn framed(stream: &[u8]) -> PrimaryRecords<'_> {
    match PrimaryRecords::read_source(stream).expect("the stream frames") {
        PrimaryRead::Framed(records) => records,
        PrimaryRead::UnestablishedBase { base, .. } => panic!("base {base} is unestablished"),
        PrimaryRead::NotPrimary => panic!("the transmit header is not primary"),
    }
}

/// The decoder's topology graph of a written stream.
fn read_back(stream: &[u8]) -> crate::xt::topology::Graph {
    crate::xt::topology::Graph::parse_source(
        stream,
        &crate::xt::layout_profile::ParasolidFixedLayout,
    )
    .expect("the written stream parses")
}

/// The indices of the written nodes of `kind`, in stream order.
fn indices_of(records: &PrimaryRecords<'_>, kind: u16) -> Vec<u32> {
    records
        .nodes()
        .filter(|node| node.kind() == kind)
        .map(|node| node.index())
        .collect()
}

fn linear_sweep(
    ir: &cadmpeg_ir::document::CadIr,
    direction: [f64; 3],
) -> cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition {
    cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::LinearSweep(
        cadmpeg_ir::geometry::surface_payloads::LinearSweepSurfaceConstruction::try_new(
            ir.geometry.curves[0].id.clone(),
            cadmpeg_ir::math::Vector3::new(direction[0], direction[1], direction[2]),
        )
        .expect("a sweep direction"),
    )
}

#[test]
fn a_linear_sweep_states_its_swept_surf_fields_and_reads_back() {
    let ir = derived_model(example_cube(), |ir| linear_sweep(ir, [0.0, 0.6, 0.8]));
    let stream =
        write_transmit_stream(&ir, &transmit_profile()).expect("the sweep states a stream");
    let records = framed(&stream);
    assert_eq!(records.stop_offset(), None, "every node frames");
    let swept = records
        .nodes()
        .find(|node| node.kind() == crate::records::node_type::SWEPT_SURF)
        .expect("a SWEPT_SURF node");
    let lines = indices_of(&records, crate::records::node_type::LINE);
    assert_eq!(swept.char("sense"), Some(b'+'));
    assert_eq!(swept.pointer("section"), Some(lines[0]));
    assert_eq!(swept.vector("sweep"), Some([0.0, 0.6, 0.8]));
    assert_eq!(swept.is_null("scale"), Some(true));
    let [read] = read_back(&stream).swept_surfaces()[..] else {
        panic!("one swept surface reads back");
    };
    assert_eq!(read.xmt, swept.index());
    assert_eq!(read.section, lines[0]);
    assert_eq!(
        *read.direction.as_raw(),
        cadmpeg_ir::math::Vector3::new(0.0, 0.6, 0.8)
    );
}

#[test]
fn an_axis_revolution_states_a_full_spun_surf_and_reads_back() {
    use cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction;
    use cadmpeg_ir::math::{Point3, Vector3};
    let ir = derived_model(example_cube(), |ir| {
        cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::AxisRevolution(
            AxisRevolutionSurfaceConstruction::try_new(
                ir.geometry.curves[0].id.clone(),
                Point3::new(1.0, 2.0, 3.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .expect("an admitted axis"),
        )
    });
    let stream = write_transmit_stream(&ir, &transmit_profile()).expect("the spin states a stream");
    let records = framed(&stream);
    assert_eq!(records.stop_offset(), None, "every node frames");
    let spun = records
        .nodes()
        .find(|node| node.kind() == crate::records::node_type::SPUN_SURF)
        .expect("a SPUN_SURF node");
    let lines = indices_of(&records, crate::records::node_type::LINE);
    assert_eq!(spun.pointer("profile"), Some(lines[0]));
    assert_eq!(spun.vector("base"), Some([1.0e-3, 2.0e-3, 3.0e-3]));
    assert_eq!(spun.vector("axis"), Some([0.0, 0.0, 1.0]));
    for limit in ["start", "end"] {
        assert_eq!(spun.is_null_vector(limit), Some(true), "{limit}");
    }
    for limit in ["start_param", "end_param", "scale"] {
        assert_eq!(spun.is_null(limit), Some(true), "{limit}");
    }
    let x_axis = spun.vector("x_axis").expect("an x_axis");
    assert!(
        (x_axis[0].hypot(x_axis[1]).hypot(x_axis[2]) - 1.0).abs() <= DERIVED_UNIT_LENGTH_TOLERANCE
    );
    assert_eq!(x_axis[2], 0.0, "the x_axis is perpendicular to the axis");
    let [read] = read_back(&stream).spun_surfaces()[..] else {
        panic!("one spun surface reads back");
    };
    assert_eq!(read.profile, lines[0]);
    assert_eq!(read.base, [1.0e-3, 2.0e-3, 3.0e-3]);
    assert_eq!(*read.axis.as_raw(), Vector3::new(0.0, 0.0, 1.0));
    assert!(read.full_revolution);
}

fn surfaces_by_id(
    ir: &cadmpeg_ir::document::CadIr,
) -> std::collections::BTreeMap<&cadmpeg_ir::ids::SurfaceId, &cadmpeg_ir::geometry::Surface> {
    ir.geometry
        .surfaces
        .iter()
        .map(|surface| (&surface.id, surface))
        .collect()
}

#[test]
fn an_offset_of_an_axis_revolution_states_the_distance_along_the_profile_then_angle_normal() {
    use cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction;
    use cadmpeg_ir::math::{Point3, Vector3};
    let revolution = derived_model(example_cube(), |ir| {
        cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::AxisRevolution(
            AxisRevolutionSurfaceConstruction::try_new(
                ir.geometry.curves[0].id.clone(),
                Point3::new(1.0, 2.0, 3.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .expect("an admitted axis"),
        )
    });
    let ir = derived_model(revolution, |ir| {
        offset(
            ir.geometry
                .surfaces
                .last()
                .expect("the revolution")
                .id
                .clone(),
            2.0,
            None,
            true,
        )
    });
    let stream =
        write_transmit_stream(&ir, &transmit_profile()).expect("the offset states a stream");
    let read = read_back(&stream).offset_surfaces();
    let [offset] = read.as_slice() else {
        panic!("one offset surface reads back");
    };
    assert!(
        (offset.state.distance().get() + 2.0).abs() <= METRE_ROUND_TRIP_TOLERANCE,
        "{}",
        offset.state.distance().get()
    );
}

#[test]
fn a_face_on_an_axis_revolution_states_the_sense_against_the_profile_then_angle_normal() {
    use cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::Sense;
    let revolution = derived_model(example_cube(), |ir| {
        cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::AxisRevolution(
            AxisRevolutionSurfaceConstruction::try_new(
                ir.geometry.curves[0].id.clone(),
                Point3::new(1.0, 2.0, 3.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .expect("an admitted axis"),
        )
    });
    let mut ir = derived_model(revolution, |ir| {
        offset(
            ir.geometry
                .surfaces
                .last()
                .expect("the revolution")
                .id
                .clone(),
            2.0,
            None,
            true,
        )
    });
    let count = ir.geometry.surfaces.len();
    let spun = ir.geometry.surfaces[count - 2].id.clone();
    let offset_surface = ir.geometry.surfaces[count - 1].id.clone();
    let plane_sense = ir.geometry.faces[2].sense;
    ir.geometry.faces[0].surface = spun;
    ir.geometry.faces[0].sense = Sense::Forward;
    ir.geometry.faces[1].surface = offset_surface;
    ir.geometry.faces[1].sense = Sense::Reversed;
    let stream = write_transmit_stream(&ir, &transmit_profile()).expect("the faces state a stream");
    let records = framed(&stream);
    let faces: Vec<u8> = records
        .nodes()
        .filter(|node| node.kind() == crate::records::node_type::FACE)
        .map(|node| node.char("sense").expect("a FACE sense"))
        .collect();
    let stated = |sense: Sense| match sense {
        Sense::Forward => b'+',
        Sense::Reversed => b'-',
    };
    assert_eq!(
        faces[0], b'-',
        "a forward model face is reversed against the spun normal"
    );
    assert_eq!(
        faces[1], b'+',
        "the offset of a revolution inherits its transposed normal"
    );
    assert_eq!(faces[2], stated(plane_sense));
    let graph = read_back(&stream);
    let face_nodes: Vec<_> = graph
        .of_kind(crate::xt::node_kind::NodeKind::Face)
        .collect();
    for (node, model) in face_nodes.iter().zip([Sense::Forward, Sense::Reversed]) {
        let fields = node.face_fields().expect("FACE fields");
        assert_eq!(crate::xt::project::face_sense(&graph, &fields), model);
    }
}

#[test]
fn an_offset_of_a_derived_surface_states_its_offset_surf_fields_and_reads_back() {
    let ir = derived_model(example_cube(), |ir| linear_sweep(ir, [0.0, 0.0, 1.0]));
    let swept = ir.geometry.surfaces.last().expect("the sweep").id.clone();
    let ir = derived_model(ir, |_| offset(swept, -2.5, None, true));
    let stream =
        write_transmit_stream(&ir, &transmit_profile()).expect("the offset states a stream");
    let records = framed(&stream);
    assert_eq!(records.stop_offset(), None, "every node frames");
    let node = records
        .nodes()
        .find(|node| node.kind() == crate::records::node_type::OFFSET_SURF)
        .expect("an OFFSET_SURF node");
    let [sweep] = indices_of(&records, crate::records::node_type::SWEPT_SURF)[..] else {
        panic!("one SWEPT_SURF node");
    };
    assert_eq!(node.char("check"), Some(b'U'));
    assert_eq!(node.logical("true_offset"), Some(false));
    assert_eq!(node.pointer("surface"), Some(sweep));
    assert_eq!(node.real("offset"), Some(-2.5e-3));
    assert_eq!(node.is_null("scale"), Some(true));
    let [read] = read_back(&stream).offset_surfaces()[..] else {
        panic!("one offset surface reads back");
    };
    assert_eq!(read.state.support(), sweep);
    assert!((read.state.distance().get() + 2.5).abs() <= METRE_ROUND_TRIP_TOLERANCE);
}

#[test]
fn an_offset_with_a_parameter_sense_is_refused() {
    let ir = derived_model(example_cube(), |ir| {
        offset(ir.geometry.surfaces[0].id.clone(), 1.0, Some(1), true)
    });
    let error = write_transmit_stream(&ir, &transmit_profile())
        .expect_err("an OFFSET_SURF states no parameter sense");
    assert!(error.to_string().contains("parameter sense"), "{error}");
}

#[test]
fn an_offset_bounded_at_its_support_domain_states_an_offset_surf() {
    let ir = derived_model(example_cube(), |ir| {
        offset(ir.geometry.surfaces[0].id.clone(), 1.0, None, false)
    });
    let stream =
        write_transmit_stream(&ir, &transmit_profile()).expect("the offset states a stream");
    let [read] = read_back(&stream).offset_surfaces()[..] else {
        panic!("one offset surface reads back");
    };
    assert!((read.state.distance().get() - 1.0).abs() <= METRE_ROUND_TRIP_TOLERANCE);
}

#[test]
fn a_surface_curve_on_a_swept_surface_names_its_swept_surf() {
    use cadmpeg_ir::geometry::{ProceduralSurface, SurfaceGeometry};
    let mut ir = surface_curve_model([0.0, 2.0]);
    let support = ir
        .geometry
        .procedural_curves
        .iter()
        .find_map(|procedural| match procedural.definition() {
            cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::SurfaceCurve {
                family:
                    cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily::Parametric {
                        context, ..
                    },
                ..
            } => context.sides()[0].surface.clone(),
            _ => None,
        })
        .expect("the surface-curve support");
    let construction = cadmpeg_ir::ids::ProceduralSurfaceId::mint("test:model:swept#support")
        .expect("identity grammar");
    let sweep = linear_sweep(&ir, [0.0, 0.0, 1.0]);
    ir.geometry
        .procedural_surfaces
        .push(ProceduralSurface::new(construction.clone(), sweep, None));
    ir.geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id == support)
        .expect("the support surface")
        .geometry = SurfaceGeometry::Procedural {
        construction,
        cache: None,
    };
    let stream =
        write_transmit_stream(&ir, &transmit_profile()).expect("the surface curve states a stream");
    let records = framed(&stream);
    let [swept] = indices_of(&records, crate::records::node_type::SWEPT_SURF)[..] else {
        panic!("one SWEPT_SURF node");
    };
    let surface_curve = records
        .nodes()
        .find(|node| node.kind() == crate::records::node_type::SP_CURVE)
        .expect("an SP_CURVE node");
    assert_eq!(surface_curve.pointer("surface"), Some(swept));
}

#[test]
fn a_periodic_pcurve_admits_a_surface_curve_range_beyond_one_period() {
    let stream = write_transmit_stream(
        &surface_curve_model_with([-0.5, 1.5], true, 1),
        &transmit_profile(),
    )
    .expect("a periodic pcurve wraps the trimmed interval");
    let records = framed(&stream);
    assert!(records
        .nodes()
        .any(|node| node.kind() == crate::records::node_type::TRIMMED_CURVE));
}

#[test]
fn a_degree_one_pcurve_admits_a_surface_curve_range_beyond_its_domain() {
    let stream = write_transmit_stream(&surface_curve_model([-0.5, 2.5]), &transmit_profile())
        .expect("a degree-1 pcurve extends as its line");
    let records = framed(&stream);
    assert!(records
        .nodes()
        .any(|node| node.kind() == crate::records::node_type::TRIMMED_CURVE));
}

#[test]
fn a_curved_open_pcurve_range_beyond_its_domain_states_the_decoded_trim() {
    let stream = write_transmit_stream(
        &surface_curve_model_with([0.5, 2.5], false, 2),
        &transmit_profile(),
    )
    .expect("the trim interval is written as decoded");
    let records = framed(&stream);
    let trim = records
        .nodes()
        .find(|node| node.kind() == crate::records::node_type::TRIMMED_CURVE)
        .expect("a TRIMMED_CURVE node");
    let parameters = [trim.real("parm_1"), trim.real("parm_2")];
    assert_eq!(parameters, [Some(0.5), Some(2.5)]);
}

#[test]
fn a_pcurve_range_that_rounds_to_its_domain_states_no_fin_trim() {
    use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs};
    use cadmpeg_ir::topology::PcurveUse;
    let first = 0.002_246_298_688_154_65;
    let last = 0.006_651_311_647_801_833;
    let pcurve = |range: [f64; 2]| Pcurve {
        id: cadmpeg_ir::ids::PcurveId::mint("test:model:pcurve#chart").expect("identity grammar"),
        geometry: PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::from_lanes(
                1,
                vec![first, first, last, last],
                vec![
                    cadmpeg_ir::math::Point2::new(0.0, 0.0),
                    cadmpeg_ir::math::Point2::new(1.0, 0.0),
                ],
                None,
                false,
            )
            .expect("degree-1 pcurve"),
        },
        metadata: PcurveMetadata::general(
            None,
            Some(cadmpeg_ir::units::FiniteVector::new(range).expect("finite range")),
            None,
        ),
    };
    let use_ = PcurveUse {
        pcurve: cadmpeg_ir::ids::PcurveId::mint("test:model:pcurve#chart")
            .expect("identity grammar"),
        isoparametric: None,
        parameter_range: None,
    };
    let rounded = pcurve([first, last - last * f64::EPSILON]);
    assert_eq!(super::use_interval(&use_, Some(&rounded)), None);
    let narrower = [first, 0.5 * (first + last)];
    assert_eq!(
        super::use_interval(&use_, Some(&pcurve(narrower))),
        Some(narrower)
    );
}

mod offset_fixture;
mod offset_sense;
mod sweep_vector;
mod swept_sense;
