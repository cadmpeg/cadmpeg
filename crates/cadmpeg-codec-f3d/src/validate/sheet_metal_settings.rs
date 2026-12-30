// SPDX-License-Identifier: Apache-2.0
//! Validate the common settings carrier's indexed and typed links.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{design_stream, Ctx};
use crate::layout::sheet_metal_settings_prefix as settings_prefix;
use cadmpeg_f3d_native::records::entity_header::{registered_row, type_table};
use cadmpeg_f3d_native::records::sheet_metal_settings::{
    slot_roles_hold, PRESENTATION_GUID, RULE_GUID, SETTINGS_GUID,
};
use cadmpeg_ir::report::check::{Check, Finding};

pub(super) fn validate(ctx: &Ctx<'_, '_>, findings: &mut Vec<Finding>) {
    if ctx.native.design_sheet_metal_settings.is_empty() {
        return;
    }
    let mut indices = std::collections::HashSet::new();
    for settings in &ctx.native.design_sheet_metal_settings {
        let stream = design_stream(settings.id());
        let rows = type_table(&ctx.native.design_types, stream);
        let typed = |index: u64, guid: &str| {
            super::record_type_matches(
                &ctx.native.design_types,
                stream,
                index,
                guid,
                None,
                None,
                None,
            )
        };
        let unique = indices.insert((stream, settings.record_index));
        let header = u32::try_from(settings.record_index)
            .ok()
            .and_then(|index| ctx.records_by_index.get(&(stream, index)));
        let class_matches = header
            .and_then(|header| registered_row(&rows, &header.class_tag, settings.record_index))
            .is_some_and(|row| {
                row.is_type(SETTINGS_GUID) && row.version == settings.inputs.version()
            });
        let expected_pair = header.and_then(|header| {
            let header_width =
                cadmpeg_core::decode::u64_from_index(header.class_tag.as_str().len())
                    .checked_add(8)?;
            let version_flags = settings.inputs.rule_reference_tail_width();
            let delta = header_width
                .checked_add(cadmpeg_core::decode::u64_from_index(settings_prefix::LEN))?
                .checked_add(settings.inputs.optional_width())?
                .checked_add(settings.inputs.inline_type_width())?
                .checked_add(33)?
                .checked_add(version_flags)?
                .checked_add(1)?;
            header.byte_offset.checked_add(delta)
        });
        let references_resolve = settings.record_references().all(|index| {
            u32::try_from(index)
                .ok()
                .is_some_and(|index| ctx.records_by_index.contains_key(&(stream, index)))
        });
        let slot_roles = slot_roles_hold(settings.mask, settings.inputs.slots(), |index, guid| {
            typed(index, guid)
        });
        let valid = unique
            && class_matches
            && expected_pair == Some(settings.paired_byte_offset)
            && header.is_some_and(|header| header.byte_offset == settings.byte_offset)
            && typed(settings.rule_record_index, RULE_GUID)
            && typed(settings.presentation_record_index, PRESENTATION_GUID)
            && settings.slot_roles_assumed != slot_roles
            && references_resolve;
        if !valid {
            super::push_constant_finding(
                findings,
                Check::NativeLinks,
                "Fusion sheet-metal settings has an invalid indexed or typed link",
                Some((settings.id()).to_owned()),
            );
        }
    }
}
