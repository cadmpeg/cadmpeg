// SPDX-License-Identifier: Apache-2.0
//! Swept protrusions (`docs/formats/solidedge.md` §5.3): a
//! `JMMultiSweepProtrusionFunction` feature names the trace curves and the
//! section profile, stated as a sweep of the section along the first trace
//! curve. Each further trace curve is a guide of the sweep.
//!
//! A feature whose profiles are not stated sketches stays unresolved and adds
//! `feature.extent-unread`.

use std::collections::BTreeMap;

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::swept::{SpineLimits, Sweep, SweepControls, SweepGuide, SweepSection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

use crate::extents::{output, profile_selection, PART_CLASS};
use crate::features::{feature_id, function_span, Kind, Listed};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, Object, TypeTable};
use crate::sketches::{stated_sketch, sweep_profiles, SWEEP_FUNCTION};

fn sweep(
    ir: &CadIr,
    owner: &FeatureId,
    object: &Object<'_>,
    end: usize,
) -> Result<FeatureOperation, String> {
    let lists = sweep_profiles(object, end)
        .ok_or_else(|| "the feature block has no profile lists".to_owned())?;
    let (path, guides) = lists
        .traces
        .split_first()
        .ok_or_else(|| "the sweep stores no path profile".to_owned())?;
    let path = stated_sketch(ir, owner, *path, "path")?;
    let section = lists
        .sections
        .first()
        .ok_or_else(|| "the sweep stores no section profile".to_owned())?;
    let section = stated_sketch(ir, owner, *section, "section")?;
    let mut guide_curves = Vec::new();
    for guide in guides {
        let guide = stated_sketch(ir, owner, *guide, "guide")?;
        guide_curves.push(SweepGuide {
            path: profile_selection(&guide)?,
            extent: None,
        });
    }
    Ok(FeatureOperation::Sweep(Box::new(Sweep {
        section: SweepSection::Profile(profile_selection(&section)?),
        path: profile_selection(&path)?,
        controls: SweepControls {
            orientation: None,
            twist: None,
            scaling: None,
        },
        guides: guide_curves,
        extent: None,
        placement: None,
        limits: SpineLimits {
            start: None,
            end: None,
        },
        transition: None,
        output: output(false),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    })))
}

/// State the sweep of each swept protrusion whose path, guides and section
/// are stated sketches. A feature that does not read keeps its unresolved
/// operation and adds `feature.extent-unread`.
pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    for entry in listed {
        let Kind::Function(Some(function)) = &entry.kind else {
            continue;
        };
        if function != SWEEP_FUNCTION {
            continue;
        }
        let Some(object) = cluster.object(entry.object) else {
            continue;
        };
        if types.class_name(object.form, object.flags) != Some(PART_CLASS) {
            continue;
        }
        let Some((_, end)) = function_span(&object) else {
            continue;
        };
        let id = feature_id(entry.object);
        match sweep(ir, &id, &object, end) {
            Ok(operation) => {
                let further =
                    sweep_profiles(&object, end).is_some_and(|lists| lists.sections.len() > 1);
                if further {
                    losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                        "the sweep of feature object {:#x} states its first section; the further \
                         section profiles stay sketches",
                        entry.object
                    )));
                }
                if let Some(feature) = ir.design.features.iter_mut().find(|f| f.id == id) {
                    if further {
                        feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
                    }
                    feature.definition.operation = operation;
                }
            }
            Err(reason) => losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                "the sweep of feature object {:#x} ({function}) does not read: {reason}; the \
                 feature stays unresolved",
                entry.object
            ))),
        }
    }
}

#[cfg(test)]
mod tests;
