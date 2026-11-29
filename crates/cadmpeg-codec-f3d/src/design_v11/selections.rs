// SPDX-License-Identifier: Apache-2.0
//! Selections of the operands of projected features.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::selection::{
    Anchor, BoundaryUse, MemberOrder, Members, NativeOwner, OrderedSelection, PickTarget, Picked,
    Picks, Selection, SketchRegion,
};
use cadmpeg_ir::features::profiles::{PlanarProfileRef, ProfileRef, SketchProfileRegion};
use cadmpeg_ir::features::selections::{EdgeSelection, FaceSelection};
use cadmpeg_ir::sketches::Sketch;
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
        pick.witness = Some(cadmpeg_ir::design::selection::Witness::edge_sample(sample));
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
    use cadmpeg_ir::features::evaluation::HistoricalFaceSurface as OldSurface;
    use cadmpeg_ir::geometry::InlineSurface;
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
        let mut pick = picked(PickTarget::Native { within: None });
        if let Some((scope, prefix)) = state.as_str().split_once(":state#") {
            let expected = format!("{scope}:face#{prefix}:");
            if let Some(slot) = face
                .as_str()
                .strip_prefix(&expected)
                .and_then(|s| s.parse::<i64>().ok())
                .filter(|slot| *slot >= 0)
            {
                if face.as_str() == format!("{expected}{slot}") {
                    pick.native = Some(NativeName {
                        codec: cadmpeg_ir::codec_id!("f3d"),
                        value: NativeNameValue::Integers(vec![slot]),
                    });
                }
            }
        }
        if let Some(sample) = samples.get(face).copied().flatten() {
            let surface = match &sample.surface {
                OldSurface::Plane(value) => InlineSurface::Plane(*value),
                OldSurface::Cylinder(value) => InlineSurface::Cylinder(*value),
                OldSurface::Cone(value) => InlineSurface::Cone(*value),
                OldSurface::Sphere(value) => InlineSurface::Sphere(*value),
                OldSurface::Torus(value) => InlineSurface::Torus(*value),
                OldSurface::Nurbs(value) => InlineSurface::Nurbs(value.clone()),
            };
            pick.witness = Some(cadmpeg_ir::design::selection::Witness {
                point: None,
                direction: None,
                endpoints: None,
                frame: None,
                curves: Vec::new(),
                surface: Some(surface),
                body: None,
            });
        } else if pick.native.is_none() {
            return None;
        }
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
                        .chain(region.holes.iter().flatten().flatten())
                        .all(|entry| has_entity(&entry.entity))
            }
            PickTarget::SketchLoops { sketch, loops } => {
                has_sketch(sketch)
                    && loops
                        .iter()
                        .flatten()
                        .all(|usage| has_entity(&usage.entity))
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

pub(super) fn profile(value: &ProfileRef, sketches: &[Sketch]) -> Projected<OrderedSelection> {
    match value {
        ProfileRef::Planar(value) => planar(value, sketches),
        _ => Err("the spatial profile has no planar selection"),
    }
}

pub(super) fn planar(value: &PlanarProfileRef, sketches: &[Sketch]) -> Projected<OrderedSelection> {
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
                        interval: None,
                        reversed: None,
                    })
                    .collect())
            };
            Ok(picked(PickTarget::SketchRegion {
                sketch: sketch.clone(),
                region: SketchRegion {
                    outer: ring(outer)?,
                    holes: Some(
                        holes
                            .iter()
                            .map(|index| ring(*index))
                            .collect::<Projected<_>>()?,
                    ),
                },
            }))
        };
    match value {
        PlanarProfileRef::Unresolved(text) | PlanarProfileRef::Native(text) => unread(Some(text)),
        PlanarProfileRef::Sketch(id) => selection(vec![picked(PickTarget::Sketch(id.clone()))]),
        PlanarProfileRef::SketchRegions { sketch, regions } => {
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
                        let ring = |uses: &[cadmpeg_ir::features::profiles::SketchProfileBoundaryUse]| -> Projected<Vec<BoundaryUse>> {
                            uses.iter().map(|usage| {
                                let [start, end] = usage.parameter_range.endpoints();
                                Ok(BoundaryUse {
                                    entity: usage.entity.clone(), fragment: None,
                                    interval: Some([
                                        cadmpeg_ir::scalar::FiniteReal::new(start).ok_or("invalid boundary start")?,
                                        cadmpeg_ir::scalar::FiniteReal::new(end).ok_or("invalid boundary end")?,
                                    ]),
                                    reversed: Some(usage.reversed),
                                })
                            }).collect()
                        };
                        picked(PickTarget::SketchRegion {
                            sketch: sketch.clone(),
                            region: SketchRegion {
                                outer: ring(outer_boundary)?,
                                holes: Some(hole_boundaries.iter().map(|hole| ring(hole.as_slice())).collect::<Projected<_>>()?),
                            },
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
            let loops = profiles
                .iter()
                .map(|index| {
                    let index = usize::try_from(*index).map_err(|_| "profile index overflow")?;
                    let ring = source
                        .profiles
                        .get(index)
                        .ok_or("profile index outside sketch")?;
                    Ok(ring
                        .iter()
                        .map(|usage| cadmpeg_ir::design::selection::SketchLoopUse {
                            entity: usage.entity.clone(),
                            reversed: usage.reversed,
                        })
                        .collect())
                })
                .collect::<Projected<_>>()?;
            selection(vec![picked(PickTarget::SketchLoops {
                sketch: sketch.clone(),
                loops,
            })])
        }
        PlanarProfileRef::Faces(_) => Err("profile faces have no persistent input-state names"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::features::evaluation::{FeatureInputTopology, HistoricalEdgeGeometry};
    use cadmpeg_ir::features::geometry::FinitePoint3;
    use cadmpeg_ir::features::selections::DistinctMembers;
    use cadmpeg_ir::math::Point3;

    #[test]
    fn selected_loops_keep_members_and_traversal_without_nesting() {
        use cadmpeg_ir::sketches::{SketchEntityId, SketchEntityUse, SketchId, SketchPlacement};
        let id = SketchId::mint("f3d:model:sketch#test").unwrap();
        let first = SketchEntityId::mint("f3d:model:sketch-entity#first").unwrap();
        let second = SketchEntityId::mint("f3d:model:sketch-entity#second").unwrap();
        let sketch = Sketch {
            id: id.clone(),
            name: None,
            configuration: None,
            visible: None,
            placement: SketchPlacement::Unresolved {},
            native_ref: None,
            profiles: vec![
                vec![SketchEntityUse {
                    entity: first.clone(),
                    reversed: false,
                }],
                vec![SketchEntityUse {
                    entity: second.clone(),
                    reversed: true,
                }],
            ]
            .try_into()
            .unwrap(),
        };
        let value = PlanarProfileRef::sketch_profiles(id.clone(), vec![1, 0]).unwrap();
        let selection = planar(&value, &[sketch]).unwrap();
        let Picks::Named(picks) = selection.picks else {
            panic!("expected selected loops")
        };
        let PickTarget::SketchLoops { sketch, loops } = &picks.as_slice()[0].target else {
            panic!("expected selected loops")
        };
        assert_eq!(sketch, &id);
        assert_eq!(loops[0][0].entity, second);
        assert!(loops[0][0].reversed);
        assert_eq!(loops[1][0].entity, first);
        assert!(!loops[1][0].reversed);
    }

    #[test]
    fn trimmed_region_keeps_stored_intervals_without_an_arrangement() {
        use cadmpeg_ir::features::profiles::SketchProfileBoundaryUse;
        use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
        use cadmpeg_ir::sketches::{SketchEntityId, SketchId};
        let sketch = SketchId::mint("f3d:model:sketch#test").unwrap();
        let entity = SketchEntityId::mint("f3d:model:sketch-entity#test").unwrap();
        let region = SketchProfileRegion::trimmed(
            vec![SketchProfileBoundaryUse {
                entity: entity.clone(),
                parameter_range: DirectedParameterRange::new([0.25, 0.75]).unwrap(),
                reversed: true,
            }],
            vec![],
        )
        .unwrap();
        let value = PlanarProfileRef::sketch_regions(sketch.clone(), vec![region]).unwrap();
        let selection = planar(&value, &[]).unwrap();
        let Picks::Named(picks) = selection.picks else {
            panic!("expected region")
        };
        let PickTarget::SketchRegion {
            sketch: actual,
            region,
        } = &picks.as_slice()[0].target
        else {
            panic!("expected region")
        };
        assert_eq!(actual, &sketch);
        assert_eq!(region.outer[0].entity, entity);
        assert_eq!(
            region.outer[0]
                .interval
                .unwrap()
                .map(cadmpeg_ir::scalar::FiniteReal::get),
            [0.25, 0.75]
        );
        assert_eq!(region.outer[0].reversed, Some(true));
        assert_eq!(region.holes, Some(vec![]));
    }

    #[test]
    fn historical_faces_keep_coplanar_slots_and_nurbs_witnesses() {
        use cadmpeg_ir::features::evaluation::{
            FeatureInputTopology, HistoricalFaceGeometry, HistoricalFaceSurface,
        };
        use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
        use cadmpeg_ir::math::{Point3, Vector3};
        let feature = cadmpeg_ir::features::FeatureId::mint("f3d:model:feature#test").unwrap();
        let prefix = crate::ids::feature_input_prefix(&feature, 7);
        let state = crate::ids::history_input_state_id(&prefix);
        let faces = [
            crate::ids::history_input_face_id(&prefix, 11),
            crate::ids::history_input_face_id(&prefix, 12),
            crate::ids::history_input_face_id(&prefix, 13),
        ];
        let surface = cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap();
        let nurbs = NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceLanes::new(
                vec![
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                    vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 1.0)],
                ],
                None,
            ),
            false,
        )
        .unwrap();
        let mut model = cadmpeg_ir::document::Model::default();
        model.feature_input_topologies.push(FeatureInputTopology {
            id: state.clone(),
            input_of: feature.clone(),
            bodies: DistinctMembers::default(),
            faces: faces.to_vec().try_into().unwrap(),
            edges: DistinctMembers::default(),
            vertices: DistinctMembers::default(),
            edge_geometry: Vec::new(),
            face_owners: Vec::new(),
            face_geometry: faces
                .iter()
                .enumerate()
                .map(|(index, face)| HistoricalFaceGeometry {
                    face: face.clone(),
                    surface: if index == 2 {
                        HistoricalFaceSurface::Nurbs(nurbs.clone())
                    } else {
                        HistoricalFaceSurface::Plane(surface)
                    },
                    reversed: false,
                })
                .collect(),
            body_writers: Vec::new(),
            native_ref: None,
        });
        let (selection, lost): (cadmpeg_ir::design::selection::SetSelection, _) = historical_faces(
            &state,
            faces.iter(),
            &[],
            &["f3d:selection#test".into()],
            &model,
            &feature,
        )
        .unwrap();
        assert!(!lost);
        let Picks::Named(picks) = selection.picks else {
            panic!("expected faces")
        };
        assert_eq!(picks.as_slice().len(), 3);
        assert!(matches!(
            &picks.as_slice()[2].witness.as_ref().unwrap().surface,
            Some(cadmpeg_ir::geometry::InlineSurface::Nurbs(_))
        ));
        let names: Vec<_> = picks
            .as_slice()
            .iter()
            .map(|pick| &pick.native.as_ref().unwrap().value)
            .collect();
        assert_eq!(
            names,
            vec![
                &NativeNameValue::Integers(vec![11]),
                &NativeNameValue::Integers(vec![12]),
                &NativeNameValue::Integers(vec![13])
            ]
        );
    }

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
