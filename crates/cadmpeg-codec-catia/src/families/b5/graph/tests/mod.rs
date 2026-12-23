use crate::families::b5::graph::B5ObjectStreamPcurve;
use crate::families::b5::graph::B5Pcurve;
use crate::families::b5::graph::B5PcurveParameterization;
use crate::families::b5::graph::B5Record;

/// A pcurve payload: `prefix`, the `head` doubles, the `05 05` operand pair and
/// the `tail` doubles.
pub(super) fn pcurve_payload(prefix: &[u8], head: &[f64], tail: &[f64]) -> Vec<u8> {
    let mut payload = prefix.to_vec();
    payload.extend(head.iter().copied().flat_map(f64::to_le_bytes));
    payload.extend_from_slice(&[0x05, 0x05]);
    payload.extend(tail.iter().copied().flat_map(f64::to_le_bytes));
    payload
}

/// The offset surface record with object id 9 over surfaces 2 and 3.
pub(super) fn offset_record(distance: f64, selector: u8, bounds: [f64; 4]) -> B5Record {
    let mut payload = vec![0x82, 0x82, 0x83];
    payload.extend_from_slice(&distance.to_le_bytes());
    payload.push(selector);
    payload.extend(bounds.into_iter().flat_map(f64::to_le_bytes));
    b5_record(0x30, 9, payload)
}

/// An `A8 03 34` wrapper record that holds `payload`.
pub(super) fn a8_record(object_id: u32, payload: &[u8]) -> Vec<u8> {
    let length = u32::try_from(payload.len()).expect("small wrapper payload");
    let mut record = vec![0xa8, 0x03, 0x34];
    record.extend_from_slice(&length.to_le_bytes());
    record.extend_from_slice(&object_id.to_le_bytes());
    record.extend_from_slice(payload);
    record
}

pub(super) fn evaluate_pcurve(
    pcurve: &crate::families::b5::graph::B5Pcurve,
    parameter: f64,
) -> Option<[f64; 2]> {
    crate::test_support::with_service_context(|ctx| super::evaluate_pcurve(ctx, pcurve, parameter))
        .expect("evaluate pcurve")
}

/// A `b5 03` record at offset zero.
fn b5_record(class: u8, object_id: u32, payload: Vec<u8>) -> B5Record {
    B5Record {
        offset: 0,
        family: 0xb5,
        class,
        object_id,
        payload,
    }
}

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

fn object_stream_pcurve(
    surface: u32,
    distinct_knots: Vec<f64>,
    suffix: Option<f64>,
) -> B5ObjectStreamPcurve {
    let distinct_knots = distinct_knots
        .into_iter()
        .map(crate::test_support::test_b5::finite)
        .collect::<Vec<_>>();
    B5ObjectStreamPcurve {
        class: 0x21,
        surface,
        parameter_range: [
            *distinct_knots.first().expect("test knot"),
            *distinct_knots.last().expect("test knot"),
        ],
        class_21_suffix_scalar: suffix.map(crate::test_support::test_b5::positive),
        distinct_knots,
    }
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

#[test]
fn terminal_directrix_accepts_matching_wide_finite_spans() {
    let active = crate::test_support::test_b5::increasing([-9.0e307, 9.0e307]);
    let mut pcurve = object_stream_pcurve(
        17,
        vec![-f64::MAX, -1.6e308, -1.4e308, -1.2e308, -9.0e307, 9.0e307],
        None,
    );
    pcurve.class = 0x20;
    let pcurves = std::collections::BTreeMap::from([(31, pcurve)]);
    let directrix = super::terminal_span_directrix(31, active, [0x05, 0x15], &pcurves)
        .expect("matching wide terminal span");
    assert_eq!(directrix.parameter_range().endpoints(), active.endpoints());
}

mod analytic;
mod cone;
mod fillet;
mod loops;
mod typed;
mod walk;
