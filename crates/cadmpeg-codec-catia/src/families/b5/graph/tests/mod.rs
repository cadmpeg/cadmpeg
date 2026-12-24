use std::collections::{BTreeMap, HashMap};

use crate::families::b5::graph::B5ExtrusionSurface;
use crate::families::b5::graph::B5ObjectStreamPcurve;
use crate::families::b5::graph::B5Pcurve;
use crate::families::b5::graph::B5PcurveParameterization;
use crate::families::b5::graph::B5Record;
use crate::families::knot_lane::KnotLane;

fn test_pcurve(object_id: u32, surface: u32) -> B5Pcurve {
    B5Pcurve {
        object_id,
        surface,
        degree: 1,
        distinct_knots: crate::test_support::test_b5::finite_lane(&[0.0, 1.0]),
        multiplicities: vec![2, 2],
        control_points: vec![
            crate::test_support::test_b5::finite_vector([0.0, 0.0]),
            crate::test_support::test_b5::finite_vector([1.0, 0.0]),
        ],
        weights: None,
        parameter_range: None,
        parameterization: B5PcurveParameterization::Native,
        class_21_suffix_scalar: None,
        lifted_endpoints: None,
    }
}

/// A pcurve whose arc 1 starts at knot `first_active`.
fn object_stream_pcurve(
    surface: u32,
    distinct_knots: Vec<f64>,
    first_active: usize,
) -> B5ObjectStreamPcurve {
    B5ObjectStreamPcurve {
        surface,
        parameter_range: crate::test_support::test_b5::finite_pair([
            *distinct_knots.first().expect("test knot"),
            *distinct_knots.last().expect("test knot"),
        ]),
        lane: KnotLane {
            knots: distinct_knots,
            first_active,
        },
    }
}

fn parse_extrusion_surface(
    record: &B5Record,
    records: &HashMap<u32, &B5Record>,
    pcurves: &BTreeMap<u32, B5ObjectStreamPcurve>,
) -> Option<B5ExtrusionSurface> {
    crate::test_support::with_service_context(|ctx| {
        super::parse_extrusion_surface(ctx, record, records, pcurves)
    })
    .expect("parse extrusion surface")
}

fn extended_loop_metadata(metadata_control: u8) -> Vec<u8> {
    let mut bytes = vec![0x03, 0x05, 0x03, 0x01, 0x00, 0xff, 0xff, 0x01, 0x00];
    bytes.push(0x0d);
    for value in [1.0_f64, -2.0, 3.5, 4.25] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&[0x05, 0x05, metadata_control, 0x05, 0x01]);
    for value in [-2.0_f32, 1.0, 3.5, 4.25, -6.75, 5.5] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

mod analytic;
mod arcs;
mod cone;
mod fillet;
mod loops;
mod ruled;
mod typed;
mod walk;
