// SPDX-License-Identifier: Apache-2.0
//! Swept protrusions (`docs/formats/solidedge.md` §5.3): a
//! `JMMultiSweepProtrusionFunction` feature names the trace curves and the
//! section profile, stated as a sweep of the section along the first trace
//! curve. Each further trace curve is a guide of the sweep.
//!
//! A feature whose profiles are not stated sketches stays unresolved and adds
//! `feature.extent-unread`.

use std::collections::BTreeMap;

use crate::extents::double_slot;
use crate::layout::sweep_scale;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::shared::Law;
use cadmpeg_ir::design::ops::swept::ScalingLaw;
use cadmpeg_ir::design::ops::swept::{SpineLimits, Sweep, SweepControls, SweepGuide, SweepSection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use crate::extents::{output, profile_selection, PART_CLASS};
use crate::features::{feature_id, function_span, Kind, Listed};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, Object, TypeTable};
use crate::sketches::{stated_sketch, sweep_profiles, SWEEP_FUNCTION};

fn scale(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<Option<ScalingLaw>, String> {
    let start = double_slot(
        cluster,
        types,
        object,
        end,
        sweep_scale::START,
        "sweep start scale",
    )?;
    let finish = double_slot(
        cluster,
        types,
        object,
        end,
        sweep_scale::END,
        "sweep end scale",
    )?;
    if start == 1.0 && finish == 1.0 {
        return Ok(None);
    }
    let start = FiniteReal::new(start).ok_or_else(|| "non-finite sweep start scale".to_owned())?;
    let end = FiniteReal::new(finish).ok_or_else(|| "non-finite sweep end scale".to_owned())?;
    Ok(Some(ScalingLaw::Law(Law::Linear {
        start: Some(Dimension::Literal(start)),
        end: Some(Dimension::Literal(end)),
    })))
}

/// The sweep of the feature, and the losses of the operands it does not hold.
fn sweep(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    ir: &CadIr,
    owner: &FeatureId,
    object: &Object<'_>,
    end: usize,
) -> Result<(FeatureOperation, Vec<LossNote>), String> {
    let lists = sweep_profiles(object, end)
        .ok_or_else(|| "the feature block has no profile lists".to_owned())?;
    let (path, guides) = lists
        .traces
        .split_first()
        .ok_or_else(|| "the sweep stores no path profile".to_owned())?;
    let path = stated_sketch(ir, owner, *path, "path")?;
    let (section, further) = lists
        .sections
        .split_first()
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
    let mut dropped = Vec::new();
    if !further.is_empty() {
        dropped.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
            "the sweep states its first section; {} further section profile(s) stay sketches",
            further.len()
        )));
    }
    let scaling = match scale(cluster, types, object, lists.end) {
        Ok(value) => value,
        Err(reason) => {
            dropped.push(SolidEdgeLossCode::FeatureSweepScaleUnread.note(reason));
            None
        }
    };
    let operation = FeatureOperation::Sweep(Box::new(Sweep {
        section: SweepSection::Profile(profile_selection(&section)?),
        path: profile_selection(&path)?,
        controls: SweepControls {
            orientation: None,
            twist: None,
            scaling,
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
    }));
    Ok((operation, dropped))
}

/// State the sweep of each swept protrusion whose path, guides and section
/// are stated sketches. A feature that does not read keeps its unresolved
/// operation and adds `feature.extent-unread`. A sweep that does
/// not hold each stored section and the scale is marked as incomplete.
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
        match sweep(cluster, types, ir, &id, &object, end) {
            Ok((operation, dropped)) => {
                if let Some(feature) = ir.design.features.iter_mut().find(|f| f.id == id) {
                    feature.definition.operation = operation;
                    if !dropped.is_empty() {
                        feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
                    }
                }
                losses.extend(dropped);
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
