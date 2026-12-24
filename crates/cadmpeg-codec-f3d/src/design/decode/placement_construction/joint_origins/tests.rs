use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope, DesignScopePayload};
use crate::records::identity::ReferenceRun;
use crate::records::placement_construction::DesignPlacementConstruction;
use crate::records::sketch_placement::SketchPlacementMatrix;
use crate::test_support::placement_construction::grammar_placement;

const SCOPE: u32 = 38;
const CARRIER: u32 = 41;

fn scope(kind: DesignFeatureKind, members: Vec<u32>) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty("f3d:Design/BulkStream.dat:scope#1", kind, SCOPE);
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(members);
            draft.layout_fixture_frame();
        })
        .unwrap();
    scope
}

/// A version-8 placement whose base level ends with a reference to `SCOPE`.
fn carrier() -> DesignPlacementConstruction {
    linked(8)
}

fn linked(version: u32) -> DesignPlacementConstruction {
    let mut placement = grammar_placement(version, 0);
    let mut base = vec![0; 4];
    base.push(1);
    base.extend_from_slice(&SCOPE.to_le_bytes());
    base.extend_from_slice(&[0; 6]);
    placement.base_level.value = base.into();
    placement
}

fn bound(mut scope: DesignParameterScope, carriers: &[DesignPlacementConstruction]) -> bool {
    super::bind(std::slice::from_mut(&mut scope), carriers);
    scope.joint_origin_frame().is_some()
}

#[test]
fn a_joint_origin_takes_the_matrix_of_its_placement_carrier() {
    let carrier = carrier();
    let mut scope = scope(DesignFeatureKind::JointOrigin, vec![90, CARRIER, 91]);
    super::bind(
        std::slice::from_mut(&mut scope),
        std::slice::from_ref(&carrier),
    );
    let DesignScopePayload::JointOrigin(Some(frame)) = scope.payload() else {
        panic!("a solved frame")
    };
    let matrix = carrier.fields.matrix.as_ref().unwrap();
    assert_eq!(frame.joint_origin_transform, matrix.value);
    assert_eq!(frame.joint_origin_transform_offset, matrix.offset);
    assert_eq!((&frame.reference, &frame.carrier), (&None, &None));
}

#[test]
fn a_joint_origin_keeps_the_frame_that_it_has() {
    let mut scope = scope(DesignFeatureKind::JointOrigin, vec![CARRIER]);
    scope.with_joint_origin_transform(SketchPlacementMatrix::IDENTITY);
    super::bind(std::slice::from_mut(&mut scope), &[carrier()]);
    assert_eq!(
        scope.joint_origin_transform(),
        Some(SketchPlacementMatrix::IDENTITY)
    );
}

#[test]
fn a_frame_needs_one_carrier_that_the_scope_and_the_carrier_agree_on() {
    let origin = |members| scope(DesignFeatureKind::JointOrigin, members);
    assert!(bound(origin(vec![CARRIER]), &[carrier()]));

    assert!(!bound(origin(vec![CARRIER + 1]), &[carrier()]), "unnamed");
    assert!(
        !bound(origin(vec![CARRIER]), &[carrier(), carrier()]),
        "two"
    );
    assert!(
        !bound(
            scope(DesignFeatureKind::Assemble, vec![CARRIER]),
            &[carrier()]
        ),
        "another kind"
    );
    let mut foreign = carrier();
    foreign.id = "f3d:Other/BulkStream.dat:placement#0".into();
    assert!(!bound(origin(vec![CARRIER]), &[foreign]), "another stream");
    let mut unlinked = carrier();
    unlinked.base_level.value[5] ^= 1;
    assert!(!bound(origin(vec![CARRIER]), &[unlinked]), "another scope");
    let mut flipped = carrier();
    flipped.fields.z_flip.value = 1;
    assert!(!bound(origin(vec![CARRIER]), &[flipped]), "flipped");
    let mut identity = carrier();
    identity.fields.matrix = None;
    assert!(!bound(origin(vec![CARRIER]), &[identity]), "no matrix");
    assert!(
        !bound(origin(vec![CARRIER]), &[linked(9)]),
        "a version without a known JointOrigin form"
    );
}
