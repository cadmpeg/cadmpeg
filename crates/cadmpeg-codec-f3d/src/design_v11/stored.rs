// SPDX-License-Identifier: Apache-2.0
//! Features of stored geometry in the v11 design layer (§5.10, §6.5, §6.6).

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::ops::surface::Form;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::PickTarget;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::BodyId;

use super::body::Source;
use super::read;
use crate::loss::F3dLossCode;
use crate::records::feature::base_feature::DesignBaseFeatureConstruction;

pub(super) mod consumed;

/// The operand that a Base Feature leaves unstated where its bodies are not
/// in the current geometry.
const UNREAD_BODIES: &str = "the bodies of the base feature";

fn bodies(bodies: Vec<BodyId>) -> FeatureOperation {
    FeatureOperation::Stored {
        bodies: Some(bodies),
        tessellations: Vec::new(),
        origin: StoredOrigin::Base {},
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }
}

/// A base feature contributes the bodies that its entities bind, else the
/// bodies of its history transition. A paste stores a source for each body.
pub(super) fn base(
    stored: Option<&DesignBaseFeatureConstruction>,
    source: &mut Source<'_>,
) -> Option<FeatureOperation> {
    let Some(stored) = stored else {
        return outputs(source);
    };
    let count = stored.body_entity_suffixes().len();
    if count != 0 && stored.copy_source_suffixes().len() == count {
        let picks = stored
            .copy_source_suffixes()
            .filter_map(|suffix| i64::try_from(suffix).ok())
            .map(|suffix| read::named(PickTarget::Native { within: None }, suffix))
            .collect();
        return Some(super::surfaces::extract(picks, source));
    }
    if let Some(offset) = stored.null_reference_flag_offset() {
        source.assume(
            F3dLossCode::FeatureBaseFeatureNullFlagAssumed,
            format_args!(
                "the marked null reference stores flag 1 at Design offset {offset}, and the result runs are read as the ordinary result set (DR-241)"
            ),
        );
    }
    if matches!(
        stored,
        DesignBaseFeatureConstruction::SuffixResultBodies { .. }
    ) && count > 1
    {
        source.assume(
            F3dLossCode::FeatureBaseFeatureSuffixRunOrderAssumed,
            format_args!(
                "the body, repeated and result entries of {count} bodies are read as three consecutive runs (DR-646)"
            ),
        );
    }
    if let Some(operation) = source
        .read
        .bound_bodies(source.scope, stored.body_entity_suffixes())
        .or_else(|| {
            source
                .read
                .outputs(source.scope)
                .filter(|outputs| outputs.len() == count)
        })
        .map(bodies)
    {
        return Some(operation);
    }
    if count == 0 {
        return None;
    }
    let suffixes = stored
        .body_entity_suffixes()
        .map(|suffix| {
            i64::try_from(suffix).map_or_else(
                |_| {
                    cadmpeg_core::text::NonBlankString::new(suffix.to_string())
                        .map(|value| NativeOption::Text(Dimension::Literal(value)))
                },
                |value| Some(NativeOption::Integer(Dimension::Literal(value))),
            )
        })
        .collect::<Option<Vec<_>>>()?;
    source.unread.push(UNREAD_BODIES);
    Some(FeatureOperation::Native {
        kind: cadmpeg_ir::design::names::CodecName::new(
            &cadmpeg_ir::codec_id!("f3d"),
            source.scope.kind_name(),
        )?,
        marker: None,
        native_options: NativeOptions::from([(
            consumed::suffix_option(),
            NativeOption::List(suffixes),
        )]),
        source_settings: NativeOptions::new(),
    })
}

fn outputs(source: &Source<'_>) -> Option<FeatureOperation> {
    source
        .read
        .outputs(source.scope)
        .filter(|outputs| !outputs.is_empty())
        .map(bodies)
}

/// The derived base scopes of one feature each name a result body.
pub(super) fn derived_base(source: &mut Source<'_>) -> Option<FeatureOperation> {
    let results = source.read.derived_bases(source.scope).and_then(|group| {
        group
            .iter()
            .map(|scope| Some(u64::from(scope.derived_base_owner?.result_body?.value)))
            .collect::<Option<Vec<_>>>()
    });
    let operation = results
        .and_then(|results| source.read.bound_bodies(source.scope, results))
        .map(bodies)
        .or_else(|| outputs(source))?;
    let link = source
        .read
        .derived_context(source.scope)
        .and_then(super::derived_context::link);
    let linked = link.is_some();
    let operation = match (operation, link) {
        (
            FeatureOperation::Stored {
                bodies,
                tessellations,
                origin: StoredOrigin::Base {},
                native_options,
                source_settings,
            },
            Some(link),
        ) => FeatureOperation::Stored {
            bodies,
            tessellations,
            origin: StoredOrigin::Linked(Box::new(link)),
            native_options,
            source_settings,
        },
        (operation, _) => operation,
    };
    let stored = source.scope.derived_base_source.as_ref();
    if linked {
        source.assume(
            F3dLossCode::FeatureDerivedFrameAssumed,
            "its derive record stores no map, and its bodies are read as the source bodies in the coordinates of the source document (DR-4509)",
        );
    } else {
        source
            .unread
            .push(if stored.is_some_and(|stored| stored.snapshot.is_some()) {
                "the source of the derived bodies"
            } else {
                "the source and the frame of the derived bodies"
            });
    }
    if source.read.partly_captured(source.scope) {
        source.unread.push("the bodies of the other components");
    }
    Some(operation)
}

/// A mesh import contributes a mesh for each of its bodies. The mesh of a body
/// that a later operation changed is that operation's. The import keeps the
/// mesh of a body whose state a scope without a settled effect names.
pub(super) fn meshes(source: &mut Source<'_>) -> Option<FeatureOperation> {
    let meshes = source.read.meshes(source.scope);
    let tessellations = meshes
        .iter()
        .filter(|body| body.geometry_scope_record_index.is_none())
        .filter_map(|body| body.tessellation_id.as_deref())
        .filter_map(|id| cadmpeg_ir::tessellation::TessellationId::mint(id).ok())
        .collect::<Vec<_>>();
    if tessellations.is_empty() {
        return None;
    }
    if tessellations.len() != meshes.len() || source.read.lists_absent_mesh(source.scope) {
        source.unstated("a mesh");
    }
    for body in meshes
        .iter()
        .filter(|body| body.geometry_scope_record_index.is_none() && body.tessellation_id.is_some())
    {
        if let Some(scope) = body.unsettled_scope_record_index {
            source.assume(
                F3dLossCode::FeatureMeshImportStateAssumed,
                format_args!(
                    "the import states the current mesh of mesh body {}, although scope {scope} names its geometry state and the effect of that scope is not settled",
                    body.placement.record().record_index()
                ),
            );
        }
    }
    Some(FeatureOperation::Stored {
        bodies: Some(Vec::new()),
        tessellations,
        origin: StoredOrigin::Base {},
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })
}

/// A mesh that the scope stores in its Design stream.
pub(super) fn inline_mesh(source: &mut Source<'_>) -> Option<FeatureOperation> {
    let id = source
        .read
        .inline_mesh(source.scope)?
        .tessellation_id
        .clone();
    let tessellation = cadmpeg_ir::tessellation::TessellationId::mint(id).ok()?;
    Some(FeatureOperation::Stored {
        bodies: Some(Vec::new()),
        tessellations: vec![tessellation],
        origin: StoredOrigin::Base {},
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })
}

/// A form states its control cages where the decoder reads every one.
pub(super) fn form(source: &Source<'_>) -> Option<FeatureOperation> {
    let subds = source.read.cages(&source.scope.form_cages)?;
    (!subds.is_empty()).then(|| {
        FeatureOperation::Form(Box::new(Form {
            cage: Topology {
                subds,
                ..Topology::default()
            },
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        }))
    })
}

#[cfg(test)]
mod tests;
