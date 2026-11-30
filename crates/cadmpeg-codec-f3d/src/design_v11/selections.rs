// SPDX-License-Identifier: Apache-2.0
//! Selections of the operands of projected features.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::selection::{
    Anchor, BoundaryUse, MemberOrder, Members, NativeOwner, OrderedSelection, PickTarget, Picked,
    Picks, Selection, SketchRegion, Witness,
};
use cadmpeg_ir::features::evaluation::{
    HistoricalEdgeGeometry, HistoricalFaceGeometry, HistoricalFaceSurface,
};
use cadmpeg_ir::features::profiles::{PlanarProfileRef, SketchProfileRegion};
use cadmpeg_ir::features::selections::{EdgeSelection, FaceSelection};
use cadmpeg_ir::geometry::InlineSurface;
use cadmpeg_ir::sketches::{Sketch, SketchEntity, SketchGeometryDefinition};
use std::collections::{BTreeSet, HashMap, HashSet};

pub(super) type Projected<T> = Result<T, &'static str>;

pub(super) fn picked(target: PickTarget) -> Picked {
    Picked {
        target,
        context: None,
        native: None,
        domain: None,
        witness: None,
        resolved: None,
    }
}

pub(super) fn named(text: &str, within: Option<NativeOwner>) -> Projected<Picked> {
    let mut pick = picked(PickTarget::Native { within });
    pick.native = Some(NativeName {
        codec: cadmpeg_ir::codec_id!("f3d"),
        value: NativeNameValue::Text(NonBlankString::new(text).ok_or("blank native selection")?),
    });
    Ok(pick)
}

pub(super) fn selection<O: MemberOrder>(picks: Vec<Picked>) -> Projected<Selection<O>> {
    Ok(Selection {
        at: Anchor::Input,
        picks: Picks::Named(Members::new(picks)?),
        native: None,
    })
}

pub(super) fn unread<O: MemberOrder>(native: Option<&str>) -> Projected<Selection<O>> {
    Ok(Selection {
        at: Anchor::Input,
        picks: Picks::Unread,
        native: native
            .map(|text| {
                vec![text.to_owned()]
                    .try_into()
                    .map_err(|_| "blank native selection")
            })
            .transpose()?,
    })
}

pub(super) fn unread_empty<O: MemberOrder>() -> Selection<O> {
    Selection {
        at: Anchor::Input,
        picks: Picks::Unread,
        native: None,
    }
}

pub(super) fn edges<O: MemberOrder>(
    value: &EdgeSelection,
    model: &cadmpeg_ir::document::Model,
    feature: &cadmpeg_ir::features::FeatureId,
    features: &BTreeSet<cadmpeg_ir::features::FeatureId>,
) -> (Selection<O>, bool) {
    let fallback =
        |native: Option<&str>, lost| (unread(native).unwrap_or_else(|_| unread_empty()), lost);
    let group = |mut selection: Selection<O>, native: &str| {
        selection.native = vec![native.to_owned()].try_into().ok();
        selection
    };
    match value {
        EdgeSelection::Unresolved => fallback(None, false),
        EdgeSelection::Native(native) => fallback(Some(native), false),
        EdgeSelection::All
            if {
                let mut inputs = model
                    .feature_input_topologies
                    .iter()
                    .filter(|input| &input.input_of == feature);
                let first = inputs.next();
                first.is_some_and(|input| input.bodies.len() == 1) && inputs.next().is_none()
            } =>
        {
            (
                Selection {
                    at: Anchor::Input,
                    picks: Picks::Rule {
                        terms: vec![cadmpeg_ir::design::selection::RuleTerm {
                            rule: cadmpeg_ir::design::selection::SelectionRule::All {
                                kind: cadmpeg_ir::design::names::NameKind::Edge,
                            },
                            seeds: Members::default(),
                            propagation: None,
                        }],
                        excluded: Vec::new(),
                        resolved: None,
                    },
                    native: None,
                },
                false,
            )
        }
        EdgeSelection::All => fallback(None, true),
        EdgeSelection::Generated { edges, native } => {
            let picks = edges
                .iter()
                .map(|edge| {
                    if !features.contains(&edge.feature) {
                        return Err("edge producer absent");
                    }
                    named(
                        edge.local_id.as_str(),
                        Some(NativeOwner::Feature(edge.feature.clone())),
                    )
                })
                .collect::<Projected<Vec<_>>>();
            match picks.and_then(selection) {
                Ok(selection) => (group(selection, native.as_str()), false),
                Err(_) => fallback(Some(native.as_str()), true),
            }
        }
        EdgeSelection::Historical {
            state,
            edges,
            native,
        } => historical_edges(state, edges.iter(), &[], native.as_str(), model, feature)
            .unwrap_or_else(|| fallback(Some(native.as_str()), true)),
        EdgeSelection::HistoricalPartial {
            state,
            edges,
            unresolved,
            native,
        } => historical_edges(
            state,
            edges.iter(),
            unresolved.as_slice(),
            native.as_str(),
            model,
            feature,
        )
        .unwrap_or_else(|| fallback(Some(native.as_str()), true)),
        EdgeSelection::Resolved { native, .. } => fallback(Some(native), true),
        EdgeSelection::Edges(_) => fallback(None, true),
    }
}

/// The geometry that an input state holds for an edge.
pub(super) fn edge_witness(sample: &HistoricalEdgeGeometry) -> Witness {
    Witness {
        point: Some(sample.interior),
        direction: sample.tangent,
        endpoints: sample
            .start
            .zip(sample.end)
            .map(|(start, end)| [start, end]),
        ..Witness::default()
    }
}

/// The geometry that an input state holds for a face.
pub(super) fn face_witness(sample: &HistoricalFaceGeometry) -> Witness {
    let surface = match &sample.surface {
        HistoricalFaceSurface::Plane(value) => InlineSurface::Plane(*value),
        HistoricalFaceSurface::Cylinder(value) => InlineSurface::Cylinder(*value),
        HistoricalFaceSurface::Cone(value) => InlineSurface::Cone(*value),
        HistoricalFaceSurface::Sphere(value) => InlineSurface::Sphere(*value),
        HistoricalFaceSurface::Torus(value) => InlineSurface::Torus(*value),
        HistoricalFaceSurface::Nurbs(value) => InlineSurface::Nurbs(value.clone()),
    };
    Witness {
        surface: Some(surface),
        ..Witness::default()
    }
}

fn historical_edges<'a, O: MemberOrder>(
    state: &cadmpeg_ir::ids::FeatureInputTopologyId,
    edges: impl Iterator<Item = &'a cadmpeg_ir::ids::HistoricalEdgeId>,
    unresolved: &[String],
    native: &str,
    model: &cadmpeg_ir::document::Model,
    feature: &cadmpeg_ir::features::FeatureId,
) -> Option<(Selection<O>, bool)> {
    let mut states = model
        .feature_input_topologies
        .iter()
        .filter(|input| &input.id == state && &input.input_of == feature);
    let input = states.next()?;
    if states.next().is_some() {
        return None;
    }
    let members = input.edges.iter().collect::<HashSet<_>>();
    let mut samples = HashMap::new();
    for sample in &input.edge_geometry {
        samples
            .entry(&sample.edge)
            .and_modify(|entry| *entry = None)
            .or_insert(Some(sample));
    }
    let mut picks = Vec::new();
    for edge in edges {
        if !members.contains(edge) {
            return None;
        }
        let sample = samples.get(edge).copied().flatten()?;
        let mut pick = picked(PickTarget::Native { within: None });
        pick.witness = Some(edge_witness(sample));
        picks.push(pick);
    }
    for text in unresolved {
        picks.push(named(text, None).ok()?);
    }
    let mut selection = selection(picks).ok()?;
    selection.native = Some(vec![native.to_owned()].try_into().ok()?);
    Some((selection, false))
}

pub(super) fn faces(
    value: &FaceSelection,
    model: &cadmpeg_ir::document::Model,
    feature: &cadmpeg_ir::features::FeatureId,
    features: &BTreeSet<cadmpeg_ir::features::FeatureId>,
) -> (cadmpeg_ir::design::selection::SetSelection, bool) {
    let fallback =
        |native: Option<&str>, lost| (unread(native).unwrap_or_else(|_| unread_empty()), lost);
    match value {
        FaceSelection::Unresolved => fallback(None, false),
        FaceSelection::Native(native) => fallback(Some(native), false),
        FaceSelection::Faces(faces) if faces.is_empty() => (
            Selection {
                at: Anchor::Input,
                picks: Picks::Named(Members::default()),
                native: None,
            },
            false,
        ),
        FaceSelection::Faces(_) => fallback(None, true),
        FaceSelection::Resolved { native, .. } => fallback(Some(native), true),
        FaceSelection::Generated { faces, native } => {
            let picks = faces
                .iter()
                .map(|face| {
                    if !features.contains(&face.feature) {
                        return Err("face producer absent");
                    }
                    named(
                        face.local_id.as_str(),
                        Some(NativeOwner::Feature(face.feature.clone())),
                    )
                })
                .collect::<Projected<Vec<_>>>();
            match picks.and_then(selection) {
                Ok(mut selection) => {
                    selection.native = vec![native.as_str().to_owned()].try_into().ok();
                    (selection, false)
                }
                Err(_) => fallback(Some(native.as_str()), true),
            }
        }
        FaceSelection::Historical {
            state,
            faces,
            native,
        } => historical_faces(
            state,
            faces.iter(),
            &[],
            &[native.as_str().to_owned()],
            model,
            feature,
        )
        .unwrap_or_else(|| fallback(Some(native.as_str()), true)),
        FaceSelection::HistoricalPartial {
            state,
            faces,
            unresolved,
            native,
        } => historical_faces(
            state,
            faces.iter(),
            unresolved.as_slice(),
            &[native.as_str().to_owned()],
            model,
            feature,
        )
        .unwrap_or_else(|| fallback(Some(native.as_str()), true)),
    }
}

fn historical_faces<'a, O: MemberOrder>(
    state: &cadmpeg_ir::ids::FeatureInputTopologyId,
    faces: impl Iterator<Item = &'a cadmpeg_ir::ids::HistoricalFaceId>,
    unresolved: &[String],
    native: &[String],
    model: &cadmpeg_ir::document::Model,
    feature: &cadmpeg_ir::features::FeatureId,
) -> Option<(Selection<O>, bool)> {
    let mut states = model
        .feature_input_topologies
        .iter()
        .filter(|input| &input.id == state && &input.input_of == feature);
    let input = states.next()?;
    if states.next().is_some() {
        return None;
    }
    let members = input.faces.iter().collect::<HashSet<_>>();
    let mut samples = HashMap::new();
    for sample in &input.face_geometry {
        samples
            .entry(&sample.face)
            .and_modify(|entry| *entry = None)
            .or_insert(Some(sample));
    }
    let mut picks = Vec::new();
    for face in faces {
        if !members.contains(face) {
            return None;
        }
        let sample = samples.get(face).copied().flatten()?;
        let mut pick = picked(PickTarget::Native { within: None });
        pick.witness = Some(face_witness(sample));
        picks.push(pick);
    }
    for text in unresolved {
        picks.push(named(text, None).ok()?);
    }
    let mut selection = selection(picks).ok()?;
    selection.native = Some(native.to_vec().try_into().ok()?);
    Some((selection, false))
}

pub(super) fn historical_profile(
    value: &PlanarProfileRef,
    model: &cadmpeg_ir::document::Model,
    feature: &cadmpeg_ir::features::FeatureId,
) -> Option<(OrderedSelection, bool)> {
    let PlanarProfileRef::HistoricalFaces {
        state,
        faces,
        native,
    } = value
    else {
        return None;
    };
    Some(
        historical_faces(state, faces.iter(), &[], native.as_slice(), model, feature)
            .unwrap_or_else(|| {
                (
                    Selection {
                        at: Anchor::Input,
                        picks: Picks::Unread,
                        native: Some(native.clone()),
                    },
                    true,
                )
            }),
    )
}

pub(super) fn stated(
    selection: &OrderedSelection,
    sketches: &super::sketch::Sketches,
    features: &BTreeSet<cadmpeg_ir::features::FeatureId>,
) -> bool {
    let stated_sketches = sketches
        .records
        .iter()
        .filter(|sketch| features.contains(&sketch.owner))
        .map(|sketch| &sketch.id)
        .collect::<BTreeSet<_>>();
    let stated_entities = sketches
        .entities
        .iter()
        .filter(|entity| stated_sketches.contains(&entity.sketch))
        .map(|entity| &entity.id)
        .collect::<BTreeSet<_>>();
    let has_sketch = |id: &cadmpeg_ir::sketches::SketchId| stated_sketches.contains(id);
    let has_entity = |id: &cadmpeg_ir::sketches::SketchEntityId| stated_entities.contains(id);
    match &selection.picks {
        Picks::Unread => true,
        Picks::Named(picks) => picks.as_slice().iter().all(|pick| match &pick.target {
            PickTarget::Sketch(id) => has_sketch(id),
            PickTarget::SketchEntity(id) => has_entity(id),
            PickTarget::SketchRegion { sketch, region } => {
                has_sketch(sketch)
                    && region
                        .outer
                        .iter()
                        .chain(region.holes.iter().flatten())
                        .all(|entry| has_entity(&entry.entity))
            }
            PickTarget::Native {
                within: Some(NativeOwner::Sketch(id)),
            } => has_sketch(id),
            PickTarget::Native {
                within: Some(NativeOwner::Feature(id)),
            } => features.contains(id),
            PickTarget::FeatureResult(id) => features.contains(id),
            _ => true,
        }),
        Picks::Rule { .. } => false,
    }
}

pub(super) fn planar(
    value: &PlanarProfileRef,
    sketches: &[Sketch],
    entities: &[SketchEntity],
) -> Projected<OrderedSelection> {
    let loop_region =
        |sketch: &cadmpeg_ir::sketches::SketchId, outer, holes: &[u32]| -> Projected<Picked> {
            let source = sketches
                .iter()
                .find(|item| &item.id == sketch)
                .ok_or("profile sketch absent")?;
            let ring = |index: u32| -> Projected<Vec<BoundaryUse>> {
                Ok(source
                    .profiles
                    .get(usize::try_from(index).map_err(|_| "profile index overflow")?)
                    .ok_or("profile index outside sketch")?
                    .iter()
                    .map(|usage| BoundaryUse {
                        entity: usage.entity.clone(),
                        fragment: None,
                    })
                    .collect())
            };
            Ok(picked(PickTarget::SketchRegion {
                sketch: sketch.clone(),
                region: SketchRegion {
                    outer: ring(outer)?,
                    holes: holes
                        .iter()
                        .map(|index| ring(*index))
                        .collect::<Projected<_>>()?,
                },
            }))
        };
    match value {
        PlanarProfileRef::Unresolved(text) | PlanarProfileRef::Native(text) => unread(Some(text)),
        PlanarProfileRef::Sketch(id) => selection(vec![picked(PickTarget::Sketch(id.clone()))]),
        PlanarProfileRef::SketchRegions { sketch, regions } => {
            let mut arrangement = None;
            let mut picks = Vec::new();
            for region in regions.iter() {
                picks.push(match region {
                    SketchProfileRegion::Loops { loops } => {
                        loop_region(sketch, loops.outer(), loops.holes())?
                    }
                    SketchProfileRegion::Trimmed {
                        outer_boundary,
                        hole_boundaries,
                    } => {
                        if arrangement.is_none() {
                            arrangement = Some(cadmpeg_ir::design::regions::Arrangement::new(
                                entities, sketch,
                            )?);
                        }
                        picked(PickTarget::SketchRegion {
                            sketch: sketch.clone(),
                            region: arrangement
                                .as_ref()
                                .ok_or("profile arrangement absent")?
                                .region(outer_boundary, hole_boundaries)?,
                        })
                    }
                });
            }
            selection(picks)
        }
        PlanarProfileRef::SketchEntities { entities, .. } => selection(
            entities
                .iter()
                .map(|id| picked(PickTarget::SketchEntity(id.clone())))
                .collect(),
        ),
        PlanarProfileRef::SketchSelection { sketch, selections } => selection(
            selections
                .iter()
                .map(|text| named(text, Some(NativeOwner::Sketch(sketch.clone()))))
                .collect::<Projected<_>>()?,
        ),
        PlanarProfileRef::HistoricalFaces { native, .. } => Ok(Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            native: Some(native.clone()),
        }),
        PlanarProfileRef::Feature(id) => {
            selection(vec![picked(PickTarget::FeatureResult(id.clone()))])
        }
        PlanarProfileRef::Generated { curves, native } => {
            let mut result = selection(
                curves
                    .iter()
                    .map(|curve| {
                        named(
                            curve.local_id.as_str(),
                            Some(NativeOwner::Feature(curve.feature.clone())),
                        )
                    })
                    .collect::<Projected<_>>()?,
            )?;
            result.native = Some(
                vec![native.as_str().to_owned()]
                    .try_into()
                    .map_err(|_| "blank profile selection")?,
            );
            Ok(result)
        }
        PlanarProfileRef::SketchProfiles { sketch, profiles } => {
            let source = sketches
                .iter()
                .find(|item| &item.id == sketch)
                .ok_or("profile sketch absent")?;
            let ([ring], [0]) = (source.profiles.as_slice(), profiles.as_slice()) else {
                return Err("selected loops have no region nesting");
            };
            // A further curve can bound a hole of the loop.
            if entities.iter().any(|entity| {
                &entity.sketch == sketch
                    && !entity.construction
                    && !matches!(
                        entity.geometry.definition(),
                        SketchGeometryDefinition::Point { .. }
                    )
                    && !ring.iter().any(|usage| &usage.entity == entity.id())
            }) {
                return Err("selected loops have no region nesting");
            }
            selection(vec![loop_region(sketch, 0, &[])?])
        }
        PlanarProfileRef::Faces(_) => Err("profile faces have no persistent input-state names"),
    }
}

/// The profile selection by its source record, within the sketch that holds it.
pub(super) fn native_profile(
    value: &PlanarProfileRef,
    scope: Option<&crate::records::feature::scope::DesignParameterScope>,
) -> Projected<OrderedSelection> {
    let (
        PlanarProfileRef::SketchProfiles { sketch, .. }
        | PlanarProfileRef::SketchRegions { sketch, .. },
        Some(scope),
    ) = (value, scope)
    else {
        return unread(None);
    };
    selection(vec![named(
        &scope.id,
        Some(NativeOwner::Sketch(sketch.clone())),
    )?])
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::features::evaluation::{FeatureInputTopology, HistoricalEdgeGeometry};
    use cadmpeg_ir::features::geometry::FinitePoint3;
    use cadmpeg_ir::features::selections::DistinctMembers;
    use cadmpeg_ir::math::Point3;

    #[test]
    fn historical_edge_keeps_its_input_state_witness() {
        let feature = cadmpeg_ir::features::FeatureId::mint("f3d:model:feature#test").unwrap();
        let state =
            cadmpeg_ir::ids::FeatureInputTopologyId::mint("f3d:history-input:state#test").unwrap();
        let edge =
            cadmpeg_ir::ids::HistoricalEdgeId::mint("f3d:history-input:edge#test:7").unwrap();
        let source =
            EdgeSelection::historical(state.clone(), vec![edge.clone()], "f3d:group#test".into())
                .unwrap();
        let point = FinitePoint3::new(Point3::new(1.0, 2.0, 3.0)).unwrap();
        let mut model = cadmpeg_ir::document::Model::default();
        model.feature_input_topologies.push(FeatureInputTopology {
            id: state,
            input_of: feature.clone(),
            bodies: DistinctMembers::default(),
            faces: DistinctMembers::default(),
            edges: vec![edge.clone()].try_into().unwrap(),
            vertices: DistinctMembers::default(),
            edge_geometry: vec![HistoricalEdgeGeometry {
                edge,
                interior: point,
                tangent: None,
                start: None,
                end: None,
                faces: DistinctMembers::default(),
                carrier: None,
                supports: Vec::new(),
            }],
            face_owners: Vec::new(),
            face_geometry: Vec::new(),
            body_writers: Vec::new(),
            native_ref: None,
        });
        let (selection, lost): (cadmpeg_ir::design::selection::OrderedSelection, _) =
            edges(&source, &model, &feature, &BTreeSet::new());
        assert!(!lost);
        let Picks::Named(picks) = selection.picks else {
            panic!("expected a witnessed edge")
        };
        assert_eq!(
            picks.as_slice()[0].witness.as_ref().unwrap().point,
            Some(point)
        );
        assert_eq!(
            selection.native.as_ref().unwrap().as_slice(),
            &["f3d:group#test"]
        );
        model.feature_input_topologies.clear();
        let (_, lost): (cadmpeg_ir::design::selection::OrderedSelection, _) =
            edges(&source, &model, &feature, &BTreeSet::new());
        assert!(lost);
    }
}
