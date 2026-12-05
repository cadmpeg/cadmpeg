// SPDX-License-Identifier: Apache-2.0
//! The name tables of a part's states (§5.7).
//!
//! A Parasolid partition stores a persistent id on each face (`FACE_ID_2001`)
//! and on each body (`ATOM_ID_2001`); the whole stored list is the entity's
//! native name. A face's list is a chain of hops, each `[class, producer,
//! time stamp, 0, class fields...]`, where the class is a
//! `mo*SurfIdRep_c` identity class, the producer the history feature that
//! made the face, and a wrapping class is followed by the hop it wraps
//! (`docs/formats/sldprt.md` §5). The partition reader keeps lists of four to
//! seven values, which are single hops, so a face of a pattern, mirror, copy
//! or shell, whose list wraps a hop, has no name entry; nor has a face of
//! merged faces whose lists disagree. A face whose producer is a feature of
//! the timeline is named by that feature, its role and index read from the
//! class: a side swept from a sketch entity, a start or end cap with its
//! region as index, a fillet or chamfer face with its ordinal as index, a
//! feature-scoped set that names no role; every other class is a role whose
//! meaning is not established, `Other("sldprt:<class>")`. The producer id and
//! time stamp are allocations and stay in the native name. The sketch-entity
//! id supplies the side index when no sketch generator resolves. Class 83
//! faces with equal local identifiers and different remaining fields assign
//! each later triple an index outside the set of stored local identifiers. The name states a side face's generator where
//! the profile's line records join the identifier to one line of the
//! extruded polygon (`docs/formats/sldprt.md` §5), and none otherwise. A face whose producer is no
//! feature of the document, one the state does not depend on, or one whose
//! source id several history records carry, and a body, whose list is one
//! identity that names no feature, keep their native name and have no
//! structured name.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::names::{
    CodecName, GenerationRole, Generator, NameEntry, NameKind, NativeName, NativeNameValue,
    TopoName,
};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::{BodyId, FaceId};

use crate::brep::attrib::NativeIdentity;
use crate::records::FeatureHistory;

/// The `mo*SurfIdRep_c` classes whose role the hop states, by class code.
mod class {
    /// `moFromSktEntSurfIdRep_c`: a face swept from a sketch entity, whose
    /// one field is the entity's id.
    pub(super) const FROM_SKETCH_ENTITY: u32 = 74;
    /// `moFromSktEnt3IntSurfIdRep_c`: the same, with two fields more.
    pub(super) const FROM_SKETCH_ENTITY_3INT: u32 = 83;
    /// `moEndFaceSurfIdRep_c`: a cap, by its end (0 start, 1 end) and region.
    pub(super) const END_FACE: u32 = 40;
    /// `moEndFace3IntSurfIdRep_c`: the same, with a zero field after them;
    /// what a nonzero third field states is not established.
    pub(super) const END_FACE_3INT: u32 = 81;
    /// `moFilletSurfIdRep_c`: a fillet or chamfer face, by its ordinal.
    pub(super) const FILLET: u32 = 72;
    /// `moSurfaceIdRep_c`: the four-word set of a feature's faces.
    pub(super) const SURFACE: u32 = 36;
}

/// The persistent ids the Parasolid partitions store on decoded faces and
/// bodies.
#[derive(Clone, Copy)]
pub(crate) struct Persistent<'a> {
    /// Each face's whole `FACE_ID_2001` list.
    pub(crate) faces: &'a [NativeIdentity<FaceId>],
    /// Each body's whole `ATOM_ID_2001` list.
    pub(crate) bodies: &'a [NativeIdentity<BodyId>],
}

/// Persistent id values by record id.
type IdValues<'a> = HashMap<&'a str, &'a [u32]>;

impl<'a> Persistent<'a> {
    /// The persistent ids of the faces and of the bodies, by record id.
    fn maps(self) -> (IdValues<'a>, IdValues<'a>) {
        (
            self.faces
                .iter()
                .map(|identity| (identity.target.as_str(), identity.values.as_slice()))
                .collect(),
            self.bodies
                .iter()
                .map(|identity| (identity.target.as_str(), identity.values.as_slice()))
                .collect(),
        )
    }
}

/// What the history record of one native source id is.
enum Producer {
    /// A member of the timeline.
    Feature(FeatureId),
    /// A tree node that is no member: a folder or another node with no
    /// design meaning.
    Node,
    /// Several history records carry the id.
    Ambiguous,
}

/// The persistent ids of a part's entities and the timeline features their
/// producers join.
pub(super) struct Names<'a> {
    faces: IdValues<'a>,
    bodies: IdValues<'a>,
    producers: HashMap<u32, Producer>,
    /// The sketch entity that generates a side face, by the producer's source
    /// id and the face's local identifier.
    generators: HashMap<(u32, u32), SketchEntityId>,
}

impl<'a> Names<'a> {
    /// `features` maps each timeline member's native record to its feature.
    pub(super) fn new(
        persistent: Persistent<'a>,
        histories: &[FeatureHistory],
        features: &HashMap<String, FeatureId>,
    ) -> Self {
        let mut producers = HashMap::new();
        for record in histories.iter().flat_map(|history| &history.features) {
            let Some(source) = record.source_value() else {
                continue;
            };
            let producer = features
                .get(&record.id)
                .map_or(Producer::Node, |feature| Producer::Feature(feature.clone()));
            producers
                .entry(source)
                .and_modify(|joined| *joined = Producer::Ambiguous)
                .or_insert(producer);
        }
        let (faces, bodies) = persistent.maps();
        Self {
            faces,
            bodies,
            producers,
            generators: HashMap::new(),
        }
    }

    /// State `generators` as the generators of the side faces they name.
    pub(super) fn with_generators(
        mut self,
        generators: HashMap<(u32, u32), SketchEntityId>,
    ) -> Self {
        self.generators = generators;
        self
    }

    /// The name entries of `bodies` and of the faces of `topology` that
    /// belong to them. A face whose producer is a feature `depends` does not
    /// admit, one the state does not depend on (§5.7, Order), or whose source
    /// id several history records carry, keeps its native name and has no
    /// structured name.
    pub(super) fn entries(
        &self,
        topology: &Topology,
        bodies: &[BodyId],
        depends: impl Fn(&FeatureId) -> bool,
    ) -> BTreeMap<EntityRef, NameEntry> {
        self.table(&self.faces, &self.bodies, topology, bodies, depends)
    }

    /// [`Names::entries`] of a state whose faces and bodies carry the
    /// persistent ids `persistent`: a replayed state, whose records keep the
    /// ids of the current geometry's records of the same node.
    pub(super) fn state_entries(
        &self,
        persistent: Persistent<'_>,
        topology: &Topology,
        bodies: &[BodyId],
        depends: impl Fn(&FeatureId) -> bool,
    ) -> BTreeMap<EntityRef, NameEntry> {
        let (faces, persistent_bodies) = persistent.maps();
        self.table(&faces, &persistent_bodies, topology, bodies, depends)
    }

    /// Each of `bodies`, of `topology`, whose last modifying feature, whose source id
    /// `modifiers` holds by body, no name of one of its faces in `entries`
    /// states, with that feature.
    pub(super) fn unnamed_modifiers<'s>(
        &'s self,
        modifiers: &HashMap<&str, u32>,
        topology: &'s Topology,
        bodies: impl Iterator<Item = &'s BodyId>,
        entries: impl Iterator<Item = (&'s EntityRef, &'s NameEntry)>,
    ) -> Vec<(&'s BodyId, &'s FeatureId)> {
        let regions = topology.regions.iter();
        let body_of_region = regions
            .map(|region| (&region.id, &region.body))
            .collect::<HashMap<_, _>>();
        let shells = topology.shells.iter();
        let body_of_shell = shells
            .filter_map(|shell| Some((&shell.id, *body_of_region.get(&shell.region)?)))
            .collect::<HashMap<_, _>>();
        let faces = topology.faces.iter();
        let body_of_face = faces
            .filter_map(|face| Some((&face.id, *body_of_shell.get(&face.shell)?)))
            .collect::<HashMap<_, _>>();
        let mut named = HashSet::new();
        for (entity, entry) in entries {
            let (
                EntityRef::Face(face),
                Some(TopoName::Generated { feature, .. } | TopoName::Blend { feature, .. }),
            ) = (entity, &entry.name)
            else {
                continue;
            };
            named.extend(body_of_face.get(face).map(|body| (*body, feature)));
        }
        bodies
            .filter_map(|body| {
                let source = modifiers.get(body.as_str())?;
                match self.producers.get(source)? {
                    Producer::Feature(feature) => Some((body, feature)),
                    Producer::Node | Producer::Ambiguous => None,
                }
            })
            .filter(|modifier| !named.contains(modifier))
            .collect()
    }

    fn table(
        &self,
        faces: &IdValues<'_>,
        persistent_bodies: &IdValues<'_>,
        topology: &Topology,
        bodies: &[BodyId],
        depends: impl Fn(&FeatureId) -> bool,
    ) -> BTreeMap<EntityRef, NameEntry> {
        let mut table = BTreeMap::new();
        for body in bodies {
            if let Some(values) = persistent_bodies.get(body.as_str()) {
                table.insert(
                    EntityRef::Body(body.clone()),
                    NameEntry {
                        name: None,
                        native: Some(native(values)),
                    },
                );
            }
        }
        for face in faces_of(topology, bodies) {
            let Some(values) = faces.get(face.as_str()) else {
                continue;
            };
            if !matches!(values, [_, _, _, 0, ..]) {
                continue;
            }
            table.insert(
                EntityRef::Face(face.clone()),
                NameEntry {
                    name: self.face_in(values, &depends, faces),
                    native: Some(native(values)),
                },
            );
        }
        table
    }

    /// The name of the face whose `FACE_ID_2001` list is `list`, where its
    /// producer is a feature that `depends` admits.
    pub(super) fn face(
        &self,
        list: &[u32],
        depends: impl Fn(&FeatureId) -> bool,
    ) -> Option<TopoName> {
        self.face_in(list, depends, &self.faces)
    }

    fn face_in(
        &self,
        list: &[u32],
        depends: impl Fn(&FeatureId) -> bool,
        faces: &IdValues<'_>,
    ) -> Option<TopoName> {
        let &[code, producer, _, 0, ref fields @ ..] = list else {
            return None;
        };
        let Some(Producer::Feature(feature)) = self.producers.get(&producer) else {
            return None;
        };
        depends(feature).then_some(())?;
        let generator = match (code, fields) {
            (class::FROM_SKETCH_ENTITY | class::FROM_SKETCH_ENTITY_3INT, [local, ..]) => self
                .generators
                .get(&(producer, *local))
                .cloned()
                .map(Generator::SketchEntity),
            _ => None,
        };
        let mut name = face_name(feature, code, fields, generator);
        if code == class::FROM_SKETCH_ENTITY_3INT && fields.len() == 3 {
            let mut variants = faces
                .values()
                .copied()
                .filter(|values| matches!(values, [83, owner, _, 0, _, _, _] if *owner == producer))
                .map(|values| &values[4..])
                .collect::<Vec<_>>();
            variants.sort_unstable();
            variants.dedup();
            let mut used = faces
                .values()
                .filter_map(|values| match **values {
                    [74 | 83, owner, _, 0, local, ..] if owner == producer => Some(local),
                    _ => None,
                })
                .collect::<HashSet<_>>();
            let mut next = 0u32;
            for (at, values) in variants.iter().enumerate() {
                if at == 0 || variants[at - 1][0] != values[0] {
                    continue;
                }
                while used.contains(&next) {
                    next = next.checked_add(1)?;
                }
                used.insert(next);
                if *values == fields {
                    if let TopoName::Generated { index, .. } = &mut name {
                        *index = Some(next);
                    }
                    break;
                }
            }
        }
        Some(name)
    }
}

/// The name of a face that `feature` produced, from the class and fields of
/// its one hop (§5.7).
fn face_name(
    feature: &FeatureId,
    code: u32,
    fields: &[u32],
    side_generator: Option<Generator>,
) -> TopoName {
    let generated = |role: Option<GenerationRole>, index: Option<u32>| TopoName::Generated {
        kind: NameKind::Face,
        feature: feature.clone(),
        role,
        generator: None,
        index,
    };
    match (code, fields) {
        (class::FROM_SKETCH_ENTITY, [_]) | (class::FROM_SKETCH_ENTITY_3INT, [_, _, _]) => {
            let index = side_generator.is_none().then_some(fields[0]);
            match generated(Some(GenerationRole::Side), index) {
                TopoName::Generated {
                    kind,
                    feature,
                    role,
                    index,
                    ..
                } => TopoName::Generated {
                    kind,
                    feature,
                    role,
                    generator: side_generator,
                    index,
                },
                other => other,
            }
        }
        (class::END_FACE, &[0, region]) | (class::END_FACE_3INT, &[0, region, 0]) => {
            generated(Some(GenerationRole::Start), Some(region))
        }
        (class::END_FACE, &[1, region]) | (class::END_FACE_3INT, &[1, region, 0]) => {
            generated(Some(GenerationRole::End), Some(region))
        }
        (class::FILLET, &[ordinal]) => TopoName::Blend {
            feature: feature.clone(),
            between: Vec::new(),
            index: Some(ordinal),
        },
        (class::SURFACE, []) => generated(None, None),
        _ => generated(
            CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), &code.to_string())
                .map(GenerationRole::Other),
            None,
        ),
    }
}

/// The native name of the entity whose persistent id is `values`.
pub(super) fn native(values: &[u32]) -> NativeName {
    NativeName {
        codec: cadmpeg_ir::codec_id!("sldprt"),
        value: NativeNameValue::Integers(values.iter().copied().map(i64::from).collect()),
    }
}

/// The faces of `topology` whose shell's region belongs to one of `bodies`.
fn faces_of<'t>(topology: &'t Topology, bodies: &[BodyId]) -> Vec<&'t FaceId> {
    let bodies = bodies.iter().collect::<HashSet<_>>();
    let regions = topology
        .regions
        .iter()
        .filter(|region| bodies.contains(&region.body))
        .map(|region| &region.id)
        .collect::<HashSet<_>>();
    let shells = topology
        .shells
        .iter()
        .filter(|shell| regions.contains(&shell.region))
        .map(|shell| &shell.id)
        .collect::<HashSet<_>>();
    topology
        .faces
        .iter()
        .filter(|face| shells.contains(&face.shell))
        .map(|face| &face.id)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolved_and_unresolved_sides_keep_their_name_fields() {
        let feature = FeatureId::mint("synthetic:test:feature#boss").unwrap();
        let entity = SketchEntityId::mint("synthetic:test:entity#line").unwrap();
        let generator = Generator::SketchEntity(entity);
        let resolved = face_name(&feature, 74, &[5], Some(generator.clone()));
        let unresolved = face_name(&feature, 74, &[6], None);
        assert!(
            matches!(resolved, TopoName::Generated { generator: Some(ref value), index: None, .. } if value == &generator)
        );
        assert!(matches!(
            unresolved,
            TopoName::Generated {
                generator: None,
                index: Some(6),
                ..
            }
        ));
    }

    #[test]
    fn three_integer_sides_with_equal_local_ids_have_distinct_indices() {
        let feature = FeatureId::mint("synthetic:test:feature#boss").unwrap();
        let a = [83, 45, 0, 0, 5, 0, 1];
        let b = [83, 45, 0, 0, 5, 1, 1];
        let c = [83, 45, 0, 0, 5, 1, 2];
        let names = Names {
            faces: HashMap::from([
                ("a", a.as_slice()),
                ("b", b.as_slice()),
                ("c", c.as_slice()),
            ]),
            bodies: HashMap::new(),
            producers: HashMap::from([(45, Producer::Feature(feature))]),
            generators: HashMap::new(),
        };
        let first = names.face(&a, |_| true).unwrap();
        let second = names.face(&b, |_| true).unwrap();
        let third = names.face(&c, |_| true).unwrap();
        assert_ne!(first, second);
        assert_ne!(first, third);
        assert_ne!(second, third);
        assert!(matches!(first, TopoName::Generated { index: Some(5), .. }));
        assert!(matches!(second, TopoName::Generated { index: Some(0), .. }));
        let state_faces = names.faces.clone();
        let mut names = names;
        names.faces.clear();
        assert_ne!(
            names.face_in(&a, |_| true, &state_faces),
            names.face_in(&b, |_| true, &state_faces)
        );
    }
    #[test]
    fn one_body_keeps_resolved_and_unresolved_side_names() {
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let feature = FeatureId::mint("synthetic:test:feature#boss").unwrap();
        let entity = SketchEntityId::mint("synthetic:test:entity#line").unwrap();
        let a = [74, 45, 0, 0, 5];
        let b = [74, 45, 0, 0, 6];
        let names = Names {
            faces: HashMap::from([
                (ir.geometry.faces[0].id.as_str(), a.as_slice()),
                (ir.geometry.faces[1].id.as_str(), b.as_slice()),
            ]),
            bodies: HashMap::new(),
            producers: HashMap::from([(45, Producer::Feature(feature))]),
            generators: HashMap::from([((45, 5), entity.clone())]),
        };
        let table = names.entries(&ir.geometry, &[ir.geometry.bodies[0].id.clone()], |_| true);
        assert_eq!(table.len(), 2);
        assert!(table.values().any(|entry| matches!(&entry.name,
            Some(TopoName::Generated { generator: Some(Generator::SketchEntity(value)), index: None, .. }) if value == &entity)));
        assert!(table.values().any(|entry| matches!(
            &entry.name,
            Some(TopoName::Generated {
                generator: None,
                index: Some(6),
                ..
            })
        )));
    }
}
