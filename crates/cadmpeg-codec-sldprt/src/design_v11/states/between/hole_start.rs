// SPDX-License-Identifier: Apache-2.0
//! A hole start whose face list more than one face carries. The list names the
//! face of least identity among the faces that share one planar surface, when
//! that plane is the placement sketch's plane. The faces of the hole's input
//! state supply the set first; the faces of the current body supply it when the
//! input state holds none of them on that plane.

use std::collections::HashMap;

use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{FeatureId, SketchEntityId, SketchId};
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::dressup::{Hole, HolePositions};
use cadmpeg_ir::design::ops::sketch::{Planar, Sketch, SketchEntity, SketchPlane};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{MemberOrder, Members, PickTarget, Picked, Picks, Selection};
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface};
use cadmpeg_ir::ids::{FaceId, SurfaceId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Face;
use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;

use crate::brep::attrib::NativeIdentity;
use crate::loss::SldprtLossCode;
use crate::resolved_features::hops::face_lists;

/// Faces of one hole's input state that carry its start list on one plane.
pub(super) struct PlaneCarriers<'a> {
    pub(super) feature: &'a FeatureId,
    pub(super) faces: &'a [FaceId],
}

/// How far from one the absolute cosine of two axes may be. The same bound
/// `sketch::off_plane` uses for a surface normal along a sketch normal.
const AXIS_ALONG: f64 = 1.0e-8;

/// Origin-on-plane, relative to the larger coordinate, as for a sketch frame
/// on a principal plane.
const ORIGIN_ON_PLANE: f64 = 1.0e-9;

/// The faces of `hole`'s one unresolved start list in this state, when at
/// least two carry that list on one plane. The placement sketch is not
/// known while the state is read; the later pass keeps the list only when
/// that plane is the sketch's plane. A face that `faces` does not hold is
/// not a carrier.
pub(super) fn plane_start_faces(
    hole: &Hole,
    identities: &[NativeIdentity<FaceId>],
    faces: &[Face],
    surfaces: &[Surface],
) -> Option<Vec<FaceId>> {
    let indexes = Indexes::new(faces, surfaces, &[], &[]);
    let carriers = coplanar_faces(hole, identities, &indexes)?;
    if carriers.len() < 2 {
        return None;
    }
    Some(carriers.into_iter().cloned().collect())
}

/// Name each start from the faces that carry its list. A face of the hole's
/// input state that the body still holds supplies the start first, and the
/// decoder charges `design.hole-start-least-face`. Otherwise the faces of the
/// current body that carry the list supply it, and the decoder charges
/// `design.hole-start-current-face`, with `design.hole-start-least-face` when
/// several of them carry it. A start that already names a face is left as
/// read. A carrier that shares no one plane with the others names no start.
pub(super) fn apply_plane_starts(
    features: &mut [Feature],
    starts: &[PlaneCarriers<'_>],
    identities: &[NativeIdentity<FaceId>],
    sketches: &[Sketch],
    entities: &[SketchEntity<Planar>],
    faces: &[Face],
    surfaces: &[Surface],
) -> Vec<LossNote> {
    let indexes = Indexes::new(faces, surfaces, sketches, entities);
    let mut notes = Vec::new();
    for feature in features.iter_mut() {
        let FeatureOperation::Hole(hole) = &mut feature.definition.operation else {
            continue;
        };
        let recorded = starts
            .iter()
            .find(|start| start.feature == &feature.id)
            .map_or(&[][..], |start| start.faces);
        let (face, current) = match least_held(hole, recorded, &indexes) {
            Some(face) => (face.clone(), None),
            None => match least_current(hole, identities, &indexes) {
                Some((face, carriers)) => (face, Some(carriers)),
                None => continue,
            },
        };
        let Some(selection) = hole.start.as_mut() else {
            continue;
        };
        if !set_resolved(selection, &face) {
            continue;
        }
        let id = &feature.id;
        match current {
            None => notes.push(SldprtLossCode::DesignHoleStartLeastFace.note(format!(
                "{id}: several faces of the input state carry the start list on the placement \
                 sketch's plane; the face of least identity among the faces the body still holds \
                 supplies the start"
            ))),
            Some(1) => notes.push(SldprtLossCode::DesignHoleStartCurrentFace.note(format!(
                "{id}: the hole's input state holds no face that carries the start list on the \
                 placement sketch's plane; the current body carries it on one face of that plane, \
                 which supplies the start"
            ))),
            Some(carriers) => {
                notes.push(SldprtLossCode::DesignHoleStartCurrentFace.note(format!(
                    "{id}: the hole's input state holds no face that carries the start list on \
                     the placement sketch's plane; the current body carries it on {carriers} \
                     faces of that plane"
                )));
                notes.push(SldprtLossCode::DesignHoleStartLeastFace.note(format!(
                    "{id}: several faces of the current body carry the start list on the \
                     placement sketch's plane; the face of least identity supplies the start"
                )));
            }
        }
    }
    notes
}

struct Indexes<'a> {
    surfaces: HashMap<&'a FaceId, &'a SurfaceId>,
    planes: HashMap<&'a SurfaceId, PlaneSurface>,
    sketches: HashMap<&'a SketchEntityId, &'a SketchId>,
    frames: HashMap<&'a SketchId, &'a FrameValue>,
}

impl<'a> Indexes<'a> {
    fn new(
        faces: &'a [Face],
        surfaces: &'a [Surface],
        sketches: &'a [Sketch],
        entities: &'a [SketchEntity<Planar>],
    ) -> Self {
        Self {
            surfaces: faces.iter().map(|face| (&face.id, &face.surface)).collect(),
            planes: surfaces
                .iter()
                .filter_map(|surface| match surface.geometry.solved() {
                    Some(SolvedSurfaceGeometry::Plane(plane)) => Some((&surface.id, *plane)),
                    _ => None,
                })
                .collect(),
            sketches: entities
                .iter()
                .map(|entity| (&entity.id, &entity.sketch))
                .collect(),
            frames: sketches
                .iter()
                .filter_map(|sketch| {
                    let SketchPlane::Placed(placed) = &sketch.plane else {
                        return None;
                    };
                    Some((&sketch.id, placed.resolved.as_ref()?))
                })
                .collect(),
        }
    }
}

/// Carriers of the hole's one unresolved list that share one plane.
/// `identities` name the faces of the state under test.
fn coplanar_faces<'a>(
    hole: &Hole,
    identities: &'a [NativeIdentity<FaceId>],
    indexes: &Indexes<'_>,
) -> Option<Vec<&'a FaceId>> {
    let carriers = list_carriers(hole, identities, indexes)?;
    one_plane(&carriers, indexes)
}

/// The faces of the state under test that carry the hole's one unresolved
/// start list, by surface. A face that `indexes` does not hold is not a
/// carrier.
fn list_carriers<'a, 'i>(
    hole: &Hole,
    identities: &'a [NativeIdentity<FaceId>],
    indexes: &'i Indexes<'i>,
) -> Option<Vec<(&'i SurfaceId, &'a FaceId)>> {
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
    let mut carriers = Vec::new();
    for identity in identities {
        let Some(surface) = indexes.surfaces.get(&identity.target) else {
            continue;
        };
        if !carries(&identity.values, &list)
            || carriers.iter().any(|(_, face)| *face == &identity.target)
        {
            continue;
        }
        carriers.push((*surface, &identity.target));
    }
    Some(carriers)
}

/// The least face of the current body that carries the hole's one start list,
/// with how many faces carry it there, when those faces share the placement
/// sketch's plane.
fn least_current(
    hole: &Hole,
    identities: &[NativeIdentity<FaceId>],
    indexes: &Indexes<'_>,
) -> Option<(FaceId, usize)> {
    let carriers = list_carriers(hole, identities, indexes)?;
    let frame = placement_frame(hole, &indexes.sketches, &indexes.frames)?;
    let faces = one_sketch_plane(&carriers, indexes, frame)?;
    let carriers = faces.len();
    faces
        .into_iter()
        .min()
        .cloned()
        .map(|face| (face, carriers))
}

/// Faces that share one planar surface.
fn one_plane<'a>(
    carriers: &[(&SurfaceId, &'a FaceId)],
    indexes: &Indexes<'_>,
) -> Option<Vec<&'a FaceId>> {
    if carriers.is_empty() {
        return None;
    }
    let surface = carriers[0].0;
    if carriers.iter().any(|(other, _)| *other != surface) {
        return None;
    }
    indexes.planes.get(surface)?;
    Some(carriers.iter().map(|(_, face)| *face).collect())
}

/// The least recorded face that this body still holds on the sketch plane.
fn least_held<'a>(
    hole: &Hole,
    recorded: &'a [FaceId],
    indexes: &Indexes<'_>,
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
    let frame = placement_frame(hole, &indexes.sketches, &indexes.frames)?;
    let mut carriers = Vec::new();
    for face in recorded {
        let Some(surface) = indexes.surfaces.get(face) else {
            continue;
        };
        if carriers.iter().any(|(_, held)| *held == face) {
            continue;
        }
        carriers.push((*surface, face));
    }
    one_sketch_plane(&carriers, indexes, frame).and_then(|faces| faces.into_iter().min())
}

fn one_sketch_plane<'a>(
    carriers: &[(&SurfaceId, &'a FaceId)],
    indexes: &Indexes<'_>,
    frame: &FrameValue,
) -> Option<Vec<&'a FaceId>> {
    if carriers.is_empty() {
        return None;
    }
    let surface = carriers[0].0;
    if carriers.iter().any(|(other, _)| *other != surface) {
        return None;
    }
    let plane = indexes.planes.get(surface)?;
    if !on_sketch(plane, frame) {
        return None;
    }
    Some(carriers.iter().map(|(_, face)| *face).collect())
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
fn set_resolved<O: MemberOrder>(selection: &mut Selection<O>, face: &FaceId) -> bool {
    let Picks::Named(members) = &mut selection.picks else {
        return false;
    };
    let mut picks = members.as_slice().to_vec();
    let Some(pick) = picks.first_mut() else {
        return false;
    };
    pick.resolved = Some(vec![EntityRef::Face(face.clone())]);
    if let Ok(picks) = Members::new(picks) {
        *members = picks;
        return true;
    }
    false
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

    use cadmpeg_ir::report::loss::LossNote;

    use super::{apply_plane_starts, plane_start_faces, PlaneCarriers};
    use crate::brep::attrib::NativeIdentity;
    use crate::loss::SldprtLossCode;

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
    ) -> Vec<LossNote> {
        let identities = faces
            .iter()
            .map(|face| identity(face, listed))
            .collect::<Vec<_>>();
        let carriers = {
            let FeatureOperation::Hole(hole) = &feature.definition.operation else {
                return Vec::new();
            };
            plane_start_faces(hole, &identities, faces, surfaces)
        };
        let id = feature.id.clone();
        let held = carriers
            .as_ref()
            .map(|faces| PlaneCarriers {
                feature: &id,
                faces,
            })
            .into_iter()
            .collect::<Vec<_>>();
        apply_plane_starts(
            std::slice::from_mut(feature),
            &held,
            &identities,
            sketches,
            entities,
            faces,
            surfaces,
        )
    }

    fn codes(notes: &[LossNote]) -> Vec<&str> {
        notes.iter().map(|note| note.code.local_code()).collect()
    }

    fn charged(notes: &[LossNote]) -> bool {
        notes.len() == 1
            && notes[0].code == SldprtLossCode::DesignHoleStartLeastFace.kind()
            && notes[0].code.local_code() == "design.hole-start-least-face"
            && notes[0].message.contains("several faces")
            && notes[0].message.contains("least identity")
    }

    fn assumed(notes: &[LossNote]) -> bool {
        notes.len() == 1
            && notes[0].code == SldprtLossCode::DesignHoleStartCurrentFace.kind()
            && notes[0]
                .message
                .contains("the current body carries it on one face")
    }

    #[test]
    fn several_faces_of_the_sketch_plane_name_one_start() {
        let shared = surface("shared", plane(0.0, -1.0));
        let faces = [face("b", &shared.id), face("a", &shared.id)];
        let sketch = sketch(0.0, 1.0);
        let mut feature = hole(&sketch_positions(), None);
        let notes = fill(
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
        assert!(charged(&notes));
    }

    #[test]
    fn a_position_point_names_the_same_sketch_plane() {
        let shared = surface("shared", plane(0.0, 1.0));
        let faces = [face("b", &shared.id), face("a", &shared.id)];
        let sketch = sketch(0.0, 1.0);
        let mut feature = hole(&entity_positions(), None);
        let notes = fill(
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
        assert!(charged(&notes));
    }

    #[test]
    fn faces_of_two_surfaces_name_no_start() {
        let first = surface("one", plane(0.0, 1.0));
        let second = surface("two", plane(0.0, 1.0));
        let faces = [face("a", &first.id), face("b", &second.id)];
        let sketch = sketch(0.0, 1.0);
        let mut feature = hole(&sketch_positions(), None);
        let notes = fill(
            &mut feature,
            &[sketch],
            &[],
            &faces,
            &[first, second],
            &[74, 9, 100, 0, 3],
        );
        assert_eq!(resolved_of(&feature), None);
        assert!(notes.is_empty());
    }

    #[test]
    fn a_plane_off_the_sketch_names_no_start() {
        let shared = surface("shared", plane(0.0, 1.0));
        let faces = [face("a", &shared.id), face("b", &shared.id)];
        let sketch = sketch(10.0, 1.0);
        let mut feature = hole(&sketch_positions(), None);
        let notes = fill(
            &mut feature,
            &[sketch],
            &[],
            &faces,
            &[shared],
            &[74, 9, 100, 0, 3],
        );
        assert_eq!(resolved_of(&feature), None);
        assert!(notes.is_empty());
    }

    #[test]
    fn one_face_of_the_current_body_names_the_start() {
        let shared = surface("shared", plane(0.0, 1.0));
        let alone = [face("a", &shared.id)];
        let sketch = sketch(0.0, 1.0);
        let mut feature = hole(&sketch_positions(), None);
        let notes = fill(
            &mut feature,
            std::slice::from_ref(&sketch),
            &[],
            &alone,
            std::slice::from_ref(&shared),
            &[74, 9, 100, 0, 3],
        );
        assert_eq!(
            resolved_of(&feature).as_deref(),
            Some("synthetic:body:face#a")
        );
        assert!(assumed(&notes));
    }

    #[test]
    fn several_faces_of_the_current_body_name_the_least() {
        let shared = surface("shared", plane(0.0, 1.0));
        let faces = [face("b", &shared.id), face("a", &shared.id)];
        let identities = faces
            .iter()
            .map(|face| identity(face, &[74, 9, 100, 0, 3]))
            .collect::<Vec<_>>();
        let sketch = sketch(0.0, 1.0);
        let mut feature = hole(&sketch_positions(), None);
        let notes = apply_plane_starts(
            std::slice::from_mut(&mut feature),
            &[],
            &identities,
            std::slice::from_ref(&sketch),
            &[],
            &faces,
            std::slice::from_ref(&shared),
        );
        assert_eq!(
            resolved_of(&feature).as_deref(),
            Some("synthetic:body:face#a")
        );
        assert_eq!(
            codes(&notes),
            [
                "design.hole-start-current-face",
                "design.hole-start-least-face"
            ]
        );
        assert!(notes[1].message.contains("least identity"));
    }

    #[test]
    fn the_input_state_face_is_named_before_the_current_body() {
        let shared = surface("shared", plane(0.0, 1.0));
        let faces = [face("a", &shared.id), face("z", &shared.id)];
        let gone = face("n", &shared.id);
        let recorded = [faces[1].id.clone(), gone.id];
        let identities = faces
            .iter()
            .map(|face| identity(face, &[74, 9, 100, 0, 3]))
            .collect::<Vec<_>>();
        let sketch = sketch(0.0, 1.0);
        let mut feature = hole(&sketch_positions(), None);
        let id = feature.id.clone();
        let notes = apply_plane_starts(
            std::slice::from_mut(&mut feature),
            &[PlaneCarriers {
                feature: &id,
                faces: &recorded,
            }],
            &identities,
            std::slice::from_ref(&sketch),
            &[],
            &faces,
            std::slice::from_ref(&shared),
        );
        assert_eq!(
            resolved_of(&feature).as_deref(),
            Some("synthetic:body:face#z")
        );
        assert!(charged(&notes));
    }

    #[test]
    fn a_hole_whose_positions_name_no_sketch_names_no_start() {
        let shared = surface("shared", plane(0.0, 1.0));
        let faces = [face("a", &shared.id)];
        let identities = faces
            .iter()
            .map(|face| identity(face, &[74, 9, 100, 0, 3]))
            .collect::<Vec<_>>();
        let positions = json!({
            "kind": "points",
            "value": {"points": {
                "at": {"kind": "input"},
                "picks": {"kind": "named", "value": [{
                    "target": {"kind": "feature", "value": "sldprt:model:feature#datum"}
                }]}
            }}
        });
        let mut feature = hole(&positions, None);
        let notes = apply_plane_starts(
            std::slice::from_mut(&mut feature),
            &[],
            &identities,
            &[],
            &[],
            &faces,
            std::slice::from_ref(&shared),
        );
        assert_eq!(resolved_of(&feature), None);
        assert!(notes.is_empty());
    }

    #[test]
    fn a_start_that_names_a_face_stays_as_read() {
        let shared = surface("shared", plane(0.0, 1.0));
        let kept = "synthetic:body:face#kept";
        let faces = [face("a", &shared.id), face("b", &shared.id)];
        let mut feature = hole(&sketch_positions(), Some(kept));
        let notes = fill(
            &mut feature,
            &[sketch(0.0, 1.0)],
            &[],
            &faces,
            &[shared],
            &[74, 9, 100, 0, 3],
        );
        assert_eq!(resolved_of(&feature).as_deref(), Some(kept));
        assert!(notes.is_empty());
    }

    #[test]
    fn a_later_fragment_does_not_supply_the_start() {
        let shared = surface("shared", plane(0.0, 1.0));
        let input = [face("z", &shared.id), face("m", &shared.id)];
        let sketch = sketch(0.0, 1.0);
        let listed = [74, 9, 100, 0, 3];
        let identities = input
            .iter()
            .map(|face| identity(face, &listed))
            .collect::<Vec<_>>();
        let mut feature = hole(&sketch_positions(), None);
        let carriers = {
            let FeatureOperation::Hole(hole) = &feature.definition.operation else {
                panic!("hole");
            };
            plane_start_faces(hole, &identities, &input, std::slice::from_ref(&shared))
                .expect("the input state carries the list on two faces")
        };
        let id = feature.id.clone();
        let fragment = face("a", &shared.id);
        let survivor = face("z", &shared.id);
        let notes = apply_plane_starts(
            std::slice::from_mut(&mut feature),
            &[PlaneCarriers {
                feature: &id,
                faces: &carriers,
            }],
            &identities,
            std::slice::from_ref(&sketch),
            &[],
            &[fragment, survivor],
            std::slice::from_ref(&shared),
        );
        assert_eq!(
            resolved_of(&feature).as_deref(),
            Some("synthetic:body:face#z")
        );
        assert!(charged(&notes));

        let mut feature = hole(&sketch_positions(), None);
        let fragment = face("a", &shared.id);
        let notes = apply_plane_starts(
            std::slice::from_mut(&mut feature),
            &[PlaneCarriers {
                feature: &id,
                faces: &carriers,
            }],
            &identities,
            std::slice::from_ref(&sketch),
            &[],
            std::slice::from_ref(&fragment),
            std::slice::from_ref(&shared),
        );
        assert_eq!(resolved_of(&feature), None);
        assert!(notes.is_empty());
    }
}
