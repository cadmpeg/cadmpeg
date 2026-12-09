// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeSet;

use super::super::joint::Places;
use super::super::read::{Index, Scope};
use super::super::records::Records;
use super::*;
use crate::design::assembly::operand_keys::OperandKeys;
use crate::records::feature::input_state::{DesignInputEntity, DesignInputState};
use crate::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
use crate::records::identity::{Located, ReferenceRun};
use crate::records::parameters::{DesignParameterOwner, DesignParameterOwnerWire};
use crate::records::topology::construction::{
    DesignConstructionOperandGroupDraft, DesignConstructionOperandGroupFrame,
    DesignConstructionOperandGroupFrameDraft, DesignConstructionOperandRole, DesignGroupEntity,
};
use crate::records::topology::entity_selection::{
    DesignEntitySelectionOperand, DesignEntitySelectionOperandDraft, SelectionSerializationForm,
};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::feature::{FeatureDefinition, OperationFamily};
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::body::{InstanceChange, PatternInstances, PatternSeeds};
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::ops::shared::{InstanceOrientation, PatternLayout, RunSides, Spacing};
use cadmpeg_ir::design::ops::swept::{PathExtent, SectionShape, SweepOrientation, SweepSection};
use cadmpeg_ir::design::options::{BodyForm, Boolean, Thickness, WallSide};
use cadmpeg_ir::design::parameter::ParameterDefinition;
use cadmpeg_ir::design::selection::{PickTarget, Picks, Witness};
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::products::{Occurrence, ProductDefinition};
use cadmpeg_ir::scalar::Fraction;
use cadmpeg_ir::units::FinitePoint3;

mod named_delete_face;

pub(in crate::design_v11) const STREAM: &str = "f3d:Design/BulkStream.dat";
pub(in crate::design_v11) const SCOPE: u32 = 10;

pub(in crate::design_v11) fn scope_at<P>(payload: P, record: u32) -> DesignParameterScope
where
    P: TryInto<DesignScopePayload>,
    P::Error: std::fmt::Debug,
{
    DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#{record}"),
        payload,
        record,
    )
}

pub(in crate::design_v11) fn scope<P>(payload: P) -> DesignParameterScope
where
    P: TryInto<DesignScopePayload>,
    P::Error: std::fmt::Debug,
{
    scope_at(payload, SCOPE)
}

/// A work plane at `record` whose frame is the model's, moved 5 mm along x.
pub(in crate::design_v11) fn work_plane(record: u32) -> DesignParameterScope {
    let mut plane = scope_at(DesignFeatureKind::WorkPlane, record);
    plane.with_work_plane_transform(
        [
            [1.0, 0.0, 0.0, 0.5],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ]
        .try_into()
        .unwrap(),
    );
    plane
}

pub(in crate::design_v11) fn group(
    ordinal: u32,
    record: u32,
    members: &[u32],
    role: DesignOperandRole,
) -> DesignConstructionOperandGroup {
    DesignConstructionOperandGroup::try_from(DesignConstructionOperandGroupDraft {
        id: format!("{STREAM}:group#{record}"),
        scope_record_index: SCOPE,
        scope_reference_ordinal: ordinal,
        record_index: record,
        byte_offset: 0,
        class_tag: "262".to_owned().try_into().unwrap(),
        members: members
            .iter()
            .zip((0..).step_by(11))
            .map(|(value, offset)| Located {
                value: *value,
                offset,
            })
            .collect(),
        lost_edge_references: Vec::new(),
        frame: DesignConstructionOperandGroupFrame::try_from(
            DesignConstructionOperandGroupFrameDraft {
                member_count_offset: 0,
                auxiliary_records: Vec::new(),
                auxiliary_paths: Vec::new(),
                trailing_records: Vec::new(),
                trailing_transforms: Vec::new(),
                trailing_dual_transforms: Vec::new(),
                trailing_flags: Vec::new(),
                opaque_index: 1,
                opaque_index_offset: 18,
                opaque_scalar: 0.0,
                opaque_scalar_offset: 22,
                variant: false,
                closing_flag: false,
            },
        )
        .unwrap(),
        operand_role: DesignConstructionOperandRole::Other(role),
        role_offset: 0,
        paired_class_tag: "258".to_owned().try_into().unwrap(),
        paired_byte_offset: 0,
    })
    .unwrap()
}

/// The entity selection at `record` that names `identity` alone.
pub(in crate::design_v11) fn entity(
    record: u32,
    identity: u64,
    edge: Option<i64>,
) -> DesignEntitySelectionOperand {
    DesignEntitySelectionOperand::try_new(DesignEntitySelectionOperandDraft {
        id: format!("{STREAM}:entity-selection#{record}"),
        scope_record_index: SCOPE,
        group_record_index: 100,
        group_member_ordinal: 0,
        record_index: record,
        byte_offset: 0,
        class_tag: "372".to_owned().try_into().unwrap(),
        asset_id: "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"
            .to_owned()
            .try_into()
            .unwrap(),
        asset_id_offset: 0,
        context_id: "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e"
            .to_owned()
            .try_into()
            .unwrap(),
        context_id_offset: 0,
        serialization_form: SelectionSerializationForm::Zero,
        identity_record_index: record + 3,
        identity_record_offset: 0,
        primary_identity: identity,
        primary_identity_offset: 21,
        secondary: None,
        historical_edge_candidates: Vec::new(),
        historical_face_candidates: Vec::new(),
        resolved_edge_slot: edge,
        next_record_index: record + 4,
        next_byte_offset: 29,
    })
    .unwrap()
}

/// `scope` with the ordered references `records`.
pub(in crate::design_v11) fn referring(
    mut scope: DesignParameterScope,
    records: &[u32],
) -> DesignParameterScope {
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(records.to_vec());
            draft.layout_fixture_references();
            draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
            draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

/// The records of a document whose first scope is the one under test.
pub(in crate::design_v11) struct Document {
    pub(in crate::design_v11) records: Records,
    pub(in crate::design_v11) parameters: Vec<DesignParameter>,
    pub(in crate::design_v11) places: HashMap<String, OwnerPlace>,
    pub(in crate::design_v11) ir: cadmpeg_ir::CadIr,
    pub(in crate::design_v11) sketches: super::super::sketch::Sketches,
    pub(in crate::design_v11) body_tails:
        Vec<crate::design::decode::body_reference_tails::TailBodyNodes>,
    definitions: Vec<ProductDefinition>,
    pub(in crate::design_v11) occurrences: Vec<Occurrence>,
}

pub(in crate::design_v11) struct Stated {
    pub(in crate::design_v11) operation: FeatureOperation,
    pub(in crate::design_v11) marked: bool,
    pub(in crate::design_v11) losses: Vec<LossNote>,
    pub(in crate::design_v11) marks: Vec<Mark>,
}

impl Document {
    pub(in crate::design_v11) fn new(scopes: impl Into<Vec<DesignParameterScope>>) -> Self {
        Self {
            records: Records {
                design_parameter_scopes: scopes.into(),
                ..Records::default()
            },
            parameters: Vec::new(),
            places: HashMap::new(),
            ir: cadmpeg_ir::CadIr::empty(),
            sketches: super::super::sketch::Sketches::default(),
            body_tails: Vec::new(),
            definitions: Vec::new(),
            occurrences: Vec::new(),
        }
    }

    pub(in crate::design_v11) fn groups(
        mut self,
        groups: impl IntoIterator<Item = DesignConstructionOperandGroup>,
    ) -> Self {
        self.records
            .design_construction_operand_groups
            .extend(groups);
        self
    }

    pub(in crate::design_v11) fn entities(
        mut self,
        entities: impl IntoIterator<Item = DesignEntitySelectionOperand>,
    ) -> Self {
        self.records
            .design_entity_selection_operands
            .extend(entities);
        self
    }

    pub(in crate::design_v11) fn held_operation(mut self, operation: FeatureOperation) -> Self {
        self.ir.design.features.push(Feature {
            id: self.id(),
            name: None,
            suppressed: None,
            definition: FeatureDefinition {
                operation,
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            unstated: None,
            native_ref: None,
        });
        self
    }

    /// Scalar owners of the first scope, each a record and its stored value.
    pub(in crate::design_v11) fn owners(
        mut self,
        owners: impl IntoIterator<Item = (u32, f64)>,
    ) -> Self {
        let owners = (0..).zip(owners).map(|(local_ordinal, (record, value))| {
            DesignParameterOwner::try_from(DesignParameterOwnerWire {
                id: format!("{STREAM}:design-parameter-owner#{record}"),
                byte_offset: 120,
                frame_length: 104,
                class_tag: "292".to_owned().try_into().unwrap(),
                record_index: record,
                scope_record_index: SCOPE,
                local_ordinal,
                evaluated_value: value,
                evaluated_value_offset: 160,
                parameter_record_index: record - 1,
                owned_ordinal: 0,
                variant: Some(0),
                companion_record_index: record + 1,
            })
            .unwrap()
        });
        self.records.design_parameter_owners.extend(owners);
        self
    }

    /// Occurrences that the definition of the scope lists, by their keys.
    pub(in crate::design_v11) fn occurrences(mut self, keys: &[&str]) -> Self {
        let mut root = ProductDefinition::new(
            crate::tree::file_root_id(),
            cadmpeg_ir::products::Storage::Embedded,
        );
        root.occurrences = keys.iter().map(|key| occurrence(key)).collect();
        self.occurrences = root
            .occurrences
            .iter()
            .map(|id| Occurrence::new(id.clone(), root.id.clone(), None))
            .collect();
        self.definitions = vec![root];
        self
    }

    pub(in crate::design_v11) fn id(&self) -> FeatureId {
        crate::ids::neutral_feature_id(&self.records.design_parameter_scopes[0])
    }

    /// A parameter of the first feature whose source role is `role`.
    pub(in crate::design_v11) fn parameter(
        mut self,
        role: &str,
        kind: ValueKind,
        value: ParameterValue,
    ) -> Self {
        let ordinal = self.parameters.len();
        self.parameters.push(DesignParameter {
            id: cadmpeg_ir::design::ids::ParameterId::mint(format!(
                "f3d:model:parameter#{ordinal}"
            ))
            .unwrap(),
            scope: cadmpeg_ir::ids::ProductDefinitionId::mint("f3d:model:component#test").unwrap(),
            owner: Some(ParameterOwner::Feature(self.id())),
            position: None,
            name: None,
            kind: Some(kind),
            unit: None,
            definition: ParameterDefinition::Unset,
            value: Some(value),
            display: None,
            tolerance: None,
            decimals: None,
            comment: None,
            native_options: NativeOptions::new(),
            source_settings: BTreeMap::from([(
                cadmpeg_ir::codec_name!("f3d:role"),
                NativeOption::Text(Dimension::Literal(
                    cadmpeg_core::text::NonBlankString::new(role).unwrap(),
                )),
            )]),
            native_ref: None,
        });
        self
    }

    /// The operation of the first scope, with every scope a feature of the
    /// design.
    pub(in crate::design_v11) fn stated(&self) -> Stated {
        self.stated_with_transfers(&HashMap::new())
    }

    pub(in crate::design_v11) fn stated_with_transfers(
        &self,
        transfers: &HashMap<FeatureId, OccurrenceId>,
    ) -> Stated {
        let ids = self
            .records
            .design_parameter_scopes
            .iter()
            .map(crate::ids::neutral_feature_id)
            .collect::<BTreeSet<_>>();
        let root = crate::tree::file_root_id();
        let definitions = BTreeMap::from([(String::new(), root.clone())]);
        let spanned = BTreeSet::from([root.clone()]);
        let places = Places::new(
            &self.definitions,
            &self.occurrences,
            OperandKeys::new(&[], &[], &[]),
        );
        let scope = Scope {
            definition: &root,
            spanned: &spanned,
            definitions: &definitions,
            places: &places,
            inserted: None,
        };
        let mut index = Index::new(
            &self.records,
            &self.ir.model.assets,
            None,
            (
                &self.ir.geometry.bodies,
                &self.ir.geometry.subds,
                &self.ir.geometry.procedural_surfaces,
            ),
            &self.ir.design.features,
        );
        index.body_tails = self.body_tails.clone();
        let read = Read::new(&index, &self.sketches, &ids, scope);
        let mut features = [Feature {
            unstated: None,
            id: self.id(),
            name: None,
            suppressed: None,
            definition: FeatureDefinition {
                operation: FeatureOperation::unresolved(OperationFamily::Combine),
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            native_ref: cadmpeg_ir::native::native_record_id(
                self.records.design_parameter_scopes[0].id.clone(),
            ),
        }];
        let mut joined = super::super::place::creations(
            &mut features,
            &[],
            &BTreeMap::new(),
            &self.records,
            &places,
            &spanned,
        );
        joined.extend(
            transfers
                .iter()
                .map(|(feature, occurrence)| (feature.clone(), occurrence.clone())),
        );
        let transfers = &joined;
        let mut losses = Vec::new();
        let projected = crate::test_support::with_decode_context(|ctx| {
            project(
                ctx,
                &mut features,
                &read,
                Inputs {
                    parameters: &self.parameters.iter().collect::<Vec<_>>(),
                    scopes: &self.records.design_parameter_scopes,
                    places: &self.places,
                    transfers,
                },
                &mut losses,
            )
        })
        .unwrap();
        let marks = projected.marks;
        let [feature] = features;
        Stated {
            operation: feature.definition.operation,
            marked: feature.unstated == Some(Unstated::Members),
            losses,
            marks,
        }
    }
}

impl Stated {
    /// The value of each marked field of the operation, with its exactness.
    pub(in crate::design_v11) fn inexact(&self) -> Vec<(serde_json::Value, Exactness)> {
        let operation = json::to_value(&self.operation).unwrap();
        let value = |mark: &Mark| {
            let field = format!("/{}", mark.field.replace('.', "/"));
            (operation.pointer(&field).unwrap().clone(), mark.exactness)
        };
        self.marks.iter().map(value).collect()
    }

    /// Whether the operation states every operand.
    pub(in crate::design_v11) fn complete(&self) -> bool {
        !self.marked && !self.noted(F3dLossCode::FeatureDesignOperandOmitted)
    }

    pub(in crate::design_v11) fn noted(&self, code: F3dLossCode) -> bool {
        self.losses.iter().any(|loss| loss.code == code.kind())
    }

    /// Whether the note of the operands in the terms of the source names
    /// `operand`.
    pub(in crate::design_v11) fn native(&self, operand: &str) -> bool {
        let native = F3dLossCode::FeatureDesignOperandNative.kind();
        self.losses
            .iter()
            .any(|loss| loss.code == native && loss.message.contains(operand))
    }

    /// Whether the one loss of omitted operands names `operand`.
    pub(in crate::design_v11) fn lost(&self, operand: &str) -> bool {
        let omitted = F3dLossCode::FeatureDesignOperandOmitted.kind();
        let mut losses = self.losses.iter().filter(|loss| loss.code == omitted);
        matches!((losses.next(), losses.next()), (Some(loss), None)
            if loss.message.contains(operand))
    }
}

pub(in crate::design_v11) fn picks<O: MemberOrder>(selection: &Selection<O>) -> &[Picked] {
    let Picks::Named(members) = &selection.picks else {
        panic!("expected named picks")
    };
    members.as_slice()
}

pub(in crate::design_v11) fn occurrence(key: &str) -> OccurrenceId {
    OccurrenceId::mint(format!("f3d:model:occurrence#{key}")).unwrap()
}

/// The operand record that names each pick.
pub(in crate::design_v11) fn names<O: MemberOrder>(selection: &Selection<O>) -> Vec<i64> {
    picks(selection)
        .iter()
        .map(|pick| match &pick.native.as_ref().unwrap().value {
            NativeNameValue::Integers(values) => values[0],
            NativeNameValue::Text(_) | NativeNameValue::Bytes(_) => panic!("expected a record"),
        })
        .collect()
}

pub(in crate::design_v11) fn reference(input: &ConstructionInput) -> &OrderedSelection {
    let Some(InputReference::Picks(selection)) = &input.reference else {
        panic!("expected picks")
    };
    selection
}

pub(in crate::design_v11) fn datum(plane: &DesignParameterScope) -> PickTarget {
    PickTarget::Datum {
        feature: crate::ids::neutral_feature_id(plane),
        part: None,
    }
}

pub(in crate::design_v11) fn combine_transition(
    scope: &mut DesignParameterScope,
    delete: bool,
    incomplete: bool,
) -> crate::history_records::AsmHistory {
    use crate::history_records::{
        AsmDeltaState, AsmHistoricalCoedge, AsmHistoricalRelation, AsmHistoricalTopology,
    };
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(1);
            draft.previous_history_state_id = Some(0);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let relation = |owner_ref, member_refs| AsmHistoricalRelation {
        owner_ref,
        member_refs,
    };
    let mut before = AsmHistoricalTopology {
        bodies: vec![7],
        regions: vec![8],
        shells: vec![9],
        faces: vec![10],
        loops: vec![11],
        coedges: vec![12, 13],
        edges: vec![14],
        body_regions: vec![relation(7, vec![8])],
        region_shells: vec![relation(8, vec![9])],
        shell_faces: vec![relation(9, vec![10])],
        face_loops: vec![relation(10, vec![11])],
        loop_coedges: vec![relation(11, vec![12, 13])],
        coedge_topology: vec![
            AsmHistoricalCoedge {
                coedge: 12,
                owner_loop: 11,
                edge: 14,
                next: 13,
                previous: 13,
                radial_next: 13,
            },
            AsmHistoricalCoedge {
                coedge: 13,
                owner_loop: 11,
                edge: 14,
                next: 12,
                previous: 12,
                radial_next: 12,
            },
        ],
        ..Default::default()
    };
    if incomplete {
        before.loop_coedges.clear();
    }
    let after = if delete {
        AsmHistoricalTopology::default()
    } else {
        before.clone()
    };
    let state = |state_id, next_ref, topology| {
        (
            AsmDeltaState {
                id: format!("f3d:asm-delta-state#{state_id}"),
                parent: "f3d:asm-history#1".into(),
                byte_offset: 0,
                state_id,
                version_flag: 1,
                state_flag: 0,
                previous_ref: None,
                next_ref,
                node_index: state_id,
                partner_ref: None,
                owner_ref: 0,
                bulletin_boards: Vec::new(),
                records: Vec::new(),
                transition: None,
            },
            Some(topology),
            Vec::new(),
        )
    };
    crate::test_support::history::history(
        "f3d:asm-history#1".into(),
        0,
        None,
        false,
        vec![state(1, Some(0), after), state(0, None, before)],
    )
}

#[test]
fn combine_names_its_body_records_and_the_tools_it_keeps() {
    use crate::records::feature::combine::{
        DesignCombineBodySelection, DesignCombineDestination, DesignCombineForm,
        DesignCombineOperation, DesignCombineTools,
    };
    let mut scope = scope(DesignFeatureKind::Combine);
    let DesignScopePayloadMut::Combine(slot) = scope.payload_mut() else {
        panic!("combine scope")
    };
    slot.operation = Some(DesignCombineOperation {
        form: DesignCombineForm::Standard,
        operation: BooleanKind::Cut,
        operation_offset: 0,
        keep_tools: true,
        keep_tools_offset: 0,
        target_record_index: 20,
        target_body_node: None,
        tools: DesignCombineTools {
            first: DesignCombineBodySelection {
                record_index: 21,
                external_identity: None,
                legacy_external_identity: None,
                body_node: None,
            },
            additional: Vec::new(),
        },
        destination: DesignCombineDestination::default(),
        created_body_nodes: Vec::new(),
        consumed_body_nodes: Vec::new(),
    });
    let mut join_scope = scope.clone();
    let DesignScopePayloadMut::Combine(join) = join_scope.payload_mut() else {
        panic!("combine scope")
    };
    join.operation.as_mut().unwrap().operation = BooleanKind::Join;
    let join = Document::new([join_scope]).stated();
    assert!(join.noted(F3dLossCode::FeatureCombineKeptToolsJoinAssumed));
    let FeatureOperation::Combine(combine) = join.operation else {
        panic!("expected a combine")
    };
    assert_eq!(combine.op, Some(BooleanOp::Join));
    assert_eq!(combine.tools_after, Some(ToolDisposition::Kept));

    for (deleted, expected, loss) in [
        (
            false,
            BooleanOp::Cut,
            Some(F3dLossCode::FeatureCombineKeptToolsCutAssumed),
        ),
        (true, BooleanOp::Join, None),
    ] {
        let mut resolved_scope = scope.clone();
        let DesignScopePayloadMut::Combine(combine) = resolved_scope.payload_mut() else {
            panic!("combine scope")
        };
        combine.operation.as_mut().unwrap().operation = BooleanKind::Join;
        let history = combine_transition(&mut resolved_scope, deleted, false);
        let mut document = Document::new([resolved_scope]);
        document.records.histories.push(history);
        let stated = document.stated();
        assert_eq!(
            stated.noted(F3dLossCode::FeatureCombineKeptToolsCutAssumed),
            loss.is_some()
        );
        assert!(!stated.noted(F3dLossCode::FeatureCombineKeptToolsJoinAssumed));
        let FeatureOperation::Combine(combine) = stated.operation else {
            panic!("expected a combine")
        };
        assert_eq!(combine.op, Some(expected));
    }

    let mut unread_scope = scope.clone();
    let DesignScopePayloadMut::Combine(combine) = unread_scope.payload_mut() else {
        panic!("combine scope")
    };
    combine.operation.as_mut().unwrap().operation = BooleanKind::Join;
    let history = combine_transition(&mut unread_scope, true, true);
    let mut document = Document::new([unread_scope]);
    document.records.histories.push(history);
    let unread = document.stated();
    assert!(unread.noted(F3dLossCode::FeatureCombineKeptToolsJoinAssumed));
    assert!(!unread.noted(F3dLossCode::FeatureCombineKeptToolsCutAssumed));
    let FeatureOperation::Combine(combine) = unread.operation else {
        panic!("expected a combine")
    };
    assert_eq!(combine.op, Some(BooleanOp::Join));

    let stated = Document::new([scope]).stated();
    assert!(stated.complete());
    assert!(stated.noted(F3dLossCode::FeatureDesignOperandNative));
    assert!(!stated.noted(F3dLossCode::FeatureCombineKeptToolsJoinAssumed));
    let FeatureOperation::Combine(combine) = stated.operation else {
        panic!("expected a combine")
    };
    assert_eq!(names(combine.target.as_ref().unwrap()), [20]);
    assert_eq!(names(&combine.tools), [21]);
    assert_eq!(combine.op, Some(BooleanOp::Cut));
    assert_eq!(combine.tools_after, Some(ToolDisposition::Kept));
}

#[test]
fn only_the_operand_list_form_keeps_a_stored_join_with_kept_tools() {
    use crate::records::feature::combine::{
        DesignCombineBodySelection, DesignCombineDestination, DesignCombineForm,
        DesignCombineOperation, DesignCombineTools,
    };
    let resolved = |form, deleted: bool, operation, keep_tools| {
        let mut scope = scope(DesignFeatureKind::Combine);
        let DesignScopePayloadMut::Combine(slot) = scope.payload_mut() else {
            panic!("combine scope")
        };
        slot.operation = Some(DesignCombineOperation {
            form,
            operation,
            operation_offset: 0,
            keep_tools,
            keep_tools_offset: 0,
            target_record_index: 11,
            target_body_node: None,
            tools: DesignCombineTools {
                first: DesignCombineBodySelection {
                    record_index: 12,
                    external_identity: None,
                    legacy_external_identity: None,
                    body_node: None,
                },
                additional: Vec::new(),
            },
            destination: DesignCombineDestination::default(),
            created_body_nodes: Vec::new(),
            consumed_body_nodes: Vec::new(),
        });
        let history = combine_transition(&mut scope, deleted, false);
        let mut document = Document::new([scope]);
        document.records.histories.push(history);
        let FeatureOperation::Combine(combine) = document.stated().operation else {
            panic!("expected a combine")
        };
        combine.op
    };
    for (form, expected) in [
        (DesignCombineForm::Standard, BooleanOp::Cut),
        (DesignCombineForm::Compact, BooleanOp::Cut),
        (DesignCombineForm::ExtendedReference, BooleanOp::Cut),
        (DesignCombineForm::OperandLists, BooleanOp::Join),
    ] {
        assert_eq!(
            resolved(form, false, BooleanKind::Join, true),
            Some(expected),
            "{form:?}"
        );
        assert_eq!(
            resolved(form, true, BooleanKind::Join, true),
            Some(BooleanOp::Join),
            "{form:?}"
        );
        assert_eq!(
            resolved(form, false, BooleanKind::Cut, true),
            Some(BooleanOp::Cut),
            "{form:?}"
        );
        assert_eq!(
            resolved(form, false, BooleanKind::Join, false),
            Some(BooleanOp::Join),
            "{form:?}"
        );
    }
}

fn split_scope(extend: bool) -> DesignParameterScope {
    let mut scope = scope(DesignFeatureKind::Split);
    let DesignScopePayloadMut::Split(split) = scope.payload_mut() else {
        panic!("split scope")
    };
    split.extend_tool = Some(Located {
        value: extend,
        offset: 0,
    });
    scope
}

#[test]
fn body_split_names_its_plane_or_its_tool_records() {
    let groups = || {
        [
            group(0, 100, &[101], DesignOperandRole::ROLE_0X21),
            group(2, 102, &[103, 104], DesignOperandRole::BODIES_A),
        ]
    };
    let split = |document: Document| {
        let stated = document.groups(groups()).stated();
        assert!(stated.complete());
        let FeatureOperation::Split(split) = stated.operation else {
            panic!("expected a split")
        };
        split
    };
    let by_plane = split(
        Document::new([split_scope(true), work_plane(601)]).entities([entity(101, 600, None)]),
    );
    let SplitMode::ByTools {
        targets,
        tools: SplitTool::Plane(tool),
        kept,
        ..
    } = &by_plane.mode
    else {
        panic!("expected a split by a plane")
    };
    assert_eq!(names(targets.as_ref().unwrap()), [103, 104]);
    assert_eq!(
        *kept,
        Some(Kept::All {
            form: Some(PieceForm::Bodies)
        })
    );
    assert_eq!(
        picks(reference(&tool.inputs[0]))[0].target,
        datum(&work_plane(601))
    );
    assert!(by_plane
        .source_settings
        .contains_key(&cadmpeg_ir::codec_name!("f3d:extend_splitting_tool")));

    let native = Document::new([split_scope(true)]).groups(groups()).stated();
    assert!(native.noted(F3dLossCode::FeatureDesignOperandNative));

    let by_geometry = split(Document::new([split_scope(true)]));
    let SplitMode::ByTools {
        tools: SplitTool::Geometry { tools, extend },
        ..
    } = &by_geometry.mode
    else {
        panic!("expected a split by geometry")
    };
    assert_eq!(names(tools), [101]);
    assert_eq!(*extend, Some(ToolExtension::Extended { method: None }));

    let unnamed = Document::new([split_scope(true)]).groups(groups()).stated();
    assert!(unnamed.noted(F3dLossCode::FeatureSplitToolFaceUnresolved));
    let planed = Document::new([split_scope(true), work_plane(601)])
        .entities([entity(101, 600, None)])
        .groups(groups())
        .stated();
    assert!(!planed.noted(F3dLossCode::FeatureSplitToolFaceUnresolved));
}

#[test]
fn a_split_tool_that_selects_a_sketch_curve_or_nothing_named_or_cached_is_unresolved() {
    use cadmpeg_ir::design::selection::{NativeOwner, PickTarget};
    let sketch = cadmpeg_ir::design::ids::SketchId::mint("synthetic:test:sketch#one").unwrap();
    let curve =
        cadmpeg_ir::design::ids::SketchEntityId::mint("synthetic:test:sketch-entity#line").unwrap();
    let pick = |target| super::super::read::named(target, 101);
    for target in [
        PickTarget::SketchEntity(curve),
        PickTarget::Native {
            within: Some(NativeOwner::Sketch(sketch)),
        },
    ] {
        let reason = super::unresolved_split_tool(&[pick(target)]).unwrap();
        assert!(reason.contains("select a Sketch curve"), "{reason}");
        assert!(reason.contains("DR-1075"), "{reason}");
    }
    let reason =
        super::unresolved_split_tool(&[pick(PickTarget::Native { within: None })]).unwrap();
    assert!(
        reason.contains("name no face, Work Plane or Sketch curve"),
        "{reason}"
    );
    let face = cadmpeg_ir::ids::FaceId::mint("synthetic:test:face#tool").unwrap();
    let resolved_face = cadmpeg_ir::design::selection::Picked {
        resolved: Some(vec![cadmpeg_ir::design::refs::EntityRef::Face(face)]),
        ..pick(PickTarget::Native { within: None })
    };
    assert_eq!(super::unresolved_split_tool(&[resolved_face]), None);
    assert_eq!(
        super::unresolved_split_tool(&[pick(PickTarget::Principal {
            entity: cadmpeg_ir::design::selection::PrincipalEntity::XyPlane,
            container: None,
        })]),
        None
    );
}

#[test]
fn body_split_by_an_origin_plane_alone_is_a_split_by_that_plane() {
    use crate::test_support::origin_types::{component_row, origin_design_types};
    use cadmpeg_ir::design::selection::PrincipalEntity;
    let mut document = Document::new([split_scope(false)])
        .groups([
            group(0, 100, &[101], DesignOperandRole::ROLE_0X21),
            group(2, 102, &[103], DesignOperandRole::BODIES_A),
        ])
        .entities([entity(101, 44, None)]);
    document.records.design_types = origin_design_types("f3d:Design/MetaStream.dat", 40);
    document
        .records
        .design_types
        .push(component_row("f3d:Design/MetaStream.dat", [1]));
    let stated = document.stated();
    let FeatureOperation::Split(split) = stated.operation else {
        panic!("expected a split")
    };
    let SplitMode::ByTools {
        tools: SplitTool::Plane(tool),
        ..
    } = &split.mode
    else {
        panic!("expected a split by a plane")
    };
    assert_eq!(
        picks(reference(&tool.inputs[0]))[0].target,
        PickTarget::Principal {
            entity: PrincipalEntity::XzPlane,
            container: None,
        }
    );
}

#[test]
fn face_split_of_unread_method_keeps_its_operands_under_the_mark() {
    let stated = Document::new([scope(DesignFeatureKind::SplitFace)])
        .groups([
            group(0, 100, &[101], DesignOperandRole::ROLE_0X21),
            group(2, 102, &[103], DesignOperandRole::ROLE_0X10),
        ])
        .stated();
    assert!(stated.noted(F3dLossCode::FeatureSplitFaceGroupsUnresolved));
    assert!(stated.marked && stated.lost("the split method"));
    let FeatureOperation::Split(split) = stated.operation else {
        panic!("expected a split")
    };
    let SplitMode::ByTools {
        targets,
        tools: SplitTool::Geometry { tools, extend },
        method,
        ..
    } = split.mode
    else {
        panic!("expected a split by geometry")
    };
    assert_eq!(names(&targets.unwrap()), [103]);
    assert_eq!(names(&tools), [101]);
    assert!(extend.is_none() && method.is_none());
}

#[test]
fn face_deletion_states_its_faces_and_whether_the_body_heals() {
    for (kind, heal) in [
        (DesignFeatureKind::DeleteFace, Heal::Extend),
        (DesignFeatureKind::SurfaceDeleteFace, Heal::Open),
    ] {
        let document = Document::new([scope(kind)]);
        let unread = document.stated();
        assert!(!unread.marked && unread.lost("the faces to delete"));
        let FeatureOperation::DeleteFaces(delete) = unread.operation else {
            panic!("expected a face deletion")
        };
        assert!(matches!(delete.faces.picks, Picks::Unread));

        let stated = document
            .groups([group(0, 100, &[101, 102], DesignOperandRole::ROLE_0X10)])
            .stated();
        assert!(stated.complete());
        assert!(stated.noted(F3dLossCode::DeleteFaceFrameControlsAssumed));
        let FeatureOperation::DeleteFaces(delete) = stated.operation else {
            panic!("expected a face deletion")
        };
        assert_eq!(names(&delete.faces), [101, 102]);
        assert_eq!(delete.heal, Some(heal));
    }
}

#[test]
fn shell_states_its_bodies_its_open_faces_and_the_side_of_its_wall() {
    let mut scope = scope(DesignFeatureKind::Shell);
    let DesignScopePayloadMut::Shell(slot) = scope.payload_mut() else {
        panic!("shell scope")
    };
    *slot = Some(crate::records::feature::direct_face::DesignShellOperation {
        thickness: cadmpeg_ir::scalar::PositiveReal::new(0.2).unwrap(),
        thickness_record_index: 300,
        thickness_offset: 0,
        outward: true,
        outward_offset: 0,
        wall_slots: None,
        prefix_flag: None,
        auxiliary_references: Vec::new(),
    });
    let document =
        Document::new([scope]).groups([group(0, 100, &[101], DesignOperandRole::BODIES_A)]);
    let shell = |document: &Document| {
        let stated = document.stated();
        assert!(stated.complete());
        let FeatureOperation::Shell(shell) = stated.operation else {
            panic!("expected a shell")
        };
        shell
    };
    let chained = |document: &mut Document| {
        let DesignScopePayloadMut::Shell(Some(stored)) =
            document.records.design_parameter_scopes[0].payload_mut()
        else {
            panic!("shell scope")
        };
        stored.wall_slots = Some(crate::records::feature::direct_face::DesignShellWallSlots {
            tangent_chain: true,
            rounded_corners: false,
            outside: None,
        });
    };
    assert!(document
        .stated()
        .noted(F3dLossCode::FeatureShellTableMembersAssumed));
    let closed = shell(&document);
    assert_eq!(names(closed.bodies.as_ref().unwrap()), [101]);
    assert!(picks(&closed.removed).is_empty());
    assert_eq!(
        closed.thickness,
        Some(Thickness::OneSide {
            value: PositiveLength::new(2.0).map(Dimension::Literal),
            side: Some(WallSide::Outside),
        })
    );
    let mut document = document.groups([group(1, 102, &[103, 104], DesignOperandRole::ROLE_0X10)]);
    assert_eq!(names(&shell(&document).removed), [103, 104]);
    assert!(document
        .stated()
        .noted(F3dLossCode::FeatureShellGroupRolesAssumed));
    // The source does not store which of the faces of a chain are its seeds.
    chained(&mut document);
    let Picks::Rule {
        terms,
        resolved: Some(resolved),
        ..
    } = shell(&document).removed.picks
    else {
        panic!("expected the stored set")
    };
    assert!(terms.is_empty());
    assert_eq!(resolved.as_slice().len(), 2);
}

/// A shell that stores an inside wall of 0.25 cm and an outside wall of
/// 0.5 cm states both offsets, in millimetres, and sharp corners.
#[test]
fn unequal_decoded_wall_slots_project_without_a_symmetric_thickness() {
    let mut scope = scope(DesignFeatureKind::Shell);
    let DesignScopePayloadMut::Shell(slot) = scope.payload_mut() else {
        panic!("shell scope")
    };
    *slot = Some(crate::records::feature::direct_face::DesignShellOperation {
        thickness: cadmpeg_ir::scalar::PositiveReal::new(0.25).unwrap(),
        thickness_record_index: 93,
        thickness_offset: 0,
        outward: false,
        outward_offset: 0,
        wall_slots: Some(crate::records::feature::direct_face::DesignShellWallSlots {
            tangent_chain: false,
            rounded_corners: false,
            outside: Some(
                crate::records::feature::direct_face::DesignShellOutsideWall {
                    thickness: cadmpeg_ir::scalar::PositiveReal::new(0.5).unwrap(),
                    thickness_record_index: 94,
                    thickness_offset: 0,
                },
            ),
        }),
        prefix_flag: None,
        auxiliary_references: Vec::new(),
    });
    let stated = Document::new([scope])
        .groups([group(0, 100, &[101], DesignOperandRole::ROLE_0X10)])
        .stated();
    assert!(stated.complete());
    let FeatureOperation::Shell(shell) = stated.operation else {
        panic!("expected a shell")
    };
    let Picks::Rule { terms, .. } = &shell.removed.picks else {
        panic!("expected the stored faces")
    };
    let [term] = terms.as_slice() else {
        panic!("expected one term")
    };
    assert_eq!(term.seeds.as_slice().len(), 1);
    assert_eq!(
        term.propagation,
        Some(cadmpeg_ir::design::selection::Propagation::Off)
    );
    assert_eq!(
        shell.thickness,
        Some(Thickness::Offsets {
            outside: Length::new(5.0).map(Dimension::Literal),
            inside: Length::new(2.5).map(Dimension::Literal),
        })
    );
    assert_eq!(shell.join, Some(OffsetJoin::Sharp));
}

fn circular(symmetric: bool) -> DesignParameterScope {
    use crate::records::feature::patterns::{
        DesignCircularPatternAxis, DesignCircularPatternConstruction,
    };
    let mut scope = scope(DesignFeatureKind::CPattern);
    let DesignScopePayloadMut::CPattern(slot) = scope.payload_mut() else {
        panic!("circular pattern scope")
    };
    *slot = Some(DesignCircularPatternConstruction {
        axis_separator_flag_offset: None,
        symmetric: Some(Located {
            value: symmetric,
            offset: 0,
        }),
        suppressed: Some(Located {
            value: vec![2],
            offset: 0,
        }),
        count: std::num::NonZeroU32::new(3).unwrap(),
        count_record_index: 11,
        count_offset: 0,
        angle: cadmpeg_ir::scalar::PositiveAngle::new(1.5).unwrap(),
        angle_record_index: 12,
        angle_offset: 0,
        axis: DesignCircularPatternAxis::Inline {
            origin: crate::test_support::reals([1.0, 0.0, 0.0]),
            origin_offset: 0,
            direction: UnitVector3::Z_AXIS,
            direction_offset: 0,
        },
        axis_record_index: 13,
        selection_record_index: 14,
    });
    scope
}

#[test]
fn circular_pattern_states_its_axis_count_span_and_skipped_instances() {
    let seeds = || [group(0, 100, &[101, 102], DesignOperandRole::BODIES_B)];
    let stated = Document::new([circular(false)]).groups(seeds()).stated();
    assert!(stated.noted(F3dLossCode::FeatureCircularPatternControlsAssumed));
    assert!(stated.complete());
    let FeatureOperation::Pattern(pattern) = stated.operation else {
        panic!("expected a pattern")
    };
    let PatternLayout::Circular(layout) = &pattern.layout else {
        panic!("expected a circular layout")
    };
    assert_eq!(
        layout.axis.resolved.as_ref().unwrap().origin,
        FinitePoint3::new(Point3::new(10.0, 0.0, 0.0)).unwrap()
    );
    assert_eq!(
        layout.angular.spacing,
        Spacing::Span {
            count: Some(Dimension::Literal(3)),
            span: cadmpeg_ir::scalar::Angle::new(1.5).map(Dimension::Literal),
        }
    );
    assert_eq!(layout.angular.sides, Some(RunSides::One));
    let PatternInstances::Implicit(changes) = &pattern.instances else {
        panic!("expected implicit instances")
    };
    assert_eq!(changes[0].index.0, [1]);
    assert_eq!(changes[0].change, InstanceChange::Skipped);
    let PatternSeeds::Bodies { bodies, .. } = &pattern.seeds else {
        panic!("expected body seeds")
    };
    assert_eq!(names(bodies), [101, 102]);

    let symmetric = Document::new([circular(true)]).groups(seeds()).stated();
    assert!(symmetric.marked && symmetric.lost("a suppressed instance"));
    assert!(symmetric.lost("the count and angle on each side of the angular run"));
    let FeatureOperation::Pattern(pattern) = symmetric.operation else {
        panic!("expected a pattern")
    };
    let PatternLayout::Circular(layout) = &pattern.layout else {
        panic!("expected a circular layout")
    };
    assert_eq!(
        layout.angular.sides,
        Some(RunSides::Symmetric {
            count: None,
            extent: None
        })
    );
}

#[test]
fn a_seed_record_of_a_listed_scope_seeds_that_feature() {
    let mut seed = scope_at(DesignFeatureKind::Extrude, 40);
    seed.try_edit(|draft| draft.history_state_id = Some(3))
        .unwrap();
    let id = crate::ids::neutral_feature_id(&seed);
    let groups = || [group(0, 100, &[101], DesignOperandRole::BODIES_A)];
    let seeds = |scopes: Vec<DesignParameterScope>| {
        let stated = Document::new(scopes)
            .groups(groups())
            .entities([entity(101, 40, None)])
            .stated();
        assert!(stated.complete());
        let FeatureOperation::Pattern(pattern) = stated.operation else {
            panic!("expected a pattern")
        };
        pattern.seeds
    };
    let PatternSeeds::Features { features, .. } = seeds(vec![circular(false), seed]) else {
        panic!("expected feature seeds")
    };
    assert_eq!(picks(&features)[0].target, PickTarget::FeatureResult(id));
    let PatternSeeds::Faces(faces) = seeds(vec![circular(false)]) else {
        panic!("expected face seeds")
    };
    assert_eq!(names(&faces), [101]);
}

#[test]
fn mirror_states_its_plane_and_its_stitch_tolerance() {
    use crate::records::feature::mirror::{DesignMirrorConstruction, DesignMirrorToleranceSource};
    let origin = FinitePoint3::new(Point3::new(1.0, 2.0, 3.0)).unwrap();
    let plane = work_plane(73);
    for (by_datum, by_assumption) in [(false, false), (true, false), (false, true)] {
        let mut scope = scope(DesignFeatureKind::Mirror);
        let DesignScopePayloadMut::Mirror(slot) = scope.payload_mut() else {
            panic!("mirror scope")
        };
        *slot = Some(DesignMirrorConstruction {
            count_record_index: 11,
            count_offset: 0,
            stitch_tolerance: cadmpeg_ir::scalar::PositiveReal::new(0.001).unwrap(),
            stitch_tolerance_offset: 0,
            tolerance_source: DesignMirrorToleranceSource::Owner { record_index: 12 },
            seed_group_record_index: 20,
            plane_group_record_index: 30,
            seed_feature_scope_record_index: None,
            plane_scope_record_index: by_datum.then_some(Located {
                value: plane.record_index,
                offset: 0,
            }),
            plane_selection_record_index: Some(31),
            plane: (!by_assumption)
                .then(|| {
                    crate::records::feature::patterns::DesignPlane::from_parts(
                        origin,
                        cadmpeg_ir::units::FiniteVector3::new(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
                    )
                })
                .flatten(),
            construction_plane_scope: None,
            assumed_plane_scope: by_assumption.then_some(
                crate::records::feature::mirror::DesignMirrorAssumedPlaneScope {
                    scope_record_index: plane.record_index,
                    identity_offset: 0,
                    unusable_faces: Vec::new(),
                },
            ),
        });
        let stated = Document::new([scope, plane.clone()])
            .groups([group(0, 20, &[21], DesignOperandRole::BODIES_B)])
            .stated();
        assert!(stated.complete());
        assert_eq!(
            stated.noted(F3dLossCode::FeatureMirrorPlaneWorkPlaneAssumed),
            by_assumption
        );
        let FeatureOperation::Pattern(pattern) = stated.operation else {
            panic!("expected a pattern")
        };
        let PatternLayout::Mirror(mirror) = &pattern.layout else {
            panic!("expected a mirror layout")
        };
        assert_eq!(
            mirror.stitch_tolerance,
            Length::new(0.01).map(Dimension::Literal)
        );
        let selection = reference(&mirror.plane.inputs[0]);
        let pick = &picks(selection)[0];
        if by_datum || by_assumption {
            assert_eq!(pick.target, datum(&plane));
            assert_eq!(
                mirror.plane.resolved.as_ref().unwrap().origin,
                FinitePoint3::new(Point3::new(5.0, 0.0, 0.0)).unwrap()
            );
        } else {
            assert_eq!(names(selection), [31]);
            let witness = pick.witness.as_ref().unwrap();
            assert_eq!(witness.point, Some(origin));
            assert_eq!(witness.direction, Some(UnitVector3::Z_AXIS));
            assert!(mirror.plane.resolved.is_none());
        }
    }
}

fn path_pattern(reordered_owners: bool) -> Stated {
    path_document(reordered_owners).stated()
}

fn path_document(reordered_owners: bool) -> Document {
    use crate::records::feature::patterns::DesignPathPatternSettings;
    let located = |value| Some(Located { value, offset: 0 });
    let mut scope = scope(DesignFeatureKind::PathPattern);
    let DesignScopePayloadMut::PathPattern(slot) = scope.payload_mut() else {
        panic!("path pattern scope")
    };
    *slot = Some(DesignPathPatternSettings {
        reordered_owners,
        settings_record_index: Some(322),
        settings_byte_offset: Some(1_000),
        total_extent: located(true),
        start_parameter: Some(Located {
            value: crate::test_support::real(0.0),
            offset: 0,
        }),
        flipped: located(true),
        path_oriented: located(false),
        path_group_record_index: Some(333),
        ..DesignPathPatternSettings::default()
    });
    Document::new([scope])
        .groups([
            group(0, 333, &[334], DesignOperandRole::ROLE_0X5),
            group(1, 335, &[336], DesignOperandRole::BODIES_B),
        ])
        .parameter("countU", ValueKind::Integer, ParameterValue::Integer(4))
        .parameter(
            "PathPatternDelta",
            ValueKind::Quantity(Quantity::LENGTH),
            ParameterValue::Number(crate::test_support::real(15.0)),
        )
}

#[test]
fn a_path_pattern_names_the_stored_identity_of_an_assumed_feature_seed() {
    let mut document = path_document(false).entities([entity(336, 40, None)]);
    document.records.design_construction_operand_groups[1] =
        group(1, 335, &[336], DesignOperandRole::BODIES_A);
    let mut seed = scope_at(DesignFeatureKind::Extrude, 40);
    seed.try_edit(|draft| draft.history_state_id = Some(3))
        .unwrap();
    document.records.design_parameter_scopes.push(seed);
    let stated = document.stated();
    assert!(stated.noted(F3dLossCode::FeaturePathPatternFeatureSeedAssumed));
    let FeatureOperation::Pattern(pattern) = stated.operation else {
        panic!("expected a pattern")
    };
    let PatternSeeds::Features { features, .. } = &pattern.seeds else {
        panic!("expected feature seeds")
    };
    assert_eq!(names(features), [40]);
    assert_eq!(
        picks(features)[0].target,
        PickTarget::Native { within: None }
    );
}

#[test]
fn path_pattern_states_the_extent_against_the_path() {
    let stated = path_pattern(false);
    assert!(stated.complete());
    let FeatureOperation::Pattern(pattern) = stated.operation else {
        panic!("expected a pattern")
    };
    let PatternLayout::Path {
        path,
        run,
        orientation,
    } = &pattern.layout
    else {
        panic!("expected a path layout")
    };
    assert_eq!(names(path), [334]);
    assert!(matches!(
        run.spacing,
        Spacing::Span {
            count: Some(Dimension::Parameter(_)),
            span: Some(Dimension::Parameter(_)),
        }
    ));
    assert_eq!(run.sides, Some(RunSides::Against));
    assert_eq!(*orientation, Some(InstanceOrientation::Fixed));
}

#[test]
fn an_unread_path_frame_reports_its_start_and_controls() {
    let mut document = path_document(false);
    let DesignScopePayloadMut::PathPattern(slot) =
        document.records.design_parameter_scopes[0].payload_mut()
    else {
        panic!("path pattern")
    };
    *slot = None;
    document.parameters.clear();
    let stated = document.stated();
    for field in [
        "the start of the path",
        "the count",
        "the distance",
        "the side of the instances",
        "the orientation of the instances",
    ] {
        assert!(stated.lost(field), "missing {field}: {:?}", stated.losses);
    }
}

#[test]
fn reordered_path_settings_stay_native() {
    let stated = path_pattern(true);
    assert!(stated.noted(F3dLossCode::FeaturePathPatternReorderedSettingsAssumed));
    let FeatureOperation::Pattern(pattern) = stated.operation else {
        panic!("expected a pattern")
    };
    let PatternLayout::Path {
        run, orientation, ..
    } = &pattern.layout
    else {
        panic!("expected a path layout")
    };
    assert_eq!(
        run.spacing,
        Spacing::Native(cadmpeg_core::nonblank_literal!("f3d:path_spacing"))
    );
    assert!(run.sides.is_none() && orientation.is_none());
    assert_eq!(
        pattern
            .native_options
            .keys()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        [
            "f3d:path_count",
            "f3d:path_distance",
            "f3d:path_flipped",
            "f3d:path_oriented",
            "f3d:path_start",
            "f3d:path_total_extent",
        ]
    );
}

#[test]
fn sweep_names_its_section_and_path_and_marks_the_unread_orientation() {
    use crate::records::feature::extrude::DesignExtrudeOperation;
    use crate::records::feature::path_features::DesignSweepConstruction;
    use crate::records::feature::scope::DesignSweepScope;
    for guided in [false, true] {
        let mut scope = scope(DesignFeatureKind::Sweep);
        let DesignScopePayloadMut::Sweep(slot) = scope.payload_mut() else {
            panic!("sweep scope")
        };
        *slot = Some(DesignSweepScope {
            construction: Some(DesignSweepConstruction {
                operation: DesignExtrudeOperation::Join,
                operation_offset: 0,
                values: crate::test_support::reals([1.0, 0.0, 1.0, 0.0, 0.5, 0.0]).to_vec(),
                record_indexes: (30..36).collect(),
                value_offsets: Vec::new(),
                orientation: None,
            }),
            sweep_profile: None,
        });
        let guide = guided.then(|| group(2, 104, &[105], DesignOperandRole::FACES));
        let mut document = Document::new([scope]).groups(
            [
                group(0, 100, &[101], DesignOperandRole::PROFILE),
                group(1, 102, &[103], DesignOperandRole::ROLE_0X5),
            ]
            .into_iter()
            .chain(guide),
        );
        let sweep = |stated: Stated| {
            assert_eq!(stated.marked, !guided);
            assert!(stated.noted(F3dLossCode::FeatureSweepResultModeInferred));
            let FeatureOperation::Sweep(sweep) = stated.operation else {
                panic!("expected a sweep")
            };
            sweep
        };
        let stated = document.stated();
        assert!(stated.lost("the target bodies"));
        let joined = sweep(stated);
        let SweepSection::Profile(profile) = &joined.section else {
            panic!("expected a profile")
        };
        assert_eq!(names(profile), [101]);
        assert_eq!(names(&joined.path), [103]);
        assert!(joined.controls.twist.is_some() && joined.controls.scaling.is_none());
        assert_eq!(
            joined.extent.unwrap().along,
            cadmpeg_ir::scalar::Fraction::new(1.0).map(Dimension::Literal)
        );
        match &joined.controls.orientation {
            Some(SweepOrientation::Surface(faces)) => assert_eq!(names(faces), [105]),
            orientation => assert!(orientation.is_none() && !guided),
        }
        assert_eq!(joined.output.body, Some(BodyForm::Solid));
        assert!(matches!(joined.output.boolean, Some(Boolean::Apply { .. })));

        document.records.design_parameter_scopes[0]
            .input_states
            .push(state(1, Vec::new()));
        let first = sweep(document.stated());
        assert_eq!(first.output.boolean, Some(Boolean::NewBody));

        let sheet: cadmpeg_ir::topology::Body =
            cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                "id": "f3d:model:body#one", "kind": "sheet"
            }))
            .unwrap();
        document.records.design_parameter_scopes[0].output_bodies = vec![sheet.id.clone()];
        document.ir.geometry.bodies.push(sheet);
        assert_eq!(sweep(document.stated()).output.body, Some(BodyForm::Sheet));
    }
}

/// The face operand at `record` that resolves to the face `slot` of the state
/// before the feature.
pub(in crate::design_v11) fn face_operand(
    record: u32,
    slot: i64,
) -> crate::records::topology::face::DesignFaceOperand {
    crate::records::topology::face::DesignFaceOperand::try_new(
        crate::records::topology::face::DesignFaceOperandDraft {
            id: format!("{STREAM}:face-operand#{record}"),
            scope_record_index: SCOPE,
            scope_reference_ordinal: 0,
            group: None,
            record_index: record,
            byte_offset: 10,
            class_tag: "256".to_owned().try_into().unwrap(),
            paired_byte_offset: 30,
            paired_class_tag: "257".to_owned().try_into().unwrap(),
            recipe_record_index: record + 3,
            recipe_record_byte_offset: 40,
            recipe_id: format!("{STREAM}:construction-recipe#{}", record + 3),
            recipe_prefix_offset: 51,
            recipe_prefix_bytes: Vec::new(),
            recipe_references: Vec::new(),
            recipe_kind: crate::records::recipes::ConstructionRecipeKind::BoundedFace,
            recipe_program_offset: 60,
            recipe_program: vec![0, -1],
            recipe_nodes: Vec::new(),
            candidate_faces: Vec::new(),
            unreferenced_candidate_faces: Vec::new(),
            alternate_selector_candidate_faces: Vec::new(),
            preceding_candidate_faces: Vec::new(),
            changed_candidate_faces: Vec::new(),
            historical_support_contexts: Vec::new(),
            resolved_face_slots: vec![slot],
            resolved_active_face: None,
            next_record_index: record + 20,
            next_byte_offset: 70,
        },
    )
    .unwrap()
}

/// The face `slot` of a state, on the plane at height `z`.
fn face_at(slot: i64, z: f64) -> DesignInputEntity {
    use cadmpeg_ir::geometry::{analytic::PlaneSurface, InlineSurface};
    let plane = PlaneSurface::try_new(
        Point3::new(0.0, 0.0, z),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    DesignInputEntity {
        entity: DesignGroupEntity::Face,
        slot,
        witness: Witness {
            surface: Some(InlineSurface::Plane(plane)),
            ..Witness::default()
        },
        reversed: false,
    }
}

#[test]
fn face_split_picks_the_faces_that_its_tool_and_target_operands_resolve_to() {
    let mut split = scope(DesignFeatureKind::SplitFace);
    split
        .try_edit(|draft| {
            draft.previous_history_state_id = Some(4);
            draft.layout_fixture_tail();
        })
        .unwrap();
    split.input_states = vec![state(4, vec![face_at(7, 0.0), face_at(8, 5.0)])];
    let tool = group(0, 100, &[110], DesignOperandRole::ROLE_0X9);
    let mut document = Document::new([split.clone()]).groups([tool.clone()]);
    document
        .records
        .design_face_operands
        .push(face_operand(110, 7));
    let witness = |slot: usize| Some(split.input_states[0].entities[slot].witness.clone());

    let without_target = document.stated();
    assert!(without_target.lost("the target faces"));
    let FeatureOperation::Split(held) = without_target.operation else {
        panic!("expected a split")
    };
    let SplitMode::ByTools {
        targets,
        tools: SplitTool::Geometry { tools, .. },
        ..
    } = held.mode
    else {
        panic!("expected a split by geometry")
    };
    assert!(matches!(targets.unwrap().picks, Picks::Unread));
    assert_eq!(picks(&tools)[0].witness, witness(0));

    let mut document = Document::new([split.clone()])
        .groups([tool, group(2, 200, &[210], DesignOperandRole::ROLE_0X10)]);
    document
        .records
        .design_face_operands
        .extend([face_operand(110, 7), face_operand(210, 8)]);
    let FeatureOperation::Split(held) = document.stated().operation else {
        panic!("expected a split")
    };
    let SplitMode::ByTools {
        targets,
        tools: SplitTool::Geometry { tools, .. },
        ..
    } = held.mode
    else {
        panic!("expected a split by geometry")
    };
    assert_eq!(picks(&tools)[0].witness, witness(0));
    assert_eq!(picks(&targets.unwrap())[0].witness, witness(1));
}

#[test]
fn sweep_states_its_stored_section_orientation() {
    use crate::records::feature::extrude::DesignExtrudeOperation;
    use crate::records::feature::path_features::{DesignSweepConstruction, DesignSweepOrientation};
    use crate::records::feature::scope::DesignSweepScope;
    for (stored, expected) in [
        (Some(1), Some(SweepOrientation::Fixed)),
        (Some(2), Some(SweepOrientation::FollowPath)),
        (Some(3), None),
        (None, None),
    ] {
        let mut scope = scope(DesignFeatureKind::Sweep);
        let DesignScopePayloadMut::Sweep(slot) = scope.payload_mut() else {
            panic!("sweep scope")
        };
        *slot = Some(DesignSweepScope {
            construction: Some(DesignSweepConstruction {
                operation: DesignExtrudeOperation::Join,
                operation_offset: 0,
                values: crate::test_support::reals([1.0, 0.0, 1.0, 1.0, 0.0, 0.0]).to_vec(),
                record_indexes: (30..36).collect(),
                value_offsets: Vec::new(),
                orientation: stored.map(|value| DesignSweepOrientation { value, offset: 0 }),
            }),
            sweep_profile: None,
        });
        let stated = Document::new([scope])
            .groups([
                group(0, 100, &[101], DesignOperandRole::PROFILE),
                group(1, 102, &[103], DesignOperandRole::ROLE_0X5),
            ])
            .stated();
        assert_eq!(stated.marked, expected.is_none(), "{stored:?}");
        let FeatureOperation::Sweep(sweep) = stated.operation else {
            panic!("expected a sweep")
        };
        assert_eq!(sweep.controls.orientation, expected, "{stored:?}");
    }
}

/// The state `id` before a feature, with the entities that its operands select.
pub(in crate::design_v11) fn state(id: i64, entities: Vec<DesignInputEntity>) -> DesignInputState {
    DesignInputState {
        state_id: id,
        empty: entities.is_empty(),
        entities,
    }
}

/// The edge `slot` of a state, with the middle `interior`.
pub(in crate::design_v11) fn edge_at(slot: i64, interior: FinitePoint3) -> DesignInputEntity {
    DesignInputEntity {
        entity: DesignGroupEntity::Edge,
        slot,
        witness: Witness {
            point: Some(interior),
            ..Witness::default()
        },
        reversed: false,
    }
}

#[test]
fn pipe_of_unread_section_shape_keeps_its_size() {
    use crate::records::feature::path_features::DesignPipeConstruction;
    let mut scope = scope(DesignFeatureKind::Pipe);
    let DesignScopePayloadMut::Pipe(slot) = scope.payload_mut() else {
        panic!("pipe scope")
    };
    *slot = Some(DesignPipeConstruction {
        operation: crate::records::feature::extrude::DesignExtrudeOperation::NewBody,
        operation_offset: 0,
        is_hollow: false,
        is_hollow_offset: 0,
        opaque_post_operation: cadmpeg_ir::native::bytes::NativeBytes::from([0, 0]),
        opaque_post_operation_offset: 0,
        record_indexes: [30, 31, 32, 33],
        point_selection: None,
        section: None,
    });
    let stated = Document::new([scope])
        .groups([group(0, 100, &[101], DesignOperandRole::ROLE_0X5)])
        .stated();
    assert!(stated.marked && stated.lost("the section size"));
    let FeatureOperation::Sweep(sweep) = stated.operation else {
        panic!("expected a sweep")
    };
    assert!(matches!(
        &sweep.section,
        SweepSection::Generated { shape: SectionShape::Native(kind), .. }
            if kind.as_str() == "f3d:pipe-section"
    ));
    assert_eq!(names(&sweep.path), [101]);
}

/// A Pipe scope holds no sweep orientation, so a Pipe whose records are all
/// read holds no operand that its sweep does not state.
#[test]
fn pipe_whose_records_are_all_read_is_complete() {
    use crate::test_support::pipe::{Config, Fixture, SectionFrame};
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for hollow in [false, true] {
        let native = Fixture::new(Config {
            hollow,
            values: [0.25, 0.75, 0.6, 0.15],
            section: Some(SectionFrame::of(0)),
            ..Config::default()
        })
        .decode(&ctx)
        .unwrap();
        let mut document = Document::new([]);
        document.records = native.into();
        let stated = document.stated();
        assert!(stated.complete());
        let FeatureOperation::Sweep(sweep) = stated.operation else {
            panic!("expected a sweep")
        };
        assert_eq!(names(&sweep.path), [410]);
        assert_eq!(sweep.controls.orientation, None);
        let fraction = |value| Some(Dimension::Literal(Fraction::new(value).unwrap()));
        assert_eq!(
            sweep.extent,
            Some(PathExtent {
                along: fraction(0.25),
                against: fraction(0.75),
            })
        );
        let length = |value| Some(Dimension::Literal(PositiveLength::new(value).unwrap()));
        assert_eq!(
            sweep.section,
            SweepSection::Generated {
                shape: SectionShape::Circle {
                    diameter: length(6.0),
                    inner_diameter: None,
                },
                turn: None,
            }
        );
        let wall = match &sweep.output.body {
            Some(BodyForm::Thin(wall)) => Some(&wall.thickness),
            _ => None,
        };
        assert_eq!(
            wall,
            hollow
                .then(|| Thickness::OneSide {
                    value: length(1.5),
                    side: Some(WallSide::Inside),
                })
                .as_ref()
        );
    }
}

#[test]
fn work_plane_states_its_frame_and_names_its_reference() {
    let plane = |document: &Document| {
        let FeatureOperation::Datum(datum) = document.stated().operation else {
            panic!("expected a datum")
        };
        let DatumElement::Plane(plane) = datum.element else {
            panic!("expected a plane")
        };
        assert_eq!(plane.resolved.as_ref().unwrap().x_axis, UnitVector3::X_AXIS);
        assert!(plane.inputs[0].role.is_none());
        plane
    };
    let mut document = Document::new([work_plane(SCOPE)]);
    let unread = plane(&document);
    assert!(matches!(reference(&unread.inputs[0]).picks, Picks::Unread));

    document.records.design_parameter_scopes[0].with_work_plane_reference(31);
    let referenced = plane(&document);
    assert_eq!(names(reference(&referenced.inputs[0])), [31]);
}

#[test]
fn a_pick_carries_the_geometry_of_the_edge_that_its_record_resolves_to() {
    let mut scope = scope(DesignFeatureKind::DeleteFace);
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(vec![100, 101]);
            draft.layout_fixture_references();
            draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
            draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
            draft.previous_history_state_id = Some(4);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let interior = FinitePoint3::new(Point3::new(1.0, 2.0, 3.0)).unwrap();
    scope.input_states = vec![state(4, vec![edge_at(7, interior)])];
    let document = Document::new([scope])
        .groups([group(0, 100, &[101], DesignOperandRole::ROLE_0X10)])
        .entities([entity(101, 900, Some(7))]);
    let FeatureOperation::DeleteFaces(delete) = document.stated().operation else {
        panic!("expected a face deletion")
    };
    let witness = picks(&delete.faces)[0].witness.as_ref().unwrap();
    assert_eq!(witness.point, Some(interior));
}

#[test]
fn a_pattern_without_its_construction_keeps_its_seeds_under_the_mark() {
    for kind in [
        DesignFeatureKind::RPattern,
        DesignFeatureKind::CPattern,
        DesignFeatureKind::Mirror,
    ] {
        assert!(matches!(
            Document::new([scope(kind.clone())]).stated().operation,
            FeatureOperation::Unresolved { .. }
        ));
        let stated = Document::new([scope(kind)])
            .groups([
                group(0, 100, &[101, 102], DesignOperandRole::BODIES_B),
                group(1, 110, &[111], DesignOperandRole::ROLE_0X5),
            ])
            .stated();
        assert!(stated.marked);
        let FeatureOperation::Pattern(pattern) = stated.operation else {
            panic!("expected a pattern")
        };
        let PatternSeeds::Bodies { bodies, .. } = &pattern.seeds else {
            panic!("expected body seeds")
        };
        assert_eq!(names(bodies), [101, 102]);
        match &pattern.layout {
            PatternLayout::Native(_) => {}
            PatternLayout::Circular(layout) => assert_eq!(layout.axis.resolved, None),
            PatternLayout::Mirror(layout) => {
                assert_eq!(names(reference(&layout.plane.inputs[0])), [111]);
                assert_eq!(layout.stitch_tolerance, None);
            }
            _ => panic!("expected the layout of the scope's kind"),
        }
    }
}

#[test]
fn a_scope_with_no_reference_records_still_reports_an_unstated_operation() {
    let mut source = scope(DesignFeatureKind::MoveFace);
    source
        .try_edit(|draft| {
            let shift = 118;
            draft.reference_count_offset =
                u64::try_from(crate::layout::move_face_marker_zero_prologue::REFERENCE_COUNT)
                    .unwrap();
            draft.reference_members = ReferenceRun::located(Vec::new());
            draft.kind_offset = draft.reference_count_offset + 12;
            draft.feature_ordinal_offset += shift;
            draft.frame_length += shift;
            draft.paired_byte_offset += shift;
        })
        .unwrap();
    assert_eq!(source.reference_members().len(), 0);
    let document = Document::new([source]);
    let feature_id = document.id();
    let stated = document.stated();
    assert!(matches!(
        stated.operation,
        FeatureOperation::Unresolved { .. }
    ));
    let losses = stated
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::FeatureNativeValueOmitted.kind())
        .collect::<Vec<_>>();
    let [loss] = losses.as_slice() else {
        panic!("one omission: {losses:?}");
    };
    assert!(loss.message.contains(feature_id.as_str()));
}

#[test]
fn body_split_reads_a_two_member_sketch_curve_tool_group() {
    use crate::records::sketch_geometry::SketchCurveIdentity;
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchEntity};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::units::FinitePoint2;
    let mut document = Document::new([split_scope(true)]).groups([
        group(0, 100, &[101, 102], DesignOperandRole::ROLE_0X21),
        group(3, 103, &[104], DesignOperandRole::BODIES_A),
    ]);
    for (ordinal, record) in [101, 102].into_iter().enumerate() {
        let identity = 800 + ordinal as u64;
        let native_id = format!("{STREAM}:sketch-curve#{record}");
        let mut wire = json::to_value(&entity(record, 600, None)).unwrap();
        wire["primary_identity_offset"] = 29.into();
        wire["secondary_identity"] = identity.into();
        wire["secondary_identity_offset"] = 37.into();
        wire["next_byte_offset"] = 45.into();
        wire["group_member_ordinal"] = ordinal.into();
        document
            .records
            .design_entity_selection_operands
            .push(json::from_value(wire).unwrap());
        document
            .records
            .sketch_curve_identities
            .push(SketchCurveIdentity {
                id: native_id.clone(),
                record_index: record,
                owner_reference: Some(600),
                geometry_group: None,
                class_tag: "372".to_owned().try_into().unwrap(),
                byte_offset: 0,
                geometry_offset: 0,
                entity_genesis: None,
                primary_id: identity.try_into().unwrap(),
                secondary_id: 0,
                geometry: None,
                planar_z_noise: None,
                tail_marker: None,
                construction: None,
            });
        document.sketches.entities.push(SketchEntity {
            id: SketchEntityId::mint(format!("synthetic:test:sketch-entity#{record}")).unwrap(),
            sketch: SketchId::mint("synthetic:test:sketch#tool").unwrap(),
            definition: EntityDefinition::Free(PlanarCurve::Line {
                start: FinitePoint2::new(Point2::new(0.0, ordinal as f64)).unwrap(),
                end: FinitePoint2::new(Point2::new(3.0, ordinal as f64)).unwrap(),
            }),
            roles: Vec::new(),
            construction: None,
            centerline: None,
            native: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: cadmpeg_ir::native::native_record_id(&native_id),
        });
    }
    let stated = document.stated();
    assert!(stated.noted(F3dLossCode::FeatureSplitSketchNormalAssumed));
    assert!(!stated.noted(F3dLossCode::FeatureSplitToolFaceUnresolved));
    let FeatureOperation::Split(split) = stated.operation else {
        panic!("split")
    };
    let SplitMode::ByTools {
        tools: SplitTool::Geometry { tools, extend },
        method,
        kept,
        ..
    } = split.mode
    else {
        panic!("geometry tools")
    };
    assert_eq!(picks(&tools).len(), 2);
    assert!(picks(&tools)
        .iter()
        .all(|pick| matches!(pick.target, PickTarget::SketchEntity(_))));
    assert_eq!(
        method,
        Some(SplitMethod::Project(Box::new(
            ProjectionDirection::SketchNormal
        )))
    );
    assert_eq!(extend, Some(ToolExtension::Extended { method: None }));
    assert_eq!(
        kept,
        Some(Kept::All {
            form: Some(PieceForm::Bodies)
        })
    );
}

#[test]
fn extrude_without_prologue_reports_its_unstated_controls() {
    let stated = Document::new([scope(DesignFeatureKind::Extrude)]).stated();
    assert!(matches!(
        stated.operation,
        FeatureOperation::Unresolved { .. }
    ));
    assert!(stated.lost("the Extrude prologue controls"));
    assert!(!stated
        .losses
        .iter()
        .any(|loss| { loss.code == F3dLossCode::FeatureNativeValueOmitted.kind() }));
}
