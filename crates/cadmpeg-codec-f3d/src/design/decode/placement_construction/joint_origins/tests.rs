use crate::test_support::placement_construction::grammar_placement;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::identity::ReferenceRun;
use cadmpeg_f3d_native::records::placement_construction::DesignPlacementConstruction;

const SCOPE: u32 = 38;
const CARRIER: u32 = 41;

fn scope(kind: DesignFeatureKind, members: Vec<u32>) -> DesignParameterScope {
    let mut scope =
        DesignParameterScope::try_empty("f3d:Design/BulkStream.dat:scope#1", kind, SCOPE).unwrap();
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(members);
            draft.layout_fixture_frame();
        })
        .unwrap();
    scope
}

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

#[test]
fn an_inferred_axis_of_the_carrier_is_an_assumption_of_the_frame() {
    let mut plain = scope(DesignFeatureKind::JointOrigin, vec![CARRIER]);
    let losses = super::bind(std::slice::from_mut(&mut plain), &[carrier()]);
    assert_eq!(losses, []);
    for axis in ["x", "z"] {
        let mut inferred = carrier();
        match axis {
            "x" => inferred.fields.inferred_x_axis.value = 1,
            _ => inferred.fields.inferred_z_axis.value = 1,
        }
        let mut scope = scope(DesignFeatureKind::JointOrigin, vec![CARRIER]);
        let losses = super::bind(std::slice::from_mut(&mut scope), &[inferred]);
        assert!(scope.joint_origin_frame().is_some());
        assert_eq!(
            losses.iter().map(|loss| &loss.code).collect::<Vec<_>>(),
            [&crate::loss::F3dLossCode::JointOriginInferredAxisAssumed.kind()],
            "{axis}"
        );
    }
}
