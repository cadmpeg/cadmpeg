// SPDX-License-Identifier: Apache-2.0
//! The records of a result after a face leaves it or loses its carrier.

use super::{parse_topology, E5Pcurve, E5Topology};
use crate::families::e5::tests::two_sided_square_stream;
use std::collections::HashSet;

#[test]
fn a_face_that_leaves_the_result_takes_its_records_with_it() {
    let topology = parse_topology(&two_sided_square_stream(1, |_| None)).expect("two faces");
    let surfaces = |topology: &E5Topology| -> Vec<u32> {
        let carried = topology.carried_pcurves();
        carried.map(E5Pcurve::surface_record_id).collect()
    };
    assert_eq!(surfaces(&topology), [50, 50, 50, 50, 51, 51, 51, 51]);
    assert_eq!(topology.curve_supports.len(), 4);

    let mut detached = topology.clone();
    detached.detach_carriers(&HashSet::from([95]));
    assert_eq!(detached.pcurves.len(), 8);
    assert_eq!(surfaces(&detached), [50; 4]);

    let mut removed = topology.clone();
    removed.remove_faces(&HashSet::from([95]));
    assert_eq!(surfaces(&removed), [50; 4]);
    assert_eq!(removed.pcurves.len(), 4);
    assert_eq!(removed.edges, topology.edges);
    assert_eq!(removed.curve_supports, topology.curve_supports);

    removed.remove_faces(&HashSet::from([91]));
    assert!(removed.pcurves.is_empty() && removed.curve_supports.is_empty());
    assert!(removed.bounds.is_empty() && removed.vertex_refs.is_empty());
}
