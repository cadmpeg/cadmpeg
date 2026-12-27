// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::topology::Point;
use cadmpeg_ir::units::FinitePoint3;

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

#[test]
fn merged_streams_keep_the_sequences_of_both() {
    let of = |sequence: u32| Brep {
        face_bridge_sequences: vec![(sequence, 1)],
        edge_use_sequences: vec![(sequence, 2)],
        vertex_use_sequences: vec![(sequence, 3)],
        ..Brep::default()
    };
    let mut target = of(10);
    merge_brep(&mut target, of(20)).unwrap();
    assert_eq!(target.face_bridge_sequences, [(10, 1), (20, 1)]);
    assert_eq!(target.edge_use_sequences, [(10, 2), (20, 2)]);
    assert_eq!(target.vertex_use_sequences, [(10, 3), (20, 3)]);
}
