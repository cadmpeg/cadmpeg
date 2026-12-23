//! Owned sweep path references and generated circular sections.

mod paths;
pub(super) mod read;

use super::component_paths::component_feature_precedes;
use super::scalars::FeatureObjectNames;
use super::selections::{
    compact_child_prefix_at, compact_general_curve_ref_at, compact_profile_general_curve_ref_at,
    declared_general_curve_profile_prefix, header_word_source_at, identified_section_prefix_at,
    section_profile_source_at, short_component_source_at,
};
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
    classes: Option<&HashMap<u16, String>>,
) -> Option<(SweepPath, Vec<paths::Assumption>)> {
    match &producer.role {
        Role::Sketch(Some(sketch)) => {
            geometry
                .sketches
                .iter()
                .find(|value| &value.id == sketch)?
                .resolved_placement()?;
            let read = paths::planar(lane, native, classes)?;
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
        ),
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

/// The placements of a sweep's component sources that no stored surface
/// confirms.
#[derive(Debug, Default, PartialEq, Eq)]
struct SourceForms {
    /// The section it uses, or its path, names its sketch at prefix +41.
    short: bool,
    /// The section it uses names its sketch after a u32 header word.
    section_header: bool,
}

/// The unconfirmed placements through which a lane names the sketches of the
/// sweep `record`.
fn source_forms(
    record: &crate::records::Feature,
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
) -> SourceForms {
    let mut forms = SourceForms::default();
    for lane in lanes {
        let names = FeatureObjectNames::new(&lane.names);
        let Some((start, end)) = object_span(record, histories, lane, &names) else {
            continue;
        };
        let payload = &lane.native_payload[..end];
        let path = read::path_prefix(lane, start, end);
        let section = used_section_prefix(lane, start, end);
        forms.short |= [path, section]
            .into_iter()
            .flatten()
            .any(|prefix| short_component_source_at(payload, prefix));
        forms.section_header |=
            section.is_some_and(|prefix| header_word_source_at(payload, prefix));
    }
    forms
}

/// The child prefix of the one pre-contact section `lane` uses in
/// `start..end`. Ambiguous offsets or sources use none.
fn used_section_prefix(lane: &FeatureInputLane, start: usize, end: usize) -> Option<usize> {
    let contact = lane
        .classes
        .iter()
        .filter(|class| class.name == "moWireContact_c")
        .filter_map(|class| usize::try_from(class.offset).ok())
        .filter(|offset| (start..end).contains(offset))
        .min()
        .unwrap_or(end);
    let scoped = lane.native_payload.get(..contact)?;
    let mut stated = Vec::new();
    for class in &lane.classes {
        if class.name != "moGeneralCurveRef_w" {
            continue;
        }
        let Ok(offset) = usize::try_from(class.offset) else {
            continue;
        };
        if offset < start || offset >= contact {
            continue;
        }
        stated.push((
            offset,
            declared_general_curve_profile_prefix(scoped, offset),
        ));
    }
    // A declaration states the section of its object where its source record
    // reads as a component profile.
    let declared = stated
        .iter()
        .filter_map(|(_, prefix)| *prefix)
        .filter(|prefix| section_profile_source_at(scoped, *prefix).is_some())
        .collect::<Vec<_>>();
    let mut seen_offset = None;
    let mut seen_prefix = None;
    let mut ambiguous = false;
    let mut observe = |offset: usize, prefix: Option<usize>| {
        if seen_offset.is_some_and(|existing| existing != offset) {
            ambiguous = true;
        } else {
            seen_offset = Some(offset);
        }
        let Some(prefix) = prefix else {
            return;
        };
        if seen_prefix.is_some_and(|existing| existing != prefix) {
            ambiguous = true;
        } else if seen_prefix.is_none() {
            seen_prefix = Some(prefix);
        }
    };
    for (offset, prefix) in stated {
        // A declaration and the classless form at its child prefix name the
        // same child, so a declaration that states a prefix is observed at it.
        observe(prefix.unwrap_or(offset), prefix);
    }
    // A declared class states the section of its object. The forms that state
    // no class are read only where no declaration states a prefix, so a second
    // candidate cannot withdraw a section the object states.
    if declared.is_empty() {
        if let Some(scan_end) = contact.checked_sub(16) {
            let scan_end = scan_end.min(scoped.len());
            for offset in start..scan_end {
                if compact_general_curve_ref_at(scoped, offset) {
                    observe(offset, None);
                }
                if compact_profile_general_curve_ref_at(scoped, offset) {
                    let prefix = offset.checked_add(6);
                    let resolved = prefix
                        .filter(|prefix| section_profile_source_at(scoped, *prefix).is_some());
                    observe(offset, resolved);
                }
            }
        }
        let section_end = read::first_wire_contact_body(scoped, start, contact)
            .unwrap_or(contact)
            .min(scoped.len());
        for offset in start..section_end {
            if compact_child_prefix_at(scoped, offset) {
                continue;
            }
            if identified_section_prefix_at(scoped, offset) {
                observe(offset, Some(offset));
            }
        }
    }
    (!ambiguous).then_some(seen_prefix).flatten()
}

/// The path operand each lane that holds `record` states, and whether a lane
/// stores a wire contact that states no unique path.
fn votes<'a>(
    record: &crate::records::Feature,
    histories: &[FeatureHistory],
    lanes: &'a [FeatureInputLane],
) -> (Vec<(&'a FeatureInputLane, read::Read)>, bool) {
    let mut votes = Vec::new();
    let mut retained = false;
    for lane in lanes {
        let names = FeatureObjectNames::new(&lane.names);
        if !names.has_candidate(record) {
            continue;
        }
        let Some((start, end)) = object_span(record, histories, lane, &names) else {
            votes.push((lane, read::Read::Absent));
            continue;
        };
        let operand = read::path(lane, start, end);
        retained |= operand.retains_contact();
        votes.push((lane, operand));
    }
    (votes, retained)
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
    let agreed = votes.first()?.1.clone();
    let operand = agreed.operand()?;
    if votes
        .iter()
        .any(|(_, candidate)| !candidate.agrees(&agreed))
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
pub(crate) fn sweeps<'map>(
    nodes: &[Node],
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
    mut geometry: Geometry<'_>,
    losses: &mut Vec<LossNote>,
    classes: &impl Fn(&str) -> Option<&'map HashMap<u16, String>>,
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
        if sweep_class {
            let forms = source_forms(record, histories, lanes);
            if forms.short {
                losses.push(SldprtLossCode::FeatureComponentSourceFormAssumed.note(format!(
                    "{} names its section or path sketch through a short component source placement.",
                    node.id
                )));
            }
            if forms.section_header {
                losses.push(SldprtLossCode::FeatureComponentSourceFormAssumed.note(format!(
                    "{} names its section sketch through a component source after a u32 header word.",
                    node.id
                )));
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
        let (votes, retained) = votes(record, histories, lanes);
        let Some((lane, agreed)) = votes.first() else {
            continue;
        };
        let Some(operand) = agreed.operand() else {
            if retained {
                losses.push(SldprtLossCode::FeatureSweepPathRetained.note(format!(
                    "{} retains its unreadable sweep path records.",
                    node.id
                )));
            }
            continue;
        };
        if votes.iter().any(|(_, candidate)| !candidate.agrees(agreed)) {
            losses.push(SldprtLossCode::FeatureSweepPathRetained.note(format!(
                "{} retains disagreeing sweep path records.",
                node.id
            )));
            continue;
        }
        let contact_assumed = votes
            .iter()
            .any(|(_, candidate)| candidate.stored_contact());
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
            losses.push(SldprtLossCode::FeatureSweepPathContactAssumed.note(format!(
                "{} reads its path from the wire-contact body that its object stores without a class name.",
                node.id
            )));
        }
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
                paths::Assumption::Roster => {
                    SldprtLossCode::FeatureSweepPathRosterAssumed.note(format!(
                        "{} reads path-line endpoints as positions in its sketch point roster.",
                        node.id
                    ))
                }
                paths::Assumption::PointBasis => SldprtLossCode::FeatureSweepPathPointBasisAssumed
                    .note(format!(
                        "{} reads the endpoints of a curve record of a spatial path sketch as \
                         point-record positions.",
                        node.id
                    )),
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
