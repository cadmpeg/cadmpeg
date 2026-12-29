// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::pmi::PmiTarget;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::Point;

use super::super::{merge_brep, Brep};

#[test]
fn brep_merge_moves_arena_records_without_copying_identities() {
    let mut target = Brep::default();
    let mut source = Brep::default();
    source.points.push(Point::new(
        "sldprt:model:point#one".try_into().unwrap(),
        FinitePoint3::ZERO,
        None,
    ));
    let identity_storage = source.points[0].id.as_str().as_ptr();
    merge_brep(&mut target, source).unwrap();
    assert_eq!(target.points[0].id.as_str(), "sldprt:model:point#one");
    assert_eq!(target.points[0].id.as_str().as_ptr(), identity_storage);
}

fn merged_derived_note(kinds: [crate::brep::site::DerivedKind; 2]) -> String {
    let [first, second] = kinds.map(|kind| {
        let mut brep = Brep::default();
        brep.stats.synthetic_body_grouping = true;
        brep.stats.derived_kind = kind;
        brep
    });
    let mut target = first;
    merge_brep(&mut target, second).unwrap();
    let losses = super::super::brep_losses(&mut target);
    let derived: Vec<_> = losses
        .iter()
        .filter(|loss| {
            loss.code == crate::loss::SldprtLossCode::TopologyBodyHierarchyDerived.kind()
        })
        .map(|loss| loss.message.clone())
        .collect();
    let [message] = derived.as_slice() else {
        panic!("one derived-hierarchy note: {losses:#?}");
    };
    message.clone()
}

const AGREED: crate::brep::site::DerivedKind = crate::brep::site::DerivedKind {
    agreed: true,
    disagree: false,
    absent: false,
};
const ABSENT: crate::brep::site::DerivedKind = crate::brep::site::DerivedKind {
    agreed: false,
    disagree: false,
    absent: true,
};

#[test]
fn merged_derived_hierarchies_name_both_kind_sources() {
    assert_eq!(
        merged_derived_note([AGREED, ABSENT]),
        "The body records do not link up with the faces; body/region/shell hierarchies were \
         derived, with the kind the body records state where they agree, and classified from \
         their faces where no body record names a region."
    );
}

/// A stream that states the sequence number `sequence` for its face, edge and
/// vertex with the attribute number `attr`, each in a number range of its own.
fn sequenced(sequence: u32, attr: u32, site: Option<&str>) -> Brep {
    use cadmpeg_ir::topology::{Edge, EdgeCarrier, Face, FaceLoops, Sense, Vertex};
    let id = |kind: &str| format!("sldprt:brep:{kind}#{attr}");
    let mut brep = Brep {
        faces: vec![Face::new(
            id("face").try_into().unwrap(),
            id("shell").try_into().unwrap(),
            id("surface").try_into().unwrap(),
            Sense::Forward,
            FaceLoops::unspecified(Vec::new()),
        )],
        edges: vec![Edge::new(
            id("edge").try_into().unwrap(),
            EdgeCarrier::unbounded(None),
        )],
        vertices: vec![Vertex::new(
            id("vertex").try_into().unwrap(),
            id("point").try_into().unwrap(),
        )],
        ..Brep::default()
    };
    let sequences = &mut brep.sequences.active;
    sequences.faces.push((sequence, attr));
    sequences.edges.push((sequence + 100, attr));
    sequences.vertices.push((sequence + 200, attr));
    if let Some(site) = site {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        brep.qualify_ids(&ctx, site).unwrap();
    }
    brep
}

/// The entities that the PMI references to the sequence numbers of
/// [`sequenced`] name.
fn named(brep: &mut Brep, sequence: u32) -> [Option<String>; 3] {
    let identities = super::super::Topology::new(brep).identities;
    [sequence, sequence + 100, sequence + 200].map(|sequence| {
        let target = identities.resolve(&format!("lane:{sequence}"))?;
        Some(match target {
            PmiTarget::Face { face } => face.as_str().to_owned(),
            PmiTarget::Edge { edge } => edge.as_str().to_owned(),
            PmiTarget::Vertex { vertex } => vertex.as_str().to_owned(),
            other => panic!("{other:?}"),
        })
    })
}

fn all_of(key: &str) -> [Option<String>; 3] {
    ["face", "edge", "vertex"].map(|kind| Some(format!("sldprt:brep:{kind}#{key}")))
}

fn merged<const N: usize>(streams: [Brep; N]) -> Brep {
    let mut streams = streams.into_iter();
    let mut target = streams.next().unwrap();
    for stream in streams {
        merge_brep(&mut target, stream).unwrap();
    }
    target
}

#[test]
fn a_sequence_names_an_entity_of_the_stream_that_states_it() {
    for (site, own) in [(None, "30"), (Some("a"), "30@a")] {
        let both = merged([sequenced(10, 30, site), sequenced(20, 30, Some("b"))]);
        assert_eq!(named(&mut both.clone(), 10), all_of(own));
        assert_eq!(named(&mut both.clone(), 20), all_of("30@b"));
    }
}

#[test]
fn a_sequence_of_the_active_stream_keeps_its_target_in_a_merge() {
    let mut both = merged([sequenced(10, 30, None), sequenced(10, 57, Some("b"))]);
    assert_eq!(named(&mut both, 10), all_of("30"));
}

#[test]
fn a_sequence_that_two_other_streams_state_names_nothing() {
    let mut three = merged([
        sequenced(10, 30, None),
        sequenced(20, 30, Some("b")),
        sequenced(20, 30, Some("c")),
    ]);
    assert_eq!(named(&mut three, 20), [None, None, None]);
}
