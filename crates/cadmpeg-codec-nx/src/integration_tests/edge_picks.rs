// SPDX-License-Identifier: Apache-2.0
//! End-to-end contract for the edges that blends and chamfers pick.

use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::names::{GenerationRole, Generator, NameKind, TopoName};
use cadmpeg_ir::design::ops::dressup::FilletSet;
use cadmpeg_ir::design::selection::{MemberOrder, PickTarget, Picks};

use crate::test_support::decode_prt;

const CTC_03: &[u8] =
    include_bytes!("../../../../corpus/nist-pmi/nx/nist_ctc_03_asme1_nx1980_rc.prt");

/// The faces beside each picked edge: the label of the operation that made the
/// face, and the label of the face. `None` where the picks are unread.
type Edges = Option<Vec<Vec<(String, u32)>>>;

fn edges<O: MemberOrder>(picks: &Picks<O>, features: &[Feature]) -> Edges {
    let picks = match picks {
        Picks::Named(picks) => picks.as_slice(),
        Picks::Unread => return None,
        Picks::Rule { .. } => panic!("named or unread picks"),
    };
    let edge = |target: &PickTarget| {
        let PickTarget::Entity(TopoName::Bounded { faces, ends, index }) = target else {
            panic!("an edge by its faces: {target:?}");
        };
        assert!(ends.is_empty());
        assert_eq!(*index, Some(1));
        let mut faces = faces
            .iter()
            .map(|face| {
                let TopoName::Generated {
                    kind: NameKind::Face,
                    feature,
                    role,
                    generator,
                    index: Some(label),
                } = face
                else {
                    panic!("a face by its feature and label: {face:?}");
                };
                // A cap has neither a role nor a curve.
                match (role, generator) {
                    (None, None) => {}
                    (Some(GenerationRole::Side), Some(Generator::SketchEntity(_))) => {}
                    other => panic!("a side with its curve, or neither: {other:?}"),
                }
                let feature = features.iter().find(|other| other.id == *feature);
                let name = feature.and_then(|feature| feature.name.clone());
                (name.expect("a labeled feature"), *label)
            })
            .collect::<Vec<_>>();
        faces.sort();
        faces
    };
    let mut edges = picks
        .iter()
        .map(|pick| edge(&pick.target))
        .collect::<Vec<_>>();
    edges.sort();
    Some(edges)
}

fn picked_edges(bytes: Vec<u8>) -> Vec<(String, Edges)> {
    let result = decode_prt(bytes);
    let features = &result.ir().design.features;
    features
        .iter()
        .filter_map(|feature| {
            let edges = match &feature.definition.operation {
                FeatureOperation::Fillet(fillet) => match fillet.sets.as_slice() {
                    [FilletSet::Edges { edges: set, .. }] => edges(&set.picks, features),
                    other => panic!("one set of edges: {other:?}"),
                },
                FeatureOperation::Chamfer(chamfer) => match chamfer.sets.as_slice() {
                    [set] => edges(&set.edges.picks, features),
                    other => panic!("one set of edges: {other:?}"),
                },
                _ => return None,
            };
            Some((feature.name.clone().expect("an operation label"), edges))
        })
        .collect()
}

#[test]
fn ctc_03_blends_and_chamfers_name_the_edges_that_they_pick() {
    let operation = |label: &str, edges: &[(u32, u32)]| {
        let edges = edges.iter().map(|(first, second)| {
            vec![
                ("EXTRUDE".to_owned(), *first),
                ("EXTRUDE".to_owned(), *second),
            ]
        });
        (label.to_owned(), Some(edges.collect::<Vec<_>>()))
    };
    let mut picked = picked_edges(CTC_03.to_vec());
    picked.sort();
    assert_eq!(
        picked,
        [
            operation("BLEND", &[(120, 210), (130, 210)]),
            operation("BLEND", &[(150, 170), (150, 250)]),
            operation("BLEND", &[(160, 190), (190, 200)]),
            operation("CHAMFER", &[(120, 190), (120, 290), (130, 190), (130, 290)]),
            operation("CHAMFER", &[(230, 290), (230, 350)]),
        ]
    );
}

#[test]
fn a_pick_of_another_record_leaves_the_edges_of_its_operation_unread() {
    /// The second record that the first `BLEND` payload of the section lists.
    const PICKED_RECORD: usize = 662_351;
    let mut bytes = CTC_03.to_vec();
    assert_eq!(bytes[PICKED_RECORD..PICKED_RECORD + 2], [0x81, 0xe3]);
    // The name record of a face.
    bytes[PICKED_RECORD + 1] = 0x00;
    let unread = picked_edges(bytes)
        .into_iter()
        .filter(|(_, edges)| edges.is_none())
        .map(|(label, _)| label)
        .collect::<Vec<_>>();
    assert_eq!(unread, ["BLEND"]);
}
