// SPDX-License-Identifier: Apache-2.0
//! Parse Form cage references and bind committed neutral cages.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod construction;

use crate::container::ContainerScan;
use crate::design::registrations::{RESULT_OWNER_TYPE, TRACKED_RECORD_TYPE};
use crate::layout::compact_selection_envelope_prefix as selection_prefix;
use crate::layout::{
    form_class_325_cage_entry, form_class_325_cage_table, form_class_328_cage_group,
    form_class_328_metadata_group, form_class_328_scope, form_class_350_member_owner_tail,
    form_serializer_frame_132,
};
use crate::metastream::{next_indexed_record_offset, IndexedRecordOffsets};
use cadmpeg_core::decode::{bounded_len, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::{zeros_in, Utf16Controls};
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::ids::{self, native_stream};
use cadmpeg_f3d_native::records::feature::form_evidence as native;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::identity::located_references_at;
use cadmpeg_f3d_native::records::DATA_MODEL_BASE_TYPE_GUID;

use crate::loss::F3dLossCode;
use cadmpeg_ir::ids::{NativeId, SubdId};
use cadmpeg_ir::members::NonEmptyMembers;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::subd::SubdSurface;
use construction::{
    FormCageBinding, FormCageObservation, FormClosureEvidence, FormConstruction,
    FormExternalVersion, FormInputPath, FormInputs, FormKnownOrder, FormListRole, FormMember,
    FormMembership, FormNativeList, FormNativeMember, FormNativeReference,
    FormNativeReferenceTarget, FormObservationIndex, FormOrder, FormOrderEvidence,
    FormPositionEvidence, FormReferenceGroup, FormReferenceRole, FormResource,
    FormResourceAssociation, FormResourceAvailability, FormResourceStateEvidence,
};

fn record_id(
    scope: &DesignParameterScope,
    record: impl std::fmt::Display,
) -> Result<NativeId, CodecError> {
    let stream = native_stream(&scope.id).unwrap_or(ids::DEFAULT_STREAM);
    NativeId::mint(format!("{stream}:design-record#{record}")).map_err(CodecError::malformed)
}

fn input_path<T: Copy + std::fmt::Display>(
    scope: &DesignParameterScope,
    records: &[T],
) -> Result<FormInputPath, CodecError> {
    let references =
        std::iter::once(NativeId::mint(scope.id.clone()).map_err(CodecError::malformed))
            .chain(records.iter().map(|&record| record_id(scope, record)))
            .collect::<Result<Vec<_>, _>>()?;
    Ok(FormInputPath {
        references: NonEmptyMembers::try_from(references).map_err(CodecError::malformed)?,
    })
}

fn form_inputs(scope: &DesignParameterScope) -> Result<FormInputs, CodecError> {
    if NativeId::mint(scope.id.clone()).is_err() {
        return Ok(FormInputs::default());
    }
    Ok(FormInputs {
        references: scope
            .reference_members()
            .values()
            .map(|&record| record_id(scope, record))
            .collect::<Result<_, _>>()?,
        ..FormInputs::default()
    })
}

fn note(losses: &mut Vec<LossNote>, code: F3dLossCode, scope: &str, reason: &str) {
    let note = code.note(format!("Form {scope}: {reason}."));
    if !losses.contains(&note) {
        losses.push(note);
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct ReferenceLane {
    source: NativeId,
    role: FormReferenceRole,
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum PhysicalGroup {
    Body {
        stream: String,
        frame: usize,
        envelope: usize,
    },
    Serializer {
        stream: String,
        frame: usize,
    },
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct GroupKey {
    lane: ReferenceLane,
    label: FormReferenceGroup,
}

#[derive(Clone, Copy)]
struct BoundGroup {
    source: u32,
    role: FormReferenceRole,
    label: FormReferenceGroup,
}

#[derive(Clone, Copy)]
struct ReferenceSlot {
    source: u32,
    role: FormReferenceRole,
    ordinal: u32,
    group: Option<FormReferenceGroup>,
}

impl BoundGroup {
    fn slot(self, ordinal: u32) -> ReferenceSlot {
        ReferenceSlot {
            source: self.source,
            role: self.role,
            ordinal,
            group: Some(self.label),
        }
    }
}

impl ReferenceSlot {
    fn ungrouped(source: u32, role: FormReferenceRole, ordinal: u32) -> Self {
        Self {
            source,
            role,
            ordinal,
            group: None,
        }
    }
}

#[derive(Default)]
struct ReferenceGroups {
    origins: FastMap<ReferenceLane, FastMap<PhysicalGroup, FormReferenceGroup>>,
    active: FastSet<GroupKey>,
}

fn group_allocation_error<T>(ctx: &DecodeContext<'_>, count: usize) -> CodecError {
    let Some(bytes) = count.checked_mul(std::mem::size_of::<T>()) else {
        return cadmpeg_core::decode::ResourceLimit::allocation_failed(
            cadmpeg_core::decode::ResourceDimension::RetainedBytes,
            ctx.policy().limits.max_retained_bytes,
            u64::MAX,
            "F3D Form group allocation",
        )
        .into();
    };
    cadmpeg_core::decode::ResourceLimit::allocation_failed(
        cadmpeg_core::decode::ResourceDimension::RetainedBytes,
        ctx.policy().limits.max_retained_bytes,
        cadmpeg_core::decode::u64_from_index(bytes),
        "F3D Form group allocation",
    )
    .into()
}

fn group_string(ctx: &DecodeContext<'_>, value: &str) -> Result<String, CodecError> {
    let mut copy = String::new();
    copy.try_reserve_exact(value.len())
        .map_err(|_| group_allocation_error::<u8>(ctx, value.len()))?;
    copy.push_str(value);
    Ok(copy)
}

fn group_record_id(
    ctx: &DecodeContext<'_>,
    scope: &DesignParameterScope,
    record: u64,
) -> Result<NativeId, CodecError> {
    use std::fmt::Write;
    let stream = native_stream(&scope.id).unwrap_or(ids::DEFAULT_STREAM);
    let capacity = stream
        .len()
        .checked_add(":design-record#".len())
        .and_then(|len| len.checked_add(20_usize))
        .ok_or_else(|| group_allocation_error::<u8>(ctx, usize::MAX))?;
    let mut text = String::new();
    text.try_reserve_exact(capacity)
        .map_err(|_| group_allocation_error::<u8>(ctx, capacity))?;
    write!(&mut text, "{stream}:design-record#{record}").map_err(CodecError::malformed)?;
    NativeId::mint(text).map_err(CodecError::malformed)
}

#[derive(Default)]
struct GroupKeyWriter {
    bytes: Vec<u8>,
    refused: Option<usize>,
}

impl GroupKeyWriter {
    fn reserve(&mut self, count: usize) {
        if self.refused.is_none() && self.bytes.try_reserve(count).is_err() {
            self.refused = Some(count);
        }
    }

    fn finish(self, ctx: &DecodeContext<'_>) -> Result<Vec<u8>, CodecError> {
        match self.refused {
            Some(count) => Err(group_allocation_error::<u8>(ctx, count)),
            None => Ok(self.bytes),
        }
    }
}

impl std::io::Write for GroupKeyWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.reserve(bytes.len());
        if self.refused.is_none() {
            self.bytes.extend_from_slice(bytes);
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn group_json_key<T: serde::Serialize>(
    ctx: &DecodeContext<'_>,
    value: &T,
) -> Result<Vec<u8>, CodecError> {
    let mut writer = GroupKeyWriter::default();
    let result = serde_json::to_writer(&mut writer, value);
    let bytes = writer.finish(ctx)?;
    result.map_err(CodecError::malformed)?;
    Ok(bytes)
}

impl ReferenceGroups {
    fn bind(
        &mut self,
        ctx: &DecodeContext<'_>,
        scope: &DesignParameterScope,
        source: u32,
        role: FormReferenceRole,
        origin: PhysicalGroup,
    ) -> Result<BoundGroup, CodecError> {
        let lane = ReferenceLane {
            source: group_record_id(ctx, scope, u64::from(source))?,
            role,
        };
        let known = self
            .origins
            .get(&lane)
            .and_then(|groups| groups.get(&origin))
            .copied();
        let label = if let Some(label) = known {
            label
        } else {
            self.origins
                .try_reserve(1)
                .map_err(|_| group_allocation_error::<(ReferenceLane, FastMap<PhysicalGroup, FormReferenceGroup>)>(ctx, 1))?;
            let stored_lane = ReferenceLane {
                source: NativeId::mint(group_string(ctx, lane.source.as_str())?)
                    .map_err(CodecError::malformed)?,
                role,
            };
            let groups = self.origins.entry(stored_lane).or_default();
            groups.try_reserve(1).map_err(|_| {
                group_allocation_error::<(PhysicalGroup, FormReferenceGroup)>(ctx, 1)
            })?;
            let next = u64::try_from(groups.len()).map_err(CodecError::malformed)?;
            let label = FormReferenceGroup::from_label(next);
            groups.insert(origin, label);
            label
        };
        self.active
            .try_reserve(1)
            .map_err(|_| group_allocation_error::<GroupKey>(ctx, 1))?;
        self.active.insert(GroupKey { lane, label });
        Ok(BoundGroup {
            source,
            role,
            label,
        })
    }
}

fn sort_reference_evidence(
    ctx: &DecodeContext<'_>,
    inputs: &mut FormInputs,
) -> Result<(), CodecError> {
    let count = inputs.reference_evidence.len();
    let mut references = Vec::new();
    references
        .try_reserve_exact(count)
        .map_err(|_| group_allocation_error::<(Vec<u8>, usize, FormNativeReference)>(ctx, count))?;
    for (index, reference) in inputs.reference_evidence.drain(..).enumerate() {
        references.push((group_json_key(ctx, &reference)?, index, reference));
    }
    references.sort_unstable_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
    inputs
        .reference_evidence
        .extend(references.into_iter().map(|(_, _, reference)| reference));
    Ok(())
}

pub(crate) struct FormProjection<'scan> {
    scan: &'scan ContainerScan<'scan>,
    groups: ReferenceGroups,
}

impl<'scan> FormProjection<'scan> {
    pub(crate) fn new(scan: &'scan ContainerScan<'scan>) -> Self {
        Self {
            scan,
            groups: ReferenceGroups::default(),
        }
    }

    pub(crate) fn read(
        &mut self,
        ctx: &DecodeContext<'_>,
        scope: &DesignParameterScope,
        scopes: &[DesignParameterScope],
        cages: &[SubdSurface],
        losses: &mut Vec<LossNote>,
    ) -> Result<
        Option<(
            FormConstruction,
            cadmpeg_f3d_native::records::feature::form_evidence::DesignFormEvidence,
        )>,
        CodecError,
    > {
        if let Some(limit) = ctx.resource_refusal() {
            return Err(CodecError::ResourceLimit(limit));
        }
        let scan = self.scan;
        let entry = native_stream(&scope.id).and_then(|stream| {
            scan.design_stream_entry_for_scope(
                cadmpeg_core::container::ContainerRole::Bulkstream,
                stream,
            )
        });
        let (Some(entry), Some(bytes)) =
            (entry, entry.and_then(|entry| scan.entry_view(&entry.name)))
        else {
            note(
                losses,
                F3dLossCode::FeatureFormSourceUnavailable,
                crate::record_ids::neutral_feature_id(scope).as_str(),
                "source scope or Design payload is unavailable",
            );
            return Ok(None);
        };
        let records = scan.design_record_offsets(&entry.name)?;
        let mut facts = FormFacts {
            inputs: form_inputs(scope)?,
            observations: Vec::new(),
            index: ObservationIndex::default(),
        };
        let source = FormSource {
            bytes: bytes.window(),
            records: &records,
            scope,
            cages,
            stream: &entry.name,
        };
        self.groups.active.clear();
        let membership = collect_membership(
            ctx,
            scan,
            source,
            scopes,
            &mut facts,
            &mut self.groups,
            losses,
        )?;
        let compacted = facts.prepare_resources();
        let mut membership = remap_membership(membership, &compacted);
        if membership_has_duplicate_members(&membership) {
            membership = facts.reconcile(membership.clone(), membership);
        }
        let membership = facts.enforce_resource_membership(membership);
        sort_reference_evidence(ctx, &mut facts.inputs)?;
        let construction = FormConstruction::try_new(facts.inputs, facts.observations, membership)
            .map_err(CodecError::malformed)?;
        if membership_evidence_conflicts(construction.inputs()) {
            note(
                losses,
                F3dLossCode::FeatureFormMembershipConflict,
                &scope.id,
                "source membership counts or positions cannot be reconciled",
            );
        }
        if construction.observations().iter().any(|observation| {
            matches!(
                &observation.binding,
                FormCageBinding::Undecoded {
                    availability: FormResourceAvailability::Ambiguous,
                    ..
                }
            )
        }) {
            note(
                losses,
                F3dLossCode::FeatureFormCageBindingAmbiguous,
                &scope.id,
                "resource association remains ambiguous",
            );
        }
        if !construction.membership_is_complete() {
            note(
                losses,
                F3dLossCode::FeatureFormMembershipUnresolved,
                &scope.id,
                "cage membership or identity joins remain incomplete",
            );
        }

        let resource = |value: &FormResource| native::DesignFormResource {
            source: value.source.clone(),
            entry: value.entry.as_str().to_owned(),
        };
        let count = construction.inputs().reference_evidence.len();
        let mut references = Vec::new();
        references
            .try_reserve_exact(count)
            .map_err(|_| group_allocation_error::<native::DesignFormReference>(ctx, count))?;
        for reference in &construction.inputs().reference_evidence {
            let role = match reference.role {
                FormReferenceRole::Body => native::DesignFormReferenceRole::Body,
                FormReferenceRole::TrackingOwner => native::DesignFormReferenceRole::TrackingOwner,
                FormReferenceRole::TrackingMember => {
                    native::DesignFormReferenceRole::TrackingMember
                }
                FormReferenceRole::TrackingMemberFixedAssumed => {
                    native::DesignFormReferenceRole::TrackingMemberFixedAssumed
                }
                FormReferenceRole::SerializerSurface => {
                    native::DesignFormReferenceRole::SerializerSurface
                }
            };
            let target = match &reference.target {
                FormNativeReferenceTarget::Null {} => native::DesignFormTarget::Null,
                FormNativeReferenceTarget::Unreadable {} => native::DesignFormTarget::Unreadable,
                FormNativeReferenceTarget::Unvisited {} => native::DesignFormTarget::Unvisited,
                FormNativeReferenceTarget::Local { target } => {
                    native::DesignFormTarget::Local(target.clone())
                }
                FormNativeReferenceTarget::Segment {
                    target,
                    segment,
                    asset_guid,
                } => native::DesignFormTarget::Segment(native::DesignFormSegment {
                    target: *target,
                    segment: *segment,
                    asset_guid: asset_guid.clone(),
                }),
                FormNativeReferenceTarget::Document {
                    target,
                    segment,
                    asset_guid,
                    target_type_guid,
                    link_name,
                    version,
                } => native::DesignFormTarget::Document(native::DesignFormDocument {
                    target: *target,
                    segment: *segment,
                    asset_guid: asset_guid.clone(),
                    target_type_guid: target_type_guid.clone(),
                    link_name: link_name.clone(),
                    version: version.as_ref().map(|version| native::DesignFormVersion {
                        key: version.key.clone(),
                        urn: version.urn.clone(),
                    }),
                }),
            };
            let group = reference.group.map(FormReferenceGroup::label);
            references.push(native::DesignFormReference {
                source: reference.source.clone(),
                role,
                ordinal: reference.ordinal,
                group,
                inline_type_guid: reference.inline_type_guid.clone(),
                target,
                resource: reference.resource.as_ref().map(resource),
            });
        }
        let observations = construction
            .observations()
            .iter()
            .map(|observation| {
                let binding = match &observation.binding {
                    FormCageBinding::Decoded {
                        cage,
                        resource: entry,
                    } => native::DesignFormBinding::Decoded(native::DesignFormDecoded {
                        cage: cage.clone(),
                        resource: entry.as_ref().map(resource),
                    }),
                    FormCageBinding::Undecoded {
                        resource: entry,
                        availability,
                    } => native::DesignFormBinding::Undecoded(native::DesignFormUndecoded {
                        resource: resource(entry),
                        availability: match availability {
                            FormResourceAvailability::ActiveUndecoded => {
                                native::DesignFormAvailability::ActiveUndecoded
                            }
                            FormResourceAvailability::Inactive => {
                                native::DesignFormAvailability::Inactive
                            }
                            FormResourceAvailability::Unknown => {
                                native::DesignFormAvailability::Unknown
                            }
                            FormResourceAvailability::Ambiguous => {
                                native::DesignFormAvailability::Ambiguous
                            }
                        },
                    }),
                    FormCageBinding::Unresolved {} => native::DesignFormBinding::Unresolved,
                };
                native::DesignFormObservation {
                    paths: observation
                        .paths
                        .iter()
                        .map(|path| path.references.iter().cloned().collect())
                        .collect(),
                    binding,
                }
            })
            .collect();
        let associations = construction
            .inputs()
            .resource_associations
            .iter()
            .map(|association| native::DesignFormAssociation {
                cage: association.cage.clone(),
                resource: resource(&association.resource),
            })
            .collect();
        let known_order = |order| match order {
            FormKnownOrder::Source => native::DesignFormKnownOrder::Source,
            FormKnownOrder::Assumed => native::DesignFormKnownOrder::Assumed,
        };
        let membership = match construction.membership() {
            FormMembership::Complete {
                members,
                order,
                certainty,
            } => native::DesignFormMembership::Complete(native::DesignFormComplete {
                members: members.iter().map(|member| member.0).collect(),
                order: known_order(*order),
                certainty: known_order(*certainty),
            }),
            FormMembership::Partial {
                cardinality,
                order,
                members,
            } => native::DesignFormMembership::Partial(native::DesignFormPartial {
                cardinality: *cardinality,
                order: match order {
                    FormOrder::Source => native::DesignFormOrder::Source,
                    FormOrder::Assumed => native::DesignFormOrder::Assumed,
                    FormOrder::Unknown => native::DesignFormOrder::Unknown,
                },
                members: members
                    .iter()
                    .map(|member| native::DesignFormMember {
                        observation: member.observation.0,
                        ordinal: member.ordinal,
                    })
                    .collect(),
            }),
        };
        let inputs = construction.inputs();
        let lists = inputs
            .lists
            .iter()
            .map(|list| native::DesignFormList {
                source: list.source.references.iter().cloned().collect(),
                role: match list.role {
                    FormListRole::CageObjects => native::DesignFormListRole::CageObjects,
                    FormListRole::TrackingSelection => {
                        native::DesignFormListRole::TrackingSelection
                    }
                    FormListRole::TrackingSelectionFixedAssumed => {
                        native::DesignFormListRole::TrackingSelectionFixedAssumed
                    }
                    FormListRole::CageCatalog => native::DesignFormListRole::CageCatalog,
                    FormListRole::CageCatalogCompanions => {
                        native::DesignFormListRole::CageCatalogCompanions
                    }
                },
                declared_count: list.declared_count,
                members: list
                    .members
                    .iter()
                    .map(|member| native::DesignFormListMember {
                        ordinal: member.ordinal,
                        reference: member.reference.clone(),
                    })
                    .collect(),
            })
            .collect();
        let positions = inputs
            .position_evidence
            .iter()
            .map(|claim| native::DesignFormPosition {
                source: claim
                    .source
                    .as_ref()
                    .map(|path| path.references.iter().cloned().collect()),
                observation: claim.observation.0,
                ordinal: claim.ordinal,
            })
            .collect();
        let orders = inputs
            .order_evidence
            .iter()
            .map(|claim| native::DesignFormOrderClaim {
                order: known_order(claim.order),
                members: claim.members.iter().map(|member| member.0).collect(),
            })
            .collect();
        let closures = inputs
            .closure_evidence
            .iter()
            .map(|claim| native::DesignFormClosure {
                members: claim.members.iter().map(|member| member.0).collect(),
                order: known_order(claim.order),
                certainty: known_order(claim.certainty),
            })
            .collect();
        let resource_states = inputs
            .resource_state_evidence
            .iter()
            .map(|state| native::DesignFormResourceState {
                resource: resource(&state.resource),
                availability: match state.availability {
                    FormResourceAvailability::ActiveUndecoded => {
                        native::DesignFormAvailability::ActiveUndecoded
                    }
                    FormResourceAvailability::Inactive => native::DesignFormAvailability::Inactive,
                    FormResourceAvailability::Unknown => native::DesignFormAvailability::Unknown,
                    FormResourceAvailability::Ambiguous => {
                        native::DesignFormAvailability::Ambiguous
                    }
                },
            })
            .collect();
        let evidence = native::DesignFormEvidence {
            direct_references: inputs.references.clone(),
            lists,
            positions,
            orders,
            cardinalities: inputs.cardinality_evidence.clone(),
            closures,
            resources: inputs.resource_evidence.iter().map(resource).collect(),
            resource_states,
            references,
            observations,
            associations,
            membership,
        };
        let bytes = serde_json::to_vec(&evidence).map_err(CodecError::malformed)?;
        ctx.retain_bytes(
            cadmpeg_core::decode::u64_from_index(bytes.len()),
            "retain F3D Form source evidence",
        )?;
        Ok(Some((construction, evidence)))
    }
}

pub(crate) fn every_cage(construction: &FormConstruction) -> Option<Vec<SubdId>> {
    let FormMembership::Complete { members, .. } = construction.membership() else {
        return None;
    };
    let cages = construction.committed_cages().cloned().collect::<Vec<_>>();
    (cages.len() == members.len()).then_some(cages)
}

fn merge_resource_availability(
    left: FormResourceAvailability,
    right: FormResourceAvailability,
) -> FormResourceAvailability {
    match (left, right) {
        (a, b) if a == b => a,
        (FormResourceAvailability::Unknown, value) | (value, FormResourceAvailability::Unknown) => {
            value
        }
        _ => FormResourceAvailability::Ambiguous,
    }
}

fn membership_evidence_conflicts(inputs: &FormInputs) -> bool {
    if membership_count_conflicts(inputs) {
        return true;
    }
    let mut positions = cadmpeg_f3d_native::history_records::fast_map::FastMap::default();
    let mut positions_by_member = cadmpeg_f3d_native::history_records::fast_map::FastMap::default();
    for evidence in &inputs.position_evidence {
        if positions
            .insert(evidence.ordinal, evidence.observation)
            .is_some_and(|old| old != evidence.observation)
            || positions_by_member
                .insert(evidence.observation, evidence.ordinal)
                .is_some_and(|old| old != evidence.ordinal)
        {
            return true;
        }
    }
    let mut seen = cadmpeg_f3d_native::history_records::fast_map::FastSet::default();
    let members = inputs
        .order_evidence
        .iter()
        .flat_map(|evidence| evidence.members.iter().copied())
        .chain(
            inputs
                .closure_evidence
                .iter()
                .flat_map(|claim| claim.members.iter().copied()),
        )
        .chain(
            inputs
                .position_evidence
                .iter()
                .map(|evidence| evidence.observation),
        )
        .filter(|index| seen.insert(*index))
        .map(|observation| FormMember {
            observation,
            ordinal: positions_by_member.get(&observation).copied(),
        })
        .collect::<Vec<_>>();
    ordered_observations(
        &members,
        &inputs.order_evidence,
        &inputs.closure_evidence,
        false,
        true,
        false,
    )
    .is_none()
}

fn membership_count_conflicts(inputs: &FormInputs) -> bool {
    let mut counts = inputs
        .cardinality_evidence
        .iter()
        .map(|count| cadmpeg_core::decode::index_from_u32(*count))
        .chain(
            inputs
                .closure_evidence
                .iter()
                .map(|claim| claim.members.len()),
        );
    counts
        .next()
        .is_some_and(|first| counts.any(|count| count != first))
}

fn remap_membership(
    mut membership: FormMembership,
    mapping: &[FormObservationIndex],
) -> FormMembership {
    match &mut membership {
        FormMembership::Complete { members, .. } => {
            for member in members {
                *member = mapping[member.0];
            }
        }
        FormMembership::Partial { members, .. } => {
            for member in members {
                member.observation = mapping[member.observation.0];
            }
        }
    }
    membership
}

fn membership_has_duplicate_members(membership: &FormMembership) -> bool {
    let mut seen = cadmpeg_f3d_native::history_records::fast_map::FastSet::default();
    match membership {
        FormMembership::Complete { members, .. } => {
            members.iter().any(|index| !seen.insert(*index))
        }
        FormMembership::Partial { members, .. } => members
            .iter()
            .any(|member| !seen.insert(member.observation)),
    }
}

fn membership_parts(membership: FormMembership) -> (Option<u32>, FormOrder, Vec<FormMember>) {
    match membership {
        FormMembership::Complete { members, order, .. } => {
            let cardinality = u32::try_from(members.len()).ok();
            let order = match order {
                FormKnownOrder::Source => FormOrder::Source,
                FormKnownOrder::Assumed => FormOrder::Assumed,
            };
            let members = members
                .into_iter()
                .enumerate()
                .map(|(ordinal, observation)| FormMember {
                    observation,
                    ordinal: u32::try_from(ordinal).ok(),
                })
                .collect();
            (cardinality, order, members)
        }
        FormMembership::Partial {
            cardinality,
            order,
            members,
        } => (cardinality, order, members),
    }
}

fn merge_memberships(left: FormMembership, right: FormMembership) -> FormMembership {
    if left == right && !membership_has_duplicate_members(&left) {
        return left;
    }
    if let (
        FormMembership::Complete {
            members: left_members,
            order: left_order,
            certainty: left_certainty,
        },
        FormMembership::Complete {
            members: right_members,
            order: right_order,
            certainty: right_certainty,
        },
    ) = (&left, &right)
    {
        if left_members == right_members && !membership_has_duplicate_members(&left) {
            let stronger = |a, b| {
                if a == FormKnownOrder::Source || b == FormKnownOrder::Source {
                    FormKnownOrder::Source
                } else {
                    FormKnownOrder::Assumed
                }
            };
            return FormMembership::Complete {
                members: left_members.clone(),
                order: stronger(*left_order, *right_order),
                certainty: stronger(*left_certainty, *right_certainty),
            };
        }
    }
    let complete = match (&left, &right) {
        (FormMembership::Complete { .. }, _) if compatible_with_complete(&left, &right) => {
            Some(left.clone())
        }
        (_, FormMembership::Complete { .. }) if compatible_with_complete(&right, &left) => {
            Some(right.clone())
        }
        _ => None,
    };
    if let Some(mut complete) = complete {
        let other = if matches!(&left, FormMembership::Complete { .. }) {
            &right
        } else {
            &left
        };
        if let (
            FormMembership::Complete { members, order, .. },
            FormMembership::Partial {
                order: FormOrder::Source,
                members: claims,
                ..
            },
        ) = (&mut complete, other)
        {
            if claims
                .iter()
                .map(|claim| claim.observation)
                .eq(members.iter().copied())
            {
                *order = FormKnownOrder::Source;
            }
        }
        return complete;
    }
    let (left_count, left_order, first) = membership_parts(left);
    let (right_count, right_order, more) = membership_parts(right);
    let cardinality = match (left_count, right_count) {
        (Some(a), Some(b)) if a != b => None,
        (Some(a), _) | (_, Some(a)) => Some(a),
        _ => None,
    };
    let mut conflicting = FastSet::default();
    let mut members: Vec<FormMember> = Vec::new();
    let mut places = FastMap::default();
    for member in first.into_iter().chain(more) {
        if let Some(&place) = places.get(&member.observation) {
            let existing: &mut FormMember = &mut members[place];
            match (existing.ordinal, member.ordinal) {
                (None, Some(ordinal)) => existing.ordinal = Some(ordinal),
                (Some(a), Some(b)) if a != b => {
                    existing.ordinal = None;
                    conflicting.insert(existing.observation);
                }
                _ => {}
            }
        } else {
            places.insert(member.observation, members.len());
            members.push(member);
        }
    }
    let mut held = FastSet::default();
    let mut shared = FastSet::default();
    for ordinal in members.iter().filter_map(|member| member.ordinal) {
        if !held.insert(ordinal) {
            shared.insert(ordinal);
        }
    }
    conflicting.extend(
        members
            .iter()
            .filter(|member| {
                member
                    .ordinal
                    .is_some_and(|ordinal| shared.contains(&ordinal))
            })
            .map(|member| member.observation),
    );
    for member in &mut members {
        if conflicting.contains(&member.observation)
            || cardinality
                .is_some_and(|count| member.ordinal.is_some_and(|ordinal| ordinal >= count))
        {
            member.ordinal = None;
        }
    }
    let cardinality =
        cardinality.filter(|count| members.len() <= cadmpeg_core::decode::index_from_u32(*count));
    members.sort_by_key(|member| {
        (
            member.ordinal.is_none(),
            member.ordinal,
            member.observation.0,
        )
    });
    FormMembership::Partial {
        cardinality,
        order: if conflicting.is_empty()
            && (left_order == right_order
                || left_order == FormOrder::Unknown
                || right_order == FormOrder::Unknown)
        {
            if left_order == FormOrder::Unknown {
                right_order
            } else {
                left_order
            }
        } else {
            FormOrder::Unknown
        },
        members,
    }
}

fn compatible_with_complete(complete: &FormMembership, other: &FormMembership) -> bool {
    let FormMembership::Complete { members, .. } = complete else {
        return false;
    };
    let (count, order, claims) = membership_parts(other.clone());
    let mut positions = FastMap::default();
    for (position, member) in members.iter().enumerate() {
        positions.entry(*member).or_insert(position);
    }
    let mut previous = None;
    let relative_order = order == FormOrder::Unknown
        || claims.iter().all(|claim| {
            let Some(&position) = positions.get(&claim.observation) else {
                return false;
            };
            let valid = previous.is_none_or(|last| last < position);
            previous = Some(position);
            valid
        });
    !membership_has_duplicate_members(complete)
        && !membership_has_duplicate_members(other)
        && count.is_none_or(|count| usize::try_from(count).ok() == Some(members.len()))
        && relative_order
        && claims.iter().all(|claim| {
            positions.get(&claim.observation).is_some_and(|&ordinal| {
                claim
                    .ordinal
                    .is_none_or(|claimed| usize::try_from(claimed).ok() == Some(ordinal))
            })
        })
}

struct FormFacts {
    inputs: FormInputs,
    observations: Vec<FormCageObservation>,
    index: ObservationIndex,
}

/// Where the one observation of each cage and of each undecoded entry stands.
#[derive(Default)]
struct ObservationIndex {
    cages: FastMap<SubdId, usize>,
    entries: FastMap<cadmpeg_core::text::NonBlankString, usize>,
}

impl ObservationIndex {
    fn insert(&mut self, binding: &FormCageBinding, index: usize) {
        match binding {
            FormCageBinding::Decoded { cage, .. } => {
                self.cages.insert(cage.clone(), index);
            }
            FormCageBinding::Undecoded { resource, .. } => {
                self.entries.insert(resource.entry.clone(), index);
            }
            FormCageBinding::Unresolved {} => {}
        }
    }
}

struct FormSurface {
    path: FormInputPath,
    record: Option<u64>,
}

fn native_reference(
    ctx: &DecodeContext<'_>,
    scope: &DesignParameterScope,
    slot: ReferenceSlot,
    reference: &FormReference,
    resource: Option<FormResource>,
) -> Result<FormNativeReference, CodecError> {
    use cadmpeg_f3d_native::bytes::Reference;
    let (inline_type_guid, target) = match reference {
        Reference::Null => (None, FormNativeReferenceTarget::Null {}),
        Reference::Local {
            target,
            inline_type_guid,
        } => (
            inline_type_guid
                .as_deref()
                .map(|value| group_string(ctx, value))
                .transpose()?,
            FormNativeReferenceTarget::Local {
                target: group_record_id(ctx, scope, *target)?,
            },
        ),
        Reference::CrossSegment {
            target,
            inline_type_guid,
            segment,
            asset_guid,
        } => (
            inline_type_guid
                .as_deref()
                .map(|value| group_string(ctx, value))
                .transpose()?,
            FormNativeReferenceTarget::Segment {
                target: *target,
                segment: *segment,
                asset_guid: asset_guid
                    .as_deref()
                    .map(|value| group_string(ctx, value))
                    .transpose()?,
            },
        ),
        Reference::CrossDocument {
            target,
            inline_type_guid,
            segment,
            asset_guid,
            target_type_guid,
            link_name,
            version,
        } => (
            inline_type_guid
                .as_deref()
                .map(|value| group_string(ctx, value))
                .transpose()?,
            FormNativeReferenceTarget::Document {
                target: *target,
                segment: *segment,
                asset_guid: group_string(ctx, asset_guid)?,
                target_type_guid: target_type_guid
                    .as_deref()
                    .map(|value| group_string(ctx, value))
                    .transpose()?,
                link_name: group_string(ctx, link_name)?,
                version: version
                    .as_ref()
                    .map(|(key, urn)| {
                        Ok::<_, CodecError>(FormExternalVersion {
                            key: group_string(ctx, key)?,
                            urn: group_string(ctx, urn)?,
                        })
                    })
                    .transpose()?,
            },
        ),
    };
    let mut evidence = FormNativeReference::new(
        group_record_id(ctx, scope, u64::from(slot.source))?,
        slot.role,
        slot.ordinal,
        target,
    );
    evidence.group = slot.group;
    evidence.inline_type_guid = inline_type_guid;
    evidence.resource = resource;
    Ok(evidence)
}

/// The place of `association` in the sorted list of associations.
fn association_place(
    associations: &[FormResourceAssociation],
    association: &FormResourceAssociation,
) -> Result<usize, usize> {
    associations.binary_search_by(|held| {
        (&held.cage, &held.resource.entry, &held.resource.source).cmp(&(
            &association.cage,
            &association.resource.entry,
            &association.resource.source,
        ))
    })
}

impl FormFacts {
    fn capture_closure(&mut self, membership: &FormMembership) {
        if let FormMembership::Complete {
            members,
            order,
            certainty,
        } = membership
        {
            let claim = FormClosureEvidence {
                members: members.clone(),
                order: *order,
                certainty: *certainty,
            };
            if !self.inputs.closure_evidence.contains(&claim) {
                self.inputs.closure_evidence.push(claim);
            }
        }
    }
    fn capture_membership(&mut self, membership: &FormMembership) {
        let (count, order, members) = membership_parts(membership.clone());
        if members.len() > 1 && order != FormOrder::Unknown {
            let evidence = FormOrderEvidence {
                order: if order == FormOrder::Source {
                    FormKnownOrder::Source
                } else {
                    FormKnownOrder::Assumed
                },
                members: members.iter().map(|member| member.observation).collect(),
            };
            if !self.inputs.order_evidence.contains(&evidence) {
                self.inputs.order_evidence.push(evidence);
            }
        }
        if let Some(count) = count {
            if !self.inputs.cardinality_evidence.contains(&count) {
                self.inputs.cardinality_evidence.push(count);
            }
        }
        let mut listed = FastMap::<_, Vec<_>>::default();
        for list in &self.inputs.lists {
            for native in &list.members {
                listed
                    .entry(native.ordinal)
                    .or_default()
                    .push((&list.source, &native.reference));
            }
        }
        let mut held = self
            .inputs
            .position_evidence
            .iter()
            .cloned()
            .collect::<FastSet<_>>();
        for member in members {
            let Some(ordinal) = member.ordinal else {
                continue;
            };
            let observation = &self.observations[member.observation.0];
            let sources = listed
                .get(&ordinal)
                .into_iter()
                .flatten()
                .filter(|(source, reference)| {
                    observation.paths.iter().any(|path| {
                        path.references.starts_with(source.references.as_slice())
                            && path.references.contains(reference)
                    })
                })
                .map(|(source, _)| Some((*source).clone()))
                .collect::<Vec<_>>();
            for source in if sources.is_empty() {
                vec![None]
            } else {
                sources
            } {
                let evidence = FormPositionEvidence {
                    source,
                    observation: member.observation,
                    ordinal,
                };
                if held.insert(evidence.clone()) {
                    self.inputs.position_evidence.push(evidence);
                }
            }
        }
        self.inputs.cardinality_evidence.sort_unstable();
        self.inputs.position_evidence.sort_by(|a, b| {
            a.ordinal
                .cmp(&b.ordinal)
                .then(a.observation.0.cmp(&b.observation.0))
                .then(
                    a.source
                        .as_ref()
                        .map(|path| path.references.as_slice())
                        .cmp(&b.source.as_ref().map(|path| path.references.as_slice())),
                )
        });
    }
    fn reconcile(&mut self, left: FormMembership, right: FormMembership) -> FormMembership {
        let closure_claims = [left.clone(), right.clone()];
        let capture = left != right || membership_has_duplicate_members(&left);
        if capture {
            self.capture_membership(&left);
            self.capture_membership(&right);
        }
        let mut membership = merge_memberships(left, right);
        let mut order_refined = false;
        for claim in self.inputs.closure_evidence.clone() {
            let historical = FormMembership::Complete {
                members: claim.members,
                order: claim.order,
                certainty: claim.certainty,
            };
            self.capture_membership(&historical);
            membership = merge_memberships(membership, historical);
        }
        if let FormMembership::Complete {
            members,
            order,
            certainty,
        } = &mut membership
        {
            if self
                .inputs
                .closure_evidence
                .iter()
                .any(|claim| claim.certainty == FormKnownOrder::Source && claim.members == *members)
            {
                *certainty = FormKnownOrder::Source;
            }
            if self
                .inputs
                .closure_evidence
                .iter()
                .any(|claim| claim.order == FormKnownOrder::Source && claim.members == *members)
            {
                *order = FormKnownOrder::Source;
            }
            if *order == FormKnownOrder::Assumed && members.len() > 1 {
                let candidates = members
                    .iter()
                    .map(|&observation| FormMember {
                        observation,
                        ordinal: None,
                    })
                    .collect::<Vec<_>>();
                if ordered_observations(
                    &candidates,
                    &self.inputs.order_evidence,
                    &self.inputs.closure_evidence,
                    true,
                    false,
                    true,
                )
                .as_deref()
                    == Some(members.as_slice())
                {
                    *order = FormKnownOrder::Source;
                    order_refined = true;
                }
            }
            if !self.inputs.complete_list_agrees(members) {
                let (cardinality, order, members) = membership_parts(membership);
                membership = FormMembership::Partial {
                    cardinality,
                    order,
                    members,
                };
            }
        }
        if order_refined && matches!(membership, FormMembership::Complete { .. }) {
            self.capture_membership(&membership);
        }
        if matches!(membership, FormMembership::Partial { .. }) {
            for claim in &closure_claims {
                self.capture_closure(claim);
            }
        }
        if membership_count_conflicts(&self.inputs) {
            if let FormMembership::Partial { cardinality, .. } = &mut membership {
                *cardinality = None;
            }
        }
        if membership_evidence_conflicts(&self.inputs) {
            if let FormMembership::Partial { order, members, .. } = &mut membership {
                *order = FormOrder::Unknown;
                let mut positions = FastMap::<_, FastSet<_>>::default();
                let mut claimants = FastMap::<_, FastSet<_>>::default();
                for evidence in &self.inputs.position_evidence {
                    positions
                        .entry(evidence.observation)
                        .or_default()
                        .insert(evidence.ordinal);
                    claimants
                        .entry(evidence.ordinal)
                        .or_default()
                        .insert(evidence.observation);
                }
                for member in members.iter_mut() {
                    let held = positions.get(&member.observation);
                    if held.is_some_and(|held| {
                        held.len() > 1 || held.iter().any(|ordinal| claimants[ordinal].len() > 1)
                    }) {
                        member.ordinal = None;
                    }
                }
                members.sort_by_key(|member| {
                    (
                        member.ordinal.is_none(),
                        member.ordinal,
                        member.observation.0,
                    )
                });
            }
        } else if let FormMembership::Partial { order, members, .. } = &mut membership {
            if members.len() > 1 {
                let source = ordered_observations(
                    members,
                    &self.inputs.order_evidence,
                    &self.inputs.closure_evidence,
                    true,
                    *order == FormOrder::Source,
                    true,
                );
                let any = ordered_observations(
                    members,
                    &self.inputs.order_evidence,
                    &self.inputs.closure_evidence,
                    false,
                    true,
                    true,
                );
                let (sequence, certainty) = if let Some(sequence) = source {
                    (Some(sequence), FormOrder::Source)
                } else if let Some(sequence) = any {
                    (Some(sequence), FormOrder::Assumed)
                } else {
                    (None, FormOrder::Unknown)
                };
                *order = certainty;
                if let Some(sequence) = sequence {
                    let mut places = FastMap::default();
                    for (place, index) in sequence.iter().enumerate() {
                        places.entry(*index).or_insert(place);
                    }
                    members.sort_by_key(|member| places.get(&member.observation).copied());
                }
            }
        }
        if capture
            && matches!(&membership, FormMembership::Partial { order: FormOrder::Source | FormOrder::Assumed, members, .. } if members.len() > 1)
        {
            self.capture_membership(&membership);
        }
        membership
    }
    fn reference(
        &mut self,
        ctx: &DecodeContext<'_>,
        scope: &DesignParameterScope,
        slot: ReferenceSlot,
        reference: &cadmpeg_f3d_native::bytes::Reference<String, String>,
        resource: Option<FormResource>,
    ) -> Result<(), CodecError> {
        let evidence = native_reference(ctx, scope, slot, reference, resource)?;
        if !self.inputs.reference_evidence.contains(&evidence) {
            let mut lengths = [0; 6];
            lengths[0] = evidence.inline_type_guid.as_deref().map_or(0, str::len);
            if let FormNativeReferenceTarget::Segment {
                asset_guid: Some(asset_guid),
                ..
            } = &evidence.target
            {
                lengths[1] = asset_guid.len();
            }
            if let FormNativeReferenceTarget::Document {
                asset_guid,
                target_type_guid,
                link_name,
                version,
                ..
            } = &evidence.target
            {
                lengths[1] = asset_guid.len();
                lengths[2] = target_type_guid.as_deref().map_or(0, str::len);
                lengths[3] = link_name.len();
                if let Some(version) = version {
                    lengths[4] = version.key.len();
                    lengths[5] = version.urn.len();
                }
            }
            let text_bytes = lengths
                .into_iter()
                .try_fold(0usize, usize::checked_add)
                .ok_or_else(|| CodecError::malformed("Form reference text length overflows"))?;
            ctx.retain_bytes(
                cadmpeg_core::decode::u64_from_index(text_bytes),
                "Form reference text",
            )?;
            self.inputs.reference_evidence.push(evidence);
        }
        Ok(())
    }
    fn missing_reference(
        &mut self,
        scope: &DesignParameterScope,
        slot: ReferenceSlot,
        unvisited: bool,
    ) -> Result<(), CodecError> {
        let target = if unvisited {
            FormNativeReferenceTarget::Unvisited {}
        } else {
            FormNativeReferenceTarget::Unreadable {}
        };
        let mut evidence = FormNativeReference::new(
            record_id(scope, slot.source)?,
            slot.role,
            slot.ordinal,
            target,
        );
        evidence.group = slot.group;
        if !self.inputs.reference_evidence.contains(&evidence) {
            self.inputs.reference_evidence.push(evidence);
        }
        Ok(())
    }
    fn remember_resource(&mut self, resource: FormResource) {
        if !self.inputs.resource_evidence.contains(&resource) {
            self.inputs.resource_evidence.push(resource);
            self.inputs
                .resource_evidence
                .sort_by(|a, b| a.entry.cmp(&b.entry).then(a.source.cmp(&b.source)));
        }
    }
    /// Whether the association is the one that its cage observation holds.
    fn is_primary(&self, association: &FormResourceAssociation) -> bool {
        self.index
            .cages
            .get(&association.cage)
            .is_some_and(|&index| {
                matches!(&self.observations[index].binding,
                    FormCageBinding::Decoded { resource: Some(resource), .. }
                    if resource == &association.resource)
            })
    }
    fn remember_association(&mut self, cage: SubdId, resource: FormResource) {
        let association = FormResourceAssociation { cage, resource };
        if self.is_primary(&association) {
            return;
        }
        if let Err(at) = association_place(&self.inputs.resource_associations, &association) {
            self.inputs.resource_associations.insert(at, association);
        }
    }
    fn detach_resource_entry(&mut self, entry: &cadmpeg_core::text::NonBlankString) {
        let mut displaced = Vec::new();
        for observation in &mut self.observations {
            if let FormCageBinding::Decoded { cage, resource } = &mut observation.binding {
                if let Some(bound) = resource
                    .as_ref()
                    .filter(|resource| &resource.entry == entry)
                {
                    displaced.push((cage.clone(), bound.clone()));
                    *resource = None;
                }
            }
        }
        for (cage, resource) in displaced {
            self.remember_resource(resource.clone());
            self.remember_association(cage, resource);
        }
    }
    fn prepare_resources(&mut self) -> Vec<FormObservationIndex> {
        self.reconcile_resource_states();
        self.normalize_resource_conflicts();
        let mapping = self.coalesce_resource_observations();
        self.reconcile_resource_states();
        let mut associations = std::mem::take(&mut self.inputs.resource_associations);
        associations.retain(|association| !self.is_primary(association));
        self.inputs.resource_associations = associations;
        mapping
    }
    fn enforce_resource_membership(&mut self, mut membership: FormMembership) -> FormMembership {
        let (_, _, selected) = membership_parts(membership.clone());
        let mut conflict = false;
        for member in selected {
            if let FormCageBinding::Decoded { cage, .. } =
                &self.observations[member.observation.0].binding
            {
                conflict |= self
                    .inputs
                    .cage_resource_conflicts(&self.observations, cage);
            }
            match &mut self.observations[member.observation.0].binding {
                FormCageBinding::Undecoded {
                    resource,
                    availability,
                } if *availability == FormResourceAvailability::Inactive => {
                    let state = FormResourceStateEvidence {
                        resource: resource.clone(),
                        availability: *availability,
                    };
                    if !self.inputs.resource_state_evidence.contains(&state) {
                        self.inputs.resource_state_evidence.push(state);
                    }
                    *availability = FormResourceAvailability::Ambiguous;
                }
                _ => {}
            }
        }
        if conflict && matches!(membership, FormMembership::Complete { .. }) {
            self.capture_membership(&membership);
            self.capture_closure(&membership);
            let (cardinality, order, members) = membership_parts(membership);
            membership = FormMembership::Partial {
                cardinality,
                order,
                members,
            };
        }
        self.inputs.resource_state_evidence.sort_by(|a, b| {
            (&a.resource.entry, &a.resource.source, a.availability).cmp(&(
                &b.resource.entry,
                &b.resource.source,
                b.availability,
            ))
        });
        membership
    }
    fn normalize_resource_conflicts(&mut self) {
        let ambiguous = self
            .observations
            .iter()
            .filter_map(|observation| match &observation.binding {
                FormCageBinding::Undecoded {
                    resource,
                    availability: FormResourceAvailability::Ambiguous,
                } => Some(resource.entry.clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        for entry in ambiguous {
            self.detach_resource_entry(&entry);
        }
        let mut groups: FastMap<cadmpeg_core::text::NonBlankString, Vec<(SubdId, FormResource)>> =
            FastMap::default();
        for observation in &self.observations {
            if let FormCageBinding::Decoded {
                cage,
                resource: Some(resource),
            } = &observation.binding
            {
                groups
                    .entry(resource.entry.clone())
                    .or_default()
                    .push((cage.clone(), resource.clone()));
            }
        }
        for association in &self.inputs.resource_associations {
            groups
                .entry(association.resource.entry.clone())
                .or_default()
                .push((association.cage.clone(), association.resource.clone()));
        }
        let mut conflicts = groups
            .into_iter()
            .filter(|(_, associations)| {
                associations
                    .iter()
                    .map(|(cage, _)| cage)
                    .collect::<FastSet<_>>()
                    .len()
                    > 1
            })
            .collect::<Vec<_>>();
        conflicts.sort_by(|a, b| a.0.cmp(&b.0));
        for (entry, associations) in conflicts {
            self.detach_resource_entry(&entry);
            let Some(resource) = associations
                .iter()
                .map(|(_, resource)| resource)
                .min_by(|a, b| (&a.entry, &a.source).cmp(&(&b.entry, &b.source)))
                .cloned()
            else {
                continue;
            };
            for (_, item) in associations {
                self.remember_resource(item);
            }
            self.observe(FormCageObservation {
                paths: Vec::new(),
                binding: FormCageBinding::Undecoded {
                    resource,
                    availability: FormResourceAvailability::Ambiguous,
                },
            });
        }
    }
    fn coalesce_resource_observations(&mut self) -> Vec<FormObservationIndex> {
        fn record_entry<'a>(
            by_entry: &mut FastMap<&'a str, Option<(usize, FormResource)>>,
            decoded: usize,
            resource: &'a FormResource,
        ) {
            by_entry
                .entry(resource.entry.as_str())
                .and_modify(|slot| {
                    if slot.as_ref().is_some_and(|(other, _)| *other != decoded) {
                        *slot = None;
                    }
                })
                .or_insert_with(|| Some((decoded, resource.clone())));
        }
        let mut by_entry = FastMap::<&str, Option<(usize, FormResource)>>::default();
        let mut associations_by_cage = FastMap::<&str, Vec<&FormResource>>::default();
        for association in &self.inputs.resource_associations {
            associations_by_cage
                .entry(association.cage.as_str())
                .or_default()
                .push(&association.resource);
        }
        for (decoded, candidate) in self.observations.iter().enumerate() {
            let FormCageBinding::Decoded {
                cage,
                resource: bound,
            } = &candidate.binding
            else {
                continue;
            };
            if let Some(bound) = bound {
                record_entry(&mut by_entry, decoded, bound);
            }
            if let Some(associated) = associations_by_cage.get(cage.as_str()) {
                for resource in associated {
                    record_entry(&mut by_entry, decoded, resource);
                }
            }
        }
        let mut merged_into = vec![None::<usize>; self.observations.len()];
        let mut merges = Vec::new();
        for (index, observation) in self.observations.iter().enumerate() {
            let FormCageBinding::Undecoded {
                resource,
                availability,
            } = &observation.binding
            else {
                continue;
            };
            if *availability == FormResourceAvailability::Ambiguous {
                continue;
            }
            let Some(Some((decoded, existing))) = by_entry.get(resource.entry.as_str()).cloned()
            else {
                continue;
            };
            merged_into[index] = Some(decoded);
            merges.push((index, decoded, resource.clone(), existing, *availability));
        }
        drop(by_entry);
        let mut dirty_paths = FastSet::default();
        let mut new_resources = Vec::new();
        for (index, decoded, resource, existing, availability) in merges {
            if matches!(
                availability,
                FormResourceAvailability::ActiveUndecoded | FormResourceAvailability::Inactive
            ) {
                let state = FormResourceStateEvidence {
                    resource: resource.clone(),
                    availability,
                };
                if !self.inputs.resource_state_evidence.contains(&state) {
                    self.inputs.resource_state_evidence.push(state);
                }
            }
            if resource != existing {
                new_resources.push(resource);
                new_resources.push(existing);
            }
            let removed_paths = std::mem::take(&mut self.observations[index].paths);
            let paths = &mut self.observations[decoded].paths;
            for path in removed_paths {
                if !paths.contains(&path) {
                    paths.push(path);
                }
            }
            dirty_paths.insert(decoded);
        }
        for resource in new_resources {
            self.remember_resource(resource);
        }
        for decoded in dirty_paths {
            self.observations[decoded]
                .paths
                .sort_by(|a, b| a.references.as_slice().cmp(b.references.as_slice()));
        }
        let mut compact = vec![0usize; self.observations.len()];
        let mut kept = Vec::with_capacity(self.observations.len());
        for (index, observation) in self.observations.drain(..).enumerate() {
            if merged_into[index].is_none() {
                compact[index] = kept.len();
                kept.push(observation);
            }
        }
        self.observations = kept;
        self.index = ObservationIndex::default();
        for (index, observation) in self.observations.iter().enumerate() {
            self.index.insert(&observation.binding, index);
        }
        let mapping = merged_into
            .into_iter()
            .enumerate()
            .map(|(index, target)| FormObservationIndex(compact[target.unwrap_or(index)]))
            .collect::<Vec<_>>();
        let mut positions = Vec::new();
        let mut seen = FastSet::default();
        for mut evidence in std::mem::take(&mut self.inputs.position_evidence) {
            evidence.observation = mapping[evidence.observation.0];
            if seen.insert(evidence.clone()) {
                positions.push(evidence);
            }
        }
        self.inputs.position_evidence = positions;
        let mut orders = Vec::new();
        let mut seen = FastSet::default();
        for mut evidence in std::mem::take(&mut self.inputs.order_evidence) {
            for member in &mut evidence.members {
                *member = mapping[member.0];
            }
            if seen.insert(evidence.clone()) {
                orders.push(evidence);
            }
        }
        self.inputs.order_evidence = orders;
        let mut closures = Vec::new();
        let mut seen = FastSet::default();
        for mut claim in std::mem::take(&mut self.inputs.closure_evidence) {
            for member in &mut claim.members {
                *member = mapping[member.0];
            }
            if seen.insert(claim.clone()) {
                closures.push(claim);
            }
        }
        self.inputs.closure_evidence = closures;
        mapping
    }
    fn reconcile_resource_states(&mut self) {
        let mut claims = FastMap::<_, Vec<&FormResourceStateEvidence>>::default();
        for claim in &self.inputs.resource_state_evidence {
            claims.entry(&claim.resource.entry).or_default().push(claim);
        }
        let mut retained = Vec::new();
        for observation in &mut self.observations {
            let FormCageBinding::Undecoded {
                resource,
                availability,
            } = &mut observation.binding
            else {
                continue;
            };
            let previous = *availability;
            let claimed = claims.get(&resource.entry).map_or(&[][..], Vec::as_slice);
            *availability = claimed.iter().fold(previous, |state, claim| {
                merge_resource_availability(state, claim.availability)
            });
            if *availability == FormResourceAvailability::Ambiguous
                && !matches!(
                    previous,
                    FormResourceAvailability::Unknown | FormResourceAvailability::Ambiguous
                )
            {
                let state = FormResourceStateEvidence {
                    resource: resource.clone(),
                    availability: previous,
                };
                // An entry has one observation, so no state repeats here.
                if !claimed.iter().any(|claim| **claim == state) {
                    retained.push(state);
                }
            }
        }
        self.inputs.resource_state_evidence.extend(retained);
    }
    fn observe(&mut self, mut observation: FormCageObservation) -> FormObservationIndex {
        if let FormCageBinding::Decoded {
            cage,
            resource: Some(resource),
        } = &observation.binding
        {
            let held = self.index.entries.get(&resource.entry);
            if held.is_some_and(|&index| {
                matches!(
                    self.observations[index].binding,
                    FormCageBinding::Undecoded {
                        availability: FormResourceAvailability::Ambiguous,
                        ..
                    }
                )
            }) {
                self.remember_resource(resource.clone());
                self.remember_association(cage.clone(), resource.clone());
                if let FormCageBinding::Decoded { resource, .. } = &mut observation.binding {
                    *resource = None;
                }
            }
        }
        if let FormCageBinding::Undecoded {
            resource,
            availability: FormResourceAvailability::Ambiguous,
        } = &observation.binding
        {
            self.detach_resource_entry(&resource.entry);
        }
        let found = match &observation.binding {
            FormCageBinding::Decoded { cage, .. } => self.index.cages.get(cage).copied(),
            FormCageBinding::Undecoded { resource, .. } => {
                self.index.entries.get(&resource.entry).copied()
            }
            FormCageBinding::Unresolved {} => self.observations.iter().position(|old| {
                old.binding == observation.binding && old.paths == observation.paths
            }),
        };
        if let Some(index) = found {
            let old_resource = match &self.observations[index].binding {
                FormCageBinding::Decoded { resource, .. } => resource.clone(),
                FormCageBinding::Undecoded { resource, .. } => Some(resource.clone()),
                FormCageBinding::Unresolved {} => None,
            };
            let new_resource = match &observation.binding {
                FormCageBinding::Decoded { resource, .. } => resource.clone(),
                FormCageBinding::Undecoded { resource, .. } => Some(resource.clone()),
                FormCageBinding::Unresolved {} => None,
            };
            if let (Some(old), Some(new)) = (&old_resource, &new_resource) {
                if old != new {
                    for resource in [old, new] {
                        self.remember_resource(resource.clone());
                    }
                }
            }
            let mut states = Vec::new();
            if let (
                FormCageBinding::Undecoded {
                    resource: old_resource,
                    availability: old,
                },
                FormCageBinding::Undecoded {
                    resource: new_resource,
                    availability: new,
                },
            ) = (&mut self.observations[index].binding, &observation.binding)
            {
                let joined = merge_resource_availability(*old, *new);
                if joined == FormResourceAvailability::Ambiguous {
                    for (resource, availability) in
                        [(old_resource.clone(), *old), (new_resource.clone(), *new)]
                    {
                        if !matches!(
                            availability,
                            FormResourceAvailability::Unknown | FormResourceAvailability::Ambiguous
                        ) {
                            states.push(FormResourceStateEvidence {
                                resource,
                                availability,
                            });
                        }
                    }
                }
                if (&new_resource.entry, &new_resource.source)
                    < (&old_resource.entry, &old_resource.source)
                {
                    old_resource.clone_from(new_resource);
                }
                *old = joined;
            }
            for state in states {
                if !self.inputs.resource_state_evidence.contains(&state) {
                    self.inputs.resource_state_evidence.push(state);
                }
            }
            if let (
                FormCageBinding::Decoded { resource: old, .. },
                FormCageBinding::Decoded { resource: new, .. },
            ) = (&mut self.observations[index].binding, &observation.binding)
            {
                if old.is_none()
                    || matches!((&*old, new), (Some(a), Some(b)) if (&b.entry, &b.source) < (&a.entry, &a.source))
                {
                    old.clone_from(new);
                }
            }
            if let FormCageBinding::Decoded { cage, resource } = &self.observations[index].binding {
                let cage = cage.clone();
                let primary = resource.clone();
                if let Some(primary) = primary {
                    let association = FormResourceAssociation {
                        cage: cage.clone(),
                        resource: primary,
                    };
                    let associations = &mut self.inputs.resource_associations;
                    if let Ok(at) = association_place(associations, &association) {
                        associations.remove(at);
                    }
                }
                for resource in [old_resource, new_resource].into_iter().flatten() {
                    self.remember_association(cage.clone(), resource);
                }
            }
            for path in observation.paths {
                if !self.observations[index].paths.contains(&path) {
                    self.observations[index].paths.push(path);
                }
            }
            self.observations[index]
                .paths
                .sort_by(|a, b| a.references.as_slice().cmp(b.references.as_slice()));
            return FormObservationIndex(index);
        }
        let index = self.observations.len();
        self.index.insert(&observation.binding, index);
        self.observations.push(observation);
        FormObservationIndex(index)
    }
    fn list(
        &mut self,
        scope: &DesignParameterScope,
        source: u32,
        role: FormListRole,
        members: &[Option<u64>],
    ) -> Result<(), CodecError> {
        let list = FormNativeList {
            source: input_path(scope, &[source])?,
            role,
            declared_count: u32::try_from(members.len()).map_err(CodecError::malformed)?,
            members: members
                .iter()
                .enumerate()
                .filter_map(|(ordinal, &record)| record.map(|record| (ordinal, record)))
                .map(|(ordinal, record)| {
                    Ok(FormNativeMember {
                        ordinal: u32::try_from(ordinal).map_err(CodecError::malformed)?,
                        reference: record_id(scope, record)?,
                    })
                })
                .collect::<Result<_, CodecError>>()?,
        };
        if !self.inputs.lists.contains(&list) {
            self.inputs.lists.push(list);
        }
        Ok(())
    }
    fn tracking(
        &mut self,
        ctx: &DecodeContext<'_>,
        source: FormSource<'_>,
        types: &FormRecordTypes,
        losses: &mut Vec<LossNote>,
    ) -> Result<(), CodecError> {
        for &group in source.scope.reference_members().values() {
            if types.selection_groups.get(&group) != Some(&Some(0)) {
                continue;
            }
            if let Some(run) = form_tracking_members(ctx, source.bytes, source.records, group)? {
                let FormTrackingRun::Parsed { owner, members } = run else {
                    self.missing_reference(
                        source.scope,
                        ReferenceSlot::ungrouped(group, FormReferenceRole::TrackingOwner, 0),
                        false,
                    )?;
                    note(
                        losses,
                        F3dLossCode::FeatureFormTrackingOwnerConflict,
                        &source.scope.id,
                        "a tracking group owner is unreadable",
                    );
                    continue;
                };
                let owner = *owner;
                self.reference(
                    ctx,
                    source.scope,
                    ReferenceSlot::ungrouped(group, FormReferenceRole::TrackingOwner, 0),
                    &owner,
                    None,
                )?;
                if foreign_type_conflict(&owner) {
                    note(
                        losses,
                        F3dLossCode::FeatureFormReferenceTypeConflict,
                        &source.scope.id,
                        "foreign reference type claims conflict",
                    );
                }
                match owner.local() {
                    None if matches!(owner, FormReference::Null) => note(
                        losses,
                        F3dLossCode::FeatureFormTrackingOwnerConflict,
                        &source.scope.id,
                        "a tracking group has a null owner",
                    ),
                    None => note(
                        losses,
                        F3dLossCode::FeatureFormForeignReferenceUnresolved,
                        &source.scope.id,
                        "a tracking owner names another namespace",
                    ),
                    Some((target, inline)) => {
                        if target != u64::from(source.scope.record_index) {
                            note(
                                losses,
                                F3dLossCode::FeatureFormTrackingOwnerConflict,
                                &source.scope.id,
                                "a tracking group names a different owner",
                            );
                        }
                        if !types.reference_matches(target, None, inline) {
                            note(
                                losses,
                                F3dLossCode::FeatureFormReferenceTypeConflict,
                                &source.scope.id,
                                "a tracking owner type conflicts with its target registration",
                            );
                        }
                    }
                }
                let Some(run) = members else {
                    note(
                        losses,
                        F3dLossCode::FeatureFormTrackingRunUnresolved,
                        &source.scope.id,
                        "a tracking owner is retained but its member count is unavailable or exceeds the frame",
                    );
                    continue;
                };
                for (members, reference_role, list_role, fixed_slots) in std::iter::once((
                    &run.members,
                    FormReferenceRole::TrackingMember,
                    FormListRole::TrackingSelection,
                    false,
                ))
                .chain(run.fixed_members.iter().map(|members| {
                    (
                        members,
                        FormReferenceRole::TrackingMemberFixedAssumed,
                        FormListRole::TrackingSelectionFixedAssumed,
                        true,
                    )
                })) {
                    if fixed_slots {
                        note(
                            losses,
                            F3dLossCode::FeatureFormTrackingFixedSlotsAssumed,
                            &source.scope.id,
                            "a sparse tracking run also admits independently framed fixed-width slots",
                        );
                    }
                    let mut local =
                        ctx.alloc_filled(members.len(), None, "Form tracking local targets")?;
                    let mut failed = false;
                    for (ordinal, reference) in members.iter().enumerate() {
                        let Some(reference) = reference else {
                            self.missing_reference(
                                source.scope,
                                ReferenceSlot::ungrouped(
                                    group,
                                    reference_role,
                                    u32::try_from(ordinal).map_err(CodecError::malformed)?,
                                ),
                                failed && !fixed_slots,
                            )?;
                            failed = true;
                            continue;
                        };
                        self.reference(
                            ctx,
                            source.scope,
                            ReferenceSlot::ungrouped(
                                group,
                                reference_role,
                                u32::try_from(ordinal).map_err(CodecError::malformed)?,
                            ),
                            reference,
                            None,
                        )?;
                        if foreign_type_conflict(reference) {
                            note(
                                losses,
                                F3dLossCode::FeatureFormReferenceTypeConflict,
                                &source.scope.id,
                                "foreign reference type claims conflict",
                            );
                        }
                        let target = match reference.local() {
                            None if matches!(reference, FormReference::Null) => None,
                            None => {
                                note(
                                    losses,
                                    F3dLossCode::FeatureFormForeignReferenceUnresolved,
                                    &source.scope.id,
                                    "a tracking member names another namespace",
                                );
                                None
                            }
                            Some((target, inline)) => {
                                let valid = types.reference_matches(
                                    target,
                                    Some(TRACKED_RECORD_TYPE),
                                    inline,
                                );
                                if !valid {
                                    note(
                                        losses,
                                        F3dLossCode::FeatureFormReferenceTypeConflict,
                                        &source.scope.id,
                                        "a tracking member type conflicts with its target role or registration",
                                    );
                                }
                                valid.then_some(target)
                            }
                        };
                        local[ordinal] = target;
                    }
                    self.list(source.scope, group, list_role, &local)?;
                }
            }
        }
        Ok(())
    }
    fn surface(
        &mut self,
        ctx: &DecodeContext<'_>,
        scan: &ContainerScan,
        source: FormSource<'_>,
        surface: FormSurface,
        serializers: &FormCageSerializers,
        losses: &mut Vec<LossNote>,
    ) -> Result<Vec<FormObservationIndex>, CodecError> {
        let FormSurface { path, record } = surface;
        let FormSource { scope, cages, .. } = source;
        let entries = record.and_then(|surface| serializers.entries.get(&surface));
        let Some(entries) = entries else {
            return Ok(vec![self.observe(FormCageObservation {
                paths: vec![path],
                binding: FormCageBinding::Unresolved {},
            })]);
        };
        if entries.len() > 1 || entries.iter().any(|entry| entry.ambiguous) {
            note(
                losses,
                F3dLossCode::FeatureFormCageBindingAmbiguous,
                &scope.id,
                "surface has multiple serializers",
            );
        }
        let mut alternatives = Vec::new();
        for serializer in entries {
            let mut joined_path = path.clone();
            joined_path
                .references
                .push(record_id(scope, serializer.record)?);
            let path = if serializer.valid {
                joined_path
            } else {
                note(
                    losses,
                    F3dLossCode::FeatureFormReferenceTypeConflict,
                    &scope.id,
                    "a serializer reference type conflicts with the surface role",
                );
                alternatives.push(self.observe(FormCageObservation {
                    paths: vec![path.clone()],
                    binding: FormCageBinding::Unresolved {},
                }));
                FormInputPath {
                    references: NonEmptyMembers::try_from(vec![record_id(
                        scope,
                        serializer.record,
                    )?])
                    .map_err(CodecError::malformed)?,
                }
            };
            if serializer.ambiguous {
                alternatives.push(self.observe(FormCageObservation {
                    paths: vec![path.clone()],
                    binding: FormCageBinding::Unresolved {},
                }));
            }
            let resource = serializer_resource(scan, scope, serializer)?;
            let reference = serializer
                .reference
                .as_ref()
                .ok_or_else(|| CodecError::malformed("Form serializer target is unavailable"))?;
            self.reference(
                ctx,
                scope,
                serializer.slot()?,
                reference,
                Some(resource.clone()),
            )?;
            let observation = self.observe_resource(scan, cages, &resource, &path);
            if matches!(
                self.observations[observation.0].binding,
                FormCageBinding::Undecoded {
                    availability: FormResourceAvailability::Ambiguous,
                    ..
                }
            ) {
                note(
                    losses,
                    F3dLossCode::FeatureFormCageBindingAmbiguous,
                    &scope.id,
                    "resource has multiple neutral cage associations",
                );
            }
            if serializer.valid {
                alternatives.push(observation);
            }
        }
        Ok(alternatives)
    }
    fn observe_resource(
        &mut self,
        scan: &ContainerScan,
        cages: &[SubdSurface],
        resource: &FormResource,
        path: &FormInputPath,
    ) -> FormObservationIndex {
        let entry = resource.entry.as_str();
        let stored = scan.design_asset_folder().map(|_| scan.has_entry(entry));
        let matches = cages
            .iter()
            .filter(|cage| {
                stored == Some(true)
                    && cage.source_object.as_ref().is_some_and(|source| {
                        source.format == cadmpeg_ir::codec_id!("f3d")
                            && source.object_id.as_str() == entry
                    })
            })
            .collect::<Vec<_>>();
        let decoded = |facts: &mut Self, cage: &SubdSurface| {
            facts.observe(FormCageObservation {
                paths: vec![path.clone()],
                binding: FormCageBinding::Decoded {
                    cage: cage.id.clone(),
                    resource: Some(resource.clone()),
                },
            })
        };
        if let [cage] = matches.as_slice() {
            return decoded(self, cage);
        }
        let availability = match stored {
            None => FormResourceAvailability::Unknown,
            Some(true) if matches.is_empty() => FormResourceAvailability::ActiveUndecoded,
            Some(true) => FormResourceAvailability::Ambiguous,
            Some(false) => FormResourceAvailability::Inactive,
        };
        let observation = self.observe(FormCageObservation {
            paths: vec![path.clone()],
            binding: FormCageBinding::Undecoded {
                resource: resource.clone(),
                availability,
            },
        });
        for cage in matches {
            decoded(self, cage);
        }
        observation
    }
    fn membership(
        &self,
        slots: Vec<Vec<FormObservationIndex>>,
        cardinality: Option<u32>,
        order: FormOrder,
        certainty: FormKnownOrder,
        closed: bool,
    ) -> Result<FormMembership, CodecError> {
        let mut members = Vec::new();
        let mut seen = FastSet::default();
        let mut complete = closed && (cardinality == Some(0) || !slots.is_empty());
        for (ordinal, alternatives) in slots.into_iter().enumerate() {
            let mut alternatives = alternatives.into_iter();
            let Some(observation) = alternatives.next() else {
                complete = false;
                continue;
            };
            if alternatives.any(|alternative| alternative != observation) {
                complete = false;
                continue;
            }
            if matches!(
                self.observations[observation.0].binding,
                FormCageBinding::Undecoded {
                    availability: FormResourceAvailability::Inactive,
                    ..
                }
            ) {
                complete = false;
                continue;
            }
            if !seen.insert(observation) {
                complete = false;
                continue;
            }
            complete &= matches!(
                self.observations[observation.0].binding,
                FormCageBinding::Decoded { .. }
            );
            members.push(FormMember {
                observation,
                ordinal: if cardinality.is_some() {
                    Some(u32::try_from(ordinal).map_err(CodecError::malformed)?)
                } else {
                    None
                },
            });
        }
        if complete && order != FormOrder::Unknown {
            Ok(FormMembership::Complete {
                members: members
                    .into_iter()
                    .map(|member| member.observation)
                    .collect(),
                order: if order == FormOrder::Source {
                    FormKnownOrder::Source
                } else {
                    FormKnownOrder::Assumed
                },
                certainty,
            })
        } else {
            Ok(FormMembership::Partial {
                cardinality,
                order,
                members,
            })
        }
    }
}

fn active_slots(
    facts: &FormFacts,
    slots: Vec<Vec<FormObservationIndex>>,
) -> Vec<Vec<FormObservationIndex>> {
    slots
        .into_iter()
        .filter(|slots| {
            slots.is_empty()
                || !slots.iter().all(|index| {
                    matches!(
                        facts.observations[index.0].binding,
                        FormCageBinding::Undecoded {
                            availability: FormResourceAvailability::Inactive,
                            ..
                        }
                    )
                })
        })
        .collect()
}

#[derive(Clone, Copy)]
struct FormSource<'a> {
    bytes: &'a [u8],
    records: &'a IndexedRecordOffsets,
    scope: &'a DesignParameterScope,
    cages: &'a [SubdSurface],
    stream: &'a str,
}

fn serializer_resource(
    scan: &ContainerScan,
    scope: &DesignParameterScope,
    serializer: &FormSerializer,
) -> Result<FormResource, CodecError> {
    let name = &serializer.name;
    let entry = scan.design_asset_folder().map_or_else(
        || name.clone(),
        |folder| format!("{folder}{}{name}", crate::tsm::ENTRY_MARKER),
    );
    Ok(FormResource {
        source: record_id(scope, serializer.record)?,
        entry: cadmpeg_core::text::NonBlankString::new(entry)
            .ok_or_else(|| CodecError::malformed("Form serializer entry is blank"))?,
    })
}

fn retain_serializer_candidate(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    source: FormSource<'_>,
    serializer: &FormSerializer,
    facts: &mut FormFacts,
) -> Result<(), CodecError> {
    let FormSource { scope, cages, .. } = source;
    let resource = serializer_resource(scan, scope, serializer)?;
    if !facts.inputs.resource_evidence.contains(&resource) {
        facts.inputs.resource_evidence.push(resource.clone());
    }
    if let Some(reference) = &serializer.reference {
        facts.reference(
            ctx,
            scope,
            serializer.slot()?,
            reference,
            Some(resource.clone()),
        )?;
    } else {
        facts.missing_reference(scope, serializer.slot()?, false)?;
    }
    let mut path = FormInputPath {
        references: NonEmptyMembers::one(record_id(scope, serializer.record)?),
    };
    if let Some((target, _)) = serializer.reference.as_ref().and_then(FormReference::local) {
        path.references.push(record_id(scope, target)?);
    }
    facts.observe_resource(scan, cages, &resource, &path);
    facts
        .inputs
        .resource_evidence
        .sort_by(|a, b| a.entry.cmp(&b.entry).then(a.source.cmp(&b.source)));
    Ok(())
}

fn retain_unbound_serializers(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    source: FormSource<'_>,
    serializers: &FormCageSerializers,
    facts: &mut FormFacts,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    for serializer in &serializers.unbound {
        retain_serializer_candidate(ctx, scan, source, serializer, facts)?;
        let foreign = matches!(
            &serializer.reference,
            Some(FormReference::CrossSegment { .. } | FormReference::CrossDocument { .. })
        );
        if serializer
            .reference
            .as_ref()
            .is_some_and(foreign_type_conflict)
        {
            note(
                losses,
                F3dLossCode::FeatureFormReferenceTypeConflict,
                &source.scope.id,
                "foreign reference type claims conflict",
            );
        }
        note(
            losses,
            if foreign {
                F3dLossCode::FeatureFormForeignReferenceUnresolved
            } else {
                F3dLossCode::FeatureFormSerializerReferenceUnresolved
            },
            &source.scope.id,
            if foreign {
                "a serializer reference names another namespace"
            } else {
                "a serializer reference or frame remains unresolved"
            },
        );
    }
    let mut ambiguous = serializers
        .entries
        .values()
        .flatten()
        .filter(|entry| entry.ambiguous)
        .collect::<Vec<_>>();
    ambiguous.sort_by_key(|entry| entry.offset);
    for serializer in ambiguous {
        retain_serializer_candidate(ctx, scan, source, serializer, facts)?;
        note(
            losses,
            F3dLossCode::FeatureFormCageBindingAmbiguous,
            &source.scope.id,
            "a serializer identity has multiple frames",
        );
    }
    Ok(())
}

/// The record types and cage serializers of a Design stream, which every Form
/// scope of the stream reads.
struct StreamForms {
    types: Option<FormRecordTypes>,
    serializers: FormCageSerializers,
}

fn stream_records(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    source: FormSource<'_>,
) -> Result<std::sync::Arc<StreamForms>, CodecError> {
    let held = scan.cached_optional(source.stream, || {
        let types = match crate::design::decode::meta::metadata_for_bulk_stream(scan, source.stream)
        {
            Ok(Some(meta)) => Some(FormRecordTypes::of(&meta)),
            Ok(None) | Err(CodecError::Malformed(_)) => None,
            Err(error) => return Err(error),
        };
        let serializers = form_serializers(ctx, source.bytes, source.records, types.as_ref())?;
        Ok(Some(StreamForms { types, serializers }))
    })?;
    held.ok_or_else(|| CodecError::malformed("F3D Form stream records are not held"))
}

fn collect_membership(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    source: FormSource<'_>,
    scopes: &[DesignParameterScope],
    facts: &mut FormFacts,
    groups: &mut ReferenceGroups,
    losses: &mut Vec<LossNote>,
) -> Result<FormMembership, CodecError> {
    let FormSource {
        bytes,
        records,
        scope,
        ..
    } = source;
    let held = stream_records(ctx, scan, source)?;
    let types = &held.types;
    let mut serializers = held.serializers.clone();
    bind_serializers(ctx, source, &mut serializers, groups)?;
    if let Some(types) = types {
        facts.tracking(ctx, source, types, losses)?;
    }
    retain_unbound_serializers(ctx, scan, source, &serializers, facts, losses)?;
    if scope.class_tag.as_str() == "325" {
        if let Some(objects) = form_class_325_cage_objects(
            bytes,
            records,
            scope.record_index,
            scope.reference_members().values().copied(),
        )? {
            facts.list(
                scope,
                scope.record_index,
                FormListRole::CageCatalog,
                &objects.iter().map(|entry| entry.object).collect::<Vec<_>>(),
            )?;
            facts.list(
                scope,
                scope.record_index,
                FormListRole::CageCatalogCompanions,
                &objects
                    .iter()
                    .map(|entry| entry.companion)
                    .collect::<Vec<_>>(),
            )?;
            let closed = objects.iter().all(|entry| entry.valid);
            let slots = objects
                .into_iter()
                .map(|entry| {
                    let Some(object) = entry.object else {
                        return Ok(Vec::new());
                    };
                    let surfaces = u32::try_from(object)
                        .ok()
                        .map(|object| form_class_325_cage_surface(bytes, records, object))
                        .unwrap_or_default();
                    if surfaces.len() > 1 {
                        note(
                            losses,
                            F3dLossCode::FeatureFormCageBindingAmbiguous,
                            &scope.id,
                            "a catalog object has multiple surface references",
                        );
                    }
                    let mut alternatives = Vec::new();
                    if surfaces.is_empty() {
                        alternatives.extend(facts.surface(
                            ctx,
                            scan,
                            source,
                            FormSurface {
                                path: input_path(scope, &[object])?,
                                record: None,
                            },
                            &serializers,
                            losses,
                        )?);
                    } else {
                        for surface in surfaces {
                            alternatives.extend(facts.surface(
                                ctx,
                                scan,
                                source,
                                FormSurface {
                                    path: input_path(scope, &[object, u64::from(surface)])?,
                                    record: Some(u64::from(surface)),
                                },
                                &serializers,
                                losses,
                            )?);
                        }
                    }
                    for index in &alternatives {
                        if let Some(companion) = entry.companion {
                            let companion_path = input_path(scope, &[companion])?;
                            if !facts.observations[index.0].paths.contains(&companion_path) {
                                facts.observations[index.0].paths.push(companion_path);
                            }
                        }
                    }
                    Ok::<_, CodecError>(if entry.valid {
                        alternatives
                    } else {
                        Vec::new()
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
            let slots = active_slots(facts, slots);
            return facts.membership(
                slots,
                None,
                FormOrder::Source,
                FormKnownOrder::Source,
                closed,
            );
        }
    }
    if scope.class_tag.as_str() == "328"
        && scopes
            .iter()
            .filter(|scope| {
                scope.kind() == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Form
            })
            .count()
            == 1
        && form_class_328_envelope(bytes, records, scope)
    {
        let slots = serializers
            .ordered
            .iter()
            .map(|&surface| {
                facts.surface(
                    ctx,
                    scan,
                    source,
                    FormSurface {
                        path: input_path(scope, &[surface])?,
                        record: Some(surface),
                    },
                    &serializers,
                    losses,
                )
            })
            .collect::<Result<_, _>>()?;
        let slots = active_slots(facts, slots);
        note(
            losses,
            F3dLossCode::FeatureFormLegacySerializerMembershipAssumed,
            &scope.id,
            "sole-scope serializers establish cage membership",
        );
        note(
            losses,
            F3dLossCode::FeatureFormLegacySerializerOrderAssumed,
            &scope.id,
            "serializer frame order establishes cage order",
        );
        return facts.membership(
            slots,
            None,
            FormOrder::Assumed,
            FormKnownOrder::Assumed,
            true,
        );
    }
    let lists = form_cage_lists(
        ctx,
        bytes,
        records,
        scope
            .reference_members()
            .values()
            .copied()
            .filter(|record| {
                types
                    .as_ref()
                    .is_none_or(|types| !types.selection_groups.contains_key(record))
            }),
        scope.record_index,
    )?;
    let mut ordinary = None;
    for list in &lists {
        let objects = &list.objects;
        facts.list(scope, list.record, FormListRole::CageObjects, objects)?;
        let slots = objects
            .iter()
            .map(|&object| {
                let Some(object) = object else {
                    return Ok(Vec::new());
                };
                let mut path = vec![u64::from(list.record), object];
                let joined = u32::try_from(object)
                    .ok()
                    .and_then(|object| form_cage_surface(bytes, records, object, &mut path));
                let surface = joined.map(|(_, surface)| surface);
                let alternatives = facts.surface(
                    ctx,
                    scan,
                    source,
                    FormSurface {
                        path: input_path(scope, &path)?,
                        record: surface,
                    },
                    &serializers,
                    losses,
                )?;
                if let Some((owner, _)) = joined {
                    let Some((_, prefix)) = path.split_last() else {
                        return Err(CodecError::malformed("Form cage surface path is empty"));
                    };
                    let mut branch = prefix.to_vec();
                    branch.push(owner);
                    let owner_path = input_path(scope, &branch)?;
                    for index in &alternatives {
                        if !facts.observations[index.0].paths.contains(&owner_path) {
                            facts.observations[index.0].paths.push(owner_path.clone());
                        }
                    }
                    if owner != u64::from(scope.record_index) {
                        return Ok(Vec::new());
                    }
                }
                Ok::<_, CodecError>(alternatives)
            })
            .collect::<Result<_, _>>()?;
        let membership = facts.membership(
            slots,
            Some(u32::try_from(objects.len()).map_err(CodecError::malformed)?),
            FormOrder::Source,
            FormKnownOrder::Source,
            lists.len() == 1,
        )?;
        ordinary = Some(match ordinary {
            Some(previous) => facts.reconcile(previous, membership),
            None => membership,
        });
    }
    let Some(types) = types else {
        note(
            losses,
            F3dLossCode::FeatureFormDefinitionUnavailable,
            &scope.id,
            "construction metadata is unavailable",
        );
        return Ok(ordinary.unwrap_or_else(|| FormConstruction::default().membership().clone()));
    };
    body_membership(
        ctx,
        scan,
        source,
        (types, &serializers, &stream_form_scopes(scope, scopes)),
        (facts, groups),
        ordinary,
        losses,
    )
}

fn stream_form_scopes<'a>(
    scope: &DesignParameterScope,
    scopes: &'a [DesignParameterScope],
) -> Vec<&'a DesignParameterScope> {
    scopes
        .iter()
        .filter(|other| {
            other.kind() == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Form
                && native_stream(&other.id) == native_stream(&scope.id)
        })
        .collect()
}

fn body_membership(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    source: FormSource<'_>,
    admission: (
        &FormRecordTypes,
        &FormCageSerializers,
        &[&DesignParameterScope],
    ),
    state: (&mut FormFacts, &mut ReferenceGroups),
    ordinary: Option<FormMembership>,
    losses: &mut Vec<LossNote>,
) -> Result<FormMembership, CodecError> {
    let (types, serializers, form_scopes) = admission;
    let (facts, groups) = state;
    let FormSource {
        bytes,
        records,
        scope,
        ..
    } = source;
    let mut slots = Vec::new();
    let mut foreign_surfaces = FastSet::default();
    let mut foreign_proven = true;
    let mut closed = !types.unsupported_bodies;
    if types.unsupported_bodies {
        note(
            losses,
            F3dLossCode::FeatureFormBodyRegistrationUnsupported,
            &scope.id,
            "a body registration or indexed identity is unsupported",
        );
    }
    for &body in &types.bodies {
        let mut alternatives = form_body_references(ctx, bytes, records, body)?;
        bind_body_runs(ctx, source, body, &mut alternatives, groups)?;
        if alternatives.is_empty() {
            closed = false;
            continue;
        }
        let owned = alternatives.iter().any(|run| {
            run.references[0]
                .as_ref()
                .and_then(FormReference::local)
                .is_some_and(|(target, _)| target == u64::from(scope.record_index))
        });
        let body_id = record_id(scope, body)?;
        let linked = facts.observations.iter().any(|observation| {
            observation
                .paths
                .iter()
                .any(|path| path.references.contains(&body_id))
        });
        if !owned && !linked {
            let unresolved_owner =
                alternatives
                    .iter()
                    .filter(|run| !run.is_null_only())
                    .any(|run| {
                        run.references[0]
                            .as_ref()
                            .and_then(FormReference::local)
                            .is_none()
                    })
                    || alternatives.iter().all(FormBodyRun::is_null_only);
            if !unresolved_owner {
                if let [run] = alternatives
                    .iter()
                    .filter(|run| !run.is_null_only())
                    .collect::<Vec<_>>()[..]
                {
                    let foreign_owner = run.references[0]
                        .as_ref()
                        .and_then(FormReference::local)
                        .is_some_and(|(owner, inline)| {
                            form_scopes
                                .iter()
                                .any(|other| u64::from(other.record_index) == owner)
                                && types.reference_matches(owner, None, inline)
                        });
                    if !foreign_owner
                        || !types.reference_matches(
                            u64::from(body),
                            Some(FORM_BODY_TYPE_GUID),
                            None,
                        )
                    {
                        foreign_proven = false;
                    }
                    let surface = run.references[2]
                        .as_ref()
                        .and_then(FormReference::local)
                        .filter(|&(surface, inline)| {
                            types.surfaces.contains(&surface)
                                && types.reference_matches(
                                    surface,
                                    Some(FORM_SURFACE_TYPE_GUID),
                                    inline,
                                )
                        });
                    if surface.is_none_or(|(surface, _)| !foreign_surfaces.insert(surface)) {
                        foreign_proven = false;
                    }
                } else {
                    foreign_proven = false;
                }
                continue;
            }
            closed = false;
        }
        let competing = alternatives
            .iter()
            .filter(|run| !run.is_null_only())
            .count();
        let unique = competing == 1;
        if competing == 0 {
            closed = false;
        } else if !unique {
            note(
                losses,
                F3dLossCode::FeatureFormCageBindingAmbiguous,
                &scope.id,
                "body has multiple reference runs",
            );
            closed = false;
        }
        let mut selected = Vec::new();
        for run in alternatives {
            let null_only = run.is_null_only();
            let group = run
                .group
                .ok_or_else(|| CodecError::malformed("Form body group is unavailable"))?;
            let references = run.references;
            let mut local = [None; FORM_BODY_REFERENCE_COUNT];
            let mut failed = false;
            for (ordinal, reference) in references.iter().enumerate() {
                let Some(reference) = reference else {
                    facts.missing_reference(
                        scope,
                        group.slot(u32::try_from(ordinal).map_err(CodecError::malformed)?),
                        failed,
                    )?;
                    failed = true;
                    continue;
                };
                facts.reference(
                    ctx,
                    scope,
                    group.slot(u32::try_from(ordinal).map_err(CodecError::malformed)?),
                    reference,
                    None,
                )?;
                if foreign_type_conflict(reference) {
                    note(
                        losses,
                        F3dLossCode::FeatureFormReferenceTypeConflict,
                        &scope.id,
                        "foreign reference type claims conflict",
                    );
                }
                match reference.local() {
                    None if matches!(reference, FormReference::Null) => {}
                    None => note(
                        losses,
                        F3dLossCode::FeatureFormForeignReferenceUnresolved,
                        &scope.id,
                        "a body reference names another namespace",
                    ),
                    Some((target, inline)) => {
                        let expected = match ordinal {
                            1 => Some(cadmpeg_f3d_native::records::presentation::BREP_CONTAINER_TYPE_GUID),
                            2 => Some(FORM_SURFACE_TYPE_GUID),
                            3 => Some(cadmpeg_f3d_native::records::presentation::BODY_SCENE_NODE_TYPE_GUID),
                            _ => None,
                        };
                        let valid_type = types.reference_matches(target, expected, inline);
                        if valid_type {
                            local[ordinal] = Some(target);
                        } else {
                            note(
                                losses,
                                F3dLossCode::FeatureFormReferenceTypeConflict,
                                &scope.id,
                                "an inline reference type conflicts with its target role or registration",
                            );
                        }
                    }
                }
            }
            if null_only {
                continue;
            }
            let raw_owner = references[0]
                .as_ref()
                .and_then(FormReference::local)
                .map(|(target, _)| target);
            if raw_owner.is_some_and(|owner| owner != u64::from(scope.record_index)) {
                continue;
            }
            let owner_proven = local[0] == Some(u64::from(scope.record_index));
            if !owner_proven {
                closed = false;
            }
            if local.iter().any(Option::is_none) {
                note(
                    losses,
                    F3dLossCode::FeatureFormBodyReferencesPartialAssumed,
                    &scope.id,
                    "retains local references from an incomplete body envelope",
                );
            }
            let base = if owner_proven {
                input_path(scope, &[u64::from(body)])?
            } else {
                FormInputPath {
                    references: NonEmptyMembers::one(record_id(scope, body)?),
                }
            };
            let mut path = base.clone();
            if let Some(surface) = local[2] {
                path.references.push(record_id(scope, surface)?);
            }
            if local[2].is_none() {
                if let Some((target, _)) = references[2].as_ref().and_then(FormReference::local) {
                    if let Some(entries) = serializers.entries.get(&target) {
                        for serializer in entries {
                            retain_serializer_candidate(ctx, scan, source, serializer, facts)?;
                        }
                    }
                }
            }
            let observed = facts.surface(
                ctx,
                scan,
                source,
                FormSurface {
                    path,
                    record: local[2],
                },
                serializers,
                losses,
            )?;
            for index in &observed {
                for target in local
                    .iter()
                    .enumerate()
                    .filter_map(|(ordinal, &target)| (ordinal != 2).then_some(target).flatten())
                {
                    let mut path = base.clone();
                    path.references.push(record_id(scope, target)?);
                    if !facts.observations[index.0].paths.contains(&path) {
                        facts.observations[index.0].paths.push(path);
                    }
                }
            }
            let valid = owner_proven
                && local[1].is_some_and(|target| types.body_containers.contains(&target))
                && local[2].is_some_and(|target| types.surfaces.contains(&target))
                && local[3].is_some_and(|target| types.scene_nodes.contains(&target));
            let binding_proven =
                owner_proven && local[2].is_some_and(|target| types.surfaces.contains(&target));
            if unique && binding_proven {
                selected = observed;
            }
            if !unique || !valid || !binding_proven {
                closed = false;
            }
        }
        slots.push(selected);
    }
    if slots.is_empty() {
        let foreign_cages = if ordinary.is_none()
            && closed
            && foreign_proven
            && facts.observations.is_empty()
            && !types.unsupported_serializers
            && serializers_have_one_frame(types, serializers, source.records)
            && declares_no_tracking_member(ctx, source, types)?
            && no_cage_object_names_scope(ctx, scan, source, types, form_scopes)?
        {
            cage_entries_of_other_owners(scan, types, serializers, &foreign_surfaces)
                .filter(|cages| !cages.is_empty())
        } else {
            None
        };
        if let Some(foreign_cages) = foreign_cages {
            note(
                losses,
                F3dLossCode::FeatureFormEmptyMembershipAssumed,
                &scope.id,
                &format!(
                    "no Form body record names the scope, its tracking selections declare zero members, and Form body records of other owners name the cage entries {}; read the scope as owning no cage",
                    foreign_cages.iter().collect::<cadmpeg_core::text::NamedCount>()
                ),
            );
            return facts.membership(
                Vec::new(),
                Some(0),
                FormOrder::Source,
                FormKnownOrder::Assumed,
                true,
            );
        }
        return Ok(ordinary.unwrap_or_else(|| FormConstruction::default().membership().clone()));
    }
    let cardinality = if closed {
        Some(u32::try_from(slots.len()).map_err(CodecError::malformed)?)
    } else {
        None
    };
    let order = if slots.len() > 1 || closed {
        FormOrder::Source
    } else {
        FormOrder::Unknown
    };
    let body = facts.membership(slots, cardinality, order, FormKnownOrder::Source, closed)?;
    Ok(match ordinary {
        Some(ordinary) => facts.reconcile(ordinary, body),
        None => body,
    })
}

/// Whether the scope references one or more version-0 Form selection groups
/// and one other record, a Form result owner of type version 1 or 2, and each
/// group has an untyped owner reference that names the scope and
/// a framed member run that declares zero members.
fn declares_no_tracking_member(
    ctx: &DecodeContext<'_>,
    source: FormSource<'_>,
    types: &FormRecordTypes,
) -> Result<bool, CodecError> {
    let scope = u64::from(source.scope.record_index);
    let mut tracked = false;
    let mut result_owner = false;
    for &group in source.scope.reference_members().values() {
        let Some(&version) = types.selection_groups.get(&group) else {
            if types.is_form_result_owner(u64::from(group)) && !result_owner {
                result_owner = true;
                continue;
            }
            return Ok(false);
        };
        if version != Some(0)
            || !types.reference_matches(
                u64::from(group),
                Some(FORM_SELECTION_GROUP_TYPE_GUID),
                None,
            )
        {
            return Ok(false);
        }
        let Some(FormTrackingRun::Parsed {
            owner,
            members: Some(members),
        }) = form_tracking_members(ctx, source.bytes, source.records, group)?
        else {
            return Ok(false);
        };
        let owned = owner.local().is_some_and(|(target, inline)| {
            target == scope && inline.is_none() && types.reference_matches(target, None, None)
        });
        if !owned || !members.members.is_empty() || !members.variable_framed {
            return Ok(false);
        }
        tracked = true;
    }
    Ok(tracked && result_owner)
}

/// The objects that the cage lists of one Form scope name.
struct ScopeCageObjects(Vec<Option<u64>>);

fn no_cage_object_names_scope(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    source: FormSource<'_>,
    types: &FormRecordTypes,
    form_scopes: &[&DesignParameterScope],
) -> Result<bool, CodecError> {
    let scope = u64::from(source.scope.record_index);
    let mut objects = FastSet::default();
    for other in form_scopes {
        if let Some(limit) = ctx.resource_refusal() {
            return Err(CodecError::ResourceLimit(limit));
        }
        let key = format!("{}\0{}", source.stream, other.record_index);
        let held = scan.cached_optional(&key, || {
            let references = other.reference_members().values().copied();
            let lists = form_cage_lists(
                ctx,
                source.bytes,
                source.records,
                references.filter(|record| !types.selection_groups.contains_key(record)),
                other.record_index,
            )?;
            let objects = lists.into_iter().flat_map(|list| list.objects).collect();
            Ok(Some(ScopeCageObjects(objects)))
        })?;
        let held = held.ok_or_else(|| CodecError::malformed("F3D Form cage lists are not held"))?;
        for &object in &held.0 {
            let Some(object) = object else {
                return Ok(false);
            };
            if !objects.insert(object) {
                continue;
            }
            let owner = u32::try_from(object).ok().and_then(|object| {
                form_cage_surface(source.bytes, source.records, object, &mut Vec::new())
            });
            if owner.is_none_or(|(owner, _)| owner == scope) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn serializers_have_one_frame(
    types: &FormRecordTypes,
    serializers: &FormCageSerializers,
    records: &IndexedRecordOffsets,
) -> bool {
    types.serializers.iter().all(|record| {
        serializers
            .entries
            .values()
            .flatten()
            .any(|serializer| serializer.record == *record)
    }) && serializers.entries.values().flatten().all(|serializer| {
        match records.offsets(serializer.record) {
            [_] => true,
            [primary, paired] => {
                primary
                    .checked_add(1_usize)
                    .and_then(|at| records.next_offset(at))
                    == Some(*paired)
            }
            _ => false,
        }
    })
}

fn cage_entries_of_other_owners<'a>(
    scan: &'a ContainerScan,
    types: &FormRecordTypes,
    serializers: &FormCageSerializers,
    foreign_surfaces: &FastSet<u64>,
) -> Option<Vec<&'a str>> {
    let folder = scan.design_asset_folder()?;
    if !serializers
        .entries
        .keys()
        .all(|surface| foreign_surfaces.contains(surface))
    {
        return None;
    }
    let mut claims = FastMap::default();
    for (&surface, entries) in &serializers.entries {
        for serializer in entries {
            let entry = format!("{folder}{}{}", crate::tsm::ENTRY_MARKER, serializer.name);
            cadmpeg_core::decode::insert_unique(&mut claims, entry, (surface, serializer));
        }
    }
    let mut cage_surfaces = FastSet::default();
    scan.entries
        .iter()
        .filter(|entry| crate::tsm::is_cage_entry(folder, &entry.name))
        .map(|entry| {
            let (surface, serializer) = (*claims.get(&entry.name)?)?;
            (serializer.valid
                && types.serializers.contains(&serializer.record)
                && cage_surfaces.insert(surface))
            .then_some(entry.name.as_str())
        })
        .collect()
}

enum FormTrackingRun {
    UnreadableOwner,
    Parsed {
        owner: Box<FormReference>,
        members: Option<FormTrackingMembers>,
    },
}

struct FormTrackingMembers {
    members: Vec<Option<FormReference>>,
    fixed_members: Option<Vec<Option<FormReference>>>,
    variable_framed: bool,
}

fn form_tracking_members(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    group: u32,
) -> Result<Option<FormTrackingRun>, CodecError> {
    let framed = (|| {
        let (start, paired) = one_indexed_frame(records, group)?;
        let frame = bytes.get(start..paired)?;
        if frame.get(selection_prefix::ZERO_RUN_10..selection_prefix::OWNER_MARKER)
            != Some(&[0; 10])
        {
            return None;
        }
        Some(frame)
    })();
    let Some(frame) = framed else {
        return Ok(None);
    };
    if let Some(limit) = ctx.resource_refusal() {
        return Err(CodecError::ResourceLimit(limit));
    }
    let mut at = selection_prefix::OWNER_MARKER;
    let fixed_owner = if frame.get(selection_prefix::OWNER_MARKER)
        == Some(&selection_prefix::OWNER_MARKER_VALUE)
        && frame.get(selection_prefix::OWNER_ZERO_TAIL..selection_prefix::MEMBER_COUNT)
            == Some(&[0; 2])
    {
        View::u64_le_at(frame, selection_prefix::OWNER_SCOPE_RECORD_INDEX)
    } else {
        None
    };
    let owner = if let Some(target) = fixed_owner {
        at = selection_prefix::MEMBER_COUNT;
        FormReference::Local {
            target,
            inline_type_guid: None,
        }
    } else {
        let Some(owner) = take_form_reference(ctx, frame, &mut at)? else {
            return Ok(Some(FormTrackingRun::UnreadableOwner));
        };
        owner
    };
    let parsed = (|| {
        let count = View::u32_le_at(frame, at)?;
        at = at.checked_add(4)?;
        let count_usize = bounded_len(u64::from(count), 1, frame.len().checked_sub(at)?)?;
        Some((count_usize, at))
    })();
    let Some((count_usize, start)) = parsed else {
        return Ok(Some(FormTrackingRun::Parsed {
            owner: Box::new(owner),
            members: None,
        }));
    };
    let mut members = ctx.alloc_filled(count_usize, None, "Form tracking members")?;
    let mut at = start;
    for member in &mut members {
        let Some(reference) = take_form_reference(ctx, frame, &mut at)? else {
            break;
        };
        *member = Some(reference);
    }
    let variable_framed = members.iter().all(Option::is_some)
        && frame
            .len()
            .checked_sub(at)
            .is_some_and(|tail| matches!(tail, 52 | 53));
    let fixed_slots = !variable_framed
        && count_usize
            .checked_mul(11)
            .and_then(|len| start.checked_add(len))
            .and_then(|end| frame.len().checked_sub(end))
            .is_some_and(|tail| matches!(tail, 52 | 53));
    let fixed_members = if fixed_slots {
        let mut fixed = ctx.alloc_filled(count_usize, None, "Form fixed tracking members")?;
        at = start;
        for member in &mut fixed {
            let end = at.checked_add(11_usize).ok_or_else(|| {
                CodecError::Malformed("Form fixed tracking slot offset overflow".into())
            })?;
            let mut cursor = at;
            *member = take_form_reference(ctx, &frame[..end], &mut cursor)?.filter(|reference| {
                cursor == end
                    || (matches!(reference, FormReference::Null) && zeros_in(frame, cursor..end))
            });
            at = end;
        }
        Some(fixed)
    } else {
        None
    };
    Ok(Some(FormTrackingRun::Parsed {
        owner: Box::new(owner),
        members: Some(FormTrackingMembers {
            members,
            fixed_members,
            variable_framed,
        }),
    }))
}

const FORM_BODY_TYPE_GUID: &str = "FA1F0081-C9A1-4E14-8F25-D12DD868ED90";
const FORM_BODY_TYPE_VERSIONS: [u32; 3] = [9, 10, 11];
const FORM_SERIALIZER_TYPE_GUID: &str = "830A2A2B-0AA9-4D6A-ACA1-F7A2B2A06571";
const FORM_SURFACE_TYPE_GUID: &str = "22709494-9149-4A70-A829-7D748A7B5DB1";
const FORM_SELECTION_GROUP_TYPE_GUID: &str = "E079B079-016A-43C2-ACC7-9627B32A8960";
const FORM_RESULT_OWNER_TYPE_VERSIONS: [u32; 2] = [1, 2];
const FORM_BODY_REFERENCE_COUNT: usize = 4;

#[derive(Default)]
struct FormRecordTypes {
    bodies: Vec<u32>,
    unsupported_bodies: bool,
    serializers: Vec<u32>,
    unsupported_serializers: bool,
    result_owners: FastSet<u64>,
    other_result_owners: FastSet<u64>,
    surfaces: FastSet<u64>,
    selection_groups: FastMap<u32, Option<u32>>,
    body_containers: FastSet<u64>,
    scene_nodes: FastSet<u64>,
    registered: FastMap<u64, Option<usize>>,
    type_guids: Vec<String>,
}

impl FormRecordTypes {
    fn of(meta: &crate::metastream::MetaStream) -> Self {
        use cadmpeg_f3d_native::records::presentation::{
            BODY_SCENE_NODE_TYPE_GUID, BREP_CONTAINER_TYPE_GUID,
        };
        let mut types = Self {
            selection_groups: meta
                .typed_versions(FORM_SELECTION_GROUP_TYPE_GUID)
                .into_iter()
                .filter_map(|(entity, version)| Some((u32::try_from(entity).ok()?, version)))
                .collect(),
            type_guids: meta
                .types
                .iter()
                .map(|kind| kind.type_guid.as_str().to_owned())
                .collect(),
            registered: meta.registrations(),
            ..Self::default()
        };
        for design_type in &meta.types {
            let guid = design_type.type_guid.as_str();
            let version = design_type.version;
            let entities = design_type.entities.values().copied();
            if guid.eq_ignore_ascii_case(FORM_BODY_TYPE_GUID) {
                if FORM_BODY_TYPE_VERSIONS.contains(&version)
                    && design_type.module
                        == cadmpeg_f3d_native::records::entity_header::DESIGN_MODULE_FUSION
                    && design_type.has_base(DATA_MODEL_BASE_TYPE_GUID)
                {
                    for entity in entities {
                        match u32::try_from(entity) {
                            Ok(entity) => types.bodies.push(entity),
                            Err(_) => types.unsupported_bodies = true,
                        }
                    }
                } else if entities.count() != 0 {
                    types.unsupported_bodies = true;
                }
            } else if guid.eq_ignore_ascii_case(FORM_SERIALIZER_TYPE_GUID) {
                for entity in entities {
                    match u32::try_from(entity) {
                        Ok(entity) if version == 0 => types.serializers.push(entity),
                        _ => types.unsupported_serializers = true,
                    }
                }
            } else if guid.eq_ignore_ascii_case(RESULT_OWNER_TYPE) {
                if FORM_RESULT_OWNER_TYPE_VERSIONS.contains(&version) {
                    types.result_owners.extend(entities);
                } else {
                    types.other_result_owners.extend(entities);
                }
            } else if guid.eq_ignore_ascii_case(FORM_SURFACE_TYPE_GUID) {
                types.surfaces.extend(entities);
            } else if guid.eq_ignore_ascii_case(BREP_CONTAINER_TYPE_GUID) {
                types.body_containers.extend(entities);
            } else if guid.eq_ignore_ascii_case(BODY_SCENE_NODE_TYPE_GUID) {
                types.scene_nodes.extend(entities);
            }
        }
        types.bodies.sort_unstable();
        types.bodies.dedup();
        types.serializers.sort_unstable();
        types.serializers.dedup();
        types
    }
    fn is_form_result_owner(&self, target: u64) -> bool {
        self.result_owners.contains(&target)
            && !self.other_result_owners.contains(&target)
            && matches!(self.registered.get(&target), Some(Some(_)))
    }

    fn reference_matches(&self, target: u64, expected: Option<&str>, inline: Option<&str>) -> bool {
        match self.registered.get(&target) {
            Some(None) => false,
            Some(Some(index)) => {
                let Some(registered) = self.type_guids.get(*index) else {
                    return false;
                };
                expected.is_none_or(|guid| registered.eq_ignore_ascii_case(guid))
                    && inline.is_none_or(|guid| registered.eq_ignore_ascii_case(guid))
            }
            None => inline.is_none(),
        }
    }
}

type FormReference = cadmpeg_f3d_native::bytes::Reference<String, String>;

fn foreign_type_conflict(reference: &FormReference) -> bool {
    matches!(reference, FormReference::CrossDocument { inline_type_guid: Some(inline), target_type_guid: Some(external), .. } if !inline.eq_ignore_ascii_case(external))
}

fn take_form_reference(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    cursor: &mut usize,
) -> Result<Option<FormReference>, CodecError> {
    if let Some(limit) = ctx.resource_refusal() {
        return Err(CodecError::ResourceLimit(limit));
    }
    Ok(
        cadmpeg_f3d_native::bytes::take_reference_lossless(bytes, cursor)
            .map(cadmpeg_f3d_native::bytes::Reference::into_owned),
    )
}

struct FormBodyRun {
    offset: usize,
    references: [Option<FormReference>; FORM_BODY_REFERENCE_COUNT],
    group: Option<BoundGroup>,
}

impl FormBodyRun {
    fn is_null_only(&self) -> bool {
        self.references
            .iter()
            .all(|reference| matches!(reference, Some(FormReference::Null)))
    }
}

fn form_body_references(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    body: u32,
) -> Result<Vec<FormBodyRun>, CodecError> {
    let Some((start, paired)) = one_indexed_frame(records, body) else {
        return Ok(Vec::new());
    };
    let Some(frame) = bytes.get(start..paired) else {
        return Ok(Vec::new());
    };
    let mut runs = Vec::new();
    for at in 0..frame.len() {
        let Some(mut cursor) =
            cadmpeg_f3d_native::records::presentation::physical_material_envelope_end(frame, at)
        else {
            continue;
        };
        let Some((_, after_asset)) = cadmpeg_f3d_native::bytes::lp_utf16_bounded_view(
            frame,
            at,
            36..=36,
            Utf16Controls::Allow,
        ) else {
            continue;
        };
        let Some((_, after_library)) = cadmpeg_f3d_native::bytes::lp_utf16_bounded_view(
            frame,
            after_asset,
            0..=36,
            Utf16Controls::Allow,
        ) else {
            continue;
        };
        let Some((_, after_label)) = cadmpeg_f3d_native::bytes::lp_utf16_bounded_view(
            frame,
            after_library,
            0..=256,
            Utf16Controls::Allow,
        ) else {
            continue;
        };
        let Some((token, _)) = cadmpeg_f3d_native::bytes::lp_utf16_bounded_view(
            frame,
            after_label,
            1..=256,
            Utf16Controls::Allow,
        ) else {
            continue;
        };
        if token.to_string().contains("_physmat_aspects") {
            continue;
        }
        let mut references = std::array::from_fn(|_| None);
        for reference in &mut references {
            let Some(parsed) = take_form_reference(ctx, frame, &mut cursor)? else {
                break;
            };
            *reference = Some(parsed);
        }
        runs.push(FormBodyRun {
            offset: at,
            references,
            group: None,
        });
    }
    Ok(runs)
}

fn record_class(bytes: &[u8], offset: usize) -> Option<&[u8]> {
    let start = offset.checked_add(4_usize)?;
    let end = offset.checked_add(7_usize)?;
    bytes.get(start..end)
}

fn slice_offset(bytes: &[u8], base: usize, start: usize, end: usize) -> Option<&[u8]> {
    bytes.get(base.checked_add(start)?..base.checked_add(end)?)
}

fn byte_offset(bytes: &[u8], base: usize, offset: usize) -> Option<&u8> {
    bytes.get(base.checked_add(offset)?)
}

fn u32_le_offset(bytes: &[u8], base: usize, offset: usize) -> Option<u32> {
    View::u32_le_at(bytes, base.checked_add(offset)?)
}

fn u64_le_offset(bytes: &[u8], base: usize, offset: usize) -> Option<u64> {
    View::u64_le_at(bytes, base.checked_add(offset)?)
}

fn f64_le_offset(bytes: &[u8], base: usize, offset: usize) -> Option<f64> {
    View::f64_le_at(bytes, base.checked_add(offset)?)
}

fn form_class_328_envelope(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
) -> bool {
    let Some((scope_start, scope_paired)) = one_indexed_frame(records, scope.record_index) else {
        return false;
    };
    if scope_paired.checked_sub(scope_start) != Some(form_class_328_scope::LEN)
        || record_class(bytes, scope_start) != Some(b"328")
        || record_class(bytes, scope_paired) != Some(b"267")
    {
        return false;
    }
    if scope.reference_members().len() != 2 {
        return false;
    }
    let Some(group_record) = scope
        .reference_members()
        .values()
        .copied()
        .find(|record_index| {
            records.frames(*record_index).any(|(start, paired)| {
                record_class(bytes, start) == Some(b"417")
                    && record_class(bytes, paired) == Some(b"267")
            })
        })
    else {
        return false;
    };
    let Some(metadata_record) = scope
        .reference_members()
        .values()
        .copied()
        .find(|record_index| {
            *record_index != group_record
                && records.frames(*record_index).any(|(start, paired)| {
                    record_class(bytes, start) == Some(b"341")
                        && record_class(bytes, paired) == Some(b"267")
                })
        })
    else {
        return false;
    };
    let Some((group_start, group_paired)) = records.frames(group_record).find(|(start, paired)| {
        record_class(bytes, *start) == Some(b"417") && record_class(bytes, *paired) == Some(b"267")
    }) else {
        return false;
    };
    if group_paired.checked_sub(group_start) != Some(form_class_328_cage_group::LEN)
        || slice_offset(
            bytes,
            group_start,
            form_class_328_cage_group::ZERO_RUN_14,
            form_class_328_cage_group::OWNER_MARKER,
        ) != Some(&[0; 14])
        || byte_offset(bytes, group_start, form_class_328_cage_group::OWNER_MARKER)
            != Some(&form_class_328_cage_group::OWNER_MARKER_VALUE)
        || u64_le_offset(
            bytes,
            group_start,
            form_class_328_cage_group::OWNER_SCOPE_RECORD_INDEX,
        ) != Some(u64::from(scope.record_index))
        || slice_offset(
            bytes,
            group_start,
            form_class_328_cage_group::ZERO_RUN_14_AFTER_OWNER,
            form_class_328_cage_group::MEMBER_COUNT,
        ) != Some(&[0; 14])
        || u32_le_offset(bytes, group_start, form_class_328_cage_group::MEMBER_COUNT)
            != Some(form_class_328_cage_group::MEMBER_COUNT_VALUE)
        || u32_le_offset(bytes, group_start, form_class_328_cage_group::TERMINAL_U32)
            != Some(form_class_328_cage_group::TERMINAL_U32_VALUE)
        || byte_offset(
            bytes,
            group_start,
            form_class_328_cage_group::FIRST_TAIL_MARKER,
        ) != Some(&form_class_328_cage_group::FIRST_TAIL_MARKER_VALUE)
        || slice_offset(
            bytes,
            group_start,
            form_class_328_cage_group::FIRST_TAIL_ZERO_RUN,
            form_class_328_cage_group::SECOND_TAIL_MARKER,
        ) != Some(&[0; 4])
        || byte_offset(
            bytes,
            group_start,
            form_class_328_cage_group::SECOND_TAIL_MARKER,
        ) != Some(&form_class_328_cage_group::SECOND_TAIL_MARKER_VALUE)
        || slice_offset(
            bytes,
            group_start,
            form_class_328_cage_group::SECOND_TAIL_ZERO_RUN,
            form_class_328_cage_group::FINAL_SCOPE_MARKER,
        ) != Some(&[0; 3])
        || byte_offset(
            bytes,
            group_start,
            form_class_328_cage_group::FINAL_SCOPE_MARKER,
        ) != Some(&form_class_328_cage_group::FINAL_SCOPE_MARKER_VALUE)
        || u64_le_offset(
            bytes,
            group_start,
            form_class_328_cage_group::FINAL_SCOPE_RECORD_INDEX,
        ) != Some(u64::from(scope.record_index))
        || slice_offset(
            bytes,
            group_start,
            form_class_328_cage_group::PAIRED_ZERO_TAIL,
            form_class_328_cage_group::LEN,
        ) != Some(&[0; 2])
    {
        return false;
    }
    let Some(group_class_272) = u64_le_offset(
        bytes,
        group_start,
        form_class_328_cage_group::FIRST_TAIL_RECORD_INDEX,
    )
    .and_then(|value| u32::try_from(value).ok()) else {
        return false;
    };
    let Some(group_class_404) = u64_le_offset(
        bytes,
        group_start,
        form_class_328_cage_group::SECOND_TAIL_RECORD_INDEX,
    )
    .and_then(|value| u32::try_from(value).ok()) else {
        return false;
    };
    if !unique_record_has_class(bytes, records, group_class_272, b"272")
        || !unique_record_has_class(bytes, records, group_class_404, b"404")
    {
        return false;
    }
    let mut members = [None; 4];
    let Some((stored, _)) = group_start
        .checked_add(form_class_328_cage_group::MEMBER_COUNT)
        .and_then(|count_at| located_references_at(bytes, count_at, false))
    else {
        return false;
    };
    for (ordinal, member) in stored.iter().map(|member| member.value).enumerate() {
        if members[..ordinal].contains(&Some(member)) {
            return false;
        }
        members[ordinal] = Some(member);
        let Some((member_start, member_paired)) = one_indexed_frame(records, member) else {
            return false;
        };
        let Some(owner_tail) = member_paired
            .checked_sub(form_class_350_member_owner_tail::LEN)
            .filter(|&tail| tail >= member_start)
        else {
            return false;
        };
        if record_class(bytes, member_start) != Some(b"350")
            || record_class(bytes, member_paired) != Some(b"351")
            || byte_offset(
                bytes,
                owner_tail,
                form_class_350_member_owner_tail::OWNER_MARKER,
            ) != Some(&form_class_350_member_owner_tail::OWNER_MARKER_VALUE)
            || u64_le_offset(
                bytes,
                owner_tail,
                form_class_350_member_owner_tail::OWNER_GROUP_RECORD_INDEX,
            ) != Some(u64::from(group_record))
            || slice_offset(
                bytes,
                owner_tail,
                form_class_350_member_owner_tail::ZERO_RUN_3,
                form_class_350_member_owner_tail::PAIRED_MARKER,
            ) != Some(&[0; 3])
            || byte_offset(
                bytes,
                owner_tail,
                form_class_350_member_owner_tail::PAIRED_MARKER,
            ) != Some(&form_class_350_member_owner_tail::PAIRED_MARKER_VALUE)
        {
            return false;
        }
    }
    let Some((metadata_start, metadata_paired)) =
        records.frames(metadata_record).find(|(start, paired)| {
            record_class(bytes, *start) == Some(b"341")
                && record_class(bytes, *paired) == Some(b"267")
        })
    else {
        return false;
    };
    if metadata_paired.checked_sub(metadata_start) != Some(form_class_328_metadata_group::LEN)
        || slice_offset(
            bytes,
            metadata_start,
            form_class_328_metadata_group::ZERO_RUN_10,
            form_class_328_metadata_group::OWNER_MARKER,
        ) != Some(&[0; 10])
        || byte_offset(
            bytes,
            metadata_start,
            form_class_328_metadata_group::OWNER_MARKER,
        ) != Some(&form_class_328_metadata_group::OWNER_MARKER_VALUE)
        || u64_le_offset(
            bytes,
            metadata_start,
            form_class_328_metadata_group::OWNER_SCOPE_RECORD_INDEX,
        ) != Some(u64::from(scope.record_index))
        || slice_offset(
            bytes,
            metadata_start,
            form_class_328_metadata_group::ZERO_RUN_2,
            form_class_328_metadata_group::MEMBER_COUNT,
        ) != Some(&[0; 2])
        || u32_le_offset(
            bytes,
            metadata_start,
            form_class_328_metadata_group::MEMBER_COUNT,
        ) != Some(form_class_328_metadata_group::MEMBER_COUNT_VALUE)
        || u32_le_offset(
            bytes,
            metadata_start,
            form_class_328_metadata_group::TAIL_U32,
        ) != Some(form_class_328_metadata_group::TAIL_U32_VALUE)
        || f64_le_offset(
            bytes,
            metadata_start,
            form_class_328_metadata_group::TAIL_SCALAR,
        )
        .is_none_or(|value| !value.is_finite())
        || byte_offset(
            bytes,
            metadata_start,
            form_class_328_metadata_group::FIRST_TAIL_MARKER,
        ) != Some(&form_class_328_metadata_group::FIRST_TAIL_MARKER_VALUE)
        || slice_offset(
            bytes,
            metadata_start,
            form_class_328_metadata_group::FIRST_TAIL_ZERO_RUN,
            form_class_328_metadata_group::SECOND_TAIL_MARKER,
        ) != Some(&[0; 4])
        || byte_offset(
            bytes,
            metadata_start,
            form_class_328_metadata_group::SECOND_TAIL_MARKER,
        ) != Some(&form_class_328_metadata_group::SECOND_TAIL_MARKER_VALUE)
        || slice_offset(
            bytes,
            metadata_start,
            form_class_328_metadata_group::SECOND_TAIL_ZERO_RUN,
            form_class_328_metadata_group::FINAL_SCOPE_MARKER,
        ) != Some(&[0; 3])
        || byte_offset(
            bytes,
            metadata_start,
            form_class_328_metadata_group::FINAL_SCOPE_MARKER,
        ) != Some(&form_class_328_metadata_group::FINAL_SCOPE_MARKER_VALUE)
        || u64_le_offset(
            bytes,
            metadata_start,
            form_class_328_metadata_group::FINAL_SCOPE_RECORD_INDEX,
        ) != Some(u64::from(scope.record_index))
        || slice_offset(
            bytes,
            metadata_start,
            form_class_328_metadata_group::PAIRED_ZERO_TAIL,
            form_class_328_metadata_group::LEN,
        ) != Some(&[0; 2])
    {
        return false;
    }
    let Some(metadata_class_259) = u64_le_offset(
        bytes,
        metadata_start,
        form_class_328_metadata_group::FIRST_TAIL_RECORD_INDEX,
    )
    .and_then(|value| u32::try_from(value).ok()) else {
        return false;
    };
    let Some(metadata_class_404) = u64_le_offset(
        bytes,
        metadata_start,
        form_class_328_metadata_group::SECOND_TAIL_RECORD_INDEX,
    )
    .and_then(|value| u32::try_from(value).ok()) else {
        return false;
    };
    if !unique_record_has_class(bytes, records, metadata_class_259, b"259")
        || !unique_record_has_class(bytes, records, metadata_class_404, b"404")
    {
        return false;
    }
    let mut metadata_members = [None; 19];
    let Some((stored, _)) = metadata_start
        .checked_add(form_class_328_metadata_group::MEMBER_COUNT)
        .and_then(|count_at| located_references_at(bytes, count_at, false))
    else {
        return false;
    };
    for (ordinal, member) in stored.iter().map(|member| member.value).enumerate() {
        if metadata_members[..ordinal].contains(&Some(member))
            || records.offsets(member).len() != 1
            || records
                .offsets(member)
                .first()
                .and_then(|offset| record_class(bytes, *offset))
                != Some(b"320")
        {
            return false;
        }
        metadata_members[ordinal] = Some(member);
    }
    true
}

fn unique_record_has_class(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_index: u32,
    class: &[u8],
) -> bool {
    let [offset] = records.offsets(record_index) else {
        return false;
    };
    record_class(bytes, *offset) == Some(class)
}

fn one_indexed_frame(records: &IndexedRecordOffsets, record_index: u32) -> Option<(usize, usize)> {
    let mut frames = records.frames(record_index);
    let frame = frames.next()?;
    frames.next().is_none().then_some(frame)
}

struct FormLegacySlot {
    object: Option<u64>,
    companion: Option<u64>,
    valid: bool,
}

fn form_class_325_cage_objects(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope_record_index: u32,
    mut owner_record_indices: impl Iterator<Item = u32>,
) -> Result<Option<Vec<FormLegacySlot>>, CodecError> {
    let parsed = (|| {
        const CAGE_COUNT: usize = 32;
        const TYPE_DISCRIMINATOR_FIRST: u32 = 307;

        let mut frames = records.frames(scope_record_index);
        let (start, paired) = frames.next()?;
        if frames.next().is_some() {
            return None;
        }
        if record_class(bytes, start) != Some(b"325")
            || record_class(bytes, paired) != Some(b"258")
            || paired.checked_sub(start)? != form_class_325_cage_table::LEN
            || slice_offset(
                bytes,
                start,
                form_class_325_cage_table::ZERO_RUN_9,
                form_class_325_cage_table::LIST_MARKER,
            )? != [0; 9]
            || byte_offset(bytes, start, form_class_325_cage_table::LIST_MARKER) != Some(&1)
            || slice_offset(
                bytes,
                start,
                form_class_325_cage_table::ZERO_RUN_5,
                form_class_325_cage_table::OWNER_MARKER,
            )? != [0; 5]
            || byte_offset(bytes, start, form_class_325_cage_table::OWNER_MARKER) != Some(&1)
            || slice_offset(
                bytes,
                start,
                form_class_325_cage_table::ZERO_RUN_2,
                form_class_325_cage_table::CAGE_COUNT,
            )? != [0; 2]
        {
            return None;
        }
        let owner_record = u32::try_from(u64_le_offset(
            bytes,
            start,
            form_class_325_cage_table::OWNER_RESULT_RECORD_INDEX,
        )?)
        .ok()?;
        let [owner_at, ..] = records.offsets(owner_record) else {
            return None;
        };
        if !owner_record_indices.any(|index| index == owner_record)
            || record_class(bytes, *owner_at) != Some(b"407")
        {
            return None;
        }
        let count = bounded_len(
            u64::from(u32_le_offset(
                bytes,
                start,
                form_class_325_cage_table::CAGE_COUNT,
            )?),
            form_class_325_cage_entry::LEN,
            paired.checked_sub(start.checked_add(form_class_325_cage_table::CAGE_ENTRIES)?)?,
        )?;
        if count != CAGE_COUNT {
            return None;
        }
        let mut objects: Vec<FormLegacySlot> = Vec::new();
        let mut seen_type_discriminators: [Option<usize>; CAGE_COUNT] = [None; CAGE_COUNT];
        for ordinal in 0..count {
            let entry = start
                .checked_add(form_class_325_cage_table::CAGE_ENTRIES)?
                .checked_add(form_class_325_cage_entry::LEN.checked_mul(ordinal)?)?;
            let object = (byte_offset(bytes, entry, form_class_325_cage_entry::CAGE_OBJECT_MARKER)
                == Some(&1)
                && slice_offset(
                    bytes,
                    entry,
                    form_class_325_cage_entry::CAGE_OBJECT_ZERO,
                    form_class_325_cage_entry::TYPE_DISCRIMINATOR,
                ) == Some(&[0, 0]))
            .then(|| {
                u64_le_offset(
                    bytes,
                    entry,
                    form_class_325_cage_entry::CAGE_OBJECT_RECORD_INDEX,
                )
            })
            .flatten();
            let companion =
                (byte_offset(bytes, entry, form_class_325_cage_entry::COMPANION_MARKER)
                    == Some(&1)
                    && slice_offset(
                        bytes,
                        entry,
                        form_class_325_cage_entry::COMPANION_ZERO,
                        form_class_325_cage_entry::LEN,
                    ) == Some(&[0, 0]))
                .then(|| {
                    u64_le_offset(
                        bytes,
                        entry,
                        form_class_325_cage_entry::COMPANION_RECORD_INDEX,
                    )
                })
                .flatten();
            let type_slot =
                u64_le_offset(bytes, entry, form_class_325_cage_entry::TYPE_DISCRIMINATOR)
                    .and_then(|value| u32::try_from(value).ok())
                    .and_then(|value| value.checked_sub(TYPE_DISCRIMINATOR_FIRST))
                    .and_then(|value| usize::try_from(value).ok())
                    .filter(|&value| value < CAGE_COUNT);
            let type_valid = type_slot.is_some_and(|slot| match seen_type_discriminators[slot] {
                Some(previous) => {
                    objects[previous].valid = false;
                    false
                }
                None => {
                    seen_type_discriminators[slot] = Some(ordinal);
                    true
                }
            });
            let object_valid = object
                .and_then(|value| u32::try_from(value).ok())
                .is_some_and(|object| {
                    let mut frames = records
                        .frames(object)
                        .filter(|(_, paired)| record_class(bytes, *paired) == Some(b"258"));
                    frames
                        .next()
                        .is_some_and(|(at, _)| record_class(bytes, at) == Some(b"289"))
                        && frames.next().is_none()
                });
            let companion_valid = companion
                .and_then(|value| u32::try_from(value).ok())
                .is_some_and(|companion| {
                    records
                        .offsets(companion)
                        .first()
                        .is_some_and(|at| record_class(bytes, *at) == Some(b"273"))
                });
            objects.push(FormLegacySlot {
                object,
                companion,
                valid: type_valid && object_valid && companion_valid,
            });
        }
        Some(Ok(objects))
    })();
    parsed.transpose()
}

fn form_class_325_cage_surface(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    object_record: u32,
) -> Vec<u32> {
    let mut frames = records
        .frames(object_record)
        .filter(|(_, paired)| record_class(bytes, *paired) == Some(b"258"));
    let Some((start, paired)) = frames.next() else {
        return Vec::new();
    };
    if frames.next().is_some() {
        return Vec::new();
    }
    if record_class(bytes, start) != Some(b"289") {
        return Vec::new();
    }
    let Some(scan_start) = start.checked_add(11_usize) else {
        return Vec::new();
    };
    let mut surfaces = Vec::new();
    for at in scan_start..paired {
        if bytes.get(at) != Some(&1) {
            continue;
        }
        let Some(target) = u32_le_offset(bytes, at, 1_usize) else {
            continue;
        };
        let [target_at] = records.offsets(target) else {
            continue;
        };
        if record_class(bytes, *target_at) == Some(b"310") && !surfaces.contains(&target) {
            surfaces.push(target);
        }
    }
    surfaces
}

fn form_cage_objects(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_index: u32,
    scope_record_index: u32,
) -> Result<Option<Vec<Option<u64>>>, CodecError> {
    let parsed = (|| -> Option<(usize, usize)> {
        let mut frames = records
            .frames(record_index)
            .filter(|(_, paired)| matches!(record_class(bytes, *paired), Some(b"258" | b"264")));
        let (offset, paired) = frames.next()?;
        if frames.next().is_some() {
            return None;
        }
        if u64_le_offset(bytes, offset, 7_usize)? != u64::from(record_index)
            || slice_offset(bytes, offset, 15_usize, 21_usize)? != [0; 6]
            || byte_offset(bytes, offset, 21_usize) != Some(&1)
            || u64_le_offset(bytes, offset, 22_usize)? != u64::from(scope_record_index)
            || slice_offset(bytes, offset, 30_usize, 32_usize)? != [0, 0]
        {
            return None;
        }
        let count = usize::try_from(u32_le_offset(bytes, offset, 32_usize)?).ok()?;
        if paired.checked_sub(offset)? != 88usize.checked_add(11usize.checked_mul(count)?)? {
            return None;
        }
        Some((count, offset.checked_add(36)?))
    })();
    let Some((count, mut cursor)) = parsed else {
        return Ok(None);
    };
    let mut objects = ctx.alloc_filled(count, None, "Form cage-list slots")?;
    for object in &mut objects {
        if bytes.get(cursor) == Some(&1)
            && slice_offset(bytes, cursor, 9_usize, 11_usize) == Some(&[0, 0])
        {
            *object = u64_le_offset(bytes, cursor, 1_usize);
        }
        cursor = cursor
            .checked_add(11_usize)
            .ok_or_else(|| CodecError::Malformed("Form cage-list slot offset overflow".into()))?;
    }
    Ok(Some(objects))
}

struct FormCageList {
    record: u32,
    objects: Vec<Option<u64>>,
}

fn form_cage_lists(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    references: impl Iterator<Item = u32>,
    scope_record_index: u32,
) -> Result<Vec<FormCageList>, CodecError> {
    let mut lists = Vec::new();
    let mut seen = FastSet::default();
    for record in references {
        if !seen.insert(record) {
            continue;
        }
        if let Some(objects) = form_cage_objects(ctx, bytes, records, record, scope_record_index)? {
            lists.push(FormCageList { record, objects });
        }
    }
    Ok(lists)
}

fn form_cage_surface(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    object_record: u32,
    path: &mut Vec<u64>,
) -> Option<(u64, u64)> {
    let [object_at] = records.offsets(object_record) else {
        return None;
    };
    if record_class(bytes, *object_at) != Some(b"301")
        || next_indexed_record_offset(bytes, object_at.checked_add(1_usize)?)
            != object_at.checked_add(200_usize)
        || byte_offset(bytes, *object_at, 189_usize) != Some(&1)
    {
        return None;
    }
    let first_wrapper = u64_le_offset(bytes, *object_at, 190_usize)?;
    path.push(first_wrapper);
    let [first_at] = records.offsets(u32::try_from(first_wrapper).ok()?) else {
        return None;
    };
    if record_class(bytes, *first_at) != Some(b"373")
        || next_indexed_record_offset(bytes, first_at.checked_add(1_usize)?)
            != first_at.checked_add(33_usize)
        || slice_offset(bytes, *first_at, 11_usize, 21_usize)? != [0; 10]
        || byte_offset(bytes, *first_at, 21_usize) != Some(&1)
        || slice_offset(bytes, *first_at, 30_usize, 33_usize)? != [0; 3]
    {
        return None;
    }
    let second_wrapper = u64_le_offset(bytes, *first_at, 22_usize)?;
    path.push(second_wrapper);
    let [second_at] = records.offsets(u32::try_from(second_wrapper).ok()?) else {
        return None;
    };
    if record_class(bytes, *second_at) != Some(b"362")
        || next_indexed_record_offset(bytes, second_at.checked_add(1_usize)?)
            != second_at.checked_add(29_usize)
        || slice_offset(bytes, *second_at, 11_usize, 21_usize)? != [0; 10]
    {
        return None;
    }
    let carrier = u64_le_offset(bytes, *second_at, 21_usize)?;
    path.push(carrier);
    let mut carrier_frames = records.frames(u32::try_from(carrier).ok()?);
    let (carrier_at, carrier_paired) = carrier_frames.next()?;
    if carrier_frames.next().is_some() {
        return None;
    }
    if carrier_paired.checked_sub(carrier_at)? != 665
        || record_class(bytes, carrier_at) != Some(b"457")
        || record_class(bytes, carrier_paired) != Some(b"264")
        || byte_offset(bytes, carrier_at, 317_usize) != Some(&1)
        || byte_offset(bytes, carrier_at, 339_usize) != Some(&1)
    {
        return None;
    }
    let surface = u64_le_offset(bytes, carrier_at, 340_usize)?;
    path.push(surface);
    Some((u64_le_offset(bytes, carrier_at, 318_usize)?, surface))
}

#[derive(Clone)]
struct FormSerializer {
    record: u32,
    offset: usize,
    name: String,
    ambiguous: bool,
    reference: Option<FormReference>,
    valid: bool,
    group: Option<BoundGroup>,
}

impl FormSerializer {
    fn slot(&self) -> Result<ReferenceSlot, CodecError> {
        self.group
            .map(|group| group.slot(0))
            .ok_or_else(|| CodecError::malformed("Form serializer group is unavailable"))
    }
}

fn profile_reference(
    ctx: &DecodeContext<'_>,
    scope: &DesignParameterScope,
    slot: ReferenceSlot,
    reference: Option<&FormReference>,
    unvisited: bool,
) -> Result<FormNativeReference, CodecError> {
    if let Some(reference) = reference {
        native_reference(ctx, scope, slot, reference, None)
    } else {
        let target = if unvisited {
            FormNativeReferenceTarget::Unvisited {}
        } else {
            FormNativeReferenceTarget::Unreadable {}
        };
        Ok(FormNativeReference::new(
            group_record_id(ctx, scope, u64::from(slot.source))?,
            slot.role,
            slot.ordinal,
            target,
        ))
    }
}

fn bind_serializers(
    ctx: &DecodeContext<'_>,
    source: FormSource<'_>,
    serializers: &mut FormCageSerializers,
    groups: &mut ReferenceGroups,
) -> Result<(), CodecError> {
    let mut entries = Vec::new();
    for serializer in serializers
        .entries
        .values_mut()
        .flatten()
        .chain(serializers.unbound.iter_mut())
    {
        let slot =
            ReferenceSlot::ungrouped(serializer.record, FormReferenceRole::SerializerSurface, 0);
        let fact = profile_reference(
            ctx,
            source.scope,
            slot,
            serializer.reference.as_ref(),
            false,
        )?;
        let profile = group_json_key(ctx, &(fact, &serializer.name))?;
        entries
            .try_reserve(1)
            .map_err(|_| group_allocation_error::<(Vec<u8>, usize, &mut FormSerializer)>(ctx, 1))?;
        let index = entries.len();
        entries.push((profile, index, serializer));
    }
    entries.sort_unstable_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
    for (_, _, serializer) in entries {
        serializer.group = Some(groups.bind(
            ctx,
            source.scope,
            serializer.record,
            FormReferenceRole::SerializerSurface,
            PhysicalGroup::Serializer {
                stream: group_string(ctx, source.stream)?,
                frame: serializer.offset,
            },
        )?);
    }
    Ok(())
}

fn bind_body_runs(
    ctx: &DecodeContext<'_>,
    source: FormSource<'_>,
    body: u32,
    runs: &mut [FormBodyRun],
    groups: &mut ReferenceGroups,
) -> Result<(), CodecError> {
    if runs.is_empty() {
        return Ok(());
    }
    let (frame, _) = one_indexed_frame(source.records, body)
        .ok_or_else(|| CodecError::malformed("Form body frame is unavailable"))?;
    let mut profiles = Vec::new();
    profiles
        .try_reserve(runs.len())
        .map_err(|_| group_allocation_error::<(Vec<u8>, usize)>(ctx, runs.len()))?;
    for (index, run) in runs.iter().enumerate() {
        let mut facts = Vec::new();
        facts.try_reserve_exact(run.references.len()).map_err(|_| {
            group_allocation_error::<FormNativeReference>(ctx, run.references.len())
        })?;
        let mut failed = false;
        for (ordinal, reference) in run.references.iter().enumerate() {
            let slot = ReferenceSlot::ungrouped(
                body,
                FormReferenceRole::Body,
                u32::try_from(ordinal).map_err(CodecError::malformed)?,
            );
            facts.push(profile_reference(
                ctx,
                source.scope,
                slot,
                reference.as_ref(),
                failed,
            )?);
            failed |= reference.is_none();
        }
        profiles.push((group_json_key(ctx, &facts)?, index));
    }
    profiles.sort_unstable_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
    for (_, index) in profiles {
        let run = &mut runs[index];
        run.group = Some(groups.bind(
            ctx,
            source.scope,
            body,
            FormReferenceRole::Body,
            PhysicalGroup::Body {
                stream: group_string(ctx, source.stream)?,
                frame,
                envelope: run.offset,
            },
        )?);
    }
    Ok(())
}
#[derive(Clone)]
struct FormCageSerializers {
    ordered: Vec<u64>,
    entries: FastMap<u64, Vec<FormSerializer>>,
    unbound: Vec<FormSerializer>,
    primary_offsets: FastMap<u32, FastSet<usize>>,
}

impl FormCageSerializers {
    fn merge(&mut self, other: Self) {
        let mut offsets = self
            .entries
            .values()
            .flatten()
            .chain(self.unbound.iter())
            .map(|entry| entry.offset)
            .collect::<FastSet<_>>();
        for (record, primary) in other.primary_offsets {
            self.primary_offsets
                .entry(record)
                .or_default()
                .extend(primary);
        }
        for (surface, entries) in other.entries {
            for entry in entries {
                if offsets.insert(entry.offset) {
                    self.entries.entry(surface).or_default().push(entry);
                }
            }
        }
        for entry in other.unbound {
            if offsets.insert(entry.offset) {
                self.unbound.push(entry);
            }
        }
        let mut ordered = self
            .entries
            .iter_mut()
            .filter_map(|(&surface, entries)| {
                entries.sort_by_key(|entry| entry.offset);
                entries.first().map(|entry| (entry.offset, surface))
            })
            .collect::<Vec<_>>();
        ordered.sort_unstable();
        self.ordered = ordered.into_iter().map(|(_, surface)| surface).collect();
        self.unbound.sort_by_key(|entry| entry.offset);
        self.mark_ambiguity();
    }

    fn mark_ambiguity(&mut self) {
        for entry in self
            .entries
            .values_mut()
            .flatten()
            .chain(self.unbound.iter_mut())
        {
            entry.ambiguous |= self
                .primary_offsets
                .get(&entry.record)
                .is_some_and(|offsets| offsets.len() > 1);
        }
    }

    fn validate_types(&mut self, types: &FormRecordTypes) {
        for (&surface, entries) in &mut self.entries {
            for entry in entries {
                entry.valid &= types.reference_matches(
                    u64::from(entry.record),
                    Some(FORM_SERIALIZER_TYPE_GUID),
                    None,
                ) && (!types.registered.contains_key(&u64::from(entry.record))
                    || types.serializers.contains(&entry.record));
                if let Some((_, inline)) = entry.reference.as_ref().and_then(FormReference::local) {
                    entry.valid &=
                        types.reference_matches(surface, Some(FORM_SURFACE_TYPE_GUID), inline);
                }
            }
        }
    }

    #[cfg(test)]
    fn entry_name(&self, surface: u64) -> Option<&str> {
        let entries = self.entries.get(&surface)?;
        (entries.len() == 1).then(|| entries[0].name.as_str())
    }
}

fn form_cage_serializers(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
) -> Result<FormCageSerializers, CodecError> {
    let mut offsets = Vec::new();
    for (_, record_offsets) in records.records() {
        for offset in record_offsets {
            offsets.push(*offset);
        }
    }
    offsets.sort_unstable_by(Ord::cmp);
    let mut frames = Vec::new();
    for offset in offsets {
        let frame = match record_class(bytes, offset) {
            Some(b"335") => FormSerializerFrame::PairedClass331,
            Some(b"315" | b"349" | b"360" | b"431" | b"446") => FormSerializerFrame::Ordinary,
            _ => continue,
        };
        frames.push((offset, frame));
    }
    let mut primary_offsets = FastMap::<u32, FastSet<usize>>::default();
    for (offset, _) in &frames {
        if let Some(record) = u32_le_offset(bytes, *offset, 7_usize) {
            primary_offsets.entry(record).or_default().insert(*offset);
        }
    }
    let mut serializers = collect_form_cage_serializers(ctx, bytes, records, frames)?;
    for (record, offsets) in primary_offsets {
        serializers
            .primary_offsets
            .entry(record)
            .or_default()
            .extend(offsets);
    }
    serializers.mark_ambiguity();
    Ok(serializers)
}

fn form_typed_serializers(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &FormRecordTypes,
) -> Result<FormCageSerializers, CodecError> {
    let mut offsets = types
        .serializers
        .iter()
        .flat_map(|serializer| records.offsets(*serializer).iter().copied())
        .collect::<Vec<_>>();
    offsets.sort_unstable();
    let mut primary_offsets = FastMap::<u32, FastSet<usize>>::default();
    for &offset in &offsets {
        let primary_type = record_class(bytes, offset)
            .and_then(|tag| std::str::from_utf8(tag).ok())
            .and_then(cadmpeg_f3d_native::records::references::tagged_row)
            .and_then(|index| types.type_guids.get(index));
        if primary_type.is_some_and(|guid| guid.eq_ignore_ascii_case(FORM_SERIALIZER_TYPE_GUID)) {
            if let Some(record) = u32_le_offset(bytes, offset, 7_usize) {
                primary_offsets.entry(record).or_default().insert(offset);
            }
        }
    }
    let mut serializers = collect_form_cage_serializers(
        ctx,
        bytes,
        records,
        offsets
            .into_iter()
            .map(|offset| (offset, FormSerializerFrame::Ordinary)),
    )?;
    serializers.validate_types(types);
    for (record, offsets) in primary_offsets {
        serializers
            .primary_offsets
            .entry(record)
            .or_default()
            .extend(offsets);
    }
    serializers.mark_ambiguity();
    Ok(serializers)
}

fn form_serializers(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: Option<&FormRecordTypes>,
) -> Result<FormCageSerializers, CodecError> {
    let mut serializers = form_cage_serializers(ctx, bytes, records)?;
    if let Some(types) = types {
        serializers.merge(form_typed_serializers(ctx, bytes, records, types)?);
        serializers.validate_types(types);
    }
    Ok(serializers)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FormSerializerFrame {
    Ordinary,
    PairedClass331,
}

fn collect_form_cage_serializers(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    frames: impl IntoIterator<Item = (usize, FormSerializerFrame)>,
) -> Result<FormCageSerializers, CodecError> {
    let mut ordered = Vec::new();
    let mut entries: FastMap<u64, Vec<FormSerializer>> = FastMap::default();
    let mut unbound = Vec::new();
    for (offset, frame) in frames {
        let Some((reference, entry_name, frame_valid)) =
            form_serializer_entry(ctx, bytes, records, offset, frame)?
        else {
            continue;
        };
        let Some(record) = u32_le_offset(bytes, offset, 7_usize) else {
            continue;
        };
        let local = reference.as_ref().and_then(FormReference::local);
        let Some((surface, inline)) = local.filter(|_| frame_valid) else {
            unbound.push(FormSerializer {
                record,
                offset,
                name: entry_name,
                ambiguous: false,
                reference,
                valid: false,
                group: None,
            });
            continue;
        };
        let valid = inline.is_none_or(|guid| guid.eq_ignore_ascii_case(FORM_SURFACE_TYPE_GUID));
        if !entries.contains_key(&surface) {
            ordered.push(surface);
        }
        entries.entry(surface).or_default().push(FormSerializer {
            record,
            offset,
            name: entry_name,
            ambiguous: false,
            reference,
            valid,
            group: None,
        });
    }
    let mut primary_offsets = FastMap::<u32, FastSet<usize>>::default();
    for entry in entries.values().flatten().chain(unbound.iter()) {
        primary_offsets
            .entry(entry.record)
            .or_default()
            .insert(entry.offset);
    }
    for entry in entries.values_mut().flatten().chain(unbound.iter_mut()) {
        let offsets = records.offsets(entry.record);
        entry.ambiguous = offsets.first().is_some_and(|first| *first < entry.offset)
            || primary_offsets
                .get(&entry.record)
                .is_some_and(|offsets| offsets.len() > 1);
    }
    Ok(FormCageSerializers {
        ordered,
        entries,
        unbound,
        primary_offsets,
    })
}

fn form_serializer_entry(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    offset: usize,
    frame: FormSerializerFrame,
) -> Result<Option<(Option<FormReference>, String, bool)>, CodecError> {
    let is_class_335 = frame == FormSerializerFrame::PairedClass331;
    if slice_offset(
        bytes,
        offset,
        form_serializer_frame_132::ZERO_RUN_10,
        form_serializer_frame_132::ENTRY_NAME_LENGTH,
    ) != Some(&[0; 10])
    {
        return Ok(None);
    }
    let Some(next) = offset
        .checked_add(1_usize)
        .and_then(|start| next_indexed_record_offset(bytes, start))
    else {
        return Ok(None);
    };
    if is_class_335
        && (Some(next) != offset.checked_add(form_serializer_frame_132::LEN)
            || record_class(bytes, next) != Some(b"331"))
    {
        return Ok(None);
    }
    let Some(name_at) = offset.checked_add(form_serializer_frame_132::ENTRY_NAME_LENGTH) else {
        return Ok(None);
    };
    let Some(name_units) = View::u32_le_at(bytes, name_at)
        .filter(|count| (1..=256).contains(count))
        .and_then(|count| usize::try_from(count).ok())
    else {
        return Ok(None);
    };
    let Some(name_start) = name_at.checked_add(4_usize) else {
        return Ok(None);
    };
    let Some(after_name) = name_units
        .checked_mul(2_usize)
        .and_then(|length| name_start.checked_add(length))
    else {
        return Ok(None);
    };
    if after_name > next {
        return Ok(None);
    }
    let Some(raw_name) = bytes.get(name_start..after_name) else {
        return Ok(None);
    };
    let entry_name = match cadmpeg_core::decode::utf16le_text(raw_name, name_units, false) {
        Ok(text) => text,
        Err(CodecError::Malformed(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    if !entry_name.starts_with("TSpline.")
        || !std::path::Path::new(&entry_name)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("tsm"))
    {
        return Ok(None);
    }
    let mut cursor = after_name;
    let Some(frame) = bytes.get(..next) else {
        return Ok(None);
    };
    let reference = take_form_reference(ctx, frame, &mut cursor)?;
    let valid = reference.as_ref().is_some_and(|reference| {
        if is_class_335 {
            zeros_in(bytes, cursor..next)
                && reference
                    .local()
                    .and_then(|(surface, _)| u32::try_from(surface).ok())
                    .is_some_and(|surface| {
                        records.offsets(surface).iter().any(|surface_offset| {
                            record_class(bytes, *surface_offset) == Some(b"358")
                        })
                    })
        } else {
            cursor == next
        }
    });
    Ok(Some((reference, entry_name, valid)))
}

fn ordered_observations(
    members: &[FormMember],
    evidence: &[FormOrderEvidence],
    closures: &[FormClosureEvidence],
    source_only: bool,
    use_positions: bool,
    require_unique: bool,
) -> Option<Vec<FormObservationIndex>> {
    let mut pending = members
        .iter()
        .map(|member| member.observation)
        .collect::<FastSet<_>>();
    let mut predecessors = pending
        .iter()
        .copied()
        .map(|index| (index, FastSet::default()))
        .collect::<FastMap<_, _>>();
    for (_, members) in evidence
        .iter()
        .map(|claim| (claim.order, claim.members.as_slice()))
        .chain(
            closures
                .iter()
                .map(|claim| (claim.order, claim.members.as_slice())),
        )
        .filter(|(order, _)| !source_only || *order == FormKnownOrder::Source)
    {
        let sequence = members
            .iter()
            .copied()
            .filter(|index| pending.contains(index))
            .collect::<Vec<_>>();
        for pair in sequence.windows(2) {
            predecessors.entry(pair[1]).or_default().insert(pair[0]);
        }
    }
    if use_positions {
        let mut positions = members
            .iter()
            .filter_map(|member| member.ordinal.map(|ordinal| (ordinal, member.observation)))
            .collect::<Vec<_>>();
        positions.sort_unstable_by_key(|(ordinal, _)| *ordinal);
        for pair in positions.windows(2) {
            predecessors.entry(pair[1].1).or_default().insert(pair[0].1);
        }
    }
    let mut ordered = Vec::new();
    while !pending.is_empty() {
        let mut ready = pending
            .iter()
            .copied()
            .filter(|index| {
                predecessors
                    .get(index)
                    .is_none_or(|before| before.is_disjoint(&pending))
            })
            .collect::<Vec<_>>();
        if ready.is_empty() || (require_unique && ready.len() != 1) {
            return None;
        }
        ready.sort_unstable_by_key(|index| index.0);
        let next = ready[0];
        pending.remove(&next);
        ordered.push(next);
    }
    Some(ordered)
}

#[cfg(test)]
mod tests;
