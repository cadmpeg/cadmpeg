// SPDX-License-Identifier: Apache-2.0
use super::super::*;
use super::{a5_frame, b2_frame, compact_ref};
use cadmpeg_ir::eval::admission::EvaluationAdmission;

struct Bound {
    count: usize,
    geometry: SurfaceGeometry,
    notes: Vec<cadmpeg_ir::report::loss::LossNote>,
}

fn bind_face(stream: &[u8], face_address: u64) -> Bound {
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::ids::SurfaceId;

    let records = crate::wire::records::consolidated_records(stream);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(stream, &arena, &policy)
        .expect("context");
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface {
        source_object: Some(
            crate::assemble::cgm_source_key("carrier", format_args!("{face_address:06x}"))
                .expect("key"),
        ),
        ..Surface::new(
            SurfaceId::mint("catia:test:surf#face").expect("id"),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
        )
    });
    let mut annotations = AnnotationBuilder::new();
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let journal = AllocationJournal::with_sources(stream, &[], &records);
    let face_carriers = unique_5f_carriers(stream, &[], &records, &journal);
    let count = bind_journal_standard_surfaces(
        &ctx,
        &mut ir,
        &mut annotations,
        JournalCarrierSource {
            data: stream,
            sources: &[],
            records: &records,
            journal: &journal,
            face_carriers: &face_carriers,
            a5_carriers: &[],
            tables: &FileCarrierTables::default(),
        },
        &mut refusal,
    )
    .expect("no resource error");
    Bound {
        count,
        geometry: ir.geometry.surfaces[0].geometry.clone(),
        notes: refusal.take_notes(),
    }
}

fn loop_frame(surface: u32) -> Vec<u8> {
    b2_frame(
        0x62,
        0x05,
        &[0x85, 0x05, 0x05, 0x05, 0x05, compact_ref(surface), 0x01],
    )
}

fn face_stream(surface_records: &[Vec<u8>], terminal: &[u8]) -> Vec<u8> {
    let mut node = vec![0x82, 0x05, 0x03];
    node.extend_from_slice(terminal);
    let mut stream = surface_records.concat();
    stream.extend_from_slice(&b2_frame(0x5f, 0x05, &node));
    stream.extend_from_slice(&loop_frame(2));
    stream
}

fn is_unbound(bound: &Bound) -> bool {
    bound.count == 0
        && matches!(
            bound.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None })
        )
}

fn line_curve_payload() -> Vec<u8> {
    let mut curve_pl = vec![0x05, 0x09, 0x0c];
    for k in [0.0_f64, 10.0] {
        curve_pl.extend_from_slice(&k.to_le_bytes());
    }
    curve_pl.push(0x01);
    for v in [0.0_f64, 0.0, 0.0, 10.0, 0.0, 0.0] {
        curve_pl.extend_from_slice(&v.to_le_bytes());
    }
    curve_pl.extend_from_slice(&[0x05, 0x05]);
    for v in [0.0_f64, 10.0, 1.0, 0.0] {
        curve_pl.extend_from_slice(&v.to_le_bytes());
    }
    curve_pl.extend_from_slice(&[0x00, 0x07]);
    curve_pl
}

fn u32_guide_payload(guides: [f64; 2]) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(&2_u32.to_le_bytes());
    payload.extend_from_slice(&5_u32.to_le_bytes());
    payload.extend_from_slice(&2_u32.to_le_bytes());
    payload.push(0x04);
    for knot in [0.0_f64, 1.0] {
        payload.extend_from_slice(&knot.to_le_bytes());
    }
    payload.push(0x01);
    for block in 0..3 {
        for site in 0..2 {
            let values: [f64; 6] = if block == 0 {
                if site == 0 {
                    [0.0, 0.0, 0.0, 1.0, 0.0, 0.0]
                } else {
                    [2.0, 3.0, 4.0, 2.0, 4.0, 4.0]
                }
            } else {
                [0.0; 6]
            };
            for value in values {
                payload.extend_from_slice(&value.to_le_bytes());
            }
        }
    }
    for value in [0.0, 1.0, -1.0, 1.0, guides[0], guides[1]] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload
}

fn nurbs_point(bound: &Bound, u: f64, v: f64) -> Point3 {
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) = &bound.geometry else {
        panic!("the carrier is a NURBS surface");
    };
    cadmpeg_ir::eval::decode::nurbs_surface_point(EvaluationAdmission::Standard, surface, u, v)
        .expect("evaluate the carrier")
        .get()
}

#[test]
fn counted_wrappers_bind_a_guide_jet_as_a_ruled_surface() {
    let guide = a5_frame(0x39, 0x05, &u32_guide_payload([-1.0, 3.0]));
    for (class, payload) in [
        (0x37, vec![0x81, compact_ref(1)]),
        (0x38, vec![0x82, compact_ref(1), compact_ref(1), 0x05]),
        (0x3b, vec![0x82, compact_ref(1), compact_ref(1), 0x05]),
    ] {
        let wrapper = b2_frame(class, 0x05, &payload);
        let bound = bind_face(&face_stream(&[guide.clone(), wrapper], &[0x05]), 3);
        assert_eq!(bound.count, 1);
        assert!(
            bound
                .notes
                .iter()
                .any(|note| note.code
                    == crate::loss::CatiaLossCode::GeometrySurfaceWrapperAssumed.kind()),
            "unverified wrapper class 0x{class:02x} must report GeometrySurfaceWrapperAssumed: {:?}",
            bound.notes
        );
        for (u, v, expected) in [
            (0.0, -1.0, Point3::new(0.0, 0.0, 0.0)),
            (0.0, 1.0, Point3::new(0.5, 0.0, 0.0)),
            (1.0, 1.0, Point3::new(2.0, 3.5, 4.0)),
            (0.5, -1.0, Point3::new(1.0, 1.5, 2.0)),
            (0.5, 1.0, Point3::new(1.25, 1.75, 2.0)),
        ] {
            assert!(nurbs_point(&bound, u, v).distance(expected) <= 1e-9);
        }
    }
}

/// A class-`2d` payload: the profile curve one address back, the Z axis through
/// the origin, one quarter turn, and the profile limits.
fn quarter_revolution_payload(limits: [f64; 2], ordinals: &[u8]) -> Vec<u8> {
    let quarter = std::f64::consts::FRAC_PI_2;
    let mut payload = vec![0x05];
    for v in [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0] {
        payload.extend_from_slice(&f64::to_le_bytes(v));
    }
    for v in [0.0, quarter, limits[0], limits[1]] {
        payload.extend_from_slice(&v.to_le_bytes());
    }
    payload.extend_from_slice(ordinals);
    for v in [1.0_f64, 1.0, 1.0, 0.0] {
        payload.extend_from_slice(&v.to_le_bytes());
    }
    payload.extend_from_slice(if ordinals.len() == 8 {
        &[1, 0, 0, 0]
    } else {
        &[1]
    });
    payload.extend_from_slice(&(quarter * 0.5).to_le_bytes());
    payload
}

fn nurbs_corners(bound: &Bound) -> [Point3; 2] {
    let (SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface))
    | SurfaceGeometry::Procedural {
        cache: Some(SolvedSurfaceGeometry::Nurbs(surface)),
        ..
    }) = &bound.geometry
    else {
        panic!("expected a solved surface");
    };
    [
        surface.pole(0, 0),
        surface.pole(surface.u_count() - 1, surface.v_count() - 1),
    ]
    .map(|pole| pole.expect("corner pole").get())
}

fn near(a: Point3, b: [f64; 3]) -> bool {
    a.distance(Point3::new(b[0], b[1], b[2])) < 1.0e-3
}

#[test]
fn revolution_limits_are_offsets_from_the_profile_knots() {
    let mut curve = vec![0x05, 0x0d, 0x0c];
    for v in [0.0_f64, 4.0, 10.0] {
        curve.extend_from_slice(&v.to_le_bytes());
    }
    curve.push(0x01);
    for v in [2.0_f64, 0.0, 0.0, 6.0, 0.0, 0.0, 12.0, 0.0, 0.0] {
        curve.extend_from_slice(&v.to_le_bytes());
    }
    curve.extend_from_slice(&[0x05, 0x09]);
    for v in [0.0_f64, 6.0, 1.0, 0.0] {
        curve.extend_from_slice(&v.to_le_bytes());
    }
    curve.extend_from_slice(&[0x00, 0x07]);
    let bind = |payload: &[u8]| {
        bind_face(
            &face_stream(
                &[b2_frame(0x16, 0x05, &curve), b2_frame(0x2d, 0x05, payload)],
                &[0x05],
            ),
            3,
        )
    };
    for ordinals in [&[0x05, 0x09][..], &[1, 0, 0, 0, 2, 0, 0, 0]] {
        let bound = bind(&quarter_revolution_payload([1.0, 0.5], ordinals));
        assert_eq!(bound.count, 1);
        let [start, end] = nurbs_corners(&bound);
        assert!(near(start, [3.0, 0.0, 0.0]) && near(end, [0.0, 6.5, 0.0]));
    }
    assert!(is_unbound(&bind(&quarter_revolution_payload(
        [1.0, 0.5],
        &[0x05, 0x11]
    ))));
}

#[test]
fn revolution_angle_counts_from_the_profile_and_covers_the_loops() {
    let quarter = std::f64::consts::FRAC_PI_2;
    let mut revolution = quarter_revolution_payload([1.0, 4.0], &[0x05, 0x05]);
    let angles = 1 + 12 * 8;
    revolution[angles..angles + 8].copy_from_slice(&(0.5 * quarter).to_le_bytes());
    let mut offset = vec![0x05];
    for v in [0.5_f64, 1.0, 0.5 * quarter, 4.0, quarter] {
        offset.extend_from_slice(&v.to_le_bytes());
    }
    let mut boundary = vec![0x85, 0x05, 0x05, 0x05, 0x05, compact_ref(2)];
    boundary.extend_from_slice(&[0x82, 0x41, 0x11, 0x0d]);
    for v in [2.0, quarter, 6.0, 1.5 * quarter] {
        boundary.extend_from_slice(&v.to_le_bytes());
    }
    boundary.push(0x01);
    for v in [-9.0_f32, 9.0, -9.0, 9.0, -9.0, 9.0] {
        boundary.extend_from_slice(&v.to_le_bytes());
    }
    let mut records = vec![
        b2_frame(0x16, 0x05, &line_curve_payload()),
        b2_frame(0x2d, 0x05, &revolution),
    ];
    let half = std::f64::consts::FRAC_1_SQRT_2;
    for height in [0.0, 0.5] {
        for (owner, end) in [
            (loop_frame(2), [0.0, 4.0, height]),
            (
                b2_frame(0x62, 0x05, &boundary),
                [-6.0 * half, 6.0 * half, height],
            ),
        ] {
            let mut stream = records.concat();
            stream.extend_from_slice(&b2_frame(0x5f, 0x05, &[0x82, 0x05, 0x03, 0x05]));
            stream.extend_from_slice(&owner);
            let face = u64::try_from(records.len() + 1).expect("face address");
            let bound = bind_face(&stream, face);
            assert_eq!(bound.count, 1);
            let [first, last] = nurbs_corners(&bound);
            assert!(near(first, [half, half, height]) && near(last, end));
        }
        records.push(b2_frame(0x31, 0x05, &offset));
    }
}

/// A class-`27` payload whose chart is (X, Z) through the origin.
fn xz_plane_payload() -> Vec<u8> {
    let mut plane = Vec::new();
    for v in [0.0_f64; 3] {
        plane.extend_from_slice(&v.to_le_bytes());
    }
    plane.push(0xc0 | 0x1e);
    for v in [1.0_f64, 1.0] {
        plane.extend_from_slice(&v.to_le_bytes());
    }
    plane
}

#[test]
fn revolution_sweeps_the_target_curve_of_a_sampled_map() {
    let mut line = vec![0x05, 0x01, 0x00];
    for v in [7.0_f64, 0.0, 4.0] {
        line.extend_from_slice(&v.to_le_bytes());
    }
    let bind = |marker: u8, truncate: bool| {
        let mut map = vec![marker, 0x05, 0x09, 0x0a];
        map.extend_from_slice(&0x0585_u16.to_le_bytes());
        for value in [1.0_f64, 3.0, 0.0, 3.0, 0.0] {
            map.extend_from_slice(&value.to_le_bytes());
        }
        if truncate {
            map.truncate(6);
        }
        bind_face(
            &face_stream(
                &[
                    b2_frame(0x27, 0x05, &xz_plane_payload()),
                    b2_frame(0x18, 0x05, &line),
                    b2_frame(0x25, 0x05, &map),
                    b2_frame(
                        0x2d,
                        0x05,
                        &quarter_revolution_payload([1.0, 3.0], &[0x05, 0x05]),
                    ),
                ],
                &[0x05],
            ),
            5,
        )
    };
    let bound = bind(0x82, false);
    assert_eq!(bound.count, 1);
    let [start, end] = nurbs_corners(&bound);
    assert!(near(start, [7.0, 0.0, 1.0]) && near(end, [0.0, 7.0, 3.0]));
    assert_eq!(bound.notes.len(), 1);
    assert_eq!(
        bound.notes[0].code,
        crate::loss::CatiaLossCode::GeometrySampledMapProfileAssumed.kind()
    );
    assert!(is_unbound(&bind(0x82, true)));
    assert!(is_unbound(&bind(0x83, false)));
}

#[test]
fn an_offset_cone_has_the_parameters_of_its_support() {
    use std::f64::consts::{FRAC_PI_3, FRAC_PI_6, TAU};

    let bind = |slant: [f64; 2], distance: f64| {
        let doubles = |values: &[f64]| -> Vec<u8> {
            values
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect()
        };
        let cone = doubles(&[
            0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, FRAC_PI_3, 0.0, 0.0, TAU,
            slant[0], slant[1], 1.0, 1.0, 0.0, 0.0, TAU,
        ]);
        let mut offset = vec![0x05];
        offset.extend(doubles(&[distance, 0.0, slant[0], TAU, slant[1]]));
        let stream = face_stream(
            &[b2_frame(0x29, 0x05, &cone), b2_frame(0x31, 0x05, &offset)],
            &[0x05],
        );
        let bound = bind_face(&stream, 3);
        assert_eq!(bound.count, 1);
        bound.geometry
    };
    let (sine, cosine) = FRAC_PI_6.sin_cos();
    for (slant, distance, radius, height) in [
        ([2.0, 10.0], 1.0, 1.0 + cosine, 2.0 * cosine - sine),
        // At the apex, the offset is on the other side of the axis.
        ([0.0, 10.0], -1.0, cosine, sine),
    ] {
        let SurfaceGeometry::Procedural {
            cache: Some(SolvedSurfaceGeometry::Cone(offset)),
            ..
        } = bind(slant, distance)
        else {
            panic!("expected a cached conical offset");
        };
        assert!((offset.radius().get() - radius).abs() < 1.0e-12);
        assert!((offset.origin().get().z - height).abs() < 1.0e-12);
        assert_eq!(offset.half_angle().get() < 0.0, distance < 0.0);
    }
}

#[test]
fn b2_3d_rigid_copy_moves_nurbs_surface_and_reports_assumed() {
    let mut copy_payload = vec![0x05];
    for v in [0.0_f64, 0.0, 1.0, 1.0] {
        copy_payload.extend_from_slice(&v.to_le_bytes());
    }
    for ord in [1_u32, 1, 1, 1] {
        copy_payload.extend_from_slice(&ord.to_le_bytes());
    }
    // Identity basis + translation (10, -2, 3).
    for v in [
        1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 10.0, -2.0, 3.0,
    ] {
        copy_payload.extend_from_slice(&v.to_le_bytes());
    }
    let stream = face_stream(
        &[
            b2_frame(0x16, 0x05, &line_curve_payload()),
            b2_frame(
                0x2d,
                0x05,
                &quarter_revolution_payload([0.0, 1.0], &[0x05, 0x05]),
            ),
            b2_frame(0x3d, 0x05, &copy_payload),
        ],
        &[0x05],
    );
    let bound = bind_face(&stream, 4);
    assert_eq!(bound.count, 1);
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_)) = bound.geometry else {
        panic!("expected copied NURBS surface, got {:?}", bound.geometry);
    };
    let [start, _] = nurbs_corners(&bound);
    assert!(
        near(start, [10.0, -2.0, 3.0]),
        "expected base corner moved by (10, -2, 3), got {start:?}"
    );
    assert!(
        bound.notes.iter().any(|note| {
            note.code == crate::loss::CatiaLossCode::GeometrySurfaceCopyAssumed.kind()
        }),
        "expected surface-copy-assumed note, got {:?}",
        bound.notes
    );
}

#[test]
fn b2_3d_copy_of_a_copy_moves_twice_and_reports_assumed() {
    let copy_with_dz = |dz: f64| {
        let mut copy_payload = vec![0x05];
        for v in [0.0_f64, 0.0, 1.0, 1.0] {
            copy_payload.extend_from_slice(&v.to_le_bytes());
        }
        for ord in [1_u32, 1, 1, 1] {
            copy_payload.extend_from_slice(&ord.to_le_bytes());
        }
        for v in [
            1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, dz,
        ] {
            copy_payload.extend_from_slice(&v.to_le_bytes());
        }
        b2_frame(0x3d, 0x05, &copy_payload)
    };
    let stream = face_stream(
        &[
            b2_frame(0x16, 0x05, &line_curve_payload()),
            b2_frame(
                0x2d,
                0x05,
                &quarter_revolution_payload([0.0, 1.0], &[0x05, 0x05]),
            ),
            copy_with_dz(5.0),
            copy_with_dz(3.0),
        ],
        &[0x05],
    );
    let bound = bind_face(&stream, 5);
    assert_eq!(bound.count, 1);
    let [start, _] = nurbs_corners(&bound);
    assert!(
        near(start, [0.0, 0.0, 8.0]),
        "expected base corner moved by (0, 0, 8), got {start:?}"
    );
    assert!(bound.notes.iter().any(|note| {
        note.code == crate::loss::CatiaLossCode::GeometrySurfaceCopyAssumed.kind()
    }));
}

#[test]
fn revolution_of_sloped_pcurve_on_cylinder_reports_directrix_curve_fitted() {
    // 0x52 layout cylinder centered at origin, axis X, reference Y, radius 10.
    let mut cylinder = Vec::new();
    for v in [0.0_f64, 0.0, 0.0] {
        cylinder.extend_from_slice(&v.to_le_bytes());
    }
    cylinder.push(0x1d);
    for v in [
        1.0_f64,
        1.0,
        10.0,
        0.0,
        10.0 * std::f64::consts::TAU,
        0.0,
        10.0,
    ] {
        cylinder.extend_from_slice(&v.to_le_bytes());
    }
    cylinder.push(0x07);
    assert_eq!(cylinder.len(), 0x52);
    // Sloped line in (u, v) on cylinder: control 0x00, [first, last, u, v, du, dv].
    let mut sloped = vec![0x05, 0x00];
    for v in [0.0_f64, 1.0, 0.0, 0.0, 0.6, 0.8] {
        sloped.extend_from_slice(&v.to_le_bytes());
    }
    let stream = face_stream(
        &[
            b2_frame(0x28, 0x05, &cylinder),
            b2_frame(0x18, 0x05, &sloped),
            b2_frame(
                0x2d,
                0x05,
                &quarter_revolution_payload([0.0, 1.0], &[0x05, 0x05]),
            ),
        ],
        &[0x05],
    );
    let bound = bind_face(&stream, 4);
    assert_eq!(bound.count, 1);
    assert!(
        bound.notes.iter().any(|note| {
            note.code == crate::loss::CatiaLossCode::GeometryDirectrixCurveFitted.kind()
        }),
        "expected geometry.directrix-curve-fitted note for sloped curved-carrier profile, got {:?}",
        bound.notes
    );
}

#[test]
fn wrapper_classes_validate_good_and_report_damaged_on_journal_route() {
    let f64s = |vals: &[f64]| -> Vec<u8> { vals.iter().flat_map(|v| v.to_le_bytes()).collect() };
    let mut cylinder = f64s(&[0.0, 0.0, 0.0]);
    cylinder.push(0);
    cylinder.extend(f64s(&[
        1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 2.0, 0.0, 12.0, -3.0, 3.0,
    ]));
    cylinder.push(7);
    let mut plane = f64s(&[0.0, 0.0, 0.0]);
    plane.push(0xc0);
    plane.extend(f64s(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0]));
    let cone = f64s(&[
        1.0,
        2.0,
        3.0,
        1.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.6,
        4.0,
        0.0,
        2.0,
        -1.0,
        3.0,
        4.0,
        1.0,
        0.0,
        0.0,
        std::f64::consts::TAU,
    ]);
    let sphere = f64s(&[
        0.0,
        0.0,
        0.0,
        2.0,
        0.0,
        0.0,
        0.0,
        2.0,
        0.0,
        0.0,
        0.0,
        2.0,
        2.0,
        0.0,
        std::f64::consts::TAU,
        -std::f64::consts::FRAC_PI_2,
        std::f64::consts::FRAC_PI_2,
        2.0,
        0.0,
    ]);
    let assumed = crate::loss::CatiaLossCode::GeometrySurfaceWrapperAssumed.kind();
    let check = |label: &str, frames: Vec<Vec<u8>>, wrapper_idx: usize, expect_assumed: bool| {
        let bytes = frames.concat();
        let records = crate::wire::records::consolidated_records(&bytes);
        let journal = AllocationJournal::with_sources(&bytes, &[], &records);
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let unwrapped = unwrap_surface_alias_record(
            &bytes,
            &[],
            &journal,
            wrapper_idx,
            &records[wrapper_idx],
            0,
            Some(&mut refusal),
        );
        assert!(unwrapped.is_some(), "{label}: dropped target");
        let saw = refusal.take_notes().iter().any(|n| n.code == assumed);
        assert_eq!(saw, expect_assumed, "{label}: assumed={saw}");
    };

    // 0x2e good / damaged (leading 0x81).
    check(
        "0x2e good",
        vec![b2_frame(0x28, 5, &cylinder), b2_frame(0x2e, 5, &[0x05])],
        1,
        false,
    );
    check(
        "0x2e damaged",
        vec![
            b2_frame(0x28, 5, &cylinder),
            b2_frame(0x2e, 5, &[0x81, 0x05]),
        ],
        1,
        true,
    );

    // 0x37 0x85 analytic cylinder bridge good / damaged (wrong radius).
    let mut b37_85_good = vec![0x85, 0x05, 0x05, 0x05, 0x05, 0x05, 0x05, 0x05];
    b37_85_good.extend(f64s(&[2.0]));
    b37_85_good.extend([0x01, 0x03]);
    b37_85_good.extend([0; 8]);
    b37_85_good.extend([0x01, 0x05]);
    let mut b37_85_bad = b37_85_good.clone();
    b37_85_bad[8..16].copy_from_slice(&99.0_f64.to_le_bytes());
    check(
        "0x37 0x85 good",
        vec![
            b2_frame(0x28, 5, &cylinder),
            b2_frame(0x37, 5, &b37_85_good),
        ],
        1,
        false,
    );
    check(
        "0x37 0x85 bad",
        vec![b2_frame(0x28, 5, &cylinder), b2_frame(0x37, 5, &b37_85_bad)],
        1,
        true,
    );

    // 0x37 0x87 extended rolling good (extended A:0x32) / damaged (nonzero byte in zero lane).
    let mut a32_ext = crate::test_support::test_a5a8::a5_freeform_curve_stream();
    let tail = a32_ext.len() - 79;
    for offset in [24, 49] {
        a32_ext[tail + offset..tail + offset + 8].copy_from_slice(&4.0_f64.to_le_bytes());
    }
    a32_ext[tail + 57] = 1;
    a32_ext.extend(2.0_f64.to_le_bytes());
    a32_ext.extend([0, 0]);
    let ext_len = u32::try_from(a32_ext.len() - 8).expect("short jet");
    a32_ext[3..7].copy_from_slice(&ext_len.to_le_bytes());
    let mut b37_87_frames = vec![a32_ext];
    for class in [0x2e, 0x27, 0x18, 0x18, 0x2e, 0x18] {
        b37_87_frames.push(b2_frame(class, 5, &[0]));
    }
    let mut b37_87_good = vec![0x87, 29, 25, 21, 17, 13, 9, 5, 0x11, 0x0d, 3, 5, 3];
    b37_87_good.extend([0; 8]);
    b37_87_good.extend([1, 5]);
    let mut b37_87_bad = b37_87_good.clone();
    b37_87_bad[13] = 1;
    let mut good_frames = b37_87_frames.clone();
    good_frames.push(b2_frame(0x37, 5, &b37_87_good));
    let mut bad_frames = b37_87_frames;
    bad_frames.push(b2_frame(0x37, 5, &b37_87_bad));
    check("0x37 0x87 good", good_frames, 7, false);
    check("0x37 0x87 bad", bad_frames, 7, true);

    // 0x37 0x88 mapped sphere good / damaged (bad terminal).
    let mut b37_88_good = vec![0x88, 0x05, 0x05, 0x05, 0x05, 0x05, 0x05, 0x05, 0x05];
    b37_88_good.extend([0x0d, 0x09, 3, 3]);
    b37_88_good.extend([0; 8]);
    b37_88_good.extend([5, 9]);
    let mut b37_88_bad = b37_88_good.clone();
    let len = b37_88_bad.len();
    b37_88_bad[len - 1] = 1;
    check(
        "0x37 0x88 good",
        vec![b2_frame(0x2a, 5, &sphere), b2_frame(0x37, 5, &b37_88_good)],
        1,
        false,
    );
    check(
        "0x37 0x88 bad",
        vec![b2_frame(0x2a, 5, &sphere), b2_frame(0x37, 5, &b37_88_bad)],
        1,
        true,
    );

    // 0x38 0x81 analytic class good (cone) / damaged (cylinder instead of cone).
    check(
        "0x38 good",
        vec![
            b2_frame(0x29, 5, &cone),
            b2_frame(0x38, 5, &[0x81, 0x05, 0x05, 0x01, 0x09]),
        ],
        1,
        false,
    );
    check(
        "0x38 bad",
        vec![
            b2_frame(0x28, 5, &cylinder),
            b2_frame(0x38, 5, &[0x81, 0x05, 0x05, 0x01, 0x09]),
        ],
        1,
        true,
    );

    // 0x3b 0x85 chamfer bridge good / damaged (surface class in curve slot).
    let mut b3b_good = vec![0x85, 0x05, 0x05, 0x05, 0x09, 0x09];
    b3b_good.extend(2_u16.to_le_bytes()); // 0x27 plane
    b3b_good.extend(0_u16.to_le_bytes());
    b3b_good.push(1);
    b3b_good.extend(1_i16.to_le_bytes());
    b3b_good.extend(1_i16.to_le_bytes());
    b3b_good.extend(4_u32.to_le_bytes());
    b3b_good.extend(f64s(&[1.0, 2.0]));
    let mut b3b_bad = b3b_good.clone();
    b3b_bad[4] = 0x05;
    check(
        "0x3b good",
        vec![
            b2_frame(0x18, 5, &[0]),
            b2_frame(0x27, 5, &plane),
            b2_frame(0x3b, 5, &b3b_good),
        ],
        2,
        false,
    );
    check(
        "0x3b bad",
        vec![
            b2_frame(0x18, 5, &[0]),
            b2_frame(0x27, 5, &plane),
            b2_frame(0x3b, 5, &b3b_bad),
        ],
        2,
        true,
    );
}

fn extended_a32(matching_v_end: bool) -> Vec<u8> {
    let mut bytes = crate::test_support::test_a5a8::a5_freeform_curve_stream();
    let tail = bytes.len() - 79;
    for offset in [24, 49] {
        bytes[tail + offset..tail + offset + 8].copy_from_slice(&4.0_f64.to_le_bytes());
    }
    if matching_v_end {
        // Mapped-sheet extended form: chart_v_end = 4.0 and extended_v_end = Some(4.0).
        bytes.truncate(tail + 57);
        bytes.extend([1, 1]);
        for scalar in [0.0_f64, 1.0, 1.0, 1.0, 0.0, 0.0] {
            bytes.extend(scalar.to_le_bytes());
        }
        bytes.extend(0_u32.to_le_bytes());
        bytes.extend(0.0_f64.to_le_bytes());
        bytes.extend(1.0_f64.to_le_bytes());
        bytes.extend(4.0_f64.to_le_bytes());
    } else {
        // Unmapped doubled-span form: chart_v_end = 2.0 and extended_v_end = Some(4.0).
        bytes[tail + 57] = 1;
        bytes.extend(2.0_f64.to_le_bytes());
    }
    bytes.extend([0, 0]);
    let len = u32::try_from(bytes.len() - 8).expect("short jet");
    bytes[3..7].copy_from_slice(&len.to_le_bytes());
    bytes
}

#[test]
fn rolling_extended_and_prev_contiguous_checks_on_journal_route() {
    use crate::families::consolidated::allocation::prev_contiguous_record;
    use crate::wire::bytes::AllocationReferenceEncoding;

    let assumed = crate::loss::CatiaLossCode::GeometrySurfaceWrapperAssumed.kind();
    let check_assumed = |label: &str, frames: Vec<Vec<u8>>, wrapper_idx: usize, expect: bool| {
        let bytes = frames.concat();
        let records = crate::wire::records::consolidated_records(&bytes);
        let journal = AllocationJournal::with_sources(&bytes, &[], &records);
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let unwrapped = unwrap_surface_alias_record(
            &bytes,
            &[],
            &journal,
            wrapper_idx,
            &records[wrapper_idx],
            0,
            Some(&mut refusal),
        );
        assert!(unwrapped.is_some(), "{label}: dropped target");
        let saw = refusal.take_notes().iter().any(|n| n.code == assumed);
        assert_eq!(saw, expect, "{label}: assumed={saw}");
    };

    // 0x37 0x87 with non-extended A:0x32 falls back to UnverifiedFirstRef.
    let mut non_ext_frames = vec![crate::test_support::test_a5a8::a5_freeform_curve_stream()];
    for class in [0x2e, 0x27, 0x18, 0x18, 0x2e, 0x18] {
        non_ext_frames.push(b2_frame(class, 5, &[0]));
    }
    let mut w87 = vec![0x87, 29, 25, 21, 17, 13, 9, 5, 0x11, 0x0d, 3, 5, 3];
    w87.extend([0; 8]);
    w87.extend([1, 5]);
    non_ext_frames.push(b2_frame(0x37, 5, &w87));
    check_assumed("0x37 0x87 non-extended A:32", non_ext_frames, 7, true);

    // 0x37 0x88 mapped rolling: matching extended_v_end == chart_v_end (4.0) vs mismatch (2.0).
    let mut w88 = vec![0x88, 0x05, 0x05, 0x05, 0x05, 0x05, 0x05, 0x05, 0x05];
    w88.extend([0x11, 0x09, 3, 3]);
    w88.extend([0; 8]);
    w88.extend([1, 5]);
    check_assumed(
        "0x37 0x88 mapped matching v_end",
        vec![extended_a32(true), b2_frame(0x37, 5, &w88)],
        1,
        false,
    );
    check_assumed(
        "0x37 0x88 mapped mismatched v_end",
        vec![extended_a32(false), b2_frame(0x37, 5, &w88)],
        1,
        true,
    );

    // 0x37 0x88 contiguous mapped A:0x32 without the +2 extended sheet trailer
    // is accepted on the journal route, while unmapped A:0x32 stays assumed.
    let mut mapped_a32 = extended_a32(true);
    let mapped_tail = crate::test_support::test_a5a8::a5_freeform_curve_stream().len() - 79;
    mapped_a32[mapped_tail + 32..mapped_tail + 40].copy_from_slice(&4.0_f64.to_le_bytes());
    mapped_a32.truncate(mapped_a32.len() - 2);
    let mapped_len = u32::try_from(mapped_a32.len() - 8).expect("short jet");
    mapped_a32[3..7].copy_from_slice(&mapped_len.to_le_bytes());
    check_assumed(
        "0x37 0x88 contiguous mapped without +2 trailer",
        vec![mapped_a32, b2_frame(0x37, 5, &w88)],
        1,
        false,
    );
    check_assumed(
        "0x37 0x88 contiguous unmapped A:32",
        vec![
            crate::test_support::test_a5a8::a5_freeform_curve_stream(),
            b2_frame(0x37, 5, &w88),
        ],
        1,
        true,
    );

    // 0x38 0x82 ruled bridge accepts a B:0x1a ellipse profile pcurve and keeps
    // unrecognized profile classes assumed.
    let mut ruled_82 = vec![0x82, 0x05, 0x09, 0x05, 0x01, 0x01];
    for value in [0.0_f64, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0] {
        ruled_82.extend_from_slice(&value.to_le_bytes());
    }
    check_assumed(
        "0x38 0x82 with B:0x1a profile",
        vec![
            b2_frame(0x1a, 5, &[0]),
            a5_frame(0x39, 5, &u32_guide_payload([-1.0, 3.0])),
            b2_frame(0x38, 5, &ruled_82),
        ],
        2,
        false,
    );
    check_assumed(
        "0x38 0x82 with B:0x1b profile",
        vec![
            b2_frame(0x1b, 5, &[0]),
            a5_frame(0x39, 5, &u32_guide_payload([-1.0, 3.0])),
            b2_frame(0x38, 5, &ruled_82),
        ],
        2,
        true,
    );

    // prev_contiguous_record checks resolved record identity matches records[origin - 1].
    let pair_bytes = [
        b2_frame(0x28, 5, &[0]),
        extended_a32(true),
        b2_frame(0x37, 5, &w88),
    ]
    .concat();
    let recs = crate::wire::records::consolidated_records(&pair_bytes);
    let back1 = AllocationReference {
        value: 1,
        encoding: AllocationReferenceEncoding::BackwardDistance,
    };
    assert!(prev_contiguous_record(&recs, 2, back1, Some(&recs[1])).is_some());
    assert!(prev_contiguous_record(&recs, 2, back1, Some(&recs[0])).is_none());
    assert!(prev_contiguous_record(&recs, 2, back1, None).is_none());
}

#[test]
fn stated_carriers_propagates_resource_limit_for_spanning_a5_surface() {
    let mut bytes = vec![0xb2, 0x03, 0x20, 0x01, 0x05, 0xaa];
    let payload = [1_u8; 16];
    let spanning_start = bytes.len();
    bytes.extend_from_slice(&[0xa5, 0x03, 0x34]);
    bytes.extend_from_slice(
        &u32::try_from(payload.len())
            .expect("payload len")
            .to_le_bytes(),
    );
    bytes.push(0x05);
    bytes.extend_from_slice(&payload);
    let split = spanning_start + 10;
    let sources = vec![vec![
        crate::wire::records::SourceExtent::within(&bytes, 0, split).expect("ext 0"),
        crate::wire::records::SourceExtent::within(&bytes, split, bytes.len()).expect("ext 1"),
    ]];
    let records =
        crate::wire::records::consolidated_records_in_sources(&bytes, &sources).expect("records");
    assert_eq!(records.len(), 2);
    let a5_by_pos = HashMap::new();
    let tables = CarrierTables {
        b2_cones: HashMap::new(),
        b2_spheres: HashMap::new(),
        b2_tori: HashMap::new(),
        compact_jets: HashMap::new(),
    };
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let refused = crate::test_support::with_retained_limit(7, |ctx| {
        let carriers = StatedCarriers {
            ctx,
            data: &bytes,
            sources: &sources,
            a5_by_pos: &a5_by_pos,
            decoded_a5: std::cell::RefCell::new(HashMap::new()),
            tables: &tables,
        };
        carriers.resolve(&records[1], &mut refusal)
    });
    assert!(matches!(
        refused,
        Err(cadmpeg_core::CodecError::ResourceLimit(_))
    ));
}

#[test]
fn a_wrapper_chain_longer_than_eight_links_reaches_its_carrier() {
    let mut frames = vec![b2_frame(0x28, 5, &[0x01])];
    frames.extend(std::iter::repeat_n(b2_frame(0x2e, 5, &[0x05]), 12));
    let bytes = frames.concat();
    let records = crate::wire::records::consolidated_records(&bytes);
    let journal = AllocationJournal::with_sources(&bytes, &[], &records);

    let (index, _, _) =
        unwrap_surface_alias_record(&bytes, &[], &journal, 12, &records[12], 0, None)
            .expect("the chain ends on its carrier");

    assert_eq!(index, 0);
}

#[test]
fn a_referenced_rolling_construction_is_reported_on_the_journal_route() {
    // The wrapper names its carrier eight records back, then seven records of
    // the classes that the reference-closed form requires.
    let mut frames = vec![extended_a32(true), b2_frame(0x37, 5, &[0])];
    frames.push(a5_frame(0x34, 5, &[0]));
    for class in [0x20, 0x20] {
        frames.push(b2_frame(class, 5, &[0]));
    }
    frames.push(a5_frame(0x15, 5, &[0]));
    frames.push(b2_frame(0x48, 5, &[0]));
    frames.push(a5_frame(0x48, 5, &[0]));
    let mut wrapper = vec![0x88, 0x21, 0x1d, 0x19, 0x15, 0x11, 0x0d, 0x09, 0x05];
    wrapper.extend([0x11, 0x09, 3, 3]);
    wrapper.extend([0; 8]);
    wrapper.extend([1, 5]);
    frames.push(b2_frame(0x37, 5, &wrapper));
    let bytes = frames.concat();
    let records = crate::wire::records::consolidated_records(&bytes);
    let journal = AllocationJournal::with_sources(&bytes, &[], &records);
    let mut refusal = crate::nurbs::LaneRefusals::new();

    let carrier =
        unwrap_surface_alias_record(&bytes, &[], &journal, 8, &records[8], 0, Some(&mut refusal));

    assert_eq!(carrier.map(|(index, _, _)| index), Some(0));
    let inferred = crate::loss::CatiaLossCode::GeometryRollingConstructionReadingInferred.kind();
    assert!(refusal
        .take_notes()
        .iter()
        .any(|note| note.code == inferred));
}
