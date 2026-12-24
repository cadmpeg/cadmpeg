// SPDX-License-Identifier: Apache-2.0
//! A planar face between a circular arc whose edge states no range and the
//! chord of the arc.

use cadmpeg_test_support::arcs::{Arc, ARC_RADIUS};

use super::{area, FACETED_AREA_RATIO};
use crate::{Options, Tessellator};

#[test]
fn a_face_on_an_arc_with_no_range_meshes_the_segment_of_its_circle() {
    for arc in Arc::all() {
        let ir = arc.segment();
        let mesh = Tessellator::new(&ir, Options::default())
            .face(&ir.geometry.faces[0].id)
            .unwrap();
        let expected = 0.5 * ARC_RADIUS * ARC_RADIUS * (arc.sweep - arc.sweep.sin());
        let found = area(&mesh);
        assert!(
            (found - expected).abs() <= FACETED_AREA_RATIO * expected,
            "{arc:?}: {found} is not {expected}"
        );
    }
}
