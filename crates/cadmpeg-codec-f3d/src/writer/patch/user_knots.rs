// SPDX-License-Identifier: Apache-2.0
//! Validate user-knot edits against unchanged source control cages.

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::{subd::SubdCage, CadIr};

pub(super) fn edits(
    baseline: &CadIr,
    target: &CadIr,
) -> Result<BTreeMap<String, SubdCage>, CodecError> {
    let mut edits = BTreeMap::new();
    for (_, before, after) in super::edits::edited(
        [&baseline.geometry.subds, &target.geometry.subds],
        |surface| surface.id.as_str(),
        "T-spline user-knot edits require the unchanged surface-id set",
        "T-spline user-knot edits require unchanged cage geometry and topology",
        |rest, before| {
            rest.cage
                .edit_edges(|edges| {
                    for (edge, before) in edges.iter_mut().zip(before.cage.edges()) {
                        edge.user_knot = before.user_knot;
                    }
                    Ok(())
                })
                .map_err(|error| CodecError::malformed(error.to_string()))
        },
    )? {
        let source = before
            .source_object
            .as_ref()
            .filter(|source| source.format == cadmpeg_ir::codec_id!("f3d"))
            .ok_or_else(|| {
                CodecError::NotImplemented(
                    "T-spline user-knot edits require a source TSM member".into(),
                )
            })?;
        if edits
            .insert(source.object_id.as_str().to_owned(), after.cage.clone())
            .is_some()
        {
            return Err(CodecError::malformed(
                "T-spline surfaces share a source TSM member",
            ));
        }
    }
    Ok(edits)
}
