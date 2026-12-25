// SPDX-License-Identifier: Apache-2.0
//! The edges and faces a record stores, as picks.

use std::collections::BTreeSet;

use cadmpeg_core::decode::View;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, ConstructionKind, InputReference, InputRole, Relation, Subject,
};
use cadmpeg_ir::design::ids::{FeatureId, SketchId};
use cadmpeg_ir::design::names::{
    CodecName, GenerationRole, Generator, NameKind, NativeName, NativeNameValue, TopoName,
};
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
use cadmpeg_ir::design::refs::ConfigurationRef;
use cadmpeg_ir::design::selection::{
    Anchor, DefinitionRef, MemberOrder, Members, NativeOwner, OccurrencePath, OrderedSelection,
    PathStep, PickContext, PickTarget, Picked, Picks, Selection, StepRef,
};

use cadmpeg_ir::math::{Point2, Point3, Vector3};

use super::super::names::native;
use super::super::read::selections::Stored;
use super::Reader;
use crate::axis_tail::AxisTail;
use crate::carchive::reader::{
    ComponentPath, ForeignEntity, ForeignVertex, WalkedEntity, WalkedFaceHop, WalkedLine,
};
use crate::classification::{classify, FeatureClass};
use crate::records;

impl<'a> Reader<'a> {
    /// The picks of `edges`: each by the names of the two faces beside it and
    /// the two at its ends, else by its path in the result that holds it.
    /// `text` is the record's own text of them.
    pub(super) fn edges<'e, O: MemberOrder>(
        &mut self,
        edges: impl IntoIterator<Item = &'e Stored<'e>>,
        text: &str,
    ) -> Option<Selection<O>> {
        let picks = edges
            .into_iter()
            .map(|edge| self.bounded(edge).or_else(|| self.native(edge)));
        let picks = named(picks)?;
        Some(Selection {
            native: vec![text.to_owned()].try_into().ok(),
            ..self.selection(picks)
        })
    }

    /// The picks of the [`distinct_edges`] of `edges`, each by the lists of its
    /// two bounding faces and of any faces at its ends; `None` where an edge
    /// lacks a list.
    pub(super) fn bounded_edges<O: MemberOrder>(
        &self,
        edges: &[Stored<'_>],
        text: &str,
    ) -> Option<Selection<O>> {
        let picks = distinct_edges(edges).into_iter().map(|edge| {
            if edge.hops.len() < 2 || edge.hops.iter().any(Vec::is_empty) {
                return None;
            }
            let target = bounded_edge(edge.hops, |list| self.name(list))
                .map_or(PickTarget::Native { within: None }, PickTarget::Entity);
            let mut picked = Picked::new(target);
            picked.native = Some(native(&edge.hops.concat()));
            Some(picked)
        });
        Some(Selection {
            at: Anchor::Input,
            picks: named(picks)?,
            native: vec![text.to_owned()].try_into().ok(),
        })
    }

    /// The pick of `edge` by the names of its faces.
    pub(super) fn bounded(&self, edge: &Stored<'_>) -> Option<Picked> {
        let name = bounded_edge(edge.hops, |list| self.name(list))?;
        let mut picked = Picked::new(PickTarget::Entity(name));
        picked.native = Some(native(&edge.hops.concat()));
        Some(picked)
    }

    /// The pick of the face of `list` by its name.
    pub(super) fn named_face(&self, list: &[u32]) -> Option<Picked> {
        let mut picked = Picked::new(PickTarget::Entity(self.name(list)?));
        picked.native = Some(native(list));
        Some(picked)
    }

    /// The one record of the feature with the number `source`, and that feature,
    /// where it precedes this one.
    pub(super) fn preceding(&self, source: u32) -> Option<(&'a records::Feature, &'a FeatureId)> {
        let context = self.context;
        let record = context.read.record_of_source(source)?;
        let feature = context.features.get(&record.id)?;
        context
            .precedes(feature, &self.feature.id)
            .then_some((record, feature))
    }

    /// The pick of `entity`, a datum that precedes the feature or an entity
    /// whose faces have names.
    pub(super) fn entity(&self, entity: &WalkedEntity) -> Option<Picked> {
        let (name, native_lists) = match entity {
            WalkedEntity::Datum(source) => {
                let (record, feature) = self.preceding(*source)?;
                return matches!(
                    classify(record),
                    Some(FeatureClass::ReferencePlane | FeatureClass::ReferenceAxis)
                )
                .then(|| {
                    Picked::new(PickTarget::Datum {
                        feature: feature.clone(),
                        part: None,
                    })
                });
            }
            WalkedEntity::Face(list) => return self.named_face(list),
            // The slot of the point is not joined; `sketch_point` finds it by its position.
            WalkedEntity::SketchPoint { .. } => return None,
            WalkedEntity::Sketch(source) => {
                let (record, _) = self.preceding(*source)?;
                return Some(Picked::new(PickTarget::Sketch(self.sketch_of(&record.id)?)));
            }
            WalkedEntity::Body(list) => return self.made_by(NameKind::Body, list.as_ref()?),
            WalkedEntity::Edge(lists) => (bounded_edge(lists, |list| self.name(list))?, lists),
            WalkedEntity::Identity(hop) => {
                let mut picked = Picked::new(PickTarget::Entity(self.identity_name(hop)?));
                let stored = NonBlankString::new(identity_text(hop))?;
                picked.native = Some(NativeName {
                    codec: cadmpeg_ir::codec_id!("sldprt"),
                    value: NativeNameValue::Text(stored),
                });
                return Some(picked);
            }
            WalkedEntity::Beside(hops) => {
                let mut picked = Picked::new(PickTarget::Entity(self.between_faces(hops)?));
                let texts = hops.iter().map(identity_text).collect::<Vec<_>>();
                picked.native = Some(NativeName {
                    codec: cadmpeg_ir::codec_id!("sldprt"),
                    value: NativeNameValue::Text(NonBlankString::new(texts.join(";"))?),
                });
                return Some(picked);
            }
            WalkedEntity::Vertex(lists) => {
                let names = lists.iter().map(|list| self.name(list));
                let faces = names.collect::<Option<BTreeSet<_>>>()?;
                if faces.len() < VERTEX_FACES {
                    return None;
                }
                (TopoName::Meeting { faces, index: None }, lists)
            }
        };
        let mut picked = Picked::new(PickTarget::Entity(name));
        picked.native = Some(native(&native_lists.concat()));
        Some(picked)
    }

    /// The name of the edge between the faces of the first two of `hops`. The rest name its ends:
    /// a face there is stated where it has a name, and an edge is not.
    fn between_faces(&self, hops: &[WalkedFaceHop]) -> Option<TopoName> {
        let (sides, ends) = hops.split_at_checked(2)?;
        let sides = sides.iter().map(|hop| self.identity_name(hop));
        let ends = ends.iter().filter(|hop| !hop.names_edge());
        Some(TopoName::Bounded {
            faces: sides.collect::<Option<_>>()?,
            ends: ends.filter_map(|hop| self.identity_name(hop)).collect(),
            index: None,
        })
    }

    /// The pick of the bodies, or of their faces, that the feature of `list` generates, where
    /// `list` names a body.
    fn made_by(&self, kind: NameKind, list: &[u32]) -> Option<Picked> {
        let (_, feature) = self.preceding(*list.get(1)?)?;
        let mut picked = Picked::new(PickTarget::Entity(TopoName::Generated {
            kind,
            feature: feature.clone(),
            role: None,
            generator: None,
            index: None,
        }));
        picked.native = Some(native(list));
        Some(picked)
    }

    /// The pick of `entity` as what a surface runs up to: the faces of a body, not the body.
    pub(super) fn reached(&self, entity: &WalkedEntity) -> Option<Picked> {
        match entity {
            WalkedEntity::Body(list) => self.made_by(NameKind::Face, list.as_ref()?),
            _ => self.entity(entity),
        }
    }

    /// The name of the edge or the face of the identity `hop`: an entity that its feature
    /// generates, by the class of the hop and its first word, from the entity of the hop that it
    /// wraps. `None` where a feature of the identity does not precede this one.
    fn identity_name(&self, hop: &WalkedFaceHop) -> Option<TopoName> {
        let edge = hop.names_edge();
        if !edge && !hop.unlisted() {
            // A hop with a word that its list does not hold has none, and its class names it.
            if let Some(list) = hop.list() {
                return self.name(&list);
            }
        }
        let (_, feature) = self.preceding(hop.fid)?;
        let generator = match &hop.wraps {
            Some((inner, _)) => Some(Generator::Entity(Box::new(self.identity_name(inner)?))),
            None => None,
        };
        Some(TopoName::Generated {
            kind: if edge { NameKind::Edge } else { NameKind::Face },
            feature: feature.clone(),
            role: CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), &hop.class)
                .map(GenerationRole::Other),
            generator,
            index: identity_words(hop).first().copied(),
        })
    }

    /// The selection of the bodies that the object of the record names.
    pub(super) fn walked_bodies<O: MemberOrder>(&mut self) -> Option<Selection<O>> {
        let bodies = self.context.read.walked_bodies(self.record)?;
        self.body_picks(&bodies)
    }

    /// The target and the tools of a combine: its object names the target
    /// first, then each tool. No tools where it names none.
    pub(super) fn walked_combine<A: MemberOrder, B: MemberOrder>(
        &mut self,
    ) -> Option<(Selection<A>, Option<Selection<B>>)> {
        let bodies = self.context.read.walked_bodies(self.record)?;
        let (target, tools) = bodies.split_at_checked(1)?;
        let target = self.body_picks(target)?;
        let tools = if tools.is_empty() {
            None
        } else {
            self.body_picks(tools)
        };
        Some((target, tools))
    }

    pub(super) fn body_picks<O: MemberOrder>(
        &mut self,
        bodies: &[&Vec<u32>],
    ) -> Option<Selection<O>> {
        let picks = bodies
            .iter()
            .map(|list| self.entity(&WalkedEntity::Body(Some((*list).clone()))));
        let picks = named(picks)?;
        Some(self.selection(picks))
    }

    /// The pick of the vertex that `entity` names at `point_m`, in metres.
    pub(super) fn vertex_entity(
        &self,
        entity: &WalkedEntity,
        point_m: Option<[f64; 3]>,
    ) -> Option<Picked> {
        match entity {
            WalkedEntity::SketchPoint { sketch, held } => {
                self.sketch_point(*sketch, point_m.or(*held)?)
            }
            _ => self.entity(entity),
        }
    }

    /// The sketch of the feature with the number `source`, which precedes this
    /// one, with its stored frame.
    fn placed_sketch(&self, source: u32) -> Option<PlacedSketch<'a>> {
        let context = self.context;
        let (_, feature) = self.preceding(source)?;
        let owner = context.sketch_aliases.get(feature).unwrap_or(feature);
        let sketch = context.sketch_of.get(owner)?;
        let (origin, normal, x_axis) = context.stored.get(sketch)?.frame?;
        Some(PlacedSketch {
            sketch,
            origin: origin.get(),
            normal: normal.get(),
            x_axis: x_axis.get(),
        })
    }

    /// The pick of the one line of its sketch that has the ends of the line
    /// that the reference `line` holds.
    pub(super) fn sketch_line(&self, line: &WalkedLine) -> Option<Picked> {
        let placed = self.placed_sketch(line.sketch)?;
        let AxisTail {
            length,
            point: [x, y, z],
            direction: along,
        } = line.held;
        let start = placed.at([x, y, z])?;
        let end = placed.at([
            x + length * along[0],
            y + length * along[1],
            z + length * along[2],
        ])?;
        let mut lines = self.context.entities.iter().filter(|entity| {
            &entity.sketch == placed.sketch
                && matches!(
                    &entity.definition,
                    EntityDefinition::Free(PlanarCurve::Line { start: one, end: other })
                        if same_ends([start, end], [one.get(), other.get()])
                )
        });
        let line = lines.next().filter(|_| lines.next().is_none())?;
        Some(Picked::new(PickTarget::SketchEntity(line.id.clone())))
    }

    /// The pick of the one point of the sketch whose feature has the number
    /// `source` that lies at `point_m` in the model, in metres.
    fn sketch_point(&self, source: u32, point_m: [f64; 3]) -> Option<Picked> {
        let context = self.context;
        let placed = self.placed_sketch(source)?;
        let at = placed.at(point_m)?;
        let mut points = context.entities.iter().filter(|entity| {
            &entity.sketch == placed.sketch
                && matches!(
                    &entity.definition,
                    EntityDefinition::Free(PlanarCurve::Point(point))
                        if (point.get().u - at[0]).hypot(point.get().v - at[1]) <= EPS_SKETCH_POINT
                )
        });
        let point = points.next().filter(|_| points.next().is_none())?;
        Some(Picked::new(PickTarget::SketchEntity(point.id.clone())))
    }

    /// The picks of `faces`: each by its name, else by its path in the result
    /// that holds it.
    pub(super) fn faces<'f, O: MemberOrder>(
        &mut self,
        faces: impl IntoIterator<Item = &'f Stored<'f>>,
    ) -> Option<Selection<O>> {
        let picks = faces.into_iter().map(|face| {
            let [list] = face.hops else {
                return self.native(face);
            };
            self.named_face(list).or_else(|| self.native(face))
        });
        let picks = named(picks)?;
        Some(self.selection(picks))
    }

    /// The pick of the vertex where the faces of the lists `faces` meet: by
    /// their names, else by their lists alone.
    pub(super) fn meeting<O: MemberOrder>(&mut self, faces: &[Vec<u32>]) -> Option<Selection<O>> {
        let names = faces.iter().map(|list| self.name(list));
        let target = names
            .collect::<Option<BTreeSet<_>>>()
            .map_or(PickTarget::Native { within: None }, |faces| {
                PickTarget::Entity(TopoName::Meeting { faces, index: None })
            });
        let mut picked = Picked::new(target);
        picked.native = Some(native(&faces.concat()));
        let picks = named(std::iter::once(Some(picked)))?;
        Some(self.selection(picks))
    }

    /// The selection of `picks`.
    pub(super) fn selection<O: MemberOrder>(&mut self, picks: Picks<O>) -> Selection<O> {
        self.native_picks(&picks);
        Selection {
            at: Anchor::Input,
            picks,
            native: None,
        }
    }

    /// The pick of the face of `list` in another document of the assembly that the part is edited
    /// in. The document is not read, so the pick keeps the stored identity of the face there.
    pub(super) fn foreign(&mut self, list: &[u32], foreign: &ForeignEntity) -> Option<Picked> {
        self.in_context(native(list), foreign)
    }

    /// The pick of the vertex `vertex` in another document, by the class of the reference and the
    /// lists of the entity that it names.
    pub(super) fn foreign_vertex(&mut self, vertex: &ForeignVertex) -> Option<Picked> {
        let lists = vertex.lists.iter().map(|list| {
            let words = list.iter().map(u32::to_string);
            words.collect::<Vec<_>>().join(",")
        });
        let lists = lists.collect::<Vec<_>>().join(";");
        let name = NativeName {
            codec: cadmpeg_ir::codec_id!("sldprt"),
            value: NativeNameValue::Text(NonBlankString::new(format!("{}:{lists}", vertex.class))?),
        };
        self.in_context(name, &vertex.place)
    }

    /// The pick of `name` in the document at `foreign`.
    fn in_context(&mut self, name: NativeName, foreign: &ForeignEntity) -> Option<Picked> {
        let target = foreign.target.as_deref()?;
        let assembly = crate::assembly::native::external_definition(&target.assembly, None);
        let path = |place: &ComponentPath| {
            let steps = place.instances.iter().map(|instance| {
                Some(PathStep {
                    occurrence: StepRef::Native(NativeName {
                        codec: cadmpeg_ir::codec_id!("sldprt"),
                        value: NativeNameValue::Text(NonBlankString::new(instance.as_str())?),
                    }),
                    configuration: None,
                })
            });
            steps.collect::<Option<Vec<_>>>().map(OccurrencePath)
        };
        let configuration = target
            .configuration
            .as_deref()
            .and_then(NonBlankString::new)
            .map(ConfigurationRef::Named);
        let own = foreign
            .own
            .as_deref()
            .filter(|own| own.assembly == target.assembly)
            .and_then(path);
        let mut picked = Picked::new(PickTarget::Native { within: None });
        picked.native = Some(name);
        picked.context = Some(PickContext::InContext {
            assembly: DefinitionRef {
                definition: assembly.id.clone(),
                configuration: configuration.clone(),
            },
            own,
            target: Some(path(target)?),
        });
        let out = &mut self.out.foreign;
        out.definitions.insert(assembly.id.clone(), assembly);
        out.picked.push(self.feature.id.clone());
        if configuration.is_some() {
            out.configured.push(self.feature.id.clone());
        }
        Some(picked)
    }

    /// State that the decoder does not resolve a pick of `picks` in this part, where one is
    /// native.
    pub(super) fn native_picks<O: MemberOrder>(&mut self, picks: &Picks<O>) {
        let Picks::Named(picks) = picks else {
            return;
        };
        let mut own = picks
            .as_slice()
            .iter()
            .filter(|pick| pick.context.is_none());
        if own.any(|pick| matches!(pick.target, PickTarget::Native { .. }))
            && self.out.native.last() != Some(&self.feature.id)
        {
            self.out.native.push(self.feature.id.clone());
        }
    }

    /// The faces the record stores, all of them in one operand, else `operand`
    /// unread.
    pub(super) fn stored_faces<O: MemberOrder>(&mut self, operand: &'static str) -> Selection<O> {
        let stored = self.context.read.faces(self.record);
        (!stored.is_empty())
            .then(|| self.faces(&stored))
            .flatten()
            .unwrap_or_else(|| self.unread_picks(operand))
    }

    /// The one pick of `target`.
    pub(super) fn picked<O: MemberOrder>(target: PickTarget) -> Selection<O> {
        Selection {
            at: Anchor::Input,
            picks: Members::new(vec![Picked::new(target)]).map_or(Picks::Unread, Picks::Named),
            native: None,
        }
    }

    /// The sketch of the history record `record`, where it precedes the
    /// feature.
    pub(super) fn sketch_of(&self, record: &str) -> Option<SketchId> {
        let context = self.context;
        let feature = context.features.get(record)?;
        let owner = context.sketch_aliases.get(feature).unwrap_or(feature);
        let sketch = context.sketch_of.get(owner)?;
        if !context.precedes(feature, &self.feature.id) {
            return None;
        }
        if owner != feature && !context.precedes(owner, &self.feature.id) {
            return None;
        }
        Some(sketch.clone())
    }

    /// The record of this swept feature's profile, where one is known.
    pub(super) fn profile_record(&self) -> Option<&str> {
        use crate::design_read::nodes::Profile;
        match self.context.stated_profiles.get(&self.record.id) {
            Some(Profile::Record(record)) if self.context.features.contains_key(record) => {
                Some(record)
            }
            Some(Profile::Record(_)) => self.context.read.profile(self.record),
            Some(Profile::Sketch(_)) => None,
            Some(Profile::Unread) | None => self.context.read.profile(self.record),
        }
    }

    /// The profile sketch stated by its node or its history record.
    pub(super) fn profile_sketch(&self) -> Option<SketchId> {
        use crate::design_read::nodes::Profile;
        match self.context.stated_profiles.get(&self.record.id) {
            Some(Profile::Sketch(sketch)) => Some(sketch.clone()),
            _ => self
                .profile_record()
                .and_then(|record| self.sketch_of(record)),
        }
    }

    /// The sketch of the profile record, or its source sketch feature when the
    /// geometry of the profile was not read.
    pub(super) fn profile_feature<O: MemberOrder>(&mut self) -> Option<Selection<O>> {
        let record = self.profile_record()?;
        if let Some(sketch) = self.sketch(record) {
            return Some(sketch);
        }
        let feature = self.context.features.get(record)?.clone();
        if feature == self.feature.id {
            return None;
        }
        let name = self.context.read.record_of_id(record)?.name.as_str();
        let pick = text(name, Some(NativeOwner::Feature(feature.clone())))?;
        let picks = named(std::iter::once(Some(pick)))?;
        self.context.name(&feature, &self.feature.id);
        Some(self.selection(picks))
    }

    /// The pick of [`Self::sketch_of`].
    pub(super) fn sketch<O: MemberOrder>(&self, record: &str) -> Option<Selection<O>> {
        let sketch = self.sketch_of(record)?;
        Some(Self::picked(PickTarget::Sketch(sketch)))
    }

    /// A construction of one reference that the decoder does not read, noted
    /// as the operand `operand`.
    pub(super) fn unread_construction<K: ConstructionKind>(
        &mut self,
        operand: &'static str,
    ) -> Construction<K> {
        through(None, self.unread_picks(operand))
    }

    /// A selection that the record holds and the decoder does not read, noted
    /// as the operand `operand`.
    pub(super) fn unread_picks<O: MemberOrder>(&mut self, operand: &'static str) -> Selection<O> {
        self.unread(operand);
        Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            native: None,
        }
    }

    /// The name of the face of `list`, where an earlier feature made it.
    fn name(&self, list: &[u32]) -> Option<TopoName> {
        let context = self.context;
        context
            .names
            .face(list, |feature| context.precedes(feature, &self.feature.id))
    }

    fn native(&self, stored: &Stored<'_>) -> Option<Picked> {
        let within = stored
            .owner
            .and_then(|owner| self.context.features.get(owner))
            .filter(|owner| self.context.precedes(owner, &self.feature.id));
        text(&stored.path, within.cloned().map(NativeOwner::Feature))
    }
}

/// The pick whose native name is the text `name` in the result of `within`.
pub(super) fn text(name: &str, within: Option<NativeOwner>) -> Option<Picked> {
    let mut picked = Picked::new(PickTarget::Native { within });
    picked.native = Some(NativeName {
        codec: cadmpeg_ir::codec_id!("sldprt"),
        value: NativeNameValue::Text(NonBlankString::new(name)?),
    });
    Some(picked)
}

/// The words of the identity `hop` after its feature, or after the hop that it
/// wraps.
fn identity_words(hop: &WalkedFaceHop) -> Vec<u32> {
    match &hop.wraps {
        Some((_, words)) => words.clone(),
        None => (0..hop.own.len() / 4)
            .filter_map(|index| View::u32_le_at(&hop.own, 4 * index))
            .collect(),
    }
}

/// The classes and the words of the identity `hop`, from the outermost hop to
/// the innermost: the native text of its pick.
fn identity_text(hop: &WalkedFaceHop) -> String {
    let mut parts = vec!["sldprt:identity".to_owned()];
    let mut next = Some(hop);
    while let Some(hop) = next {
        let words = identity_words(hop).into_iter();
        let words = [hop.fid, hop.ts].into_iter().chain(words);
        let words = words.map(|word| word.to_string()).collect::<Vec<_>>();
        parts.push(format!("{}={}", hop.class, words.join(",")));
        next = hop.wraps.as_ref().map(|(inner, _)| &**inner);
    }
    parts.join(":")
}

/// The construction through `reference`, whose role is `role`.
fn through<K: ConstructionKind>(
    role: Option<InputRole>,
    reference: OrderedSelection,
) -> Construction<K> {
    let input = ConstructionInput {
        role,
        reference: Some(InputReference::Picks(reference)),
        value: None,
        reversed: None,
    };
    Construction::new(vec![input], None)
}

/// Metres to the millimetres of the model.
const NATIVE_TO_IR: f64 = 1000.0;
/// How far a sketch point can lie from the stored position of a reference to
/// it, in millimetres.
const EPS_SKETCH_POINT: f64 = 1.0e-5;

/// The fewest faces that fix a vertex.
const VERTEX_FACES: usize = 3;

/// The construction of an axis through `reference`: the axis of a surface of
/// revolution where it is a face, else its line.
pub(super) fn axis_through(
    reference: OrderedSelection,
    face: bool,
) -> Construction<cadmpeg_ir::design::construction::kinds::Axis> {
    let role = InputRole {
        subject: Subject::Whole,
        relation: if face {
            Relation::AxisOf
        } else {
            Relation::Coincident
        },
    };
    through(Some(role), reference)
}

/// The construction that coincides with `reference`.
pub(super) fn coincident<K: ConstructionKind>(reference: OrderedSelection) -> Construction<K> {
    Construction::new(vec![ConstructionInput::coincident(reference)], None)
}

/// The direction parallel to `reference`: the normal of a face.
pub(super) fn along(
    reference: OrderedSelection,
) -> Construction<cadmpeg_ir::design::construction::kinds::Direction> {
    let role = InputRole {
        subject: Subject::Whole,
        relation: Relation::Parallel,
    };
    through(Some(role), reference)
}

/// The construction from `reference`, whose role the record does not state.
pub(super) fn construction<K: ConstructionKind>(reference: OrderedSelection) -> Construction<K> {
    through(None, reference)
}

/// The distinct picks of `picks`, in order.
pub(super) fn named<O: MemberOrder>(
    picks: impl Iterator<Item = Option<Picked>>,
) -> Option<Picks<O>> {
    let mut distinct = Vec::new();
    for picked in picks {
        let picked = picked?;
        if !distinct.contains(&picked) {
            distinct.push(picked);
        }
    }
    Some(Picks::Named(Members::new(distinct).ok()?))
}

/// `edges` without those whose two bounding faces an earlier one names: a
/// record repeats the first edge of its roster after the roster.
fn distinct_edges<'e, 's>(edges: &'e [Stored<'s>]) -> Vec<&'e Stored<'s>> {
    let mut seen = BTreeSet::new();
    edges
        .iter()
        .filter(|edge| match edge.hops {
            [first, second, ..] => seen.insert([first.min(second), first.max(second)]),
            _ => true,
        })
        .collect()
}

fn bounded_edge(
    hops: &[Vec<u32>],
    mut name: impl FnMut(&[u32]) -> Option<TopoName>,
) -> Option<TopoName> {
    let [first, second, ends @ ..] = hops else {
        return None;
    };
    if !matches!(ends.len(), 0 | 2) {
        return None;
    }
    let faces = [first, second]
        .into_iter()
        .map(|list| name(list))
        .collect::<Option<BTreeSet<_>>>()?;
    let ends = ends
        .iter()
        .map(|list| name(list))
        .collect::<Option<BTreeSet<_>>>()?;
    Some(TopoName::Bounded {
        faces,
        ends,
        index: None,
    })
}

/// A sketch with its stored frame, in millimetres.
struct PlacedSketch<'a> {
    sketch: &'a SketchId,
    origin: Point3,
    normal: Vector3,
    x_axis: Vector3,
}

impl PlacedSketch<'_> {
    /// The sketch coordinates of the model point `point_m`, in metres, where
    /// it lies on the plane of the sketch.
    fn at(&self, point_m: [f64; 3]) -> Option<[f64; 2]> {
        let [x, y, z] = point_m.map(|value| value * NATIVE_TO_IR);
        let from = Point3::new(x, y, z).vector_from(self.origin);
        (from.dot(self.normal).abs() <= EPS_SKETCH_POINT).then(|| {
            [
                from.dot(self.x_axis),
                from.dot(self.normal.cross(self.x_axis)),
            ]
        })
    }
}

/// Whether the ends `held` of a line, in sketch coordinates, are the ends
/// `stated`, in either order.
fn same_ends(held: [[f64; 2]; 2], stated: [Point2; 2]) -> bool {
    let near = |one: [f64; 2], other: Point2| {
        (one[0] - other.u).hypot(one[1] - other.v) <= EPS_SKETCH_POINT
    };
    let [start, end] = held;
    let [one, other] = stated;
    near(start, one) && near(end, other) || near(end, one) && near(start, other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_line_has_the_ends_of_a_sketch_line_in_either_order() {
        let held = [[0.0, 0.0], [0.0, 5.0]];
        let ends = [Point2::new(0.0, 0.0), Point2::new(0.0, 5.0)];
        assert!(same_ends(held, ends));
        assert!(same_ends(held, [ends[1], ends[0]]));
        assert!(!same_ends(held, [ends[0], ends[0]]));
        assert!(!same_ends(held, [ends[0], Point2::new(0.0, 6.0)]));
    }
    use cadmpeg_ir::design::ids::FeatureId;
    use cadmpeg_ir::design::names::NameKind;

    #[test]
    fn the_text_of_an_identity_holds_each_hop_and_its_words() {
        let hop = |class: &str, fid, own: &[u32], wraps| WalkedFaceHop {
            class: class.to_owned(),
            fid,
            ts: 7,
            own: own.iter().flat_map(|word| word.to_le_bytes()).collect(),
            wraps,
        };
        let top = hop("moTopEdgeIdRep_c", 61, &[2], None);
        let derived = hop(
            "moDerivedEdgeIdRep_c",
            90,
            &[],
            Some((Box::new(top), vec![4])),
        );
        assert_eq!(
            identity_text(&derived),
            "sldprt:identity:moDerivedEdgeIdRep_c=90,7,4:moTopEdgeIdRep_c=61,7,2"
        );
    }

    #[test]
    fn an_edge_that_a_record_repeats_is_one_edge() {
        let stored = |hops| Stored {
            hops,
            path: String::new(),
            owner: None,
            producers: &[],
        };
        let first = [vec![1], vec![2]];
        let second = [vec![1], vec![3]];
        let repeated = [vec![2], vec![1], vec![9]];
        let unread = [vec![1]];
        let edges = [&first[..], &second, &repeated, &unread, &unread].map(stored);
        let hops = distinct_edges(&edges).into_iter().map(|edge| edge.hops);
        assert_eq!(
            hops.collect::<Vec<_>>(),
            [&first[..], &second, &unread, &unread]
        );
    }

    fn name(list: &[u32]) -> Option<TopoName> {
        let [producer] = list else {
            return None;
        };
        Some(TopoName::Generated {
            kind: NameKind::Face,
            feature: FeatureId::mint(format!("sldprt:model:feature#{producer}")).unwrap(),
            role: None,
            generator: None,
            index: None,
        })
    }

    #[test]
    fn edge_with_two_face_hops_keeps_bounding_faces() {
        let hops = vec![vec![1], vec![2]];
        let expected = TopoName::Bounded {
            faces: [name(&[1]).unwrap(), name(&[2]).unwrap()].into(),
            ends: BTreeSet::new(),
            index: None,
        };
        assert_eq!(bounded_edge(&hops, name), Some(expected));
    }

    #[test]
    fn edge_with_four_face_hops_keeps_end_faces() {
        let hops = vec![vec![1], vec![2], vec![3], vec![4]];
        let expected = TopoName::Bounded {
            faces: [name(&[1]).unwrap(), name(&[2]).unwrap()].into(),
            ends: [name(&[3]).unwrap(), name(&[4]).unwrap()].into(),
            index: None,
        };
        assert_eq!(bounded_edge(&hops, name), Some(expected));
    }

    #[test]
    fn incomplete_edge_hops_require_native_selection() {
        assert_eq!(bounded_edge(&[vec![1]], name), None);
        assert_eq!(bounded_edge(&[vec![1], vec![2], vec![3]], name), None);
        assert_eq!(bounded_edge(&[vec![1], vec![]], name), None);
    }
}
