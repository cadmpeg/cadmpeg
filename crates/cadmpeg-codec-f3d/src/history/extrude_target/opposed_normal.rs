// SPDX-License-Identifier: Apache-2.0
//! Find the Extrudes whose stored profile normal points against their Sketch,
//! and the side on which their caps lie.

use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::sync::Arc;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::unique_index;
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Vector3;

use super::{changed_faces, exact_plane, sole};
use crate::container::ContainerScan;
use crate::design::decode::scopes::extrude::pick_normal::pick_normal;
use crate::design::decode::sketch_component_place::component_placement;
use crate::design::extrude_travel::{TravelEnd, TravelSides, TravelStart};
use crate::design::extrusions::Extrusion;
use crate::design::sketches::{Sketch, SketchFrame};
use crate::history::face_selections::extrude_selection_state;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_f3d_native::history_records::AsmHistory;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::extrude::opposed_normal::{
    DesignExtrudeCapSide, DesignExtrudeOpposedNormal,
};
use cadmpeg_f3d_native::records::feature::extrude::{DesignExtrudeExtent, DesignExtrudeOperation};
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayloadMut};
use cadmpeg_f3d_native::records::sketch_placement::{DesignSketchPlacement, SketchPlacementMatrix};
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

const EPS_OPPOSITE: f64 = 1.0e-9;

pub(crate) struct Inputs<'a> {
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) placements: &'a [DesignSketchPlacement],
    pub(crate) sketches: &'a [Sketch],
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) scope_histories: &'a HashMap<String, String>,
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
            .and_then(|design| inputs.opposed(design, extrusion, &placements));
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
    for (id, opposed) in normals {
        let Some(scope) = scopes.iter_mut().find(|scope| scope.id == id) else {
            continue;
        };
        if let DesignScopePayloadMut::Extrude(Some(extrude)) = scope.payload_mut() {
            extrude.extrude_opposed_normal = Some(opposed);
        }
    }
}

fn turned(placement: SketchPlacementMatrix, axis: Vector3) -> Vector3 {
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
    ) -> Option<DesignExtrudeOpposedNormal> {
        let scope = extrusion.scope;
        let prologue = scope.extrude_prologue()?;
        if prologue.direction_reversed() {
            return None;
        }
        let placement = self.placement(scope, placements)?;
        let rows = placement.transform();
        let axis = Vector3::new(rows[0][2], rows[1][2], rows[2][2]).unit()?;
        let (normal, normal_offset) = pick_normal(design.bytes, prologue)?;
        if !opposite(normal, axis) {
            return None;
        }
        let sketch_entity = placement.entity_id.suffix();
        if component_placement(design.bytes, &design.records, sketch_entity)
            .is_some_and(|component| opposite(normal, turned(component, axis).scale(-1.0)))
        {
            return None;
        }
        let id = crate::record_ids::neutral_sketch_id(placement);
        let sketch = self.sketches.iter().find(|sketch| sketch.id == id);
        Some(DesignExtrudeOpposedNormal {
            normal,
            normal_offset,
            caps: sketch.and_then(|sketch| self.caps(extrusion, &sketch.frame)),
        })
    }

    fn placement<'b>(
        &self,
        scope: &'b DesignParameterScope,
        placements: &Placements<'b>,
    ) -> Option<&'b DesignSketchPlacement> {
        let stream = native_stream(&scope.id)?;
        let profile = scope.extrude_profile().or_else(|| {
            sole(self.groups.iter().filter(|group| {
                group.scope_record_index == scope.record_index
                    && group.role() == DesignOperandRole::PROFILE
                    && !group.members().is_empty()
                    && native_stream(&group.id) == Some(stream)
            }))?
            .sketch_profile
            .as_ref()
        })?;
        *placements.get(&(stream, profile.entity_id.suffix()))?
    }

    fn caps(&self, extrusion: &Extrusion<'_>, frame: &SketchFrame) -> Option<DesignExtrudeCapSide> {
        let Extrusion { scope, travel, .. } = extrusion;
        if scope.extrude_prologue()?.extent() != Some(DesignExtrudeExtent::OneSidedDistance) {
            return None;
        }
        let TravelSides::One(TravelEnd::Distance { length, .. }) = &travel.sides else {
            return None;
        };
        let height = match &travel.start {
            TravelStart::ProfilePlane => 0.0,
            TravelStart::Offset(offset) => *offset,
            TravelStart::Faces { .. } | TravelStart::Unread => return None,
        };
        let axis = frame.normal.get().unit()?;
        let start = frame.origin.get().translated(axis, height);
        let sweep = axis.scale(travel.sign()?);
        let state = extrude_selection_state(scope, self.scope_histories, self.histories)?;
        let history = &self.histories[state.history];
        let current = &history.states()[state.state];
        let previous = &history.states()[state.previous];
        let changed = changed_faces(history, current, previous)?;
        let (before, after) = history.topology(previous).zip(history.topology(current))?;
        let at = |slot: i64, place: f64| {
            exact_plane(&after, slot).is_some_and(|plane| {
                let along = plane.origin.vector_from(start).dot(sweep);
                (plane.normal.dot(sweep).abs() - 1.0).abs() <= self.angular_tolerance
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
}

#[cfg(test)]
mod tests;
