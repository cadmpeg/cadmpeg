// SPDX-License-Identifier: Apache-2.0
//! Swept protrusions (`docs/formats/solidedge.md` §5.3): a
//! `JMMultiSweepProtrusionFunction` feature names the trace curves and the
//! section profile, stated as a sweep of the section along the first trace
//! curve. Each further trace curve is a guide of the sweep. A trace curve is a
//! sketch profile, or edges of an earlier intersection curve.
//!
//! A feature whose traces or first section do not read stays unresolved and
//! adds `feature.extent-unread`.

use std::collections::BTreeMap;

use crate::construction_features::INTERSECTION_FUNCTION;
use crate::extents::{double_slot, output};
use crate::layout::{smooth_edge_proxy, sweep_scale};
use cadmpeg_core::decode::View;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::shared::Law;
use cadmpeg_ir::design::ops::swept::ScalingLaw;
use cadmpeg_ir::design::ops::swept::{SpineLimits, Sweep, SweepControls, SweepGuide, SweepSection};
use cadmpeg_ir::design::selection::OrderedSelection;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use crate::features::{feature_id, feature_indices, part_functions, Kind, Listed};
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

/// The counted name of a proxy that selects a run of smoothly joined edges.
const SMOOTH_EDGES_NAME: &[u8] = b"JMGetSmoothEdgeSeq\0";
/// Alternate counted names of edge-sequence proxies carrying stored edge geometry.
const SE_SMOOTH_EDGES_NAME: &[u8] = b"SEGetSmoothEdgeSeq\0";
const CONNECTED_EDGES_NAME: &[u8] = b"JMConnectedEdgeSeqBindFunc\0";

/// A read sweep.
struct Swept {
    operation: FeatureOperation,
    losses: Vec<LossNote>,
    /// Whether a stored operand is not in the operation.
    incomplete: bool,
}

/// A read trace curve.
struct Trace {
    selection: OrderedSelection,
    losses: Vec<LossNote>,
    /// Whether each stored edge of the curve is read.
    stated: bool,
}

/// Positions of listed features and earlier intersection curves for trace
/// curve lookup without scanning `listed` per operand.
struct ListedCurves {
    positions: BTreeMap<u32, usize>,
    intersections: BTreeMap<u32, usize>,
}

impl ListedCurves {
    fn from_listed(listed: &[Listed]) -> Self {
        let mut positions = BTreeMap::new();
        let mut intersections = BTreeMap::new();
        for (index, entry) in listed.iter().enumerate() {
            positions.insert(entry.object, index);
            if matches!(&entry.kind, Kind::Construction(Some(name)) if name == INTERSECTION_FUNCTION)
            {
                intersections.insert(entry.object, index);
            }
        }
        Self {
            positions,
            intersections,
        }
    }

    fn is_earlier_intersection(&self, owner: u32, curve: u32) -> bool {
        let Some(&owner_pos) = self.positions.get(&owner) else {
            return false;
        };
        self.intersections
            .get(&curve)
            .is_some_and(|&curve_pos| curve_pos < owner_pos)
    }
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
    curves: &ListedCurves,
    ir: &CadIr,
    owner_object: u32,
    id: u32,
    what: &str,
) -> Result<Trace, String> {
    let owner = &feature_id(owner_object);
    let proxy = cluster
        .object(id)
        .filter(|object| types.class_name(object.form, object.flags) == Some(PROXY_CLASS));
    let Some(proxy) = proxy else {
        let selection = profiles_selection(ir, cluster, types, owner, &[id], false, what)?;
        return Ok(Trace {
            selection,
            losses: Vec::new(),
            stated: true,
        });
    };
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
    if !curves.is_earlier_intersection(owner_object, curve) {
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

/// The sweep of the feature, and the losses of the operands it does not hold.
fn sweep(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    curves: &ListedCurves,
    ir: &CadIr,
    object: &Object<'_>,
    end: usize,
    cut: bool,
) -> Result<Swept, String> {
    let owner = &feature_id(object.id);
    let lists = sweep_profiles(object, end)
        .ok_or_else(|| "the feature block has no profile lists".to_owned())?;
    let (path, guides) = lists
        .traces
        .split_first()
        .ok_or_else(|| "the sweep stores no path profile".to_owned())?;
    let path = trace(cluster, types, curves, ir, object.id, *path, "path")?;
    let mut incomplete = !path.stated;
    let mut dropped = path.losses;
    let (section, further) = lists
        .sections
        .split_first()
        .ok_or_else(|| "the sweep stores no section profile".to_owned())?;
    let section = profiles_selection(ir, cluster, types, owner, &[*section], false, "section")?;
    let mut guide_curves = Vec::new();
    for guide in guides {
        let guide = trace(cluster, types, curves, ir, object.id, *guide, "guide")?;
        incomplete |= !guide.stated;
        dropped.extend(guide.losses);
        guide_curves.push(SweepGuide {
            path: guide.selection,
            extent: None,
        });
    }
    if !further.is_empty() {
        incomplete = true;
        dropped.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
            "the sweep states its first section; {} further section profile(s) stay sketches",
            further.len()
        )));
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
    let operation = FeatureOperation::Sweep(Box::new(Sweep {
        section: SweepSection::Profile(section),
        path: path.selection,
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
        output: output(cut),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    Ok(Swept {
        operation,
        losses: dropped,
        incomplete,
    })
}

/// State the sweep of each swept protrusion whose path, guides and section
/// read. A feature that does not read keeps its unresolved
/// operation and adds `feature.extent-unread`. A sweep that does
/// not hold each stored section and the scale is marked as incomplete.
pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let feature_indices = feature_indices(&ir.design.features);
    let curves = ListedCurves::from_listed(listed);
    for (object_id, function, object, end) in part_functions(cluster, types, listed, |function| {
        matches!(function, SWEEP_FUNCTION | SWEEP_CUTOUT_FUNCTION)
    }) {
        let id = feature_id(object_id);
        let cut = function == SWEEP_CUTOUT_FUNCTION;
        match sweep(cluster, types, &curves, ir, &object, end, cut) {
            Ok(swept) => {
                if let Some(feature) = feature_indices
                    .get(&id)
                    .and_then(|&index| ir.design.features.get_mut(index))
                {
                    feature.definition.operation = swept.operation;
                    if swept.incomplete {
                        feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
                    }
                }
                losses.extend(swept.losses);
            }
            Err(reason) => losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                "the sweep of feature object {object_id:#x} ({function}) does not read: {reason}; the \
                 feature stays unresolved"
            ))),
        }
    }
}

#[cfg(test)]
mod tests;
