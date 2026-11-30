//! Owned sweep path references and generated circular sections.

mod paths;
mod read;

use super::component_paths::component_feature_precedes;
use super::scalars::FeatureObjectNames;
use crate::design_read::nodes::{Node, Role};
use crate::design_read::sketches::{Sketch, SketchEntity};
use crate::design_read::spatial_sketches::SpatialSketchEntity;
use crate::loss::SldprtLossCode;
use crate::records::{FeatureHistory, FeatureInputLane};
use cadmpeg_ir::features::profiles::PathRef;
use cadmpeg_ir::features::selections::SelectionMembers;
use cadmpeg_ir::features::sweeps::{
    GeneratedSweepSection, SolidSweepOperation, SweepCircularRegion, SweepSection, SweepShape,
};
use cadmpeg_ir::features::{Feature, FeatureDefinition, FeatureId, FeatureOperation};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::sketches::{SketchEntityId, SketchId, SpatialSketchEntityId, SpatialSketchId};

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
            let curves = paths::planar(lane, native)?;
            let assumed = assumptions(&curves);
            let mut ids = Vec::with_capacity(curves.len());
            let mut pending = Vec::new();
            for curve in curves {
                let mut represented = geometry.entities.iter().filter(|entity| {
                    entity.sketch == *sketch
                        && !entity.construction
                        && entity.native_ref.as_deref() == Some(curve.native.as_str())
                        && entity.geometry == curve.geometry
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
            let ids = SelectionMembers::try_from(ids).ok()?;
            geometry.entities.extend(pending);
            Some((SweepPath::Sketch(sketch.clone(), ids), assumed))
        }
        Role::SpatialSketch(Some(sketch)) => {
            let curves = paths::spatial(lane, native)?;
            let assumed = assumptions(&curves);
            let mut ids = Vec::with_capacity(curves.len());
            let mut pending = Vec::new();
            for curve in curves {
                let mut represented = geometry.spatial_entities.iter().filter(|entity| {
                    entity.sketch == *sketch
                        && !entity.construction
                        && entity.native_ref.as_deref() == Some(curve.native.as_str())
                        && entity.geometry == curve.geometry
                });
                if let Some(existing) = represented.next() {
                    if represented.next().is_some() {
                        return None;
                    }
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
                            .with_native_ref(Some(curve.native)),
                    );
                }
                ids.push(id);
            }
            let ids = SelectionMembers::try_from(ids).ok()?;
            geometry.spatial_entities.extend(pending);
            Some((SweepPath::SpatialSketch(sketch.clone(), ids), assumed))
        }
        _ => None,
    }
}

fn assumptions<G>(curves: &[paths::Curve<G>]) -> Vec<paths::Assumption> {
    let mut assumed = curves
        .iter()
        .filter_map(|curve| curve.assumed)
        .collect::<Vec<_>>();
    assumed.sort_unstable();
    assumed.dedup();
    assumed
}

fn same_curves<G: PartialEq>(
    left: Option<Vec<paths::Curve<G>>>,
    right: Option<Vec<paths::Curve<G>>>,
) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left
            .iter()
            .map(|curve| &curve.geometry)
            .eq(right.iter().map(|curve| &curve.geometry)),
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
        let Some(name) = names.of(record) else {
            votes.push((lane, None));
            continue;
        };
        let Ok(start) = usize::try_from(name.offset) else {
            votes.push((lane, None));
            continue;
        };
        let end = histories
            .iter()
            .flat_map(|history| &history.features)
            .filter_map(|candidate| names.of(candidate))
            .filter(|candidate| candidate.offset > name.offset)
            .filter_map(|candidate| usize::try_from(candidate.offset).ok())
            .min()
            .unwrap_or(lane.native_payload.len());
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

/// The path of a sweep.
pub(crate) enum SweepPath {
    /// Curves of a planar sketch.
    Sketch(SketchId, SelectionMembers<SketchEntityId>),
    /// Curves of a spatial sketch.
    SpatialSketch(SpatialSketchId, SelectionMembers<SpatialSketchEntityId>),
    /// The path record, which does not resolve to the curves of a sketch.
    Record(String),
}

/// What the lanes state of a sweep.
pub(crate) struct Sweep {
    feature: FeatureId,
    record: String,
    /// The path, where the record of the sweep states none.
    path: Option<SweepPath>,
    /// The feature whose curves the path names.
    producer: Option<FeatureId>,
    /// The outer radius of a generated circular section.
    radius: Option<PositiveLength>,
}

/// Read the sweeps of `nodes`, adding to `geometry` the path curves that its
/// sketches lack.
pub(crate) fn sweeps(
    nodes: &[Node],
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
    mut geometry: Geometry<'_>,
    losses: &mut Vec<LossNote>,
) -> Vec<Sweep> {
    let records = crate::records::HistoryFeatures::new(histories);
    let mut sweeps = Vec::new();
    for node in nodes {
        let Role::Sweep { path: has_path, .. } = node.role else {
            continue;
        };
        let Some(record) = records.get(node.native_ref.as_str()) else {
            continue;
        };
        if !matches!(
            record.input_class.as_deref(),
            Some("moSweep_c" | "moSweepCut_c" | "moSweepRefSurface_c")
        ) {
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
        let mut path = None;
        let mut producer_node = None;
        if !has_path {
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
            producer_node = selected.map(|producer| producer.id.clone());
            let (read, assumed) = resolved.unwrap_or_else(|| {
                losses.push(
                    SldprtLossCode::FeatureSweepPathRetained
                        .note(format!("{} retains its path record {native}.", node.id)),
                );
                (SweepPath::Record(native), Vec::new())
            });
            path = Some(read);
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
                });
            }
            if operand.header_assumed {
                losses.push(SldprtLossCode::FeatureSweepPathHeaderAssumed.note(format!(
                    "{} reads its path component source after a u32 header word.",
                    node.id
                )));
            }
        }
        sweeps.push(Sweep {
            feature: node.id.clone(),
            record: record.id.clone(),
            path,
            producer: producer_node,
            radius: operand
                .radius_mm
                .filter(|_| record.input_class.as_deref() != Some("moSweepRefSurface_c"))
                .and_then(PositiveLength::new),
        });
    }
    sweeps
}

/// Give the features of `features` the paths and the circular sections of
/// `sweeps`.
pub(crate) fn bind(features: &mut [Feature], sweeps: Vec<Sweep>, losses: &mut Vec<LossNote>) {
    for sweep in sweeps {
        let Some(feature) = features
            .iter_mut()
            .find(|feature| feature.id == sweep.feature)
        else {
            continue;
        };
        let circular = sweep
            .radius
            .and_then(|radius| SweepCircularRegion::new(radius, None).ok());
        feature.evaluation.edit(|definition, _| {
            if let FeatureDefinition::Operation(FeatureOperation::Sweep { shape, path, .. }) =
                definition
            {
                match sweep.path {
                    Some(SweepPath::Sketch(sketch, curves)) => {
                        *path = Some(PathRef::SketchCurves { sketch, curves });
                    }
                    Some(SweepPath::SpatialSketch(sketch, curves)) => {
                        *path = Some(PathRef::SpatialSketchCurves { sketch, curves });
                    }
                    Some(SweepPath::Record(record)) => *path = Some(PathRef::Native(record)),
                    None => {}
                }
                if let Some(region) = circular {
                    let op = match shape {
                        SweepShape::Solid { op, .. } => *op,
                        _ => SolidSweepOperation::Join,
                    };
                    let reading = if op == SolidSweepOperation::Join {
                        "with Merge enabled"
                    } else {
                        "without a Merge reading and keeps its recorded Boolean operation"
                    };
                    losses.push(SldprtLossCode::FeatureSweepMergeAssumed.note(format!(
                        "{} reads the generated solid sweep {reading}.",
                        sweep.record
                    )));
                    *shape = SweepShape::Solid {
                        op,
                        section: SweepSection::Generated(GeneratedSweepSection::CircularRegion {
                            region,
                        }),
                        sections: Vec::new(),
                    };
                }
            }
        });
        feature.dependencies.extend(sweep.producer);
    }
}
#[cfg(test)]
mod tests;
