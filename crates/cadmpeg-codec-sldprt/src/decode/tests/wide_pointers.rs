// SPDX-License-Identifier: Apache-2.0
//! Node indices past `0x7fff` take the four-byte XMT pointer form
//! (`parasolid.md` §1) and read back as the small form does.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::document::CadIr;

use crate::test_support::container::{make_block, outer_header};
use crate::SldprtCodec;

fn read_back(first: u32) -> CadIr {
    let mut file = outer_header();
    file.extend_from_slice(&make_block(
        0x20,
        "Contents/Config-0-Partition",
        &crate::test_support::parasolid::wide::triangle(first),
    ));
    SldprtCodec
        .decode(&mut Cursor::new(file), &DecodeOptions::default())
        .expect("the partition decodes")
        .ir()
        .clone()
}

/// What a reader can observe of the B-rep, independent of the node indices
/// that the decoded identities carry.
#[derive(Debug, PartialEq)]
struct Observed {
    counts: [usize; 8],
    points: Vec<[u64; 3]>,
    senses: Vec<String>,
    curves: Vec<String>,
    surfaces: Vec<String>,
}

fn observed(ir: &CadIr) -> Observed {
    let geometry = &ir.geometry;
    let mut points = geometry
        .points
        .iter()
        .map(|point| {
            let p = point.position().get();
            [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]
        })
        .collect::<Vec<_>>();
    points.sort_unstable();
    let mut senses = geometry
        .faces
        .iter()
        .map(|face| format!("{:?}", face.sense))
        .collect::<Vec<_>>();
    senses.sort();
    let mut curves = geometry
        .curves
        .iter()
        .map(|curve| format!("{:?}", curve.geometry))
        .collect::<Vec<_>>();
    curves.sort();
    let mut surfaces = geometry
        .surfaces
        .iter()
        .map(|surface| format!("{:?}", surface.geometry))
        .collect::<Vec<_>>();
    surfaces.sort();
    Observed {
        counts: [
            geometry.bodies.len(),
            geometry.regions.len(),
            geometry.shells.len(),
            geometry.faces.len(),
            geometry.loops.len(),
            geometry.coedges.len(),
            geometry.edges.len(),
            geometry.vertices.len(),
        ],
        points,
        senses,
        curves,
        surfaces,
    }
}

#[test]
fn a_part_whose_attributes_cross_the_short_pointer_range_reads_back_as_written_below_it() {
    // 0x7fff - 40 crosses the boundary inside the topology records; 0x8000
    // makes every index wide; 65 500 crosses the largest one-quotient value
    // (65 534) and 0x1_0000; 33 150 writes remainder words whose low byte is
    // below 0x80.
    let narrow = observed(&read_back(2));
    assert_ne!(narrow.counts[3], 0, "the narrow stream keeps its face");
    for first in [0x7fff - 40, 0x8000, 33_150, 65_500] {
        let wide = read_back(first);
        assert_eq!(
            observed(&wide),
            narrow,
            "the stream from index {first:#x} reads back as the stream from index 2"
        );
        assert!(
            cadmpeg_ir::validate_neutral(&wide)
                .expect("validation runs")
                .is_ok(),
            "from index {first:#x}"
        );
    }
}
