// SPDX-License-Identifier: Apache-2.0
//! Validate the record links of decoded `PathPattern` settings.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{design_stream, Ctx};
use crate::design::decode::scopes::path_pattern::SettingsForm;
use crate::layout::{path_pattern_settings as settings_layout, path_pattern_start as start_layout};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::records::entity_header::{registered_row, type_table};
use cadmpeg_f3d_native::records::feature::patterns::{
    PATH_PATTERN_SETTINGS_TYPE, PATH_PATTERN_START_TYPE,
};
use cadmpeg_ir::report::check::{Check, Finding};

pub(super) fn validate(ctx: &Ctx<'_, '_>, findings: &mut Vec<Finding>) {
    for scope in &ctx.native.design_parameter_scopes {
        let Some(settings) = scope.path_pattern_settings() else {
            continue;
        };
        let stream = design_stream(&scope.id);
        let rows = type_table(&ctx.native.design_types, stream);
        let typed_header = |record_index: u32, guid: &str| {
            let mut headers = ctx
                .native
                .design_record_headers
                .iter()
                .filter_map(|header| {
                    (design_stream(&header.id) == stream && header.record_index == record_index)
                        .then(|| registered_row(&rows, &header.class_tag, u64::from(record_index)))
                        .flatten()
                        .filter(|row| row.is_type(guid))
                        .map(|row| (header.byte_offset, row.version))
                });
            let header = headers.next()?;
            headers.next().is_none().then_some(header)
        };
        let at = |base: u64, offset: usize| base.checked_add(u64_from_index(offset));
        let settings_valid = match (
            settings.settings_record_index,
            settings.settings_byte_offset,
        ) {
            (Some(index), Some(offset)) => typed_header(index, PATH_PATTERN_SETTINGS_TYPE.0)
                .filter(|(base, _)| *base == offset)
                .is_some_and(|(base, version)| {
                    let forms = [false, true].map(|typed| SettingsForm::new(version, typed));
                    forms.into_iter().flatten().any(|form| {
                        let field = |offset| form.field(offset);
                        let control = |offset: u64, control: usize| {
                            form.references()
                                .checked_add(control)
                                .and_then(|delta| at(base, delta))
                                .and_then(|first| offset.checked_sub(first))
                                .is_some_and(|listed| {
                                    listed.is_multiple_of(u64_from_index(form.reference_len()))
                                })
                        };
                        settings.flipped.as_ref().is_none_or(|value| {
                            Some(value.offset) == at(base, field(settings_layout::FLIPPED))
                        }) && settings.path_oriented.as_ref().is_none_or(|value| {
                            Some(value.offset) == at(base, field(settings_layout::PATH_ORIENTED))
                        }) && settings.symmetric.as_ref().is_none_or(|value| {
                            Some(value.offset) == at(base, field(settings_layout::SYMMETRIC))
                        }) && settings.first_distance.as_ref().is_none_or(|value| {
                            Some(value.offset) == at(base, field(settings_layout::FIRST_DISTANCE))
                        }) && settings.start_fraction.as_ref().is_none_or(|value| {
                            form.start_fraction()
                                .is_some_and(|offset| Some(value.offset) == at(base, offset))
                        }) && settings
                            .total_extent
                            .as_ref()
                            .is_none_or(|value| control(value.offset, form.distance_type()))
                            && settings
                                .compute_option
                                .as_ref()
                                .is_none_or(|value| control(value.offset, form.compute_option()))
                    })
                }),
            (None, None) => {
                settings.flipped.is_none()
                    && settings.path_oriented.is_none()
                    && settings.symmetric.is_none()
                    && settings.total_extent.is_none()
                    && settings.path_group_record_index.is_none()
                    && settings.compute_option.is_none()
                    && settings.first_distance.is_none()
                    && settings.start_fraction.is_none()
                    && settings.suppressed.is_none()
                    && !settings.reordered_owners
                    && !settings.assumed_frame
            }
            _ => false,
        };
        let start_base = settings
            .start_record_index
            .and_then(|index| typed_header(index, PATH_PATTERN_START_TYPE.0));
        let start_valid = match (
            settings.start_record_index,
            start_base,
            settings.start_frame_end,
            &settings.start_parameter,
        ) {
            (None, None, None, None) => true,
            (Some(_), Some((base, version)), end, value) => {
                let settled = version == PATH_PATTERN_START_TYPE.1;
                let expected_end = if settled {
                    at(base, start_layout::LEN)
                } else {
                    end.filter(|end| *end > base)
                };
                expected_end.is_some_and(|expected_end| {
                    end.is_none_or(|end| end == expected_end)
                        && ctx.native.design_record_headers.iter().all(|header| {
                            design_stream(&header.id) != stream
                                || header.byte_offset <= base
                                || header.byte_offset >= expected_end
                        })
                        && value.as_ref().is_none_or(|value| {
                            if settled {
                                Some(value.offset) == at(base, start_layout::START_PARAMETER)
                            } else {
                                (base..expected_end).contains(&value.offset)
                            }
                        })
                })
            }
            _ => false,
        };
        let valid = scope.kind()
            == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::PathPattern
            && settings_valid
            && start_valid
            && settings
                .start_record_index
                .is_none_or(|index| scope.names_record(index))
            && settings
                .path_group_record_index
                .is_none_or(|index| scope.names_record(index));
        if !valid {
            super::push_constant_finding(
                findings,
                Check::NativeLinks,
                "Fusion Design path-pattern settings have an invalid record link",
                Some(scope.id.clone()),
            );
        }
    }
}
