// SPDX-License-Identifier: Apache-2.0
//! Decode MetaStream-bounded common sheet-metal settings frames.

use super::sheet_metal_rule_record;
use crate::bytes::{lp_ascii_filtered_view, take_reference, Reference};
use crate::container::ContainerScan;
use crate::layout::sheet_metal_settings_prefix as settings_prefix;
use crate::loss::F3dLossCode;
use crate::metastream::{primary_record_frames, PrimaryRecordFrame};
use crate::records::identity::Located;
use crate::records::sheet_metal_settings::{
    slot_roles_hold, DesignRuleReliefs, DesignSheetMetalSettings, DesignSheetMetalSettingsInputs,
    DesignSheetMetalSettingsWire, V3RuleReferenceTail, PAIRED_GUID, PRESENTATION_GUID, RULE_GUID,
    SETTINGS_GUID, SETTINGS_VERSIONS,
};
use cadmpeg_core::container::{ContainerEntry, ContainerRole};
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal, PositiveReal};
use std::collections::{HashMap, HashSet};

/// Settings also occur in the flat-pattern asset's Design segment. This does
/// not admit that asset to feature or parameter decoding.
pub(super) fn is_settings_stream(
    scan: &ContainerScan,
    entry: &ContainerEntry,
    role: ContainerRole,
) -> bool {
    if scan.is_design_stream(entry, role) {
        return true;
    }
    let member = match role {
        ContainerRole::Metastream => "MetaStream.dat",
        ContainerRole::Bulkstream => "BulkStream.dat",
        _ => return false,
    };
    entry.role == role
        && entry
            .name
            .strip_prefix(crate::ids::FLAT_PATTERN_FOLDER)
            .and_then(|name| name.strip_prefix("Design1/"))
            == Some(member)
}

pub(super) fn has_supported_settings(meta: &crate::metastream::MetaStream) -> bool {
    meta.types.iter().any(|row| {
        row.type_guid.as_str().eq_ignore_ascii_case(SETTINGS_GUID)
            && SETTINGS_VERSIONS.contains(&row.version)
            && row.entities.values().len() != 0
    })
}

/// The stream and record index of every record a settings record links: the
/// record itself, its present input slots, and its rule, presentation, owner
/// and context records. Their headers are kept with the Design record
/// headers.
pub(crate) fn linked_record_indices(settings: &[DesignSheetMetalSettings]) -> Vec<(String, u32)> {
    settings
        .iter()
        .flat_map(|settings| {
            let stream = crate::ids::native_stream(settings.id())
                .unwrap_or(crate::ids::DEFAULT_STREAM)
                .to_owned();
            settings
                .record_references()
                .filter_map(|index| u32::try_from(index).ok())
                .map(move |index| (stream.clone(), index))
        })
        .collect()
}

/// The losses of the settings records that decode under an assumption.
pub(crate) fn assumptions(settings: &[DesignSheetMetalSettings]) -> Vec<LossNote> {
    let mut losses = Vec::new();
    for settings in settings {
        if settings.mask_order_assumed {
            losses.push(F3dLossCode::SheetMetalSettingsMaskOrderAssumed.note(format!(
                "Sheet-metal settings record {} has version 3 and closes only with its mask before its optional references; that order is assumed (DR-09A).",
                settings.id()
            )));
        }
        if settings.slot_roles_assumed {
            losses.push(F3dLossCode::SheetMetalSettingsSlotRoleAssumed.note(format!(
                "Sheet-metal settings record {} has optional slots, slot types or mask bits that do not agree with the known slot roles; mask bit 4 and slot 1 are assumed to override the bend radius (DR-09A).",
                settings.id()
            )));
        }
    }
    losses
}

pub(crate) fn decode_settings(
    scan: &ContainerScan,
    given_up: &mut Vec<super::record::GivenUpFrame>,
) -> Result<Vec<DesignSheetMetalSettings>, CodecError> {
    let mut out = Vec::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| is_settings_stream(scan, entry, ContainerRole::Bulkstream))
    {
        let Some(meta) = super::meta::metadata_for_bulk_stream(scan, &entry.name)? else {
            continue;
        };
        if !has_supported_settings(&meta) {
            continue;
        }
        let mut by_entity = crate::design::decode::meta::StreamTypes::default();
        for row in &meta.types {
            for &id in row.entities.values() {
                if by_entity.contains_key(id) {
                    return Err(CodecError::Malformed(
                        "F3D settings type registration repeats an entity ID".into(),
                    ));
                }
                by_entity.insert(id, (row.type_guid.as_str(), row.version));
            }
        }
        let bytes = scan.entry_bytes(&entry.name)?;
        let frames = primary_record_frames(&meta, bytes.len())?;
        let primary =
            (frames.iter().map(|frame| frame.entity_id)).collect::<std::collections::HashSet<_>>();
        let frames_by_entity = frames
            .iter()
            .map(|frame| (frame.entity_id, frame))
            .collect::<HashMap<_, _>>();
        let stream = SettingsStream {
            entry_name: &entry.name,
            bytes,
            registrations: &meta.types,
            primary: &primary,
            by_entity: &by_entity,
            frames_by_entity: &frames_by_entity,
        };
        let mut rules = HashMap::new();
        for frame in &frames {
            let Some((guid, version)) = by_entity.get(frame.entity_id) else {
                continue;
            };
            if !guid.eq_ignore_ascii_case(SETTINGS_GUID) || !SETTINGS_VERSIONS.contains(&version) {
                continue;
            }
            let Some(record) = super::record::recover_frame(
                stream.record(frame, version, &mut rules),
                given_up,
                cadmpeg_ir::unknown::part::Cause::Undecoded,
                super::record::RecordFrame::new(&entry.name, frame.start, frame.end),
                format_args!("Sheet-metal settings record {}", frame.entity_id),
            )?
            else {
                continue;
            };
            out.push(record);
        }
    }
    Ok(out)
}

fn rule_thickness(
    mut view: View<'_>,
    version: u32,
    types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<(PositiveReal, u64)> {
    use crate::layout::sheet_metal_rule_prefix as rule;
    view.skip(rule::ZERO_RUN_11)?;
    if view.take(rule::ENTRY_WORD - rule::ZERO_RUN_11)? != [0; 10] {
        return None;
    }
    if version == 0 {
        let count = view.u32_le()?;
        let count = view.counted(u64::from(count), 11)?;
        for _ in 0..count.get() {
            let target = local(&mut view).ok()??;
            let (guid, _) = types.get(target)?;
            if !guid.eq_ignore_ascii_case(SETTINGS_GUID) {
                return None;
            }
        }
    }
    view.skip(rule::FIRST_ENTRY_NAME - rule::ENTRY_WORD)?;
    let (name, width) = crate::bytes::lp_utf16_bounded(view.unread(), 0, 1..=64)?;
    if name != "Thickness" || width != rule::THICKNESS - rule::FIRST_ENTRY_NAME {
        return None;
    }
    view.skip(width)?;
    let offset = u64_from_index(view.position());
    Some((PositiveReal::new(view.f64_le()?)?, offset))
}

struct SettingsFields {
    mask: u32,
    inputs: DesignSheetMetalSettingsInputs,
    rule: u64,
    presentation: u64,
    owner: u64,
    context: u64,
    mask_order_assumed: bool,
}

fn header<'a>(view: &mut View<'a>, record_index: u64) -> Option<&'a str> {
    let (tag, length) = lp_ascii_filtered_view(view.unread(), 0, 1..=10, u8::is_ascii_digit)?;
    view.skip(length)?;
    (u64::from(view.u32_le()?) == record_index).then_some(tag)
}
fn local(view: &mut View<'_>) -> Result<Option<u64>, ()> {
    match view.u8().ok_or(())? {
        0 => Ok(None),
        1 => {
            let value = view.u64_le().ok_or(())?;
            (view.take(2).ok_or(())? == [0, 0])
                .then_some(Some(value))
                .ok_or(())
        }
        _ => Err(()),
    }
}
/// The target of the nullable local reference at `view`, and whether the
/// reference carries an inline type GUID. The GUID is that of the target's
/// registration.
fn typed_local(
    view: &mut View<'_>,
    types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<(Option<u64>, bool)> {
    let mut end = 0;
    let read = match take_reference(view.unread(), &mut end)? {
        Reference::Null => (None, false),
        Reference::Local {
            target,
            inline_type_guid,
        } => {
            if let Some(inline) = inline_type_guid {
                let (registered, _) = types.get(target)?;
                registered.eq_ignore_ascii_case(inline).then_some(())?;
            }
            (Some(target), inline_type_guid.is_some())
        }
        Reference::CrossSegment { .. } | Reference::CrossDocument { .. } => return None,
    };
    view.skip(end)?;
    Some(read)
}

/// What the settings of a rule repeat from its record.
#[derive(Clone, Default)]
struct Rule {
    thickness: Option<(PositiveReal, u64)>,
    bend_radius: Option<Located<NonNegativeReal>>,
    k_factor: Option<Located<FiniteReal>>,
    name: Option<String>,
    reliefs: Option<DesignRuleReliefs>,
    assumed: bool,
}

/// The primary frames of one settings stream and the registrations that type
/// them.
struct SettingsStream<'a> {
    entry_name: &'a str,
    bytes: &'a [u8],
    registrations: &'a [crate::records::entity_header::SegmentTypeData],
    primary: &'a HashSet<u64>,
    by_entity: &'a crate::design::decode::meta::StreamTypes<'a>,
    frames_by_entity: &'a HashMap<u64, &'a PrimaryRecordFrame>,
}

impl SettingsStream<'_> {
    fn primary_view(&self, entity: u64) -> Option<View<'_>> {
        let frame = self.frames_by_entity.get(&entity)?;
        View::over_retained(self.bytes).child(frame.start, frame.member_end)
    }

    fn rule(&self, entity: u64) -> Option<Rule> {
        let (_, version) = self.by_entity.get(entity)?;
        let view = self.primary_view(entity)?;
        let values = sheet_metal_rule_record::read(view, version, self.by_entity, |index| {
            self.primary_view(u64::from(index))
        });
        let thickness = rule_thickness(view, version, self.by_entity).or_else(|| {
            let thickness = values.as_ref()?.thickness?;
            Some((thickness.value, thickness.offset))
        });
        let bend_radius = values.as_ref().and_then(|values| values.bend_radius);
        let k_factor = values.as_ref().and_then(|values| values.k_factor);
        let assumed = match version {
            0 | 1 => values
                .as_ref()
                .is_some_and(|values| values.assumed && values.any_from_version_one()),
            _ => thickness.is_some(),
        };
        let reliefs = values.as_ref().and_then(|values| values.reliefs);
        Some(Rule {
            thickness,
            bend_radius,
            k_factor,
            name: values.and_then(|values| values.name),
            reliefs,
            assumed,
        })
    }

    /// The settings record at `frame`, with the values of the rule it names.
    fn record(
        &self,
        frame: &PrimaryRecordFrame,
        version: u32,
        rules: &mut HashMap<u64, Rule>,
    ) -> Result<DesignSheetMetalSettings, CodecError> {
        let fields = parse_settings(
            self.bytes,
            *frame,
            version,
            self.primary,
            self.by_entity,
            self.registrations,
        )
        .ok_or_else(|| {
            CodecError::malformed("F3D sheet-metal settings frame or typed link is invalid")
        })?;
        let rule = rules
            .entry(fields.rule)
            .or_insert_with(|| self.rule(fields.rule).unwrap_or_default())
            .clone();
        let id = super::text::design_record_id(
            self.entry_name,
            ":design-sheet-metal-settings#",
            u64_from_index(frame.start),
        );
        let slot_roles = slot_roles_hold(fields.mask, fields.inputs.slots(), |record, guid| {
            self.by_entity
                .get(record)
                .is_some_and(|(found, _)| found.eq_ignore_ascii_case(guid))
        });
        DesignSheetMetalSettings::try_from(DesignSheetMetalSettingsWire {
            id,
            record_index: frame.entity_id,
            byte_offset: u64_from_index(frame.start),
            paired_byte_offset: u64_from_index(frame.member_end),
            mask: fields.mask,
            inputs: fields.inputs,
            rule_record_index: fields.rule,
            presentation_record_index: fields.presentation,
            owner_record_index: fields.owner,
            context_record_index: fields.context,
            rule_thickness: rule.thickness.map(|(thickness, _)| thickness),
            rule_thickness_offset: rule.thickness.map(|(_, offset)| offset),
            rule_bend_radius: rule.bend_radius,
            rule_k_factor: rule.k_factor,
            rule_name: rule.name,
            rule_reliefs: rule.reliefs,
            rule_values_assumed: rule.assumed,
            mask_order_assumed: fields.mask_order_assumed,
            slot_roles_assumed: !slot_roles,
        })
        .map_err(CodecError::Malformed)
    }
}

fn optional_slots<const N: usize>(
    mut reference: impl FnMut() -> Option<Option<u64>>,
) -> Option<[Option<u64>; N]> {
    let mut slots = [None; N];
    for slot in &mut slots {
        *slot = reference()?;
    }
    Some(slots)
}

/// Versions 1 and 2 store the override mask before their optional references,
/// and version 3 stores it after them. A version-3 frame that closes only in
/// the order of the earlier versions is read in that order as an assumption.
fn parse_settings(
    bytes: &[u8],
    frame: PrimaryRecordFrame,
    version: u32,
    primary: &HashSet<u64>,
    types: &crate::design::decode::meta::StreamTypes<'_>,
    registrations: &[crate::records::entity_header::SegmentTypeData],
) -> Option<SettingsFields> {
    let read = |mask_first| {
        parse_order(
            bytes,
            frame,
            version,
            primary,
            types,
            registrations,
            mask_first,
        )
    };
    match version {
        1 | 2 => read(true),
        3 => read(false).or_else(|| {
            Some(SettingsFields {
                mask_order_assumed: true,
                ..read(true)?
            })
        }),
        _ => None,
    }
}

fn parse_order(
    bytes: &[u8],
    frame: PrimaryRecordFrame,
    version: u32,
    primary: &HashSet<u64>,
    types: &crate::design::decode::meta::StreamTypes<'_>,
    registrations: &[crate::records::entity_header::SegmentTypeData],
    mask_first: bool,
) -> Option<SettingsFields> {
    let mut view = View::over_retained(bytes.get(frame.start..frame.end)?);
    let primary_class = header(&mut view, frame.entity_id)?;
    let ordinal = primary_class.parse::<usize>().ok()?.checked_sub(256)?;
    let registration = registrations.get(ordinal)?;
    if !registration
        .type_guid
        .as_str()
        .eq_ignore_ascii_case(SETTINGS_GUID)
        || registration.version != version
    {
        return None;
    }
    if view.take(settings_prefix::OVERRIDE_MASK)? != [0; settings_prefix::OVERRIDE_MASK] {
        return None;
    }
    let leading_mask = if mask_first {
        Some(view.u32_le()?)
    } else {
        None
    };
    let mut inline_types = 0;
    let mut reference = |view: &mut View<'_>| -> Option<Option<u64>> {
        if version != 1 {
            return local(view).ok();
        }
        let (target, inline_type) = typed_local(view, types)?;
        inline_types += u32::from(inline_type);
        Some(target)
    };
    let (mask, mut inputs, rule) = match version {
        1 => {
            let slots = optional_slots(|| reference(&mut view))?;
            let rule = reference(&mut view)??;
            if view.take(4)? != [0; 4] {
                return None;
            }
            let inputs = DesignSheetMetalSettingsInputs::V1 {
                slots,
                inline_types: 0,
            };
            (leading_mask?, inputs, rule)
        }
        2 => {
            let slots = optional_slots(|| reference(&mut view))?;
            let rule = reference(&mut view)??;
            if view.take(4)? != [0; 4] {
                return None;
            }
            (
                leading_mask?,
                DesignSheetMetalSettingsInputs::V2 { slots },
                rule,
            )
        }
        3 => {
            let slots = optional_slots(|| reference(&mut view))?;
            let mask = match leading_mask {
                Some(mask) => mask,
                None => view.u32_le()?,
            };
            let rule = reference(&mut view)??;
            let rule_reference_tail = match view.u8()? {
                0 if view.u8()? == 0 => V3RuleReferenceTail::ZeroPair,
                1 if view.take(2)? == [0, 0] => V3RuleReferenceTail::OneZeroPair,
                _ => return None,
            };
            let inputs = DesignSheetMetalSettingsInputs::V3 {
                slots,
                rule_reference_tail,
            };
            (mask, inputs, rule)
        }
        _ => return None,
    };
    if inputs
        .slots()
        .iter()
        .flatten()
        .any(|id| !primary.contains(id))
    {
        return None;
    }
    if !primary.contains(&rule) || !types.get(rule)?.0.eq_ignore_ascii_case(RULE_GUID) {
        return None;
    }
    let presentation = reference(&mut view)??;
    if !primary.contains(&presentation)
        || !types
            .get(presentation)?
            .0
            .eq_ignore_ascii_case(PRESENTATION_GUID)
        || view.u8()? != 0
    {
        return None;
    }
    let owner = reference(&mut view)??;
    if !primary.contains(&owner) || frame.start.checked_add(view.position())? != frame.member_end {
        return None;
    }
    if let DesignSheetMetalSettingsInputs::V1 {
        inline_types: held, ..
    } = &mut inputs
    {
        *held = inline_types;
    }
    let paired_class = header(&mut view, frame.entity_id)?;
    let ordinal = paired_class.parse::<usize>().ok()?.checked_sub(256)?;
    if !registrations
        .get(ordinal)?
        .type_guid
        .as_str()
        .eq_ignore_ascii_case(PAIRED_GUID)
    {
        return None;
    }
    if view.take(8)? != [0; 8] {
        return None;
    }
    let context = if version == 1 {
        typed_local(&mut view, types)?.0?
    } else {
        local(&mut view).ok()??
    };
    if !primary.contains(&context) || view.remaining() != 0 {
        return None;
    }
    Some(SettingsFields {
        mask,
        inputs,
        rule,
        presentation,
        owner,
        context,
        mask_order_assumed: false,
    })
}

#[cfg(test)]
mod tests;
