// SPDX-License-Identifier: Apache-2.0
//! A hole start whose face list the current body carries on more than one face.
//! The list names one of those faces when they share one planar surface and
//! that plane is the placement sketch's plane.

use std::collections::HashMap;

use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::dressup::{Hole, HolePositions};
use cadmpeg_ir::design::ops::sketch::{Planar, Sketch, SketchEntity, SketchPlane};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{MemberOrder, Members, PickTarget, Picked, Picks, Selection};
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface};
use cadmpeg_ir::ids::{FaceId, SurfaceId};
use cadmpeg_ir::topology::Face;
use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;

use crate::brep::attrib::NativeIdentity;
use crate::resolved_features::hops::face_lists;

/// How far from one the absolute cosine of two axes may be. The same bound
/// `sketch::off_plane` uses for a surface normal along a sketch normal.
const AXIS_ALONG: f64 = 1.0e-8;

/// Origin-on-plane, relative to the larger coordinate, as for a sketch frame
/// on a principal plane.
const ORIGIN_ON_PLANE: f64 = 1.0e-9;

/// Resolve a hole start that names one face list when several faces of the
/// current body carry that list on one plane, and that plane is the placement
/// sketch's plane. A start that already names a face is left as read. Faces
/// of the list that do not share that plane are not a start.
pub(in crate::design_v11) fn fill_shared_plane_starts(
    features: &mut [Feature],
    sketches: &[Sketch],
    entities: &[SketchEntity<Planar>],
    identities: &[NativeIdentity<FaceId>],
    faces: &[Face],
    surfaces: &[Surface],
) {
    let surface_of = faces
        .iter()
        .map(|face| (&face.id, &face.surface))
        .collect::<HashMap<_, _>>();
    let plane_of = surfaces
        .iter()
        .filter_map(|surface| match surface.geometry.solved() {
            Some(SolvedSurfaceGeometry::Plane(plane)) => Some((&surface.id, *plane)),
            _ => None,
        })
        .collect::<HashMap<_, _>>();
    let sketch_of = entities
        .iter()
        .map(|entity| (&entity.id, &entity.sketch))
        .collect::<HashMap<_, _>>();
    let frame_of = sketches
        .iter()
        .filter_map(|sketch| {
            let SketchPlane::Placed(placed) = &sketch.plane else {
                return None;
            };
            Some((&sketch.id, placed.resolved.as_ref()?))
        })
        .collect::<HashMap<_, _>>();
    for feature in features {
        let FeatureOperation::Hole(hole) = &mut feature.definition.operation else {
            continue;
        };
        let Some(face) = shared_plane_face(
            hole,
            identities,
            &surface_of,
            &plane_of,
            &sketch_of,
            &frame_of,
        ) else {
            continue;
        };
        let Some(start) = &mut hole.start else {
            continue;
        };
        set_resolved(start, face);
    }
}

/// The face the hole's one unresolved list names, where the faces of that
/// list in the current body share the placement sketch's plane.
fn shared_plane_face<'a>(
    hole: &Hole,
    identities: &'a [NativeIdentity<FaceId>],
    surface_of: &HashMap<&FaceId, &SurfaceId>,
    plane_of: &HashMap<&SurfaceId, PlaneSurface>,
    sketch_of: &HashMap<&SketchEntityId, &SketchId>,
    frame_of: &HashMap<&SketchId, &FrameValue>,
) -> Option<&'a FaceId> {
    let start = hole.start.as_ref()?;
    let Picks::Named(members) = &start.picks else {
        return None;
    };
    let [pick] = members.as_slice() else {
        return None;
    };
    if pick.resolved.is_some() {
        return None;
    }
    let list = one_list(pick)?;
    let frame = placement_frame(hole, sketch_of, frame_of)?;
    let mut carriers = Vec::new();
    for identity in identities {
        let Some(surface) = surface_of.get(&identity.target) else {
            continue;
        };
        if !carries(&identity.values, &list)
            || carriers.iter().any(|(_, face)| *face == &identity.target)
        {
            continue;
        }
        carriers.push((*surface, &identity.target));
    }
    if carriers.len() < 2 {
        return None;
    }
    let surface = carriers[0].0;
    if carriers.iter().any(|(other, _)| *other != surface) {
        return None;
    }
    let plane = plane_of.get(surface)?;
    if !on_sketch(plane, frame) {
        return None;
    }
    carriers.iter().map(|(_, face)| *face).min()
}

/// Whether `values` is the face list `list`, or holds that list among the
/// hops it concatenates.
fn carries(values: &[u32], list: &[i64]) -> bool {
    let owned = values.iter().copied().map(i64::from).collect::<Vec<_>>();
    face_lists(&owned).is_some_and(|hops| hops.contains(&list))
}

/// The one face list a start pick stores.
fn one_list(pick: &Picked) -> Option<Vec<i64>> {
    let NativeNameValue::Integers(values) = &pick.native.as_ref()?.value else {
        return None;
    };
    let lists = face_lists(values)?;
    let [list] = lists.as_slice() else {
        return None;
    };
    Some((*list).to_vec())
}

/// The solved frame of the one sketch the hole's positions name.
fn placement_frame<'a>(
    hole: &Hole,
    sketch_of: &HashMap<&SketchEntityId, &SketchId>,
    frame_of: &HashMap<&SketchId, &'a FrameValue>,
) -> Option<&'a FrameValue> {
    let points = match &hole.positions {
        HolePositions::Points { points, .. } | HolePositions::PointsAndPlaced { points, .. } => {
            points
        }
        HolePositions::Placed(_) => return None,
    };
    let Picks::Named(members) = &points.picks else {
        return None;
    };
    let mut sketch = None;
    for pick in members.as_slice() {
        let id = match &pick.target {
            PickTarget::Sketch(id) => id,
            PickTarget::SketchEntity(id) => sketch_of.get(id).copied()?,
            _ => continue,
        };
        match sketch {
            None => sketch = Some(id),
            Some(held) if held != id => return None,
            Some(_) => {}
        }
    }
    frame_of.get(sketch?).copied()
}

/// Whether `plane` is the plane of `frame`: the normals are parallel, either
/// way, and the frame origin lies on the plane.
fn on_sketch(plane: &PlaneSurface, frame: &FrameValue) -> bool {
    let axis = plane.frame().axis().as_raw();
    let normal = frame.z_axis.as_raw();
    let alignment = axis.x * normal.x + axis.y * normal.y + axis.z * normal.z;
    if (alignment.abs() - 1.0).abs() > AXIS_ALONG {
        return false;
    }
    let origin = plane.origin().get();
    let at = frame.origin.get();
    let distance =
        (at.x - origin.x) * axis.x + (at.y - origin.y) * axis.y + (at.z - origin.z) * axis.z;
    let scale = [origin.x, origin.y, origin.z, at.x, at.y, at.z]
        .into_iter()
        .fold(1.0_f64, |scale, value| scale.max(value.abs()));
    distance.abs() <= LINEAR_RESOLUTION_MM.max(ORIGIN_ON_PLANE * scale)
}

/// State `face` as what the one pick of `selection` resolves to.
fn set_resolved<O: MemberOrder>(selection: &mut Selection<O>, face: &FaceId) {
    let Picks::Named(members) = &mut selection.picks else {
        return;
    };
    let mut picks = members.as_slice().to_vec();
    let Some(pick) = picks.first_mut() else {
        return;
    };
    pick.resolved = Some(vec![EntityRef::Face(face.clone())]);
    if let Ok(picks) = Members::new(picks) {
        *members = picks;
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::json;
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::design::ids::FeatureId;
    use cadmpeg_ir::design::ops::sketch::{Sketch, SketchEntity};
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::{FaceId, ShellId, SurfaceId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{Face, FaceLoops, Sense};

    use super::fill_shared_plane_starts;
    use crate::brep::attrib::NativeIdentity;

    fn plane(origin_z: f64, normal_z: f64) -> PlaneSurface {
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, origin_z),
            Vector3::new(0.0, 0.0, normal_z),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap()
    }

    fn surface(name: &str, plane: PlaneSurface) -> Surface {
        Surface {
            id: SurfaceId::mint(format!("synthetic:body:surface#{name}")).unwrap(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)),
            source_object: None,
        }
    }

    fn face(name: &str, surface: &SurfaceId) -> Face {
        Face {
            id: FaceId::mint(format!("synthetic:body:face#{name}")).unwrap(),
            shell: ShellId::mint("synthetic:body:shell#a").unwrap(),
            surface: surface.clone(),
            sense: Sense::Forward,
            loops: FaceLoops::Unspecified { loops: vec![] },
            name: None,
            color: None,
            tolerance: None,
        }
    }

    fn identity(face: &Face, values: &[u32]) -> NativeIdentity<FaceId> {
        NativeIdentity {
            target: face.id.clone(),
            values: values.to_vec(),
        }
    }

    fn sketch(origin_z: f64, normal_z: f64) -> Sketch {
        json::from_value(json!({
            "id": "sldprt:model:sketch#place",
            "owner": "sldprt:model:feature#sk",
            "plane": {
                "kind": "placed",
                "inputs": [],
                "after": [],
                "resolved": {
                    "origin": {"x": 0.0, "y": 0.0, "z": origin_z},
                    "x_axis": {"x": 1.0, "y": 0.0, "z": 0.0},
                    "y_axis": {"x": 0.0, "y": 1.0, "z": 0.0},
                    "z_axis": {"x": 0.0, "y": 0.0, "z": normal_z}
                },
                "resolved_in": {}
            },
            "solve": {"status": "current"},
            "loops": [],
            "native_options": {},
            "source_settings": {}
        }))
        .unwrap()
    }

    fn point_entity() -> SketchEntity<cadmpeg_ir::design::ops::sketch::Planar> {
        json::from_value(json!({
            "id": "sldprt:model:sketch-entity#p",
            "sketch": "sldprt:model:sketch#place",
            "definition": {"kind": "free", "value": {"kind": "point", "value": {"u": 1.0, "v": 2.0}}},
            "roles": [],
            "native_options": {},
            "source_settings": {}
        }))
        .unwrap()
    }

    fn hole(positions: &serde_json::Value, resolved: Option<&str>) -> Feature {
        let mut start = json!({
            "at": {"kind": "input"},
            "picks": {"kind": "named", "value": [{
                "target": {"kind": "native", "value": {}},
                "native": {"codec": "sldprt", "value": {"kind": "integers", "value": [74, 9, 100, 0, 3]}}
            }]}
        });
        if let Some(face) = resolved {
            start["picks"]["value"][0]["resolved"] = json!([{"kind": "face", "value": face}]);
        }
        let operation = json::from_value(json!({
            "kind": "hole",
            "value": {
                "positions": positions,
                "start": start,
                "shape": {"kind": "bore"},
                "series": [],
                "native_options": {},
                "source_settings": {}
            }
        }))
        .unwrap();
        feature(operation)
    }

    fn feature(operation: FeatureOperation) -> Feature {
        Feature {
            id: FeatureId::mint("sldprt:model:feature#hole").unwrap(),
            name: None,
            suppressed: None,
            definition: FeatureDefinition {
                operation,
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            unstated: None,
            native_ref: None,
        }
    }

    fn sketch_positions() -> serde_json::Value {
        json!({
            "kind": "points",
            "value": {"points": {
                "at": {"kind": "input"},
                "picks": {"kind": "named", "value": [{
                    "target": {"kind": "sketch", "value": "sldprt:model:sketch#place"}
                }]}
            }}
        })
    }

    fn entity_positions() -> serde_json::Value {
        json!({
            "kind": "points",
            "value": {"points": {
                "at": {"kind": "input"},
                "picks": {"kind": "named", "value": [{
                    "target": {"kind": "sketch_entity", "value": "sldprt:model:sketch-entity#p"}
                }]}
            }}
        })
    }

    fn resolved_of(feature: &Feature) -> Option<String> {
        let FeatureOperation::Hole(hole) = &feature.definition.operation else {
            return None;
        };
        let start = hole.start.as_ref()?;
        let cadmpeg_ir::design::selection::Picks::Named(members) = &start.picks else {
            return None;
        };
        let face = members.as_slice().first()?.resolved.as_ref()?.first()?;
        Some(face.id().to_owned())
    }

    fn fill(
        feature: &mut Feature,
        sketches: &[Sketch],
        entities: &[SketchEntity<cadmpeg_ir::design::ops::sketch::Planar>],
        faces: &[Face],
        surfaces: &[Surface],
        listed: &[u32],
    ) {
        let identities = faces
            .iter()
            .map(|face| identity(face, listed))
            .collect::<Vec<_>>();
        fill_shared_plane_starts(
            std::slice::from_mut(feature),
            sketches,
            entities,
            &identities,
            faces,
            surfaces,
        );
    }

    #[test]
    fn several_faces_of_the_sketch_plane_name_one_start() {
        let shared = surface("shared", plane(0.0, -1.0));
        let faces = [face("b", &shared.id), face("a", &shared.id)];
        let sketch = sketch(0.0, 1.0);
        let mut feature = hole(&sketch_positions(), None);
        fill(
            &mut feature,
            &[sketch],
            &[],
            &faces,
            &[shared],
            &[74, 9, 100, 0, 3],
        );
        assert_eq!(
            resolved_of(&feature).as_deref(),
            Some("synthetic:body:face#a")
        );
    }

    #[test]
    fn a_position_point_names_the_same_sketch_plane() {
        let shared = surface("shared", plane(0.0, 1.0));
        let faces = [face("b", &shared.id), face("a", &shared.id)];
        let sketch = sketch(0.0, 1.0);
        let mut feature = hole(&entity_positions(), None);
        fill(
            &mut feature,
            &[sketch],
            &[point_entity()],
            &faces,
            &[shared],
            &[74, 9, 100, 0, 3],
        );
        assert_eq!(
            resolved_of(&feature).as_deref(),
            Some("synthetic:body:face#a")
        );
    }

    #[test]
    fn faces_of_two_surfaces_name_no_start() {
        let first = surface("one", plane(0.0, 1.0));
        let second = surface("two", plane(0.0, 1.0));
        let faces = [face("a", &first.id), face("b", &second.id)];
        let sketch = sketch(0.0, 1.0);
        let mut feature = hole(&sketch_positions(), None);
        fill(
            &mut feature,
            &[sketch],
            &[],
            &faces,
            &[first, second],
            &[74, 9, 100, 0, 3],
        );
        assert_eq!(resolved_of(&feature), None);
    }

    #[test]
    fn a_plane_off_the_sketch_names_no_start() {
        let shared = surface("shared", plane(0.0, 1.0));
        let faces = [face("a", &shared.id), face("b", &shared.id)];
        let sketch = sketch(10.0, 1.0);
        let mut feature = hole(&sketch_positions(), None);
        fill(
            &mut feature,
            &[sketch],
            &[],
            &faces,
            &[shared],
            &[74, 9, 100, 0, 3],
        );
        assert_eq!(resolved_of(&feature), None);
    }

    #[test]
    fn one_face_and_a_resolved_start_stay_as_read() {
        let shared = surface("shared", plane(0.0, 1.0));
        let alone = [face("a", &shared.id)];
        let sketch = sketch(0.0, 1.0);
        let mut feature = hole(&sketch_positions(), None);
        fill(
            &mut feature,
            std::slice::from_ref(&sketch),
            &[],
            &alone,
            std::slice::from_ref(&shared),
            &[74, 9, 100, 0, 3],
        );
        assert_eq!(resolved_of(&feature), None);

        let kept = "synthetic:body:face#kept";
        let faces = [face("a", &shared.id), face("b", &shared.id)];
        let mut feature = hole(&sketch_positions(), Some(kept));
        fill(
            &mut feature,
            &[sketch],
            &[],
            &faces,
            &[shared],
            &[74, 9, 100, 0, 3],
        );
        assert_eq!(resolved_of(&feature).as_deref(), Some(kept));
    }
}
