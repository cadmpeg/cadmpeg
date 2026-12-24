// SPDX-License-Identifier: Apache-2.0
use super::super::*;
use super::{
    a5_frame, b2_frame, compact_ref, u32_bilinear_patch, u32_rolling_ball_jet, uv_line_payload,
};

struct Bound {
    count: usize,
    geometry: SurfaceGeometry,
    notes: Vec<cadmpeg_ir::report::loss::LossNote>,
}

impl Bound {
    fn charges(&self, code: crate::loss::CatiaLossCode) -> bool {
        let expected = code.note("").code;
        self.notes.iter().any(|note| note.code == expected)
    }
}

/// Bind one unknown face whose tag is `face_address`.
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
        id: SurfaceId::mint("catia:test:surf#face").expect("id"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
        source_object: Some(
            crate::assemble::cgm_source_key("carrier", format_args!("{face_address:06x}"))
                .expect("key"),
        ),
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

/// A loop record whose last reference is `surface` addresses back.
fn loop_frame(surface: u32) -> Vec<u8> {
    b2_frame(
        0x62,
        0x05,
        &[0x85, 0x05, 0x05, 0x05, 0x05, compact_ref(surface), 0x01],
    )
}

/// `surface_records` ends with the face surface. Append its face node, whose
/// address is `face_address`, and one loop.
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

#[test]
fn face_node_binds_its_first_reference_with_each_terminal() {
    for terminal in [&[0x03][..], &[0x05], &[0x01, 0x00], &[0xff, 0xff]] {
        let plane = face_stream(&[b2_frame(0x27, 0x05, &[0x08, 0xef, 0x1d])], terminal);
        let bound = bind_face(&plane, 2);
        assert_eq!(bound.count, 1);
        assert!(matches!(
            bound.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
        ));

        let patch = face_stream(&[a5_frame(0x34, 0x05, &u32_bilinear_patch())], terminal);
        let bound = bind_face(&patch, 2);
        assert_eq!(bound.count, 1);
        assert!(matches!(
            bound.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
        ));
    }
    let unknown_terminal = face_stream(&[b2_frame(0x27, 0x05, &[0x08, 0xef, 0x1d])], &[0x07]);
    assert!(is_unbound(&bind_face(&unknown_terminal, 2)));
}

#[test]
fn face_node_stays_unbound_when_a_loop_names_another_surface() {
    let plane = b2_frame(0x27, 0x05, &[0x08, 0xef, 0x1d]);
    let node = b2_frame(0x5f, 0x05, &[0x82, 0x05, 0x03, 0x05]);
    let stream = [plane.clone(), plane.clone(), node.clone(), loop_frame(3)].concat();
    let bound = bind_face(&stream, 3);
    assert!(is_unbound(&bound));
    assert!(bound.charges(crate::loss::CatiaLossCode::GeometryUnresolvedCarriers));

    let not_a_loop = [plane.clone(), node, plane].concat();
    assert!(is_unbound(&bind_face(&not_a_loop, 2)));
}

#[test]
fn face_node_resolves_every_loop_through_journal_addresses() {
    // The addresses are 2, 6, 5, 7, 8, 9, 10. The third header token steps back.
    let stream = [
        b2_frame(0x27, 0x09, &[0x08, 0xef, 0x1d]),
        b2_frame(0x18, 0x11, &[0x05, 0x01]),
        b2_frame(0x18, 0x03, &uv_line_payload(0x0d)),
        b2_frame(0x5e, 0x09, &[0x03, 0x03, 0x03, 0x03, 0x03, 0x21]),
        b2_frame(0x5f, 0x05, &[0x83, 0x19, 0x03, 0x07, 0x05]),
        b2_frame(0x62, 0x05, &[0x85, 0x11, 0x09, 0x11, 0x09, 0x1d, 0x01]),
        b2_frame(0x62, 0x05, &[0x85, 0x15, 0x0d, 0x15, 0x0d, 0x21, 0x01]),
    ]
    .concat();
    let bound = bind_face(&stream, 8);
    assert_eq!(bound.count, 1);
    assert!(matches!(
        bound.geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
    ));
}

#[test]
fn face_node_binds_an_owned_surface_past_a_wide_step() {
    // The addresses are 1, 3, 5. The node names address 1 + 1 + 1.
    let stream = [
        b2_frame(0x5f, 0x05, &[0x82, 0x07, 0x0f, 0x05]),
        b2_frame(0x27, 0x09, &[0x08, 0xef, 0x1d]),
        b2_frame(
            0x62,
            0x09,
            &[0x85, 0x05, 0x05, 0x05, 0x05, compact_ref(2), 0x01],
        ),
    ]
    .concat();
    assert_eq!(bind_face(&stream, 1).count, 1);
}

#[test]
fn face_node_binds_rolling_ball_carriers() {
    for explicit in [false, true] {
        let jet = a5_frame(0x32, 0x05, &u32_rolling_ball_jet(explicit));
        let bound = bind_face(&face_stream(std::slice::from_ref(&jet), &[0x05]), 2);
        assert_eq!(bound.count, 1);
        assert!(matches!(
            bound.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
        ));

        // An offset record names the result jet before its support plane.
        let mut offset = vec![compact_ref(1), compact_ref(2)];
        for v in [1.0_f64, 0.0, 1.0, 0.0, 1.0] {
            offset.extend_from_slice(&v.to_le_bytes());
        }
        let stream = face_stream(
            &[
                b2_frame(0x27, 0x05, &[0x08, 0xef, 0x1d]),
                jet,
                b2_frame(0x30, 0x05, &offset),
            ],
            &[0x05],
        );
        let bound = bind_face(&stream, 4);
        assert_eq!(bound.count, 1);
        assert!(matches!(
            bound.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
        ));
    }
}

#[test]
fn face_node_unwraps_a_counted_class_37() {
    for (count, expected) in [(5_u8, 1), (8, 1), (0, 0)] {
        let mut wrapper = vec![0x80 + count];
        wrapper.extend(std::iter::repeat_n(0x05, usize::from(count)));
        let stream = face_stream(
            &[
                a5_frame(0x34, 0x05, &u32_bilinear_patch()),
                b2_frame(0x37, 0x05, &wrapper),
            ],
            &[0x05],
        );
        assert_eq!(bind_face(&stream, 3).count, expected);
    }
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

/// Two guides over `[0, 1]`. `guides` holds their V values.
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
    // The first guide lies at V = -1 and the second at V = 3.
    let guide = a5_frame(0x39, 0x05, &u32_guide_payload([-1.0, 3.0]));
    for (class, payload) in [
        (0x37, vec![0x81, compact_ref(1)]),
        (0x38, vec![0x82, compact_ref(1), compact_ref(1), 0x05]),
        (0x3b, vec![0x82, compact_ref(1), compact_ref(1), 0x05]),
    ] {
        let wrapper = b2_frame(class, 0x05, &payload);
        let bound = bind_face(&face_stream(&[guide.clone(), wrapper], &[0x05]), 3);
        assert_eq!(bound.count, 1);
        // The guides are quintic with zero end derivatives, so the middle of
        // the interval is the mean of the end points: P = (1, 1.5, 2) and
        // Q = (1.5, 2, 2). The rail there is shorter than at the ends.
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

#[test]
fn face_node_binds_extrusion_carriers() {
    let mut extrusion = vec![0x05];
    for v in [0.0_f64, 0.0, 1.0, 0.0, 5.0, 1.0, 0.0, 2.0, 6.0] {
        extrusion.extend_from_slice(&v.to_le_bytes());
    }
    extrusion.extend_from_slice(&[1, 0, 0, 0, 1, 0, 0, 0]);
    let stream = face_stream(
        &[
            b2_frame(0x16, 0x05, &line_curve_payload()),
            b2_frame(0x2c, 0x05, &extrusion),
        ],
        &[0x01, 0x00],
    );
    let bound = bind_face(&stream, 3);
    assert_eq!(bound.count, 1);
    assert!(matches!(
        bound.geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
            | SurfaceGeometry::Procedural { .. }
    ));
}

/// A class-`40` payload: two references, four scalars, and the rulings at the
/// lower and upper guide limits.
fn ruled_payload(compact: bool, rulings: [u8; 2]) -> Vec<u8> {
    let mut payload = vec![0x82, compact_ref(2), compact_ref(1)];
    payload.extend_from_slice(if compact { &[0x05][..] } else { &[0x01, 0x00] });
    for v in [0.0_f64, 1.0, 0.0, 1.0] {
        payload.extend_from_slice(&v.to_le_bytes());
    }
    for count in rulings {
        if compact {
            payload.push(count * 4 + 1);
        } else {
            payload.extend_from_slice(&u16::from(count).to_le_bytes());
        }
        for _ in 0..count {
            for v in [0.0_f64, 0.0, 0.0, 1.0, 0.0, 0.0] {
                payload.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    payload
}

#[test]
fn face_node_binds_ruled_carriers_with_counted_rulings() {
    let bind = |payload: &[u8]| {
        bind_face(
            &face_stream(
                &[
                    a5_frame(0x39, 0x05, &u32_guide_payload([0.0, 1.0])),
                    b2_frame(0x27, 0x05, &[0x08, 0xef, 0x1d]),
                    b2_frame(0x40, 0x05, payload),
                ],
                &[0x01, 0x00],
            ),
            4,
        )
    };
    for compact in [false, true] {
        for rulings in [[0, 0], [1, 0], [0, 1], [1, 2]] {
            let bound = bind(&ruled_payload(compact, rulings));
            assert_eq!(bound.count, 1, "compact {compact} rulings {rulings:?}");
            // The guide starts at the origin and points along X.
            for v in [-1.0, 0.0, 1.0] {
                let point = nurbs_point(&bound, 0.0, v);
                assert!(point.distance(Point3::new(v, 0.0, 0.0)) <= 1e-9);
            }
        }
        let mut long = ruled_payload(compact, [1, 0]);
        long.push(0);
        assert!(is_unbound(&bind(&long)));
        let mut skew = ruled_payload(compact, [0, 1]);
        let end = skew.len();
        skew[end - 24..end - 16].copy_from_slice(&3.0_f64.to_le_bytes());
        assert!(is_unbound(&bind(&skew)));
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
    // A degree-1 curve on the X axis with knots 0, 4, and 10.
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
    // Knot four does not exist.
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
    // The offset is half a unit along the normal, over the stored limits.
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
fn extrusion_sweeps_the_stated_part_of_a_plane_pcurve() {
    let doubles = |bytes: &mut Vec<u8>, values: &[f64]| {
        bytes.extend(values.iter().flat_map(|value| value.to_le_bytes()));
    };
    // U = 3 over the chart range 0..10, as a line, as two lines with an
    // explicit direction, and as a spline.
    let mut line = vec![0x05, 0x01, 0x00];
    doubles(&mut line, &[3.0, 0.0, 10.0]);
    let mut limits_first = vec![0x05, 0x00];
    doubles(&mut limits_first, &[0.0, 10.0, 3.0, 0.0, 0.0, 1.0]);
    let mut symmetric = vec![0x05, 0x08];
    doubles(&mut symmetric, &[-10.0, 3.0, 0.0, 0.0, 1.0]);
    let mut spline = vec![0x05, 0x1e];
    doubles(&mut spline, &[10.0]);
    spline.extend_from_slice(&[0x05, 0x09, 0x0c]);
    doubles(&mut spline, &[0.0, 10.0, 3.0, 0.0, 3.0, 10.0]);
    let mut extrusion = vec![0x05];
    doubles(
        &mut extrusion,
        &[0.0, 1.0, 0.0, 0.0, 5.0, 1.0, 0.0, 1.0, 4.0],
    );
    extrusion.extend_from_slice(&[0x05, 0x05]);
    let mut wrapper = vec![0x81, 0x05, 0x0f];
    doubles(&mut wrapper, &[0.0, 10.0]);
    let line = vec![b2_frame(0x18, 0x05, &line)];
    let spline = vec![b2_frame(0x21, 0x05, &spline)];
    let wrapped = |mut profile: Vec<Vec<u8>>| {
        profile.push(b2_frame(0x24, 0x05, &wrapper));
        profile
    };
    // The limits cut the profile at 1 and 4. A line keeps the wrapper range.
    for (profile, [low, high]) in [
        (line.clone(), [1.0, 4.0]),
        (vec![b2_frame(0x18, 0x05, &limits_first)], [1.0, 4.0]),
        (vec![b2_frame(0x18, 0x05, &symmetric)], [1.0, 4.0]),
        (spline.clone(), [1.0, 4.0]),
        (wrapped(line), [0.0, 10.0]),
        (wrapped(spline), [1.0, 4.0]),
    ] {
        let mut records = vec![b2_frame(0x27, 0x05, &xz_plane_payload())];
        records.extend(profile);
        records.push(b2_frame(0x2c, 0x05, &extrusion));
        let face = u64::try_from(records.len() + 1).expect("face address");
        let bound = bind_face(&face_stream(&records, &[0x05]), face);
        assert_eq!(bound.count, 1);
        let [start, end] = nurbs_corners(&bound);
        assert!(near(start, [3.0, 0.0, low]) && near(end, [3.0, 5.0, high]));
    }
}

#[test]
fn revolution_sweeps_an_arc_length_circle_profile() {
    let plane = xz_plane_payload();
    // Centre (5, 0), radius 2, one quarter from the U axis to the V axis.
    let quarter = std::f64::consts::PI;
    let mut circle = vec![0x05];
    for v in [5.0, 0.0, 2.0, 0.0, quarter] {
        circle.extend_from_slice(&v.to_le_bytes());
    }
    circle.push(0x01);
    circle.extend_from_slice(&(-0.5 * quarter).to_le_bytes());
    let bind = |circle: &[u8]| {
        bind_face(
            &face_stream(
                &[
                    b2_frame(0x27, 0x05, &plane),
                    b2_frame(0x19, 0x05, circle),
                    b2_frame(
                        0x2d,
                        0x05,
                        &quarter_revolution_payload([0.0, quarter], &[0x05, 0x05]),
                    ),
                ],
                &[0x05],
            ),
            4,
        )
    };
    let bound = bind(&circle);
    assert_eq!(bound.count, 1);
    let [start, end] = nurbs_corners(&bound);
    assert!(near(start, [7.0, 0.0, 0.0]) && near(end, [0.0, 5.0, 2.0]));
    circle[41] = 0x05;
    assert!(is_unbound(&bind(&circle)));
}

#[test]
fn revolution_sweeps_the_target_curve_of_a_sampled_map() {
    // The target is the line U = 7 of the plane over V from 0 to 4.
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

/// A quarter rolling ball whose second station is `site`: two rails and a
/// centre.
fn rolling_ball_to(site: [f64; 9]) -> Vec<u8> {
    let mut payload = u32_rolling_ball_jet(false);
    let second_site = 13 + 16 + 1 + 80;
    for (index, value) in site.into_iter().enumerate() {
        let at = second_site + index * 8;
        payload[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
    payload
}

#[test]
fn offset_limits_on_a_rolling_ball_are_arc_lengths() {
    let mut jet = rolling_ball_to([1.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0]);
    // Both stations move along Z at unit speed.
    let first_derivatives = 13 + 16 + 1 + 160;
    for site in 0..2 {
        for z in [2, 5, 8] {
            let at = first_derivatives + site * 80 + z * 8;
            jet[at..at + 8].copy_from_slice(&1.0_f64.to_le_bytes());
        }
    }
    let mut offset = vec![0x05];
    // Half a unit toward the centre, from (0, 0) to the half of the arc at (1, 1).
    for v in [0.5_f64, 0.0, 0.0, 1.0, 1.0] {
        offset.extend_from_slice(&v.to_le_bytes());
    }
    let stream = face_stream(
        &[a5_frame(0x32, 0x05, &jet), b2_frame(0x31, 0x05, &offset)],
        &[0x05],
    );
    let bound = bind_face(&stream, 3);
    assert_eq!(bound.count, 1);
    let [start, end] = nurbs_corners(&bound);
    let half = 0.5 * std::f64::consts::FRAC_1_SQRT_2;
    assert!(near(start, [0.5, 0.0, 0.0]) && near(end, [half, half, 1.0]));
}

#[test]
fn an_offset_cone_has_the_parameters_of_its_support() {
    use std::f64::consts::{FRAC_PI_3, FRAC_PI_6, TAU};

    // The support has its apex at the origin and opens along Z by 30 degrees.
    // The record states the angle of its rulings from the radial plane.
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
    // The support has the radius 1 where its parameters start.
    let SurfaceGeometry::Procedural {
        cache: Some(SolvedSurfaceGeometry::Cone(offset)),
        ..
    } = bind([2.0, 10.0], 1.0)
    else {
        panic!("expected a cached conical offset");
    };
    assert!((offset.radius().get() - (1.0 + cosine)).abs() < 1.0e-12);
    assert!((offset.origin().get().z - (2.0 * cosine - sine)).abs() < 1.0e-12);

    // An inward offset of the whole nappe passes through the apex.
    assert!(matches!(
        bind([0.0, 10.0], -1.0),
        SurfaceGeometry::Procedural { cache: None, .. }
    ));
}

#[test]
fn a_class_31_offset_of_a_guide_jet_follows_its_chart() {
    // The guides are y = 0 and y = 2 over U = x, at V = 0 and V = 4.
    let mut guide = u32_guide_payload([0.0, 4.0]);
    let positions = 13 + 16 + 1;
    for (row, values) in [
        [0.0_f64, 0.0, 0.0, 0.0, 2.0, 0.0],
        [1.0, 0.0, 0.0, 1.0, 2.0, 0.0],
        [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
    ]
    .into_iter()
    .enumerate()
    {
        let at = positions + row * 48;
        guide[at..at + 48].copy_from_slice(values.map(f64::to_le_bytes).as_flattened());
    }
    let mut offset = vec![0x05];
    for v in [0.5_f64, 0.0, 0.0, 1.0, 1.0] {
        offset.extend_from_slice(&v.to_le_bytes());
    }
    let stream = face_stream(
        &[a5_frame(0x39, 0x05, &guide), b2_frame(0x31, 0x05, &offset)],
        &[0x05],
    );
    let bound = bind_face(&stream, 3);
    assert_eq!(bound.count, 1);
    let [start, end] = nurbs_corners(&bound);
    assert!(near(start, [0.0, 0.0, 0.5]) && near(end, [1.0, 0.5, 0.5]));
}

#[test]
fn face_node_binds_a_variable_radius_rolling_ball() {
    // The second station has twice the radius of the first station.
    let payload = rolling_ball_to([2.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0]);
    let stream = face_stream(&[a5_frame(0x32, 0x05, &payload)], &[0x05]);
    let bound = bind_face(&stream, 2);
    assert_eq!(bound.count, 1);
    let [start, end] = nurbs_corners(&bound);
    assert!(near(start, [1.0, 0.0, 0.0]) && near(end, [0.0, 2.0, 0.0]));
}

#[test]
fn patch_terminals_state_open_and_closed_axes() {
    let bind = |terminal: [u8; 4]| {
        let mut patch = u32_bilinear_patch();
        let end = patch.len();
        patch[end - 4..].copy_from_slice(&terminal);
        bind_face(&face_stream(&[a5_frame(0x34, 0x05, &patch)], &[0x05]), 2)
    };
    assert_eq!(bind([0xfe, 0xff, 0x00, 0x00]).count, 1);
    assert!(is_unbound(&bind([0xfe, 0xff, 0x01, 0x00])));
}

#[test]
fn patch_limits_count_from_the_first_active_knot() {
    let charged = |ordinals: [u16; 2], offsets: [f64; 2]| {
        let mut patch = u32_bilinear_patch();
        let tail = patch.len() - 152;
        for (index, ordinal) in ordinals.into_iter().enumerate() {
            patch[tail + index * 2..][..2].copy_from_slice(&ordinal.to_le_bytes());
        }
        for (index, offset) in offsets.into_iter().enumerate() {
            patch[tail + 8 + index * 8..][..8].copy_from_slice(&offset.to_le_bytes());
        }
        let bound = bind_face(&face_stream(&[a5_frame(0x34, 0x05, &patch)], &[0x05]), 2);
        assert_eq!(bound.count, 1);
        bound.charges(crate::loss::CatiaLossCode::GeometrySurfaceParametersNotTransferred)
    };
    assert!(!charged([1, 1], [0.0, 1.0]));
    assert!(!charged([1, 2], [0.0, 0.0]));
    assert!(charged([1, 1], [0.0, 0.5]));
    assert!(charged([0, 1], [0.0, 1.0]));
}

#[test]
fn a_scaled_patch_keeps_its_knot_chart_and_charges_a_loss() {
    let mut patch = u32_bilinear_patch();
    let u_scale = patch.len() - 152 + 8 + 4 * 8;
    patch[u_scale..][..8].copy_from_slice(&0.5_f64.to_le_bytes());
    let bound = bind_face(&face_stream(&[a5_frame(0x34, 0x05, &patch)], &[0x05]), 2);
    assert_eq!(bound.count, 1);
    assert!(bound.charges(crate::loss::CatiaLossCode::GeometrySurfaceParametersNotTransferred));
    let [start, end] = nurbs_corners(&bound);
    assert!(near(start, [0.0; 3]) && near(end, [1.0, 1.0, 0.0]));
}

#[test]
fn face_node_keeps_an_invalid_revolution_unbound() {
    let stream = face_stream(&[b2_frame(0x2d, 0x05, &[0x05])], &[0x01, 0x00]);
    assert!(is_unbound(&bind_face(&stream, 2)));
}
