// SPDX-License-Identifier: Apache-2.0
//! The edges and faces a record stores, as picks.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use cadmpeg_core::decode::View;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, ConstructionKind, InputReference, InputRole, Relation, Subject,
};
use cadmpeg_ir::design::ids::{FeatureId, SketchId};
use cadmpeg_ir::design::names::{
    CodecName, GenerationRole, Generator, NameKind, NativeName, TopoName,
};
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
use cadmpeg_ir::design::refs::ConfigurationRef;
use cadmpeg_ir::design::selection::{
    Anchor, DefinitionRef, MemberOrder, Members, NativeOwner, OccurrencePath, OrderedSelection,
    PathStep, PickContext, PickTarget, Picked, Picks, PrincipalEntity, Selection, StepRef,
};
use cadmpeg_ir::ids::Identity;

use cadmpeg_ir::math::{Point2, Point3, Vector3};

use super::super::names::native;
use super::super::read::selections::Stored;
use super::Reader;
use crate::axis_tail::AxisTail;
use crate::carchive::reader::{
    ComponentPath, ForeignEntity, ForeignVertex, WalkedEntity, WalkedFaceHop, WalkedLine,
};
use crate::classification::FeatureClass;
use crate::records;
use crate::records::classify;
use crate::resolved_features::profiles::ExactProfiles;
use crate::sole::{same_ends, sole};
use crate::stored::millimetres;

impl<'a> Reader<'a> {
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
            native: vec![text.to_owned()].try_into().ok(),
            ..Selection::new(Anchor::Input, named(picks)?)
        })
    }

    pub(super) fn bounded(&self, edge: &Stored<'_>) -> Option<Picked> {
        let name = bounded_edge(edge.hops, |list| self.name(list))?;
        let mut picked = Picked::new(PickTarget::Entity(name));
        picked.native = Some(native(&edge.hops.concat()));
        Some(picked)
    }

    pub(super) fn named_face(&self, list: &[u32]) -> Option<Picked> {
        let mut picked = Picked::new(PickTarget::Entity(self.name(list)?));
        picked.native = Some(native(list));
        Some(picked)
    }

    pub(super) fn preceding(&self, source: u32) -> Option<(&'a records::Feature, &'a FeatureId)> {
        let context = self.context;
        let record = context.read.record_of_source(source)?;
        let feature = context.features.get(&record.id)?;
        context
            .precedes(feature, &self.feature.id)
            .then_some((record, feature))
    }

    /// The earlier sketch that the feature `source` repeats.
    fn repeats(&self, source: u32) -> Option<(&'a records::Feature, &'a FeatureId)> {
        let read = self.context.read;
        self.preceding(
            read.repeated(read.record_of_source(source)?)?
                .source_value()?,
        )
    }

    pub(super) fn entity(&self, entity: &WalkedEntity) -> Option<Picked> {
        let (name, native_lists) = match entity {
            WalkedEntity::Datum(source) => {
                let (record, feature) = self.preceding(*source)?;
                return matches!(
                    classify(record),
                    Some(
                        FeatureClass::ReferencePlane
                            | FeatureClass::ReferenceAxis
                            | FeatureClass::ReferencePoint
                    )
                )
                .then(|| {
                    Picked::new(PickTarget::Datum {
                        feature: feature.clone(),
                        part: None,
                    })
                });
            }
            WalkedEntity::Axis(source) => {
                let (_, feature) = self.preceding(*source)?;
                let class = CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), TEMPORARY_AXIS_CLASS);
                return Some(Picked::new(PickTarget::Entity(TopoName::Generated {
                    kind: NameKind::Curve,
                    feature: feature.clone(),
                    role: class.map(GenerationRole::Other),
                    generator: None,
                    index: None,
                })));
            }
            WalkedEntity::Surface(source) => {
                let (_, feature) = self.preceding(*source)?;
                return Some(Picked::new(PickTarget::FeatureResult(feature.clone())));
            }
            WalkedEntity::Face(list) => return self.named_face(list),
            WalkedEntity::SketchPoint { .. } => return None,
            WalkedEntity::Curve(source) => {
                let (record, feature) =
                    self.preceding(*source).or_else(|| self.repeats(*source))?;
                if let Some(sketch) = self.sketch_of(&record.id) {
                    return Some(Picked::new(PickTarget::Sketch(sketch)));
                }
                let mut spatial = self.context.spatial.iter();
                if spatial.any(|sketch| sketch.sketch.owner == *feature) {
                    return Some(Picked::new(PickTarget::FeatureResult(feature.clone())));
                }
                return records::makes_curve(record).then(|| {
                    Picked::new(PickTarget::Entity(TopoName::Generated {
                        kind: NameKind::Curve,
                        feature: feature.clone(),
                        role: None,
                        generator: None,
                        index: None,
                    }))
                });
            }
            WalkedEntity::Contour(_) | WalkedEntity::Group(_) | WalkedEntity::Loop(_) => {
                return None;
            }
            WalkedEntity::Body(list) => return self.made_by(NameKind::Body, list.as_ref()?),
            WalkedEntity::BodyBy(hop) => return self.made_with(NameKind::Body, hop),
            WalkedEntity::SketchCurve { .. } => return None,
            WalkedEntity::Silhouette { class, face } => {
                let face = self.entity(face)?;
                let PickTarget::Entity(name) = face.target else {
                    return None;
                };
                let kind = if class == SILHOUETTE_VERTEX_CLASS {
                    NameKind::Vertex
                } else {
                    NameKind::Curve
                };
                let class = CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), class);
                let mut picked = Picked::new(PickTarget::Entity(TopoName::Generated {
                    kind,
                    feature: name.feature()?.clone(),
                    role: class.map(GenerationRole::Other),
                    generator: Some(Generator::Entity(Box::new(name))),
                    index: None,
                }));
                picked.native = face.native;
                return Some(picked);
            }
            WalkedEntity::FacetVertex { feature, words } => {
                let (_, feature) = self.preceding(*feature)?;
                let class = CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), FACET_VERTEX_CLASS);
                let mut picked = Picked::new(PickTarget::Entity(TopoName::Generated {
                    kind: NameKind::Vertex,
                    feature: feature.clone(),
                    role: class.map(GenerationRole::Other),
                    generator: None,
                    index: None,
                }));
                picked.native = Some(native(words));
                return Some(picked);
            }
            WalkedEntity::BodyIds(ids) => return self.numbered(NameKind::Body, ids),
            WalkedEntity::Edge(lists) => (self.edge_name(lists)?, lists),
            WalkedEntity::Identity(hop) => {
                let mut picked = Picked::new(PickTarget::Entity(self.identity_name(hop)?));
                let stored = NonBlankString::new(identity_text(hop))?;
                picked.native = Some(NativeName::text(cadmpeg_ir::codec_id!("sldprt"), stored));
                return Some(picked);
            }
            WalkedEntity::Corner(hops) => {
                let names = hops.iter().map(|hop| self.identity_name(hop));
                let names = names.collect::<Option<Vec<_>>>()?;
                let edges = hops.iter().zip(names).filter(|(hop, _)| hop.names_edge());
                let edges = edges.map(|(hop, edge)| Some((self.preceding(hop.fid)?.1, edge)));
                let edges = edges.collect::<Option<Vec<_>>>()?;
                let order = &self.context.order;
                let latest = edges.into_iter().rev();
                let (feature, edge) = latest.max_by_key(|(feature, _)| order.get(*feature))?;
                return Some(vertex_of(
                    feature,
                    VERTEX_CLASS,
                    edge,
                    identity_texts(hops)?,
                ));
            }
            WalkedEntity::End(edge) => {
                let producers = match &**edge {
                    WalkedEntity::Edge(lists) => {
                        let sides = lists.iter().take(EDGE_SIDES);
                        let producers = sides.map(|list| list.get(1).copied());
                        producers.collect::<Option<Vec<_>>>()?
                    }
                    WalkedEntity::Identity(hop) => vec![hop.fid],
                    WalkedEntity::Beside(hops) => {
                        hops.iter().take(EDGE_SIDES).map(|hop| hop.fid).collect()
                    }
                    _ => return None,
                };
                let feature = self.latest(&producers)?;
                let edge = self.entity(edge)?;
                let PickTarget::Entity(name) = edge.target else {
                    return None;
                };
                return Some(vertex_of(feature, END_CLASS, name, edge.native?));
            }
            WalkedEntity::Beside(hops) => {
                let mut picked = Picked::new(PickTarget::Entity(self.between_faces(hops)?));
                picked.native = Some(identity_texts(hops)?);
                return Some(picked);
            }
            WalkedEntity::Vertex(lists) => return self.corner(lists),
        };
        let mut picked = Picked::new(PickTarget::Entity(name));
        picked.native = Some(native(&native_lists.concat()));
        Some(picked)
    }

    /// The vertex where the faces of `lists` meet. Faces can have one name together, such as those
    /// of one fillet, and the face of a feature that the part does not hold any more has none. Two
    /// names then give the edge between their faces that ends at the vertex, and one name gives the
    /// face that the vertex is on, such as the cone with its apex there.
    fn corner(&self, lists: &[Vec<u32>]) -> Option<Picked> {
        let held = lists.iter().filter(|list| self.holds_producer(list));
        let names = held.clone().map(|list| self.name(list));
        let faces = names.collect::<Option<BTreeSet<_>>>()?;
        let stored = native(&lists.concat());
        let on = match faces.len() {
            0 => return None,
            1 => faces.into_iter().next()?,
            2 => TopoName::Bounded {
                faces,
                ends: BTreeSet::new(),
                index: None,
            },
            _ => {
                let name = TopoName::Meeting { faces, index: None };
                let mut picked = Picked::new(PickTarget::Entity(name));
                picked.native = Some(stored);
                return Some(picked);
            }
        };
        let producers = held.map(|list| list.get(1).copied());
        let feature = self.latest(&producers.collect::<Option<Vec<_>>>()?)?;
        Some(vertex_of(feature, VERTEX_CLASS, on, stored))
    }

    /// Whether the part holds the feature that makes the face `list`.
    fn holds_producer(&self, list: &[u32]) -> bool {
        let producer = list.get(1);
        producer.is_none_or(|&source| self.context.read.record_of_source(source).is_some())
    }

    /// The last of the features `sources`, each of which stands before this feature. The edge
    /// between two faces exists from the later of the two on.
    fn latest(&self, sources: &[u32]) -> Option<&'a FeatureId> {
        let features = sources
            .iter()
            .map(|source| Some(self.preceding(*source)?.1));
        let features = features.collect::<Option<Vec<_>>>()?;
        let order = &self.context.order;
        features
            .into_iter()
            .max_by_key(|feature| order.get(*feature))
    }

    /// Whether the feature that makes the face `list` stands before this feature.
    fn follows_producer(&self, list: &[u32]) -> bool {
        let producer = list.get(1);
        producer.is_none_or(|&source| self.preceding(source).is_some())
    }

    /// The name of the edge between the faces of the first two of `lists`, with those at its ends.
    /// A face there can be that of a feature that the part does not hold any more, or of one that
    /// stands after this feature. It has no name.
    fn edge_name(&self, lists: &[Vec<u32>]) -> Option<TopoName> {
        bounded_edge(lists, |list| self.name(list)).or_else(|| {
            let (sides, ends) = lists.split_at_checked(2)?;
            let held = |list: &&Vec<u32>| self.follows_producer(list);
            let named = |lists: &mut dyn Iterator<Item = &Vec<u32>>| {
                lists.map(|list| self.name(list)).collect::<Option<_>>()
            };
            (ends.len() == 2).then_some(TopoName::Bounded {
                faces: named(&mut sides.iter())?,
                ends: named(&mut ends.iter().filter(held))?,
                index: None,
            })
        })
    }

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

    /// The seeds of the loop whose face and neighbours are `hops`: its face, and one of its edges.
    /// The neighbours before and after the one across that edge meet it at its ends.
    pub(super) fn loop_seeds(&self, hops: &[WalkedFaceHop]) -> Option<[Picked; 2]> {
        let (own, around) = hops.split_first()?;
        let face = self.identity_name(own)?;
        let names = around.iter().map(|hop| self.identity_name(hop));
        let names = names.collect::<Vec<_>>();
        let before = names.iter().cycle().skip(names.len().checked_sub(1)?);
        let after = names.iter().cycle().skip(1);
        let edges = before.zip(&names).zip(after);
        let mut edges = edges.filter_map(|((before, across), after)| {
            let across = across.as_ref().filter(|across| **across != face)?;
            let ends = [before, after].map(|end| end.as_ref().filter(|end| *end != across));
            Some((across, ends))
        });
        let mut partial = edges.clone();
        let whole = edges.find(|(_, ends)| ends.iter().all(Option::is_some));
        let (across, ends) = whole.or_else(|| partial.next())?;
        let edge = TopoName::Bounded {
            faces: BTreeSet::from([face.clone(), across.clone()]),
            ends: ends.into_iter().flatten().cloned().collect(),
            index: None,
        };
        let mut edge = Picked::new(PickTarget::Entity(edge));
        edge.native = Some(identity_texts(hops)?);
        Some([Picked::new(PickTarget::Entity(face)), edge])
    }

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

    /// The body with the identifiers `ids`, as what the feature that lists the last of them makes.
    /// The last identifier is the first one that the body had.
    fn numbered(&self, kind: NameKind, ids: &[u32]) -> Option<Picked> {
        let maker = self.context.read.body_maker(self.record, *ids.last()?)?;
        let mut picked = self.made_by(kind, &[0, maker.source_value()?])?;
        picked.native = Some(native(ids));
        Some(picked)
    }

    /// [`Self::made_by`] for a body whose face has the identity `hop` and no list.
    fn made_with(&self, kind: NameKind, hop: &WalkedFaceHop) -> Option<Picked> {
        let mut picked = self.made_by(kind, &[0, hop.fid])?;
        picked.native = Some(NativeName::text(
            cadmpeg_ir::codec_id!("sldprt"),
            NonBlankString::new(identity_text(hop))?,
        ));
        Some(picked)
    }

    pub(super) fn reached(&self, entity: &WalkedEntity) -> Option<Picked> {
        match entity {
            WalkedEntity::Body(list) => self.made_by(NameKind::Face, list.as_ref()?),
            WalkedEntity::BodyBy(hop) => self.made_with(NameKind::Face, hop),
            WalkedEntity::BodyIds(ids) => self.numbered(NameKind::Face, ids),
            _ => self.entity(entity),
        }
    }

    fn identity_name(&self, hop: &WalkedFaceHop) -> Option<TopoName> {
        let edge = hop.names_edge();
        if !edge && !hop.unlisted() {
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

    /// The picks of `items`, each by what it names, and each member of a
    /// group for the group.
    pub(super) fn listed(&self, items: &[Option<WalkedEntity>]) -> Option<Vec<Picked>> {
        let picks = items.iter().map(|item| self.members(item.as_ref()?));
        Some(picks.collect::<Option<Vec<_>>>()?.concat())
    }

    /// The picks of `entity`: one, or one of each member of a group and of
    /// each curve of a contour.
    pub(super) fn members(&self, entity: &WalkedEntity) -> Option<Vec<Picked>> {
        match entity {
            WalkedEntity::Group(members) => {
                let picks = members.iter().map(|member| match member {
                    WalkedEntity::Group(_) => None,
                    member => self.members(member),
                });
                Some(picks.collect::<Option<Vec<_>>>()?.concat())
            }
            WalkedEntity::Contour(contour) => {
                let source = contour.sketch;
                self.preceding(source).or_else(|| self.repeats(source))?;
                let read = self.context.read;
                let (sketch, curves) = read.contour(self.record, contour)?;
                self.chain_picks(sketch, curves)
            }
            entity => Some(vec![self.entity(entity)?]),
        }
    }

    /// The picks of all `entities`, with each member of a group and each curve of a contour.
    pub(super) fn joined<'e, O: MemberOrder>(
        &self,
        entities: impl IntoIterator<Item = Option<&'e WalkedEntity>>,
    ) -> Option<Picks<O>> {
        let picks = entities.into_iter().map(|entity| self.members(entity?));
        let picks = picks.collect::<Option<Vec<_>>>()?.concat();
        named(picks.into_iter().map(Some))
    }

    /// The selection that the one list of references in the object of the
    /// record names.
    pub(super) fn walked_list<O: MemberOrder>(&mut self) -> Option<Selection<O>> {
        let [list] = self
            .context
            .read
            .listed(self.record, ExactProfiles::reference_lists)
        else {
            return None;
        };
        let picks = self.listed(list.items.as_deref()?)?;
        let picks = named(picks.into_iter().map(Some))?;
        Some(self.selection(picks))
    }

    pub(super) fn walked_bodies<O: MemberOrder>(&mut self) -> Option<Selection<O>> {
        let bodies = self
            .context
            .read
            .held_list(self.record, ExactProfiles::bodies)?;
        self.body_picks(&bodies)
    }

    pub(super) fn walked_combine<A: MemberOrder, B: MemberOrder>(
        &mut self,
    ) -> Option<(Selection<A>, Option<Selection<B>>)> {
        let bodies = self
            .context
            .read
            .held_list(self.record, ExactProfiles::bodies)?;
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
        bodies: &[&WalkedEntity],
    ) -> Option<Selection<O>> {
        let picks = bodies.iter().map(|body| self.entity(body));
        let picks = named(picks)?;
        Some(self.selection(picks))
    }

    pub(super) fn vertex_entity(
        &self,
        entity: &WalkedEntity,
        point_m: Option<[f64; 3]>,
    ) -> Option<Picked> {
        match entity {
            WalkedEntity::SketchPoint { sketch, slot, held } => {
                let point = point_m.or(*held);
                let point = point.and_then(|point| self.sketch_point(*sketch, *slot, point, None));
                point.or_else(|| self.origin_point(*sketch))
            }
            _ => self.entity(entity),
        }
    }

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
        let line = sole(self.context.entities.iter().filter(|entity| {
            &entity.sketch == placed.sketch
                && matches!(
                    &entity.definition,
                    EntityDefinition::Free(PlanarCurve::Line { start: one, end: other })
                        if same_ends([start, end], [one.get(), other.get()], near)
                )
        }))?;
        Some(Picked::new(PickTarget::SketchEntity(line.id.clone())))
    }

    /// The pick of the point of the origin feature, where `source` is its number.
    /// The feature is a datum of the design where the design holds it before this feature.
    fn origin_point(&self, source: u32) -> Option<Picked> {
        let record = self.context.read.record_of_source(source)?;
        if record.input_class.as_deref() != Some("moOriginProfileFeature_c") {
            return None;
        }
        let datum = |feature: &FeatureId| PickTarget::Datum {
            feature: feature.clone(),
            part: None,
        };
        let feature = self.context.features.get(&record.id);
        let feature = feature.filter(|feature| self.context.precedes(feature, &self.feature.id));
        Some(Picked::new(feature.map_or(
            PickTarget::Principal {
                entity: PrincipalEntity::Origin,
                container: None,
            },
            datum,
        )))
    }

    /// A table handle names a slot in the point array. A unique position alone
    /// cannot prove that the entity came from that slot.
    pub(super) fn table_point(&self, source: u32, slot: u16, point_m: [f64; 3]) -> Option<Picked> {
        use crate::design_read::relations::ArrayKind;
        use crate::resolved_features::relation_table::lane_tables;
        use cadmpeg_core::decode::index_from_u64;

        let (record, _) = self.preceding(source)?;
        let read = self.context.read;
        let lane = match read.lanes {
            [lane] => lane,
            lanes => sole(lanes.iter().filter(|lane| lane.is_of(read.active_slot())))?,
        };
        let markers = lane
            .sketch_entities
            .iter()
            .filter(|marker| marker.feature_ref.as_deref() == Some(record.id.as_str()));
        let offsets = markers
            .clone()
            .filter_map(|m| index_from_u64(m.offset()))
            .collect::<BTreeSet<_>>();
        let table = sole(
            lane_tables(&lane.native_payload)
                .into_iter()
                .filter(|table| table.points.iter().any(|offset| offsets.contains(offset))),
        )?;
        let offset = table.record(ArrayKind::Point, slot)?;
        let target = sole(markers.filter(|m| index_from_u64(m.offset()) == Some(offset)))?;
        self.sketch_point(source, Some(slot), point_m, Some(target.id()))
    }

    /// Where several points lie there, the one that `slot`, the position of its
    /// record in the list of the sketch, allows: the scan of the lane can leave
    /// records of the list out, and adds none.
    fn sketch_point(
        &self,
        source: u32,
        slot: Option<u16>,
        point_m: [f64; 3],
        required_record: Option<&str>,
    ) -> Option<Picked> {
        let context = self.context;
        let placed = self.placed_sketch(source)?;
        let at = placed.at(point_m)?;
        let points = context.entities.iter().filter(|entity| {
            &entity.sketch == placed.sketch
                && matches!(
                    &entity.definition,
                    EntityDefinition::Free(PlanarCurve::Point(point))
                        if (point.get().u - at[0]).hypot(point.get().v - at[1]) <= EPS_SKETCH_POINT
                )
        });
        if let Some(record) = required_record {
            let point =
                sole(points.filter(|point| {
                    point.native_ref.as_ref().map(Identity::as_str) == Some(record)
                }))?;
            return Some(Picked::new(PickTarget::SketchEntity(point.id.clone())));
        }
        let points = points.collect::<Vec<_>>();
        let point = match points[..] {
            [point] => point,
            _ => {
                let (record, _) = self.preceding(source)?;
                let records = context.read.sketch_records(record);
                let places = points.iter().map(|point| {
                    let native = point.native_ref.as_ref().map(Identity::as_str);
                    records.iter().position(|record| Some(*record) == native)
                });
                points[in_slot(places, slot?)?]
            }
        };
        Some(Picked::new(PickTarget::SketchEntity(point.id.clone())))
    }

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

    pub(super) fn selection<O: MemberOrder>(&mut self, picks: Picks<O>) -> Selection<O> {
        self.native_picks(&picks);
        Selection::new(Anchor::Input, picks)
    }

    pub(super) fn foreign(&mut self, list: &[u32], foreign: &ForeignEntity) -> Option<Picked> {
        self.in_context(native(list), foreign, false)
    }

    pub(super) fn foreign_vertex(&mut self, vertex: &ForeignVertex) -> Option<Picked> {
        self.foreign_copy(vertex, false)
    }

    /// The pick of `vertex`. `copied` tells whether the design states the copy of its geometry.
    pub(super) fn foreign_copy(&mut self, vertex: &ForeignVertex, copied: bool) -> Option<Picked> {
        let lists = vertex.lists.iter().map(|list| {
            let words = list.iter().map(u32::to_string);
            words.collect::<Vec<_>>().join(",")
        });
        let lists = lists.collect::<Vec<_>>().join(";");
        let name = NativeName::text(
            cadmpeg_ir::codec_id!("sldprt"),
            NonBlankString::new(format!("{}:{lists}", vertex.class))?,
        );
        self.in_context(name, &vertex.place, copied)
    }

    fn in_context(
        &mut self,
        name: NativeName,
        foreign: &ForeignEntity,
        copied: bool,
    ) -> Option<Picked> {
        let target = foreign.target.as_deref()?;
        let assembly = crate::assembly::native::external_definition(&target.assembly, None);
        let path = |place: &ComponentPath| {
            let steps = place.instances.iter().map(|instance| {
                Some(PathStep::new(StepRef::Native(NativeName::text(
                    cadmpeg_ir::codec_id!("sldprt"),
                    NonBlankString::new(instance.as_str())?,
                ))))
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
                configuration: configuration.clone(),
                ..DefinitionRef::new(assembly.id.clone())
            },
            own,
            target: Some(path(target)?),
        });
        let out = &mut self.out.foreign;
        out.definitions.insert(assembly.id.clone(), assembly);
        if !copied {
            out.picked.push(self.feature.id.clone());
        }
        if configuration.is_some() {
            out.configured.push(self.feature.id.clone());
        }
        Some(picked)
    }

    pub(super) fn native_picks<O: MemberOrder>(&mut self, picks: &Picks<O>) {
        let Picks::Named(picks) = picks else {
            return;
        };
        let mut own = picks
            .as_slice()
            .iter()
            .filter(|pick| pick.context.is_none());
        if own.any(|pick| matches!(pick.target, PickTarget::Native { .. })) {
            self.out.native.push(self.feature.id.clone());
        }
    }

    pub(super) fn stored_faces<O: MemberOrder>(&mut self, operand: &'static str) -> Selection<O> {
        let stored = self.context.read.faces(self.record);
        (!stored.is_empty())
            .then(|| self.faces(&stored))
            .flatten()
            .unwrap_or_else(|| self.unread_picks(operand))
    }

    pub(super) fn picked<O: MemberOrder>(target: PickTarget) -> Selection<O> {
        Selection::new(
            Anchor::Input,
            Members::new(vec![Picked::new(target)]).map_or(Picks::Unread, Picks::Named),
        )
    }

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

    pub(super) fn profile_sketch(&self) -> Option<SketchId> {
        use crate::design_read::nodes::Profile;
        match self.context.stated_profiles.get(&self.record.id) {
            Some(Profile::Sketch(sketch)) => Some(sketch.clone()),
            _ => self
                .profile_record()
                .and_then(|record| self.sketch_of(record)),
        }
    }

    /// The sketch of the profile record, the whole result of a 3D sketch, or the
    /// source sketch feature when the geometry of the profile was not read.
    pub(super) fn profile_feature<O: MemberOrder>(&mut self) -> Option<Selection<O>> {
        let record = self.profile_record()?;
        if let Some(sketch) = self.sketch(record) {
            return Some(sketch);
        }
        let feature = self.context.features.get(record)?.clone();
        if feature == self.feature.id {
            return None;
        }
        let mut spatial = self.context.spatial.iter();
        let spatial = spatial.any(|sketch| sketch.sketch.owner == feature);
        if spatial && self.context.precedes(&feature, &self.feature.id) {
            return Some(Self::picked(PickTarget::FeatureResult(feature)));
        }
        let name = self.context.read.record_of_id(record)?.name.as_str();
        let pick = text(name, Some(NativeOwner::Feature(feature.clone())))?;
        let picks = named(std::iter::once(Some(pick)))?;
        self.context.name(&feature, &self.feature.id);
        Some(self.selection(picks))
    }

    pub(super) fn sketch<O: MemberOrder>(&self, record: &str) -> Option<Selection<O>> {
        let sketch = self.sketch_of(record)?;
        Some(Self::picked(PickTarget::Sketch(sketch)))
    }

    pub(super) fn unread_construction<K: ConstructionKind>(
        &mut self,
        operand: &'static str,
    ) -> Construction<K> {
        through(None, self.unread_picks(operand))
    }

    pub(super) fn unread_picks<O: MemberOrder>(&mut self, operand: &'static str) -> Selection<O> {
        self.unread(operand);
        Selection::new(Anchor::Input, Picks::Unread)
    }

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

/// The vertex at an end of the edge `edge` of the feature `feature`, whose reference is of the
/// class `class` and stores `native`.
fn vertex_of(feature: &FeatureId, class: &str, edge: TopoName, native: NativeName) -> Picked {
    let mut picked = Picked::new(PickTarget::Entity(TopoName::Generated {
        kind: NameKind::Vertex,
        feature: feature.clone(),
        role: CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), class).map(GenerationRole::Other),
        generator: Some(Generator::Entity(Box::new(edge))),
        index: None,
    }));
    picked.native = Some(native);
    picked
}

pub(super) fn text(name: &str, within: Option<NativeOwner>) -> Option<Picked> {
    let mut picked = Picked::new(PickTarget::Native { within });
    picked.native = Some(NativeName::text(
        cadmpeg_ir::codec_id!("sldprt"),
        NonBlankString::new(name)?,
    ));
    Some(picked)
}

fn identity_words(hop: &WalkedFaceHop) -> Vec<u32> {
    match &hop.wraps {
        Some((_, words)) => words.clone(),
        None => hop
            .own
            .chunks_exact(4)
            .filter_map(|chunk| View::u32_le_at(chunk, 0))
            .collect(),
    }
}

/// The class of the reference of a vertex.
const VERTEX_CLASS: &str = "moCompVertex_c";
/// The class of the reference of an end of an edge.
const END_CLASS: &str = "moEndPointRef_w";

/// The native name of the identities `hops`, in stream order.
fn identity_texts(hops: &[WalkedFaceHop]) -> Option<NativeName> {
    let texts = hops.iter().map(identity_text).collect::<Vec<_>>();
    Some(NativeName::text(
        cadmpeg_ir::codec_id!("sldprt"),
        NonBlankString::new(texts.join(";"))?,
    ))
}

pub(super) fn identity_text(hop: &WalkedFaceHop) -> String {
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

pub(super) fn through<K: ConstructionKind>(
    role: Option<InputRole>,
    reference: OrderedSelection,
) -> Construction<K> {
    let input = ConstructionInput {
        role,
        reference: Some(InputReference::Picks(reference)),
        ..ConstructionInput::new()
    };
    Construction::new(vec![input], None)
}

/// The class of a reference to the axis that a feature turns about.
pub(super) const TEMPORARY_AXIS_CLASS: &str = "moTempAxisRef_w";
const SILHOUETTE_VERTEX_CLASS: &str = "moCompSilhVertex_c";
const FACET_VERTEX_CLASS: &str = "moCompMeshFeatureFacetVertex_c";

const EPS_SKETCH_POINT: f64 = 1.0e-5;

/// The faces that an edge lies between. The other faces of its list stand at its ends.
const EDGE_SIDES: usize = 2;

/// The construction that stands in `relation` to the whole of `reference`.
pub(super) fn whole_through<K: ConstructionKind>(
    relation: Relation,
    reference: OrderedSelection,
) -> Construction<K> {
    let role = InputRole {
        subject: Subject::Whole,
        relation,
    };
    through(Some(role), reference)
}

pub(super) fn coincident<K: ConstructionKind>(reference: OrderedSelection) -> Construction<K> {
    Construction::new(vec![ConstructionInput::coincident(reference)], None)
}

pub(super) fn construction<K: ConstructionKind>(reference: OrderedSelection) -> Construction<K> {
    through(None, reference)
}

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

/// The index of the one of `places` that the handle `slot` allows. A place is that
/// of a point record among the records that the scan of the lane read, and the slot
/// that in the list of the sketch: the scan can leave records of the list out, and
/// adds none, so a record stands at its slot or before it.
fn in_slot(places: impl Iterator<Item = Option<usize>>, slot: u16) -> Option<usize> {
    let allowed = places.enumerate().filter(|(_, place)| {
        let place = place.as_ref();
        place.is_some_and(|place| *place <= usize::from(slot))
    });
    sole(allowed).map(|(index, _)| index)
}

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

struct PlacedSketch<'a> {
    sketch: &'a SketchId,
    origin: Point3,
    normal: Vector3,
    x_axis: Vector3,
}

impl PlacedSketch<'_> {
    fn at(&self, point_m: [f64; 3]) -> Option<[f64; 2]> {
        let from = millimetres(point_m)?.get().vector_from(self.origin);
        (from.dot(self.normal).abs() <= EPS_SKETCH_POINT).then(|| {
            [
                from.dot(self.x_axis),
                from.dot(self.normal.cross(self.x_axis)),
            ]
        })
    }
}

fn near(held: [f64; 2], stated: Point2) -> bool {
    (held[0] - stated.u).hypot(held[1] - stated.v) <= EPS_SKETCH_POINT
}

#[cfg(test)]
mod tests {
    use super::*;

    use cadmpeg_ir::design::ids::FeatureId;
    use cadmpeg_ir::design::names::NameKind;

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

    /// Two points at one place stand at the records 11 and 22 of the scan, which
    /// left one record before them out.
    #[test]
    fn a_handle_takes_the_point_that_stands_at_its_slot_or_before_it() {
        let taken = |slot| in_slot([Some(11), Some(22)].into_iter(), slot);
        assert_eq!(taken(12), Some(0));
        assert_eq!(taken(11), Some(0));
        // Both records can be the one at 23, and none the one at 10.
        assert_eq!(taken(23), None);
        assert_eq!(taken(10), None);
        assert_eq!(in_slot([None, Some(3)].into_iter(), 4), Some(1));
    }
}
