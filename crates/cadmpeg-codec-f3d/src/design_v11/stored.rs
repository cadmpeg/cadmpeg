// SPDX-License-Identifier: Apache-2.0
//! Features of stored geometry in the v11 design layer (§5.10, §6.5, §6.6).

use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, Link, StoredOrigin};
use cadmpeg_ir::design::ops::surface::Form;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::PickTarget;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use super::body::Source;
use super::read;
use crate::loss::F3dLossCode;
use cadmpeg_core::text::NamedCount;
use cadmpeg_f3d_native::records::feature::base_feature::{
    DesignBaseFeatureConstruction, DesignMovedBody,
};
use cadmpeg_f3d_native::records::feature::derived_base::LeftOutReason;
use cadmpeg_f3d_native::records::sketch_placement::placements_agree;

pub(super) mod consumed;

const UNREAD_BODIES: &str = "the bodies of the base feature";
pub(crate) const UNREAD_DERIVE: &str = "the source and the frame of the derived bodies";
pub(crate) const UNREAD_SOURCE: &str = "the source of the derive";
pub(crate) const UNREAD_SNAPSHOT_SOURCE: &str = "the source of the derived bodies";
const UNREAD_PLACEMENT: &str = "the placement of the moved bodies";

fn bodies(bodies: Vec<BodyId>) -> FeatureOperation {
    FeatureOperation::Stored {
        bodies: Some(bodies),
        tessellations: Vec::new(),
        origin: StoredOrigin::Base {},
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }
}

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
        return Some(moved(stored.moved_bodies(), operation, source));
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
    if stored
        .moved_bodies()
        .iter()
        .any(|body| body.map().is_none())
    {
        source.unread.push(UNREAD_PLACEMENT);
    }
    Some(FeatureOperation::Native {
        kind: cadmpeg_ir::design::names::CodecName::new(
            &cadmpeg_ir::codec_id!("f3d"),
            source.scope.kind_name(),
        )?,
        marker: None,
        geometry: None,
        native_options: moved_options(stored.moved_bodies())
            .into_iter()
            .chain([(consumed::suffix_option(), NativeOption::List(suffixes))])
            .collect(),
        source_settings: NativeOptions::new(),
    })
}

fn moved(
    moved: &[DesignMovedBody],
    mut operation: FeatureOperation,
    source: &mut Source<'_>,
) -> FeatureOperation {
    let [first, ..] = moved else {
        return operation;
    };
    let FeatureOperation::Stored {
        origin,
        native_options,
        ..
    } = &mut operation
    else {
        return operation;
    };
    let map = first.map().filter(|map| {
        moved.iter().all(|body| {
            body.map()
                .is_some_and(|other| placements_agree(*map, other))
        })
    });
    let transform = map.and_then(crate::design::components::neutral_motion);
    if transform.is_none() {
        source.unread.push(UNREAD_PLACEMENT);
    }
    let picks = moved
        .iter()
        .filter_map(|body| i64::try_from(body.source.value).ok())
        .map(|suffix| read::named(PickTarget::Native { within: None }, suffix))
        .collect();
    *origin = StoredOrigin::Linked(Box::new(Link {
        source: Some(source.selection(picks, "the moved bodies")),
        transform,
        ..Link::new()
    }));
    native_options.insert(
        cadmpeg_ir::codec_name!("f3d:source_removed"),
        NativeOption::Bool(Dimension::Literal(true)),
    );
    operation
}

fn moved_options(moved: &[DesignMovedBody]) -> NativeOptions {
    let mut options = NativeOptions::new();
    if moved.is_empty() {
        return options;
    }
    let suffixes = moved
        .iter()
        .filter_map(|body| i64::try_from(body.source.value).ok())
        .map(|suffix| NativeOption::Integer(Dimension::Literal(suffix)))
        .collect();
    options.insert(
        cadmpeg_ir::codec_name!("f3d:moved_body_suffixes"),
        NativeOption::List(suffixes),
    );
    let maps = moved
        .iter()
        .map(|body| {
            let row = |row: [f64; 4]| {
                row.into_iter()
                    .map(|value| {
                        FiniteReal::new(value)
                            .map(|value| NativeOption::Real(Dimension::Literal(value)))
                    })
                    .collect::<Option<Vec<_>>>()
                    .map(NativeOption::List)
            };
            body.map()?
                .into_iter()
                .map(row)
                .collect::<Option<Vec<_>>>()
                .map(NativeOption::List)
        })
        .collect::<Option<Vec<_>>>();
    if let Some(maps) = maps {
        options.insert(
            cadmpeg_ir::codec_name!("f3d:moved_body_transforms_cm"),
            NativeOption::List(maps),
        );
    }
    options
}

fn outputs(source: &Source<'_>) -> Option<FeatureOperation> {
    source
        .read
        .outputs(source.scope)
        .filter(|outputs| !outputs.is_empty())
        .map(bodies)
}

pub(super) fn derived_base(source: &mut Source<'_>) -> Option<FeatureOperation> {
    let empty = source.scope.derived_base_without_bodies;
    let results = source.read.derived_bases(source.scope).and_then(|group| {
        group
            .scopes
            .iter()
            .map(|scope| Some(u64::from(scope.derived_base_owner?.result_body?.value)))
            .collect::<Option<Vec<_>>>()
    });
    let mut operation = results
        .and_then(|results| source.read.bound_bodies(source.scope, results))
        .map(bodies)
        .or_else(|| outputs(source))
        .or_else(|| empty.then(|| bodies(Vec::new())))?;
    let snapshot = source
        .scope
        .derived_base_source
        .as_ref()
        .is_some_and(|stored| stored.snapshot.is_some());
    let link = source
        .read
        .derived_context(source.scope)
        .map(|(context, led)| {
            let part = led.len() < context.scopes.len();
            (super::derived_context::linked(context, &led), part)
        });
    match (&mut operation, link) {
        (FeatureOperation::Stored { origin: base, .. }, Some((link, part))) => {
            *base = link.origin;
            source.assume(F3dLossCode::FeatureDerivedSourceAssumed, link.assumed);
            source.mark(link.field, cadmpeg_ir::Exactness::Inferred);
            source.unread.extend(link.unread);
            for element in link.unstated {
                source.unstated(element);
            }
            if part {
                source
                    .unread
                    .push("the sources of the other scopes of the derive record");
            }
            if !snapshot && !empty {
                source.unread.push(super::derived_context::UNREAD_FRAME);
            }
            source
                .unread
                .push(super::derived_context::UNREAD_ASSOCIATIVITY);
        }
        _ if snapshot => source.unread.push(UNREAD_SNAPSHOT_SOURCE),
        _ if empty => source.unread.push(UNREAD_SOURCE),
        _ => source.unread.push(UNREAD_DERIVE),
    }
    Some(operation)
}

/// Names the scopes that the group of a derived base feature leaves out. The
/// group places the feature, so this holds without an operation too.
pub(super) fn left_out(source: &mut Source<'_>, losses: &mut Vec<LossNote>) {
    let Some(group) = source.read.derived_bases(source.scope) else {
        return;
    };
    for other in &group.left_out {
        source.unstated(format!(
            "the body {} of the scope at record {}, which names the same owner",
            other.result_body, other.record_index
        ));
    }
    for (reason, why) in [
        (
            LeftOutReason::BodyHoldNotKnown,
            "the Design body map does not state that only a history holds the body of each",
        ),
        (
            LeftOutReason::BesideRepeatedOwner,
            "another scope repeats the reference of the owner",
        ),
    ] {
        let records = group
            .left_out
            .iter()
            .filter(|other| other.reason == reason)
            .map(|other| other.record_index.to_string())
            .collect::<NamedCount>();
        if !records.is_empty() {
            losses.push(source.assumption(
                F3dLossCode::FeatureDerivedBaseGroupAssumed,
                format_args!(
                    "the derived base scope(s) at record(s) {records} name its owner and are read as no part of it, because {why} (DR-122)"
                ),
            ));
        }
    }
}

pub(super) fn meshes(source: &mut Source<'_>) -> Option<FeatureOperation> {
    let meshes = source.read.meshes(source.scope);
    let tessellations = meshes
        .iter()
        .filter(|body| body.geometry_scope_record_index.is_none())
        .filter_map(|body| body.tessellation_id.as_deref())
        .filter_map(|id| cadmpeg_ir::ids::TessellationId::mint(id).ok())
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

pub(super) fn inline_mesh(source: &mut Source<'_>) -> Option<FeatureOperation> {
    let id = source
        .read
        .inline_mesh(source.scope)?
        .tessellation_id
        .clone();
    let tessellation = cadmpeg_ir::ids::TessellationId::mint(id).ok()?;
    Some(FeatureOperation::Stored {
        bodies: Some(Vec::new()),
        tessellations: vec![tessellation],
        origin: StoredOrigin::Base {},
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })
}

pub(super) fn form(source: &Source<'_>) -> Option<FeatureOperation> {
    let subds = source.read.cages(&source.scope.form_cages)?;
    (!subds.is_empty()).then(|| {
        FeatureOperation::Form(Box::new(Form::new(Topology {
            subds,
            ..Topology::default()
        })))
    })
}

#[cfg(test)]
mod tests;
