// SPDX-License-Identifier: Apache-2.0
//! The stored members of a tangent chain, a rule that states no seed.

use cadmpeg_ir::design::ops::dressup::ShellFeature;
use cadmpeg_ir::design::selection::{Members, PickTarget, Picked, SetSelection, Witness};

use super::*;
use crate::design_v11::body::tests::{scope, state};
use crate::design_v11::selections::picked;
use crate::records::feature::input_state::DesignInputEntity;

/// The stored geometry of a pick and the entities that it resolves to.
type Bound = (Witness, Option<Vec<EntityRef>>);

/// A point at height `z` as the stored geometry of a face.
fn witness(z: f64) -> Witness {
    json::from_value(cadmpeg_core::json!({
        "point": {"x": 0.0, "y": 0.0, "z": z}, "curves": []
    }))
    .unwrap()
}

/// A shell whose removed faces are a set of picks at `heights` without a seed.
fn chained_shell(heights: &[f64]) -> FeatureOperation {
    let faces = heights
        .iter()
        .map(|&z| Picked {
            witness: Some(witness(z)),
            ..picked(PickTarget::Native { within: None })
        })
        .collect();
    FeatureOperation::Shell(Box::new(ShellFeature {
        bodies: None,
        removed: SetSelection {
            at: Anchor::Input,
            picks: Picks::Rule {
                terms: Vec::new(),
                excluded: Vec::new(),
                resolved: Some(Members::new(faces).unwrap()),
            },
            native: None,
        },
        thickness: None,
        faces: Vec::new(),
        join: None,
        face_meeting: None,
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
    }))
}

/// The height and the resolved entities of each removed face of the shell, and
/// the losses. The input state holds the faces 2 and 3, `held` gives the height
/// of each slot, and each of `groups` selects both faces together.
fn removed(held: [(i64, f64); 2], groups: &[(u32, [u32; 2])]) -> (Vec<Bound>, Vec<LossNote>) {
    let box_id = FeatureId::mint("f3d:model:feature#box-extrude").unwrap();
    let extrude = feature(
        box_id.as_str(),
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let shell = feature(
        "f3d:model:feature#shell-1",
        Some(&format!("{STREAM}:design-parameter-scope#{SCOPE}")),
        chained_shell(&held.map(|(_, z)| z)),
    );
    let topology = Topology {
        faces: vec![
            bare_face("f3d:brep:entity#2"),
            bare_face("f3d:brep:entity#3"),
        ],
        ..Topology::default()
    };
    let (mut ir, definition) = base_ir(vec![extrude, shell], Some((&box_id, topology)));

    let mut records = Records::default();
    let mut shell_scope = scope(DesignFeatureKind::Shell);
    shell_scope.input_states = vec![state(
        1,
        held.map(|(slot, z)| DesignInputEntity {
            entity: DesignGroupEntity::Face,
            slot,
            witness: witness(z),
            reversed: false,
            plain_edge: false,
        })
        .to_vec(),
    )];
    records.design_parameter_scopes.push(shell_scope);
    for (ordinal, (record, members)) in (0..).zip(groups) {
        let mut stored = group(ordinal, *record, members, DesignOperandRole::ROLE_0X10);
        stored.selected = Some(DesignGroupSelection {
            entity: DesignGroupEntity::Face,
            state_id: 1,
            slots: held.map(|(slot, _)| slot).to_vec(),
            member_slots: vec![None, None],
            inferred: false,
            member_evidence: Vec::new(),
        });
        records.design_construction_operand_groups.push(stored);
    }

    let mut losses = Vec::new();
    resolve(
        &mut ir,
        &records,
        &definition,
        &Inputs {
            scope_histories: &HashMap::new(),
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
        &mut Vec::new(),
        &mut losses,
    )
    .unwrap();
    let FeatureOperation::Shell(shell) = &ir.design.features[1].definition.operation else {
        panic!("expected a Shell")
    };
    let Picks::Rule {
        terms,
        resolved: Some(faces),
        ..
    } = &shell.removed.picks
    else {
        panic!("expected a set of picks")
    };
    assert!(terms.is_empty());
    let faces = faces
        .as_slice()
        .iter()
        .map(|pick| (pick.witness.clone().unwrap(), pick.resolved.clone()))
        .collect();
    (faces, losses)
}

#[test]
fn a_chain_without_a_seed_resolves_each_face_through_its_stored_geometry() {
    // The set orders its picks by height, in one case against the slot order.
    for held in [[(2, -1.0), (3, 4.0)], [(2, 4.0), (3, -1.0)]] {
        let (faces, losses) = removed(held, &[(200, [201, 202])]);
        assert_eq!(faces.len(), 2);
        for (slot, z) in held {
            let face = FaceId::mint(format!("f3d:brep:entity#{slot}")).unwrap();
            assert!(
                faces.contains(&(witness(z), Some(vec![EntityRef::Face(face)]))),
                "{held:?}: {faces:?}"
            );
        }
        let unresolved = F3dLossCode::FeatureShellRemovedFaceUnresolved.kind();
        assert!(losses.iter().all(|loss| loss.code != unresolved));
    }
}

#[test]
fn a_chain_without_a_seed_in_a_scope_with_two_joint_groups_stays_native_and_is_charged() {
    let (faces, losses) = removed(
        [(2, -1.0), (3, 4.0)],
        &[(200, [201, 202]), (210, [211, 212])],
    );
    assert!(faces.iter().all(|(_, resolved)| resolved.is_none()));
    let unresolved: Vec<_> = losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::FeatureShellRemovedFaceUnresolved.kind())
        .map(|loss| loss.message.as_str())
        .collect();
    assert_eq!(
        unresolved,
        ["feature f3d:model:feature#shell-1: 2 of the picks that its removed face group selects together name no entity of the state before the feature."]
    );
}
