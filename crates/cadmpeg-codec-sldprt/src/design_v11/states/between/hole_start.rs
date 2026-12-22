// SPDX-License-Identifier: Apache-2.0
//! Hole starts whose stored face list a state carries on a face that the start
//! pick does not name. The faces of the hole's input state that the current
//! body still holds supply the start first. The faces of one body of the
//! current geometry supply it when the decoder resolved none of the input
//! state's faces on the placement sketch's plane, and no feature after the
//! hole made them.

use std::collections::{HashMap, HashSet};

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
use cadmpeg_ir::ids::{BodyId, FaceId, RegionId, ShellId, SurfaceId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{Face, Region, Shell};
use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;

use crate::brep::attrib::NativeIdentity;
use crate::loss::SldprtLossCode;
use crate::resolved_features::hops::face_lists;

/// The faces of one hole's input state that carry its start list.
pub(in crate::design_v11) struct StateCarriers<'a> {
    pub(super) feature: &'a FeatureId,
    pub(super) faces: &'a [FaceId],
}

/// The current geometry's faces, the stored lists they carry, and the position
/// in the timeline of the feature that made each of them.
pub(in crate::design_v11) struct CurrentFaces<'a> {
    pub(super) identities: &'a [NativeIdentity<FaceId>],
    pub(super) makers: &'a HashMap<&'a FaceId, usize>,
    pub(super) faces: &'a [Face],
    pub(super) surfaces: &'a [Surface],
    pub(super) shells: &'a [Shell],
    pub(super) regions: &'a [Region],
}

/// How far from one the absolute cosine of two axes may be. The same bound
/// `sketch::off_plane` uses for a surface normal along a sketch normal.
const AXIS_ALONG: f64 = 1.0e-8;

/// Origin-on-plane, relative to the larger coordinate, as for a sketch frame
/// on a principal plane.
const ORIGIN_ON_PLANE: f64 = 1.0e-9;

/// The faces of `faces` that carry the list of `hole`'s one unresolved start
/// pick, when the state holds at least one such face. The placement sketch is
/// not known while the state is read; the later pass keeps the faces the
/// current body still holds on the sketch's plane. A face that `faces` does
/// not hold is not a carrier.
pub(super) fn start_carriers(
    hole: &Hole,
    identities: &[NativeIdentity<FaceId>],
    faces: &[Face],
) -> Option<Vec<FaceId>> {
    let held = held_faces(faces);
    let carriers = list_carriers(hole, identities, &held)?;
    (!carriers.is_empty()).then(|| carriers.into_iter().cloned().collect())
}

/// Name each start from the faces that carry its list. A face of the hole's
/// input state that the current body still holds supplies the start first: the
/// decoder charges `design.hole-start-state-face` when the current body holds
/// one such face, and `design.hole-start-least-face` when it holds several.
/// Otherwise a face of one body of the current geometry that carries the list
/// on the placement sketch's plane, which no feature after the hole made,
/// supplies it, and the decoder charges `design.hole-start-current-face`, with
/// `design.hole-start-least-face` when several of them carry it. A start that
/// already names a face is left as read. Carriers that share no one plane, or
/// that lie in more than one body, name no start.
pub(super) fn apply_plane_starts(
    features: &mut [Feature],
    starts: &[StateCarriers<'_>],
    current: &CurrentFaces<'_>,
    sketches: &[Sketch],
    entities: &[SketchEntity<Planar>],
) -> Vec<LossNote> {
    let indexes = Indexes::new(current, sketches, entities);
    let mut notes = Vec::new();
    for (at, feature) in features.iter_mut().enumerate() {
        let FeatureOperation::Hole(hole) = &mut feature.definition.operation else {
            continue;
        };
        let recorded = starts
            .iter()
            .find(|start| start.feature == &feature.id)
            .map_or(&[][..], |start| start.faces);
        let (face, carriers, from_state) = match held_start(hole, recorded, &indexes) {
            Some((face, carriers)) => (face, carriers, true),
            None => match current_start(hole, at, current, &indexes) {
                Some((face, carriers)) => (face, carriers, false),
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
        if from_state {
            notes.push(if carriers == 1 {
                SldprtLossCode::DesignHoleStartStateFace.note(format!(
                    "{id}: the current body holds the start list of the input state on one face of \
                     the placement sketch's plane; that face supplies the start"
                ))
            } else {
                SldprtLossCode::DesignHoleStartLeastFace.note(format!(
                    "{id}: the current body holds the start list of the input state on {carriers} \
                     faces of the placement sketch's plane; the face of least identity among them \
                     supplies the start"
                ))
            });
            continue;
        }
        notes.push(
            SldprtLossCode::DesignHoleStartCurrentFace.note(if carriers == 1 {
                format!(
                    "{id}: the decoder resolved no face of the input state that carries the start \
                 list on the placement sketch's plane; the current body carries it on one face \
                 of that plane in one body, which no feature after the hole made, and that face \
                 supplies the start"
                )
            } else {
                format!(
                    "{id}: the decoder resolved no face of the input state that carries the start \
                 list on the placement sketch's plane; the current body carries it on {carriers} \
                 faces of that plane in one body, none of them made by a feature after the hole"
                )
            }),
        );
        if carriers > 1 {
            notes.push(SldprtLossCode::DesignHoleStartLeastFace.note(format!(
                "{id}: several faces of the current body carry the start list on the placement \
                 sketch's plane; the face of least identity supplies the start"
            )));
        }
    }
    notes
}

struct Indexes<'a> {
    surfaces: HashMap<&'a FaceId, &'a SurfaceId>,
    planes: HashMap<&'a SurfaceId, PlaneSurface>,
    bodies: HashMap<&'a FaceId, &'a BodyId>,
    sketches: HashMap<&'a SketchEntityId, &'a SketchId>,
    frames: HashMap<&'a SketchId, &'a FrameValue>,
}

impl<'a> Indexes<'a> {
    fn new(
        current: &'a CurrentFaces<'a>,
        sketches: &'a [Sketch],
        entities: &'a [SketchEntity<Planar>],
    ) -> Self {
        let regions: HashMap<&RegionId, &BodyId> = current
            .regions
            .iter()
            .map(|region| (&region.id, &region.body))
            .collect();
        let shells: HashMap<&ShellId, &RegionId> = current
            .shells
            .iter()
            .map(|shell| (&shell.id, &shell.region))
            .collect();
        Self {
            surfaces: current
                .faces
                .iter()
                .map(|face| (&face.id, &face.surface))
                .collect(),
            planes: current
                .surfaces
                .iter()
                .filter_map(|surface| match surface.geometry.solved() {
                    Some(SolvedSurfaceGeometry::Plane(plane)) => Some((&surface.id, *plane)),
                    _ => None,
                })
                .collect(),
            bodies: current
                .faces
                .iter()
                .filter_map(|face| {
                    let region = shells.get(&face.shell)?;
                    Some((&face.id, *regions.get(*region)?))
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

/// The faces of `faces`, as the ids a stored list may name.
fn held_faces(faces: &[Face]) -> HashSet<&FaceId> {
    faces.iter().map(|face| &face.id).collect()
}

/// The least recorded face that the current body still holds on the placement
/// sketch's plane, and how many recorded faces the current body holds there.
fn held_start(hole: &Hole, recorded: &[FaceId], indexes: &Indexes<'_>) -> Option<(FaceId, usize)> {
    start_pick(hole)?;
    let frame = placement_frame(hole, &indexes.sketches, &indexes.frames)?;
    let carriers = recorded
        .iter()
        .filter_map(|face| Some((*indexes.surfaces.get(face)?, face)))
        .collect::<Vec<_>>();
    let faces = one_sketch_plane(&carriers, indexes, frame)?;
    let carriers = faces.len();
    faces
        .into_iter()
        .min()
        .cloned()
        .map(|face| (face, carriers))
}

/// The least face of one body of the current geometry that carries the hole's
/// start list on the placement sketch's plane, with how many faces carry it
/// there, when those faces lie before `at` in the timeline and no feature
/// after it made one of them.
fn current_start(
    hole: &Hole,
    at: usize,
    current: &CurrentFaces<'_>,
    indexes: &Indexes<'_>,
) -> Option<(FaceId, usize)> {
    start_pick(hole)?;
    let held = held_faces(current.faces);
    let carriers = list_carriers(hole, current.identities, &held)?;
    let frame = placement_frame(hole, &indexes.sketches, &indexes.frames)?;
    let mut admitted = Vec::new();
    for face in carriers {
        if current.makers.get(face).is_none_or(|maker| *maker >= at) {
            continue;
        }
        let Some(surface) = indexes.surfaces.get(face) else {
            continue;
        };
        admitted.push((*surface, face));
    }
    let faces = one_sketch_plane(&admitted, indexes, frame)?;
    if !one_body(&faces, indexes) {
        return None;
    }
    let carriers = faces.len();
    faces
        .into_iter()
        .min()
        .cloned()
        .map(|face| (face, carriers))
}

/// The faces of the state under test that carry the hole's one unresolved
/// start list. A face that `held` does not hold is not a carrier.
fn list_carriers<'a>(
    hole: &Hole,
    identities: &'a [NativeIdentity<FaceId>],
    held: &HashSet<&FaceId>,
) -> Option<Vec<&'a FaceId>> {
    let list = one_list(start_pick(hole)?)?;
    let mut carriers = Vec::new();
    for identity in identities {
        if !held.contains(&identity.target) || !carries(&identity.values, &list) {
            continue;
        }
        if carriers.contains(&&identity.target) {
            continue;
        }
        carriers.push(&identity.target);
    }
    Some(carriers)
}

/// Whether the faces belong to one body of the current geometry.
fn one_body(faces: &[&FaceId], indexes: &Indexes<'_>) -> bool {
    let mut body = None;
    for face in faces {
        let Some(found) = indexes.bodies.get(*face) else {
            return false;
        };
        match body {
            None => body = Some(found),
            Some(held) if held != found => return false,
            Some(_) => {}
        }
    }
    body.is_some()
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

/// The one pick of a hole's start that holds a face list and no resolved face.
fn start_pick(hole: &Hole) -> Option<&Picked> {
    let Picks::Named(members) = &hole.start.as_ref()?.picks else {
        return None;
    };
    let [pick] = members.as_slice() else {
        return None;
    };
    pick.resolved.is_none().then_some(pick)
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
    use std::collections::HashMap;

    use cadmpeg_core::json;
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::design::ids::FeatureId;
    use cadmpeg_ir::design::ops::sketch::{Planar, Sketch, SketchEntity};
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::{BodyId, FaceId, RegionId, ShellId, SurfaceId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::report::loss::LossNote;
    use cadmpeg_ir::topology::{Face, FaceLoops, Region, Sense, Shell};

    use super::{apply_plane_starts, start_carriers, CurrentFaces, StateCarriers};
    use crate::brep::attrib::NativeIdentity;
    use crate::loss::SldprtLossCode;

    /// The one face list every synthetic pick and identity stores.
    const LISTED: [u32; 5] = [74, 9, 100, 0, 3];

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
        face_in(name, surface, "a")
    }

    /// A face of `surface` in the body `body`.
    fn face_in(name: &str, surface: &SurfaceId, body: &str) -> Face {
        Face {
            non_boundary_wires: Vec::new(),
            id: FaceId::mint(format!("synthetic:body:face#{name}")).unwrap(),
            shell: ShellId::mint(format!("synthetic:body:shell#{body}")).unwrap(),
            surface: surface.clone(),
            sense: Sense::Forward,
            loops: FaceLoops::Unspecified { loops: vec![] },
            name: None,
            color: None,
            tolerance: None,
        }
    }

    /// The shell and region that hold each face, one body for each shell.
    fn placed(faces: &[Face]) -> (Vec<Shell>, Vec<Region>) {
        let mut shells = Vec::new();
        let mut regions = Vec::new();
        for face in faces {
            if shells.iter().any(|shell: &Shell| shell.id == face.shell) {
                continue;
            }
            let body = face
                .shell
                .as_str()
                .trim_start_matches("synthetic:body:shell#");
            let region = RegionId::mint(format!("synthetic:body:region#{body}")).unwrap();
            shells.push(Shell::new(face.shell.clone(), region.clone()));
            regions.push(Region::new(
                region,
                BodyId::mint(format!("synthetic:body:body#{body}")).unwrap(),
                vec![face.shell.clone()],
            ));
        }
        (shells, regions)
    }

    fn identity(face: &Face, values: &[u32]) -> NativeIdentity<FaceId> {
        NativeIdentity {
            target: face.id.clone(),
            values: values.to_vec(),
        }
    }

    fn lists(faces: &[Face]) -> Vec<NativeIdentity<FaceId>> {
        faces.iter().map(|face| identity(face, &LISTED)).collect()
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

    fn point_entity() -> SketchEntity<Planar> {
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
                "native": {"codec": "sldprt", "value": {"kind": "integers", "value": LISTED}}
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
        feature("hole", operation)
    }

    /// A feature beside the hole under test that names its own start face, so
    /// the pass leaves it as read. It supplies the timeline position only.
    fn early(name: &str) -> Feature {
        let mut feature = hole(&sketch_positions(), Some("synthetic:body:face#read_before"));
        feature.id = FeatureId::mint(format!("sldprt:model:feature#{name}")).unwrap();
        feature
    }

    fn feature(name: &str, operation: FeatureOperation) -> Feature {
        Feature {
            id: FeatureId::mint(format!("sldprt:model:feature#{name}")).unwrap(),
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

    /// The carriers the input state of `feature` records, whose faces and
    /// stored lists are `faces` and `identities`.
    fn carriers_of(
        feature: &Feature,
        identities: &[NativeIdentity<FaceId>],
        faces: &[Face],
    ) -> Vec<FaceId> {
        let FeatureOperation::Hole(hole) = &feature.definition.operation else {
            panic!("hole");
        };
        start_carriers(hole, identities, faces).expect("the input state carries the list")
    }

    fn codes(notes: &[LossNote]) -> Vec<&str> {
        notes.iter().map(|note| note.code.local_code()).collect()
    }

    /// The note of a start that the input state's list names on two faces the
    /// current body holds.
    fn charged(notes: &[LossNote]) -> bool {
        notes.len() == 1
            && notes[0].code == SldprtLossCode::DesignHoleStartLeastFace.kind()
            && notes[0].code.local_code() == "design.hole-start-least-face"
            && notes[0]
                .message
                .contains("on 2 faces of the placement sketch's plane")
            && notes[0].message.contains("least identity")
    }

    /// The note of a start that the input state's list names on one face the
    /// current body holds.
    fn single(notes: &[LossNote]) -> bool {
        notes.len() == 1
            && notes[0].code == SldprtLossCode::DesignHoleStartStateFace.kind()
            && notes[0].code.local_code() == "design.hole-start-state-face"
            && notes[0]
                .message
                .contains("holds the start list of the input state on one face")
    }

    fn assumed(notes: &[LossNote]) -> bool {
        notes.len() == 1
            && notes[0].code == SldprtLossCode::DesignHoleStartCurrentFace.kind()
            && notes[0].code.local_code() == "design.hole-start-current-face"
            && notes[0]
                .message
                .contains("the current body carries it on one face")
            && notes[0].message.contains("no feature after the hole made")
    }

    #[test]
    fn several_faces_of_the_sketch_plane_name_one_start() {
        let shared = surface("shared", plane(0.0, -1.0));
        let faces = [face("b", &shared.id), face("a", &shared.id)];
        let surfaces = vec![shared];
        let (shells, regions) = placed(&faces);
        let identities = lists(&faces);
        let sketch = sketch(0.0, 1.0);
        let mut features = vec![early("early"), hole(&sketch_positions(), None)];
        let recorded = carriers_of(&features[1], &identities, &faces);
        let id = features[1].id.clone();
        let makers = HashMap::from([(&faces[0].id, 0_usize), (&faces[1].id, 0)]);
        let current = CurrentFaces {
            identities: &identities,
            makers: &makers,
            faces: &faces,
            surfaces: &surfaces,
            shells: &shells,
            regions: &regions,
        };
        let notes = apply_plane_starts(
            &mut features,
            &[StateCarriers {
                feature: &id,
                faces: &recorded,
            }],
            &current,
            std::slice::from_ref(&sketch),
            &[],
        );
        assert_eq!(
            resolved_of(&features[1]).as_deref(),
            Some("synthetic:body:face#a")
        );
        assert!(charged(&notes));
    }

    #[test]
    fn a_position_point_names_the_same_sketch_plane() {
        let shared = surface("shared", plane(0.0, 1.0));
        let faces = [face("b", &shared.id), face("a", &shared.id)];
        let surfaces = vec![shared];
        let (shells, regions) = placed(&faces);
        let identities = lists(&faces);
        let sketch = sketch(0.0, 1.0);
        let entities = [point_entity()];
        let mut features = vec![early("early"), hole(&entity_positions(), None)];
        let recorded = carriers_of(&features[1], &identities, &faces);
        let id = features[1].id.clone();
        let makers = HashMap::from([(&faces[0].id, 0_usize), (&faces[1].id, 0)]);
        let current = CurrentFaces {
            identities: &identities,
            makers: &makers,
            faces: &faces,
            surfaces: &surfaces,
            shells: &shells,
            regions: &regions,
        };
        let notes = apply_plane_starts(
            &mut features,
            &[StateCarriers {
                feature: &id,
                faces: &recorded,
            }],
            &current,
            std::slice::from_ref(&sketch),
            &entities,
        );
        assert_eq!(
            resolved_of(&features[1]).as_deref(),
            Some("synthetic:body:face#a")
        );
        assert!(charged(&notes));
    }

    #[test]
    fn one_face_of_the_input_state_names_the_start() {
        let shared = surface("shared", plane(0.0, 1.0));
        let faces = [face("a", &shared.id), face("z", &shared.id)];
        let input = [face("z", &shared.id)];
        let surfaces = vec![shared];
        let (shells, regions) = placed(&faces);
        let identities = lists(&faces);
        let sketch = sketch(0.0, 1.0);
        let mut features = vec![early("early"), hole(&sketch_positions(), None)];
        let recorded = carriers_of(&features[1], &lists(&input), &input);
        assert_eq!(recorded, [faces[1].id.clone()]);
        let id = features[1].id.clone();
        let makers = HashMap::from([(&faces[0].id, 0_usize), (&faces[1].id, 0)]);
        let current = CurrentFaces {
            identities: &identities,
            makers: &makers,
            faces: &faces,
            surfaces: &surfaces,
            shells: &shells,
            regions: &regions,
        };
        let notes = apply_plane_starts(
            &mut features,
            &[StateCarriers {
                feature: &id,
                faces: &recorded,
            }],
            &current,
            std::slice::from_ref(&sketch),
            &[],
        );
        assert_eq!(
            resolved_of(&features[1]).as_deref(),
            Some("synthetic:body:face#z")
        );
        assert!(single(&notes));
    }

    #[test]
    fn faces_of_two_surfaces_name_no_start() {
        let first = surface("one", plane(0.0, 1.0));
        let second = surface("two", plane(0.0, 1.0));
        let faces = [face("a", &first.id), face("b", &second.id)];
        let surfaces = vec![first, second];
        let (shells, regions) = placed(&faces);
        let identities = lists(&faces);
        let sketch = sketch(0.0, 1.0);
        let mut features = vec![early("early"), hole(&sketch_positions(), None)];
        let recorded = carriers_of(&features[1], &identities, &faces);
        let id = features[1].id.clone();
        let makers = HashMap::from([(&faces[0].id, 0_usize), (&faces[1].id, 0)]);
        let current = CurrentFaces {
            identities: &identities,
            makers: &makers,
            faces: &faces,
            surfaces: &surfaces,
            shells: &shells,
            regions: &regions,
        };
        let notes = apply_plane_starts(
            &mut features,
            &[StateCarriers {
                feature: &id,
                faces: &recorded,
            }],
            &current,
            std::slice::from_ref(&sketch),
            &[],
        );
        assert_eq!(resolved_of(&features[1]), None);
        assert!(notes.is_empty());
    }

    #[test]
    fn a_plane_off_the_sketch_names_no_start() {
        let shared = surface("shared", plane(0.0, 1.0));
        let faces = [face("a", &shared.id), face("b", &shared.id)];
        let surfaces = vec![shared];
        let (shells, regions) = placed(&faces);
        let identities = lists(&faces);
        let sketch = sketch(10.0, 1.0);
        let mut features = vec![early("early"), hole(&sketch_positions(), None)];
        let recorded = carriers_of(&features[1], &identities, &faces);
        let id = features[1].id.clone();
        let makers = HashMap::from([(&faces[0].id, 0_usize), (&faces[1].id, 0)]);
        let current = CurrentFaces {
            identities: &identities,
            makers: &makers,
            faces: &faces,
            surfaces: &surfaces,
            shells: &shells,
            regions: &regions,
        };
        let notes = apply_plane_starts(
            &mut features,
            &[StateCarriers {
                feature: &id,
                faces: &recorded,
            }],
            &current,
            std::slice::from_ref(&sketch),
            &[],
        );
        assert_eq!(resolved_of(&features[1]), None);
        assert!(notes.is_empty());
    }

    #[test]
    fn one_face_of_the_current_body_names_the_start() {
        let shared = surface("shared", plane(0.0, 1.0));
        let faces = [face("a", &shared.id)];
        let surfaces = vec![shared];
        let (shells, regions) = placed(&faces);
        let identities = lists(&faces);
        let sketch = sketch(0.0, 1.0);
        let mut features = vec![early("early"), hole(&sketch_positions(), None)];
        let makers = HashMap::from([(&faces[0].id, 0_usize)]);
        let current = CurrentFaces {
            identities: &identities,
            makers: &makers,
            faces: &faces,
            surfaces: &surfaces,
            shells: &shells,
            regions: &regions,
        };
        let notes = apply_plane_starts(
            &mut features,
            &[],
            &current,
            std::slice::from_ref(&sketch),
            &[],
        );
        assert_eq!(
            resolved_of(&features[1]).as_deref(),
            Some("synthetic:body:face#a")
        );
        assert!(assumed(&notes));
    }

    #[test]
    fn several_faces_of_the_current_body_name_the_least() {
        let shared = surface("shared", plane(0.0, 1.0));
        let faces = [face("b", &shared.id), face("a", &shared.id)];
        let surfaces = vec![shared];
        let (shells, regions) = placed(&faces);
        let identities = lists(&faces);
        let sketch = sketch(0.0, 1.0);
        let mut features = vec![early("early"), hole(&sketch_positions(), None)];
        let makers = HashMap::from([(&faces[0].id, 0_usize), (&faces[1].id, 0)]);
        let current = CurrentFaces {
            identities: &identities,
            makers: &makers,
            faces: &faces,
            surfaces: &surfaces,
            shells: &shells,
            regions: &regions,
        };
        let notes = apply_plane_starts(
            &mut features,
            &[],
            &current,
            std::slice::from_ref(&sketch),
            &[],
        );
        assert_eq!(
            resolved_of(&features[1]).as_deref(),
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
        let surfaces = vec![shared];
        let (shells, regions) = placed(&faces);
        let identities = lists(&faces);
        let gone = face("n", &faces[1].surface);
        let recorded = vec![faces[1].id.clone(), gone.id];
        let sketch = sketch(0.0, 1.0);
        let mut features = vec![early("early"), hole(&sketch_positions(), None)];
        let id = features[1].id.clone();
        let makers = HashMap::from([(&faces[0].id, 0_usize), (&faces[1].id, 0)]);
        let current = CurrentFaces {
            identities: &identities,
            makers: &makers,
            faces: &faces,
            surfaces: &surfaces,
            shells: &shells,
            regions: &regions,
        };
        let notes = apply_plane_starts(
            &mut features,
            &[StateCarriers {
                feature: &id,
                faces: &recorded,
            }],
            &current,
            std::slice::from_ref(&sketch),
            &[],
        );
        assert_eq!(
            resolved_of(&features[1]).as_deref(),
            Some("synthetic:body:face#z")
        );
        assert!(single(&notes));
    }

    #[test]
    fn recorded_carriers_the_body_lost_name_the_current_face() {
        let shared = surface("shared", plane(0.0, 1.0));
        let faces = [face("a", &shared.id)];
        let gone = face("z", &faces[0].surface);
        let surfaces = vec![shared];
        let (shells, regions) = placed(&faces);
        let identities = lists(&faces);
        let sketch = sketch(0.0, 1.0);
        let mut features = vec![early("early"), hole(&sketch_positions(), None)];
        let state = std::slice::from_ref(&gone);
        let recorded = carriers_of(&features[1], &lists(state), state);
        let id = features[1].id.clone();
        let makers = HashMap::from([(&faces[0].id, 0_usize)]);
        let current = CurrentFaces {
            identities: &identities,
            makers: &makers,
            faces: &faces,
            surfaces: &surfaces,
            shells: &shells,
            regions: &regions,
        };
        let notes = apply_plane_starts(
            &mut features,
            &[StateCarriers {
                feature: &id,
                faces: &recorded,
            }],
            &current,
            std::slice::from_ref(&sketch),
            &[],
        );
        assert_eq!(
            resolved_of(&features[1]).as_deref(),
            Some("synthetic:body:face#a")
        );
        assert!(assumed(&notes));
    }

    #[test]
    fn a_held_input_carrier_outranks_a_lower_copy_of_a_later_feature() {
        let shared = surface("shared", plane(0.0, 1.0));
        let copy = face_in("a", &shared.id, "b");
        let held = face("z", &shared.id);
        let faces = [copy.clone(), held.clone()];
        let surfaces = vec![shared];
        let (shells, regions) = placed(&faces);
        let identities = lists(&faces);
        let sketch = sketch(0.0, 1.0);
        let mut features = vec![
            early("early"),
            hole(&sketch_positions(), None),
            early("late"),
        ];
        let state = std::slice::from_ref(&held);
        let recorded = carriers_of(&features[1], &lists(state), state);
        let id = features[1].id.clone();
        let makers = HashMap::from([(&faces[0].id, 2_usize), (&faces[1].id, 0)]);
        let current = CurrentFaces {
            identities: &identities,
            makers: &makers,
            faces: &faces,
            surfaces: &surfaces,
            shells: &shells,
            regions: &regions,
        };
        let notes = apply_plane_starts(
            &mut features,
            &[StateCarriers {
                feature: &id,
                faces: &recorded,
            }],
            &current,
            std::slice::from_ref(&sketch),
            &[],
        );
        assert_eq!(
            resolved_of(&features[1]).as_deref(),
            Some("synthetic:body:face#z")
        );
        assert!(single(&notes));
    }

    #[test]
    fn a_later_fragment_does_not_supply_the_start() {
        let shared = surface("shared", plane(0.0, 1.0));
        let faces = [face("a", &shared.id)];
        let surfaces = vec![shared];
        let (shells, regions) = placed(&faces);
        let identities = lists(&faces);
        let sketch = sketch(0.0, 1.0);
        let mut features = vec![
            early("early"),
            hole(&sketch_positions(), None),
            early("late"),
        ];
        let makers = HashMap::from([(&faces[0].id, 2_usize)]);
        let current = CurrentFaces {
            identities: &identities,
            makers: &makers,
            faces: &faces,
            surfaces: &surfaces,
            shells: &shells,
            regions: &regions,
        };
        let notes = apply_plane_starts(
            &mut features,
            &[],
            &current,
            std::slice::from_ref(&sketch),
            &[],
        );
        assert_eq!(resolved_of(&features[1]), None);
        assert!(notes.is_empty());
    }

    #[test]
    fn carriers_in_two_bodies_name_no_start() {
        let shared = surface("shared", plane(0.0, 1.0));
        let faces = [face_in("a", &shared.id, "a"), face_in("b", &shared.id, "b")];
        let surfaces = vec![shared];
        let (shells, regions) = placed(&faces);
        let identities = lists(&faces);
        let sketch = sketch(0.0, 1.0);
        let mut features = vec![early("early"), hole(&sketch_positions(), None)];
        let makers = HashMap::from([(&faces[0].id, 0_usize), (&faces[1].id, 0)]);
        let current = CurrentFaces {
            identities: &identities,
            makers: &makers,
            faces: &faces,
            surfaces: &surfaces,
            shells: &shells,
            regions: &regions,
        };
        let notes = apply_plane_starts(
            &mut features,
            &[],
            &current,
            std::slice::from_ref(&sketch),
            &[],
        );
        assert_eq!(resolved_of(&features[1]), None);
        assert!(notes.is_empty());
    }

    #[test]
    fn a_face_of_no_known_maker_names_no_start() {
        let shared = surface("shared", plane(0.0, 1.0));
        let faces = [face("a", &shared.id)];
        let surfaces = vec![shared];
        let (shells, regions) = placed(&faces);
        let identities = lists(&faces);
        let sketch = sketch(0.0, 1.0);
        let mut features = vec![early("early"), hole(&sketch_positions(), None)];
        let makers = HashMap::new();
        let current = CurrentFaces {
            identities: &identities,
            makers: &makers,
            faces: &faces,
            surfaces: &surfaces,
            shells: &shells,
            regions: &regions,
        };
        let notes = apply_plane_starts(
            &mut features,
            &[],
            &current,
            std::slice::from_ref(&sketch),
            &[],
        );
        assert_eq!(resolved_of(&features[1]), None);
        assert!(notes.is_empty());
    }

    #[test]
    fn a_hole_whose_positions_name_no_sketch_names_no_start() {
        let shared = surface("shared", plane(0.0, 1.0));
        let positions = json!({
            "kind": "points",
            "value": {"points": {
                "at": {"kind": "input"},
                "picks": {"kind": "named", "value": [{
                    "target": {"kind": "feature", "value": "sldprt:model:feature#datum"}
                }]}
            }}
        });
        let faces = [face("a", &shared.id)];
        let surfaces = vec![shared];
        let (shells, regions) = placed(&faces);
        let identities = lists(&faces);
        let mut features = vec![early("early"), hole(&positions, None)];
        let makers = HashMap::from([(&faces[0].id, 0_usize)]);
        let current = CurrentFaces {
            identities: &identities,
            makers: &makers,
            faces: &faces,
            surfaces: &surfaces,
            shells: &shells,
            regions: &regions,
        };
        let notes = apply_plane_starts(&mut features, &[], &current, &[], &[]);
        assert_eq!(resolved_of(&features[1]), None);
        assert!(notes.is_empty());
    }

    #[test]
    fn a_start_that_names_a_face_stays_as_read() {
        let shared = surface("shared", plane(0.0, 1.0));
        let kept = "synthetic:body:face#kept";
        let faces = [face("a", &shared.id), face("b", &shared.id)];
        let surfaces = vec![shared];
        let (shells, regions) = placed(&faces);
        let identities = lists(&faces);
        let read = face("kept", &faces[0].surface);
        let mut features = vec![early("early"), hole(&sketch_positions(), Some(kept))];
        let recorded = vec![faces[0].id.clone(), read.id];
        let id = features[1].id.clone();
        let makers = HashMap::from([(&faces[0].id, 0_usize), (&faces[1].id, 0)]);
        let current = CurrentFaces {
            identities: &identities,
            makers: &makers,
            faces: &faces,
            surfaces: &surfaces,
            shells: &shells,
            regions: &regions,
        };
        let notes = apply_plane_starts(
            &mut features,
            &[StateCarriers {
                feature: &id,
                faces: &recorded,
            }],
            &current,
            std::slice::from_ref(&sketch(0.0, 1.0)),
            &[],
        );
        assert_eq!(resolved_of(&features[1]).as_deref(), Some(kept));
        assert!(notes.is_empty());
    }
}
