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
//! or shell, whose list wraps a hop, has no name entry. A pick that stores the
//! list of such a face names it by the copy and the name of the wrapped list. A face of merged faces
//! carries one list for each face it merged: its native name is all its lists
//! end to end, in stored order. Where each list names a face, its name merges
//! those names; otherwise it has no structured name. A face whose
//! producer is a feature of the timeline is named by that feature, its role
//! and index read from the class: a side swept from a sketch entity, a start
//! or end cap with its region as index, a fillet or chamfer face with its
//! ordinal as index, a feature-scoped set that names no role; every other
//! class is a role whose meaning is not established, `Other("sldprt:<class>")`. The producer id and
//! time stamp are allocations and stay in the native name. The sketch-entity
//! id supplies the side index when no sketch generator resolves, as stored.
//! Class 83 faces with equal local identifiers and different remaining fields
//! share one name; the decoder computes no index to tell them apart. The name
//! states a side face's generator where
//! the profile's line records join the identifier to one line of the
//! extruded polygon (`docs/formats/sldprt.md` §5), and none otherwise. A face whose producer is no
//! feature of the document, one the state does not depend on, or one whose
//! source id several history records carry, and a body, whose list is one
//! identity that names no feature, keep their native name and have no
//! structured name.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::unique_index;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::names::{
    CodecName, GenerationRole, Generator, InstanceIndex, NameEntry, NameKind, NativeName,
    NativeNameValue, TopoName,
};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::{BodyId, FaceId};
use cadmpeg_ir::topology::Face;

use crate::brep::attrib::NativeIdentity;
use crate::records::FeatureHistory;
use crate::resolved_features::hops::{
    circular_instance, code, split_wrapped, wrapper_words, Wrapped,
};

/// The `mo*SurfIdRep_c` classes whose role the hop states, by class code.
pub(in crate::design_v11) mod class {
    /// `moFromSktEntSurfIdRep_c`: a face swept from a sketch entity, whose
    /// one field is the entity's id.
    pub(in crate::design_v11) const FROM_SKETCH_ENTITY: u32 = 74;
    /// `moFromSktEnt3IntSurfIdRep_c`: the same, with two fields more.
    pub(in crate::design_v11) const FROM_SKETCH_ENTITY_3INT: u32 = 83;
    /// `moEndFaceSurfIdRep_c`: a cap, by its end (0 start, 1 end) and region.
    pub(in crate::design_v11) const END_FACE: u32 = 40;
    /// `moEndFace3IntSurfIdRep_c`: the same, with a zero field after them;
    /// what a nonzero third field states is not established.
    pub(in crate::design_v11) const END_FACE_3INT: u32 = 81;
    /// `moFilletSurfIdRep_c`: a fillet or chamfer face, by its ordinal.
    pub(in crate::design_v11) const FILLET: u32 = 72;
    /// `moThinOffsetSurfIdRep_c`: the face of a thin wall offset from that of a
    /// sketch entity, whose one field is the entity's id.
    pub(in crate::design_v11) const THIN_OFFSET: u32 = 78;
    /// `moSurfaceIdRep_c`: the four-word set of a feature's faces.
    pub(super) const SURFACE: u32 = 36;
    /// `moWzdHoleSurfIdRep_c`: a face that a Hole Wizard operation makes.
    pub(super) const WIZARD_HOLE: u32 = 49;
}

/// The persistent ids the Parasolid partitions store on decoded faces and
/// bodies.
#[derive(Clone, Copy)]
pub(crate) struct Persistent<'a> {
    /// Each face's whole `FACE_ID_2001` lists, one entry for each list.
    pub(crate) faces: &'a [NativeIdentity<FaceId>],
    /// Each face's `FACE_ID_2001` lists that wrap the list of another face,
    /// one entry for each list.
    pub(crate) wrapped: &'a [NativeIdentity<FaceId>],
    /// Each body's whole `ATOM_ID_2001` list.
    pub(crate) bodies: &'a [NativeIdentity<BodyId>],
}

/// Persistent id values by record id.
type IdValues<'a> = HashMap<&'a str, &'a [u32]>;

/// The persistent id lists of each face, in stored order, by record id.
type FaceLists<'a> = HashMap<&'a str, Vec<&'a [u32]>>;

impl<'a> Persistent<'a> {
    /// The persistent ids of the faces and of the bodies, by record id.
    fn maps(self) -> (FaceLists<'a>, IdValues<'a>) {
        let mut faces = FaceLists::new();
        for identity in self.faces {
            faces
                .entry(identity.target.as_str())
                .or_default()
                .push(identity.values.as_slice());
        }
        (
            faces,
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

/// The number of copies that a Move/Copy Body adds.
pub(super) fn body_copies(record: &crate::records::Feature) -> Option<u32> {
    record.properties.get("Copies")?.trim().parse().ok()
}

/// How a feature copies or offsets the faces whose hops its own hops wrap
/// (`docs/formats/sldprt.md` §5).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Copies {
    MirrorPattern,
    MirrorBody,
    /// A linear pattern, and whether it has a second direction.
    Linear {
        second: bool,
    },
    Circular,
    /// The copies of a Move/Copy Body, counted from 1.
    Steps,
    /// The offset faces of a shell.
    Offsets,
    /// The faces of the bodies that a split parts from the body it divides.
    Pieces,
}

impl Copies {
    fn of(record: &crate::records::Feature) -> Option<Self> {
        Some(match record.input_class.as_deref()? {
            "moMirrorPattern_c" => Self::MirrorPattern,
            "moMirrorSolid_c" => Self::MirrorBody,
            "moLPattern_c" => Self::Linear {
                second: ["D2", "D4"]
                    .iter()
                    .any(|name| record.parameters.contains_key(*name)),
            },
            "moCirPattern_c" => Self::Circular,
            "moMoveCopyBody_c" if body_copies(record).is_some_and(|count| count > 0) => Self::Steps,
            "moShell_c" => Self::Offsets,
            "moSplit_c" => Self::Pieces,
            _ => return None,
        })
    }

    /// The instance that a hop of the class `code` with the own words `words`
    /// names. `None` for a hop that this feature does not write.
    fn instance(self, code: u32, words: &[u32]) -> Option<InstanceIndex> {
        let index = |value: u32| i32::try_from(value).ok();
        let coordinates = match (self, code, words) {
            (Self::MirrorPattern, code::MIRROR_PATTERN, [])
            | (Self::MirrorBody, code::INDIRECT, []) => vec![1],
            (Self::Linear { second: true }, code::LINEAR_PATTERN, &[first, second]) => {
                vec![index(first)?, index(second)?]
            }
            (Self::Linear { second: false }, code::LINEAR_PATTERN, &[first, 0])
            | (Self::Steps, code::COPY, &[first]) => vec![index(first)?],
            (Self::Circular, ..) => vec![circular_instance(code, words)?],
            _ => return None,
        };
        Some(InstanceIndex(coordinates))
    }
}

/// The persistent ids of a part's entities and the timeline features their
/// producers join.
pub(super) struct Names<'a> {
    /// The stored lists of the faces, one entry for each list of a face.
    identities: &'a [NativeIdentity<FaceId>],
    /// The stored lists of the faces that wrap the list of another face.
    wrapped: &'a [NativeIdentity<FaceId>],
    faces: FaceLists<'a>,
    bodies: IdValues<'a>,
    producers: HashMap<u32, Producer>,
    /// The kind of copy that each feature makes, by its source id, where it
    /// makes copies or offsets of faces.
    copies: HashMap<u32, Copies>,
    /// The source ids of the features that hold bodies of another document.
    linked: HashSet<u32>,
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
        let records = histories.iter().flat_map(|history| &history.features);
        let copies = unique_index(
            records.filter_map(|record| Some((record.source_value()?, Copies::of(record)))),
        )
        .into_iter()
        .filter_map(|(source, copies)| Some((source, copies??)))
        .collect();
        let linked = histories.iter().flat_map(|history| &history.features);
        let linked = linked
            .filter(|record| {
                let class = record.input_class.as_deref();
                class.is_some_and(|class| LINKED_CLASSES.contains(&class))
            })
            .filter_map(crate::records::Feature::source_value)
            .collect();
        let (faces, bodies) = persistent.maps();
        Self {
            identities: persistent.faces,
            wrapped: persistent.wrapped,
            faces,
            bodies,
            producers,
            copies,
            linked,
            generators: HashMap::new(),
        }
    }

    /// The stored lists of the faces of the part, one entry for each list of a
    /// face.
    pub(super) fn identities(&self) -> &'a [NativeIdentity<FaceId>] {
        self.identities
    }

    /// The timeline feature that made each of `faces`, when one did: the
    /// producer of the first stored list of the face.
    pub(super) fn makers<'f>(&'f self, faces: &'f [Face]) -> HashMap<&'f FaceId, &'f FeatureId> {
        faces
            .iter()
            .filter_map(|face| {
                let lists = self.faces.get(face.id.as_str())?;
                let producer: u32 = *lists.first()?.get(1)?;
                Some((&face.id, self.producer_feature(producer)?))
            })
            .collect()
    }

    /// The timeline feature that made each of `faces` alone, when one did: the
    /// producer that every stored list of the face names.
    pub(super) fn lone_makers<'f>(
        &'f self,
        faces: &'f [Face],
    ) -> HashMap<&'f FaceId, &'f FeatureId> {
        let mut makers = self.makers(faces);
        makers.retain(|face, maker| {
            let lists = self.faces.get(face.as_str());
            lists.is_some_and(|lists| {
                lists.iter().all(|list| {
                    let producer = list
                        .get(1)
                        .and_then(|&source| self.producer_feature(source));
                    producer == Some(*maker)
                })
            })
        });
        makers
    }

    /// The stored lists of the faces of the part that wrap the list of
    /// another face, one entry for each list of a face.
    pub(super) fn wrapped(&self) -> &'a [NativeIdentity<FaceId>] {
        self.wrapped
    }

    /// The timeline feature that carries `source`, when exactly one history
    /// record does.
    pub(super) fn producer_feature(&self, source: u32) -> Option<&FeatureId> {
        match self.producers.get(&source)? {
            Producer::Feature(feature) => Some(feature),
            Producer::Node | Producer::Ambiguous => None,
        }
    }

    /// The faces that the Hole Wizard operation `feature` made.
    pub(super) fn wizard_hole_faces(&self, feature: &FeatureId) -> HashSet<&'a FaceId> {
        self.identities
            .iter()
            .filter(|identity| match identity.values.as_slice() {
                &[class::WIZARD_HOLE, producer, ..] => matches!(
                    self.producers.get(&producer),
                    Some(Producer::Feature(made)) if made == feature
                ),
                _ => false,
            })
            .map(|identity| &identity.target)
            .collect()
    }

    /// The sketch entity that generates each side face, by the producer's
    /// source identifier and the entity's local identifier.
    pub(super) fn generators(&self) -> &HashMap<(u32, u32), SketchEntityId> {
        &self.generators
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
        faces: &FaceLists<'_>,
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
            let entry = match faces.get(face.as_str()).map(Vec::as_slice) {
                Some([values @ [_, _, _, 0, ..]]) => NameEntry {
                    name: self.face(values, &depends),
                    native: Some(native(values)),
                },
                Some(lists @ [_, _, ..]) => NameEntry {
                    name: self.merged(lists, &depends),
                    native: Some(native(&lists.concat())),
                },
                _ => continue,
            };
            table.insert(EntityRef::Face(face.clone()), entry);
        }
        table
    }

    /// The name of the face of merged faces whose `FACE_ID_2001` lists are
    /// `lists`, where each list names a face. Lists that name one face give
    /// that name.
    fn merged(&self, lists: &[&[u32]], depends: impl Fn(&FeatureId) -> bool) -> Option<TopoName> {
        let mut from = lists
            .iter()
            .map(|list| self.face(list, &depends))
            .collect::<Option<BTreeSet<_>>>()?;
        Some(match from.len() {
            1 => from.pop_first()?,
            _ => TopoName::Merged {
                feature: None,
                from,
            },
        })
    }

    /// The name of the face whose `FACE_ID_2001` list is `list`, where its
    /// producer is a feature that `depends` admits.
    pub(super) fn face(
        &self,
        list: &[u32],
        depends: impl Fn(&FeatureId) -> bool,
    ) -> Option<TopoName> {
        self.hop(list, &depends)
    }

    /// The name of the face of `list`, whose first hop names the feature that
    /// made it, and which wraps the list of the face that this feature copied
    /// or offset.
    fn hop(&self, list: &[u32], depends: &dyn Fn(&FeatureId) -> bool) -> Option<TopoName> {
        let &[code, producer, _, 0, ref fields @ ..] = list else {
            return None;
        };
        let Some(Producer::Feature(feature)) = self.producers.get(&producer) else {
            return None;
        };
        depends(feature).then_some(())?;
        if let Some(words) = wrapper_words(code) {
            if self.linked.contains(&producer) {
                return linked_face(feature, code, words, fields);
            }
            let Wrapped { words, inner, .. } = split_wrapped(list)?;
            let of = Box::new(self.hop(inner, depends)?);
            // `MIRROR_PATTERN_2` is a copy of a mirror about two planes. The `Mirror`
            // layout has one plane and one instance, so no instance names that copy.
            if let (
                code::DERIVED | code::DERIVED_2 | code::SPLIT_LINE | code::MIRROR_PATTERN_2,
                &[index],
            ) = (code, words)
            {
                return Some(TopoName::Generated {
                    kind: NameKind::Face,
                    feature: feature.clone(),
                    role: CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), &code.to_string())
                        .map(GenerationRole::Other),
                    generator: Some(Generator::Entity(of)),
                    index: Some(index),
                });
            }
            let copies = *self.copies.get(&producer)?;
            if copies == Copies::Offsets {
                return (code == code::SHELL).then(|| TopoName::Generated {
                    kind: NameKind::Face,
                    feature: feature.clone(),
                    role: None,
                    generator: Some(Generator::Entity(of)),
                    index: None,
                });
            }
            if copies == Copies::Pieces {
                let (code::COPY, &[piece]) = (code, words) else {
                    return None;
                };
                return Some(TopoName::Split {
                    feature: Some(feature.clone()),
                    from: of,
                    piece: Some(piece),
                    side: None,
                });
            }
            return Some(TopoName::Instance {
                feature: feature.clone(),
                instance: copies.instance(code, words)?,
                of,
            });
        }
        let generator = match (code, fields) {
            (class::FROM_SKETCH_ENTITY | class::FROM_SKETCH_ENTITY_3INT, [local, ..]) => self
                .generators
                .get(&(producer, *local))
                .cloned()
                .map(Generator::SketchEntity),
            _ => None,
        };
        Some(face_name(feature, code, fields, generator))
    }
}

/// The classes of the features that hold bodies of another document.
const LINKED_CLASSES: &[&str] = &["moMirrorStock_c", "moSavedExtBody_c", "moStock_c"];

/// The name of a face of a body that `feature` holds from another document,
/// from the class and fields of its first hop. The wrapped list names features
/// of that document, so it is the role of the face and names no feature here.
/// A list can leave out the own words of the first hop, whose count is `words`.
fn linked_face(feature: &FeatureId, code: u32, words: usize, fields: &[u32]) -> Option<TopoName> {
    let inner = if matches!(fields, [_, _, _, 0, ..]) {
        fields
    } else {
        fields.get(words..)?
    };
    let [_, _, _, 0, ..] = inner else {
        return None;
    };
    let list = inner.iter().map(u32::to_string).collect::<Vec<_>>();
    let role = format!("{code}:{}", list.join(","));
    Some(TopoName::Generated {
        kind: NameKind::Face,
        feature: feature.clone(),
        role: CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), &role).map(GenerationRole::Other),
        generator: None,
        index: None,
    })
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

/// Whether `name` is the set of faces that a feature makes, and `list` does not
/// name that set (§5.7): it is the list of one face, which stands for the body
/// whose faces the set holds.
pub(super) fn is_face_set_of_body(name: &TopoName, list: &[i64]) -> bool {
    let set = matches!(
        name,
        TopoName::Generated {
            kind: NameKind::Face,
            role: None,
            generator: None,
            index: None,
            ..
        }
    );
    set && list.first() != Some(&i64::from(class::SURFACE))
}

/// The native name of the entity whose persistent id is `values`.
pub(super) fn native(values: &[u32]) -> NativeName {
    NativeName {
        codec: cadmpeg_ir::codec_id!("sldprt"),
        value: NativeNameValue::Integers(values.iter().copied().map(i64::from).collect()),
    }
}

/// The faces of `topology` whose shell's region belongs to one of `bodies`.
pub(crate) fn faces_of<'t>(topology: &'t Topology, bodies: &[BodyId]) -> Vec<&'t FaceId> {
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

    fn names<'a>(feature: &FeatureId, faces: Vec<(&'a str, &'a [u32])>) -> Names<'a> {
        Names {
            identities: &[],
            wrapped: &[],
            faces: faces
                .into_iter()
                .map(|(face, values)| (face, vec![values]))
                .collect(),
            bodies: HashMap::new(),
            producers: HashMap::from([(45, Producer::Feature(feature.clone()))]),
            copies: HashMap::new(),
            linked: HashSet::new(),
            generators: HashMap::new(),
        }
    }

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

    /// A copy is named by the feature that made it, its instance and the name
    /// of the face it copies, and the offset face of a shell by the name of
    /// the face it offsets.
    #[test]
    fn a_wrapped_list_names_a_copy_by_the_face_it_copies() {
        let feature = FeatureId::mint("synthetic:test:feature#boss").unwrap();
        let copier = FeatureId::mint("synthetic:test:feature#copier").unwrap();
        let of = [74, 45, 3, 0, 5];
        let wrapped = |code: u32, words: &[u32]| [&[code, 46, 7, 0], words, &of].concat();
        let two = Copies::Linear { second: true };
        let one = Copies::Linear { second: false };
        for (copies, code, words, instance) in [
            (Copies::MirrorPattern, 59, &[][..], Some(vec![1])),
            (Copies::MirrorBody, 56, &[], Some(vec![1])),
            // A hop of one mirror class that a feature of the other writes.
            (Copies::MirrorPattern, 56, &[], None),
            (Copies::MirrorBody, 59, &[], None),
            (two, 57, &[2, 0], Some(vec![2, 0])),
            (one, 57, &[2, 0], Some(vec![2])),
            (one, 57, &[2, 1], None),
            (Copies::Circular, 52, &[3], Some(vec![3])),
            (Copies::Circular, 124, &[3, 0], Some(vec![3])),
            (Copies::Circular, 124, &[0, 2], Some(vec![-2])),
            (Copies::Circular, 124, &[1, 2], None),
            (Copies::Steps, 53, &[1], Some(vec![1])),
            (Copies::Steps, 56, &[], None),
            (Copies::Pieces, 59, &[], None),
        ] {
            let mut names = names(&feature, Vec::new());
            let producer = Producer::Feature(copier.clone());
            names.producers.insert(46, producer);
            names.copies.insert(46, copies);
            let list = wrapped(code, words);
            assert_eq!(
                names.face(&list, |_| true),
                instance.map(|instance| TopoName::Instance {
                    feature: copier.clone(),
                    instance: InstanceIndex(instance),
                    of: Box::new(names.face(&of, |_| true).unwrap()),
                }),
                "{code} {words:?}"
            );
            assert_eq!(names.face(&list, |made| *made == copier), None);
        }
        let mut names = names(&feature, Vec::new());
        names.producers.insert(46, Producer::Feature(copier));
        assert_eq!(names.face(&wrapped(65, &[]), |_| true), None);
        names.copies.insert(46, Copies::Offsets);
        assert!(matches!(
            names.face(&wrapped(65, &[]), |_| true),
            Some(TopoName::Generated { role: None, index: None, generator: Some(Generator::Entity(from)), .. })
                if Some(&*from) == names.face(&of, |_| true).as_ref()
        ));
        names.copies.insert(46, Copies::Pieces);
        assert!(matches!(
            names.face(&wrapped(53, &[2]), |_| true),
            Some(TopoName::Split { feature: Some(_), piece: Some(2), side: None, from })
                if Some(&*from) == names.face(&of, |_| true).as_ref()
        ));
    }

    /// A mirror pattern about two planes tells its copies apart by the word of
    /// the hop, and each copy is named by the feature, that word and the name
    /// of the face it copies.
    #[test]
    fn the_copies_of_a_mirror_about_two_planes_have_names() {
        let feature = FeatureId::mint("synthetic:test:feature#boss").unwrap();
        let mirror = FeatureId::mint("synthetic:test:feature#mirror").unwrap();
        let mut names = names(&feature, Vec::new());
        names
            .producers
            .insert(46, Producer::Feature(mirror.clone()));
        names.copies.insert(46, Copies::MirrorPattern);
        let of = [74, 45, 3, 0, 5];
        let copy = |word: u32| [&[132, 46, 7, 0, word][..], &of].concat();
        let expected = |word: u32| TopoName::Generated {
            kind: NameKind::Face,
            feature: mirror.clone(),
            role: CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), "132")
                .map(GenerationRole::Other),
            generator: Some(Generator::Entity(Box::new(
                names.face(&of, |_| true).unwrap(),
            ))),
            index: Some(word),
        };
        for word in [1, 2] {
            assert_eq!(names.face(&copy(word), |_| true), Some(expected(word)));
        }
        let end = [40, 45, 3, 0, 1, 0];
        assert_eq!(
            names.merged(&[&copy(2), &end], |_| true),
            Some(TopoName::Merged {
                feature: None,
                from: BTreeSet::from([expected(2), names.face(&end, |_| true).unwrap()]),
            })
        );
    }

    /// A face that a feature derives from another one is named by that feature,
    /// the code of its hop and the name of the other face.
    #[test]
    fn a_derived_face_is_named_by_the_face_that_it_derives() {
        let feature = FeatureId::mint("synthetic:test:feature#boss").unwrap();
        let deriver = FeatureId::mint("synthetic:test:feature#deriver").unwrap();
        let of = [74, 45, 3, 0, 5];
        let mut names = names(&feature, Vec::new());
        names
            .producers
            .insert(46, Producer::Feature(deriver.clone()));
        for code in [55, 62, 109] {
            let list = [&[code, 46, 7, 0, 3][..], &of].concat();
            let Some(TopoName::Generated {
                feature,
                role: Some(GenerationRole::Other(role)),
                generator: Some(Generator::Entity(from)),
                index: Some(3),
                ..
            }) = names.face(&list, |_| true)
            else {
                panic!("a derived face of the code {code}")
            };
            assert_eq!(feature, deriver);
            assert_eq!(role.as_str(), format!("sldprt:{code}"));
            assert_eq!(Some(*from), names.face(&of, |_| true));
        }
    }

    #[test]
    fn three_integer_sides_with_equal_local_ids_share_one_stored_name() {
        let feature = FeatureId::mint("synthetic:test:feature#boss").unwrap();
        let a = [83, 45, 0, 0, 5, 0, 1];
        let b = [83, 45, 0, 0, 5, 1, 1];
        let c = [83, 45, 0, 0, 5, 1, 2];
        let d = [74, 45, 0, 0, 0];
        let current = names(
            &feature,
            vec![
                ("a", a.as_slice()),
                ("b", b.as_slice()),
                ("c", c.as_slice()),
            ],
        );
        let first = current.face(&a, |_| true).unwrap();
        assert_eq!(first, current.face(&b, |_| true).unwrap());
        assert_eq!(first, current.face(&c, |_| true).unwrap());
        assert!(matches!(first, TopoName::Generated { index: Some(5), .. }));
        // A replayed state that stores other faces names a face the same way:
        // the name reads only the face's own stored list.
        let replayed = names(&feature, vec![("b", b.as_slice()), ("d", d.as_slice())]);
        assert_eq!(replayed.face(&b, |_| true).unwrap(), first);
        assert_eq!(replayed.face(&c, |_| true).unwrap(), first);
    }

    #[test]
    fn a_face_of_merged_faces_merges_the_names_of_its_lists() {
        const A: [u32; 5] = [74, 45, 0, 0, 5];
        const B: [u32; 5] = [74, 45, 0, 0, 6];
        const FOREIGN: [u32; 5] = [74, 99, 0, 0, 6];
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let feature = FeatureId::mint("synthetic:test:feature#boss").unwrap();
        let face = |lists: Vec<&'static [u32]>| {
            let names = Names {
                identities: &[],
                wrapped: &[],
                faces: HashMap::from([(ir.geometry.faces[0].id.as_str(), lists)]),
                bodies: HashMap::new(),
                producers: HashMap::from([(45, Producer::Feature(feature.clone()))]),
                copies: HashMap::new(),
                linked: HashSet::new(),
                generators: HashMap::new(),
            };
            let table = names.entries(&ir.geometry, &[ir.geometry.bodies[0].id.clone()], |_| true);
            table[&EntityRef::Face(ir.geometry.faces[0].id.clone())].clone()
        };
        let merged = face(vec![&A, &B]);
        let Some(TopoName::Merged {
            feature: None,
            from,
        }) = &merged.name
        else {
            panic!("expected a merged name: {:?}", merged.name)
        };
        let names = Names {
            identities: &[],
            wrapped: &[],
            faces: HashMap::new(),
            bodies: HashMap::new(),
            producers: HashMap::from([(45, Producer::Feature(feature.clone()))]),
            copies: HashMap::new(),
            linked: HashSet::new(),
            generators: HashMap::new(),
        };
        let expected = [A, B].map(|list| names.face(&list, |_| true).unwrap());
        assert_eq!(from, &BTreeSet::from(expected));
        assert_eq!(merged.native, Some(native(&[A, B].concat())));
        assert_eq!(face(vec![&A, &FOREIGN]).name, None);
        assert_eq!(face(vec![&A, &A]).name, names.face(&A, |_| true));
    }

    #[test]
    fn one_body_keeps_resolved_and_unresolved_side_names() {
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let feature = FeatureId::mint("synthetic:test:feature#boss").unwrap();
        let entity = SketchEntityId::mint("synthetic:test:entity#line").unwrap();
        let a = [74, 45, 0, 0, 5];
        let b = [74, 45, 0, 0, 6];
        let names = Names {
            identities: &[],
            wrapped: &[],
            faces: HashMap::from([
                (ir.geometry.faces[0].id.as_str(), vec![a.as_slice()]),
                (ir.geometry.faces[1].id.as_str(), vec![b.as_slice()]),
            ]),
            bodies: HashMap::new(),
            producers: HashMap::from([(45, Producer::Feature(feature))]),
            copies: HashMap::new(),
            linked: HashSet::new(),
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

    #[test]
    fn a_face_of_a_linked_body_takes_its_source_list_as_its_role() {
        let feature = FeatureId::mint("synthetic:test:feature#stock").unwrap();
        let source = [83, 2886, 1_778_639_348, 0, 4, 0, 1];
        let bare = linked_face(&feature, 55, 1, &source).unwrap();
        let with_word = linked_face(&feature, 55, 1, &[&[0][..], &source].concat());
        assert_eq!(with_word, Some(bare.clone()));
        let text = format!("{bare:?}");
        assert!(
            text.contains("sldprt:55:83,2886,1778639348,0,4,0,1"),
            "{text}"
        );
        assert_eq!(linked_face(&feature, 55, 1, &[0, 7]), None);
    }

    #[test]
    fn a_linked_body_joins_no_feature_that_its_source_list_names() {
        let feature = FeatureId::mint("synthetic:test:feature#stock").unwrap();
        let list = [55, 45, 1, 0, 83, 45, 2, 0, 4, 0, 1];
        let mut names = names(&feature, Vec::new());
        names.linked = HashSet::from([45]);
        let name = names.face(&list, |_| true).unwrap();
        // A list of one hop names a face that the feature itself made.
        let own = names.face(&[74, 45, 1, 0, 5], |_| true);
        assert_eq!(own, Some(face_name(&feature, 74, &[5], None)));
        assert!(matches!(
            name,
            TopoName::Generated {
                generator: None,
                role: Some(GenerationRole::Other(_)),
                ..
            }
        ));
    }
}
