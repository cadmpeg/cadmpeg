//! Owned sweep path references and generated circular sections.

mod paths;
pub(super) mod read;

use super::component_paths::component_feature_precedes;
use super::scalars::FeatureObjectNames;
use super::selections::holds_short_component_source;
use crate::design_read::nodes::{Node, Role};
use crate::design_read::sketches::{Sketch, SketchEntity};
use crate::design_read::spatial_sketches::SpatialSketchEntity;
use crate::design_read::SweepPath;
use crate::loss::SldprtLossCode;
use crate::records::{FeatureHistory, FeatureInputLane};
use cadmpeg_ir::design::ids::{SketchEntityId, SpatialSketchEntityId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveLength;
use std::collections::{HashMap, HashSet};

pub(crate) struct Geometry<'a> {
    pub(crate) sketches: &'a [Sketch],
    pub(crate) entities: &'a mut Vec<SketchEntity>,
    pub(crate) spatial_entities: &'a mut Vec<SpatialSketchEntity>,
}

fn producer<'a>(
    source: u32,
    consumer: &crate::records::Feature,
    histories: &'a [FeatureHistory],
) -> Option<&'a crate::records::Feature> {
    let mut candidates = histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|feature| {
            feature.source_value() == Some(source) && feature.parent == consumer.parent
        });
    let feature = candidates.next()?;
    (candidates.next().is_none() && component_feature_precedes(feature.into(), consumer.into()))
        .then_some(feature)
}

fn bind_path(
    producer: &Node,
    native: &str,
    lane: &FeatureInputLane,
    geometry: &mut Geometry<'_>,
) -> Option<(SweepPath, Vec<paths::Assumption>)> {
    match &producer.role {
        Role::Sketch(Some(sketch)) => {
            geometry
                .sketches
                .iter()
                .find(|value| &value.id == sketch)?
                .resolved_placement()?;
            let read = paths::planar(lane, native)?;
            let assumed = assumptions(&read);
            let mut ids = Vec::with_capacity(read.curves.len());
            let mut pending = Vec::new();
            for curve in read.curves {
                let mut represented = geometry.entities.iter().filter(|entity| {
                    entity.sketch == *sketch
                        && !entity.construction
                        && entity.native_ref.as_deref() == Some(curve.native.as_str())
                        && paths::same_curve(&entity.geometry, &curve.geometry)
                });
                if let Some(existing) = represented.next() {
                    if represented.next().is_some() {
                        return None;
                    }
                    ids.push(existing.id().clone());
                    continue;
                }
                let id = SketchEntityId::mint(format!(
                    "{}:sweep-path:{}",
                    sketch.as_str(),
                    curve.offset
                ))
                .ok()?;
                if let Some(existing) = geometry.entities.iter().find(|entity| entity.id() == &id) {
                    if existing.geometry != curve.geometry || existing.sketch != *sketch {
                        return None;
                    }
                } else {
                    pending.push(
                        SketchEntity::new(id.clone(), sketch.clone(), curve.geometry)
                            .with_native_ref(Some(curve.native)),
                    );
                }
                ids.push(id);
            }
            if ids.is_empty() || ids.iter().collect::<HashSet<_>>().len() != ids.len() {
                return None;
            }
            geometry.entities.extend(pending);
            Some((SweepPath::Planar(ids), assumed))
        }
        Role::SpatialSketch(Some(sketch)) => {
            let read = paths::spatial(lane, native)?;
            let assumed = assumptions(&read);
            let mut ids = Vec::with_capacity(read.curves.len());
            let mut pending = Vec::new();
            for curve in read.curves {
                let mut represented = geometry.spatial_entities.iter_mut().filter(|entity| {
                    entity.sketch == *sketch
                        && entity.construction != Some(true)
                        && entity.native_ref.as_deref() == Some(curve.native.as_str())
                        && entity.geometry == curve.geometry
                });
                if let Some(existing) = represented.next() {
                    if represented.next().is_some() {
                        return None;
                    }
                    existing.construction = Some(false);
                    ids.push(existing.id().clone());
                    continue;
                }
                let id = SpatialSketchEntityId::mint(format!(
                    "{}:sweep-path:{}",
                    sketch.as_str(),
                    curve.offset
                ))
                .ok()?;
                if let Some(existing) = geometry
                    .spatial_entities
                    .iter()
                    .find(|entity| entity.id() == &id)
                {
                    if existing.geometry != curve.geometry || existing.sketch != *sketch {
                        return None;
                    }
                } else {
                    pending.push(
                        SpatialSketchEntity::new(id.clone(), sketch.clone(), curve.geometry)
                            .with_construction(false)
                            .with_native_ref(Some(curve.native)),
                    );
                }
                ids.push(id);
            }
            if ids.is_empty() || ids.iter().collect::<HashSet<_>>().len() != ids.len() {
                return None;
            }
            geometry.spatial_entities.extend(pending);
            Some((SweepPath::Spatial(ids), assumed))
        }
        _ => None,
    }
}

fn assumptions<G>(read: &paths::ReadPath<G>) -> Vec<paths::Assumption> {
    let mut assumed = read
        .curves
        .iter()
        .filter_map(|curve| curve.assumed)
        .collect::<Vec<_>>();
    if read.orientation_assumed {
        assumed.push(paths::Assumption::Orientation);
    }
    assumed.sort_unstable();
    assumed.dedup();
    assumed
}

fn same_curves<G: PartialEq>(
    left: Option<paths::ReadPath<G>>,
    right: Option<paths::ReadPath<G>>,
) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => {
            left.orientation_assumed == right.orientation_assumed
                && left
                    .curves
                    .iter()
                    .map(|curve| &curve.geometry)
                    .eq(right.curves.iter().map(|curve| &curve.geometry))
        }
        _ => false,
    }
}

fn agrees(
    producer: &Node,
    native: &str,
    first: &FeatureInputLane,
    other: &FeatureInputLane,
) -> bool {
    match producer.role {
        Role::Sketch(_) => same_curves(paths::planar(first, native), paths::planar(other, native)),
        Role::SpatialSketch(_) => {
            same_curves(paths::spatial(first, native), paths::spatial(other, native))
        }
        _ => false,
    }
}

/// The bytes of `lane` from the name record of `record` to the next name
/// record of a history feature.
fn object_span(
    record: &crate::records::Feature,
    histories: &[FeatureHistory],
    lane: &FeatureInputLane,
    names: &FeatureObjectNames<'_>,
) -> Option<(usize, usize)> {
    let name = names.of(record)?;
    let start = usize::try_from(name.offset).ok()?;
    let end = histories
        .iter()
        .flat_map(|history| &history.features)
        .filter_map(|candidate| names.of(candidate))
        .filter(|candidate| candidate.offset > name.offset)
        .filter_map(|candidate| usize::try_from(candidate.offset).ok())
        .min()
        .unwrap_or(lane.native_payload.len());
    Some((start, end))
}

/// Whether a lane names a sketch of the sweep `record` through a component
/// source record at the short-prefix placement.
fn short_source(
    record: &crate::records::Feature,
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
) -> bool {
    lanes.iter().any(|lane| {
        let names = FeatureObjectNames::new(&lane.names);
        object_span(record, histories, lane, &names).is_some_and(|(start, end)| {
            holds_short_component_source(&lane.native_payload, start, end)
        })
    })
}

/// The path operand each lane that holds `record` stores, and whether a lane
/// holds one that does not read.
fn votes<'a>(
    record: &crate::records::Feature,
    histories: &[FeatureHistory],
    lanes: &'a [FeatureInputLane],
) -> (Vec<(&'a FeatureInputLane, Option<read::Operand>)>, bool) {
    let mut votes = Vec::new();
    let mut unreadable = false;
    for lane in lanes {
        let names = FeatureObjectNames::new(&lane.names);
        if !names.has_candidate(record) {
            continue;
        }
        let Some((start, end)) = object_span(record, histories, lane, &names) else {
            votes.push((lane, None));
            continue;
        };
        let operand = read::path(lane, start, end);
        unreadable |= operand.is_none()
            && lane.classes.iter().any(|class| {
                class.name == "moWireContact_c"
                    && usize::try_from(class.offset)
                        .is_ok_and(|offset| (start..end).contains(&offset))
            });
        votes.push((lane, operand));
    }
    (votes, unreadable)
}

/// The operands of a sweep that its lanes store.
pub(crate) struct SweepOperands {
    /// The record whose sketch or curve is the path.
    pub(crate) path: Option<String>,
    /// The radius of a generated circular section.
    pub(crate) radius: Option<PositiveLength>,
}

/// The operands of the sweep `record` that every lane that holds it stores.
pub(crate) fn operands(
    record: &crate::records::Feature,
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
) -> Option<SweepOperands> {
    let (votes, _) = votes(record, histories, lanes);
    let operand = votes.first()?.1.as_ref()?;
    if votes
        .iter()
        .any(|(_, candidate)| candidate.as_ref() != Some(operand))
    {
        return None;
    }
    let source = operand.source;
    Some(SweepOperands {
        path: source
            .and_then(|source| producer(source, record, histories))
            .map(|feature| feature.id.clone()),
        radius: operand.radius_mm.and_then(PositiveLength::new),
    })
}

/// Read the sweeps of `nodes`, adding to `geometry` the path curves that its
/// sketches lack.
pub(crate) fn sweeps(
    nodes: &[Node],
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
    mut geometry: Geometry<'_>,
    losses: &mut Vec<LossNote>,
) -> HashMap<String, SweepPath> {
    let mut result = HashMap::new();
    let records = crate::records::HistoryFeatures::new(histories);
    for node in nodes {
        let Role::Sweep { path: has_path, .. } = node.role else {
            continue;
        };
        let Some(record) = records.get(node.native_ref.as_str()) else {
            continue;
        };
        let sweep_class = matches!(
            record.input_class.as_deref(),
            Some("moSweep_c" | "moSweepCut_c" | "moSweepRefSurface_c")
        );
        if sweep_class && short_source(record, histories, lanes) {
            losses.push(
                SldprtLossCode::FeatureComponentSourceFormAssumed.note(format!(
                "{} names its section or path sketch through a short component source placement.",
                node.id
            )),
            );
        }
        if has_path {
            result.insert(record.id.clone(), SweepPath::Direct);
            continue;
        }
        result.insert(record.id.clone(), SweepPath::Unread);
        if !sweep_class {
            continue;
        }
        let (votes, unreadable) = votes(record, histories, lanes);
        let Some((lane, Some(operand))) = votes.first() else {
            if unreadable {
                losses.push(SldprtLossCode::FeatureSweepPathRetained.note(format!(
                    "{} retains its unreadable sweep path records.",
                    node.id
                )));
            }
            continue;
        };
        if votes
            .iter()
            .any(|(_, candidate)| candidate.as_ref() != Some(operand))
        {
            losses.push(SldprtLossCode::FeatureSweepPathRetained.note(format!(
                "{} retains disagreeing sweep path records.",
                node.id
            )));
            continue;
        }
        let lane_key = lane
            .id
            .rsplit_once('#')
            .map_or(lane.id.as_str(), |(_, key)| key);
        let native = format!(
            "sldprt:feature-input:sweep-path:{lane_key}:{}",
            operand.offset
        );
        let selected = operand
            .source
            .and_then(|source| producer(source, record, histories));
        let selected = selected.and_then(|selected| {
            let mut matches = nodes.iter().filter(|node| node.native_ref == selected.id);
            let node = matches.next()?;
            matches.next().is_none().then_some(node)
        });
        let resolved = selected.and_then(|producer| {
            if !matches!(producer.role, Role::Sketch(_) | Role::SpatialSketch(_)) {
                return Some((SweepPath::Direct, Vec::new()));
            }
            let native = producer.native_ref.as_str();
            if votes
                .iter()
                .skip(1)
                .any(|(other, _)| !agrees(producer, native, lane, other))
            {
                return None;
            }
            bind_path(producer, native, lane, &mut geometry)
        });
        let (path, assumed) = resolved.unwrap_or_else(|| {
            losses.push(
                SldprtLossCode::FeatureSweepPathRetained
                    .note(format!("{} retains its path record {native}.", node.id)),
            );
            (SweepPath::Unread, Vec::new())
        });
        result.insert(record.id.clone(), path);
        for assumption in assumed {
            losses.push(match assumption {
                paths::Assumption::IndexBasis => {
                    SldprtLossCode::SketchPointRecordIndexBasisAssumed.note(format!(
                        "{} reads path curve records on locus 05 00 01 00 by assumed zero-based point-record positions in their sgSketch.",
                        node.id
                    ))
                }
                paths::Assumption::Roster => {
                    SldprtLossCode::FeatureSweepPathRosterAssumed.note(format!(
                        "{} reads path-line endpoints as positions in its sketch point roster.",
                        node.id
                    ))
                }
                paths::Assumption::Orientation => {
                    SldprtLossCode::FeatureSweepPathOrientationAssumed.note(format!(
                        "{} reads a path whose stored curve directions are not one open chain.",
                        node.id
                    ))
                }
            });
        }
        if operand.header_assumed {
            losses.push(SldprtLossCode::FeatureSweepPathHeaderAssumed.note(format!(
                "{} reads its path component source after a u32 header word.",
                node.id
            )));
        }
    }
    result
}
#[cfg(test)]
mod tests;
