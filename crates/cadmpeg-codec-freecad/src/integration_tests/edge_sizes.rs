// SPDX-License-Identifier: Apache-2.0
//! The sizes of fillets and chamfers, and clones, as `FreeCAD` 1.1.4 stores
//! them.

use std::io::Cursor;
use std::path::Path;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::ops::dressup::{
    Chamfer, ChamferSize, FilletSet, FilletSize, StationAt, ValueStation,
};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::ids::EdgeId;
use cadmpeg_ir::scalar::NonNegativeLength;
use cadmpeg_ir::{CadIr, Codec, DecodeOptions, DecodeResult};

use crate::test_support::of_object;
use crate::test_support::test_archive::assert_valid_document;
use crate::FcstdCodec;

fn decode(file: &str) -> DecodeResult {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/freecad_fcstd/fixtures")
        .join(file);
    let bytes = std::fs::read(path).expect("CC0 fixture");
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("fixture decode");
    assert_valid_document(result.ir());
    result
}

fn operation<'a>(ir: &'a CadIr, object: &str) -> &'a FeatureOperation {
    &ir.design
        .features
        .iter()
        .find(|feature| of_object(feature, object))
        .unwrap_or_else(|| panic!("{object}"))
        .definition
        .operation
}

/// The position of the start of `edge`.
fn start(ir: &CadIr, edge: &EdgeId) -> [f64; 3] {
    let geometry = &ir.geometry;
    let edge = geometry.edges.iter().find(|row| row.id == *edge).unwrap();
    let vertex = edge.start().unwrap();
    let vertex = geometry
        .vertices
        .iter()
        .find(|row| row.id == *vertex)
        .unwrap();
    let point = geometry
        .points
        .iter()
        .find(|row| row.id == vertex.point)
        .unwrap();
    let position = point.position().get();
    [position.x, position.y, position.z]
}

fn station(station: &ValueStation<NonNegativeLength>) -> (f64, f64) {
    let ValueStation {
        at:
            StationAt::Parameter {
                fraction: Some(Dimension::Literal(fraction)),
                ..
            },
        value: Some(Dimension::Literal(value)),
    } = station
    else {
        panic!("{station:?}")
    };
    (fraction.get(), value.get())
}

/// `Fillet` rounds the edges 1 and 4 of a box, which both start at the origin,
/// with the radii 1 and 3, and 3 and 1. The result has the first radius at the
/// origin, though the first face of edge 4 goes along it backward.
#[test]
fn the_first_radius_of_a_part_fillet_is_at_the_start_of_the_edge() {
    let decoded = decode("part_edge_sizes.FCStd");
    let ir = decoded.ir();
    let FeatureOperation::Fillet(fillet) = operation(ir, "Fillet") else {
        panic!("{:?}", operation(ir, "Fillet"))
    };
    let mut laws = Vec::new();
    for set in &fillet.sets {
        let FilletSet::Edges { edges, section, .. } = set else {
            panic!("{set:?}")
        };
        match &section.size {
            Some(FilletSize::Radius(Dimension::Literal(radius))) => {
                laws.push(vec![(0.0, radius.get())]);
            }
            Some(FilletSize::Variable(law)) => {
                let Picks::Named(picks) = &edges.picks else {
                    panic!("{edges:?}")
                };
                for pick in picks.as_slice() {
                    let Some([EntityRef::Edge(edge)]) = pick.resolved.as_deref() else {
                        panic!("{pick:?}")
                    };
                    assert_eq!(start(ir, edge), [0.0; 3]);
                }
                laws.push(law.points.iter().map(station).collect());
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(
        laws,
        [
            vec![(0.0, 1.0), (1.0, 3.0)],
            vec![(0.0, 3.0), (1.0, 1.0)],
            vec![(0.0, 2.0)],
        ]
    );
}

/// The edges of each set of `chamfer` out of `names`, its two sizes, and its
/// flip.
fn sets<'n>(chamfer: &Chamfer, names: &[&'n str]) -> Vec<(Vec<&'n str>, bool, bool)> {
    chamfer
        .sets
        .iter()
        .map(|set| {
            let picks = format!("{:?}", set.edges.picks);
            let named = names
                .iter()
                .copied()
                .filter(|name| picks.contains(&format!("{name}\"")))
                .collect();
            let Some(Dimension::Literal(flip)) = set.flip else {
                panic!("{set:?}")
            };
            let uneven = matches!(set.size, Some(ChamferSize::Distances { .. }));
            (named, uneven, flip)
        })
        .collect()
}

/// `FreeCAD` puts the first size on the first face of each edge. That face
/// goes along the edges 1 and 7 of the box in their own direction, and along
/// the edges 3 and 5 against it.
#[test]
fn the_first_size_of_a_chamfer_is_on_the_first_face_of_each_edge() {
    let decoded = decode("part_edge_sizes.FCStd");
    let FeatureOperation::Chamfer(chamfer) = operation(decoded.ir(), "Chamfer") else {
        panic!("{:?}", operation(decoded.ir(), "Chamfer"))
    };
    assert_eq!(
        sets(chamfer, &["Edge1", "Edge3", "Edge7"]),
        [
            (vec!["Edge1"], true, false),
            (vec!["Edge3"], true, true),
            (vec!["Edge7"], false, false),
        ]
    );

    let decoded = decode("chamfer_sides.FCStd");
    let FeatureOperation::Chamfer(chamfer) = operation(decoded.ir(), "Chamfer") else {
        panic!("{:?}", operation(decoded.ir(), "Chamfer"))
    };
    assert_eq!(
        sets(chamfer, &["Edge1", "Edge3", "Edge5", "Edge7"]),
        [
            (vec!["Edge1", "Edge7"], true, false),
            (vec!["Edge3", "Edge5"], true, true),
        ]
    );
}

/// `Clone` copies a turned box, `Clone001` copies it at twice its length, and
/// `Clone002` copies two boxes.
#[test]
fn a_clone_links_its_one_source_where_its_shape_is_that_source_moved() {
    let decoded = decode("draft_clones.FCStd");
    let ir = decoded.ir();
    let FeatureOperation::Stored {
        origin: StoredOrigin::Linked(link),
        ..
    } = operation(ir, "Clone")
    else {
        panic!("{:?}", operation(ir, "Clone"))
    };
    assert!(link.source.is_some());
    let rows = link.transform.expect("moved clone").affine_rows();
    // The source stands at (5, 0, 0), turned by 30 degrees; the clone stands
    // at (100, 0, 5), turned by 90 degrees.
    let (sine, cosine) = 60.0_f64.to_radians().sin_cos();
    let expected = [
        [cosine, -sine, 0.0, 100.0 - 5.0 * cosine],
        [sine, cosine, 0.0, -5.0 * sine],
        [0.0, 0.0, 1.0, 5.0],
    ];
    for (row, expected) in rows.iter().zip(expected) {
        for (value, expected) in row.iter().zip(expected) {
            assert!((value - expected).abs() < 1.0e-9, "{rows:?}");
        }
    }
    let kept = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "feature.clone-not-transferred")
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    assert_eq!(kept.len(), 2, "{kept:?}");
    for cause in ["a scale other than 1", "it does not link one object"] {
        assert!(
            kept.iter().any(|message| message.contains(cause)),
            "{kept:?}"
        );
    }
}
