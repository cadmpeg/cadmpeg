//! Owned sweep path references and generated circular sections.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

pub(crate) mod paths;
pub(super) mod read;
pub(super) mod section;

use super::profiles::ExactProfiles;
use super::scalars::LaneObjects;
use super::selections::{
    contradicting_sources_at, header_word_source_at, short_component_source_at,
};
use super::stream_votes::StreamVotes;
use super::terminations::sweep_source_feature;
use crate::carchive::reader::SweepTwist;
use crate::design_read::nodes::{Node, Role};
use crate::design_read::sketches::{Sketch, SketchEntity};
use crate::design_read::spatial_sketches::SpatialSketchEntity;
use crate::design_read::SweepPath;
use crate::loss::SldprtLossCode;
use crate::records::{Feature, FeatureHistory, FeatureInputLane};
use crate::sole::{sole, unanimous_by};
use cadmpeg_ir::design::ids::{FeatureId, SketchEntityId, SpatialSketchEntityId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveLength;
use std::collections::{BTreeSet, HashMap};

pub(crate) struct Geometry<'a> {
    pub(crate) sketches: &'a [Sketch],
    pub(crate) entities: &'a mut Vec<SketchEntity>,
    pub(crate) spatial_entities: &'a mut Vec<SpatialSketchEntity>,
}

fn bind<E, G>(
    entities: &mut Vec<E>,
    curves: Vec<paths::Curve<G>>,
    represents: impl Fn(&E, &paths::Curve<G>) -> bool,
    entity: impl Fn(paths::Curve<G>) -> Option<E>,
    same: impl Fn(&E, &E) -> Option<bool>,
) -> Option<Vec<usize>> {
    let mut bound = Vec::new();
    let mut added = Vec::new();
    for curve in curves {
        let mut represented = (0..entities.len()).filter(|at| represents(&entities[*at], &curve));
        let position = if let Some(position) = represented.next() {
            if represented.next().is_some() {
                return None;
            }
            position
        } else {
            let entity = entity(curve)?;
            let known = entities
                .iter()
                .chain(&added)
                .enumerate()
                .find_map(|(at, known)| Some((at, same(known, &entity)?)));
            match known {
                Some((at, true)) => at,
                Some((_, false)) => return None,
                None => {
                    let index = entities.len().checked_add(added.len())?;
                    added.push(entity);
                    index
                }
            }
        };
        if bound.contains(&position) {
            return None;
        }
        bound.push(position);
    }
    if bound.is_empty() {
        return None;
    }
    entities.extend(added);
    Some(bound)
}

fn bind_path(
    producer: &Node,
    native: &str,
    lane: &FeatureInputLane,
    geometry: &mut Geometry<'_>,
    classes: Option<&HashMap<u16, String>>,
) -> Option<(SweepPath, Vec<paths::Assumption>)> {
    let identifier = |sketch: &str, offset: usize| format!("{sketch}:sweep-path:{offset}");
    match &producer.role {
        Role::Sketch(Some(sketch)) => {
            geometry
                .sketches
                .iter()
                .find(|value| &value.id == sketch)?
                .resolved_placement()?;
            let read = paths::planar(lane, native, classes)?;
            let assumed = assumptions(&read);
            let bound = bind(
                geometry.entities,
                read.curves,
                |entity, curve| {
                    entity.sketch == *sketch
                        && !entity.construction
                        && entity.native_ref.as_deref() == Some(curve.native.as_str())
                        && paths::same_curve(&entity.geometry, &curve.geometry)
                },
                |curve| {
                    let id =
                        SketchEntityId::mint(identifier(sketch.as_str(), curve.offset)).ok()?;
                    Some(
                        SketchEntity::new(id, sketch.clone(), curve.geometry)
                            .with_native_ref(Some(curve.native)),
                    )
                },
                |known, new| {
                    (known.id() == new.id()).then(|| {
                        known.sketch == new.sketch
                            && paths::same_curve(&known.geometry, &new.geometry)
                    })
                },
            )?;
            let ids = bound
                .into_iter()
                .map(|at| geometry.entities[at].id().clone())
                .collect();
            Some((SweepPath::Planar(ids), assumed))
        }
        Role::SpatialSketch(Some(sketch)) => {
            let read = paths::spatial(lane, native)?;
            let assumed = assumptions(&read);
            let bound = bind(
                geometry.spatial_entities,
                read.curves,
                |entity, curve| {
                    entity.sketch == *sketch
                        && entity.construction != Some(true)
                        && entity.native_ref.as_deref() == Some(curve.native.as_str())
                        && paths::same_line(&entity.geometry, &curve.geometry)
                },
                |curve| {
                    let id = SpatialSketchEntityId::mint(identifier(sketch.as_str(), curve.offset))
                        .ok()?;
                    Some(
                        SpatialSketchEntity::new(id, sketch.clone(), curve.geometry)
                            .with_construction(false)
                            .with_native_ref(Some(curve.native)),
                    )
                },
                |known, new| {
                    (known.id() == new.id()).then(|| {
                        known.sketch == new.sketch
                            && paths::same_line(&known.geometry, &new.geometry)
                    })
                },
            )?;
            let ids = bound
                .into_iter()
                .map(|at| {
                    let entity = &mut geometry.spatial_entities[at];
                    entity.construction = Some(false);
                    entity.id().clone()
                })
                .collect();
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

fn same_curves<G>(
    left: Option<paths::ReadPath<G>>,
    right: Option<paths::ReadPath<G>>,
    same: impl Fn(&G, &G) -> bool,
) -> bool {
    left.zip(right).is_some_and(|(left, right)| {
        left.orientation_assumed == right.orientation_assumed
            && left.curves.len() == right.curves.len()
            && left
                .curves
                .iter()
                .zip(&right.curves)
                .all(|(left, right)| same(&left.geometry, &right.geometry))
    })
}

fn agrees<'map>(
    producer: &Node,
    native: &str,
    first: &FeatureInputLane,
    other: &FeatureInputLane,
    classes: &impl Fn(&str) -> Option<&'map HashMap<u16, String>>,
) -> bool {
    match producer.role {
        Role::Sketch(_) => same_curves(
            paths::planar(first, native, classes(first.id.as_str())),
            paths::planar(other, native, classes(other.id.as_str())),
            paths::same_curve,
        ),
        Role::SpatialSketch(_) => same_curves(
            paths::spatial(first, native),
            paths::spatial(other, native),
            paths::same_line,
        ),
        _ => false,
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct SourceForms {
    /// The section it uses, or its path, names its sketch at prefix +41.
    short: bool,
    /// The section it uses names its sketch after a u32 header word.
    section_header: bool,
    /// The section it uses holds two complete source records that name different sketches.
    section_contradicted: bool,
}

fn source_forms(record: &Feature, lanes: &LaneObjects<'_>) -> SourceForms {
    let mut forms = SourceForms::default();
    for (lane, objects) in lanes.iter() {
        let path = objects.span(record).and_then(|object| {
            let prefix = read::path_prefix(lane, object.clone())?;
            Some((&lane.native_payload[..object.end], prefix))
        });
        let section = section::reference_span(record, lane, objects.names()).and_then(|object| {
            let payload = &lane.native_payload[..object.end];
            Some((payload, section::section(lane, object)?.source?.prefix))
        });
        forms.short |= [path, section]
            .into_iter()
            .flatten()
            .any(|(payload, prefix)| short_component_source_at(payload, prefix));
        forms.section_header |=
            section.is_some_and(|(payload, prefix)| header_word_source_at(payload, prefix));
        forms.section_contradicted |=
            section.is_some_and(|(payload, prefix)| contradicting_sources_at(payload, prefix));
    }
    forms
}

fn votes<'a>(
    record: &Feature,
    lanes: &LaneObjects<'a>,
) -> (Vec<(&'a FeatureInputLane, read::Read)>, bool) {
    let mut votes = Vec::new();
    let mut retained = false;
    for (lane, objects) in lanes.iter() {
        if !objects.names().has_candidate(record) {
            continue;
        }
        let operand = objects
            .span(record)
            .map_or(read::Read::Absent, |object| read::path(lane, object));
        retained |= operand.retains_contact();
        votes.push((lane, operand));
    }
    (votes, retained)
}

/// The lane and the operand that give the path: the active configuration's
/// lane where it names a source, else the lanes that name a source name one.
fn agreed_operand<'v, 'a>(
    votes: &'v [(&'a FeatureInputLane, read::Read)],
    streams: &StreamVotes,
) -> Option<(&'a FeatureInputLane, &'v read::Operand)> {
    let active = votes.iter().find(|(lane, _)| streams.is_active(lane));
    let active = active.and_then(|(lane, read)| Some((*lane, read.operand()?)));
    if active.is_some_and(|(_, operand)| operand.source.is_some()) {
        return active;
    }
    let mut stored = votes
        .iter()
        .filter_map(|(lane, read)| Some((*lane, read.operand()?)))
        .peekable();
    if stored.clone().all(|(_, operand)| operand.source.is_none()) {
        return stored.next();
    }
    unanimous_by(
        stored.filter(|(_, operand)| operand.source.is_some()),
        |(_, left), (_, right)| left.source == right.source,
    )
}

#[derive(Clone)]
pub(crate) struct SweepOperands {
    pub(crate) path: Option<String>,
    pub(crate) radius: Option<PositiveLength>,
}

impl SweepOperands {
    /// Take what this lane does not store from what the lanes together state.
    pub(crate) fn inherit(&mut self, base: &Self) {
        self.path = self.path.take().or_else(|| base.path.clone());
        self.radius = self.radius.or(base.radius);
    }
}

pub(crate) fn operands(
    record: &Feature,
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
    streams: &StreamVotes,
) -> Option<SweepOperands> {
    let (votes, _) = votes(record, &LaneObjects::new(histories, lanes));
    let stored = || {
        votes
            .iter()
            .filter_map(|(lane, read)| Some((*lane, read.operand()?)))
    };
    stored().next()?;
    Some(SweepOperands {
        path: streams
            .stored(stored().map(|(lane, operand)| (lane, operand.source)))
            .and_then(|source| sweep_source_feature(source, record, histories))
            .map(|feature| feature.id.clone()),
        radius: streams
            .stored(stored().map(|(lane, operand)| (lane, operand.radius_mm)))
            .and_then(PositiveLength::new),
    })
}

/// What the sweep options of all `lanes` state together about the twist of `record`: the options
/// that follow its path, else those that the walk of the lane reads.
pub(crate) fn twist(
    record: &Feature,
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
    exact: &ExactProfiles,
) -> Option<SweepTwist> {
    let (votes, _) = votes(record, &LaneObjects::new(histories, lanes));
    let stored = |lane: &FeatureInputLane| {
        let (_, read) = votes.iter().find(|(voter, _)| voter.id == lane.id)?;
        read.operand()?.twist
    };
    let walked = |lane: &FeatureInputLane| {
        let options = exact.sweep(&lane.id, &record.name)?.options?;
        Some(options.twist)
    };
    lanes
        .iter()
        .filter_map(|lane| stored(lane).or_else(|| walked(lane)))
        .reduce(SweepTwist::with)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum SweepAssumption {
    ShortSource,
    SectionHeader,
    SectionContradicted,
    UnnamedContact,
    Curves(paths::Assumption),
    PathHeader,
}

impl SweepAssumption {
    fn loss(self) -> (SldprtLossCode, &'static str) {
        match self {
            Self::ShortSource => (
                SldprtLossCode::FeatureComponentSourceFormAssumed,
                "the sweep names its section or path sketch through a short component source \
                 placement",
            ),
            Self::SectionHeader => (
                SldprtLossCode::FeatureComponentSourceFormAssumed,
                "the sweep names its section sketch through a component source after a u32 header \
                 word",
            ),
            Self::SectionContradicted => (
                SldprtLossCode::FeatureComponentSourceFormAssumed,
                "the sweep holds two component sources that name different section sketches and \
                 takes the earlier one",
            ),
            Self::UnnamedContact => (
                SldprtLossCode::FeatureSweepPathContactAssumed,
                "the sweep reads its path from the wire-contact body that its object stores \
                 without a class name",
            ),
            Self::Curves(paths::Assumption::Roster) => (
                SldprtLossCode::FeatureSweepPathRosterAssumed,
                "the sweep reads path-line endpoints as positions in its sketch point roster",
            ),
            Self::Curves(paths::Assumption::PointBasis) => (
                SldprtLossCode::FeatureSweepPathPointBasisAssumed,
                "the sweep reads the endpoints of a curve record of a spatial path sketch as \
                 point-record positions",
            ),
            Self::Curves(paths::Assumption::Orientation) => (
                SldprtLossCode::FeatureSweepPathOrientationAssumed,
                "the sweep reads a path whose stored curve directions are not one open chain",
            ),
            Self::PathHeader => (
                SldprtLossCode::FeatureSweepPathHeaderAssumed,
                "the sweep reads its path component source after a u32 header word",
            ),
        }
    }
}

/// What the readings of the sweeps of a part assume. The part and each of its configurations read
/// the same stored object of a sweep.
#[derive(Debug, Default)]
pub(crate) struct SweepAssumptions(BTreeSet<(FeatureId, SweepAssumption)>);

impl SweepAssumptions {
    fn hold(&mut self, node: &Node, assumption: SweepAssumption) {
        self.0.insert((node.id.clone(), assumption));
    }

    pub(crate) fn into_notes(self) -> impl Iterator<Item = LossNote> {
        self.0.into_iter().map(|(feature, assumption)| {
            let (code, text) = assumption.loss();
            code.note_about(&feature, text)
        })
    }
}

pub(crate) fn sweeps<'map>(
    nodes: &[Node],
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
    streams: &StreamVotes,
    mut geometry: Geometry<'_>,
    assumed: &mut SweepAssumptions,
    classes: &impl Fn(&str) -> Option<&'map HashMap<u16, String>>,
) -> HashMap<String, SweepPath> {
    let mut result = HashMap::new();
    let records = crate::records::HistoryFeatures::new(histories);
    let lanes = LaneObjects::new(histories, lanes);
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
        if sweep_class {
            let forms = source_forms(record, &lanes);
            if forms.short {
                assumed.hold(node, SweepAssumption::ShortSource);
            }
            if forms.section_header {
                assumed.hold(node, SweepAssumption::SectionHeader);
            }
            if forms.section_contradicted {
                assumed.hold(node, SweepAssumption::SectionContradicted);
            }
        }
        if has_path {
            result.insert(record.id.clone(), SweepPath::Direct);
            continue;
        }
        result.insert(record.id.clone(), SweepPath::Unread);
        if !sweep_class {
            continue;
        }
        let (votes, retained) = votes(record, &lanes);
        if retained {
            let clause = "its unreadable sweep path records".to_owned();
            result.insert(record.id.clone(), SweepPath::Retained(clause));
            continue;
        }
        if votes.iter().all(|(_, read)| read.operand().is_none()) {
            continue;
        }
        let Some((lane, operand)) = agreed_operand(&votes, streams) else {
            let clause = "disagreeing sweep path records".to_owned();
            result.insert(record.id.clone(), SweepPath::Retained(clause));
            continue;
        };
        let contact_assumed = votes
            .iter()
            .any(|(_, candidate)| candidate.stored_contact());
        let native = format!(
            "sldprt:feature-input:sweep-path:{}:{}",
            lane.key(),
            operand.offset
        );
        let selected = operand
            .source
            .and_then(|source| sweep_source_feature(source, record, histories))
            .and_then(|selected| sole(nodes.iter().filter(|node| node.native_ref == selected.id)));
        let resolved = selected.and_then(|producer| {
            if !matches!(producer.role, Role::Sketch(_) | Role::SpatialSketch(_)) {
                return Some((SweepPath::Direct, Vec::new()));
            }
            let native = producer.native_ref.as_str();
            if votes
                .iter()
                .filter(|(other, read)| read.operand().is_some() && other.id != lane.id)
                .any(|(other, _)| !agrees(producer, native, lane, other, classes))
            {
                return None;
            }
            bind_path(
                producer,
                native,
                lane,
                &mut geometry,
                classes(lane.id.as_str()),
            )
        });
        if resolved.is_some() && contact_assumed {
            assumed.hold(node, SweepAssumption::UnnamedContact);
        }
        let (path, curves) = resolved.unwrap_or_else(|| {
            let clause = format!("its path record {native}");
            (SweepPath::Retained(clause), Vec::new())
        });
        result.insert(record.id.clone(), path);
        for assumption in curves {
            assumed.hold(node, SweepAssumption::Curves(assumption));
        }
        if votes
            .iter()
            .filter_map(|(_, read)| read.operand())
            .any(|operand| operand.header_assumed)
        {
            assumed.hold(node, SweepAssumption::PathHeader);
        }
    }
    result
}
#[cfg(test)]
mod tests;
