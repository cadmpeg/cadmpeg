// SPDX-License-Identifier: Apache-2.0
//! Extrudes whose Sketch lies in another component.

use super::{body, cells, names, regions_in_component, Block};
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::profiles::SketchProfileRegion;
use crate::test_support::extrusion::travel;
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignOccurrencePlace;
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use std::collections::BTreeSet;

/// A component at `u` and `v`, in centimetres.
fn place(u: f64, v: f64) -> DesignOccurrencePlace {
    let mut rows = SketchPlacementMatrix::IDENTITY.rows();
    rows[0][3] = u;
    rows[1][3] = v;
    DesignOccurrencePlace {
        keys: Vec::new(),
        placement: rows.try_into().unwrap(),
    }
}

/// The regions of a Cut that takes the middle one of three blocks. The blocks
/// stand 5 and 7 millimetres beside the cells of the Sketch.
fn cut(places: Option<[DesignOccurrencePlace; 2]>) -> Option<Vec<BTreeSet<String>>> {
    let block = |slot: i64, x: f64| Block {
        slot,
        x: [5.0 + x, 6.0 + x],
        y: [7.0, 8.0],
        bottom: -1.0,
        tops: [2.0, 2.0],
    };
    let blocks = [block(11, 0.0), block(12, 1.0), block(13, 2.0)];
    let states = [&blocks[..], &[blocks[0], blocks[2]]].map(|blocks| (body(blocks), Vec::new()));
    let through = travel(
        DesignExtrudeOperation::Cut,
        TravelSides::One(TravelEnd::ThroughAll),
    );
    let places = places.map(|[own, source]| DesignProfilePlaces {
        group_record_index: 9,
        own,
        source,
    });
    let (regions, _) = regions_in_component(&cells(), states, &through, None, places.as_ref())?;
    Some(
        regions
            .iter()
            .map(|region| {
                let SketchProfileRegion::Trimmed { outer_boundary, .. } = region else {
                    panic!("trimmed region");
                };
                names(outer_boundary.as_slice())
            })
            .collect(),
    )
}

#[test]
fn the_placements_of_the_pick_take_the_sketch_to_the_changed_body() {
    let middle = Some(super::middle_cell());
    assert_eq!(cut(Some([place(0.25, 0.0), place(0.75, 0.7)])), middle);
    assert_eq!(cut(Some([place(0.75, 0.7), place(0.25, 0.0)])), None);
    assert_eq!(cut(None), None);
}
