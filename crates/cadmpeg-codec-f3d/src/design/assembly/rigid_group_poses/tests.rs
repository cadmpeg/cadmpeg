// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::indexing_slicing)]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::test_support::service_decode_context;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_ir::ExternalDocument;

use super::state_member_poses;
use crate::loss::F3dLossCode;
use crate::test_support::own_path_fixture::{listed_pose, own_pose};
use crate::test_support::rigid_group_fixture::rigid_scope;
use crate::xref::operation_pose::OperationPose;
use cadmpeg_f3d_native::records::feature::assembly_features::{
    DesignComponentOccurrence, DesignComponentOccurrenceDraft, DesignComponentOccurrencePlacement,
};
use cadmpeg_f3d_native::records::feature::owner::DesignScopeOwner;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopeTailFlags,
};
use cadmpeg_f3d_native::records::feature::scope_joint::{
    Connector, JointForm, Operand, ScopeJoint, ScopeMotion,
};
use cadmpeg_f3d_native::records::xref::{XrefCurrentPose, XrefReference};

const STREAM: &str = "f3d:Design1/BulkStream.dat";
const COMP_GUID: &str = "11111111-1111-4111-8111-111111111111";
const ZERO_GUID: &str = "00000000-0000-0000-0000-000000000000";

fn def_id(name: &str) -> ProductDefinitionId {
    format!("f3d:model:component#{name}").try_into().unwrap()
}

fn occ_id(name: &str) -> OccurrenceId {
    format!("f3d:model:occurrence#{name}").try_into().unwrap()
}

fn affine(rows: [[f64; 4]; 3]) -> Transform {
    Transform::affine(rows).unwrap()
}

fn translate(x: f64, y: f64, z: f64) -> Transform {
    affine([[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]])
}

fn rotate_z_90_at(x: f64, y: f64, z: f64) -> Transform {
    affine([[0.0, -1.0, 0.0, x], [1.0, 0.0, 0.0, y], [0.0, 0.0, 1.0, z]])
}

fn non_rigid_scope(id: &str) -> DesignParameterScope {
    DesignParameterScope::try_empty(id, DesignFeatureKind::Assemble, 100).unwrap()
}

fn joint_pair(id: &str, scope: &str, first: Connector, second: Connector) -> ScopeJoint {
    ScopeJoint {
        id: format!("f3d:model:joint#{id}").try_into().unwrap(),
        scope: scope.to_owned(),
        form: JointForm::Motion(ScopeMotion::RIGID),
        connectors: [first, second],
        sense: None,
        refused: false,
    }
}

fn connector(operand: Operand, frame: Transform) -> Connector {
    Connector {
        operand,
        frame,
        member_root: None,
        origin: None,
        joint_origin: None,
    }
}

fn local_carrier(rec: u32, with_current_pose: bool) -> DesignComponentOccurrence {
    let mut co = DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
        id: format!("{STREAM}:design-component-occurrence#{rec}"),
        class_tag: "318".to_owned().try_into().unwrap(),
        record_index: rec,
        byte_offset: 0,
        component_record_index: 3,
        component_guid: COMP_GUID.to_owned().try_into().unwrap(),
        occurrence_guid: format!("22222222-2222-4222-8222-{rec:012}")
            .try_into()
            .unwrap(),
        placement: DesignComponentOccurrencePlacement::Base,
        owner_entity: 4,
    })
    .unwrap();
    if with_current_pose {
        co.current_pose = Some(XrefCurrentPose {
            carrier_record_index: u64::from(rec) + 1000,
            frame_bytes: Vec::new().into(),
            transform: None,
            last_operation_record_index: None,
            superseded: false,
        });
    }
    co
}

fn xref_record(idx: u32, with_pose: bool) -> XrefReference {
    let idx_u64 = u64::from(idx);
    let mut reference = crate::test_support::placed_xref_reference(idx, STREAM, 500 + idx_u64);
    reference.relative_path = format!("part-{idx}.f3d").try_into().unwrap();
    reference.current_pose = with_pose.then(|| XrefCurrentPose {
        carrier_record_index: 600 + idx_u64,
        frame_bytes: Vec::new().into(),
        transform: None,
        last_operation_record_index: None,
        superseded: false,
    });
    reference
}

fn assert_transform_close(actual: Transform, expected: Transform) {
    for (idx, (a, b)) in actual
        .rows()
        .iter()
        .flatten()
        .zip(expected.rows().iter().flatten())
        .enumerate()
    {
        assert!(
            (a - b).abs() < 1e-6,
            "entry {idx} mismatch: actual={a}, expected={b}"
        );
    }
}

#[test]
fn rigid_group_propagates_non_identity_locator_poses_for_unplaced_and_nested_members() {
    let ctx = service_decode_context();
    let mut ir = CadIr::empty();
    let root_def = def_id("root");
    let part_def = def_id("part");
    let sub_def = def_id("sub");
    let doc_def = crate::xref::document_definition_id("part.f3d");

    let mut root_pd = ProductDefinition::new(root_def, Storage::Embedded);
    root_pd.occurrences = vec![occ_id("a"), occ_id("parent"), occ_id("xref-0")];
    let mut sub_pd = ProductDefinition::new(sub_def.clone(), Storage::Embedded);
    sub_pd.occurrences = vec![occ_id("nested")];
    let part_pd = ProductDefinition::new(part_def.clone(), Storage::Embedded);
    let doc_pd = ProductDefinition::new(
        doc_def.clone(),
        Storage::File {
            document: ExternalDocument::default(),
            source: None,
        },
    );
    ir.model.product_definitions = vec![root_pd, sub_pd, part_pd, doc_pd];

    let group_frame = rotate_z_90_at(10.0, 20.0, 30.0);
    let loc_a = rotate_z_90_at(1.0, 2.0, 3.0);
    let loc_nested = translate(-2.0, 4.0, 1.0);
    let loc_xref = translate(0.0, 0.0, -5.0);
    let parent_tf = translate(5.0, 0.0, 0.0);

    let carriers = [
        local_carrier(10, false),
        local_carrier(11, false),
        local_carrier(12, false),
    ];
    let xref_ref = xref_record(0, false);

    ir.model.occurrences = vec![
        Occurrence::new(occ_id("a"), part_def.clone(), Some(Transform::identity())),
        Occurrence::new(occ_id("parent"), sub_def, Some(parent_tf)),
        Occurrence::new(occ_id("nested"), part_def, Some(Transform::identity())),
        Occurrence::new(occ_id("xref-0"), doc_def, Some(Transform::identity())),
    ];
    ir.model.occurrences[0].native_ref = cadmpeg_ir::native::native_record_id(&carriers[0].id);
    ir.model.occurrences[1].native_ref = cadmpeg_ir::native::native_record_id(&carriers[1].id);
    ir.model.occurrences[2].native_ref = cadmpeg_ir::native::native_record_id(&carriers[2].id);
    ir.model.occurrences[3].native_ref = cadmpeg_ir::native::native_record_id(&xref_ref.id);

    let scope_id = format!("{STREAM}:design-parameter-scope#100");
    let scope = rigid_scope(&scope_id, None);
    let ns = ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d"));
    cadmpeg_f3d_native::native::set_parameter_scopes_arena(&ctx, ns, &[scope]).unwrap();
    ns.set_arena(&ctx, "design_component_occurrences", &carriers)
        .unwrap();
    ns.set_arena(&ctx, "xref_references", &[xref_ref]).unwrap();

    let mut joints = vec![
        joint_pair(
            "g-0",
            &scope_id,
            connector(
                Operand::root("00000000-0000-0000-0000-000000000000".into(), Vec::new()),
                group_frame,
            ),
            connector(
                Operand::occurrence(occ_id("a"), "a".into(), Vec::new()),
                loc_a,
            ),
        ),
        joint_pair(
            "g-1",
            &scope_id,
            connector(
                Operand::root("00000000-0000-0000-0000-000000000000".into(), Vec::new()),
                group_frame,
            ),
            connector(
                Operand::occurrence(occ_id("nested"), "nested".into(), Vec::new()),
                loc_nested,
            ),
        ),
        joint_pair(
            "g-2",
            &scope_id,
            connector(
                Operand::root("00000000-0000-0000-0000-000000000000".into(), Vec::new()),
                group_frame,
            ),
            connector(
                Operand::occurrence(occ_id("xref-0"), "xref-0".into(), Vec::new()),
                loc_xref,
            ),
        ),
    ];

    let mut losses = vec![crate::design::assembly::joint_placed_occurrence_loss(1).unwrap()];
    let changed = state_member_poses(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        &mut ir,
        &mut joints,
        (&BTreeSet::new(), &BTreeSet::new()),
        &BTreeMap::new(),
        &mut losses,
    )
    .unwrap();
    assert_eq!(changed, 3);
    assert!(
        losses.is_empty(),
        "expected joint-placed loss to clear: {losses:?}"
    );

    let expected_a = group_frame
        .compose(loc_a.try_inverse_affine().unwrap())
        .unwrap();
    let expected_nested_world = group_frame
        .compose(loc_nested.try_inverse_affine().unwrap())
        .unwrap();
    let expected_nested_local = parent_tf
        .try_inverse_affine()
        .unwrap()
        .compose(expected_nested_world)
        .unwrap();
    let expected_xref = group_frame
        .compose(loc_xref.try_inverse_affine().unwrap())
        .unwrap();

    assert_transform_close(ir.model.occurrences[0].transform.unwrap(), expected_a);
    assert_transform_close(ir.model.occurrences[1].transform.unwrap(), parent_tf);
    assert_transform_close(
        ir.model.occurrences[2].transform.unwrap(),
        expected_nested_local,
    );
    assert_transform_close(ir.model.occurrences[3].transform.unwrap(), expected_xref);
}

#[test]
fn rigid_group_respects_explicit_poses_suppression_and_non_rigid_groups() {
    let ctx = service_decode_context();
    let mut ir = CadIr::empty();
    let root_def = def_id("root");
    let part_def = def_id("part");

    let mut root_pd = ProductDefinition::new(root_def, Storage::Embedded);
    root_pd.occurrences = vec![
        occ_id("explicit"),
        occ_id("protected"),
        occ_id("suppressed_member"),
        occ_id("non_rigid_member"),
    ];
    ir.model.product_definitions = vec![
        root_pd,
        ProductDefinition::new(part_def.clone(), Storage::Embedded),
    ];

    let carriers = [
        local_carrier(10, true),
        local_carrier(11, false),
        local_carrier(12, false),
        local_carrier(13, false),
    ];
    ir.model.occurrences = vec![
        Occurrence::new(
            occ_id("explicit"),
            part_def.clone(),
            Some(Transform::identity()),
        ),
        Occurrence::new(
            occ_id("protected"),
            part_def.clone(),
            Some(Transform::identity()),
        ),
        Occurrence::new(
            occ_id("suppressed_member"),
            part_def.clone(),
            Some(Transform::identity()),
        ),
        Occurrence::new(
            occ_id("non_rigid_member"),
            part_def,
            Some(Transform::identity()),
        ),
    ];
    for (occ, co) in ir.model.occurrences.iter_mut().zip(&carriers) {
        occ.native_ref = cadmpeg_ir::native::native_record_id(&co.id);
    }

    let active_id = format!("{STREAM}:design-parameter-scope#100");
    let suppressed_id = format!("{STREAM}:design-parameter-scope#101");
    let non_rigid_id = format!("{STREAM}:design-parameter-scope#102");
    let scopes = vec![
        rigid_scope(&active_id, None),
        rigid_scope(
            &suppressed_id,
            Some(DesignScopeTailFlags {
                suppression: [true, false],
                unevaluated: false,
                no_result: true,
                no_result_offset: 200,
                rolled_back: false,
                wide_state: None,
                state_offset: 196,
                envelope_offset: None,
            }),
        ),
        non_rigid_scope(&non_rigid_id),
    ];
    let ns = ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d"));
    cadmpeg_f3d_native::native::set_parameter_scopes_arena(&ctx, ns, &scopes).unwrap();
    ns.set_arena(&ctx, "design_component_occurrences", &carriers)
        .unwrap();

    let shifted = translate(15.0, 0.0, 0.0);
    let mut joints = vec![
        joint_pair(
            "active",
            &active_id,
            connector(
                Operand::root("00000000-0000-0000-0000-000000000000".into(), Vec::new()),
                shifted,
            ),
            connector(
                Operand::occurrence(occ_id("explicit"), "explicit".into(), Vec::new()),
                shifted,
            ),
        ),
        joint_pair(
            "active-1",
            &active_id,
            connector(
                Operand::root("00000000-0000-0000-0000-000000000000".into(), Vec::new()),
                shifted,
            ),
            connector(
                Operand::occurrence(occ_id("protected"), "protected".into(), Vec::new()),
                Transform::identity(),
            ),
        ),
        joint_pair(
            "suppressed",
            &suppressed_id,
            connector(
                Operand::root("00000000-0000-0000-0000-000000000000".into(), Vec::new()),
                shifted,
            ),
            connector(
                Operand::occurrence(occ_id("suppressed_member"), "sup".into(), Vec::new()),
                Transform::identity(),
            ),
        ),
        joint_pair(
            "non-rigid",
            &non_rigid_id,
            connector(
                Operand::root("00000000-0000-0000-0000-000000000000".into(), Vec::new()),
                shifted,
            ),
            connector(
                Operand::occurrence(occ_id("non_rigid_member"), "nr".into(), Vec::new()),
                Transform::identity(),
            ),
        ),
    ];

    let protected = BTreeSet::from([occ_id("protected")]);
    let changed = state_member_poses(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        &mut ir,
        &mut joints,
        (&protected, &BTreeSet::new()),
        &BTreeMap::new(),
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(changed, 0);
    for occ in &ir.model.occurrences {
        assert_eq!(occ.transform, Some(Transform::identity()));
    }
}

#[test]
fn a_superseded_component_path_leaves_the_member_to_its_group() {
    let ctx = service_decode_context();
    let carrier = local_carrier(10, true);
    let group_frame = rotate_z_90_at(10.0, 20.0, 30.0);
    let locator = translate(1.0, 2.0, 3.0);
    let solved = group_frame
        .compose(locator.try_inverse_affine().unwrap())
        .unwrap();
    for (superseded, expected) in [
        (BTreeSet::new(), Transform::identity()),
        (BTreeSet::from([carrier.id.clone()]), solved),
    ] {
        let mut ir = CadIr::empty();
        let mut root = ProductDefinition::new(def_id("root"), Storage::Embedded);
        root.occurrences = vec![occ_id("a")];
        ir.model.product_definitions = vec![
            root,
            ProductDefinition::new(def_id("part"), Storage::Embedded),
        ];
        let mut member = Occurrence::new(occ_id("a"), def_id("part"), Some(Transform::identity()));
        member.native_ref = cadmpeg_ir::native::native_record_id(&carrier.id);
        ir.model.occurrences = vec![member];
        let scope_id = format!("{STREAM}:design-parameter-scope#100");
        let namespace = ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d"));
        cadmpeg_f3d_native::native::set_parameter_scopes_arena(
            &ctx,
            namespace,
            &[rigid_scope(&scope_id, None)],
        )
        .unwrap();
        namespace
            .set_arena(
                &ctx,
                "design_component_occurrences",
                std::slice::from_ref(&carrier),
            )
            .unwrap();
        let mut joints = [joint_pair(
            "g-0",
            &scope_id,
            connector(Operand::root(ZERO_GUID.into(), Vec::new()), group_frame),
            connector(
                Operand::occurrence(occ_id("a"), "a".into(), Vec::new()),
                locator,
            ),
        )];
        let changed = state_member_poses(
            &ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &mut ir,
            &mut joints,
            (&BTreeSet::new(), &superseded),
            &BTreeMap::new(),
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(changed, superseded.len());
        assert_transform_close(ir.model.occurrences[0].transform.unwrap(), expected);
    }
}

fn group_moving(
    ir: &mut CadIr,
    moved: &str,
    carriers: &[DesignComponentOccurrence],
    references: &[XrefReference],
) -> (Vec<ScopeJoint>, Transform) {
    let ctx = service_decode_context();
    let scope_id = format!("{STREAM}:design-parameter-scope#100");
    let namespace = ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d"));
    cadmpeg_f3d_native::native::set_parameter_scopes_arena(
        &ctx,
        namespace,
        &[rigid_scope(&scope_id, None)],
    )
    .unwrap();
    namespace
        .set_arena(&ctx, "design_component_occurrences", carriers)
        .unwrap();
    namespace
        .set_arena(&ctx, "xref_references", references)
        .unwrap();
    let frame = rotate_z_90_at(10.0, 20.0, 30.0);
    let anchor = connector(Operand::root(ZERO_GUID.into(), Vec::new()), frame);
    let joints = group(&scope_id, &anchor, &[member(moved, Transform::identity())]);
    (joints, frame)
}

fn place_merged(
    ir: &mut CadIr,
    references: Vec<XrefReference>,
    member_tables: &[(OccurrenceId, crate::xref::XrefTable)],
    operation_poses: &BTreeMap<String, OperationPose>,
    joints: &mut [ScopeJoint],
) -> BTreeSet<OccurrenceId> {
    crate::f3z::merge::pose_passes::PosePasses {
        token: cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        table: &crate::xref::XrefTable {
            references,
            ..Default::default()
        },
        member_tables,
        operation_poses,
        superseded: &BTreeSet::new(),
        instance_scopes: &member_tables
            .iter()
            .map(|(insertion, _)| (insertion.clone(), "f3d:member".to_owned()))
            .collect(),
        joints,
    }
    .place(
        &service_decode_context(),
        ir,
        &mut BTreeSet::new(),
        &mut Vec::new(),
    )
    .unwrap()
}

#[derive(Clone, Copy, Debug)]
enum Stated {
    Chain(&'static [u64]),
    Listed(&'static [u64]),
    Table(&'static [u64], bool),
}

fn stated(by: Stated) -> (XrefReference, BTreeMap<String, OperationPose>) {
    let pose = translate(6.0, 0.0, 0.0).rows();
    let mut reference = xref_record(0, false);
    let mut tables = BTreeMap::new();
    match by {
        Stated::Chain(chain) => {
            reference.owned_poses = vec![own_pose(90, "role", 500, chain, pose)];
        }
        Stated::Listed(owners) => {
            reference.owned_poses = vec![listed_pose(90, "role", 500, owners, pose)];
        }
        Stated::Table(path, superseded) => {
            reference = xref_record(0, superseded);
            tables.insert(
                reference.id.clone(),
                OperationPose {
                    matrix: pose,
                    frame: Vec::new(),
                    carrier: 20,
                    source_root_record_index: 3,
                    outer_record_index: Some(path[0]),
                    path_record_indices: path.to_vec(),
                    path_ordinal: None,
                    table_version: Some(1),
                    record: None,
                    overruled: false,
                    container_unconfirmed: false,
                },
            );
        }
    }
    (reference, tables)
}

#[test]
fn an_own_path_keeps_its_world_pose_when_a_rigid_group_places_its_owner() {
    for (by, kept) in [
        (Stated::Chain(&[9, 10, 500]), true),
        (Stated::Listed(&[10, 9]), true),
        (Stated::Listed(&[10]), false),
        (Stated::Table(&[9, 10, 500], true), true),
        (Stated::Table(&[9, 10, 500], false), false),
    ] {
        for merged in [false, true] {
            let case = format!("{by:?} {merged}");
            let (reference, tables) = stated(by);
            let (mut ir, mut joints, frame) = moved_outer_owner(&reference);
            let posed = if merged {
                let references = references_beside(&reference);
                place_merged(&mut ir, references, &[], &tables, &mut joints)
            } else {
                place_standalone(&mut ir, &tables, &mut joints)
            };
            assert_eq!(posed, BTreeSet::from([occ_id("xref-0")]), "{case}");
            let local = |at: usize| ir.model.occurrences[at].transform.unwrap();
            assert_transform_close(local(0), frame);
            let pose = translate(60.0, 0.0, 0.0);
            let actual = if kept {
                frame.compose(local(2)).unwrap()
            } else {
                local(2)
            };
            assert!(
                (actual.rows()[0][3] - 60.0).abs() < 1e-6,
                "{case}: {actual:?}"
            );
            assert_transform_close(actual, pose);
            assert_transform_close(local(3), translate(30.0, 0.0, 0.0));
        }
    }
}

#[test]
fn the_charge_of_a_derive_source_leaves_its_occurrences_and_records() {
    use crate::xref_compose::insertion_frame::InsertionFrames;

    let token = cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec);
    for by in [
        Stated::Chain(&[9, 10, 500]),
        Stated::Table(&[9, 10, 500], true),
        Stated::Table(&[9, 10, 500], false),
    ] {
        let (reference, tables) = stated(by);
        let (mut ir, joints, _) = moved_outer_owner(&reference);
        let source = ir.clone();
        for (at, charged) in [(0, 0), (1, 1)] {
            let mut losses = Vec::new();
            crate::f3z::merge::derive_source::charge_insertion_frames(
                &service_decode_context(),
                token,
                &InsertionFrames::of_reference(&references_beside(&reference)[at].id),
                &mut ir,
                &joints,
                (&tables, &BTreeSet::new()),
                &mut losses,
            )
            .unwrap();
            assert_eq!(losses.len(), charged, "{by:?}: {losses:?}");
            for loss in losses {
                assert_eq!(loss.code, F3dLossCode::XrefPlacementPoseUnstated.kind());
                assert!(loss.message.contains("and 1 of its 1 placed"), "{by:?}");
            }
            assert_eq!(ir, source, "{by:?}");
        }
    }
}

fn references_beside(reference: &XrefReference) -> Vec<XrefReference> {
    let mut plain = xref_record(1, false);
    plain.transform = Some(translate(3.0, 0.0, 0.0).rows().try_into().unwrap());
    vec![reference.clone(), plain]
}

fn moved_outer_owner(reference: &XrefReference) -> (CadIr, Vec<ScopeJoint>, Transform) {
    let part = crate::xref::document_definition_id("part.f3d");
    let holding = |name: &str, held: &[&str]| {
        let mut definition = ProductDefinition::new(def_id(name), Storage::Embedded);
        definition.occurrences = held.iter().map(|name| occ_id(name)).collect();
        definition
    };
    let mut ir = CadIr::empty();
    ir.model.product_definitions = vec![
        holding("root", &["outer"]),
        holding("outer", &["container"]),
        holding("container", &["xref-0", "xref-1"]),
    ];
    let carriers = [local_carrier(9, false), local_carrier(10, false)];
    let references = references_beside(reference);
    let identity = Some(Transform::identity());
    ir.model.occurrences = vec![
        Occurrence::new(occ_id("outer"), def_id("outer"), identity),
        Occurrence::new(occ_id("container"), def_id("container"), identity),
        Occurrence::new(occ_id("xref-0"), part.clone(), identity),
        Occurrence::new(occ_id("xref-1"), part, Some(translate(30.0, 0.0, 0.0))),
    ];
    let records = carriers
        .iter()
        .map(|carrier| &carrier.id)
        .chain(references.iter().map(|reference| &reference.id));
    for (occurrence, record) in ir.model.occurrences.iter_mut().zip(records) {
        occurrence.native_ref = cadmpeg_ir::native::native_record_id(record);
    }
    let (joints, frame) = group_moving(&mut ir, "outer", &carriers, &references);
    (ir, joints, frame)
}

fn place_standalone(
    ir: &mut CadIr,
    tables: &BTreeMap<String, OperationPose>,
    joints: &mut [ScopeJoint],
) -> BTreeSet<OccurrenceId> {
    let ctx = service_decode_context();
    let token = cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec);
    let operations = crate::xref_compose::operation_pose::project_protected(
        &ctx,
        token,
        ir,
        tables,
        &BTreeSet::new(),
        &mut Vec::new(),
    )
    .unwrap();
    crate::xref_compose::own_path::place_with_rigid_groups(
        &ctx,
        token,
        ir,
        joints,
        (operations, &BTreeSet::new()),
        &mut Vec::new(),
    )
    .unwrap()
}

fn captured() -> Transform {
    translate(1.0, 0.0, 0.0)
}

fn recorded_outer_owner(
    reference: &XrefReference,
    outer_table: Transform,
) -> (CadIr, BTreeMap<String, OperationPose>) {
    use crate::xref::operation_pose::OperationTables;
    use crate::xref_compose::operation_pose::{bind, RootComponent};

    let ctx = service_decode_context();
    let (mut ir, _, _) = moved_outer_owner(reference);
    let mut outer = local_carrier(9, true);
    outer.current_pose.as_mut().unwrap().transform = Some(recorded(1.0).rows().try_into().unwrap());
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .set_arena(
            &ctx,
            "design_component_occurrences",
            &[outer, local_carrier(10, false)],
        )
        .unwrap();
    ir.model.occurrences[0].transform = Some(recorded(10.0));
    let table = |carrier, path: &[u64], pose: Transform| {
        let pose = OperationPose {
            matrix: pose.rows(),
            frame: Vec::new(),
            carrier,
            source_root_record_index: 3,
            outer_record_index: (path.len() > 1).then(|| path[0]),
            path_record_indices: path.to_vec(),
            path_ordinal: None,
            table_version: Some(1),
            record: None,
            overruled: false,
            container_unconfirmed: false,
        };
        ((STREAM.to_owned(), path.to_vec()), Some(pose))
    };
    let tables = OperationTables {
        poses: [
            table(20, &[9], outer_table),
            table(21, &[9, 10, 500], translate(6.0, 0.0, 0.0)),
        ]
        .into_iter()
        .collect(),
        native: cadmpeg_core::text::NamedCount::default(),
    };
    let root = RootComponent {
        record: 3,
        entity: 50,
    };
    let token = cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec);
    let bound = bind(
        &ctx,
        ir.native.own(token).unwrap(),
        &ir.model,
        tables,
        &BTreeMap::from([(STREAM.to_owned(), root)]),
        (&[], &BTreeMap::new()),
        &mut Vec::new(),
    )
    .unwrap();
    (ir, bound)
}

fn recorded(unit: f64) -> Transform {
    rotate_z_90_at(unit, 2.0 * unit, 3.0 * unit)
}

#[test]
fn a_later_move_of_an_owner_carries_an_external_occurrence_that_no_own_path_places() {
    let world = translate(60.0, 0.0, 0.0);
    let carried = translate(50.0, 0.0, 0.0);
    let (without, _) = stated(Stated::Table(&[9, 10, 500], false));
    let (alone, _) = stated(Stated::Table(&[9, 10, 500], true));
    for (reference, own) in [
        (without, false),
        (alone, false),
        (stated(Stated::Chain(&[10, 500])).0, false),
        (stated(Stated::Chain(&[9, 10, 500])).0, true),
        (stated(Stated::Listed(&[10, 9])).0, true),
    ] {
        for merged in [false, true] {
            let (mut ir, tables) = recorded_outer_owner(&reference, captured());
            assert_eq!(tables.contains_key(&reference.id), !own);
            if merged {
                let references = references_beside(&reference);
                place_merged(&mut ir, references, &[], &tables, &mut []);
            } else {
                place_standalone(&mut ir, &tables, &mut []);
            }
            let local = |at: usize| ir.model.occurrences[at].transform.unwrap();
            assert_transform_close(local(0), recorded(10.0));
            assert_transform_close(local(1), Transform::identity());
            if own {
                assert_transform_close(local(0).compose(local(2)).unwrap(), world);
            } else {
                assert_transform_close(local(2), carried);
            }
            assert_transform_close(local(3), translate(30.0, 0.0, 0.0));
        }
    }
}

#[test]
fn an_own_path_of_a_member_follows_the_rigid_group_that_places_the_member() {
    for by in [Stated::Chain(&[10, 500]), Stated::Table(&[10, 500], true)] {
        for decoded in [true, false] {
            assert_member_pose_follows_its_insertion(by, decoded);
        }
    }
}

fn assert_member_pose_follows_its_insertion(by: Stated, decoded: bool) {
    const MEMBER_STREAM: &str = "f3d:member@Design1/BulkStream.dat";
    let member_id = |name: &str| -> OccurrenceId {
        format!("f3d:member@model:occurrence#{name}")
            .try_into()
            .unwrap()
    };
    let inserted = crate::xref::document_definition_id("member.f3d");
    let container = def_id("container");
    let mut root = ProductDefinition::new(def_id("root"), Storage::Embedded);
    root.occurrences = vec![occ_id("inserted")];
    let mut design = ProductDefinition::new(inserted.clone(), Storage::Embedded);
    design.occurrences = vec![member_id("container")];
    let mut holder = ProductDefinition::new(container.clone(), Storage::Embedded);
    holder.occurrences = vec![member_id("xref-0")];
    let mut ir = CadIr::empty();
    ir.model.product_definitions = vec![root, design, holder];
    let mut insertion = xref_record(1, false);
    if !decoded {
        insertion.placement_source = None;
    }
    let mut carrier = local_carrier(10, false);
    carrier.id = format!("{MEMBER_STREAM}:design-component-occurrence#10");
    let (mut own, tables) = stated(by);
    own.id = "f3d:member@xref:reference#0-occurrence-0".to_owned();
    own.placement_source.as_mut().unwrap().stream = MEMBER_STREAM.into();
    let tables = tables
        .into_values()
        .map(|table| (own.id.clone(), table))
        .collect();
    ir.model.occurrences = vec![
        Occurrence::new(occ_id("inserted"), inserted, Some(Transform::identity())),
        Occurrence::new(
            member_id("container"),
            container,
            Some(translate(5.0, 0.0, 0.0)),
        ),
        Occurrence::new(
            member_id("xref-0"),
            crate::xref::document_definition_id("part.f3d"),
            Some(Transform::identity()),
        ),
    ];
    for (occurrence, record) in
        ir.model
            .occurrences
            .iter_mut()
            .zip([&insertion.id, &carrier.id, &own.id])
    {
        occurrence.native_ref = cadmpeg_ir::native::native_record_id(record);
    }
    let (mut joints, frame) = group_moving(
        &mut ir,
        "inserted",
        &[carrier],
        &[insertion.clone(), own.clone()],
    );
    let member_table = crate::xref::XrefTable {
        references: vec![own],
        ..Default::default()
    };
    place_merged(
        &mut ir,
        vec![insertion],
        &[(occ_id("inserted"), member_table)],
        &tables,
        &mut joints,
    );
    let local = |at: usize| ir.model.occurrences[at].transform.unwrap();
    assert_transform_close(local(0), frame);
    assert_transform_close(local(1), translate(5.0, 0.0, 0.0));
    assert_transform_close(local(2), translate(55.0, 0.0, 0.0));
}

fn linked_group(linked: ProductDefinitionId, holder: Transform) -> (CadIr, String) {
    let ctx = service_decode_context();
    let mut ir = CadIr::empty();
    let part = def_id("part");
    let mut root = ProductDefinition::new(def_id("root"), Storage::Embedded);
    root.occurrences = vec![occ_id("a"), occ_id("b"), occ_id("holder")];
    let mut document = ProductDefinition::new(linked.clone(), Storage::Embedded);
    document.occurrences = vec![occ_id("child")];
    ir.model.product_definitions = vec![
        root,
        document,
        ProductDefinition::new(part.clone(), Storage::Embedded),
    ];
    ir.model.occurrences = vec![
        Occurrence::new(occ_id("a"), part.clone(), Some(translate(10.0, 0.0, 0.0))),
        Occurrence::new(occ_id("b"), part.clone(), Some(translate(20.0, 0.0, 0.0))),
        Occurrence::new(occ_id("holder"), linked, Some(holder)),
        Occurrence::new(occ_id("child"), part, Some(translate(0.0, 7.0, 0.0))),
    ];
    let scope_id = format!("{STREAM}:design-parameter-scope#100");
    cadmpeg_f3d_native::native::set_parameter_scopes_arena(
        &ctx,
        ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d")),
        &[rigid_scope(&scope_id, None)],
    )
    .unwrap();
    (ir, scope_id)
}

fn member(name: &str, frame: Transform) -> Connector {
    connector(
        Operand::occurrence(occ_id(name), name.into(), Vec::new()),
        frame,
    )
}

fn group(scope_id: &str, first: &Connector, others: &[Connector]) -> Vec<ScopeJoint> {
    others
        .iter()
        .enumerate()
        .map(|(at, other)| joint_pair(&format!("g{at}"), scope_id, first.clone(), other.clone()))
        .collect()
}

fn state(ir: &mut CadIr, joints: &[ScopeJoint], losses: &mut Vec<LossNote>) -> usize {
    state_kept(ir, joints, &BTreeSet::new(), losses)
}

fn state_kept(
    ir: &mut CadIr,
    joints: &[ScopeJoint],
    protected: &BTreeSet<OccurrenceId>,
    losses: &mut Vec<LossNote>,
) -> usize {
    state_member_poses(
        &service_decode_context(),
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        ir,
        &mut joints.to_vec(),
        (protected, &BTreeSet::new()),
        &BTreeMap::new(),
        losses,
    )
    .unwrap()
}

#[test]
fn a_contained_occurrence_outside_the_shared_frame_carries_its_linked_holder_into_it() {
    let documents = [
        crate::xref::document_definition_id("linked.f3d"),
        ProductDefinitionId::mint("f3d:xref:product-definition#linked.f3d").unwrap(),
    ];
    for ((linked, nested), operation_placed) in documents
        .into_iter()
        .flat_map(|linked| [(linked.clone(), false), (linked, true)])
        .flat_map(|case| [(case.clone(), false), (case, true)])
    {
        let protected = if operation_placed {
            BTreeSet::from([occ_id("holder")])
        } else {
            BTreeSet::new()
        };
        let (mut ir, scope_id) = linked_group(linked, translate(500.0, 0.0, 0.0));
        let mut between = Transform::identity();
        if nested {
            between = translate(0.0, 0.0, 5.0);
            let mut shell = ProductDefinition::new(def_id("shell"), Storage::Embedded);
            shell.occurrences = vec![occ_id("child")];
            ir.model.product_definitions[1].occurrences = vec![occ_id("shell")];
            ir.model.product_definitions.push(shell);
            ir.model.occurrences.push(Occurrence::new(
                occ_id("shell"),
                def_id("shell"),
                Some(between),
            ));
        }
        let joints = group(
            &scope_id,
            &member("holder", Transform::identity()),
            &[
                member("a", translate(20.0, 0.0, 0.0)),
                member("b", translate(10.0, 0.0, 0.0)),
                member("child", translate(0.0, 0.0, 2.0)),
            ],
        );
        let mut losses = Vec::new();
        assert_eq!(state_kept(&mut ir, &joints, &protected, &mut losses), 1);
        let holder = ir.model.occurrences[2].transform.unwrap();
        let child = ir.model.occurrences[3].transform.unwrap();
        assert_transform_close(
            holder.compose(between).unwrap().compose(child).unwrap(),
            translate(30.0, 0.0, -2.0),
        );
        assert_transform_close(child, translate(0.0, 7.0, 0.0));
        assert_eq!(
            losses.iter().map(|loss| &loss.code).collect::<Vec<_>>(),
            [&F3dLossCode::AssemblyRigidGroupMajorityAssumed.kind()]
        );
        losses.clear();
        assert_eq!(state_kept(&mut ir, &joints, &protected, &mut losses), 0);
        assert!(losses.is_empty());
    }
}

#[test]
fn a_member_left_without_a_pose_keeps_it_and_the_loss_names_each_cause() {
    for (held_by_itself, unit) in [(true, 1.0), (false, f64::MAX)] {
        let pose = translate(unit, 0.0, 0.0);
        let (mut ir, scope_id) = linked_group(def_id("holder"), pose);
        ir.model.occurrences[1].transform = None;
        ir.model.occurrences[3].transform = Some(pose);
        if held_by_itself {
            let mut inner = ProductDefinition::new(def_id("inner"), Storage::Embedded);
            inner.occurrences = vec![occ_id("holder")];
            ir.model.product_definitions[0].occurrences.pop();
            ir.model.product_definitions.push(inner);
            ir.model.occurrences[3].prototype = def_id("inner");
        }
        let joints = group(
            &scope_id,
            &member("a", Transform::identity()),
            &[
                member("b", translate(4.0, 0.0, 0.0)),
                member("child", Transform::identity()),
            ],
        );
        let mut losses = Vec::new();
        assert_eq!(state(&mut ir, &joints, &mut losses), 1);
        assert_transform_close(
            ir.model.occurrences[1].transform.unwrap(),
            translate(6.0, 0.0, 0.0),
        );
        assert_eq!(ir.model.occurrences[3].transform, Some(pose));
        assert_eq!(
            losses.iter().map(|loss| &loss.code).collect::<Vec<_>>(),
            [&F3dLossCode::AssemblyRigidGroupMemberUnplaced.kind()]
        );
        assert!(losses[0].message.starts_with(&format!("{scope_id}: 1 ")));
        // The same note counts a member whose records give different poses.
        assert!(losses[0]
            .message
            .contains("their records give different poses"));
    }
}

#[test]
fn a_linked_holder_keeps_its_pose_where_the_group_names_its_contained_occurrence() {
    let linked = crate::xref::document_definition_id("linked.f3d");
    let placed = translate(500.0, 0.0, 0.0);
    let inner = [
        member("child", translate(-470.0, -7.0, 0.0)),
        connector(
            Operand::occurrence(
                occ_id("unread"),
                "child".into(),
                vec!["holder".into(), "child".into()],
            ),
            Transform::identity(),
        ),
    ];
    for inner in inner {
        let (mut ir, scope_id) = linked_group(linked.clone(), placed);
        let joints = group(
            &scope_id,
            &member("a", translate(20.0, 0.0, 0.0)),
            &[
                member("b", translate(10.0, 0.0, 0.0)),
                member("holder", Transform::identity()),
                inner,
            ],
        );
        let mut losses = Vec::new();
        assert_eq!(state(&mut ir, &joints, &mut losses), 0);
        assert_transform_close(ir.model.occurrences[2].transform.unwrap(), placed);
        assert!(losses.is_empty());
    }
}

#[test]
fn disagreeing_members_keep_their_poses_without_one_largest_shared_frame() {
    let linked = crate::xref::document_definition_id("linked.f3d");
    for (others, moved) in [
        (vec![member("b", Transform::identity())], 0),
        (
            vec![
                member("b", Transform::identity()),
                member("holder", Transform::identity()),
            ],
            0,
        ),
        (
            vec![
                member("b", translate(-10.0, 0.0, 0.0)),
                member("holder", Transform::identity()),
            ],
            1,
        ),
    ] {
        let (mut ir, scope_id) = linked_group(linked.clone(), translate(500.0, 0.0, 0.0));
        let joints = group(&scope_id, &member("a", Transform::identity()), &others);
        let mut losses = Vec::new();
        assert_eq!(state(&mut ir, &joints, &mut losses), moved);
        assert_eq!(losses.len(), moved);
    }
}

#[test]
fn an_operation_projected_direct_member_keeps_its_pose_outside_the_majority_frame() {
    let ctx = service_decode_context();
    let placed = translate(500.0, 0.0, 0.0);
    let (mut ir, scope_id) = linked_group(def_id("linked"), Transform::identity());
    let carrier = local_carrier(10, false);
    let key = carrier.id.clone();
    ir.model.occurrences[2].native_ref = cadmpeg_ir::native::native_record_id(&key);
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .set_arena(&ctx, "design_component_occurrences", &[carrier])
        .unwrap();
    let overruling = crate::xref::operation_pose::PathRecord {
        pose: placed,
        overrules: true,
    };
    let poses = [(50.0, None), (70.0, Some(overruling))].map(|(table, record)| {
        BTreeMap::from([(
            key.clone(),
            OperationPose {
                matrix: translate(table, 0.0, 0.0).rows(),
                frame: Vec::new(),
                carrier: 20,
                source_root_record_index: 3,
                outer_record_index: None,
                path_record_indices: vec![10],
                path_ordinal: None,
                table_version: Some(1),
                record,
                overruled: false,
                container_unconfirmed: false,
            },
        )])
    });
    let joints = group(
        &scope_id,
        &member("a", translate(20.0, 0.0, 0.0)),
        &[
            member("b", translate(10.0, 0.0, 0.0)),
            member("holder", Transform::identity()),
        ],
    );
    for (in_members, poses) in [false, true]
        .into_iter()
        .flat_map(|in_members| poses.iter().map(move |poses| (in_members, poses)))
    {
        let mut ir = ir.clone();
        let mut losses = Vec::new();
        let protected = if in_members {
            crate::xref_compose::operation_pose::project_in_members_protected(
                &ctx,
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
                &mut ir,
                (poses, &BTreeMap::new()),
                &BTreeSet::new(),
                &mut losses,
                &BTreeMap::new(),
            )
            .unwrap()
            .occurrences
        } else {
            crate::xref_compose::operation_pose::project_protected(
                &ctx,
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
                &mut ir,
                poses,
                &BTreeSet::new(),
                &mut losses,
            )
            .unwrap()
            .occurrences
        };
        assert_eq!(protected, BTreeSet::from([occ_id("holder")]));
        assert_transform_close(ir.model.occurrences[2].transform.unwrap(), placed);
        assert_eq!(state_kept(&mut ir, &joints, &protected, &mut losses), 0);
        assert_transform_close(ir.model.occurrences[2].transform.unwrap(), placed);
        assert!(losses
            .iter()
            .all(|loss| loss.code != F3dLossCode::AssemblyRigidGroupMajorityAssumed.kind()));
    }
}

fn group_in_component(placements: &[Transform], locator: Transform) -> (CadIr, Vec<ScopeJoint>) {
    let mut ir = CadIr::empty();
    let part = def_id("part");
    let mut root = ProductDefinition::new(def_id("root"), Storage::Embedded);
    let mut sub = ProductDefinition::new(def_id("sub"), Storage::Embedded);
    sub.occurrences = vec![occ_id("inside")];
    ir.model.occurrences = vec![Occurrence::new(
        occ_id("inside"),
        part.clone(),
        Some(Transform::identity()),
    )];
    for (at, placement) in placements.iter().enumerate() {
        let id = occ_id(&format!("sub-{at}"));
        root.occurrences.push(id.clone());
        ir.model
            .occurrences
            .push(Occurrence::new(id, def_id("sub"), Some(*placement)));
    }
    ir.model.product_definitions = vec![root, sub, ProductDefinition::new(part, Storage::Embedded)];
    let scope_id = format!("{STREAM}:design-parameter-scope#100");
    let mut scope = rigid_scope(&scope_id, None);
    scope.product_owner = Some(DesignScopeOwner::Component(def_id("sub")));
    cadmpeg_f3d_native::native::set_parameter_scopes_arena(
        &service_decode_context(),
        ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d")),
        &[scope],
    )
    .unwrap();
    let origin = connector(
        Operand::root("00000000-0000-0000-0000-000000000000".into(), Vec::new()),
        locator,
    );
    let joints = group(
        &scope_id,
        &origin,
        &[member("inside", Transform::identity())],
    );
    (ir, joints)
}

fn move_member_to_root(ir: &mut CadIr) {
    ir.model.product_definitions[1].occurrences.clear();
    ir.model.product_definitions[0]
        .occurrences
        .push(occ_id("inside"));
}

#[test]
fn an_origin_of_a_component_placed_twice_that_holds_no_member_is_a_charged_loss() {
    let (mut ir, mut joints) = group_in_component(
        &[translate(50.0, 0.0, 0.0), translate(90.0, 0.0, 0.0)],
        translate(5.0, 0.0, 0.0),
    );
    move_member_to_root(&mut ir);
    let mut losses = Vec::new();
    assert_eq!(state(&mut ir, &joints, &mut losses), 0);
    assert_transform_close(
        ir.model.occurrences[0].transform.unwrap(),
        Transform::identity(),
    );
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert_eq!(
        losses[0].code,
        F3dLossCode::AssemblyRigidGroupOriginUnplaced.kind()
    );
    assert!(losses[0].message.contains(joints[0].scope.as_str()));

    joints[0].connectors[0] = member("sub-0", translate(5.0, 0.0, 0.0));
    losses.clear();
    state(&mut ir, &joints, &mut losses);
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn an_origin_of_a_component_placed_twice_is_assumed_in_the_identity_placement() {
    let placed = translate(90.0, 0.0, 0.0);
    for placements in [
        [Transform::identity(), placed],
        [placed, Transform::identity()],
    ] {
        let (mut ir, joints) = group_in_component(&placements, translate(5.0, 0.0, 0.0));
        move_member_to_root(&mut ir);
        let mut losses = Vec::new();
        assert_eq!(state(&mut ir, &joints, &mut losses), 1);
        assert_transform_close(
            ir.model.occurrences[0].transform.unwrap(),
            translate(5.0, 0.0, 0.0),
        );
        assert_eq!(losses.len(), 1, "{losses:?}");
        assert_eq!(
            losses[0].code,
            F3dLossCode::AssemblyRigidGroupOriginUnplaced.kind()
        );
    }
}

#[test]
fn an_origin_of_a_component_placed_twice_stands_in_the_placement_that_holds_the_member() {
    let (mut ir, mut joints) = group_in_component(
        &[translate(50.0, 0.0, 0.0), translate(90.0, 0.0, 0.0)],
        translate(5.0, 0.0, 0.0),
    );
    let nested = cadmpeg_f3d_native::ids::nested_occurrence_id(&occ_id("sub-1"), &occ_id("inside"));
    ir.model.occurrences[0].id = nested.clone();
    ir.model.product_definitions[1].occurrences = vec![nested.clone()];
    joints[0].connectors[1].operand = Operand::occurrence(nested, "inside".into(), Vec::new());
    let mut losses = Vec::new();
    assert_eq!(state(&mut ir, &joints, &mut losses), 1);
    assert_transform_close(
        ir.model.occurrences[0].transform.unwrap(),
        translate(5.0, 0.0, 0.0),
    );
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn a_group_uses_no_member_that_only_a_yielding_key_names() {
    const KEY: &str = "66666666-7777-8888-9999-aaaaaaaaaaaa";
    let still = translate(0.0, 0.0, 0.0);
    for (yields, own, a, moved) in [
        (false, still, translate(10.0, 0.0, 0.0), [10.0, 6.0]),
        (true, still, translate(10.0, 0.0, 0.0), [10.0, 0.0]),
        (false, translate(5.0, 0.0, 0.0), still, [9.0, 5.0]),
        (true, translate(5.0, 0.0, 0.0), still, [0.0, 5.0]),
    ] {
        let (mut ir, scope_id) = linked_group(def_id("holder"), translate(4.0, 0.0, 0.0));
        ir.model.occurrences[0].transform = Some(a);
        ir.model.occurrences[3].transform = Some(own);
        let insert = crate::test_support::keyed_insert(STREAM, (200, 201), KEY, yields);
        ir.model.occurrences[3].native_ref =
            cadmpeg_ir::native::native_record_id(insert.id.clone());
        cadmpeg_f3d_native::native::set_parameter_scopes_arena(
            &service_decode_context(),
            ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d")),
            &[rigid_scope(&scope_id, None), insert],
        )
        .unwrap();
        let named = connector(
            Operand::occurrence(occ_id("holder"), "holder".into(), vec![KEY.to_owned()]),
            Transform::identity(),
        );
        let joints = group(&scope_id, &member("a", Transform::identity()), &[named]);
        state(&mut ir, &joints, &mut Vec::new());
        for (at, x) in [0, 3].into_iter().zip(moved) {
            assert_transform_close(
                ir.model.occurrences[at].transform.unwrap(),
                translate(x, 0.0, 0.0),
            );
        }
    }
}

#[test]
fn a_group_binds_no_linked_member_by_a_yielding_key() {
    use cadmpeg_f3d_native::records::feature::scope_joint::OperandContainer;
    const KEYS: [&str; 2] = [
        "66666666-7777-8888-9999-aaaaaaaaaaaa",
        "66666666-7777-8888-9999-bbbbbbbbbbbb",
    ];
    const ASSET: &str = "33333333-4444-4555-8666-777777777777";
    for (rigid, yields, binds) in [
        (true, true, false),
        (true, false, true),
        (false, true, true),
    ] {
        let (mut ir, scope_id) = linked_group(def_id("holder"), Transform::identity());
        let [first, second] = [(200, KEYS[0]), (300, KEYS[1])]
            .map(|(at, key)| crate::test_support::keyed_insert(STREAM, (at, at + 1), key, yields));
        for (at, insert) in [&first, &second].into_iter().enumerate() {
            ir.model.occurrences[at].native_ref =
                cadmpeg_ir::native::native_record_id(insert.id.clone());
        }
        let scope = if rigid {
            rigid_scope(&scope_id, None)
        } else {
            non_rigid_scope(&scope_id)
        };
        cadmpeg_f3d_native::native::set_parameter_scopes_arena(
            &service_decode_context(),
            ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d")),
            &[scope, first, second],
        )
        .unwrap();
        let named = connector(
            Operand::external(
                cadmpeg_core::text::NonBlankString::new(ASSET),
                KEYS[0].to_owned(),
                Vec::new(),
            ),
            Transform::identity(),
        );
        let mut joints = group(&scope_id, &member("b", Transform::identity()), &[named]);
        crate::decode::joint_descent::rebind_joint_descent(
            &service_decode_context(),
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &mut ir,
            &mut joints,
            (
                &BTreeMap::new(),
                &["a", "b"]
                    .map(|name| (occ_id(name), ASSET.to_owned()))
                    .into(),
            ),
            crate::decode::joint_descent::JointRebind::All,
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(
            matches!(
                &joints[0].connectors[1].operand.container,
                OperandContainer::Occurrence { occurrence, .. } if *occurrence == occ_id("a")
            ),
            binds
        );
    }
}

#[test]
fn conflicting_rigid_group_proposals_report_loss() {
    let (mut ir, scope_a) = linked_group(def_id("holder"), Transform::identity());
    ir.model.occurrences[1].transform = Some(Transform::identity());
    let scope_b = format!("{STREAM}:design-parameter-scope#101");
    cadmpeg_f3d_native::native::set_parameter_scopes_arena(
        &service_decode_context(),
        ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d")),
        &[rigid_scope(&scope_a, None), rigid_scope(&scope_b, None)],
    )
    .unwrap();
    let joints = [
        joint_pair(
            "ga",
            &scope_a,
            member("a", Transform::identity()),
            member("b", translate(5.0, 0.0, 0.0)),
        ),
        joint_pair(
            "gb",
            &scope_b,
            member("a", Transform::identity()),
            member("b", translate(20.0, 0.0, 0.0)),
        ),
    ];
    let mut losses = Vec::new();
    let updated = state(&mut ir, &joints, &mut losses);
    assert_eq!(updated, 0);
    assert_eq!(
        losses.iter().map(|loss| &loss.code).collect::<Vec<_>>(),
        [&F3dLossCode::AssemblyRigidGroupMemberUnplaced.kind()]
    );
}

#[test]
fn majority_targets_counts_conflicting_poses_for_one_carrier() {
    let (mut ir, _) = linked_group(def_id("holder"), Transform::identity());
    ir.model.occurrences[2].transform = Some(Transform::identity());
    let instance_scopes = BTreeMap::new();
    let tree = super::InstanceTree::new(
        &ir.model.product_definitions,
        &ir.model.occurrences,
        &instance_scopes,
    );
    let conn = member("a", Transform::identity());
    let connectors = [&conn];
    let resolved = [
        super::ResolvedMember {
            occ_idx: Some(2),
            parent_world: Transform::identity(),
            locator: Transform::identity(),
            member_world: Transform::identity(),
            frame: translate(1.0, 0.0, 0.0),
            anchor_explicit: false,
            unplaced_identity: false,
        },
        super::ResolvedMember {
            occ_idx: Some(2),
            parent_world: Transform::identity(),
            locator: translate(5.0, 0.0, 0.0),
            member_world: Transform::identity(),
            frame: translate(1.0, 0.0, 0.0),
            anchor_explicit: false,
            unplaced_identity: false,
        },
        super::ResolvedMember {
            occ_idx: Some(1),
            parent_world: Transform::identity(),
            locator: Transform::identity(),
            member_world: Transform::identity(),
            frame: Transform::identity(),
            anchor_explicit: false,
            unplaced_identity: false,
        },
        super::ResolvedMember {
            occ_idx: Some(0),
            parent_world: Transform::identity(),
            locator: Transform::identity(),
            member_world: Transform::identity(),
            frame: Transform::identity(),
            anchor_explicit: true,
            unplaced_identity: false,
        },
    ];
    let (targets, unposed) = super::majority_targets(
        &ir,
        &resolved,
        &connectors,
        &tree,
        &BTreeMap::new(),
        &BTreeSet::new(),
        |_| false,
    )
    .unwrap();
    assert!(targets.is_empty());
    assert_eq!(unposed, 1);
}
