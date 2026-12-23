// SPDX-License-Identifier: Apache-2.0
//! Assemble field grammar for registered scope versions.

pub(super) mod separate_joint;

use super::assembly_carrier_paths::{states_carrier, valid_carrier_operands};
use super::assembly_operand_paths::{exact_assembly_operand_paths, StreamTypes};
use super::shared_frames::{exact_indexed_header_at, rigid_transform_at};
use crate::bytes::{local_reference_target, lp_ascii_filtered_view};
use crate::design::assembly::AssemblyScopeGeneration;
use crate::design::decode::joint_motion::JOINT_TYPE_GUID;
use crate::ids::native_stream;
use crate::layout::assembly_version_five_scope as five;
use crate::layout::assembly_version_four_connector_prefix as four_connector;
use crate::layout::assembly_version_four_guid_scope as four_guid;
use crate::layout::assembly_version_four_prologue as four;
use crate::layout::assembly_version_three_prefix as prefix;
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::assembly::{
    DesignAssemblyAlignment, DesignAssemblyAlignmentForm, DesignAssemblyOperandFrame,
    DesignAssemblyOperandQualifier, DesignAssemblyOwnerRun, DesignJointFrameSense,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::feature::scope_layout::{
    assemble_short_closing_previous_history_offset, assemble_short_closing_slot,
    OptionalTailReference,
};
use crate::records::identity::Located;
use crate::records::parameters::DesignParameterOwner;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;

pub(crate) const TYPE_GUID: &str = "8DFDD543-F823-43AA-BDAF-C638E023F0A0";
/// UTF-16 code units of the English family name that the span formula counts.
const ASSEMBLE_NAME_UNITS: usize = 8;
const ADDITIONAL_TAIL_TYPE_GUID: &str = "074F9459-89C2-4B7D-8AB4-DCE67AE944FE";

pub(crate) fn registered(scope: &DesignParameterScope, types: &StreamTypes<'_>) -> bool {
    scope.kind() == DesignFeatureKind::Assemble
        && types
            .get(&u64::from(scope.record_index))
            .is_some_and(|(guid, version)| {
                matches!(version, 3..=5) && guid.eq_ignore_ascii_case(TYPE_GUID)
            })
}

/// The reference slot form of the unlabeled short closing tail of `scope`:
/// the tail length gives the form, and the previous-history offset confirms it.
pub(crate) fn short_closing_slot(scope: &DesignParameterScope) -> Option<OptionalTailReference> {
    let start = scope.feature_ordinal_offset();
    let tail = usize::try_from(scope.paired_byte_offset().checked_sub(start)?).ok()?;
    let relative = assemble_short_closing_previous_history_offset(tail)?;
    (scope.previous_history_state_id_offset() == start.checked_add(u64_from_index(relative)))
        .then(|| assemble_short_closing_slot(tail))
        .flatten()
}

/// The loss for a scope of the registered `Assemble` type whose short closing
/// tail stores a reference in its slot, when the version-three grammar, which
/// checks the type of that reference, does not read the scope.
pub(crate) fn unverified_slot_reference(
    bytes: &[u8],
    scope: &DesignParameterScope,
    type_guid: Option<&str>,
    types: &StreamTypes<'_>,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    (type_guid.is_some_and(|guid| guid.eq_ignore_ascii_case(TYPE_GUID))
        && short_closing_slot(scope) == Some(OptionalTailReference::Present)
        && !(registered(scope, types) && parse(bytes, scope, types).is_some()))
    .then(|| {
        crate::loss::F3dLossCode::AssemblyTailSlotUnverified.note(format!(
            "Design Assemble scope {} at {} stores a reference in its tail slot, and the version-three grammar does not read the scope; the decoder keeps the scope without the reference.",
            scope.record_index,
            scope.byte_offset()
        ))
    })
}

/// The losses for the readings of the tail state of a joint scope that its
/// version is not known to store.
pub(crate) fn assumed_tail_state(
    bytes: &[u8],
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    use crate::loss::F3dLossCode;
    let Some(grammar) = parse(bytes, scope, types) else {
        return Vec::new();
    };
    let version = types
        .get(&u64::from(scope.record_index))
        .map(|(_, version)| *version);
    let subject = format!(
        "Design Assemble scope {} at {}",
        scope.record_index,
        scope.byte_offset()
    );
    let settled = grammar.tail_state == [1, 0]
        && matches!(
            (version, grammar.state),
            (Some(3 | 5), [1, 1, 0]) | (Some(3), [0, 1, 0])
        );
    let suppression = (grammar.suppressed() && !settled).then(|| {
        F3dLossCode::AssemblyJointSuppressionAssumed.note(format!(
            "{subject} stores the state bytes {:?} and the no-result and rolled-back flags {:?}; its joint is assumed suppressed, as a feature of another kind with a set state byte 0 or 1 is.",
            grammar.state,
            grammar.tail_state
        ))
    });
    let marker = (grammar.tail_marker == Some(0)).then(|| {
        F3dLossCode::AssemblyTailMarkerAssumed.note(format!(
            "{subject} stores 0 in place of the marker 1 before its no-result and rolled-back flags {:?}; the flags are assumed at the places that follow the marker.",
            grammar.tail_state
        ))
    });
    let paths = (version == Some(5) && grammar.tail_state == [1, 0] && !grammar.suppressed())
        .then(|| {
            F3dLossCode::AssemblyNoResultPathsAssumed.note(format!(
                "{subject} stores the no-result flag and no suppression; its occurrence paths are assumed to name the operands of its connectors."
            ))
        });
    suppression.into_iter().chain(marker).chain(paths).collect()
}

/// The losses for the occurrence paths that the fixed layout of a version-3
/// scope gives where the version-three grammar withholds them: the scope names
/// a joint record that is not the record before it, or its flags state no
/// current result.
pub(super) fn assumed_operand_paths(
    bytes: &[u8],
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    use crate::loss::F3dLossCode;
    let Some(grammar) = parse(bytes, scope, types) else {
        return Vec::new();
    };
    let subject = format!(
        "Design Assemble scope {} at {}",
        scope.record_index,
        scope.byte_offset()
    );
    let motion = (!grammar.names_adjacent_joint(scope)).then(|| {
        F3dLossCode::AssemblyMotionBindingAssumed.note(format!(
            "{subject} names joint record {}, which is not the record before it; its joint uses adjacent decoded motion when available and otherwise a fixed relation; the scope-to-motion binding is assumed.",
            grammar.joint
        ))
    });
    let paths = (!grammar.paths_name_operands(3)).then(|| {
        F3dLossCode::AssemblyNoResultPathsAssumed.note(format!(
            "{subject} stores the no-result and rolled-back flags {:?}; its occurrence paths are assumed to name the operands of its connectors.",
            grammar.tail_state
        ))
    });
    motion.into_iter().chain(paths).collect()
}

/// The loss for a version-3 scope that keeps the reading of the fixed layout
/// of its span or class pair, because the version-three grammar gives no
/// alignment that holds with the operands of that layout.
pub(super) fn unread_scope_grammar(
    scope: &DesignParameterScope,
) -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::F3dLossCode::AssemblyScopeGrammarUnread.note(format!(
        "Design Assemble scope {} at {} has type version 3, and the version-three grammar gives no alignment that holds with its operands; it keeps the values of the fixed layout of its span or class pair, and the joint reference and the tail flags are not read.",
        scope.record_index,
        scope.byte_offset()
    ))
}

/// Whether the wrapper of an operand path of `alignment` skips an index.
pub(super) fn has_wrapper_gap(
    scope: &DesignParameterScope,
    alignment: &DesignAssemblyAlignment,
    types: &StreamTypes<'_>,
) -> bool {
    alignment.operand_path_refs().is_some_and(|paths| {
        paths
            .into_iter()
            .any(|path| crate::design::assembly::path_has_wrapper_gap(scope, path, types))
    })
}

/// Whether `paths_place_occurrences` can hold for `alignment`: a fixed layout
/// of the version-3 `scope` states operand frames, and no path skips the index
/// of its wrapper.
fn fixed_layout_states_operands(
    scope: &DesignParameterScope,
    alignment: &DesignAssemblyAlignment,
    types: &StreamTypes<'_>,
) -> bool {
    version(scope, types) == Some(3)
        && matches!(
            &alignment.form,
            Some(DesignAssemblyAlignmentForm::Qualified(operands))
                if !operands.iter().any(|operand| matches!(
                    operand.qualifier,
                    DesignAssemblyOperandQualifier::AxialTarget { .. }
                ))
        )
        && AssemblyScopeGeneration::for_scope(scope)
            .operand_frame_variant()
            .is_some()
        && !has_wrapper_gap(scope, alignment, types)
}

/// The number of additional owners before the alignment owners in local
/// order. It is not zero where the fixed layout of a version-3 scope puts its
/// placement owners first and the four alignment owners are at the ordinals of
/// that layout.
fn leading_additional_owners(
    scope: &DesignParameterScope,
    alignment: &DesignAssemblyAlignment,
    types: &StreamTypes<'_>,
    owners: &[DesignParameterOwner],
    additional: usize,
) -> usize {
    if version(scope, types) != Some(3) {
        return 0;
    }
    let bounds = additional
        .checked_add(4)
        .and_then(|count| AssemblyScopeGeneration::for_scope(scope).alignment_lane_bounds(count));
    let Some((start, end)) = bounds.filter(|(start, end)| end - start == 4) else {
        return 0;
    };
    let at_layout_ordinals = alignment
        .owners
        .iter()
        .zip(start..end)
        .all(|(lane, ordinal)| {
            owners.iter().any(|owner| {
                native_stream(owner.id()) == native_stream(&scope.id)
                    && owner.scope_record_index() == scope.record_index
                    && owner.record_index() == lane.value
                    && usize::try_from(owner.local_ordinal()) == Ok(ordinal)
            })
        });
    if at_layout_ordinals {
        start
    } else {
        0
    }
}

pub(crate) fn relation_only(
    scope: &DesignParameterScope,
    alignment: &DesignAssemblyAlignment,
    types: &StreamTypes<'_>,
) -> bool {
    let legacy_five = alignment.additional_owner_run.is_none()
        && scope.frame_length() == u64_from_index(five::LEN)
        && alignment.operand_frames().is_some_and(|frames| {
            frames
                .iter()
                .zip([
                    (five::FIRST_REFERENCE, five::FIRST_MATRIX),
                    (five::SECOND_REFERENCE, five::SECOND_MATRIX),
                ])
                .all(|(frame, (reference, matrix))| {
                    frame.reference_offset.checked_sub(scope.byte_offset())
                        == Some(u64_from_index(reference + 1))
                        && frame.transform_offset.checked_sub(scope.byte_offset())
                            == Some(u64_from_index(matrix))
                })
        });
    let version_three = types
        .get(&u64::from(scope.record_index))
        .is_some_and(|(_, version)| *version == 3);
    let places_occurrences = if version_three {
        alignment.paths_place_occurrences
    } else {
        legacy_five
    };
    registered(scope, types) && !places_occurrences
}

#[derive(Clone, Copy)]
struct VersionLayout {
    joint_versions: &'static [u32],
    prologue_zeros: usize,
    frame_zeros: usize,
    reference_width: Option<usize>,
    frame_guid: bool,
    angle_zeros: usize,
    tail_reference: bool,
    tail_marker: bool,
}

impl VersionLayout {
    fn for_scope(scope: &DesignParameterScope, types: &StreamTypes<'_>) -> Option<Self> {
        if !registered(scope, types) {
            return None;
        }
        Some(match types.get(&u64::from(scope.record_index))?.1 {
            3 => Self {
                joint_versions: &[3, 4, 5],
                prologue_zeros: 0,
                frame_zeros: 0,
                reference_width: None,
                frame_guid: false,
                angle_zeros: 0,
                tail_reference: false,
                tail_marker: false,
            },
            4 => Self {
                joint_versions: &[5],
                prologue_zeros: four::PROLOGUE_ZEROS_VALUE.len(),
                frame_zeros: four_connector::ZEROS_VALUE.len(),
                reference_width: Some(11),
                frame_guid: scope.frame_length() == u64_from_index(four_guid::LEN)
                    && scope.reference_count_offset()
                        == scope.byte_offset() + u64_from_index(four_guid::REFERENCE_COUNT),
                angle_zeros: 0,
                tail_reference: true,
                tail_marker: true,
            },
            5 => Self {
                joint_versions: &[6],
                prologue_zeros: five::ZERO_RUN_26_VALUE.len() - 2,
                frame_zeros: five::FIRST_FRAME_ZEROS_VALUE.len(),
                reference_width: Some(11),
                frame_guid: true,
                angle_zeros: five::ANGLE_ZEROS_VALUE.len(),
                tail_reference: true,
                tail_marker: true,
            },
            _ => return None,
        })
    }

    fn variants(
        scope: &DesignParameterScope,
        types: &StreamTypes<'_>,
    ) -> Option<[Option<Self>; 2]> {
        let layout = Self::for_scope(scope, types)?;
        let shorter = types
            .get(&u64::from(scope.record_index))
            .is_some_and(|(_, version)| *version == 4 && !layout.frame_guid)
            .then_some(Self {
                frame_zeros:
                    crate::layout::assembly_version_four_short_connector_prefix::ZEROS_VALUE.len(),
                ..layout
            });
        Some([Some(layout), shorter])
    }

    fn extra_span(self, stride: usize) -> usize {
        self.prologue_zeros
            + 2 * (self.frame_zeros + usize::from(self.frame_guid) * 76)
            + self.angle_zeros
            + usize::from(self.tail_reference) * stride
            + usize::from(self.tail_marker)
    }
}

fn version(scope: &DesignParameterScope, types: &StreamTypes<'_>) -> Option<u32> {
    types
        .get(&u64::from(scope.record_index))
        .map(|(_, version)| *version)
}

fn version_five(scope: &DesignParameterScope, types: &StreamTypes<'_>) -> bool {
    version(scope, types) == Some(5)
}

/// Whether a scope's joint binds its feature only after archive merge, which
/// can still refuse a joint whose occurrence path does not complete.
pub(crate) fn joint_binds_after_merge(
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
) -> bool {
    scope.assembly_alignment().is_some_and(|alignment| {
        alignment.frame_sense.is_some()
            && matches!(
                alignment.form,
                Some(DesignAssemblyAlignmentForm::Qualified(_))
            )
            && relation_only(scope, alignment, types)
    })
}

pub(crate) struct ScopeGrammar {
    pub(crate) frames: [DesignAssemblyOperandFrame; 2],
    pub(crate) owners: [u32; 4],
    additional_owner_count: Located<u32>,
    additional_owner_start: usize,
    additional_tail_reference: Option<Located<u32>>,
    tail_links: Option<DesignAssemblyOwnerRun>,
    pub(crate) locator_offsets: [usize; 2],
    pub(crate) stride: usize,
    pub(crate) facing: DesignJointFrameSense,
    pub(crate) joint: u32,
    /// The no-result flag and the rolled-back flag of the feature.
    pub(crate) tail_state: [u8; 2],
    /// The three state bytes of the feature.
    pub(crate) state: [u8; 3],
    /// The byte before the two flags, where the version stores one.
    tail_marker: Option<u8>,
}

impl ScopeGrammar {
    /// Whether state byte 0 or 1 marks the feature suppressed.
    fn suppressed(&self) -> bool {
        self.state[..2].contains(&1)
    }

    /// Whether the joint record of the scope is the record before it.
    fn names_adjacent_joint(&self, scope: &DesignParameterScope) -> bool {
        self.joint.checked_add(1) == Some(scope.record_index)
    }

    /// Whether the occurrence paths of a scope of `version` name the operands
    /// of its connectors. A suppressed feature has no current result.
    fn paths_name_operands(&self, version: u32) -> bool {
        self.tail_state == [0, 0]
            || self.tail_state == [1, 0] && (self.suppressed() || version == 5)
    }

    /// Whether the state bytes and the no-result flag are a stored form of
    /// `version`: a set state byte needs the no-result flag, state byte 2 is
    /// not set in a suppressed feature, and version 4 has no suppressed form.
    /// The marker is 1, or 0 in a version-5 scope without a set state byte.
    fn state_holds(&self, version: u32) -> bool {
        (self.state == [0; 3] || self.tail_state[0] == 1)
            && !(self.suppressed() && (self.state[2] == 1 || version == 4))
            && match self.tail_marker {
                None | Some(1) => true,
                Some(marker) => marker == 0 && version == 5 && self.state == [0; 3],
            }
    }
}

struct Fields<'a, 't> {
    view: View<'a>,
    bytes: &'a [u8],
    types: &'t StreamTypes<'t>,
    stride: usize,
    layout: VersionLayout,
}

impl Fields<'_, '_> {
    fn zero(&mut self, count: usize) -> Option<()> {
        self.view
            .take(count)?
            .iter()
            .all(|byte| *byte == 0)
            .then_some(())
    }

    fn reference(&mut self) -> Option<u32> {
        let at = self.view.position();
        let target = local_reference_target(
            self.bytes,
            at,
            self.stride == crate::bytes::TYPED_LOCAL_REFERENCE_LEN,
        )?;
        if target == 0 {
            return None;
        }
        if self.stride == crate::bytes::TYPED_LOCAL_REFERENCE_LEN {
            let (guid, _) =
                lp_ascii_filtered_view(self.bytes, at.checked_add(9)?, 36..=36, u8::is_ascii)?;
            let (expected, _) = self.types.get(&u64::from(target))?;
            if !guid.eq_ignore_ascii_case(expected) {
                return None;
            }
        }
        self.view.take(self.stride)?;
        Some(target)
    }

    fn guid(&mut self) -> Option<()> {
        let (guid, after) =
            super::super::text::fixed_relaxed_guid_text(self.bytes, self.view.position())
                .ok()??;
        if guid.as_str().len() != 36 {
            return None;
        }
        self.view.seek(after)?;
        Some(())
    }

    fn frame(&mut self) -> Option<DesignAssemblyOperandFrame> {
        let reference_offset = u64_from_index(self.view.position().checked_add(1)?);
        let reference_record_index = self.reference()?;
        self.zero(self.layout.frame_zeros)?;
        let flag_at = self.view.position();
        let identity = self.view.u8()?;
        let (transform, at) = match identity {
            0 => {
                let at = self.view.position();
                let transform = rigid_transform_at(self.bytes, at)?;
                self.view.take(128)?;
                (transform, at)
            }
            1 => (
                std::array::from_fn(|i| std::array::from_fn(|j| f64::from(u8::from(i == j))))
                    .try_into()
                    .ok()?,
                flag_at,
            ),
            _ => return None,
        };
        if self.layout.frame_guid {
            self.guid()?;
        }
        Some(DesignAssemblyOperandFrame {
            reference_record_index,
            reference_offset,
            transform,
            transform_offset: u64_from_index(at),
        })
    }
}

pub(crate) fn parse(
    bytes: &[u8],
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
) -> Option<ScopeGrammar> {
    VersionLayout::variants(scope, types)?
        .into_iter()
        .flatten()
        .find_map(|layout| parse_with_layout(bytes, scope, types, layout))
}

fn parse_with_layout(
    bytes: &[u8],
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
    layout: VersionLayout,
) -> Option<ScopeGrammar> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let end = usize::try_from(scope.paired_byte_offset()).ok()?;
    if exact_indexed_header_at(bytes, start, scope.record_index)? != scope.class_tag.as_str()
        || exact_indexed_header_at(bytes, end, scope.record_index)?
            != scope.paired_class_tag.as_str()
        || end.checked_sub(start)? != usize::try_from(scope.frame_length()).ok()?
    {
        return None;
    }
    let mut view = View::over_retained(bytes).child(start, end)?;
    view.take(crate::layout::indexed_design_record_header::LEN)?;
    if view.take(prefix::ZERO_RUN_VALUE.len())? != prefix::ZERO_RUN_VALUE {
        return None;
    }
    let expanded = view.u8()?;
    match expanded {
        0 => (),
        1 => {
            if view.take(4)? != [0; 4] {
                return None;
            }
        }
        _ => return None,
    }
    let facing = match view.u8()? {
        0 => DesignJointFrameSense::Aligned,
        1 => DesignJointFrameSense::Opposed,
        _ => return None,
    };
    if view.take(2)? != [0; 2] {
        return None;
    }
    view.take(layout.prologue_zeros)?
        .iter()
        .all(|byte| *byte == 0)
        .then_some(())?;
    let stride = if View::u32_le_at(bytes, view.position().checked_add(9)?) == Some(36) {
        crate::bytes::TYPED_LOCAL_REFERENCE_LEN
    } else {
        11
    };
    if layout.reference_width.is_some_and(|width| stride != width) {
        return None;
    }
    let mut fields = Fields {
        view,
        bytes,
        types,
        stride,
        layout,
    };
    let frames = [fields.frame()?, fields.frame()?];
    fields.zero(4)?;
    let angle = fields.reference()?;
    fields.zero(layout.angle_zeros)?;
    let owners = [
        angle,
        fields.reference()?,
        fields.reference()?,
        fields.reference()?,
    ];
    fields.zero(2)?;
    let additional_owner_count = Located {
        offset: u64_from_index(fields.view.position()),
        value: fields.view.u32_le()?,
    };
    let additional_owner_start = fields.view.position();
    fields
        .view
        .counted(u64::from(additional_owner_count.value), stride)?;
    for _ in 0..additional_owner_count.value {
        fields.reference()?;
    }
    if fields.view.u32_le()? != 2 {
        return None;
    }
    let first = fields.view.position().checked_sub(start)?;
    fields.reference()?;
    let second = fields.view.position().checked_sub(start)?;
    fields.reference()?;
    let joint = fields.reference()?;
    if !types.get(&u64::from(joint)).is_some_and(|(guid, version)| {
        guid.eq_ignore_ascii_case(JOINT_TYPE_GUID) && layout.joint_versions.contains(version)
    }) {
        return None;
    }
    fields.guid()?;
    fields.zero(3)?;
    if u64_from_index(fields.view.position()) != scope.reference_count_offset() {
        return None;
    }
    let count = fields.view.u32_le()?;
    fields.view.counted(u64::from(count), stride)?;
    if usize::try_from(count).ok()? != scope.reference_members().len() {
        return None;
    }
    for (expected, offset) in scope
        .reference_members()
        .values()
        .zip(scope.reference_members().offsets())
    {
        if u64_from_index(fields.view.position().checked_add(1)?) != *offset
            || fields.reference()? != *expected
        {
            return None;
        }
    }
    fields.view.u32_le()?;
    let name = scope.source_kind_name().encode_utf16().collect::<Vec<_>>();
    if fields.view.u32_le()? != u32::try_from(name.len()).ok()? {
        return None;
    }
    for unit in &name {
        if fields.view.u16_le()? != *unit {
            return None;
        }
    }
    if u64_from_index(fields.view.position()) != scope.feature_ordinal_offset()
        || fields.view.u32_le()? != scope.feature_ordinal.get()
    {
        return None;
    }
    // Eight zero bytes, a counted run of references (empty in most scopes) and
    // the three state bytes of the feature precede the tail reference.
    fields.zero(8)?;
    let tail_link_count = Located {
        offset: u64_from_index(fields.view.position()),
        value: fields.view.u32_le()?,
    };
    fields
        .view
        .counted(u64::from(tail_link_count.value), stride)?;
    let mut tail_link_references = Vec::new();
    for _ in 0..tail_link_count.value {
        let offset = u64_from_index(fields.view.position());
        tail_link_references.push(Located {
            value: fields.reference()?,
            offset,
        });
    }
    // The associated references name the scope itself and the record that
    // carries the second connector's frame, in that order.
    if tail_link_count.value != 0
        && (tail_link_references.len() != 2
            || tail_link_references[0].value != scope.record_index
            || tail_link_references[1].value != frames[1].reference_record_index)
    {
        return None;
    }
    let tail_links = (tail_link_count.value != 0).then_some(DesignAssemblyOwnerRun {
        count: tail_link_count,
        references: tail_link_references,
    });
    let state = [fields.view.u8()?, fields.view.u8()?, fields.view.u8()?];
    if state.iter().any(|byte| *byte > 1) {
        return None;
    }
    fields.reference()?;
    if layout.tail_reference {
        fields.reference()?;
    }
    let tail = fields.view;
    let mut candidates = 0;
    let mut tail_state = [0; 2];
    let mut tail_marker = None;
    let mut additional_tail_reference = None;
    for extra in 0..=usize::from(!layout.tail_reference) {
        for separator in 0..=usize::from(!layout.tail_reference && extra == 0) {
            fields.view = tail;
            let candidate = (|| {
                let reference = if extra == 0 {
                    None
                } else {
                    let offset = u64_from_index(fields.view.position());
                    let value = fields.reference()?;
                    if !types.get(&u64::from(value)).is_some_and(|(guid, version)| {
                        guid.eq_ignore_ascii_case(ADDITIONAL_TAIL_TYPE_GUID) && *version == 1
                    }) {
                        return None;
                    }
                    Some(Located { value, offset })
                };
                if additional_owner_count.value != 0 && !layout.tail_reference && extra == 0 {
                    return None;
                }
                fields.zero(separator)?;
                fields.view.u32_le()?;
                fields.view.u32_le()?;
                if !fields.view.f64_le()?.is_finite() {
                    return None;
                }
                fields.view.u32_le()?;
                fields.reference()?;
                let marker = if layout.tail_marker {
                    Some(fields.view.u8()?)
                } else {
                    None
                };
                let state = [fields.view.u8()?, fields.view.u8()?];
                if state.iter().any(|value| *value > 1) {
                    return None;
                }
                fields.reference()?;
                // Two zero bytes, or a closing reference to the scope itself and
                // one zero byte.
                let closing = if fields.view.position().checked_add(2) == Some(end) {
                    fields.zero(2)?;
                    0
                } else {
                    if fields.reference()? != scope.record_index {
                        return None;
                    }
                    fields.zero(1)?;
                    stride - 1
                };
                let matrices = frames
                    .iter()
                    .filter(|frame| {
                        frame.transform_offset
                            == frame.reference_offset + u64_from_index(stride + layout.frame_zeros)
                    })
                    .count();
                let span = 190_usize
                    .checked_add(
                        usize::try_from(count)
                            .ok()?
                            .checked_add(12)?
                            .checked_add(usize::try_from(additional_owner_count.value).ok()?)?
                            .checked_add(usize::try_from(tail_link_count.value).ok()?)?
                            .checked_mul(stride)?,
                    )?
                    .checked_add(128 * matrices)?
                    .checked_add(4 * usize::from(expanded))?
                    .checked_add(separator)?
                    .checked_add(layout.extra_span(stride))?
                    .checked_add(extra.checked_mul(stride)?)?
                    .checked_add(2 * name.len())?
                    .checked_add(closing)?
                    .checked_sub(2 * ASSEMBLE_NAME_UNITS)?;
                (fields.view.position() == end && span == end.checked_sub(start)?)
                    .then_some((state, reference, marker))
            })();
            if let Some((state, reference, marker)) = candidate {
                candidates += 1;
                tail_state = state;
                additional_tail_reference = reference;
                tail_marker = marker;
            }
        }
    }
    let version = types.get(&u64::from(scope.record_index))?.1;
    let grammar = ScopeGrammar {
        frames,
        owners,
        additional_owner_count,
        additional_owner_start,
        additional_tail_reference,
        tail_links,
        locator_offsets: [first, second],
        stride,
        facing,
        joint,
        tail_state,
        state,
        tail_marker,
    };
    (candidates == 1 && grammar.state_holds(version)).then_some(grammar)
}

pub(super) fn alignment(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    owners: &[DesignParameterOwner],
    types: &StreamTypes<'_>,
) -> Result<Option<DesignAssemblyAlignment>, CodecError> {
    let Some(grammar) = parse(bytes, scope, types) else {
        return Ok(None);
    };
    let Some(expected_owners) = usize::try_from(grammar.additional_owner_count.value)
        .ok()
        .and_then(|count| count.checked_add(4))
    else {
        return Ok(None);
    };
    let stream = native_stream(&scope.id);
    if (grammar.additional_owner_count.value != 0 || version_five(scope, types))
        && owners
            .iter()
            .filter(|owner| {
                native_stream(owner.id()) == stream
                    && owner.scope_record_index() == scope.record_index
            })
            .count()
            != expected_owners
    {
        return Ok(None);
    }
    let mut lanes = Vec::new();
    for index in [
        grammar.owners[0],
        grammar.owners[2],
        grammar.owners[3],
        grammar.owners[1],
    ] {
        let mut matches = owners.iter().filter(|owner| {
            native_stream(owner.id()) == stream
                && owner.scope_record_index() == scope.record_index
                && owner.record_index() == index
        });
        let Some(owner) = matches.next() else {
            return Ok(None);
        };
        if matches.next().is_some() {
            return Ok(None);
        }
        lanes.push(owner);
    }
    let paths = exact_assembly_operand_paths(bytes, records, scope, types)?;
    let plain_state =
        version(scope, types).is_some_and(|version| grammar.paths_name_operands(version));
    let form = match paths {
        Some(paths) if grammar.names_adjacent_joint(scope) && plain_state => {
            DesignAssemblyAlignmentForm::qualified(
                grammar.frames,
                paths.map(|path| DesignAssemblyOperandQualifier::OccurrencePath { path }),
            )
        }
        _ => DesignAssemblyAlignmentForm::Frames {
            frames: grammar.frames,
        },
    };
    let additional_owner_run = if grammar.additional_owner_count.value == 0 {
        None
    } else {
        let count = usize::try_from(grammar.additional_owner_count.value)
            .map_err(|_| CodecError::malformed("assembly additional-owner count exceeds usize"))?;
        let mut references = ctx.alloc_filled(
            count,
            Located {
                value: 0,
                offset: 0,
            },
            "decode F3D Assemble additional-owner references",
        )?;
        for (ordinal, reference) in references.iter_mut().enumerate() {
            let at = grammar.additional_owner_start + ordinal * grammar.stride;
            let Some(value) =
                View::u64_le_at(bytes, at + 1).and_then(|value| u32::try_from(value).ok())
            else {
                return Ok(None);
            };
            *reference = Located {
                value,
                offset: u64_from_index(at),
            };
        }
        Some(DesignAssemblyOwnerRun {
            count: grammar.additional_owner_count,
            references,
        })
    };
    Ok(DesignAssemblyAlignment::try_new(
        lanes[0].evaluated_value().get(),
        [
            lanes[1].evaluated_value().get(),
            lanes[2].evaluated_value().get(),
            lanes[3].evaluated_value().get(),
        ],
        lanes
            .iter()
            .map(|owner| Located {
                value: owner.record_index(),
                offset: owner.evaluated_value_offset(),
            })
            .collect(),
        Some(form),
    )
    .map(|alignment| {
        let mut alignment = alignment.with_frame_sense(Some(grammar.facing));
        alignment.additional_owner_run = additional_owner_run;
        alignment.additional_tail_reference = grammar.additional_tail_reference;
        alignment.tail_links.clone_from(&grammar.tail_links);
        alignment
    })
    .ok()
    .filter(|alignment| valid_alignment(scope, alignment, types, owners)))
}

pub(crate) fn alignment_layout(
    scope: &DesignParameterScope,
    alignment: &DesignAssemblyAlignment,
    types: &StreamTypes<'_>,
) -> Option<([usize; 2], usize)> {
    VersionLayout::variants(scope, types)?
        .into_iter()
        .flatten()
        .find_map(|layout| alignment_layout_with_layout(scope, alignment, types, layout))
}

fn alignment_layout_with_layout(
    scope: &DesignParameterScope,
    alignment: &DesignAssemblyAlignment,
    types: &StreamTypes<'_>,
    layout: VersionLayout,
) -> Option<([usize; 2], usize)> {
    if !registered(scope, types) || alignment.frame_sense.is_none() {
        return None;
    }
    let frames = alignment.operand_frames()?;
    let start = scope.byte_offset();
    let first = frames[0]
        .reference_offset
        .checked_sub(start)?
        .checked_sub(1)?;
    let expanded = if first == u64_from_index(prefix::LEN + 3 + layout.prologue_zeros) {
        0
    } else if first == u64_from_index(prefix::LEN + 7 + layout.prologue_zeros) {
        1
    } else {
        return None;
    };
    let first_table = *scope.reference_members().offsets().next()?;
    let last_table = *scope.reference_members().offsets().next_back()?;
    let table_span = u64::try_from(scope.reference_members().len().checked_sub(1)?).ok()?;
    let stride = [11_usize, crate::bytes::TYPED_LOCAL_REFERENCE_LEN]
        .into_iter()
        .find(|stride| {
            scope.kind_offset().checked_sub(last_table) == Some(u64_from_index(*stride + 7))
                && last_table.checked_sub(first_table)
                    == table_span.checked_mul(u64_from_index(*stride))
        })?;
    if layout.reference_width.is_some_and(|width| stride != width) {
        return None;
    }
    let mut at = usize::try_from(first).ok()?;
    let mut matrices = 0;
    for frame in frames {
        if frame.reference_offset != start.checked_add(u64_from_index(at + 1))? {
            return None;
        }
        at = at.checked_add(stride)?.checked_add(layout.frame_zeros)?;
        if frame.transform_offset == start.checked_add(u64_from_index(at))? {
            at = at.checked_add(1)?;
            let identity: crate::records::sketch_placement::SketchPlacementMatrix =
                std::array::from_fn(|i| std::array::from_fn(|j| f64::from(u8::from(i == j))))
                    .try_into()
                    .ok()?;
            if frame.transform != identity {
                return None;
            }
        } else if frame.transform_offset == start.checked_add(u64_from_index(at + 1))? {
            at = at.checked_add(129)?;
            matrices += 1;
        } else {
            return None;
        }
        if layout.frame_guid {
            at = at.checked_add(76)?;
        }
        if !types.contains_key(&u64::from(frame.reference_record_index)) {
            return None;
        }
    }
    let unextended_locator = at
        .checked_add(14 + layout.angle_zeros)?
        .checked_add(4_usize.checked_mul(stride)?)?;
    let count_at = unextended_locator.checked_sub(8)?;
    let additional = match &alignment.additional_owner_run {
        None => 0,
        Some(run) => {
            let count = usize::try_from(run.count.value).ok()?;
            if count == 0
                || !types
                    .get(&u64::from(scope.record_index))
                    .is_some_and(|(_, version)| {
                        matches!(version, 4 | 5) || alignment.additional_tail_reference.is_some()
                    })
                || run.references.len() != count
                || run.count.offset != start.checked_add(u64_from_index(count_at))?
                || !run
                    .references
                    .iter()
                    .enumerate()
                    .all(|(ordinal, reference)| {
                        count_at
                            .checked_add(4)
                            .and_then(|at| {
                                ordinal
                                    .checked_mul(stride)
                                    .and_then(|span| at.checked_add(span))
                            })
                            .and_then(|at| start.checked_add(u64_from_index(at)))
                            == Some(reference.offset)
                    })
            {
                return None;
            }
            count
        }
    };
    let first_locator = unextended_locator.checked_add(additional.checked_mul(stride)?)?;
    let reference_count = first_locator
        .checked_add(3_usize.checked_mul(stride)?)?
        .checked_add(79)?;
    if scope.reference_count_offset() != start.checked_add(u64_from_index(reference_count))? {
        return None;
    }
    // A closing reference to the scope replaces one of the two closing zero
    // bytes; the tail length says whether it is there.
    let tail_length = usize::try_from(
        scope
            .paired_byte_offset()
            .checked_sub(scope.feature_ordinal_offset())?,
    )
    .ok()?;
    let closing = if short_closing_slot(scope).is_some()
        || matches!(
            crate::records::feature::scope_layout::assemble_extended_tail(tail_length),
            Some((_, true))
        ) {
        stride - 1
    } else {
        0
    };
    let tail_links = match &alignment.tail_links {
        None => 0,
        Some(run) => {
            let count = usize::try_from(run.count.value).ok()?;
            let first_link = scope.feature_ordinal_offset().checked_add(16)?;
            if count == 0
                || run.references.len() != count
                || run.count.offset != scope.feature_ordinal_offset().checked_add(12)?
                || !run
                    .references
                    .iter()
                    .enumerate()
                    .all(|(ordinal, reference)| {
                        u64_from_index(ordinal)
                            .checked_mul(u64_from_index(stride))
                            .and_then(|span| first_link.checked_add(span))
                            == Some(reference.offset)
                    })
            {
                return None;
            }
            count
        }
    };
    let extra_tail = match &alignment.additional_tail_reference {
        None => 0,
        Some(reference) => {
            if layout.tail_reference
                || reference.offset
                    != scope
                        .feature_ordinal_offset()
                        .checked_add(19)?
                        .checked_add(u64_from_index(stride.checked_mul(tail_links + 1)?))?
                || !types
                    .get(&u64::from(reference.value))
                    .is_some_and(|(guid, version)| {
                        guid.eq_ignore_ascii_case(ADDITIONAL_TAIL_TYPE_GUID) && *version == 1
                    })
            {
                return None;
            }
            stride
        }
    };
    let span = 190_usize
        .checked_add(
            scope
                .reference_members()
                .len()
                .checked_add(12)?
                .checked_add(additional)?
                .checked_add(tail_links)?
                .checked_mul(stride)?,
        )?
        .checked_add(128 * matrices)?
        .checked_add(4 * expanded)?
        .checked_add(layout.extra_span(stride))?
        .checked_add(extra_tail)?
        .checked_add(closing)?
        .checked_add(2 * scope.source_kind_name().encode_utf16().count())?
        .checked_sub(2 * ASSEMBLE_NAME_UNITS)?;
    if !(span..=span.checked_add(usize::from(!layout.tail_reference && extra_tail == 0))?)
        .contains(&usize::try_from(scope.frame_length()).ok()?)
    {
        return None;
    }
    Some(([first_locator, first_locator.checked_add(stride)?], stride))
}

pub(crate) fn valid_alignment(
    scope: &DesignParameterScope,
    alignment: &DesignAssemblyAlignment,
    types: &StreamTypes<'_>,
    owners: &[DesignParameterOwner],
) -> bool {
    let additional = alignment
        .additional_owner_run
        .as_ref()
        .map_or(0, |run| run.references.len());
    if (additional != 0 || version_five(scope, types))
        && owners
            .iter()
            .filter(|owner| {
                native_stream(owner.id()) == native_stream(&scope.id)
                    && owner.scope_record_index() == scope.record_index
            })
            .count()
            != 4 + additional
    {
        return false;
    }
    if alignment.paths_place_occurrences && !fixed_layout_states_operands(scope, alignment, types) {
        return false;
    }
    let leading = leading_additional_owners(scope, alignment, types, owners, additional);
    if alignment.additional_owner_run.as_ref().is_some_and(|run| {
        !run.references
            .iter()
            .enumerate()
            .all(|(ordinal, reference)| {
                let mut matches = owners.iter().filter(|owner| {
                    native_stream(owner.id()) == native_stream(&scope.id)
                        && owner.scope_record_index() == scope.record_index
                        && owner.record_index() == reference.value
                });
                !alignment
                    .owners
                    .iter()
                    .any(|lane| lane.value == reference.value)
                    && scope
                        .reference_members()
                        .values()
                        .any(|index| *index == reference.value)
                    && matches.next().is_some_and(|owner| {
                        let expected = ordinal + if ordinal < leading { 0 } else { 4 };
                        usize::try_from(owner.local_ordinal()) == Ok(expected)
                    })
                    && matches.next().is_none()
            })
    }) {
        return false;
    }
    let Some((locators, stride)) = alignment_layout(scope, alignment, types) else {
        return false;
    };
    if alignment.joint_reference.as_ref().is_some_and(|joint| {
        version(scope, types) != Some(3)
            || alignment.operand_path_refs().is_none()
            || joint.value.checked_add(1) == Some(scope.record_index)
            || Some(joint.offset)
                != scope
                    .byte_offset()
                    .checked_add(u64_from_index(locators[1] + stride))
            || !types
                .get(&u64::from(joint.value))
                .is_some_and(|(guid, version)| {
                    guid.eq_ignore_ascii_case(JOINT_TYPE_GUID)
                        && *version == separate_joint::JOINT_VERSION
                })
    }) {
        return false;
    }
    let scalars = [
        alignment.angle(),
        alignment.offset()[0],
        alignment.offset()[1],
        alignment.offset()[2],
    ];
    if alignment.owners.len() != 4
        || !alignment.owners.iter().zip(scalars).all(|(lane, value)| {
            scope
                .reference_members()
                .values()
                .any(|index| *index == lane.value)
                && owners
                    .iter()
                    .filter(|owner| {
                        native_stream(owner.id()) == native_stream(&scope.id)
                            && owner.scope_record_index() == scope.record_index
                            && owner.record_index() == lane.value
                            && owner.evaluated_value_offset() == lane.offset
                            && owner.evaluated_value().get() == value
                    })
                    .count()
                    == 1
        })
    {
        return false;
    }
    if let Some(DesignAssemblyAlignmentForm::Qualified(operands)) = &alignment.form {
        if operands.iter().any(states_carrier) {
            return alignment.paths_place_occurrences && valid_carrier_operands(scope, operands);
        }
    }
    if let Some(paths) = alignment.operand_path_refs() {
        for (path, relative) in paths.into_iter().zip(locators) {
            let link = path.link();
            let Some(layout) = path
                .byte_offset()
                .checked_sub(link.locator_byte_offset)
                .and_then(|length| usize::try_from(length).ok())
                .and_then(|length| {
                    crate::design::assembly::RigidGroupLocatorLayout::admit_assemble(
                        types.get(&u64::from(link.locator_record_index)).copied(),
                        length,
                    )
                })
            else {
                return false;
            };
            let (_, backlink, wrapper, _, _) = layout.offsets();
            if !path.admitted_by_type()
                || Some(link.locator_reference_offset)
                    != scope
                        .byte_offset()
                        .checked_add(u64_from_index(relative + 1))
                || Some(link.locator_scope_reference_offset)
                    != link
                        .locator_byte_offset
                        .checked_add(u64_from_index(backlink + 1))
                || Some(link.wrapper_reference_offset)
                    != link
                        .locator_byte_offset
                        .checked_add(u64_from_index(wrapper + 1))
                || link.locator_record_index.checked_add(1) != Some(path.record_index)
                || link
                    .wrapper_record_index
                    .checked_sub(link.locator_record_index)
                    .is_none_or(|span| !(2..=65).contains(&span))
                || Some(link.path_reference_offset) != link.wrapper_byte_offset.checked_add(27)
            {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests;
