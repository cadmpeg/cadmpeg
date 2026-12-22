// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::indexing_slicing)]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::test_support::service_decode_context;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{ExternalDocument, Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use super::state_member_poses;
use crate::loss::F3dLossCode;
use crate::records::feature::assembly::{
    DesignAssemblyAlignment, DesignAssemblyAlignmentForm, DesignAssemblyOperandFrame,
    DesignAssemblyOperandPath, DesignAssemblyOperandPathLink, DesignAssemblyOperandQualifier,
    DesignQualifiedAssemblyOperand, TYPED_OCCURRENCE_PATH_TYPE_GUID,
};
use crate::records::feature::assembly_features::{
    DesignComponentOccurrence, DesignComponentOccurrenceDraft, DesignComponentOccurrencePlacement,
};
use crate::records::feature::owner::DesignScopeOwner;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayload, DesignScopeTailFlags,
};
use crate::records::feature::scope_joint::{Connector, JointForm, Operand, ScopeJoint};
use crate::records::identity::Located;
use crate::records::xref::{XrefCurrentPose, XrefPlacementSource, XrefReference};

const STREAM: &str = "f3d:Design1/BulkStream.dat";
const COMP_GUID: &str = "11111111-1111-4111-8111-111111111111";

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

fn rigid_scope(id: &str, flags: Option<DesignScopeTailFlags>) -> DesignParameterScope {
    let qualifier = |locator: u32| {
        let link = DesignAssemblyOperandPathLink {
            locator_reference_offset: 0,
            locator_record_index: locator,
            locator_class_tag: "337".to_owned().try_into().unwrap(),
            locator_byte_offset: 0,
            locator_scope_reference_offset: 0,
            wrapper_record_index: locator + 3,
            wrapper_reference_offset: 0,
            wrapper_class_tag: "341".to_owned().try_into().unwrap(),
            wrapper_byte_offset: 0,
            path_reference_offset: 0,
        };
        let path = DesignAssemblyOperandPath::try_new_typed(
            link,
            locator + 1,
            "384".to_owned().try_into().unwrap(),
            Some(
                TYPED_OCCURRENCE_PATH_TYPE_GUID
                    .to_owned()
                    .try_into()
                    .unwrap(),
            ),
            100,
            vec![Located {
                value: COMP_GUID.to_owned().try_into().unwrap(),
                offset: 200,
            }],
            (0..4)
                .map(|idx| Located {
                    value: COMP_GUID.to_owned().try_into().unwrap(),
                    offset: 250 + idx * 50,
                })
                .collect(),
        )
        .unwrap();
        DesignAssemblyOperandQualifier::OccurrencePath { path }
    };
    let frame = |index| DesignAssemblyOperandFrame {
        reference_record_index: index,
        reference_offset: 0,
        transform: Transform::identity().rows().try_into().unwrap(),
        transform_offset: 0,
    };
    let mut scope = DesignParameterScope::empty(id, DesignFeatureKind::Assemble, 100);
    scope
        .try_edit(|draft| {
            crate::design::test_support::lengthen_scope_frame(draft, 268);
            draft.reference_count_offset = 164;
            draft.feature_ordinal_offset = 192;
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(Vec::new());
            draft.layout_fixture_references();
            let alignment = DesignAssemblyAlignment::try_new(
                0.0,
                [0.0; 3],
                Vec::new(),
                Some(DesignAssemblyAlignmentForm::qualified(
                    [frame(30), frame(40)],
                    [qualifier(30), qualifier(40)],
                )),
            )
            .unwrap()
            .with_additional_members(vec![DesignQualifiedAssemblyOperand {
                qualifier: qualifier(50),
                frame: frame(50),
            }])
            .unwrap();
            draft.payload = DesignScopePayload::AsBuilt(Some(alignment));
        })
        .unwrap();
    scope.tail_flags = flags;
    assert!(crate::design::assembly::rigid_as_built_scope(&scope));
    scope
}

fn non_rigid_scope(id: &str) -> DesignParameterScope {
    DesignParameterScope::empty(id, DesignFeatureKind::Assemble, 100)
}

fn joint_pair(id: &str, scope: &str, first: Connector, second: Connector) -> ScopeJoint {
    ScopeJoint {
        id: format!("f3d:model:joint#{id}").try_into().unwrap(),
        scope: scope.to_owned(),
        form: JointForm::Fixed {
            angle: FiniteReal::new(0.0).unwrap(),
            offset: [FiniteReal::new(0.0).unwrap(); 3],
            limits: None,
        },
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
        });
    }
    co
}

fn xref_record(idx: u32, with_pose: bool) -> XrefReference {
    let idx_u64 = u64::from(idx);
    XrefReference {
        id: format!("f3d:xref:reference#{idx}-occurrence-0"),
        ordinal: idx,
        occurrence_ordinal: 0,
        placement_source: Some(XrefPlacementSource {
            frame_bytes: Vec::new().into(),
            occurrence_guid: None,
            stream: STREAM.into(),
            carrier_record_index: 500 + idx_u64,
            owner: None,
        }),
        from: "root.f3d".to_owned().try_into().unwrap(),
        relative_path: format!("part-{idx}.f3d").try_into().unwrap(),
        neutron_role: "role".to_owned().try_into().unwrap(),
        neutron_data: String::new(),
        transform: None,
        current_pose: with_pose.then(|| XrefCurrentPose {
            carrier_record_index: 600 + idx_u64,
            frame_bytes: Vec::new().into(),
            transform: None,
        }),
        operation_pose: None,
        contained_poses: Vec::new(),
        owned_poses: Vec::new(),
        hidden_contained: Vec::new(),
    }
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

    // Group frame G = rotate_z_90_at(10, 20, 30) set by root anchor ([]).
    // Member a is at identity and has L_a = rotate_z_90_at(1, 2, 3) -> solved W_a = G * L_a^-1.
    // Member nested sits under parent (parent at translate(5, 0, 0)), has L_nested = translate(-2, 4, 1)
    // -> solved W_nested = G * L_nested^-1, local = parent^-1 * W_nested.
    // Member xref-0 is an inserted external document stuck at identity with L_xref = translate(0, 0, -5)
    // -> solved W_xref = G * L_xref^-1, and releases joint-placed-occurrence-unsolved loss.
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
    ns.set_arena(&ctx, "design_parameter_scopes", &[scope])
        .unwrap();
    ns.set_arena(&ctx, "design_component_occurrences", &carriers)
        .unwrap();
    ns.set_arena(&ctx, "xref_references", &[xref_ref]).unwrap();

    let joints = vec![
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
        &joints,
        &BTreeSet::new(),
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
        local_carrier(10, true),  // has current_pose
        local_carrier(11, false), // protected via set
        local_carrier(12, false), // in suppressed scope
        local_carrier(13, false), // in non-rigid scope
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
    ns.set_arena(&ctx, "design_parameter_scopes", &scopes)
        .unwrap();
    ns.set_arena(&ctx, "design_component_occurrences", &carriers)
        .unwrap();

    let shifted = translate(15.0, 0.0, 0.0);
    let joints = vec![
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
        &joints,
        &protected,
        &BTreeMap::new(),
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(changed, 0);
    for occ in &ir.model.occurrences {
        assert_eq!(occ.transform, Some(Transform::identity()));
    }
}

/// A root that places the parts `a` and `b` and a linked holder of `child`,
/// with one active rigid group scope.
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
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .set_arena(
            &ctx,
            "design_parameter_scopes",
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

/// One group whose first member is `first` and whose other members follow it.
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
        joints,
        protected,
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
    let poses = BTreeMap::from([(
        key,
        crate::xref::operation_pose::OperationPose {
            matrix: translate(50.0, 0.0, 0.0).rows(),
            frame: Vec::new(),
            carrier: 20,
            source_root_record_index: 3,
            outer_record_index: None,
            path_record_indices: vec![10],
            path_ordinal: None,
            table_version: Some(1),
        },
    )]);
    let joints = group(
        &scope_id,
        &member("a", translate(20.0, 0.0, 0.0)),
        &[
            member("b", translate(10.0, 0.0, 0.0)),
            member("holder", Transform::identity()),
        ],
    );
    for in_members in [false, true] {
        let mut ir = ir.clone();
        let mut losses = Vec::new();
        let protected = if in_members {
            crate::xref_compose::operation_pose::project_in_members_protected(
                &ctx,
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
                &mut ir,
                (&poses, &BTreeMap::new()),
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
                &poses,
                &BTreeSet::new(),
                &mut losses,
            )
            .unwrap()
            .1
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

/// A group that the component `sub` owns, with the origin of `sub` as its
/// first member and the unplaced occurrence `inside` of `sub` as its second.
/// The root places `sub` at each of `placements`.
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
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .set_arena(
            &service_decode_context(),
            "design_parameter_scopes",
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

#[test]
fn the_origin_of_the_component_that_owns_a_group_stands_where_the_component_does() {
    let turned = rotate_z_90_at(50.0, 20.0, 10.0);
    for (locator, updated) in [(Transform::identity(), 0), (translate(5.0, 0.0, 0.0), 1)] {
        let (mut ir, joints) = group_in_component(&[turned], locator);
        let mut losses = Vec::new();
        assert_eq!(state(&mut ir, &joints, &mut losses), updated);
        assert_transform_close(ir.model.occurrences[0].transform.unwrap(), locator);
        assert!(losses.is_empty(), "{losses:?}");
    }
}

/// Move the member of [`group_in_component`] into the root.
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
    // A second pass over the merged design states the loss once.
    for _ in 0..2 {
        assert_eq!(state(&mut ir, &joints, &mut losses), 0);
        assert_transform_close(
            ir.model.occurrences[0].transform.unwrap(),
            Transform::identity(),
        );
        assert_eq!(losses.len(), 1, "{losses:?}");
        let loss = &mut losses[0];
        assert_eq!(
            loss.code,
            F3dLossCode::AssemblyRigidGroupOriginUnplaced.kind()
        );
        assert!(loss.message.contains(joints[0].scope.as_str()));
        loss.message = format!("xref member: {}", loss.message);
    }

    // A group that does not connect the origin needs no placement of it.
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
        // The placed member keeps its pose in a second pass, and the loss
        // stays one.
        assert_eq!(state(&mut ir, &joints, &mut losses), 0);
        assert_transform_close(
            ir.model.occurrences[0].transform.unwrap(),
            translate(5.0, 0.0, 0.0),
        );
        assert_eq!(losses.len(), 1, "{losses:?}");
        assert_eq!(
            losses[0].code,
            F3dLossCode::AssemblyRigidGroupOriginUnplaced.kind()
        );
        assert!(losses[0].message.ends_with("is assumed"));
    }
}

#[test]
fn an_origin_of_a_component_placed_twice_stands_in_the_placement_that_holds_the_member() {
    let (mut ir, mut joints) = group_in_component(
        &[translate(50.0, 0.0, 0.0), translate(90.0, 0.0, 0.0)],
        translate(5.0, 0.0, 0.0),
    );
    let nested = crate::ids::nested_occurrence_id(&occ_id("sub-1"), &occ_id("inside"));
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

/// An archive member that two occurrences of the root place, with the
/// component `sub` placed once in it. The instances share their definitions.
#[test]
fn an_origin_of_a_component_of_an_archive_member_stands_in_the_instance_of_the_group() {
    let instance = |scope: &str, name: &str| -> OccurrenceId {
        format!("f3d:{scope}@model:occurrence#{name}")
            .try_into()
            .unwrap()
    };
    let (mut ir, _) = group_in_component(&[], Transform::identity());
    let [root, sub, part] = ["root", "sub", "part"].map(def_id);
    let linked = def_id("linked");
    ir.model.occurrences = vec![
        Occurrence::new(
            occ_id("place-1"),
            linked.clone(),
            Some(translate(1000.0, 0.0, 0.0)),
        ),
        Occurrence::new(
            occ_id("place-2"),
            linked.clone(),
            Some(translate(2000.0, 0.0, 0.0)),
        ),
    ];
    let mut document = ProductDefinition::new(linked, Storage::Embedded);
    for scope in ["k1", "k2"] {
        for (name, definition, pose) in [
            ("sub", &sub, translate(50.0, 0.0, 0.0)),
            ("part", &part, Transform::identity()),
        ] {
            let id = instance(scope, name);
            document.occurrences.push(id.clone());
            ir.model
                .occurrences
                .push(Occurrence::new(id, definition.clone(), Some(pose)));
        }
    }
    let mut top = ProductDefinition::new(root, Storage::Embedded);
    top.occurrences = vec![occ_id("place-1"), occ_id("place-2")];
    ir.model.product_definitions = vec![
        top,
        document,
        ProductDefinition::new(sub.clone(), Storage::Embedded),
        ProductDefinition::new(part, Storage::Embedded),
    ];
    let scope_id = "f3d:k1@Design1/BulkStream.dat:design-parameter-scope#100";
    let mut scope = rigid_scope(scope_id, None);
    scope.product_owner = Some(DesignScopeOwner::Component(sub));
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .set_arena(
            &service_decode_context(),
            "design_parameter_scopes",
            &[scope],
        )
        .unwrap();
    let origin = connector(
        Operand::root("00000000-0000-0000-0000-000000000000".into(), Vec::new()),
        translate(5.0, 0.0, 0.0),
    );
    let other = connector(
        Operand::occurrence(instance("k1", "part"), "part".into(), Vec::new()),
        Transform::identity(),
    );
    let joints = group(scope_id, &origin, &[other]);
    let mut losses = Vec::new();
    let updated = state_member_poses(
        &service_decode_context(),
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        &mut ir,
        &joints,
        &BTreeSet::new(),
        &BTreeMap::from([
            (occ_id("place-1"), "f3d:k1".to_owned()),
            (occ_id("place-2"), "f3d:k2".to_owned()),
        ]),
        &mut losses,
    )
    .unwrap();
    assert_eq!(updated, 1);
    assert_transform_close(
        ir.model.occurrences[3].transform.unwrap(),
        translate(55.0, 0.0, 0.0),
    );
    assert!(losses.is_empty(), "{losses:?}");
}
