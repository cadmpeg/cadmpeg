// SPDX-License-Identifier: Apache-2.0
//! What extrusions and revolutions select as their profiles, axes and limits.

use crate::design::sketches::{Sketch, SketchEntity, SketchGeometry};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use std::collections::HashMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::regions::Arrangement;
use cadmpeg_ir::design::selection::{BoundaryUse, SketchRegion};
use cadmpeg_ir::features::profiles::{PlanarProfileRef, SketchProfileRegion};
use cadmpeg_ir::features::selections::FaceSelection;
use cadmpeg_ir::ids::{FeatureInputTopologyId, HistoricalFaceId};
use cadmpeg_ir::sketches::SketchId;

use crate::design::extrude_travel::LimitGroups;
use crate::design::extrusions::Extrusion;
use crate::design::face_resolve::{resolved_body_recipe_selection, selected_limit};
use crate::design::profile_select::resolved_sketch_profile_regions;
use crate::design::revolutions::Revolution;
use crate::history::extrude_target::Targets;
use crate::ids::native_stream;
use crate::records::feature::path_features::DesignRevolveTravel;
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use crate::records::feature::swept_selection::{
    DesignProfileRegions, DesignSelectedProfile, DesignSelectedRegions, DesignSweptSelection,
};
use crate::records::sketch_geometry::SketchCurveIdentity;
use crate::records::sketch_placement::DesignSketchPlacement;
use crate::records::topology::body_recipe::DesignBodyRecipeOperand;
use crate::records::topology::construction::{
    DesignConstructionOperandGroup, DesignGroupEntity, DesignGroupSelection,
};
use crate::records::topology::extrude_selection::DesignExtrudeFaceRole;
use crate::records::topology::face::DesignFaceOperand;
use crate::records::topology::sketch_profile::DesignSketchProfileOperand;

/// The records that show what a scope selects.
pub(crate) struct Sources<'a> {
    pub(crate) scopes: &'a [DesignParameterScope],
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) faces: &'a [DesignFaceOperand],
    pub(crate) bodies: &'a [DesignBodyRecipeOperand],
    pub(crate) sketches: &'a [Sketch],
    pub(crate) entities: &'a [SketchEntity],
}

/// The profile and the axis of each scope, and the faces of each group, that
/// an extrusion or a revolution selects.
#[derive(Default)]
pub(crate) struct Selected {
    scopes: HashMap<String, DesignSweptSelection>,
    groups: HashMap<String, DesignGroupSelection>,
}

/// What the extrusions, with the faces that some of them end at, and the
/// revolutions select.
pub(crate) fn read(
    (extrusions, targets): (&[Extrusion<'_>], &Targets),
    revolutions: &[Revolution<'_>],
    sources: &Sources<'_>,
) -> Result<Selected, CodecError> {
    let mut selected = Selected::default();
    for extrusion in extrusions {
        let planar = extrusion.profile.planar();
        let selection = DesignSweptSelection {
            profile: planar.and_then(|planar| profile(planar, sources)),
            axis: None,
            inferred: extrusion.inferred,
        };
        selected.scope(extrusion.scope, selection);
        if let Some((state, faces, native)) = planar.and_then(profile_faces) {
            let faces = (state, faces, native);
            selected.faces(sources, extrusion.scope, faces, extrusion.inferred);
        }
    }
    for revolution in revolutions {
        let profile = revolution.profile.as_ref();
        let selection = DesignSweptSelection {
            profile: profile.and_then(|planar| self::profile(planar, sources)),
            axis: revolution.axis.clone(),
            inferred: revolution.inferred,
        };
        selected.scope(revolution.scope, selection);
    }
    for scope in sources.scopes {
        for limit in limits(scope, targets, sources)? {
            if let FaceSelection::Historical {
                state,
                faces,
                native,
            } = &limit
            {
                let faces = (state, faces.as_slice(), native.as_str());
                selected.faces(sources, scope, faces, false);
            }
        }
    }
    Ok(selected)
}

impl Selected {
    fn scope(&mut self, scope: &DesignParameterScope, selection: DesignSweptSelection) {
        if selection.profile.is_some() || selection.axis.is_some() {
            self.scopes.insert(scope.id.clone(), selection);
        }
    }

    /// State `faces`, which the group `native` of `scope` selects in `state`.
    fn faces(
        &mut self,
        sources: &Sources<'_>,
        scope: &DesignParameterScope,
        (state, faces, native): Faces<'_>,
        inferred: bool,
    ) {
        let slot = |id: &str| id.rsplit(':').next()?.parse::<i64>().ok();
        let feature = crate::ids::neutral_feature_id(scope);
        let state_id = slot(state.as_str())
            .filter(|id| crate::ids::feature_input_topology_id(&feature, *id) == *state);
        let slots = faces.iter().map(|face| slot(face.as_str())).collect();
        let group = sources.groups.iter().find(|group| group.id == native);
        if let (Some(state_id), Some(slots), Some(group)) = (state_id, slots, group) {
            let selection = DesignGroupSelection {
                entity: DesignGroupEntity::Face,
                state_id,
                member_slots: member_slots(group, sources.faces),
                slots,
                inferred,
            };
            self.groups.insert(native.to_owned(), selection);
        }
    }

    /// State the selections on the records.
    pub(crate) fn state(
        mut self,
        scopes: &mut [DesignParameterScope],
        groups: &mut [DesignConstructionOperandGroup],
    ) {
        for scope in scopes {
            scope.swept_selection = self.scopes.remove(scope.id.as_str());
        }
        for group in groups {
            if let Some(selection) = self.groups.remove(group.id.as_str()) {
                group.selected = Some(selection);
            }
        }
    }
}

/// The faces that the limits of `scope` select.
fn limits(
    scope: &DesignParameterScope,
    targets: &Targets,
    sources: &Sources<'_>,
) -> Result<Vec<FaceSelection>, CodecError> {
    let groups = sources.groups.iter().filter(|group| {
        native_stream(&group.id) == native_stream(&scope.id)
            && group.scope_record_index == scope.record_index
    });
    let ends = match scope.payload() {
        DesignScopePayload::Revolve(Some(stored)) => {
            let DesignRevolveTravel::ToTargets(targets) = &stored.travel else {
                return Ok(Vec::new());
            };
            let target = |group: &&DesignConstructionOperandGroup| {
                targets.side_two.is_none() && group.record_index == targets.side_one.value
            };
            groups.filter(target).collect()
        }
        _ => match scope.extrude_prologue() {
            Some(prologue) => {
                let LimitGroups { start, ends } = LimitGroups::read(prologue, groups);
                start.into_iter().chain(ends).collect()
            }
            None => Vec::new(),
        },
    };
    let target = targets.get(scope.id.as_str());
    ends.into_iter()
        .map(|group| match target {
            _ if group.extrude_face_role().is_none() => {
                let body = resolved_body_recipe_selection(scope, group, sources.bodies);
                Ok(body.unwrap_or_else(|| FaceSelection::Native(group.id.clone())))
            }
            Some(target)
                if group.extrude_face_role() == Some(DesignExtrudeFaceRole::Termination) =>
            {
                Ok(target.clone())
            }
            _ => selected_limit(scope, group, sources.faces),
        })
        .collect()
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
            .sketch_profiles()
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

/// A history state, faces of it, and the group that selects them.
type Faces<'a> = (&'a FeatureInputTopologyId, &'a [HistoricalFaceId], &'a str);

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
                &entity.geometry,
                SketchGeometry::Curve(PlanarCurve::Point(_))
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
