// SPDX-License-Identifier: Apache-2.0
//! What extrusions and revolutions select as their profiles, axes and limits.

use std::collections::HashMap;

use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::design::regions::Arrangement;
use cadmpeg_ir::design::selection::{BoundaryUse, SketchRegion};
use cadmpeg_ir::features::extents::{
    AngularTermination, ExtrudeExtent, ExtrudeStart, LinearTermination,
};
use cadmpeg_ir::features::profiles::{PlanarProfileRef, SketchProfileRegion};
use cadmpeg_ir::features::revolve::RevolveExtent;
use cadmpeg_ir::features::selections::FaceSelection;
use cadmpeg_ir::features::{Feature, FeatureDefinition, FeatureId, FeatureOperation};
use cadmpeg_ir::ids::{FeatureInputTopologyId, HistoricalFaceId};
use cadmpeg_ir::sketches::{Sketch, SketchEntity, SketchGeometryDefinition, SketchId};
use cadmpeg_ir::units::UnitVector3;

use crate::design::profile_select::resolved_sketch_profile_regions;
use crate::history_records::AsmHistory;
use crate::ids::native_stream;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::swept_selection::{
    DesignProfileRegions, DesignSelectedProfile, DesignSelectedRegions, DesignSweptSelection,
};
use crate::records::sketch_geometry::SketchCurveIdentity;
use crate::records::sketch_placement::DesignSketchPlacement;
use crate::records::topology::construction::{
    DesignConstructionOperandGroup, DesignGroupEntity, DesignGroupSelection,
};
use crate::records::topology::face::DesignFaceOperand;
use crate::records::topology::sketch_profile::DesignSketchProfileOperand;

/// The sketches and the states that show what a scope selects.
pub(crate) struct Sources<'a> {
    pub(crate) features: &'a [Feature],
    pub(crate) sketches: &'a [Sketch],
    pub(crate) entities: &'a [SketchEntity],
    pub(crate) operands: &'a [DesignFaceOperand],
    pub(crate) histories: &'a [AsmHistory],
}

/// State the profile and the axis of each scope, and the faces of each group,
/// that an extrusion or a revolution selects.
pub(crate) fn bind(
    scopes: &mut [DesignParameterScope],
    groups: &mut [DesignConstructionOperandGroup],
    sources: &Sources<'_>,
) {
    let mut swept = HashMap::new();
    let mut selected = HashMap::new();
    for feature in sources.features {
        let (FeatureDefinition::Operation(operation)
        | FeatureDefinition::PostProcess { operation, .. }) = feature.evaluation.definition();
        let (planar, axis, limits) = match operation {
            FeatureOperation::Extrude {
                profile,
                start,
                extent,
                ..
            } => (profile.planar(), None, extrude_limits(start, extent)),
            FeatureOperation::Revolve { construction, .. } => (
                construction.profile(),
                construction.axis(),
                construction.extent().map_or_else(Vec::new, revolve_limits),
            ),
            _ => continue,
        };
        let selection = DesignSweptSelection {
            profile: planar.and_then(|planar| profile(planar, sources)),
            axis: axis.and_then(|axis| {
                Some(AxisValue {
                    origin: axis.origin,
                    direction: UnitVector3::normalized_nonzero(axis.direction.into())?,
                })
            }),
        };
        if let Some(native) = feature.native_ref.as_deref() {
            if selection != DesignSweptSelection::default() {
                swept.insert(native, selection);
            }
        }
        let faces = limits.into_iter().filter_map(faces);
        for (state, faces, native) in faces.chain(planar.and_then(profile_faces)) {
            let state_id = scopes
                .iter()
                .filter_map(DesignParameterScope::previous_history_state_id)
                .chain(
                    sources
                        .histories
                        .iter()
                        .flat_map(|history| history.states().iter().map(|state| state.state_id)),
                )
                .find(|id| names_state(&feature.id, *id, state));
            let slots = faces
                .iter()
                .map(|face| face.as_str().rsplit(':').next()?.parse().ok())
                .collect::<Option<Vec<i64>>>();
            if let (Some(state_id), Some(slots)) = (state_id, slots) {
                selected.insert(native, (state_id, slots));
            }
        }
    }
    for scope in scopes {
        scope.swept_selection = swept.remove(scope.id.as_str());
    }
    for group in groups {
        if let Some((state_id, slots)) = selected.remove(group.id.as_str()) {
            group.selected = Some(DesignGroupSelection {
                entity: DesignGroupEntity::Face,
                state_id,
                member_slots: member_slots(group, sources.operands),
                slots,
                inferred: false,
            });
        }
    }
}

/// The sketches that operands name regions of.
pub(crate) struct OperandSources<'a> {
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) placements: &'a [DesignSketchPlacement],
    pub(crate) curves: &'a [SketchCurveIdentity],
    pub(crate) sketches: &'a [Sketch],
    pub(crate) entities: &'a [SketchEntity],
}

impl OperandSources<'_> {
    /// The regions that `operand` of `stream` stores, where the sketch holds
    /// the curves of every one.
    fn regions(
        &self,
        stream: &str,
        operand: &DesignSketchProfileOperand,
    ) -> Option<DesignProfileRegions> {
        let mut placements = self.placements.iter().filter(|placement| {
            native_stream(&placement.id) == Some(stream)
                && placement.entity_id.suffix() == operand.entity_id.suffix()
        });
        let id = crate::ids::neutral_sketch_id(placements.next()?);
        if placements.next().is_some() {
            return None;
        }
        let sketch = self.sketches.iter().find(|sketch| sketch.id == id)?;
        let loops = resolved_sketch_profile_regions(
            stream,
            operand,
            sketch,
            self.curves,
            self.entities,
            false,
        )?;
        Some(DesignProfileRegions {
            record_index: operand.record_index,
            selected: DesignSelectedRegions {
                regions: regions(sketch, self.entities, &loops)?,
                sketch: id,
            },
        })
    }
}

/// State the regions that the sketch profile operands of each scope select.
pub(crate) fn bind_operand_regions(
    scopes: &mut [DesignParameterScope],
    sources: &OperandSources<'_>,
) {
    let mut grouped = HashMap::<_, Vec<_>>::new();
    for group in sources.groups {
        if let Some(operand) = &group.sketch_profile {
            grouped
                .entry((native_stream(&group.id), group.scope_record_index))
                .or_default()
                .push(operand);
        }
    }
    for scope in scopes {
        let stream = native_stream(&scope.id);
        let grouped = grouped.get(&(stream, scope.record_index));
        let operands = scope
            .extrude_profile()
            .into_iter()
            .chain(grouped.into_iter().flatten().copied());
        let mut bound = Vec::<DesignProfileRegions>::new();
        for operand in operands {
            if bound
                .iter()
                .any(|held| held.record_index == operand.record_index)
            {
                continue;
            }
            bound.extend(stream.and_then(|stream| sources.regions(stream, operand)));
        }
        scope.profile_regions = bound;
    }
}

fn names_state(feature: &FeatureId, id: i64, state: &FeatureInputTopologyId) -> bool {
    crate::ids::feature_input_topology_id(feature, id) == *state
}

fn member_slots(
    group: &DesignConstructionOperandGroup,
    operands: &[DesignFaceOperand],
) -> Vec<Option<i64>> {
    group
        .members()
        .iter()
        .map(|member| {
            let operand = operands.iter().find(|operand| {
                operand.scope_record_index == group.scope_record_index
                    && operand.record_index() == member.value
                    && native_stream(&operand.id) == native_stream(&group.id)
            })?;
            match operand.resolved_face_slots[..] {
                [slot] => Some(slot),
                _ => None,
            }
        })
        .collect()
}

fn extrude_limits<'a>(
    start: &'a ExtrudeStart,
    extent: &'a ExtrudeExtent,
) -> Vec<&'a FaceSelection> {
    let start = match start {
        ExtrudeStart::FromFace { face, .. } => Some(face),
        _ => None,
    };
    let sides = match extent {
        ExtrudeExtent::OneSided { side } | ExtrudeExtent::Symmetric { side } => vec![side],
        ExtrudeExtent::TwoSided { first, second } => vec![first, second],
    };
    let ends = sides
        .into_iter()
        .filter_map(|side| match &side.termination {
            LinearTermination::ToFace { face, .. } => Some(face),
            LinearTermination::ToShape { target } => Some(target),
            _ => None,
        });
    start.into_iter().chain(ends).collect()
}

fn revolve_limits(extent: &RevolveExtent) -> Vec<&FaceSelection> {
    let ends = match extent {
        RevolveExtent::OneSided { termination } | RevolveExtent::Symmetric { termination } => {
            vec![termination]
        }
        RevolveExtent::TwoSided { first, second } => vec![first, second],
    };
    ends.into_iter()
        .filter_map(|end| match end {
            AngularTermination::ToFace { face, .. } => Some(face),
            AngularTermination::ToShape { target } => Some(target),
            _ => None,
        })
        .collect()
}

/// A history state, faces of it, and the group that selects them.
type Faces<'a> = (&'a FeatureInputTopologyId, &'a [HistoricalFaceId], &'a str);

fn faces(selection: &FaceSelection) -> Option<Faces<'_>> {
    match selection {
        FaceSelection::Historical {
            state,
            faces,
            native,
        } => Some((state, faces.as_slice(), native.as_str())),
        _ => None,
    }
}

fn profile_faces(profile: &PlanarProfileRef) -> Option<Faces<'_>> {
    let PlanarProfileRef::HistoricalFaces {
        state,
        faces,
        native,
    } = profile
    else {
        return None;
    };
    let [group] = native.as_slice() else {
        return None;
    };
    Some((state, faces.as_slice(), group.as_str()))
}

fn profile(profile: &PlanarProfileRef, sources: &Sources<'_>) -> Option<DesignSelectedProfile> {
    let held = |id: &SketchId| sources.sketches.iter().find(|sketch| sketch.id == *id);
    match profile {
        PlanarProfileRef::Sketch(sketch) => Some(DesignSelectedProfile::Sketch(sketch.clone())),
        PlanarProfileRef::SketchRegions {
            sketch,
            regions: selected,
        } => Some(DesignSelectedProfile::Regions(DesignSelectedRegions {
            sketch: sketch.clone(),
            regions: regions(held(sketch)?, sources.entities, selected.iter())?,
        })),
        PlanarProfileRef::SketchProfiles { sketch, profiles } => {
            Some(DesignSelectedProfile::Regions(DesignSelectedRegions {
                sketch: sketch.clone(),
                regions: vec![sole_region(held(sketch)?, sources.entities, profiles)?],
            }))
        }
        PlanarProfileRef::SketchEntities { entities, .. } => Some(DesignSelectedProfile::Entities(
            entities.iter().cloned().collect(),
        )),
        _ => None,
    }
}

/// The regions of `sketch` that `selected` bounds.
fn regions<'a>(
    sketch: &Sketch,
    entities: &[SketchEntity],
    selected: impl IntoIterator<Item = &'a SketchProfileRegion>,
) -> Option<Vec<SketchRegion>> {
    let mut arrangement = None;
    selected
        .into_iter()
        .map(|region| match region {
            SketchProfileRegion::Loops { loops } => {
                let ring = |index: u32| ring(sketch, usize::try_from(index).ok()?);
                Some(SketchRegion {
                    outer: ring(loops.outer())?,
                    holes: loops
                        .holes()
                        .iter()
                        .map(|index| ring(*index))
                        .collect::<Option<_>>()?,
                })
            }
            SketchProfileRegion::Trimmed {
                outer_boundary,
                hole_boundaries,
            } => {
                if arrangement.is_none() {
                    arrangement = Some(Arrangement::new(entities, &sketch.id).ok()?);
                }
                arrangement
                    .as_ref()?
                    .region(outer_boundary, hole_boundaries)
                    .ok()
            }
        })
        .collect()
}

fn ring(sketch: &Sketch, index: usize) -> Option<Vec<BoundaryUse>> {
    let ring = sketch.profiles.get(index)?;
    let uses = ring.iter().map(|usage| BoundaryUse {
        entity: usage.entity.clone(),
        fragment: None,
    });
    Some(uses.collect())
}

/// The region of the one loop of `sketch`, where no further curve can bound a
/// hole of it.
fn sole_region(
    sketch: &Sketch,
    entities: &[SketchEntity],
    selected: &[u32],
) -> Option<SketchRegion> {
    let (outer, [0], 1) = (ring(sketch, 0)?, selected, sketch.profiles.len()) else {
        return None;
    };
    let bounds_hole = |entity: &SketchEntity| {
        entity.sketch == sketch.id
            && !entity.construction
            && !matches!(
                entity.geometry.definition(),
                SketchGeometryDefinition::Point { .. }
            )
            && !outer.iter().any(|usage| usage.entity == *entity.id())
    };
    (!entities.iter().any(bounds_hole)).then(|| SketchRegion {
        outer,
        holes: Vec::new(),
    })
}

#[cfg(test)]
mod tests;
