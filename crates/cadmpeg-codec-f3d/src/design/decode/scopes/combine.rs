// SPDX-License-Identifier: Apache-2.0
//! Exact combine operations and external body identities.

use super::draft::contains_consecutive_guid_pair;
use super::parameter_scope::parameter_scope_payload_length;
use super::position::operation_base_version;
use super::shared_frames::MARKED_REFERENCE_LEN;
use crate::bytes::lp_utf16_bounded;
use crate::bytes::property_block::PropertyBlock;
use crate::bytes::take_reference;
use crate::bytes::Reference;
use crate::design::decode::body_consumers::REMOVE_BODY_TYPE_GUID;
use crate::design::decode::text::{fixed_guid_end, unbraced_guid};
use crate::metastream::IndexedRecordOffsets;

use crate::design::design_feature_family;
use crate::design::DesignFeatureFamily;
use crate::layout::combine_body_node_prefix as combine_node;
use crate::layout::combine_body_selection_prefix as combine_selection;
use crate::layout::combine_compact_operation_prefix as combine_compact;
use crate::layout::combine_extended_reference_operation_prefix as combine_extended;
use crate::layout::combine_external_selector_prefix as combine_external;
use crate::layout::combine_external_selector_tail as combine_tail;
use crate::layout::combine_operand_list_operation_prefix as combine_lists;
use crate::layout::combine_standard_operation_prefix as combine_standard;
use crate::loss::F3dLossCode;
use crate::records::entity_header::SegmentType;
use crate::records::feature::combine;
use crate::records::feature::combine::DesignCombineBodyNode;
use crate::records::feature::combine::DesignCombineBodySelection;
use crate::records::feature::combine::DesignCombineDestination;
use crate::records::feature::combine::DesignCombineExternalBodyIdentity;
use crate::records::feature::combine::DesignCombineExternalBodyIdentityWire;
use crate::records::feature::combine::DesignCombineForm;
use crate::records::feature::combine::DesignCombineLegacyExternalBodyIdentity;
use crate::records::feature::combine::DesignCombineOperation;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::identity::Located;
use crate::records::mesh::DesignRelaxedGuidText;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::HashMap;
use std::collections::HashSet;

const COMBINE_CLAUSE_LEN: usize = 12;
/// An empty property block is its u32 entry count.
const EMPTY_PROPERTY_BLOCK_LEN: usize = 4;
/// A null reference and its u64 operation-identity value.
const OPERATION_ENTRY_MIN_LEN: usize = 9;

/// The base type of the `Combine` scope type. Its version sets the number of
/// lists between the tool list and the target list.
const COMBINE_BASE_TYPE_GUID: &str = "2EDC2536-D95B-4469-8ACA-DC07124D9C43";

/// How many lists an operand-list prologue stores between its tool list and
/// its target list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MiddleLists {
    /// The created-body and consumed-body lists.
    Two,
    /// An empty list, then the created-body and consumed-body lists.
    Three,
    /// The type table states no known version of the base type.
    Unstated,
}

impl MiddleLists {
    /// The form that the type table of the stream states for `scope`.
    pub(super) fn of(
        scope: &DesignParameterScope,
        class_types: &HashMap<u32, &SegmentType>,
    ) -> Self {
        let is_base = |guid: &str| guid.eq_ignore_ascii_case(COMBINE_BASE_TYPE_GUID);
        let derived = scope
            .class_tag
            .as_str()
            .parse()
            .ok()
            .and_then(|class_tag: u32| class_types.get(&class_tag))
            .and_then(|row| row.base_type_guid.value())
            .is_some_and(|base| is_base(base.as_str()));
        if !derived {
            return Self::Unstated;
        }
        let mut versions = class_types
            .values()
            .filter(|row| is_base(row.type_guid.as_str()))
            .map(|row| row.version);
        match (versions.next(), versions.next()) {
            (Some(1), None) => Self::Two,
            (Some(2), None) => Self::Three,
            _ => Self::Unstated,
        }
    }

    /// The list counts to try in order.
    fn counts(self) -> &'static [usize] {
        match self {
            Self::Two => &[2],
            Self::Three => &[3],
            Self::Unstated => &[3, 2],
        }
    }
}

/// The list form that the type table of the stream states for an operand-list
/// prologue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ListForm {
    pub(super) middle: MiddleLists,
    pub(super) guid_tail: GuidTail,
}

impl ListForm {
    /// The form that the type table of the stream states for `scope`.
    pub(super) fn of(
        scope: &DesignParameterScope,
        class_types: &HashMap<u32, &SegmentType>,
    ) -> Self {
        Self {
            middle: MiddleLists::of(scope, class_types),
            guid_tail: GuidTail::of(operation_base_version(class_types)),
        }
    }
}

/// The zero bytes between the counted GUID of an operation scope and its
/// reference table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GuidTail {
    /// The form of version 1 of the operation base type.
    One,
    Three,
}

impl GuidTail {
    fn of(operation_base_version: Option<u32>) -> Self {
        if operation_base_version == Some(1) {
            Self::One
        } else {
            Self::Three
        }
    }

    fn zeros(self) -> &'static [u8] {
        match self {
            Self::One => &[0],
            Self::Three => &[0; 3],
        }
    }
}

pub(super) fn exact_combine_operation(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    (stream_types, list_form): (&crate::design::decode::meta::StreamTypes<'_>, ListForm),
    losses: &mut Vec<LossNote>,
) -> Result<Option<DesignCombineOperation>, CodecError> {
    if design_feature_family(&scope.kind()) != Some(DesignFeatureFamily::Combine)
        || scope.reference_members().len() < 4
        || !scope.reference_members().len().is_multiple_of(2)
    {
        return Ok(None);
    }
    let Ok(start) = usize::try_from(scope.byte_offset()) else {
        return Ok(None);
    };
    let mut operand_list_refusal = None;
    let mut contradiction = None;
    for prologue in combine_prologues(bytes, start, scope) {
        let operand_lists = prologue.lists.is_some();
        match combine_operation_with(bytes, records, scope, (stream_types, list_form), prologue)? {
            PrologueReading::Operation(operation, unconfirmed) => {
                if operation.form == DesignCombineForm::OperandLists
                    && scope.combine_named_tail().is_some()
                    && standard_fields_read(bytes, start)
                {
                    losses.push(F3dLossCode::FeatureCombineNamedTailPrologueAssumed.note(format!(
                        "{}: its expanded named tail is read with the complete operand-list prologue despite the overlapping standard prefix (DR-560)",
                        scope.id
                    )));
                }
                if unconfirmed.entries_unmatched {
                    losses.push(F3dLossCode::FeatureCombineOperationEntriesAssumed.note(format!(
                        "{}: the operand-list prologue stores operation entries that do not name the operation identity of each tool once; its tool list is read after the last stored entry",
                        scope.id
                    )));
                }
                if let Some(reason) = &operand_list_refusal {
                    losses.push(F3dLossCode::FeatureCombinePrologueAssumed.note(format!(
                        "{}: the Combine frame matches the fixed operand-list fields and {reason}; it is read in the standard prologue",
                        scope.id
                    )));
                }
                if let Some(detail) = unconfirmed.detail() {
                    losses.push(F3dLossCode::FeatureCombineToolConsumptionAssumed.note(format!(
                        "{}: the Combine reads every tool as removed by its companion RemoveBody scopes, but {detail}",
                        scope.id
                    )));
                }
                if unconfirmed.middle_list_assumed {
                    losses.push(F3dLossCode::FeatureCombineMiddleListOmittedAssumed.note(format!(
                        "{}: the two middle lists are read as created-body and consumed-body lists, because the type table states no known version of the Combine base type (DR-271)",
                        scope.id
                    )));
                }
                if matches!(
                    operation.destination,
                    DesignCombineDestination::NewComponent { .. }
                ) {
                    losses.push(F3dLossCode::FeatureCombineComponentDestinationAssumed.note(format!(
                        "{}: the Boolean result requests a new component; its browser node and named-tail references do not determine destination placement, which assumes the input component frame (DR-561)",
                        scope.id
                    )));
                }
                return Ok(Some(*operation));
            }
            PrologueReading::Contradicted(reason) => {
                operand_list_refusal = Some(format!("its lists name its operands, but {reason}"));
                contradiction = Some(reason);
            }
            PrologueReading::Refused => {
                if operand_lists {
                    operand_list_refusal = Some(
                        "its lists do not name its operands up to its reference table".to_owned(),
                    );
                }
            }
        }
    }
    if let Some(reason) = contradiction {
        losses.push(F3dLossCode::FeatureCombineOperandListRefused.note(format!(
            "{}: the lists of the Combine frame name its operands and {reason}; no prologue reads it, so the Combine stays native",
            scope.id
        )));
    }
    Ok(None)
}

/// Whether the standard prologue reads the fixed fields and the keep-tools
/// Boolean of an operand-list frame at `start`.
fn standard_fields_read(bytes: &[u8], start: usize) -> bool {
    standard_prologue(bytes, start)
        .is_some_and(|prologue| matches!(bytes.get(prologue.keep_tools_offset), Some(0 | 1)))
}

/// The fixed fields of one prologue reading.
struct CombinePrologue {
    form: DesignCombineForm,
    operation_offset: usize,
    keep_tools_offset: usize,
    lists: Option<OperandLists>,
}

/// Where the operand lists of an operand-list prologue start, and the fields
/// that its lists settle.
struct OperandLists {
    tool_count_offset: usize,
    /// The operation-identity value of each operation entry.
    entry_identities: Vec<Option<u64>>,
    companions: Vec<u32>,
    new_component: u8,
}

/// The result of reading a frame in one prologue.
enum PrologueReading {
    Operation(Box<DesignCombineOperation>, UnconfirmedConsumption),
    /// The lists name the scope's operands, and a field contradicts the
    /// prologue or cannot be checked, for the stated reason.
    Contradicted(&'static str),
    Refused,
}

/// The prologue readings to try in order. The lists of an operand-list
/// reading decide whether the frame stores that prologue.
fn combine_prologues(
    bytes: &[u8],
    start: usize,
    scope: &DesignParameterScope,
) -> Vec<CombinePrologue> {
    let compact = parameter_scope_payload_length(scope) == Some(314);
    let extended_reference = scope.canonical_name_frame_length() == Some(363);
    if compact && scope.combine_named_tail().is_none() {
        return compact_prologue(bytes, start).into_iter().collect();
    }
    if extended_reference && scope.combine_named_tail().is_none() {
        return extended_reference_prologue(bytes, start)
            .into_iter()
            .collect();
    }
    let mut prologues = usize::try_from(scope.reference_count_offset())
        .ok()
        .and_then(|table_at| bytes.get(..table_at))
        .and_then(|prologue| operand_list_prologue(prologue, start))
        .into_iter()
        .collect::<Vec<_>>();
    prologues.extend(standard_prologue(bytes, start));
    prologues
}

fn compact_prologue(bytes: &[u8], start: usize) -> Option<CombinePrologue> {
    if bytes.get(start + combine_compact::ZERO_RUN_10..start + combine_compact::OPERATION)?
        != [0; 10]
        || bytes
            .get(start + combine_compact::ZERO_RUN_3..start + combine_compact::REFERENCE_FORM)?
            != [0; 3]
        || bytes
            .get(start + combine_compact::REFERENCE_FORM..start + combine_compact::CONSTANT_ONE)?
            != [1, 0]
        || View::u32_le_at(bytes, start + combine_compact::CONSTANT_ONE) != Some(1)
        || bytes.get(start + combine_compact::REFERENCE_MARKER) != Some(&1)
        || View::u64_le_at(bytes, start + combine_compact::REFERENCE_VALUE) == Some(0)
        || bytes.get(start + combine_compact::REFERENCE_TAIL..start + combine_compact::LEN)?
            != [0; 2]
    {
        return None;
    }
    Some(CombinePrologue {
        form: DesignCombineForm::Compact,
        operation_offset: start + combine_compact::OPERATION,
        keep_tools_offset: start + combine_compact::KEEP_TOOLS,
        lists: None,
    })
}

fn extended_reference_prologue(bytes: &[u8], start: usize) -> Option<CombinePrologue> {
    let mut reference_at = start.checked_add(combine_extended::REFERENCE_MARKER)?;
    let reference = take_reference(bytes, &mut reference_at)?;
    if bytes.get(start + combine_extended::ZERO_RUN_18..start + combine_extended::FORM_MARKER)?
        != [0; 18]
        || bytes.get(start + combine_extended::FORM_MARKER) != Some(&1)
        || reference.local().is_none_or(|(target, _)| target == 0)
        || reference_at != start.checked_add(combine_extended::LEN)?
    {
        return None;
    }
    Some(CombinePrologue {
        form: DesignCombineForm::ExtendedReference,
        operation_offset: start + combine_extended::OPERATION,
        keep_tools_offset: start + combine_extended::KEEP_TOOLS,
        lists: None,
    })
}

/// Read the fixed fields of an operand-list prologue from `prologue`, the
/// stream bytes up to the scope's reference table.
fn operand_list_prologue(prologue: &[u8], start: usize) -> Option<CombinePrologue> {
    let property_block = match prologue.get(start + combine_lists::PROPERTY_PRESENCE)? {
        0 => 0,
        1 if View::u32_le_at(prologue, start + combine_lists::OPERATION)? == 0 => {
            EMPTY_PROPERTY_BLOCK_LEN
        }
        _ => return None,
    };
    if prologue.get(start + combine_lists::ZERO_RUN_9..start + combine_lists::PROPERTY_PRESENCE)?
        != [0; 9]
    {
        return None;
    }
    let mut cursor = start.checked_add(combine_lists::COMPANION_COUNT + property_block)?;
    let companion_limit = prologue.len().checked_sub(cursor)? / MARKED_REFERENCE_LEN;
    let companions = take_marked_records(prologue, &mut cursor, companion_limit)?;
    let shift = cursor.checked_sub(start.checked_add(combine_lists::KEEP_TOOLS)?)?;
    let field = |offset: usize| start.checked_add(offset)?.checked_add(shift);
    let entries = usize::try_from(View::u32_le_at(
        prologue,
        field(combine_lists::ENTRY_COUNT)?,
    )?)
    .ok()?;
    let mut cursor = field(combine_lists::REFERENCE_MARKER)?;
    if entries == 0
        || (entries > 1 && entries > prologue.len().checked_sub(cursor)? / OPERATION_ENTRY_MIN_LEN)
    {
        return None;
    }
    let mut entry_identities = Vec::new();
    for _ in 0..entries {
        match take_reference(prologue, &mut cursor)? {
            Reference::Null => {}
            Reference::Local { target, .. } if target != 0 => {}
            _ => return None,
        }
        entry_identities.push(View::u64_le_at(prologue, cursor));
        cursor = cursor.checked_add(combine_lists::TOOL_COUNT - combine_lists::STAMP)?;
    }
    Some(CombinePrologue {
        form: DesignCombineForm::OperandLists,
        operation_offset: start
            .checked_add(combine_lists::OPERATION)?
            .checked_add(property_block)?,
        keep_tools_offset: field(combine_lists::KEEP_TOOLS)?,
        lists: Some(OperandLists {
            tool_count_offset: cursor,
            entry_identities,
            companions,
            new_component: *prologue.get(field(combine_lists::NEW_COMPONENT)?)?,
        }),
    })
}

fn standard_prologue(bytes: &[u8], start: usize) -> Option<CombinePrologue> {
    if bytes.get(start + combine_standard::ZERO_RUN_9..start + combine_standard::OPERATION)?
        != [0; 9]
        || bytes.get(start + combine_standard::ZERO_FLAG) != Some(&0)
        || bytes.get(start + combine_standard::ZERO_RUN_7..start + combine_standard::LEN)? != [0; 7]
    {
        return None;
    }
    Some(CombinePrologue {
        form: DesignCombineForm::Standard,
        operation_offset: start + combine_standard::OPERATION,
        keep_tools_offset: start + combine_standard::KEEP_TOOLS,
        lists: None,
    })
}

fn combine_operation_with(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    (stream_types, list_form): (&crate::design::decode::meta::StreamTypes<'_>, ListForm),
    prologue: CombinePrologue,
) -> Result<PrologueReading, CodecError> {
    let CombinePrologue {
        form,
        operation_offset,
        keep_tools_offset,
        lists,
    } = prologue;
    (|| {
        let first_operation_code = u32::from(form != DesignCombineForm::OperandLists);
        let operation = match View::u32_le_at(bytes, operation_offset)
            .and_then(|code| code.checked_sub(first_operation_code))
        {
            Some(0) => Some(crate::records::feature::combine::BooleanKind::Join),
            Some(1) => Some(crate::records::feature::combine::BooleanKind::Cut),
            Some(2) => Some(crate::records::feature::combine::BooleanKind::Intersect),
            _ => None,
        };
        let keep_tools = match bytes.get(keep_tools_offset) {
            Some(0) => Some(false),
            Some(1) => Some(true),
            _ => None,
        };
        let mut target = None;
        let mut target_body_node = None;
        let mut target_operation = None;
        let mut tool_operations = Vec::new();
        let mut tool_identities = Vec::new();
        let mut tool_nodes = Vec::new();
        let mut first_tool = None;
        let mut additional_tools = Vec::new();
        for (operation_record_index, selection_record_index) in scope
            .reference_members()
            .values()
            .step_by(2)
            .zip(scope.reference_members().values().skip(1).step_by(2))
        {
            let [operation_at, operation_end] = records.offsets(*operation_record_index) else {
                return None;
            };
            let role = combine_operation_identity_role(
                bytes.get(*operation_at..*operation_end)?,
                *selection_record_index,
            )?;
            let [selection_at, selection_end] = records.offsets(*selection_record_index) else {
                return None;
            };
            if !contains_consecutive_guid_pair(bytes.get(*selection_at..*selection_end)?) {
                return None;
            }
            let body_nodes = (form == DesignCombineForm::OperandLists)
                .then(|| selection_body_nodes(bytes, records, *selection_at, *selection_end))
                .flatten()
                .unwrap_or_default();
            let body_node = match body_nodes[..] {
                [node] => Some(node),
                _ => None,
            };
            match role {
                CombineOperandRole::Target => {
                    if target.replace(*selection_record_index).is_some() {
                        return None;
                    }
                    target_body_node = body_node;
                    target_operation = Some(*operation_record_index);
                }
                CombineOperandRole::Tool { identity } => {
                    tool_operations.push(*operation_record_index);
                    tool_identities.push(identity);
                    if body_nodes.is_empty() {
                        tool_nodes.push(None);
                    }
                    tool_nodes.extend(body_nodes.iter().map(|node| Some(node.record_index)));
                    let additional = first_tool.is_some();
                    let external_selector = match exact_combine_external_body_identity(
                        bytes,
                        *selection_at,
                        *selection_end,
                        scope.record_index,
                        *selection_record_index,
                    ) {
                        Ok(identity) => identity,
                        Err(error) => return Some(Err(error)),
                    };
                    let (external_identity, legacy_external_identity) = match external_selector {
                        Some(CombineExternalSelector::Linked(identity)) => (Some(identity), None),
                        Some(CombineExternalSelector::Legacy(identity)) => (None, Some(identity)),
                        None => (None, None),
                    };
                    let selection = DesignCombineBodySelection {
                        record_index: *selection_record_index,
                        external_identity,
                        legacy_external_identity,
                        body_node,
                    };
                    if additional {
                        additional_tools.push(selection);
                    } else {
                        first_tool = Some(selection);
                    }
                }
            }
        }
        let target = target?;
        let tools = combine::DesignCombineTools {
            first: first_tool?,
            additional: additional_tools,
        };
        let mut destination = DesignCombineDestination::default();
        let mut body_lists = (Vec::new(), Vec::new());
        let (operation, keep_tools, unconfirmed) = match &lists {
            None => (operation?, keep_tools?, UnconfirmedConsumption::default()),
            Some(lists) => {
                let table_at = usize::try_from(scope.reference_count_offset()).ok()?;
                let stored = stored_operand_lists(
                    bytes.get(..table_at)?,
                    (lists, list_form),
                    scope.reference_members().len(),
                    &tool_operations,
                    target_operation?,
                )?;
                let Some(operation) = operation else {
                    return Some(Ok(PrologueReading::Contradicted(
                        "its operation is not 0, 1 or 2",
                    )));
                };
                let Some(keep_tools) = keep_tools else {
                    return Some(Ok(PrologueReading::Contradicted(
                        "its keep-tools byte is not a Boolean",
                    )));
                };
                if let Err(reason) = operand_list_fields_hold(
                    (bytes, records, stream_types),
                    lists,
                    &stored,
                    keep_tools,
                    (scope.record_index, tool_nodes.as_slice()),
                    list_form.guid_tail,
                ) {
                    return Some(Ok(PrologueReading::Contradicted(reason)));
                }
                let ([_, created, consumed] | [created, consumed]) = &stored.middle[..] else {
                    return None;
                };
                let mut unconfirmed = unconfirmed_consumption(
                    bytes,
                    records,
                    &lists.companions,
                    (stored.guid, list_form.guid_tail),
                    (&tools, consumed.as_slice()),
                );
                unconfirmed.entries_unmatched =
                    !entries_name_tools(&lists.entry_identities, &tool_identities);
                unconfirmed.middle_list_assumed = list_form.middle == MiddleLists::Unstated
                    && stored.middle.len() == 2
                    && lists.companions.is_empty();
                if lists.new_component == 1 {
                    destination = DesignCombineDestination::NewComponent {
                        browser_node_record_index: created.first().copied(),
                    };
                }
                body_lists = (created.clone(), consumed.clone());
                (operation, keep_tools, unconfirmed)
            }
        };
        Some(Ok(PrologueReading::Operation(
            Box::new(DesignCombineOperation {
                form,
                operation,
                operation_offset: u64::try_from(operation_offset).ok()?,
                keep_tools,
                keep_tools_offset: u64::try_from(keep_tools_offset).ok()?,
                target_record_index: target,
                target_body_node,
                tools,
                destination,
                created_body_nodes: body_lists.0,
                consumed_body_nodes: body_lists.1,
            }),
            unconfirmed,
        )))
    })()
    .unwrap_or(Ok(PrologueReading::Refused))
}

/// The lists between the tool list and the target list of an operand-list
/// prologue, and the counted GUID of the `Combine` scope.
struct StoredOperandLists<'a> {
    middle: Vec<Vec<u32>>,
    guid: &'a [u8],
}

/// Whether `entries` holds one operation entry, or one entry for each distinct
/// operation-identity value of the tools.
fn entries_name_tools(entries: &[Option<u64>], tools: &[u64]) -> bool {
    let mut stored = HashSet::new();
    entries.len() == 1
        || (entries.iter().all(|entry| stored.insert(*entry))
            && stored == tools.iter().map(|tool| Some(*tool)).collect())
}

/// Read the lists of an operand-list prologue when they name
/// `tool_operations` and `target_operation` and end at the reference table.
///
/// `prologue` holds the stream bytes up to the reference table.
fn stored_operand_lists<'a>(
    prologue: &'a [u8],
    (lists, list_form): (&OperandLists, ListForm),
    reference_count: usize,
    tool_operations: &[u32],
    target_operation: u32,
) -> Option<StoredOperandLists<'a>> {
    let tail = list_form.guid_tail.zeros();
    list_form.middle.counts().iter().find_map(|&middle_count| {
        let mut cursor = lists.tool_count_offset;
        let tools = take_marked_records(prologue, &mut cursor, reference_count)?;
        let mut middle = Vec::new();
        for _ in 0..middle_count {
            let limit = prologue.len().checked_sub(cursor)? / MARKED_REFERENCE_LEN;
            middle.push(take_marked_records(prologue, &mut cursor, limit)?);
        }
        let targets = take_marked_records(prologue, &mut cursor, reference_count)?;
        let guid_at = cursor;
        let guid_end = fixed_guid_end(prologue, guid_at)?;
        let table_at = guid_end.checked_add(tail.len())?;
        if tools != tool_operations
            || targets != [target_operation]
            || prologue.get(guid_end..table_at)? != tail
            || table_at != prologue.len()
        {
            return None;
        }
        Some(StoredOperandLists {
            middle,
            guid: prologue.get(guid_at..guid_end)?,
        })
    })
}

/// Check the fields of an operand-list frame whose lists name its operands.
///
/// In the three-list form the first list after the tool list is empty. The last
/// two lists name the browser nodes that the `Combine` scope creates and the
/// consumed tool nodes of the `Combine` component in tool order. A
/// new-component request creates at least one body, and a two-list prologue
/// with a companion can omit it. Each companion is a
/// distinct `RemoveBody` scope that stores the counted GUID of the `Combine`
/// scope and `guid_tail` before its reference table.
fn operand_list_fields_hold(
    (bytes, records, stream_types): (
        &[u8],
        &IndexedRecordOffsets,
        &crate::design::decode::meta::StreamTypes<'_>,
    ),
    lists: &OperandLists,
    stored: &StoredOperandLists<'_>,
    keep_tools: bool,
    (scope_record_index, tool_nodes): (u32, &[Option<u32>]),
    guid_tail: GuidTail,
) -> Result<(), &'static str> {
    if lists.new_component > 1 {
        return Err("its new-component byte is not a Boolean");
    }
    let has_companion = !lists.companions.is_empty();
    let lists_hold = |created: &[u32], consumed: &[u32]| {
        (lists.new_component == 0 || !created.is_empty())
            && created_list_holds(bytes, records, created, scope_record_index)
            && consumed_list_holds(consumed, keep_tools, has_companion, tool_nodes)
    };
    let middle_holds = match &stored.middle[..] {
        [first, created, consumed] => first.is_empty() && lists_hold(created, consumed),
        [created, consumed] => {
            lists_hold(created, consumed)
                || (has_companion && created.is_empty() && consumed.is_empty())
        }
        _ => false,
    };
    if has_companion && keep_tools {
        return Err("it keeps its tools beside a companion");
    }
    if !middle_holds {
        return Err(
            "its lists between the tool list and the target list do not match its keep-tools, companion and new-component fields",
        );
    }
    let mut companions = HashSet::new();
    for record_index in &lists.companions {
        if !companions.insert(*record_index) {
            return Err("a companion repeats");
        }
        if !stream_types
            .get(&u64::from(*record_index))
            .is_some_and(|(type_guid, _)| type_guid.eq_ignore_ascii_case(REMOVE_BODY_TYPE_GUID))
        {
            return Err("a companion is not registered as a RemoveBody scope");
        }
        let [at, end] = records.offsets(*record_index) else {
            return Err("a companion record is not one primary and one paired header");
        };
        if bytes
            .get(*at..*end)
            .is_none_or(|record| tables_after_guid(record, stored.guid, guid_tail).is_empty())
        {
            return Err(
                "a companion record does not store the Combine's counted GUID and its zero bytes before a reference table",
            );
        }
    }
    Ok(())
}

/// Whether `created` names distinct browser nodes and every readable node
/// names the `Combine` scope as its creating scope.
fn created_list_holds(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    created: &[u32],
    scope_record_index: u32,
) -> bool {
    distinct(created)
        && created.iter().all(|record_index| {
            browser_node(bytes, records, *record_index)
                .is_none_or(|node| node.creating_scope_record_index == scope_record_index)
        })
}

/// Whether `consumed` names distinct tool nodes in tool order: none when the
/// tools are kept, every tool body without a companion, and fewer than every
/// tool body beside a companion. Tools that name one browser node are one
/// tool body.
fn consumed_list_holds(
    consumed: &[u32],
    keep_tools: bool,
    has_companion: bool,
    tool_nodes: &[Option<u32>],
) -> bool {
    if keep_tools {
        return consumed.is_empty();
    }
    let nodes = tool_nodes
        .iter()
        .copied()
        .collect::<Option<Vec<_>>>()
        .map(|nodes| {
            let mut seen = HashSet::new();
            nodes
                .into_iter()
                .filter(|node| seen.insert(*node))
                .collect::<Vec<_>>()
        });
    let tool_bodies = nodes.as_ref().map_or(tool_nodes.len(), Vec::len);
    if !distinct(consumed)
        || consumed.len() > tool_bodies
        || (consumed.len() == tool_bodies) == has_companion
    {
        return false;
    }
    let Some(nodes) = nodes else {
        return true;
    };
    let mut remaining = nodes.iter();
    consumed
        .iter()
        .all(|entry| remaining.any(|node| node == entry))
}

fn distinct(records: &[u32]) -> bool {
    let mut seen = HashSet::new();
    records.iter().all(|record| seen.insert(*record))
}

/// The nonempty reference tables of marked references that `record` stores
/// after `guid` and `guid_tail`.
fn tables_after_guid(record: &[u8], guid: &[u8], guid_tail: GuidTail) -> Vec<Vec<u32>> {
    let zeros = guid_tail.zeros();
    let Some(tail) = guid.len().checked_add(zeros.len()) else {
        return Vec::new();
    };
    record
        .windows(tail)
        .enumerate()
        .filter(|(_, window)| window.starts_with(guid) && window.ends_with(zeros))
        .filter_map(|(at, _)| {
            let mut cursor = at.checked_add(tail)?;
            let remaining = record.len().checked_sub(cursor)?;
            take_marked_records(record, &mut cursor, remaining / MARKED_REFERENCE_LEN)
                .filter(|table| !table.is_empty())
        })
        .collect()
}

/// Tool selections whose removal the companions of a Combine do not
/// confirm, and companion body selections that name no tool.
#[derive(Default)]
struct UnconfirmedConsumption {
    tools: Vec<u32>,
    companion_selections: Vec<u32>,
    middle_list_assumed: bool,
    /// The operation entries do not name each operation of the tools once.
    entries_unmatched: bool,
}

impl UnconfirmedConsumption {
    fn detail(&self) -> Option<String> {
        let list = |records: &[u32]| {
            records
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        };
        match (&self.tools[..], &self.companion_selections[..]) {
            ([], []) => None,
            (tools, []) => Some(format!(
                "no companion body selection confirms tool selections {}",
                list(tools)
            )),
            ([], extra) => Some(format!(
                "companion body selections {} name no tool",
                list(extra)
            )),
            (tools, extra) => Some(format!(
                "no companion body selection confirms tool selections {}, and companion body selections {} name no tool",
                list(tools),
                list(extra)
            )),
        }
    }
}

/// Compare the browser nodes of the tools that `consumed` omits with the
/// browser nodes that the body selections of the companion scopes name.
fn unconfirmed_consumption(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    companions: &[u32],
    guid: (&[u8], GuidTail),
    (tools, consumed): (&combine::DesignCombineTools, &[u32]),
) -> UnconfirmedConsumption {
    if companions.is_empty() {
        return UnconfirmedConsumption::default();
    }
    let Some(removed) = companion_body_nodes(bytes, records, companions, guid) else {
        return UnconfirmedConsumption {
            tools: tools
                .iter()
                .filter(|tool| {
                    tool.body_node
                        .is_none_or(|node| !consumed.contains(&node.record_index))
                })
                .map(|tool| tool.record_index)
                .collect(),
            ..Default::default()
        };
    };
    let tool_nodes: HashSet<u32> = tools
        .iter()
        .filter_map(|tool| tool.body_node.as_ref().map(|node| node.record_index))
        .collect();
    let removed_nodes: HashSet<u32> = removed.iter().map(|(_, node)| *node).collect();
    UnconfirmedConsumption {
        tools: tools
            .iter()
            .filter(|tool| {
                tool.body_node.as_ref().is_none_or(|node| {
                    !consumed.contains(&node.record_index)
                        && !removed_nodes.contains(&node.record_index)
                })
            })
            .map(|tool| tool.record_index)
            .collect(),
        companion_selections: removed
            .iter()
            .filter(|(_, node)| !tool_nodes.contains(node))
            .map(|(selection, _)| *selection)
            .collect(),
        ..Default::default()
    }
}

/// Each body selection of the companion scopes with the browser node it
/// names, or `None` when a companion has no single reference table after the
/// Combine's GUID, names no body selection, or has a selection without one
/// browser node.
fn companion_body_nodes(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    companions: &[u32],
    (guid, guid_tail): (&[u8], GuidTail),
) -> Option<Vec<(u32, u32)>> {
    let mut removed = Vec::new();
    for companion in companions {
        let [at, end] = records.offsets(*companion) else {
            return None;
        };
        let [table] = &tables_after_guid(bytes.get(*at..*end)?, guid, guid_tail)[..] else {
            return None;
        };
        let before = removed.len();
        for entry in table {
            let [entry_at, entry_end] = records.offsets(*entry) else {
                return None;
            };
            if !contains_consecutive_guid_pair(bytes.get(*entry_at..*entry_end)?) {
                continue;
            }
            let nodes = selection_body_nodes(bytes, records, *entry_at, *entry_end)?;
            if nodes.is_empty() {
                return None;
            }
            removed.extend(nodes.iter().map(|node| (*entry, node.record_index)));
        }
        if removed.len() == before {
            return None;
        }
    }
    Some(removed)
}

/// Read the browser nodes that the body selection from `start` to `end` names.
fn selection_body_nodes(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    start: usize,
    end: usize,
) -> Option<Vec<DesignCombineBodyNode>> {
    let list_limit = end.checked_sub(start)? / MARKED_REFERENCE_LEN;
    if bytes.get(start + combine_selection::ZERO_RUN_10..start + combine_selection::CLAUSE_COUNT)?
        != [0; 10]
    {
        return None;
    }
    let clause_count = usize::try_from(View::u32_le_at(
        bytes,
        start + combine_selection::CLAUSE_COUNT,
    )?)
    .ok()?;
    let mut cursor = start
        .checked_add(combine_selection::CLAUSE_COUNT + 4)?
        .checked_add(clause_count.checked_mul(COMBINE_CLAUSE_LEN)?)?;
    take_reference(bytes, &mut cursor)?.local()?;
    if View::u32_le_at(bytes, cursor)? != 1 {
        return None;
    }
    cursor = fixed_guid_end(bytes, cursor.checked_add(4)?)?;
    cursor = fixed_guid_end(bytes, cursor)?;
    if View::u32_le_at(bytes, cursor)? != 2
        || !matches!(View::u32_le_at(bytes, cursor.checked_add(4)?)?, 0 | 1)
    {
        return None;
    }
    cursor = cursor.checked_add(8)?;
    take_marked_records(bytes, &mut cursor, list_limit)?;
    take_marked_records(bytes, &mut cursor, list_limit)?
        .into_iter()
        .map(|record_index| browser_node(bytes, records, record_index))
        .collect()
}

/// Read the browser node at `record_index`.
fn browser_node(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_index: u32,
) -> Option<DesignCombineBodyNode> {
    let [node_at, node_end] = records.offsets(record_index) else {
        return None;
    };
    if bytes
        .get(*node_at + combine_node::ZERO_RUN_10..*node_at + combine_node::GUID_CODE_UNIT_COUNT)?
        != [0; 10]
    {
        return None;
    }
    let guid_end = fixed_guid_end(bytes, *node_at + combine_node::GUID_CODE_UNIT_COUNT)?;
    let mut cursor = guid_end.checked_add(2)?;
    if !matches!(bytes.get(guid_end..cursor)?, [0 | 1, 0 | 1]) {
        return None;
    }
    let body_entity_suffix = u32::try_from(take_reference(bytes, &mut cursor)?.local()?.0).ok()?;
    let creating_scope_record_index =
        u32::try_from(take_reference(bytes, &mut cursor)?.local()?.0).ok()?;
    if cursor != *node_end {
        return None;
    }
    Some(DesignCombineBodyNode {
        record_index,
        body_entity_suffix,
        creating_scope_record_index,
    })
}

fn take_marked_records(bytes: &[u8], cursor: &mut usize, limit: usize) -> Option<Vec<u32>> {
    let count = usize::try_from(View::u32_le_at(bytes, *cursor)?).ok()?;
    if count > limit {
        return None;
    }
    *cursor = cursor.checked_add(4)?;
    let mut records = Vec::new();
    for _ in 0..count {
        let (target, _) = take_reference(bytes, cursor)?.local()?;
        records.push(u32::try_from(target).ok().filter(|target| *target != 0)?);
    }
    Some(records)
}

pub(super) struct ExternalReferenceIdentity {
    pub(super) target: u64,
    pub(super) target_offset: u64,
    pub(super) segment: u32,
    pub(super) segment_offset: u64,
    pub(super) asset_id: DesignRelaxedGuidText,
    pub(super) asset_id_offset: u64,
    pub(super) link_name: String,
    pub(super) link_name_offset: u64,
    pub(super) version: Option<combine::DesignExternalVersion>,
}

pub(super) fn take_external_reference_identity(
    bytes: &[u8],
    cursor: &mut usize,
) -> Result<Option<ExternalReferenceIdentity>, CodecError> {
    (|| {
        if bytes.get(*cursor) != Some(&1) {
            return None;
        }
        let target_at = cursor.checked_add(1)?;
        let target = View::u64_le_at(bytes, target_at)?;
        if target == 0 || bytes.get(target_at.checked_add(8)?) != Some(&1) {
            return None;
        }
        let segment_at = target_at.checked_add(9)?;
        let segment = View::u32_le_at(bytes, segment_at)?;
        let asset_at = segment_at.checked_add(4)?;
        let (asset_id, after_asset_id) = lp_utf16_bounded(bytes, asset_at, 1..=256)?;
        let asset_id = DesignRelaxedGuidText::try_from(asset_id).ok()?;
        if bytes.get(after_asset_id) != Some(&0) {
            return None;
        }
        let link_name_at = after_asset_id.checked_add(1)?;
        let (link_name, after_link_name) = lp_utf16_bounded(bytes, link_name_at, 1..=256)?;
        let (version, end) = match bytes.get(after_link_name)? {
            0 => (None, after_link_name.checked_add(1)?),
            1 => {
                let property_key_at = after_link_name.checked_add(1)?;
                let (property_key, after_property_key) =
                    lp_utf16_bounded(bytes, property_key_at, 1..=256)?;
                let version_urn_at = after_property_key;
                let (version_urn, end) = lp_utf16_bounded(bytes, version_urn_at, 1..=256)?;
                let property_key = DesignRelaxedGuidText::try_from(property_key).ok()?;
                (
                    Some(combine::DesignExternalVersion {
                        property_key: Located {
                            value: property_key,
                            offset: u64::try_from(property_key_at.checked_add(4)?).ok()?,
                        },
                        version_urn: Located {
                            value: version_urn,
                            offset: u64::try_from(version_urn_at.checked_add(4)?).ok()?,
                        },
                    }),
                    end,
                )
            }
            _ => return None,
        };
        *cursor = end;
        Some(Ok(ExternalReferenceIdentity {
            target,
            target_offset: u64::try_from(target_at).ok()?,
            segment,
            segment_offset: u64::try_from(segment_at).ok()?,
            asset_id,
            asset_id_offset: u64::try_from(asset_at.checked_add(4)?).ok()?,
            link_name,
            link_name_offset: u64::try_from(link_name_at.checked_add(4)?).ok()?,
            version,
        }))
    })()
    .transpose()
}

/// The part of an external selector record between its zero run and its
/// cross-document reference.
pub(super) struct ExternalSelectorHead {
    pub(super) asset_id: Located<DesignRelaxedGuidText>,
    pub(super) context_id: Located<DesignRelaxedGuidText>,
    pub(super) occurrence: Located<u64>,
}

/// Read the head of an external selector whose nested reference names
/// `nested_record_index`.
pub(super) fn take_external_selector_head(
    bytes: &[u8],
    cursor: &mut usize,
    nested_record_index: u32,
) -> Option<ExternalSelectorHead> {
    fn take_u32s<const N: usize>(bytes: &[u8], cursor: &mut usize) -> Option<[u32; N]> {
        let mut values = [0; N];
        for value in &mut values {
            *value = View::u32_le_at(bytes, *cursor)?;
            *cursor = cursor.checked_add(4)?;
        }
        Some(values)
    }
    fn take_guid(
        bytes: &[u8],
        cursor: &mut usize,
        braces: bool,
    ) -> Option<Located<DesignRelaxedGuidText>> {
        let units_at = cursor.checked_add(4)?;
        let (text, end) = lp_utf16_bounded(bytes, *cursor, 36..=if braces { 38 } else { 36 })?;
        let (guid, at) = unbraced_guid(text, units_at)?;
        if guid.len() != 36 {
            return None;
        }
        *cursor = end;
        Some(Located {
            value: DesignRelaxedGuidText::try_from(guid).ok()?,
            offset: u64::try_from(at).ok()?,
        })
    }
    let (nested, _) = take_reference(bytes, cursor)?.local()?;
    if nested != u64::from(nested_record_index) || take_u32s(bytes, cursor)? != [1] {
        return None;
    }
    let asset_id = take_guid(bytes, cursor, false)?;
    let context_id = take_guid(bytes, cursor, true)?;
    if take_u32s(bytes, cursor)? != [2, 0, 1] {
        return None;
    }
    let occurrence_at = cursor.checked_add(1)?;
    let (occurrence, _) = take_reference(bytes, cursor)?.local()?;
    if occurrence == 0 || take_u32s(bytes, cursor)? != [1] {
        return None;
    }
    Some(ExternalSelectorHead {
        asset_id,
        context_id,
        occurrence: Located {
            value: occurrence,
            offset: u64::try_from(occurrence_at).ok()?,
        },
    })
}

/// The external body identity of a cross-document `Combine` tool selector.
#[derive(Debug)]
pub(super) enum CombineExternalSelector {
    Linked(DesignCombineExternalBodyIdentity),
    Legacy(DesignCombineLegacyExternalBodyIdentity),
}

pub(super) fn exact_combine_external_body_identity(
    bytes: &[u8],
    start: usize,
    paired_at: usize,
    scope_record_index: u32,
    record_index: u32,
) -> Result<Option<CombineExternalSelector>, CodecError> {
    (|| {
        if bytes.get(
            start + combine_external::ZERO_RUN_14
                ..start + combine_external::NESTED_REFERENCE_MARKER,
        )? != [0; 14]
        {
            return None;
        }
        let mut cursor = start.checked_add(combine_external::NESTED_REFERENCE_MARKER)?;
        let head = take_external_selector_head(bytes, &mut cursor, record_index.checked_add(3)?)?;
        if let Some((browser_node, source_occurrence, tail_values, tail_value_offsets)) =
            legacy_external_body_reference(
                bytes,
                cursor,
                paired_at,
                scope_record_index,
                record_index,
            )
        {
            return Some(Ok(CombineExternalSelector::Legacy(
                DesignCombineLegacyExternalBodyIdentity {
                    selector_asset_id: head.asset_id.value,
                    selector_asset_id_offset: head.asset_id.offset,
                    selector_context_id: head.context_id.value,
                    selector_context_id_offset: head.context_id.offset,
                    occurrence_reference: head.occurrence.value,
                    occurrence_reference_offset: head.occurrence.offset,
                    browser_node_entity: browser_node.0,
                    browser_node_entity_offset: browser_node.1,
                    source_occurrence_identity: source_occurrence.0,
                    source_occurrence_identity_offset: source_occurrence.1,
                    tail_values,
                    tail_value_offsets,
                },
            )));
        }
        let external = match take_external_reference_identity(bytes, &mut cursor) {
            Ok(Some(value)) => value,
            Ok(None) => return None,
            Err(error) => return Some(Err(error)),
        };
        let tail_at = cursor;
        if View::u32_le_at(bytes, tail_at.checked_add(combine_tail::CONSTANT_NINE)?)? != 9
            || View::u16_le_at(bytes, tail_at.checked_add(combine_tail::CONSTANT_TWO)?)? != 2
        {
            return None;
        }
        let first_tail_value_at = tail_at.checked_add(combine_tail::SELECTION_PAYLOAD_STAMP)?;
        let first_tail_value = View::u64_le_at(bytes, first_tail_value_at)?;
        let second_tail_value_at = tail_at.checked_add(combine_tail::EVALUATION_SCALAR)?;
        let evaluation_scalar = View::f64_le_at(bytes, second_tail_value_at)?;
        if !evaluation_scalar.is_finite() || evaluation_scalar < 0.0 {
            return None;
        }
        let second_tail_value = View::u64_le_at(bytes, second_tail_value_at)?;
        cursor = tail_at.checked_add(combine_tail::NESTED_TWO_REFERENCE)?;
        let take_local = |cursor: &mut usize, expected| {
            let reference = take_reference(bytes, cursor)?;
            (reference.local()?.0 == u64::from(expected)).then_some(())
        };
        take_local(&mut cursor, record_index.checked_add(2)?)?;
        if bytes.get(cursor..cursor.checked_add(2)?)? != [0; 2] {
            return None;
        }
        cursor = cursor.checked_add(2)?;
        take_local(&mut cursor, record_index.checked_add(1)?)?;
        if bytes.get(cursor) != Some(&0) {
            return None;
        }
        cursor = cursor.checked_add(1)?;
        take_local(&mut cursor, scope_record_index)?;
        if cursor != paired_at {
            return None;
        }
        let (
            external_property_key,
            external_property_key_offset,
            external_version_urn,
            external_version_urn_offset,
        ) = match external.version {
            Some(version) => (
                Some(version.property_key.value),
                Some(version.property_key.offset),
                Some(version.version_urn.value),
                Some(version.version_urn.offset),
            ),
            None => (None, None, None, None),
        };
        DesignCombineExternalBodyIdentity::try_from(DesignCombineExternalBodyIdentityWire {
            selector_asset_id: head.asset_id.value,
            selector_asset_id_offset: head.asset_id.offset,
            selector_context_id: head.context_id.value,
            selector_context_id_offset: head.context_id.offset,
            occurrence_reference: head.occurrence.value,
            occurrence_reference_offset: head.occurrence.offset,
            external_body_reference: external.target,
            external_body_reference_offset: external.target_offset,
            external_segment: external.segment,
            external_segment_offset: external.segment_offset,
            external_asset_id: external.asset_id,
            external_asset_id_offset: external.asset_id_offset,
            external_link_name: external.link_name,
            external_link_name_offset: external.link_name_offset,
            external_property_key,
            external_property_key_offset,
            external_version_urn,
            external_version_urn_offset,
            tail_values: [first_tail_value, second_tail_value],
            tail_value_offsets: [
                u64::try_from(first_tail_value_at).ok()?,
                u64::try_from(second_tail_value_at).ok()?,
            ],
        })
        .ok()
        .map(|identity| Ok(CombineExternalSelector::Linked(identity)))
    })()
    .transpose()
}

/// Value and byte offset of one u64 selector field.
type LocatedU64 = (u64, u64);

/// The browser-node entity, source occurrence identity, raw tail values and
/// their offsets of a legacy cross-document body reference at `at` and the
/// legacy selector tail after it, when the tail closes at `paired_at`.
fn legacy_external_body_reference(
    bytes: &[u8],
    at: usize,
    paired_at: usize,
    scope_record_index: u32,
    record_index: u32,
) -> Option<(LocatedU64, LocatedU64, [u64; 2], [u64; 2])> {
    use crate::layout::combine_legacy_external_body_reference as reference;
    use crate::layout::combine_legacy_external_selector_tail as tail;

    let field = |offset: usize| at.checked_add(offset);
    if bytes.get(at) != Some(&reference::BODY_MARKER_VALUE)
        || bytes.get(field(reference::OCCURRENCE_MARKER)?)
            != Some(&reference::OCCURRENCE_MARKER_VALUE)
        || bytes.get(field(reference::CROSS_DOCUMENT_FLAG)?)
            != Some(&reference::CROSS_DOCUMENT_FLAG_VALUE)
        || bytes.get(field(reference::CLOSING_ZERO)?) != Some(&reference::CLOSING_ZERO_VALUE)
    {
        return None;
    }
    let browser_node_at = field(reference::BROWSER_NODE_ENTITY)?;
    let browser_node = View::u64_le_at(bytes, browser_node_at)?;
    let source_at = field(reference::SOURCE_OCCURRENCE_IDENTITY)?;
    let source = View::u64_le_at(bytes, source_at)?;
    let guid_at = field(reference::TYPE_GUID)?;
    let guid_text_at = guid_at.checked_add(4)?;
    let guid = bytes.get(guid_text_at..field(reference::CLOSING_ZERO)?)?;
    let type_guid = crate::records::presentation::BROWSER_NODE_TYPE_GUID;
    if browser_node == 0
        || source == 0
        || usize::try_from(View::u32_le_at(bytes, guid_at)?).ok()? != type_guid.len()
        || !guid.eq_ignore_ascii_case(type_guid.as_bytes())
    {
        return None;
    }
    let tail_at = field(reference::LEN)?;
    let tail_field = |offset: usize| tail_at.checked_add(offset);
    let epoch = View::u32_le_at(bytes, tail_field(tail::EVALUATION_EPOCH)?)?;
    if View::u32_le_at(bytes, tail_at)? != tail::CONSTANT_NINE_VALUE
        || View::u16_le_at(bytes, tail_field(tail::CONSTANT_TWO)?)? != tail::CONSTANT_TWO_VALUE
        || View::u32_le_at(bytes, tail_field(tail::REPEATED_EPOCH)?)? != epoch
    {
        return None;
    }
    let stamp_at = tail_field(tail::SELECTION_PAYLOAD_STAMP)?;
    let scalar_at = tail_field(tail::EVALUATION_SCALAR)?;
    let scalar = View::f64_le_at(bytes, scalar_at)?;
    if !scalar.is_finite() || scalar < 0.0 {
        return None;
    }
    let take_local = |cursor: &mut usize, expected: u32| {
        let reference = take_reference(bytes, cursor)?;
        (reference.local()?.0 == u64::from(expected)).then_some(())
    };
    let mut cursor = tail_field(tail::NESTED_TWO_REFERENCE)?;
    take_local(&mut cursor, record_index.checked_add(2)?)?;
    let separator = match bytes.get(cursor..)? {
        [0, 0, 1, ..] => 2,
        [1, 0, 0, 1, ..] => 3,
        _ => return None,
    };
    cursor = cursor.checked_add(separator)?;
    take_local(&mut cursor, record_index.checked_add(1)?)?;
    if bytes.get(cursor) != Some(&0) {
        return None;
    }
    cursor = cursor.checked_add(1)?;
    take_local(&mut cursor, scope_record_index)?;
    if cursor != paired_at {
        return None;
    }
    let offset = |at: usize| u64::try_from(at).ok();
    Some((
        (browser_node, offset(browser_node_at)?),
        (source, offset(source_at)?),
        [
            View::u64_le_at(bytes, stamp_at)?,
            View::u64_le_at(bytes, scalar_at)?,
        ],
        [offset(stamp_at)?, offset(scalar_at)?],
    ))
}

#[derive(Clone, Copy)]
enum CombineOperandRole {
    Target,
    Tool {
        /// The value of the tool's `DcFeatureOperationIdFlag` property.
        identity: u64,
    },
}

fn combine_operation_identity_role(
    frame: &[u8],
    selection_record_index: u32,
) -> Option<CombineOperandRole> {
    if frame.get(11..20)? != [0; 9] {
        return None;
    }
    let properties = PropertyBlock::read(frame, 20)?;
    let count_at = properties.end();
    if View::u32_le_at(frame, count_at)? != 1
        || !operation_identity_selection(frame, count_at.checked_add(4)?, selection_record_index)
    {
        return None;
    }
    match properties.find("DcFeatureOperationIdFlag") {
        Some(flag) => flag
            .value
            .unsigned()
            .map(|identity| CombineOperandRole::Tool { identity }),
        None => Some(CombineOperandRole::Target),
    }
}

fn operation_identity_selection(frame: &[u8], mut cursor: usize, selection: u32) -> bool {
    matches!(take_reference(frame, &mut cursor), Some(Reference::Local { target, .. }) if target == u64::from(selection))
}

#[cfg(test)]
mod tests;
