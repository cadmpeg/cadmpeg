// SPDX-License-Identifier: Apache-2.0
//! Class-`40` ruled surfaces over class-`39` guide jets.

use std::collections::HashSet;

use crate::families::b5::graph::{
    targeted_geometry_graph, targeted_surfaces_from_frames, B5Surface,
};
use crate::families::object_frames::object_stream_frames;
use crate::nurbs::LaneRefusals;
use crate::test_support::test_b5::append_b5_record;
use crate::test_support::with_service_context;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::math::Point3;

const GUIDE: u32 = 2;
const RULED: u32 = 4;

/// Two parallel straight guides at unit distance, over `[0, 2]`.
/// `guides` holds the V values of the two guides.
fn guide_payload(v_limits: [f64; 2], guides: [f64; 2]) -> Vec<u8> {
    let mut payload = vec![0x80, 0x09, 0x15, 0x01, 0x01, 0x09, 0x01];
    payload.extend([0.0_f64, 2.0].map(f64::to_le_bytes).as_flattened());
    payload.extend_from_slice(&[0x19, 0x19]);
    let [lower, upper] = v_limits;
    let [first, second] = guides;
    for row in [
        [0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        [2.0, 0.0, 0.0, 2.0, 1.0, 0.0],
        [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        [0.0; 6],
        [0.0; 6],
        [0.0, 2.0, lower, upper, first, second],
    ] {
        payload.extend(row.map(f64::to_le_bytes).as_flattened());
    }
    payload
}

fn stream(guide: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0xa8, 0x03, 0x39];
    let length = u32::try_from(guide.len()).expect("small guide");
    bytes.extend_from_slice(&length.to_le_bytes());
    bytes.extend_from_slice(&GUIDE.to_le_bytes());
    bytes.extend_from_slice(guide);
    let mut ruled = vec![0x82, 0x82, 0x83, 0x05];
    for value in [0.0_f64, 2.0, 0.0, 1.0] {
        ruled.extend_from_slice(&value.to_le_bytes());
    }
    ruled.extend_from_slice(&[0x01, 0x01]);
    append_b5_record(&mut bytes, 0x40, RULED, &ruled);
    bytes
}

/// A chamfer whose result is the guide jet. `kind` is its result control.
fn chamfer_stream(guide: &[u8], kind: u8) -> Vec<u8> {
    let mut bytes = stream(guide);
    bytes.truncate(11 + guide.len());
    let mut chamfer = vec![0x85, 0x82, 0x85, 0x86, 0x87, 0x88];
    chamfer.extend_from_slice(&[kind, 0x01, 0x01, 0x03, 0x05, 0x11]);
    for value in [0.5, std::f64::consts::FRAC_PI_4] {
        chamfer.extend_from_slice(&f64::to_le_bytes(value));
    }
    append_b5_record(&mut bytes, 0x3b, RULED, &chamfer);
    bytes
}

#[test]
fn a_chamfer_takes_the_ruled_surface_of_its_guide_jet() {
    let guide = guide_payload([0.0, 0.5], [0.0, 0.5]);
    for surface in surfaces(&chamfer_stream(&guide, 0x01)) {
        let Some(B5Surface::Nurbs(surface)) = surface else {
            panic!("the chamfer result is a NURBS surface");
        };
        let point = cadmpeg_ir::eval::decode::nurbs_surface_point(
            EvaluationAdmission::Standard,
            &surface,
            0.75,
            0.25,
        )
        .expect("evaluate the chamfer result")
        .get();
        assert!(point.distance(Point3::new(0.75, 0.5, 0.0)) <= 1e-9);
    }
    // A cone control does not admit a guide jet.
    for surface in surfaces(&chamfer_stream(&guide, 0x05)) {
        assert!(!matches!(surface, Some(B5Surface::Nurbs(_))));
    }
}

fn surfaces(bytes: &[u8]) -> [Option<B5Surface>; 2] {
    with_service_context(|ctx| {
        let graph = targeted_geometry_graph(ctx, bytes)
            .expect("read the geometry records")
            .and_then(|graph| graph.surfaces.get(&RULED).cloned());
        let targeted = targeted_surfaces_from_frames(
            bytes,
            &HashSet::from([RULED]),
            &object_stream_frames(bytes).collect::<Vec<_>>(),
            &mut LaneRefusals::new(),
        )
        .expect("resolve the requested surface")
        .remove(&RULED);
        [graph, targeted]
    })
}

#[test]
fn a_ruled_surface_is_linear_between_the_v_values_of_its_guides() {
    for (limits, guides) in [
        ([-1.5, 1.0], [0.0, 1.0]),
        ([0.0, 1.0], [0.0, 1.0]),
        ([-1.0, 2.0], [0.0, 1.0]),
        ([-6.0, 0.0], [-3.0, 0.0]),
        ([0.0, 0.5], [0.0, 0.25]),
    ] {
        for surface in surfaces(&stream(&guide_payload(limits, guides))) {
            let Some(B5Surface::Nurbs(surface)) = surface else {
                panic!("the ruled surface is a NURBS surface");
            };
            // The surface keeps the poles of the one guide span.
            assert_eq!([surface.u_count(), surface.v_count()], [6, 2]);
            for u in [0.0, 0.75, 2.0] {
                for v in limits {
                    let point = cadmpeg_ir::eval::decode::nurbs_surface_point(
                        EvaluationAdmission::Standard,
                        &surface,
                        u,
                        v,
                    )
                    .expect("evaluate the ruled surface")
                    .get();
                    let y = (v - guides[0]) / (guides[1] - guides[0]);
                    assert!(point.distance(Point3::new(u, y, 0.0)) <= 1e-9);
                }
            }
        }
    }
}

#[test]
fn a_ruled_surface_without_a_valid_guide_stays_unbound() {
    let unbound = |guide: &[u8]| {
        surfaces(&stream(guide))
            .iter()
            .all(|surface| !matches!(surface, Some(B5Surface::Nurbs(_))))
    };
    let valid = guide_payload([0.0, 1.0], [0.0, 1.0]);
    assert!(!unbound(&valid));
    assert!(unbound(&guide_payload([1.0, 0.0], [0.0, 1.0])));
    assert!(unbound(&guide_payload([0.0, 1.0], [1.0, 1.0])));
    assert!(unbound(&valid[..valid.len() - 8]));
    let mut multiplicity = valid.clone();
    multiplicity[23] = 0x0d;
    assert!(unbound(&multiplicity));
}

#[test]
fn a_requested_rolling_ball_charges_the_angle_of_its_chord() {
    let mut bytes = crate::test_support::test_a5a8::a8_freeform_curve_stream();
    let chord = 0.005_f64;
    for (at, value) in [(60, chord.cos()), (68, chord.sin()), (108, 0.0)] {
        bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
    let frames = object_stream_frames(&bytes).collect::<Vec<_>>();
    for (requested, charges) in [(0x1234_5678, 1), (GUIDE, 0)] {
        let mut refusal = LaneRefusals::new();
        let surfaces = targeted_surfaces_from_frames(
            &bytes,
            &HashSet::from([requested]),
            &frames,
            &mut refusal,
        )
        .expect("resolve the requested surface");
        assert_eq!(surfaces.len(), charges);
        assert_eq!(refusal.take_notes().len(), charges);
    }
}
