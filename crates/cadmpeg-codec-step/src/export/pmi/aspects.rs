// SPDX-License-Identifier: Apache-2.0
//! The shape aspects that stand for the targets of annotations.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::pmi::{PmiAnnotation, PmiTarget};
use cadmpeg_ir::references::InstanceTarget;

use super::{Writer, DATUM_FEATURE, SHAPE_ASPECT};
use crate::export::representations::Uses;
use crate::export::Builder;
use crate::loss::StepLossCode;
use crate::writer::{refs, string, Ref};

/// The component that a path of usages, from the assembly down, places.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Place {
    usages: Vec<Ref>,
    /// The product definitions of the assembly and of the component.
    relating: Ref,
    related: Ref,
}

/// A part of a side that one aspect identifies.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Part {
    Items(Vec<Ref>),
    /// Items of the prototype with the shape `shape`, in the component at
    /// `place`.
    Component {
        place: Place,
        shape: Ref,
        items: Vec<Ref>,
    },
    Named(String),
}

impl Part {
    fn items_mut(&mut self) -> Option<&mut Vec<Ref>> {
        match self {
            Part::Items(items) | Part::Component { items, .. } => Some(items),
            Part::Named(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Side {
    pub(super) shape: Ref,
    pub(super) parts: Vec<Part>,
    pub(super) complete: bool,
}

impl Side {
    pub(super) fn named(&self) -> bool {
        self.parts.iter().any(|part| matches!(part, Part::Named(_)))
    }

    pub(super) fn apart(&self) -> Self {
        let parts = self.parts.iter().flat_map(|part| match part {
            Part::Items(items) => items.iter().map(|item| Part::Items(vec![*item])).collect(),
            Part::Component {
                place,
                shape,
                items,
            } => items
                .iter()
                .map(|item| Part::Component {
                    place: place.clone(),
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

pub(super) struct Aspects {
    pub(super) default_shape: Ref,
    written: HashMap<(&'static str, Ref, Vec<Part>), Ref>,
    components: HashMap<(Vec<Ref>, Vec<Ref>), Ref>,
    /// The location of each component that several usages place.
    locations: HashMap<Vec<Ref>, Ref>,
    usages: Vec<(Ref, Ref, Vec<Ref>)>,
}

impl Aspects {
    pub(super) fn new(default_shape: Ref) -> Self {
        Self {
            default_shape,
            written: HashMap::new(),
            components: HashMap::new(),
            locations: HashMap::new(),
            usages: Vec::new(),
        }
    }

    pub(super) fn usage(&mut self, shape: Ref, aspect: Ref, items: Vec<Ref>) {
        self.usages.push((shape, aspect, items));
    }
}

impl Builder<'_> {
    fn pmi_items(&self, target: &PmiTarget) -> Vec<Ref> {
        let reference = match target {
            PmiTarget::Edge { edge } => {
                return self
                    .edge_refs
                    .get(edge.as_str())
                    .cloned()
                    .unwrap_or_default();
            }
            PmiTarget::Body { body } => match self.body_step_item_refs.get(body.as_str()) {
                Some(items) => return items.clone(),
                None => self.body_shape_refs.get(body.as_str()),
            },
            PmiTarget::Face { face } => self.face_step_refs.get(face.as_str()),
            PmiTarget::Vertex { vertex } => self.vertex_refs.get(vertex.as_str()),
            PmiTarget::Point { point } => self.point_refs.get(point.as_str()),
            PmiTarget::Curve { curve } => self.curve_refs.get(curve.as_str()),
            PmiTarget::Surface { surface } => {
                return self
                    .written_surface_ref(surface.as_str())
                    .into_iter()
                    .collect();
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

impl<'a> Writer<'_, 'a> {
    pub(super) fn definition(&self, target: &InstanceTarget<PmiTarget>) -> Option<&'a str> {
        let (PmiTarget::Surface { surface }, None) = (&target.entity, &target.path) else {
            return self.contexts.of_target(target);
        };
        let mut definitions = self.surfaces.get(surface.as_str())?.iter().map(|face| {
            let face = PmiTarget::Face { face: face.clone() };
            self.contexts.of_target(&InstanceTarget::new(face))
        });
        let first = definitions.next()??;
        definitions
            .all(|definition| definition == Some(first))
            .then_some(first)
    }

    pub(super) fn named_owner<'t>(
        &self,
        targets: impl IntoIterator<Item = &'t InstanceTarget<PmiTarget>>,
    ) -> Result<Option<Ref>, &'static str> {
        let shapes = &self.b.definition_shapes;
        if shapes.is_empty() {
            return Ok(Some(self.aspects.default_shape));
        }
        let mut found = None;
        for target in targets {
            match (self.definition(target), found) {
                (Some(definition), Some(held)) if definition != held => {
                    return Err("an annotation is of several product definitions");
                }
                (Some(definition), _) => found = Some(definition),
                (None, _) => {}
            }
        }
        match found {
            Some(definition) => shapes
                .get(definition)
                .copied()
                .map(Some)
                .ok_or("the product definition of an annotation was not written"),
            None => Ok((shapes.len() == 1).then_some(self.aspects.default_shape)),
        }
    }

    pub(super) fn definition_label(&self, shape: Ref) -> Option<&'a str> {
        self.b
            .ir
            .model
            .product_definitions
            .iter()
            .find(|definition| self.b.definition_shapes.get(definition.id.as_str()) == Some(&shape))
            .map(|definition| definition.id.as_str())
    }

    pub(super) fn owner_or_report<'t>(
        &mut self,
        annotation: &'a PmiAnnotation,
        targets: impl IntoIterator<Item = &'t InstanceTarget<PmiTarget>>,
    ) -> Option<Ref> {
        let targets = targets.into_iter().collect::<Vec<_>>();
        match self.named_owner(targets.iter().copied()) {
            Ok(Some(shape)) => Some(shape),
            Ok(None) => {
                self.assumed.insert(annotation.id.as_str());
                Some(self.aspects.default_shape)
            }
            Err(why) => {
                let details = targets
                    .iter()
                    .map(|target| {
                        let owner = self.definition(target).unwrap_or("unstated");
                        format!("{} (definition '{owner}')", describe_target(target))
                    })
                    .collect::<Vec<_>>()
                    .join("; ");
                self.b.loss(
                    StepLossCode::PmiAnnotationNotWritten,
                    format!(
                        "PMI annotation '{}' was not written to STEP; {why}: {details}",
                        annotation.id
                    ),
                );
                None
            }
        }
    }

    pub(super) fn target_side_or_report(&mut self, annotation: &'a PmiAnnotation) -> Option<Side> {
        let targets = &annotation.targets;
        let shape = self.owner_or_report(annotation, targets)?;
        let side = self.side_of_shape(targets, shape);
        if side.parts.is_empty() && !targets.is_empty() {
            self.report_missing_targets(annotation, targets, shape);
            return None;
        }
        Some(side)
    }

    pub(super) fn report_missing_targets(
        &mut self,
        annotation: &'a PmiAnnotation,
        targets: &[InstanceTarget<PmiTarget>],
        shape: Ref,
    ) {
        let scope = self
            .definition_label(shape)
            .map(|label| format!(" (scope '{label}')"))
            .unwrap_or_default();
        let missing = self.missing_target_details(targets, shape).join("; ");
        self.b.loss(
            StepLossCode::PmiAnnotationNotWritten,
            format!(
                "PMI annotation '{}' was not written to STEP; none of the targets of an annotation has an item in the file{scope}: {missing}",
                annotation.id
            ),
        );
    }

    pub(super) fn report_missing_side(
        &mut self,
        annotation: &'a PmiAnnotation,
        side_label: &str,
        targets: &[InstanceTarget<PmiTarget>],
        shape: Ref,
    ) {
        let scope = self
            .definition_label(shape)
            .map(|label| format!(" (scope '{label}')"))
            .unwrap_or_default();
        let missing = self.missing_target_details(targets, shape).join("; ");
        self.b.loss(
            StepLossCode::PmiAnnotationNotWritten,
            format!(
                "PMI annotation '{}' was not written to STEP; a side of a dimension has no item in the file ({side_label} side{scope}): {missing}",
                annotation.id
            ),
        );
    }

    pub(super) fn missing_target_details(
        &self,
        targets: &[InstanceTarget<PmiTarget>],
        shape: Ref,
    ) -> Vec<String> {
        targets
            .iter()
            .filter(|target| self.part(target, shape).is_none())
            .map(|target| self.missing_target_detail(target, shape))
            .collect()
    }

    pub(super) fn missing_target_detail(
        &self,
        target: &InstanceTarget<PmiTarget>,
        shape: Ref,
    ) -> String {
        let desc = describe_target(target);
        if target.state.is_some() {
            return format!("{desc} (target state is not represented in STEP)");
        }
        if let Some(OccurrencePath(steps)) = &target.path {
            let mut last = None::<Ref>;
            let mut last_occ = None;
            let mut placed = None;
            for step in steps {
                let StepRef::Occurrence(occurrence) = &step.occurrence else {
                    return format!("{desc} (non-occurrence path step)");
                };
                if step.configuration.is_some() {
                    return format!(
                        "{desc} (configuration-qualified path step '{occurrence}' is not represented in STEP)"
                    );
                }
                let occ = occurrence.as_str();
                if !self.b.occurrence_step_refs.contains_key(occ) {
                    return format!("{desc} (occurrence '{occ}' is missing from the assembly)");
                }
                let Some(&(parent, child)) = self.b.occurrence_definitions.get(occ) else {
                    return format!("{desc} (occurrence '{occ}' has no written definition link)");
                };
                if let Some(prev) = last {
                    if prev != parent {
                        return format!(
                            "{desc} (path step '{occ}' does not connect to the placed definition)"
                        );
                    }
                }
                last = Some(child);
                last_occ = Some(occ);
                placed = self.b.occurrence_prototypes.get(occ);
            }
            if let Some((prototype, _)) = placed {
                let entity_def = self.definition(&InstanceTarget::new(target.entity.clone()));
                if entity_def != Some(prototype.as_str()) {
                    let occ = last_occ.unwrap_or("unstated");
                    return format!(
                        "{desc} (entity does not belong to definition '{prototype}' placed by occurrence '{occ}')"
                    );
                }
            }
        }
        if let Some(definition) = self.definition(target) {
            if !self.b.definition_shapes.is_empty() {
                match self.b.definition_shapes.get(definition).copied() {
                    Some(of) if of != shape => {
                        let owner = self.definition_label(shape).unwrap_or("unstated");
                        return format!(
                            "{desc} (belongs to definition '{definition}', not '{owner}')"
                        );
                    }
                    None => {
                        return format!("{desc} (definition '{definition}' was not written)");
                    }
                    Some(_) => {}
                }
            }
        }
        format!("{desc} (has no item in the file)")
    }

    pub(super) fn side_of_shape(&self, targets: &[InstanceTarget<PmiTarget>], shape: Ref) -> Side {
        let mut parts = Vec::<Part>::new();
        let mut complete = true;
        let mut names = HashSet::new();
        let mut held = HashMap::new();
        let mut distinct = HashSet::new();
        for target in targets {
            let Some(mut part) = self.part(target, shape) else {
                complete = false;
                continue;
            };
            let usages = match &part {
                Part::Items(_) => Vec::new(),
                Part::Component { place, .. } => place.usages.clone(),
                Part::Named(name) => {
                    if names.insert(name.clone()) {
                        parts.push(part);
                    }
                    continue;
                }
            };
            let items = part.items_mut().map(std::mem::take).unwrap_or_default();
            let index = *held.entry(usages.clone()).or_insert_with(|| {
                parts.push(part);
                parts.len() - 1
            });
            if let Some(held) = parts.get_mut(index).and_then(Part::items_mut) {
                let items = items.into_iter();
                held.extend(items.filter(|item| distinct.insert((usages.clone(), *item))));
            }
        }
        Side {
            shape,
            parts,
            complete,
        }
    }

    fn part(&self, target: &InstanceTarget<PmiTarget>, shape: Ref) -> Option<Part> {
        if target.state.is_some() {
            return None;
        }
        if let (Some(text), None) = (target.entity.unresolved_text(), &target.path) {
            return Some(Part::Named(text.to_owned()));
        }
        let shapes = &self.b.definition_shapes;
        let of = match self.definition(target) {
            Some(definition) if !shapes.is_empty() => *shapes.get(definition)?,
            Some(_) | None => shape,
        };
        let items = self.b.pmi_items(&target.entity);
        if items.is_empty() || of != shape {
            return None;
        }
        let Some(OccurrencePath(steps)) = &target.path else {
            return Some(Part::Items(items));
        };
        let (place, prototype, shape) = self.end_of(steps)?;
        let definition = self.definition(&InstanceTarget::new(target.entity.clone()));
        (definition == Some(prototype)).then_some(Part::Component {
            place,
            shape,
            items,
        })
    }

    /// The place that `steps` lead to, with the definition of the document that
    /// the last of them places and its shape. Each step is an occurrence of the
    /// definition that the step before it places.
    fn end_of(&self, steps: &[PathStep]) -> Option<(Place, &str, Ref)> {
        let mut usages = Vec::with_capacity(steps.len());
        let mut ends = None::<(Ref, Ref)>;
        let mut placed = None;
        for step in steps {
            let StepRef::Occurrence(occurrence) = &step.occurrence else {
                return None;
            };
            if step.configuration.is_some() {
                return None;
            }
            let occurrence = occurrence.as_str();
            let usage = self.b.occurrence_step_refs.get(occurrence)?;
            let (parent, child) = *self.b.occurrence_definitions.get(occurrence)?;
            let relating = match ends {
                Some((_, last)) if last != parent => return None,
                Some((first, _)) => first,
                None => parent,
            };
            ends = Some((relating, child));
            usages.push(*usage);
            placed = self.b.occurrence_prototypes.get(occurrence);
        }
        let (relating, related) = ends?;
        let (prototype, shape) = placed?;
        let place = Place {
            usages,
            relating,
            related,
        };
        Some((place, prototype.as_str(), *shape))
    }

    pub(super) fn aspect(&mut self, side: &Side, entities: &[&'static str]) -> Ref {
        entities
            .iter()
            .find_map(|entity| {
                let key = (*entity, side.shape, side.parts.clone());
                self.aspects.written.get(&key).copied()
            })
            .unwrap_or_else(|| self.new_aspect(SHAPE_ASPECT, side))
    }

    pub(super) fn new_aspect(&mut self, entity: &'static str, side: &Side) -> Ref {
        let shape = side.shape;
        if side.parts.is_empty() {
            return self.emit_aspect(entity, "", shape);
        }
        let key = (entity, shape, side.parts.clone());
        let again = self.aspects.written.contains_key(&key);
        let aspect = match &side.parts[..] {
            [Part::Items(items)] => {
                let aspect = self.emit_aspect(entity, "", shape);
                self.aspects.usage(shape, aspect, items.clone());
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
                place,
                shape: prototype,
                items,
            }] => self.component(place, *prototype, items, shape, again),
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
            self.aspect(&side, &[SHAPE_ASPECT])
        }
    }

    /// The component aspect of `items`. `again` asks for one that differs from
    /// the first, which `component_path_shape_aspect` UR1 makes an aspect of
    /// another component aspect.
    fn component(
        &mut self,
        place: &Place,
        prototype: Ref,
        items: &[Ref],
        shape: Ref,
        again: bool,
    ) -> Ref {
        let key = (place.usages.clone(), items.to_vec());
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
            self.aspect(&side, &[SHAPE_ASPECT])
        };
        let location = self.component_location(place);
        let aspect = self.b.emitter.emit(
            "COMPONENT_PATH_SHAPE_ASPECT",
            &format!("'','',{shape},.T.,{location},{component}"),
        );
        self.aspects.components.entry(key).or_insert(aspect);
        aspect
    }

    /// The usage of a component of the assembly itself, or else the designator
    /// of the path of usages.
    fn component_location(&mut self, place: &Place) -> Ref {
        if let [usage] = place.usages[..] {
            return usage;
        }
        if let Some(location) = self.aspects.locations.get(&place.usages) {
            return *location;
        }
        let location = self.b.emitter.emit(
            "MULTI_LEVEL_REFERENCE_DESIGNATOR",
            &format!(
                "{},'','',{},{},$,{}",
                string(&format!("path {}", refs(&place.usages))),
                place.relating,
                place.related,
                refs(&place.usages)
            ),
        );
        self.aspects
            .locations
            .insert(place.usages.clone(), location);
        location
    }

    fn emit_aspect(&mut self, entity: &'static str, name: &str, shape: Ref) -> Ref {
        self.b
            .emitter
            .emit(entity, &format!("{},'',{shape},.T.", string(name)))
    }

    /// Writes the item usages. ISO 10303-43
    /// `item_identified_representation_usage` UR1 and UR2 admit an item and an
    /// aspect once in a representation, so an item that several aspects
    /// identify is in further representations. The items of one representation are
    /// in one space, which is that of one shape.
    pub(super) fn usages(&mut self) {
        let usages = std::mem::take(&mut self.aspects.usages);
        let mut representations = BTreeMap::<(usize, u64), (Vec<Ref>, Vec<(Ref, Vec<Ref>)>)>::new();
        let mut uses = Uses::default();
        for (shape, aspect, items) in usages {
            let mut key = items.clone();
            key.sort_by_key(|item| item.0);
            let index = uses.further([key]);
            let (held, rows) = representations.entry((index, shape.0)).or_default();
            held.extend(&items);
            rows.push((aspect, items));
        }
        for (items, rows) in representations.into_values() {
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
                self.b.emit_item_usage(aspect, representation, &items);
            }
        }
    }
}

pub(super) fn describe_target(target: &InstanceTarget<PmiTarget>) -> String {
    let entity = match &target.entity {
        PmiTarget::Body { body } => format!("body {body}"),
        PmiTarget::Face { face } => format!("face {face}"),
        PmiTarget::Edge { edge } => format!("edge {edge}"),
        PmiTarget::Vertex { vertex } => format!("vertex {vertex}"),
        PmiTarget::Point { point } => format!("point {point}"),
        PmiTarget::Curve { curve } => format!("curve {curve}"),
        PmiTarget::Surface { surface } => format!("surface {surface}"),
        PmiTarget::Tessellation { tessellation } => format!("tessellation {tessellation}"),
        PmiTarget::Product { product } => format!("product {product}"),
        PmiTarget::Occurrence { occurrence } => format!("occurrence {occurrence}"),
        PmiTarget::Annotation { annotation } => format!("annotation {annotation}"),
        PmiTarget::Feature { feature } => format!("feature {feature}"),
        PmiTarget::ViewElement { view, .. } => format!("view element in {view}"),
        PmiTarget::Subd { subd } => format!("subd {subd}"),
        PmiTarget::External { document, object } => format!("external {document}#{object}"),
        PmiTarget::Unresolved { native } => format!("unresolved {native:?}"),
    };
    let Some(OccurrencePath(steps)) = &target.path else {
        return entity;
    };
    if steps.is_empty() {
        return entity;
    }
    let path = steps
        .iter()
        .map(|step| match &step.occurrence {
            StepRef::Occurrence(id) => id.as_str().to_owned(),
            StepRef::Native(name) => format!("{name:?}"),
        })
        .collect::<Vec<_>>()
        .join("/");
    format!("{entity} @ {path}")
}
