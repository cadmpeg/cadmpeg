// SPDX-License-Identifier: Apache-2.0
//! Presentations: text, strokes, meshes and the callouts that hold them.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::pmi::{
    Placement, PmiAnnotation, PmiDefinition, PmiTarget, Presentation, PresentationForm,
};
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FiniteVector;
use cadmpeg_ir::CadIr;

use super::Writer;
use crate::geometry;
use crate::loss::StepLossCode;
use crate::options::StepSchema;
use crate::writer::{refs, string, Ref};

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
        for annotation in &ir.model.pmi {
            if let PmiDefinition::Presentation(presentation) = &annotation.definition {
                if refusal(presentation).is_none() {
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

/// Why `presentation` has no place in a draughting model of the part.
fn refusal(presentation: &Presentation) -> Option<&'static str> {
    match presentation.placement {
        Some(Placement::Drawing { .. }) => Some("a presentation is placed on a drawing"),
        Some(Placement::Annotation { .. }) => {
            Some("a presentation is placed on another annotation")
        }
        Some(Placement::Plane { .. } | Placement::Point(_)) | None => None,
    }
}

/// A presentation as it is written, and what it depicts.
struct Unit {
    item: Ref,
    definitions: Vec<Ref>,
}

/// One draughting model and its associations.
#[derive(Default)]
struct Model {
    items: Vec<Ref>,
    links: Vec<(Ref, Ref)>,
}

impl<'a> Writer<'_, 'a> {
    pub(super) fn presentations(&mut self, annotations: &'a [PmiAnnotation]) {
        let mut meshes = HashMap::<&str, Vec<Ref>>::new();
        for mesh in &self.b.ir.model.tessellations {
            if let Meshed::Presentation { presentation } = &mesh.of {
                if let Some(item) = self.b.mesh_step_refs.get(mesh.id.as_str()) {
                    meshes.entry(presentation.as_str()).or_default().push(*item);
                }
            }
        }
        let mut first = Model::default();
        let mut units = Vec::new();
        let mut hidden = Vec::new();
        for annotation in annotations {
            let PmiDefinition::Presentation(presentation) = &annotation.definition else {
                continue;
            };
            if let Some(why) = refusal(presentation) {
                self.charges.not_written(annotation, why);
                continue;
            }
            let meshes = meshes.remove(annotation.id.as_str()).unwrap_or_default();
            let Some(item) = self.drawn(annotation, presentation, &meshes, &mut first) else {
                let why = "a presentation draws nothing that has a place in the file";
                self.charges.not_written(annotation, why);
                continue;
            };
            first.items.push(item);
            if annotation.visible == Some(false) {
                hidden.push(item);
            }
            self.records.insert(annotation.id.as_str(), item);
            let definitions = self.definitions(annotation, presentation);
            units.push(Unit { item, definitions });
        }
        self.models(first, &units);
        self.hide(&hidden);
    }

    /// Draws `presentation` and returns its callout or its one occurrence.
    fn drawn(
        &mut self,
        annotation: &'a PmiAnnotation,
        presentation: &'a Presentation,
        meshes: &[Ref],
        model: &mut Model,
    ) -> Option<Ref> {
        let plane = match &presentation.placement {
            Some(Placement::Plane { plane, at }) => Some((plane, *at)),
            _ => None,
        };
        let frame = plane.filter(|(plane, _)| plane.proper_rigid_frame().is_some());
        let literal = match &presentation.text {
            Some(text) => {
                let literal = self.literal(presentation, text, frame);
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
                frame.and_then(|(plane, _)| self.leader(plane, path))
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
        self.place(annotation, presentation, literal.is_some(), item, model);
        Some(item)
    }

    /// Lists `item` in the annotation plane of its presentation. A text with no
    /// point in the plane states the plane by its own placement.
    fn place(
        &mut self,
        annotation: &'a PmiAnnotation,
        presentation: &Presentation,
        text: bool,
        item: Ref,
        model: &mut Model,
    ) {
        let Some(placement) = &presentation.placement else {
            return;
        };
        let Placement::Plane { plane, at } = placement else {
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
        if text && at.is_none() {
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
                model.items.push(plane);
            }
            None => self
                .charges
                .reduced(annotation, "its plane, whose axes are not rigid"),
        }
    }

    /// The text literal, where the document places it.
    fn literal(
        &mut self,
        presentation: &Presentation,
        text: &str,
        frame: Option<(&Transform, Option<FiniteVector<2>>)>,
    ) -> Option<Ref> {
        let placement = match (&presentation.placement, frame) {
            (Some(Placement::Point(point)), _) => {
                let point = geometry::point(&mut self.b.emitter, point.get());
                self.b
                    .emitter
                    .emit("AXIS2_PLACEMENT_3D", &format!("'',{point},$,$"))
            }
            (_, Some((plane, at))) => {
                let mut rows = plane.affine_rows();
                if let Some(at) = at {
                    let [x, y, z] = in_space(plane, &at);
                    for (row, value) in rows.iter_mut().zip([x, y, z]) {
                        row[3] = value;
                    }
                }
                self.placement("", &Transform::affine(rows)?)?
            }
            _ => return None,
        };
        let family = presentation
            .text_style
            .as_ref()
            .and_then(|style| style.font_family.as_deref());
        let font = match family {
            Some(family) => {
                let source = self
                    .b
                    .emitter
                    .emit_interned("EXTERNAL_SOURCE", "IDENTIFIER('')");
                self.b.emitter.emit_interned(
                    "EXTERNALLY_DEFINED_TEXT_FONT",
                    &format!("IDENTIFIER({}),{source}", string(family)),
                )
            }
            None => self.b.emitter.emit_interned("PRE_DEFINED_TEXT_FONT", "''"),
        };
        Some(self.b.emitter.emit(
            "TEXT_LITERAL",
            &format!("'',{},{placement},'',.RIGHT.,{font}", string(text)),
        ))
    }

    fn strokes(&mut self, annotation: &'a PmiAnnotation, presentation: &Presentation) -> Vec<Ref> {
        let mut curves = Vec::new();
        for curve in &presentation.curves {
            let id = curve.as_str();
            let drawn = self.b.drawn_curve_refs.get(id);
            match drawn.or_else(|| self.b.curve_refs.get(id)).copied() {
                Some(curve) if curves.contains(&curve) => {}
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
                        && presentation
                            .semantics
                            .iter()
                            .any(|semantic| self.formatted.contains(semantic.as_str()))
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
        if !targets.is_empty() {
            let side = self.side(&targets);
            if !side.complete {
                self.charges
                    .reduced(annotation, "a target that has no item in the file");
            }
            if !side.parts.is_empty() {
                definitions.push(self.plain_aspect(&side));
            }
        }
        definitions
    }

    /// Writes the draughting models. ISO 10303-43
    /// `item_identified_representation_usage` UR1 and UR2 admit an item and a
    /// definition once in a model, so a repeat is in a further model.
    fn models(&mut self, first: Model, units: &[Unit]) {
        if first.items.is_empty() {
            return;
        }
        let mut models = vec![first];
        for unit in units {
            for definition in &unit.definitions {
                let free = models.iter_mut().find(|model| {
                    let mut links = model.links.iter();
                    !links.any(|(item, held)| *item == unit.item || held == definition)
                });
                if let Some(model) = free {
                    model.links.push((unit.item, *definition));
                } else {
                    models.push(Model {
                        items: Vec::new(),
                        links: vec![(unit.item, *definition)],
                    });
                }
            }
        }
        for (index, model) in models.into_iter().enumerate() {
            let name = match index {
                0 => String::new(),
                index => (index + 1).to_string(),
            };
            let mut items = model.items;
            for (item, _) in &model.links {
                if !items.contains(item) {
                    items.push(*item);
                }
            }
            let representation = self.b.emitter.emit(
                "DRAUGHTING_MODEL",
                &format!("{},{},{}", string(&name), refs(&items), self.context),
            );
            for (item, definition) in model.links {
                self.b.emitter.emit(
                    "DRAUGHTING_MODEL_ITEM_ASSOCIATION",
                    &format!("'','',{definition},{representation},{item}"),
                );
            }
        }
    }

    fn hide(&mut self, items: &[Ref]) {
        if items.is_empty() {
            return;
        }
        if self.b.schema.supports_visibility() {
            self.b.emitter.emit("INVISIBILITY", &refs(items));
        } else {
            let schema = self.b.schema.file_schema();
            self.b.loss(
                StepLossCode::HiddenPmiVisibilityUnsupported,
                format!(
                    "{} hidden PMI annotation visibility assignment(s) are unsupported by {schema}; this write target does not emit INVISIBILITY",
                    items.len()
                ),
            );
        }
    }
}

/// The point of `plane` with the coordinates `at`.
fn in_space(plane: &Transform, at: &FiniteVector<2>) -> [f64; 3] {
    let [u, v] = *at.as_raw();
    plane
        .affine_rows()
        .map(|row| row[0] * u + row[1] * v + row[3])
}
