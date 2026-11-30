// SPDX-License-Identifier: Apache-2.0
//! Presentations: text, strokes, meshes and the callouts that hold them.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::pmi::{
    HorizontalAnchor, Placement, PmiAnnotation, PmiDefinition, PmiTarget, Presentation,
    PresentationForm, TextAnchor, VerticalAnchor,
};
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FiniteVector;
use cadmpeg_ir::CadIr;

use super::dimensions::shows;
use super::{DrawingPlacement, Plan, Writer};
use crate::export::drawing::flat_placement;
use crate::geometry;
use crate::loss::StepLossCode;
use crate::options::StepSchema;
use crate::writer::{refs, string, Emitter, Ref};

/// The carriers that only a presentation draws. They are in no representation
/// of the shape.
#[derive(Default)]
pub(in crate::export) struct Drawn<'a> {
    pub(in crate::export) curves: HashSet<&'a str>,
    pub(in crate::export) meshes: HashSet<&'a str>,
}

impl<'a> Drawn<'a> {
    pub(in crate::export) fn of(ir: &'a CadIr, schema: StepSchema) -> Self {
        let mut drawn = Self::default();
        let definitions = &ir.model.product_definitions;
        let local =
            |definition: &ProductDefinition| !matches!(definition.storage, Storage::External(_));
        if !schema.supports_semantic_pmi()
            || (!definitions.is_empty() && !definitions.iter().any(local))
        {
            return drawn;
        }
        let mut written = HashSet::new();
        let presentations = presentations_of(&ir.model.pmi);
        for annotation in &ir.model.pmi {
            if let PmiDefinition::Presentation(presentation) = &annotation.definition {
                let flat = matches!(
                    settled(&presentations, presentation),
                    Ok(Some(Placement::Drawing { .. })) | Err(_)
                );
                if !flat {
                    written.insert(&annotation.id);
                    drawn
                        .curves
                        .extend(presentation.curves.iter().map(CurveId::as_str));
                }
            }
        }
        for mesh in &ir.model.tessellations {
            if let Meshed::Presentation { presentation } = &mesh.of {
                if written.contains(presentation) {
                    drawn.meshes.insert(mesh.id.as_str());
                }
            }
        }
        drawn
    }
}

fn presentations_of(annotations: &[PmiAnnotation]) -> HashMap<&str, &Presentation> {
    let presentations = annotations
        .iter()
        .filter_map(|annotation| match &annotation.definition {
            PmiDefinition::Presentation(presentation) => {
                Some((annotation.id.as_str(), presentation))
            }
            _ => None,
        });
    presentations.collect()
}

/// The placement of `presentation` in a plane or on a drawing, or at a point.
/// An offset from another presentation is added to the point of that one.
fn settled(
    presentations: &HashMap<&str, &Presentation>,
    presentation: &Presentation,
) -> Result<Option<Placement>, &'static str> {
    let rotation = match &presentation.placement {
        Some(Placement::Annotation { rotation, .. }) => *rotation,
        other => return Ok(other.clone()),
    };
    let mut offset = Some([0.0; 2]);
    let mut add = |at: &Option<FiniteVector<2>>| {
        offset = offset.zip(*at).map(|([x, y], at)| {
            let [u, v] = *at.as_raw();
            [x + u, y + v]
        });
    };
    let mut placement = presentation.placement.as_ref();
    for _ in 0..=presentations.len() {
        match placement {
            Some(Placement::Annotation { on, at, .. }) => {
                add(at);
                let base = presentations.get(on.as_str());
                placement = base.and_then(|base| base.placement.as_ref());
            }
            Some(Placement::Plane { plane, at, .. }) => {
                add(at);
                return Ok(Some(Placement::Plane {
                    plane: *plane,
                    at: offset.and_then(FiniteVector::new),
                    rotation,
                }));
            }
            Some(Placement::Drawing { on, at, .. }) => {
                add(at);
                return Ok(Some(Placement::Drawing {
                    on: on.clone(),
                    at: offset.and_then(FiniteVector::new),
                    rotation,
                }));
            }
            Some(Placement::Point(_)) | None => break,
        }
    }
    Err("a presentation is offset from one that states no frame")
}

/// The text alignment of an anchor.
fn alignment(anchor: TextAnchor) -> String {
    let vertical = match anchor.vertical {
        VerticalAnchor::Top => "top",
        VerticalAnchor::Middle => "middle",
        VerticalAnchor::Baseline => "baseline",
        VerticalAnchor::Bottom => "bottom",
    };
    let horizontal = match anchor.horizontal {
        HorizontalAnchor::Left => "left",
        HorizontalAnchor::Center => "centre",
        HorizontalAnchor::Right => "right",
    };
    format!("{vertical} {horizontal}")
}

/// The presentations in the coordinates of one shape, and what each depicts.
#[derive(Default)]
struct Space {
    items: Vec<Ref>,
    links: Vec<(Ref, Vec<Ref>)>,
}

/// One draughting model and its associations.
#[derive(Default)]
struct Model {
    items: Vec<Ref>,
    links: Vec<(Ref, Ref)>,
}

impl<'a> Writer<'_, 'a> {
    pub(super) fn presentations(&mut self, annotations: &'a [PmiAnnotation], drawings: &Plan<'a>) {
        let by_id = presentations_of(annotations);
        let mut meshes = HashMap::<&str, Vec<Ref>>::new();
        for mesh in &self.b.ir.model.tessellations {
            if let Meshed::Presentation { presentation } = &mesh.of {
                if let Some(item) = self.b.mesh_step_refs.get(mesh.id.as_str()) {
                    meshes.entry(presentation.as_str()).or_default().push(*item);
                }
            }
        }
        let mut spaces = BTreeMap::<Option<u64>, Space>::new();
        let mut hidden = Vec::new();
        for annotation in annotations {
            let PmiDefinition::Presentation(presentation) = &annotation.definition else {
                continue;
            };
            let placement = match settled(&by_id, presentation) {
                Ok(placement) => placement,
                Err(why) => {
                    self.charges.not_written(annotation, why);
                    continue;
                }
            };
            if matches!(presentation.placement, Some(Placement::Annotation { .. })) {
                self.charges
                    .reduced(annotation, "the presentation that it is offset from");
            }
            let meshes = meshes.remove(annotation.id.as_str()).unwrap_or_default();
            let shape = self.space(annotation, presentation);
            if let Some(Placement::Drawing { on, at, rotation }) = &placement {
                let place = match at {
                    Some(at) => drawings.place(on, *at.as_raw(), *rotation),
                    None => None,
                };
                let Some((area, at, rotation)) = place else {
                    let why = match at {
                        Some(_) => "a presentation is on a drawing that was not written, or that is at more than one place",
                        None => "a presentation on a drawing states no point there",
                    };
                    self.charges.not_written(annotation, why);
                    continue;
                };
                let placement = flat_placement(&mut self.b.emitter, at, rotation);
                let drawn = !meshes.is_empty() || !presentation.curves.is_empty();
                let Some(item) = self.drawn_flat(annotation, presentation, placement, drawn) else {
                    let why = "a presentation on a drawing has no text";
                    self.charges.not_written(annotation, why);
                    continue;
                };
                if annotation.visible == Some(false) {
                    hidden.push((annotation.id.as_str(), item));
                }
                self.records.insert(annotation.id.as_str(), item);
                let definitions = self.definitions(annotation, presentation, shape);
                self.drawn.push(DrawingPlacement {
                    area,
                    item,
                    definitions,
                    annotation: annotation.id.as_str(),
                });
                continue;
            }
            let placement = placement.as_ref();
            let space = spaces.entry(shape.map(|shape| shape.0)).or_default();
            let Some(item) = self.drawn(annotation, presentation, placement, &meshes, space) else {
                let why = "a presentation draws nothing that has a place in the file";
                self.charges.not_written(annotation, why);
                continue;
            };
            space.items.push(item);
            if annotation.visible == Some(false) {
                hidden.push((annotation.id.as_str(), item));
            }
            self.records.insert(annotation.id.as_str(), item);
            let definitions = self.definitions(annotation, presentation, shape);
            space.links.push((item, definitions));
            if shape.is_none() {
                self.charges
                    .reduced(annotation, "the product definition whose space it is in");
            }
        }
        let mut count = 0;
        for (shape, space) in spaces {
            self.models(space, shape.map(Ref), &mut count);
        }
        self.hide(&hidden);
    }

    /// The shape of the one definition that the targets of a presentation are
    /// of, or else that of what it depicts.
    fn space(&self, annotation: &PmiAnnotation, presentation: &Presentation) -> Option<Ref> {
        let targets = &annotation.targets;
        let named = targets
            .iter()
            .any(|target| self.definition(target).is_some());
        let depicted = presentation.semantics.iter();
        let mut depicted = depicted.filter_map(|id| self.shapes.get(id.as_str()).copied());
        match depicted.next() {
            Some(shape) if !named => depicted.all(|other| other == shape).then_some(shape),
            _ => self.named_owner(targets).ok().flatten(),
        }
    }

    /// Draws `presentation` and returns its callout or its one occurrence.
    fn drawn(
        &mut self,
        annotation: &'a PmiAnnotation,
        presentation: &'a Presentation,
        placement: Option<&Placement>,
        meshes: &[Ref],
        space: &mut Space,
    ) -> Option<Ref> {
        let plane = match placement {
            Some(Placement::Plane { plane, .. }) => Some(plane),
            _ => None,
        };
        let frame = plane.filter(|plane| plane.proper_rigid_frame().is_some());
        let literal = match &presentation.text {
            Some(text) => {
                let placement = placement.and_then(|placement| self.text_placement(placement));
                let literal =
                    placement.map(|placement| self.literal(presentation, text, placement));
                if literal.is_none() {
                    self.charges
                        .reduced(annotation, "its text, for which no placement is stated");
                }
                literal
            }
            None => None,
        };
        let curves = self.strokes(annotation, presentation);
        let mut parts = Vec::new();
        parts.extend(literal.map(|item| ("ANNOTATION_TEXT_OCCURRENCE", item)));
        if !curves.is_empty() {
            let set = self
                .b
                .emitter
                .emit("GEOMETRIC_CURVE_SET", &format!("'',{}", refs(&curves)));
            parts.push(("ANNOTATION_CURVE_OCCURRENCE", set));
        }
        if !meshes.is_empty() {
            let set = self
                .b
                .emitter
                .emit("TESSELLATED_GEOMETRIC_SET", &format!("'',{}", refs(meshes)));
            parts.push(("TESSELLATED_ANNOTATION_OCCURRENCE", set));
        }
        if parts.is_empty() {
            return None;
        }
        let path = match &presentation.form {
            Some(PresentationForm::Leader { path }) if path.len() > 1 => {
                frame.and_then(|plane| self.leader(plane, path))
            }
            _ => None,
        };
        self.charge_form(annotation, presentation, path.is_some());
        let callout = if path.is_some() {
            Some("LEADER_DIRECTED_CALLOUT")
        } else if matches!(presentation.form, Some(PresentationForm::Dimension(_))) {
            Some("DIMENSION_CALLOUT")
        } else {
            (parts.len() > 1).then_some("DRAUGHTING_CALLOUT")
        };
        let name = Self::name(annotation);
        let item = match callout {
            Some(callout) => {
                parts.extend(path.map(|path| ("LEADER_CURVE", path)));
                let members = parts
                    .into_iter()
                    .map(|(entity, item)| self.occurrence(entity, "", item))
                    .collect::<Vec<_>>();
                self.b
                    .emitter
                    .emit(callout, &format!("{},{}", string(name), refs(&members)))
            }
            None => {
                let (entity, item) = parts.remove(0);
                self.occurrence(entity, name, item)
            }
        };
        if presentation.anchor.is_some() && literal.is_none() {
            self.charges
                .reduced(annotation, "the point that lies at its placement");
        }
        self.place(annotation, placement, literal.is_some(), item, space);
        Some(item)
    }

    /// Lists `item` in the annotation plane of its presentation. A text with no
    /// point and no rotation in the plane states the plane by its own placement.
    fn place(
        &mut self,
        annotation: &'a PmiAnnotation,
        placement: Option<&Placement>,
        text: bool,
        item: Ref,
        space: &mut Space,
    ) {
        let Some(placement) = placement else {
            return;
        };
        let Placement::Plane {
            plane,
            at,
            rotation,
        } = placement
        else {
            let what = if text {
                "the fact that its point states no axes; those of the part are written"
            } else {
                "the point that it is placed at"
            };
            return self.charges.reduced(annotation, what);
        };
        if at.is_some() && !text {
            self.charges
                .reduced(annotation, "the point of its plane that it is placed at");
        }
        if rotation.is_some() && !text {
            self.charges
                .reduced(annotation, "the rotation in its plane, which turns a text");
        }
        if text && at.is_none() && rotation.is_none() {
            return;
        }
        match self.placement("", plane) {
            Some(placement) => {
                let style = self.style();
                let plane = self.b.emitter.emit("PLANE", &format!("'',{placement}"));
                let plane = self.b.emitter.emit(
                    "ANNOTATION_PLANE",
                    &format!("'',({style}),{plane},({item})"),
                );
                space.items.push(plane);
            }
            None => self
                .charges
                .reduced(annotation, "its plane, whose axes are not rigid"),
        }
    }

    /// The text of a presentation on a sheet or a view, at `placement`.
    fn drawn_flat(
        &mut self,
        annotation: &'a PmiAnnotation,
        presentation: &'a Presentation,
        placement: Ref,
        drawn: bool,
    ) -> Option<Ref> {
        let text = presentation.text.as_ref()?;
        let literal = self.literal(presentation, text, placement);
        self.charge_form(annotation, presentation, false);
        if drawn {
            self.charges
                .reduced(annotation, "what it draws in the space of the model");
        }
        let name = Self::name(annotation);
        let entity = "ANNOTATION_TEXT_OCCURRENCE";
        if !matches!(presentation.form, Some(PresentationForm::Dimension(_))) {
            return Some(self.occurrence(entity, name, literal));
        }
        let member = self.occurrence(entity, "", literal);
        Some(self.b.emitter.emit(
            "DIMENSION_CALLOUT",
            &format!("{},{}", string(name), refs(&[member])),
        ))
    }

    /// The placement of a text in the space of the model.
    fn text_placement(&mut self, placement: &Placement) -> Option<Ref> {
        match placement {
            Placement::Point(point) => {
                let point = geometry::point(&mut self.b.emitter, point.get());
                Some(
                    self.b
                        .emitter
                        .emit("AXIS2_PLACEMENT_3D", &format!("'',{point},$,$")),
                )
            }
            Placement::Plane {
                plane,
                at,
                rotation,
            } => {
                let mut rows = plane.affine_rows();
                if let Some(at) = at {
                    let [x, y, z] = in_space(plane, at);
                    for (row, value) in rows.iter_mut().zip([x, y, z]) {
                        row[3] = value;
                    }
                }
                if let Some(rotation) = rotation {
                    let (sin, cos) = rotation.get().portable_sin_cos();
                    for row in &mut rows {
                        let [x, y, ..] = *row;
                        row[0] = x * cos + y * sin;
                        row[1] = y * cos - x * sin;
                    }
                }
                self.placement("", &Transform::affine(rows)?)
            }
            Placement::Drawing { .. } | Placement::Annotation { .. } => None,
        }
    }

    fn literal(&mut self, presentation: &Presentation, text: &str, placement: Ref) -> Ref {
        let family = presentation
            .text_style
            .as_ref()
            .and_then(|style| style.font_family.as_deref());
        let alignment = presentation.anchor.map_or_else(String::new, alignment);
        literal(&mut self.b.emitter, text, placement, &alignment, family)
    }

    fn strokes(&mut self, annotation: &'a PmiAnnotation, presentation: &Presentation) -> Vec<Ref> {
        let mut curves = Vec::new();
        let mut distinct = HashSet::new();
        for curve in &presentation.curves {
            let id = curve.as_str();
            let drawn = self.b.drawn_curve_refs.get(id);
            match drawn.or_else(|| self.b.curve_refs.get(id)).copied() {
                Some(curve) if !distinct.insert(curve) => {}
                Some(curve) => curves.push(curve),
                None => self
                    .charges
                    .reduced(annotation, "a curve that has no record in the file"),
            }
        }
        curves
    }

    /// The polyline of a leader, from its tip.
    fn leader(&mut self, plane: &Transform, path: &[FiniteVector<2>]) -> Option<Ref> {
        let path = path.iter().map(|point| in_space(plane, point));
        let path = path.collect::<Vec<_>>();
        if !path.iter().flatten().all(|value| value.is_finite()) {
            return None;
        }
        let points = path
            .into_iter()
            .map(|[x, y, z]| geometry::point(&mut self.b.emitter, Point3::new(x, y, z)))
            .collect::<Vec<_>>();
        Some(
            self.b
                .emitter
                .emit("POLYLINE", &format!("'',{}", refs(&points))),
        )
    }

    /// An annotation occurrence, which ISO 10303-46 requires to be a geometric
    /// representation item also, and so a complex instance.
    fn occurrence(&mut self, entity: &'static str, name: &str, item: Ref) -> Ref {
        let style = self.style();
        let mut parts = vec![
            "ANNOTATION_OCCURRENCE()".to_owned(),
            "GEOMETRIC_REPRESENTATION_ITEM()".to_owned(),
            format!("REPRESENTATION_ITEM({})", string(name)),
            format!("STYLED_ITEM(({style}),{item})"),
            format!("{entity}()"),
        ];
        if entity == "LEADER_CURVE" {
            parts.push("ANNOTATION_CURVE_OCCURRENCE()".to_owned());
        }
        parts.sort();
        self.b
            .emitter
            .emit_raw(entity, &format!("({})", parts.join(" ")))
    }

    /// The style that states nothing.
    fn style(&mut self) -> Ref {
        self.b
            .emitter
            .emit_interned("PRESENTATION_STYLE_ASSIGNMENT", "(NULL_STYLE(.NULL.))")
    }

    fn charge_form(
        &mut self,
        annotation: &'a PmiAnnotation,
        presentation: &Presentation,
        led: bool,
    ) {
        let lost = match &presentation.form {
            Some(PresentationForm::Leader { .. }) if !led => {
                Some("its form of a leader, which needs a path in a plane")
            }
            Some(PresentationForm::Dimension(display)) => {
                let format = display.number_format.as_ref();
                let shown = format.is_none_or(|format| {
                    format.prefix.is_none()
                        && format.suffix.is_none()
                        && format.round_to.is_none()
                        && format.unit_shown.is_none()
                        && presentation.semantics.iter().any(|semantic| {
                            let text = self.formatted.get(semantic.as_str());
                            text.is_some_and(|text| shows(text, format))
                        })
                });
                if !shown {
                    self.charges
                        .reduced(annotation, "a part of the number format of a dimension");
                }
                let drawn = display.negated.is_none()
                    && display.line_directions.is_none()
                    && display.anchors.is_empty()
                    && display.line_at.is_none();
                (!drawn).then_some("how the lines of a dimension are drawn")
            }
            Some(PresentationForm::Note) => Some("its form of a note"),
            Some(PresentationForm::Symbol) => Some("its form of a symbol"),
            Some(PresentationForm::Image) => Some("its form of an image"),
            Some(PresentationForm::Balloon { .. }) => Some("its form of a balloon"),
            Some(PresentationForm::CenterMark { .. }) => Some("its form of a center mark"),
            Some(PresentationForm::Leader { .. }) | None => None,
        };
        let style = presentation.text_style.as_ref();
        let height = style.is_some_and(|style| style.height.is_some());
        let font = style.is_some_and(|style| style.font_family.is_some());
        let dropped = [
            lost,
            height.then_some("the height of its text"),
            (font && presentation.text.is_none()).then_some("the font of a text not stated"),
            (!presentation.assets.is_empty()).then_some("its assets"),
        ];
        for what in dropped.into_iter().flatten() {
            self.charges.reduced(annotation, what);
        }
    }

    /// The records that `presentation` depicts and those of its targets.
    fn definitions(
        &mut self,
        annotation: &'a PmiAnnotation,
        presentation: &Presentation,
        shape: Option<Ref>,
    ) -> Vec<Ref> {
        let mut definitions = Vec::new();
        for semantic in &presentation.semantics {
            match self.records.get(semantic.as_str()) {
                Some(record) => definitions.push(*record),
                None => self.charges.reduced(
                    annotation,
                    "the link to a semantic annotation that was not written",
                ),
            }
        }
        let mut targets = Vec::new();
        for target in &annotation.targets {
            let product = match &target.entity {
                PmiTarget::Product { product } if target.path.is_none() => {
                    self.b.definition_shapes.get(product.as_str())
                }
                _ => None,
            };
            match product {
                Some(shape) => definitions.push(*shape),
                None => targets.push(target.clone()),
            }
        }
        if targets.is_empty() {
            return definitions;
        }
        if self.named_owner(&annotation.targets).is_err() {
            let what = "its targets, which are of several product definitions";
            self.charges.reduced(annotation, what);
            return definitions;
        }
        let side = self.side_of_shape(&targets, shape.unwrap_or(self.aspects.default_shape));
        self.charge_lost(annotation, &side);
        if !side.parts.is_empty() {
            definitions.push(self.plain_aspect(&side));
        }
        definitions
    }

    /// Writes the draughting models of the presentations in the coordinates of
    /// `shape`. ISO 10303-43 `item_identified_representation_usage` UR1 and
    /// UR2 admit an item and a definition once in a model, so a repeat is in a
    /// further model. `draughting_model` UR1 makes the name unique in the file.
    fn models(&mut self, space: Space, shape: Option<Ref>, count: &mut usize) {
        let mut models = vec![Model {
            items: space.items,
            links: Vec::new(),
        }];
        let mut by_item = HashMap::<Ref, usize>::new();
        let mut by_definition = HashMap::<Ref, usize>::new();
        for (item, definitions) in space.links {
            for definition in definitions {
                let next = by_item.entry(item).or_default();
                let of_definition = by_definition.entry(definition).or_default();
                let index = (*next).max(*of_definition);
                (*next, *of_definition) = (index + 1, index + 1);
                if index == models.len() {
                    models.push(Model::default());
                }
                if let Some(model) = models.get_mut(index) {
                    model.links.push((item, definition));
                    if index > 0 {
                        model.items.push(item);
                    }
                }
            }
        }
        let shape = shape.and_then(|shape| self.b.shape_representations.get(&shape).copied());
        for model in models.into_iter().filter(|model| !model.items.is_empty()) {
            *count += 1;
            let name = match *count {
                1 => String::new(),
                count => count.to_string(),
            };
            let representation = self.b.emitter.emit(
                "DRAUGHTING_MODEL",
                &format!("{},{},{}", string(&name), refs(&model.items), self.context),
            );
            if let Some(shape) = shape {
                self.b.emitter.emit(
                    "MECHANICAL_DESIGN_AND_DRAUGHTING_RELATIONSHIP",
                    &format!("'','',{shape},{representation}"),
                );
            }
            for (item, definition) in model.links {
                self.b.emitter.emit(
                    "DRAUGHTING_MODEL_ITEM_ASSOCIATION",
                    &format!("'','',{definition},{representation},{item}"),
                );
            }
        }
    }

    fn hide(&mut self, hidden: &[(&str, Ref)]) {
        if hidden.is_empty() {
            return;
        }
        if self.b.schema.supports_visibility() {
            let items = hidden.iter().map(|(_, item)| *item).collect::<Vec<_>>();
            self.b.emitter.emit("INVISIBILITY", &refs(&items));
        } else {
            let schema = self.b.schema.file_schema();
            self.b.loss(
                StepLossCode::HiddenPmiVisibilityUnsupported,
                format!(
                    "{} hidden PMI annotation visibility assignment(s) are unsupported by {schema}; this write target does not emit INVISIBILITY: {}",
                    hidden.len(),
                    super::listed(hidden.iter().map(|(id, _)| *id))
                ),
            );
        }
    }
}

/// A text literal. Without a family its font has no name.
pub(in crate::export) fn literal(
    e: &mut Emitter,
    text: &str,
    placement: Ref,
    alignment: &str,
    family: Option<&str>,
) -> Ref {
    let font = match family {
        Some(family) => {
            let source = e.emit_interned("EXTERNAL_SOURCE", "IDENTIFIER('')");
            e.emit_interned(
                "EXTERNALLY_DEFINED_TEXT_FONT",
                &format!("IDENTIFIER({}),{source}", string(family)),
            )
        }
        None => e.emit_interned("PRE_DEFINED_TEXT_FONT", "''"),
    };
    e.emit(
        "TEXT_LITERAL",
        &format!(
            "'',{},{placement},{},.RIGHT.,{font}",
            string(text),
            string(alignment)
        ),
    )
}

/// The point of `plane` with the coordinates `at`.
fn in_space(plane: &Transform, at: &FiniteVector<2>) -> [f64; 3] {
    let [u, v] = *at.as_raw();
    plane
        .affine_rows()
        .map(|row| row[0] * u + row[1] * v + row[3])
}
