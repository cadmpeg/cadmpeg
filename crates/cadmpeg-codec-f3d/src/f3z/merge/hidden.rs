// SPDX-License-Identifier: Apache-2.0
//! Occurrences that a hidden-occurrence record hides inside one external
//! occurrence
//! ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).

use std::collections::BTreeSet;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::Occurrence;

use crate::records::feature::assembly_features::DesignComponentOccurrence;
use crate::records::xref::XrefReference;

/// Hide, among the occurrences of one member instance, each occurrence whose
/// local carrier is a placement record that a hidden-occurrence record of
/// the placing document hides inside `reference`. Only the member's own
/// carriers are matched: a design nested in the member has its own record
/// indices.
pub(super) fn hide_contained(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    native: &cadmpeg_ir::Native,
    reference: &XrefReference,
    occurrences: &mut [Occurrence],
) -> Result<(), CodecError> {
    if reference.hidden_contained.is_empty() {
        return Ok(());
    }
    let Some(namespace) = native.own(token) else {
        return Ok(());
    };
    let own = occurrences
        .iter()
        .filter_map(|occurrence| {
            occurrence
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
        })
        .collect::<BTreeSet<_>>();
    let mut hidden = BTreeSet::new();
    for carrier in namespace
        .arena_iter_as_for_decode::<DesignComponentOccurrence>(ctx, "design_component_occurrences")
    {
        let carrier = carrier?;
        if own.contains(carrier.id.as_str())
            && reference
                .hidden_contained
                .contains(&u64::from(carrier.record_index))
        {
            hidden.insert(carrier.id.as_str().to_owned());
        }
    }
    for occurrence in occurrences {
        if occurrence
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
            .is_some_and(|native| hidden.contains(native))
        {
            occurrence.visible = Some(false);
        }
    }
    Ok(())
}
