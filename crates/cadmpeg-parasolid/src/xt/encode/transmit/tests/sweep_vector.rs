// SPDX-License-Identifier: Apache-2.0
//! A `SWEPT_SURF` over a sweep vector whose length is not one.

use super::super::{serialized_pcurve_uv, support_pcurve_unit_class, Owners};
use super::{
    example_cube, framed, surfaces_by_id, transmit_profile, DERIVED_UNIT_LENGTH_TOLERANCE,
    METRE_ROUND_TRIP_TOLERANCE,
};
use crate::test_support::derived::{derived_model, linear_sweep};
use crate::xt::encode::write_transmit_stream;

#[test]
fn a_sweep_vector_of_another_length_states_its_unit_direction() {
    let ir = derived_model(example_cube(), |ir| linear_sweep(ir, [0.0, 1.2, 1.6]));
    let stream =
        write_transmit_stream(&ir, &transmit_profile()).expect("the sweep states a stream");
    let records = framed(&stream);
    assert_eq!(records.stop_offset(), None, "every node frames");
    let swept = records
        .nodes()
        .find(|node| node.kind() == crate::records::node_type::SWEPT_SURF)
        .expect("a SWEPT_SURF node");
    let sweep = swept.vector("sweep").expect("a sweep vector");
    assert!(
        sweep
            .iter()
            .zip([0.0, 0.6, 0.8])
            .all(|(written, expected)| (written - expected).abs() <= DERIVED_UNIT_LENGTH_TOLERANCE),
        "{sweep:?}"
    );
}

#[test]
fn the_sweep_parameter_of_a_sweep_vector_of_another_length_scales_by_its_length() {
    let ir = derived_model(example_cube(), |ir| linear_sweep(ir, [0.0, 0.0, 2.0]));
    let surface = &ir.geometry.surfaces.last().expect("the sweep").geometry;
    let surfaces = surfaces_by_id(&ir);
    let serialized = serialized_pcurve_uv(
        support_pcurve_unit_class(&Owners::new(&ir), &surfaces, surface),
        &transmit_profile(),
        [3.0, 5.0],
    );
    // The sweep C(u) + v·(0, 0, 2) is C(u) + (2v)·(0, 0, 1); a line section
    // states both parameters in metres.
    assert!(
        serialized
            .iter()
            .zip([3.0e-3, 10.0e-3])
            .all(|(written, expected)| (written - expected).abs() <= METRE_ROUND_TRIP_TOLERANCE),
        "{serialized:?}"
    );
}
