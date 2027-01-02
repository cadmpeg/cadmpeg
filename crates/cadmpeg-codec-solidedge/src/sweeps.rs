// SPDX-License-Identifier: Apache-2.0
//! Swept protrusions (`docs/formats/solidedge.md` §5.3): a
//! `JMMultiSweepProtrusionFunction` feature names the trace curves and the
//! section profiles, stated as a sweep of one section along the first trace
//! curve, or as a loft of several sections with that curve as its spine. Each
//! further trace curve is a guide. A trace curve is a sketch profile, or edges
//! of an earlier intersection curve.
//!
//! A feature whose traces or sections do not read stays unresolved and
//! adds `feature.extent-unread`.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use crate::extents::{output, FeatureSlots};
use crate::feature_list::{
    feature_id, project_part_functions, Kind, Listed, ListedIndex, INTERSECTION_FUNCTION,
};
use crate::layout::{smooth_edge_proxy, sweep_scale};
use crate::slots::ScalarSlot::Double;
use cadmpeg_core::decode::View;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::shared::Law;
use cadmpeg_ir::design::ops::swept::{
    Guide, Loft, LoftShape, ScalingLaw, Section, Spine, SpineLimits, Sweep, SweepControls,
    SweepGuide, SweepSection,
};
use cadmpeg_ir::design::selection::OrderedSelection;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use crate::loss::SolidEdgeLossCode;
use crate::proxy::{counted_name_end, curve_path, edge_selection, has_counted_name, PROXY_CLASS};
use crate::psm::{Cluster, Object, TypeTable};
use crate::sketches::{profiles_selection, sweep_profiles, SWEEP_CUTOUT_FUNCTION, SWEEP_FUNCTION};
use cadmpeg_ir::design::selection::Picks;

fn scale(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<Option<ScalingLaw>, String> {
    let slots = FeatureSlots::new(cluster, types, object, end);
    let start = slots.scalar(sweep_scale::START, "sweep start scale", Double)?;
    let finish = slots.scalar(sweep_scale::END, "sweep end scale", Double)?;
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

const SMOOTH_EDGES_NAME: &[u8] = b"JMGetSmoothEdgeSeq\0";
const SE_SMOOTH_EDGES_NAME: &[u8] = b"SEGetSmoothEdgeSeq\0";
const CONNECTED_EDGES_NAME: &[u8] = b"JMConnectedEdgeSeqBindFunc\0";

struct Trace {
    selection: OrderedSelection,
    losses: Vec<LossNote>,
    stated: bool,
}

/// Whether `curve` is an intersection curve that is listed before `owner`.
fn is_earlier_intersection(listed: &ListedIndex<'_>, owner: u32, curve: u32) -> bool {
    matches!(listed.kind(curve), Some(Kind::Construction(Some(name))) if name == INTERSECTION_FUNCTION)
        && listed.lists_before(curve, owner)
}

fn curve_losses(owner: &FeatureId, what: &str, message: String, stated: bool) -> Vec<LossNote> {
    let mut losses = vec![SolidEdgeLossCode::FeatureSweepCurvePathAssumed.note(message)];
    if !stated {
        losses.push(SolidEdgeLossCode::FeatureSelectionUnread.note(format!(
            "the {what} of {owner}: a record of the edge object does not read"
        )));
    }
    losses
}

/// The trace curve `id` of the sweep `owner`: a stated sketch, or edges of an
/// earlier intersection curve (§5.3).
fn trace(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &ListedIndex<'_>,
    ir: &CadIr,
    owner_object: u32,
    id: u32,
    what: &str,
) -> Result<Trace, String> {
    let owner = &feature_id(owner_object);
    let proxy = cluster.object_of_class(types, id, PROXY_CLASS);
    let Some(proxy) = proxy else {
        let selection = profiles_selection(ir, cluster, types, owner, &[id], false, what)?;
        return Ok(Trace {
            selection,
            losses: Vec::new(),
            stated: true,
        });
    };
    cluster.charge_scan(&proxy)?;
    let Some(curve) = counted_name_end(proxy.bytes, SMOOTH_EDGES_NAME)
        .and_then(|end| end.checked_add(smooth_edge_proxy::FEATURE))
        .and_then(|at| View::u32_le_at(proxy.bytes, at))
    else {
        if has_counted_name(proxy.bytes, SE_SMOOTH_EDGES_NAME)
            || has_counted_name(proxy.bytes, CONNECTED_EDGES_NAME)
        {
            let (selection, stated) = edge_selection(&proxy);
            if matches!(selection.picks, Picks::Unread) {
                return Err(format!("the {what} proxy stores no readable edge"));
            }
            let message = format!(
                "the {what} of {owner} is read as the stored edges of topology proxy {id:#x} \
                 without a link to its creating feature"
            );
            return Ok(Trace {
                selection,
                losses: curve_losses(owner, what, message, stated),
                stated,
            });
        }
        return Err(format!(
            "the {what} proxy does not name the feature of its edges"
        ));
    };
    if !is_earlier_intersection(listed, owner_object, curve) {
        return Err(format!(
            "the {what} proxy names feature object {curve:#x}, which is not an earlier \
             intersection curve"
        ));
    }
    let (selection, stated) = curve_path(&proxy, &feature_id(curve))?;
    let message = format!(
        "the {what} of {owner} is read as the stored edges of the curve of feature object \
         {curve:#x}"
    );
    Ok(Trace {
        selection,
        losses: curve_losses(owner, what, message, stated),
        stated,
    })
}

fn sweep(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &ListedIndex<'_>,
    ir: &CadIr,
    object: &Object<'_>,
    end: usize,
    cut: bool,
) -> Result<(FeatureOperation, bool, Vec<LossNote>), String> {
    let owner = &feature_id(object.id);
    let lists = sweep_profiles(object, end)
        .ok_or_else(|| "the feature block has no profile lists".to_owned())?;
    let (path, guides) = lists
        .traces
        .split_first()
        .ok_or_else(|| "the sweep stores no path profile".to_owned())?;
    let path = trace(cluster, types, listed, ir, object.id, *path, "path")?;
    let mut incomplete = !path.stated;
    let mut dropped = path.losses;
    let mut sections = Vec::new();
    let mut has_readable_section = false;
    for id in &lists.sections {
        match profiles_selection(ir, cluster, types, owner, &[*id], false, "section") {
            Ok(selection) => {
                has_readable_section = true;
                sections.push(selection);
            }
            Err(reason) => {
                incomplete = true;
                dropped.push(SolidEdgeLossCode::FeatureSelectionUnread.note(format!(
                    "a section of sweep feature object {:#x} does not read: {reason}; the sweep keeps its other sections",
                    object.id
                )));
                sections.push(cadmpeg_ir::design::selection::Selection::new(
                    cadmpeg_ir::design::selection::Anchor::Input,
                    cadmpeg_ir::design::selection::Picks::Unread,
                ));
            }
        }
    }
    if !has_readable_section {
        return Err("the sweep stores no readable section profile".to_owned());
    }
    let mut guide_curves = Vec::new();
    for guide in guides {
        match trace(cluster, types, listed, ir, object.id, *guide, "guide") {
            Ok(guide) => {
                incomplete |= !guide.stated;
                dropped.extend(guide.losses);
                guide_curves.push(guide.selection);
            }
            Err(reason) => {
                incomplete = true;
                dropped.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                    "the guide of sweep feature object {:#x} does not read: {reason}; the sweep states its path, section and other guides",
                    object.id
                )));
            }
        }
    }
    let scaling = match scale(cluster, types, object, lists.end) {
        Ok(value) => value,
        Err(reason) => {
            incomplete = true;
            dropped.push(
                SolidEdgeLossCode::FeatureSweepScaleUnread
                    .note(format!("feature object {:#x}: {reason}", object.id)),
            );
            None
        }
    };
    let controls = SweepControls {
        scaling,
        ..SweepControls::new()
    };
    let last = sections
        .pop()
        .ok_or_else(|| "the sweep stores no section profile".to_owned())?;
    let operation = if sections.is_empty() {
        FeatureOperation::Sweep(Box::new(Sweep {
            guides: guide_curves.into_iter().map(SweepGuide::new).collect(),
            ..Sweep::new(
                SweepSection::Profile(last),
                path.selection,
                controls,
                SpineLimits::new(),
                output(cut),
            )
        }))
    } else {
        sections.push(last);
        FeatureOperation::Loft(Box::new(Loft {
            sections: sections.into_iter().map(Section::of).collect(),
            spine: Some(Spine::Path {
                path: path.selection,
                controls: Box::new(controls),
            }),
            guides: guide_curves.into_iter().map(Guide::new).collect(),
            ..Loft::new(LoftShape::new(), output(cut))
        }))
    };
    Ok((operation, incomplete, dropped))
}

pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let index = ListedIndex::from_listed(listed);
    project_part_functions(
        cluster,
        types,
        listed,
        |function| matches!(function, SWEEP_FUNCTION | SWEEP_CUTOUT_FUNCTION),
        ir,
        losses,
        |_, function, object, end, ir, losses| {
            let cut = function == SWEEP_CUTOUT_FUNCTION;
            let (operation, incomplete, dropped) =
                sweep(cluster, types, &index, ir, object, end, cut).map_err(|reason| {
                    (
                        SolidEdgeLossCode::FeatureExtentUnread,
                        format!(
                            "the sweep of feature object {:#x} ({function}) does not read: {reason}; the \
                             feature stays unresolved",
                            object.id
                        ),
                    )
                })?;
            losses.extend(dropped);
            Ok((operation, incomplete))
        },
    );
}

#[cfg(test)]
mod tests;
