// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::test_support::service_decode_context;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use super::member_source;
use crate::f3z::merge::MemberDefinition;
use crate::loss::F3dLossCode;
use crate::records::feature::owner::DesignScopeOwner;
use crate::records::feature::scope_joint::{Operand, OperandContainer, ScopeJoint};
use crate::test_support::rigid_group_fixture::rigid_scope;

const ORIGIN: &str = "00000000-0000-0000-0000-000000000000";
const SCOPE: &str = "f3d:k1@Design1/BulkStream.dat:design-parameter-scope#100";

fn along_x(x: f64) -> Transform {
    Transform::affine([
        [1.0, 0.0, 0.0, x],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap()
}

fn component(name: &str) -> ProductDefinitionId {
    ProductDefinitionId::mint(format!("f3d:k1@model:component#{name}")).unwrap()
}

fn occurrence(id: &str) -> OccurrenceId {
    OccurrenceId::mint(id).unwrap()
}

/// The x displacement of the occurrence `id`.
fn displacement(ir: &CadIr, id: &str) -> f64 {
    ir.model
        .occurrences
        .iter()
        .find(|row| row.id.as_str() == id)
        .unwrap()
        .transform
        .map_or(0.0, |transform| transform.rows()[0][3])
}

/// An archive that places its member twice. The member places the component
/// `sub` at each of `placements` and an occurrence of each of `members`, which
/// are given by name, definition and x displacement. `sub` owns the rigid group
/// of those occurrences, after its own origin at 5 mm along x where `origin`.
fn archive(
    placements: &[f64],
    origin: bool,
    members: &[(&str, ProductDefinitionId, f64)],
) -> (CadIr, Vec<ScopeJoint>, BTreeMap<OccurrenceId, String>) {
    let ctx = service_decode_context();
    let definition = crate::ids::member_definition_id(None, "k1").unwrap();
    let mut occurrences = placements
        .iter()
        .enumerate()
        .map(|(at, x)| {
            Occurrence::new(
                occurrence(&format!("f3d:k1@model:occurrence#sub-{at}")),
                component("sub"),
                Some(along_x(*x)),
            )
        })
        .collect::<Vec<_>>();
    let mut operands = Vec::new();
    if origin {
        operands.push(Operand::root(ORIGIN.to_owned(), Vec::new()));
    }
    for (name, prototype, x) in members {
        let id = occurrence(&format!("f3d:k1@model:occurrence#{name}"));
        operands.push(Operand::occurrence(
            id.clone(),
            (*name).to_owned(),
            Vec::new(),
        ));
        occurrences.push(Occurrence::new(id, prototype.clone(), Some(along_x(*x))));
    }
    let first = operands.remove(0);
    let group = operands
        .into_iter()
        .enumerate()
        .map(|(at, second)| {
            let id = format!("f3d:k1@model:joint#group-{at}");
            let mut joint = ScopeJoint::fixed(&id, SCOPE, [first.clone(), second]);
            if origin {
                joint.connectors[0].frame = along_x(5.0);
            }
            joint
        })
        .collect();
    let member = MemberDefinition {
        asset: None,
        definition: definition.clone(),
        scope: "k1".to_owned(),
        occurrences,
        joints: group,
        table: crate::xref::XrefTable::default(),
    };

    let mut ir = CadIr::empty();
    let mut root = ProductDefinition::new(
        crate::tree::file_root_id(),
        Storage::File {
            document: cadmpeg_ir::products::ExternalDocument::default(),
            source: None,
        },
    );
    let mut document = ProductDefinition::new(
        definition.clone(),
        Storage::File {
            document: cadmpeg_ir::products::ExternalDocument::path("member.f3d"),
            source: Some(member_source()),
        },
    );
    let mut joints = Vec::new();
    let mut scopes = BTreeMap::new();
    for (key, x) in [("k1", 1000.0), ("k2", 2000.0)] {
        let placing = occurrence(&format!("f3d:model:occurrence#{key}"));
        let (instance, stated) = member.instantiate(&ctx, key, &placing).unwrap();
        root.occurrences.push(placing.clone());
        document
            .occurrences
            .extend(instance.occurrences.iter().map(|row| row.id.clone()));
        ir.model.occurrences.push(Occurrence::new(
            placing.clone(),
            definition.clone(),
            Some(along_x(x)),
        ));
        ir.model.occurrences.extend(instance.occurrences);
        joints.extend(stated);
        scopes.insert(placing, format!("f3d:{key}"));
    }
    ir.model.product_definitions = vec![
        root,
        document,
        ProductDefinition::new(component("sub"), Storage::Embedded),
        ProductDefinition::new(component("part"), Storage::Embedded),
    ];
    let mut scope = rigid_scope(SCOPE, None);
    scope.product_owner = Some(DesignScopeOwner::Component(component("sub")));
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .set_arena(&ctx, "design_parameter_scopes", &[scope])
        .unwrap();
    (ir, joints, scopes)
}

/// State the poses of the rigid groups of `ir`.
fn state(
    ir: &mut CadIr,
    joints: &mut [ScopeJoint],
    scopes: &BTreeMap<OccurrenceId, String>,
    losses: &mut Vec<LossNote>,
) {
    crate::design::assembly::rigid_group_poses::state_member_poses(
        &service_decode_context(),
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        ir,
        joints,
        (&BTreeSet::new(), &BTreeSet::new()),
        scopes,
        losses,
    )
    .unwrap();
}

/// The origin of a component of an archive member has an occurrence and gives
/// the other members of the group no pose, in each instance of the member.
#[test]
fn an_origin_in_an_archive_member_gives_the_other_members_no_pose() {
    for (placements, origin) in [
        (&[50.0][..], None),
        (&[50.0, 0.0][..], Some("f3d:k1@model:occurrence#sub-1")),
        (&[50.0, 90.0][..], Some("f3d:k1@model:occurrence#sub-0")),
    ] {
        let part = ("part", component("part"), 0.0);
        let (mut ir, mut joints, scopes) = archive(placements, true, &[part]);
        let mut losses = Vec::new();
        state(&mut ir, &mut joints, &scopes, &mut losses);
        for instance in ["k1", "k2"] {
            let id = format!("f3d:{instance}@model:occurrence#part");
            assert!(displacement(&ir, &id).abs() < 1e-9, "{placements:?}: {id}");
        }
        let [joint] = joints.as_slice() else {
            panic!("one joint: {joints:?}")
        };
        assert_eq!(
            joint.connectors[0].origin,
            origin.map(|id| OperandContainer::Occurrence {
                occurrence: occurrence(id),
                occurrence_path: Vec::new(),
            })
        );
        assert_eq!(joint.connectors[1].origin, None);
        let codes = crate::test_support::loss_codes(&losses);
        let assumed = F3dLossCode::AssemblyRigidGroupOriginUnplaced.kind();
        assert_eq!(codes, vec![assumed; usize::from(origin.is_some())]);
        assert!(losses
            .iter()
            .all(|loss| loss.message.ends_with("gives the other members no pose")));
    }
}

/// A linked design of an archive member that a group moves from the identity
/// stays out of the count of joint-placed occurrences of the host.
#[test]
fn a_moved_occurrence_of_an_archive_member_keeps_the_joint_placed_loss_of_the_host() {
    let linked = ("linked", crate::xref::document_definition_id("l.f3d"), 0.0);
    let part = |name, x| (name, component("part"), x);
    let agreed = vec![part("a", 20.0), linked.clone()];
    let majority = vec![part("a", 20.0), part("b", 20.0), part("c", 30.0), linked];
    for members in [agreed, majority] {
        let (mut ir, mut joints, scopes) = archive(&[0.0], false, &members);
        let host = crate::design::assembly::joint_placed_occurrence_loss(1).unwrap();
        let mut losses = vec![host.clone()];
        state(&mut ir, &mut joints, &scopes, &mut losses);
        let moved = displacement(&ir, "f3d:k1@model:occurrence#linked");
        assert!((moved - 20.0).abs() < 1e-9, "{moved}");
        assert!(losses.contains(&host), "{losses:?}");
    }
}
