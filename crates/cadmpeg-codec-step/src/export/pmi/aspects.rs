// SPDX-License-Identifier: Apache-2.0
//! The shape aspects that stand for the targets of annotations.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::design::selection::{OccurrencePath, StepRef};
use cadmpeg_ir::pmi::PmiTarget;
use cadmpeg_ir::references::InstanceTarget;

use super::{Writer, DATUM_FEATURE, SHAPE_ASPECT};
use crate::export::Builder;
use crate::writer::{refs, string, Ref};

/// A part of a side that one aspect identifies.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Part {
    Items(Vec<Ref>),
    /// Items of the prototype with the shape `shape`, in the component that
    /// the assembly usage `usage` places.
    Component {
        usage: Ref,
        shape: Ref,
        items: Vec<Ref>,
    },
    /// A target known by its name only.
    Named(String),
}

/// The targets that one aspect of the shape `shape` stands for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Side {
    pub(super) shape: Ref,
    pub(super) parts: Vec<Part>,
    /// Whether `parts` identify every target.
    pub(super) complete: bool,
}

impl Side {
    /// The items of no component, where the side has some.
    pub(super) fn items(&self) -> Option<Vec<Ref>> {
        self.parts.iter().find_map(|part| match part {
            Part::Items(items) => Some(items.clone()),
            Part::Component { .. } | Part::Named(_) => None,
        })
    }

    /// Each item in a part of its own.
    pub(super) fn apart(&self) -> Self {
        let parts = self.parts.iter().flat_map(|part| match part {
            Part::Items(items) => items.iter().map(|item| Part::Items(vec![*item])).collect(),
            Part::Component {
                usage,
                shape,
                items,
            } => items
                .iter()
                .map(|item| Part::Component {
                    usage: *usage,
                    shape: *shape,
                    items: vec![*item],
                })
                .collect(),
            Part::Named(_) => vec![part.clone()],
        });
        Self {
            parts: parts.collect(),
            ..self.clone()
        }
    }
}

/// The aspects written so far, and the items that they identify.
pub(super) struct Aspects {
    pub(super) default_shape: Ref,
    written: HashMap<(&'static str, Ref, Vec<Part>), Ref>,
    components: HashMap<(Ref, Vec<Ref>), Ref>,
    usages: Vec<(Ref, Vec<Ref>)>,
}

impl Aspects {
    pub(super) fn new(default_shape: Ref) -> Self {
        Self {
            default_shape,
            written: HashMap::new(),
            components: HashMap::new(),
            usages: Vec::new(),
        }
    }

    /// States that `aspect` identifies `items`.
    pub(super) fn usage(&mut self, aspect: Ref, items: Vec<Ref>) {
        self.usages.push((aspect, items));
    }
}

impl Builder<'_> {
    /// The items that the reader finds `target` by.
    fn pmi_items(&self, target: &PmiTarget) -> Vec<Ref> {
        let reference = match target {
            PmiTarget::Edge { edge } => {
                return self
                    .edge_refs
                    .get(edge.as_str())
                    .cloned()
                    .unwrap_or_default();
            }
            PmiTarget::Body { body } => self
                .body_step_item_refs
                .get(body.as_str())
                .and_then(|items| items.first())
                .or_else(|| self.body_shape_refs.get(body.as_str())),
            PmiTarget::Face { face } => self.face_step_refs.get(face.as_str()),
            PmiTarget::Vertex { vertex } => self.vertex_refs.get(vertex.as_str()),
            PmiTarget::Point { point } => self.point_refs.get(point.as_str()),
            PmiTarget::Curve { curve } => self.curve_refs.get(curve.as_str()),
            PmiTarget::Surface { surface } => {
                let surface = self.surface_refs.get(surface.as_str());
                surface.map(|surface| &surface.reference)
            }
            PmiTarget::Tessellation { tessellation } => {
                self.mesh_step_refs.get(tessellation.as_str())
            }
            PmiTarget::Product { .. }
            | PmiTarget::Occurrence { .. }
            | PmiTarget::Subd { .. }
            | PmiTarget::Annotation { .. }
            | PmiTarget::Feature { .. }
            | PmiTarget::ViewElement { .. }
            | PmiTarget::External { .. }
            | PmiTarget::Unresolved { .. } => None,
        };
        reference.copied().into_iter().collect()
    }
}

impl Writer<'_, '_> {
    fn shape(&self, target: &InstanceTarget<PmiTarget>) -> Option<Ref> {
        let definition = self.contexts.of_target(target)?;
        self.b.definition_shapes.get(definition).copied()
    }

    /// The shape that the aspects of `targets` are aspects of.
    pub(super) fn shape_of(&self, targets: &[InstanceTarget<PmiTarget>]) -> Ref {
        let shape = targets.iter().find_map(|target| self.shape(target));
        shape.unwrap_or(self.aspects.default_shape)
    }

    pub(super) fn side(&self, targets: &[InstanceTarget<PmiTarget>]) -> Side {
        self.side_of_shape(targets, self.shape_of(targets))
    }

    pub(super) fn side_of_shape(&self, targets: &[InstanceTarget<PmiTarget>], shape: Ref) -> Side {
        let mut parts = Vec::new();
        let mut complete = true;
        for target in targets {
            let part = self.part(target);
            complete &= part.is_some();
            let Some(part) = part else {
                continue;
            };
            let joined = parts.iter_mut().find_map(|held| match (held, &part) {
                (Part::Items(held), Part::Items(items)) => Some((held, items)),
                (
                    Part::Component {
                        usage, items: held, ..
                    },
                    Part::Component {
                        usage: other,
                        items,
                        ..
                    },
                ) if usage == other => Some((held, items)),
                _ => None,
            });
            if let Some((held, items)) = joined {
                for item in items {
                    if !held.contains(item) {
                        held.push(*item);
                    }
                }
            } else if !parts.contains(&part) {
                parts.push(part);
            }
        }
        Side {
            shape,
            parts,
            complete,
        }
    }

    fn part(&self, target: &InstanceTarget<PmiTarget>) -> Option<Part> {
        if target.state.is_some() {
            return None;
        }
        if let (Some(text), None) = (target.entity.unresolved_text(), &target.path) {
            return Some(Part::Named(text.to_owned()));
        }
        let items = self.b.pmi_items(&target.entity);
        if items.is_empty() {
            return None;
        }
        let Some(OccurrencePath(steps)) = &target.path else {
            return Some(Part::Items(items));
        };
        let [step] = &steps[..] else {
            return None;
        };
        let StepRef::Occurrence(occurrence) = &step.occurrence else {
            return None;
        };
        if step.configuration.is_some() {
            return None;
        }
        let usage = *self.b.occurrence_step_refs.get(occurrence.as_str())?;
        let prototype = InstanceTarget::new(target.entity.clone());
        let shape = self.shape(&prototype).unwrap_or(self.aspects.default_shape);
        Some(Part::Component {
            usage,
            shape,
            items,
        })
    }

    /// The aspect of `side` that semantic annotations share, which is its datum
    /// feature where it has one.
    pub(super) fn semantic_aspect(&mut self, side: &Side) -> Ref {
        let feature = (DATUM_FEATURE, side.shape, side.parts.clone());
        match self.aspects.written.get(&feature) {
            Some(feature) => *feature,
            None => self.plain_aspect(side),
        }
    }

    /// The aspect of `side` that is no datum feature. The reader takes a datum
    /// feature that a presentation names as the datum.
    pub(super) fn plain_aspect(&mut self, side: &Side) -> Ref {
        let key = (SHAPE_ASPECT, side.shape, side.parts.clone());
        match self.aspects.written.get(&key) {
            Some(aspect) => *aspect,
            None => self.new_aspect(SHAPE_ASPECT, side),
        }
    }

    /// An aspect of `side` that is no other aspect.
    pub(super) fn new_aspect(&mut self, entity: &'static str, side: &Side) -> Ref {
        let shape = side.shape;
        let key = (entity, shape, side.parts.clone());
        let again = self.aspects.written.contains_key(&key);
        let aspect = match &side.parts[..] {
            [] => self.emit_aspect(entity, "", shape),
            [Part::Items(items)] => {
                let aspect = self.emit_aspect(entity, "", shape);
                self.aspects.usage(aspect, items.clone());
                aspect
            }
            [Part::Named(name)] => self.emit_aspect(entity, name, shape),
            [part @ Part::Component { .. }] if entity == DATUM_FEATURE => {
                let feature = self.emit_aspect(entity, "", shape);
                let member = self.member(part, shape, again);
                self.relate(feature, member);
                feature
            }
            [Part::Component {
                usage,
                shape: prototype,
                items,
            }] => self.component(*usage, *prototype, items, shape, again),
            parts => {
                let composite = if entity == DATUM_FEATURE {
                    self.b.emitter.emit_raw(
                        "COMPOSITE_SHAPE_ASPECT",
                        &format!(
                            "(COMPOSITE_SHAPE_ASPECT() DATUM_FEATURE() SHAPE_ASPECT('','',{shape},.T.))"
                        ),
                    )
                } else {
                    self.emit_aspect("COMPOSITE_SHAPE_ASPECT", "", shape)
                };
                for part in parts {
                    let member = self.member(part, shape, false);
                    self.relate(composite, member);
                }
                composite
            }
        };
        self.aspects.written.entry(key).or_insert(aspect);
        aspect
    }

    /// The all-around aspect of `side`, whose members are its single items.
    pub(super) fn all_around(&mut self, side: &Side) -> Ref {
        let scope = self.emit_aspect("ALL_AROUND_SHAPE_ASPECT", "", side.shape);
        for part in &side.parts {
            let member = self.member(part, side.shape, false);
            self.relate(scope, member);
        }
        scope
    }

    fn member(&mut self, part: &Part, shape: Ref, again: bool) -> Ref {
        let side = Side {
            shape,
            parts: vec![part.clone()],
            complete: true,
        };
        if again {
            self.new_aspect(SHAPE_ASPECT, &side)
        } else {
            self.plain_aspect(&side)
        }
    }

    /// The component aspect of `items`. `again` asks for one that differs from
    /// the first, which `component_path_shape_aspect` UR1 makes an aspect of
    /// another component aspect.
    fn component(
        &mut self,
        usage: Ref,
        prototype: Ref,
        items: &[Ref],
        shape: Ref,
        again: bool,
    ) -> Ref {
        let key = (usage, items.to_vec());
        if let (Some(held), false) = (self.aspects.components.get(&key), again) {
            return *held;
        }
        let side = Side {
            shape: prototype,
            parts: vec![Part::Items(items.to_vec())],
            complete: true,
        };
        let component = if again {
            self.new_aspect(SHAPE_ASPECT, &side)
        } else {
            self.plain_aspect(&side)
        };
        let aspect = self.b.emitter.emit(
            "COMPONENT_PATH_SHAPE_ASPECT",
            &format!("'','',{shape},.T.,{usage},{component}"),
        );
        self.aspects.components.entry(key).or_insert(aspect);
        aspect
    }

    fn emit_aspect(&mut self, entity: &'static str, name: &str, shape: Ref) -> Ref {
        self.b
            .emitter
            .emit(entity, &format!("{},'',{shape},.T.", string(name)))
    }

    /// Writes the item usages. ISO 10303-43
    /// `item_identified_representation_usage` UR1 and UR2 admit an item and an
    /// aspect once in a representation, so an item that several aspects
    /// identify is in further representations.
    pub(super) fn usages(&mut self) {
        let usages = std::mem::take(&mut self.aspects.usages);
        let mut representations = Vec::<(Vec<Ref>, Vec<(Ref, Vec<Ref>)>)>::new();
        let mut uses = HashMap::<Vec<Ref>, usize>::new();
        for (aspect, items) in usages {
            let mut key = items.clone();
            key.sort_by_key(|item| item.0);
            let index = uses.entry(key).or_default();
            if *index == representations.len() {
                representations.push((Vec::new(), Vec::new()));
            }
            if let Some((held, rows)) = representations.get_mut(*index) {
                held.extend(&items);
                rows.push((aspect, items));
            }
            *index += 1;
        }
        for (items, rows) in representations {
            let mut distinct = HashSet::new();
            let items = items.into_iter().filter(|item| distinct.insert(*item));
            let representation = self.b.emitter.emit(
                "SHAPE_REPRESENTATION",
                &format!(
                    "'PMI geometric targets',{},{}",
                    refs(&items.collect::<Vec<_>>()),
                    self.context
                ),
            );
            for (aspect, items) in rows {
                match items[..] {
                    [item] => self.b.emitter.emit(
                        "GEOMETRIC_ITEM_SPECIFIC_USAGE",
                        &format!("'','',{aspect},{representation},{item}"),
                    ),
                    _ => self.b.emitter.emit(
                        "ITEM_IDENTIFIED_REPRESENTATION_USAGE",
                        &format!(
                            "'','',{aspect},{representation},SET_REPRESENTATION_ITEM({})",
                            refs(&items)
                        ),
                    ),
                };
            }
        }
    }
}
