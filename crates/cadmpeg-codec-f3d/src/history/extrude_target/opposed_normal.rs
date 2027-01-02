// SPDX-License-Identifier: Apache-2.0
//! Find the Extrudes whose stored profile normal points against their Sketch,
//! the side on which their caps lie, and the through-all cuts whose walls do not
//! confirm their direction.

use crate::design::scope_histories::ScopeHistories;
use crate::design::scope_members::ScopeGroups;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::unique_index;
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::{Point3, Vector3};

use super::changed_faces;
use crate::container::ContainerScan;
use crate::design::decode::scopes::extrude::pick_normal::pick_normal;
use crate::design::decode::sketch_component_place::component_placement;
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::extrusions::Extrusion;
use crate::design::sketches::{Sketch, SketchFrame};
use crate::history::face_selections::extrude_selection_state;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::decode::exactly_one;
use cadmpeg_f3d_native::history_records::face_points::FacePoints;
use cadmpeg_f3d_native::history_records::AsmHistory;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::extrude::opposed_normal::{
    DesignExtrudeCapSide, DesignExtrudeOpposedNormal,
};
use cadmpeg_f3d_native::records::feature::extrude::{DesignExtrudeExtent, DesignExtrudeOperation};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::sketch_placement::{DesignSketchPlacement, SketchPlacementMatrix};
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

const EPS_OPPOSITE: f64 = 1.0e-9;

pub(crate) struct Inputs<'a> {
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) placements: &'a [DesignSketchPlacement],
    pub(crate) sketches: &'a [Sketch],
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) scope_histories: &'a ScopeHistories,
    pub(crate) linear_tolerance: f64,
    pub(crate) angular_tolerance: f64,
}

pub(crate) type OpposedNormals = Vec<(String, DesignExtrudeOpposedNormal)>;

type Placements<'a> = HashMap<(&'a str, u64), Option<&'a DesignSketchPlacement>>;

struct DesignStream<'a> {
    bytes: &'a [u8],
    records: Arc<IndexedRecordOffsets>,
}

pub(crate) fn read(
    scan: &ContainerScan<'_>,
    extrusions: &[Extrusion<'_>],
    inputs: &Inputs<'_>,
) -> Result<OpposedNormals, CodecError> {
    let placements = inputs.placements();
    let scope_groups = ScopeGroups::of(inputs.groups);
    let mut streams = HashMap::new();
    let mut found = Vec::new();
    for extrusion in extrusions {
        let Some(stream) = native_stream(&extrusion.scope.id) else {
            continue;
        };
        let design = match streams.entry(stream) {
            Entry::Occupied(held) => held.into_mut(),
            Entry::Vacant(slot) => slot.insert(design_stream(scan, stream)?),
        };
        let opposed = design
            .as_ref()
            .and_then(|design| inputs.opposed(design, extrusion, &placements, &scope_groups));
        if let Some(opposed) = opposed {
            found.push((extrusion.scope.id.clone(), opposed));
        }
    }
    Ok(found)
}

fn design_stream<'a>(
    scan: &'a ContainerScan<'_>,
    stream: &str,
) -> Result<Option<DesignStream<'a>>, CodecError> {
    let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream) else {
        return Ok(None);
    };
    Ok(Some(DesignStream {
        bytes: scan.entry_bytes(&entry.name)?,
        records: scan.design_record_offsets(&entry.name)?,
    }))
}

fn opposite(left: Vector3, right: Vector3) -> bool {
    crate::design::face_resolve::parallel_vectors(left, right, EPS_OPPOSITE)
        == Some(cadmpeg_ir::topology::Sense::Reversed)
}

pub(crate) fn state(scopes: &mut [DesignParameterScope], normals: OpposedNormals) {
    super::apply_extrude_state(scopes, normals, |extrude, opposed| {
        extrude.extrude_opposed_normal = Some(opposed);
    });
}

pub(super) fn turned(placement: SketchPlacementMatrix, axis: Vector3) -> Vector3 {
    let rows = placement.rows();
    let [x, y, z] =
        [rows[0], rows[1], rows[2]].map(|row| Vector3::new(row[0], row[1], row[2]).dot(axis));
    Vector3::new(x, y, z)
}

impl<'a> Inputs<'a> {
    fn placements(&self) -> Placements<'a> {
        unique_index(self.placements.iter().filter_map(|placement| {
            let key = (native_stream(&placement.id)?, placement.entity_id.suffix());
            Some((key, placement))
        }))
    }

    fn opposed(
        &self,
        design: &DesignStream<'_>,
        extrusion: &Extrusion<'_>,
        placements: &Placements<'_>,
        groups: &ScopeGroups<'_>,
    ) -> Option<DesignExtrudeOpposedNormal> {
        let scope = extrusion.scope;
        let prologue = scope.extrude_prologue()?;
        if prologue.direction_reversed() {
            return None;
        }
        let placement = Self::placement(scope, placements, groups)?;
        let rows = placement.transform();
        let axis = Vector3::new(rows[0][2], rows[1][2], rows[2][2]).unit()?;
        let (normal, normal_offset) = pick_normal(design.bytes, prologue)?;
        let sketch_entity = placement.entity_id.suffix();
        let opposed = opposite(normal, axis)
            && !component_placement(design.bytes, &design.records, sketch_entity)
                .is_some_and(|component| opposite(normal, turned(component, axis).scale(-1.0)));
        if !opposed && prologue.extent() != Some(DesignExtrudeExtent::OneSidedThroughAll) {
            return None;
        }
        let id = crate::record_ids::neutral_sketch_id(placement);
        let sketch = self.sketches.iter().find(|sketch| sketch.id == id);
        let caps = sketch.and_then(|sketch| match prologue.extent()? {
            DesignExtrudeExtent::OneSidedDistance => self.caps(extrusion, &sketch.frame),
            DesignExtrudeExtent::OneSidedThroughAll => self.walls(extrusion, &sketch.frame),
            _ => None,
        });
        let unconfirmed = extrusion.travel.operation == DesignExtrudeOperation::Cut
            && prologue.extent() == Some(DesignExtrudeExtent::OneSidedThroughAll)
            && caps != Some(DesignExtrudeCapSide::WithSketch);
        (opposed || unconfirmed).then_some(DesignExtrudeOpposedNormal {
            normal,
            normal_offset,
            caps,
        })
    }

    fn placement<'b>(
        scope: &'b DesignParameterScope,
        placements: &Placements<'b>,
        groups: &ScopeGroups<'_>,
    ) -> Option<&'b DesignSketchPlacement> {
        let stream = native_stream(&scope.id)?;
        let profile = scope.extrude_profile().or_else(|| {
            exactly_one(groups.of_scope(scope).iter().filter(|group| {
                group.role() == DesignOperandRole::PROFILE && !group.members().is_empty()
            }))?
            .sketch_profile
            .as_ref()
        })?;
        *placements.get(&(stream, profile.entity_id.suffix()))?
    }

    fn caps(&self, extrusion: &Extrusion<'_>, frame: &SketchFrame) -> Option<DesignExtrudeCapSide> {
        let Extrusion { scope, travel, .. } = extrusion;
        let TravelSides::One(TravelEnd::Distance { length, .. }) = &travel.sides else {
            return None;
        };
        let (sweep, start) = travel.sweep(frame)?;
        let start = start?;
        let state =
            extrude_selection_state(scope, self.scope_histories.of(&scope.id), self.histories)?;
        let history = &self.histories[state.history];
        let current = &history.states()[state.state];
        let previous = &history.states()[state.previous];
        let changed = changed_faces(history, current, previous)?;
        let (before, after) = history.topology(previous).zip(history.topology(current))?;
        let after_planes = crate::history::topology_rows::FacePlanes::new(&after);
        let at = |slot: i64, place: f64| {
            after_planes.plane(slot).is_some_and(|plane| {
                let along = plane.origin.vector_from(start).dot(sweep);
                super::aligned(plane.normal, sweep, self.angular_tolerance)
                    && (along - place).abs() <= self.linear_tolerance
            })
        };
        if !changed.iter().any(|slot| at(*slot, 0.0)) {
            return None;
        }
        let outward = if travel.operation == DesignExtrudeOperation::Cut {
            sweep.scale(-1.0)
        } else {
            sweep
        };
        let capped = |side: f64| {
            changed.iter().any(|slot| {
                !before.faces.contains(slot)
                    && at(*slot, side * length)
                    && after
                        .outward_normal(*slot)
                        .is_some_and(|normal| normal.dot(outward) * side > 0.0)
            })
        };
        match (capped(1.0), capped(-1.0)) {
            (true, false) => Some(DesignExtrudeCapSide::WithSketch),
            (false, true) => Some(DesignExtrudeCapSide::AgainstSketch),
            _ => None,
        }
    }

    fn walls(
        &self,
        extrusion: &Extrusion<'_>,
        frame: &SketchFrame,
    ) -> Option<DesignExtrudeCapSide> {
        let Extrusion { scope, travel, .. } = extrusion;
        if travel.operation != DesignExtrudeOperation::Cut
            || !matches!(travel.sides, TravelSides::One(TravelEnd::ThroughAll))
        {
            return None;
        }
        let (sweep, start) = travel.sweep(frame)?;
        let start = start?;
        let state =
            extrude_selection_state(scope, self.scope_histories.of(&scope.id), self.histories)?;
        let history = &self.histories[state.history];
        let current = &history.states()[state.state];
        let previous = &history.states()[state.previous];
        let changed = changed_faces(history, current, previous)?;
        let (before, after) = history.topology(previous).zip(history.topology(current))?;
        let points = FacePoints::new(&after);
        let along = |point: Point3| point.vector_from(start).dot(sweep);
        let [mut ahead, mut behind] = [false; 2];
        for slot in changed.iter().filter(|slot| !before.faces.contains(slot)) {
            for point in points.stated(*slot) {
                ahead |= along(point) > self.linear_tolerance;
                behind |= along(point) < -self.linear_tolerance;
            }
        }
        // A face that the cut shortens can have a new slot too, and then lies
        // behind the start plane without a wall of the cut there.
        let takes_ahead = || {
            let reach = |points: &FacePoints<'_>, slot: i64| {
                let stated = points.stated(slot);
                stated.into_iter().map(along).fold(0.0, f64::max)
            };
            let old_points = FacePoints::new(&before);
            let kept = after.faces.iter().copied().collect::<HashSet<_>>();
            let changed = changed.iter().copied().collect::<HashSet<_>>();
            before.faces.iter().any(|slot| {
                let left = match (kept.contains(slot), changed.contains(slot)) {
                    (true, false) => return false,
                    (true, true) => reach(&points, *slot),
                    (false, _) => 0.0,
                };
                reach(&old_points, *slot) > left + self.linear_tolerance
            })
        };
        match (ahead, behind) {
            (true, false) => Some(DesignExtrudeCapSide::WithSketch),
            (false, true) if !takes_ahead() => Some(DesignExtrudeCapSide::AgainstSketch),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
