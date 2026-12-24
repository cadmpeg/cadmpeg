// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use super::{EdgeId, Point3, PositiveLength, ReadEdges, ReadSizedEdges, Shown};
use crate::design::operand::ReadSelection;
use crate::test_support::test_archive::CORE_OPERATIONS;

fn length(value: f64) -> PositiveLength {
    PositiveLength::new(value).unwrap()
}

/// The `Edges` row of `edge` with its two values.
fn sized(edge: &EdgeId, sizes: [f64; 2]) -> ReadSizedEdges {
    ReadSizedEdges {
        edges: ReadEdges::Named {
            base: ReadSelection {
                property: String::new(),
                links: Vec::new(),
            },
            numbers: None,
            resolved: vec![edge.clone()],
        },
        sizes: sizes.map(length),
    }
}

/// `PartFillet` rounds one vertical edge of a block with the radius 2. The
/// test moves the two tangent points at one end of the edge to the radius 3.
#[test]
fn a_result_shows_the_end_of_the_edge_that_each_radius_is_at() {
    let decoded = crate::FcstdCodec
        .decode(&mut Cursor::new(CORE_OPERATIONS), &DecodeOptions::default())
        .unwrap();
    let feature = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| crate::test_support::of_object(feature, "PartFillet"))
        .unwrap();
    let edge = selected_edge(feature);
    let geometry = &decoded.ir().geometry;
    let bodies = geometry
        .bodies
        .iter()
        .filter(|body| body.id.as_str().contains("PartFillet"))
        .map(|body| body.id.clone())
        .collect::<Vec<_>>();
    assert!(!bodies.is_empty());

    let mut shown = Shown::of(geometry, &bodies).unwrap();
    let ridge = shown.ridge(&edge).unwrap();
    assert!(shown.holds(&ridge, [length(2.0), length(2.0)]));
    assert_eq!(shown.radii(&sized(&edge, [2.0, 3.0])), None);

    let end = ridge.ends[1];
    let along = ridge.ends[1].vector_from(ridge.ends[0]);
    let mut moved = 0;
    for vertex in &mut shown.vertices {
        let from_end = vertex.vector_from(end);
        let at_end = from_end.dot(along).abs() < 1.0e-9;
        if at_end && (from_end.norm() - 2.0).abs() < 1.0e-9 {
            *vertex = end.translated(from_end, 1.5);
            moved += 1;
        }
    }
    assert_eq!(moved, 2);
    let radii = Some([length(2.0), length(3.0)]);
    assert_eq!(shown.radii(&sized(&edge, [2.0, 3.0])), radii);
    assert_eq!(shown.radii(&sized(&edge, [3.0, 2.0])), radii);
    assert_eq!(shown.radii(&sized(&edge, [2.0, 4.0])), None);
}

/// The tangent points of a fillet between faces 60 degrees apart lie at
/// `radius / tan(30 degrees)` from the edge.
#[test]
fn the_setback_follows_the_angle_between_the_faces() {
    let geometry = super::Topology::default();
    let half = 3.0_f64.sqrt() / 2.0;
    let sides = [
        super::Vector3::new(1.0, 0.0, 0.0),
        super::Vector3::new(0.5, half, 0.0),
    ];
    let ends = [Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 0.0, 10.0)];
    let setback = |radius: f64| radius * 3.0_f64.sqrt();
    let vertices = ends
        .into_iter()
        .zip([1.0, 2.0])
        .flat_map(|(end, radius)| sides.map(|side| end.translated(side, setback(radius))))
        .collect::<Vec<_>>();
    let shown = Shown {
        geometry: &geometry,
        faces: super::HashMap::new(),
        loops: super::HashMap::new(),
        vertices,
    };
    let ridge = super::Ridge { ends, sides };
    assert!(shown.holds(&ridge, [length(1.0), length(2.0)]));
    assert!(!shown.holds(&ridge, [length(2.0), length(1.0)]));
}

fn selected_edge(feature: &cadmpeg_ir::design::feature::Feature) -> EdgeId {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::dressup::FilletSet;
    use cadmpeg_ir::design::refs::EntityRef;
    use cadmpeg_ir::design::selection::Picks;

    let FeatureOperation::Fillet(fillet) = &feature.definition.operation else {
        panic!("{:?}", feature.definition.operation);
    };
    let [FilletSet::Edges { edges, .. }] = fillet.sets.as_slice() else {
        panic!("{:?}", fillet.sets);
    };
    let Picks::Named(picks) = &edges.picks else {
        panic!("{edges:?}");
    };
    let [pick] = picks.as_slice() else {
        panic!("{picks:?}");
    };
    let Some([EntityRef::Edge(edge)]) = pick.resolved.as_deref() else {
        panic!("{pick:?}");
    };
    edge.clone()
}
