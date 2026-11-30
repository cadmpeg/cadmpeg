// SPDX-License-Identifier: Apache-2.0
//! Semantic PMI and its presentations.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_ir::pmi::{
    DatumReference, DatumTargetForm, Movable, PmiAnnotation, PmiDefinition, PmiQuantity, PmiValue,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::NonzeroVector;
use cadmpeg_ir::validate::PmiContexts;
use cadmpeg_ir::CadIr;

use super::Builder;
use crate::geometry;
use crate::loss::StepLossCode;
use crate::writer::{refs, string, Emitter, Ref};

mod aspects;
mod dimensions;
mod measures;
mod presentations;
mod tolerances;

use aspects::{Aspects, Side};
use dimensions::general_definitions;
pub(super) use presentations::Drawn;

const SHAPE_ASPECT: &str = "SHAPE_ASPECT";
const DATUM_FEATURE: &str = "DATUM_FEATURE";

/// The annotations that the writer drops or reduces, by what is lost.
#[derive(Default)]
struct Charges<'a> {
    not_written: BTreeMap<&'static str, BTreeSet<&'a str>>,
    reduced: BTreeMap<&'static str, BTreeSet<&'a str>>,
    assumed_kinds: usize,
}

impl<'a> Charges<'a> {
    fn not_written(&mut self, annotation: &'a PmiAnnotation, why: &'static str) {
        let ids = self.not_written.entry(why).or_default();
        ids.insert(annotation.id.as_str());
    }

    fn reduced(&mut self, annotation: &'a PmiAnnotation, what: &'static str) {
        let ids = self.reduced.entry(what).or_default();
        ids.insert(annotation.id.as_str());
    }
}

/// The annotations of a document as they are written.
struct Writer<'b, 'a> {
    b: &'b mut Builder<'a>,
    context: Ref,
    contexts: PmiContexts<'a>,
    aspects: Aspects,
    charges: Charges<'a>,
    /// The record of each written annotation.
    records: HashMap<&'a str, Ref>,
    /// The value format of each dimension that one presentation states.
    formats: HashMap<&'a str, String>,
    formatted: HashSet<&'a str>,
    /// The shape of which each written datum is an aspect.
    datum_shapes: HashMap<Ref, Ref>,
}

impl Builder<'_> {
    pub(super) fn emit_pmi(&mut self, context: Ref) {
        let ir = self.ir;
        let count = ir.model.pmi.len();
        if count == 0 {
            return;
        }
        if !self.schema.supports_semantic_pmi() {
            let schema = self.schema.file_schema();
            self.loss(
                StepLossCode::PmiAnnotationNotWritten,
                format!(
                    "{count} PMI annotation(s) were not written to STEP; {schema} does not carry semantic PMI, which requires an AP242 edition target"
                ),
            );
            return;
        }
        let Some(shape) = self.default_product_definition_shape else {
            self.loss(
                StepLossCode::PmiAnnotationNotWritten,
                format!("{count} PMI annotation(s) were not written to STEP: no product definition was written"),
            );
            return;
        };
        let mut writer = Writer {
            b: self,
            context,
            contexts: PmiContexts::new(ir),
            aspects: Aspects::new(shape),
            charges: Charges::default(),
            records: HashMap::new(),
            formats: HashMap::new(),
            formatted: HashSet::new(),
            datum_shapes: HashMap::new(),
        };
        writer.annotations(ir);
        writer.usages();
        let Writer {
            charges, records, ..
        } = writer;
        for (id, reference) in records {
            self.pmi_step_refs.insert(id.to_owned(), reference);
        }
        self.charge_pmi(&charges);
    }

    fn charge_pmi(&mut self, charges: &Charges<'_>) {
        let groups = [
            (&charges.not_written, StepLossCode::PmiAnnotationNotWritten),
            (&charges.reduced, StepLossCode::PmiAnnotationReduced),
        ];
        for (group, code) in groups {
            for (what, ids) in group {
                let verb = match code {
                    StepLossCode::PmiAnnotationReduced => "were written to STEP without",
                    _ => "were not written to STEP:",
                };
                let first = ids.first().copied().unwrap_or_default();
                self.loss(
                    code,
                    format!(
                        "{} PMI annotation(s) {verb} {what} (the first is '{first}')",
                        ids.len()
                    ),
                );
            }
        }
        let assumed = charges.assumed_kinds;
        if assumed > 0 {
            self.loss(
                StepLossCode::PmiDimensionKindAssumed,
                format!(
                    "{assumed} PMI dimension(s) were written under an assumed or restated characteristic"
                ),
            );
        }
    }
}

impl<'a> Writer<'_, 'a> {
    fn annotations(&mut self, ir: &'a CadIr) {
        let all = &ir.model.pmi;
        for annotation in all {
            if let PmiDefinition::Datum { identification } = &annotation.definition {
                let identification = identification.as_ref().map_or("", |text| text.as_str());
                self.datum(annotation, identification);
            }
        }
        for annotation in all {
            if matches!(annotation.definition, PmiDefinition::DatumTarget { .. }) {
                self.datum_target(annotation);
            }
        }
        for annotation in all {
            if let PmiDefinition::DatumSystem { references } = &annotation.definition {
                self.datum_system(annotation, references.as_slice());
            }
        }
        self.plan_formats(all);
        let general = general_definitions(ir);
        for annotation in all {
            if let PmiDefinition::Dimension(dimension) = &annotation.definition {
                self.dimension(annotation, dimension, &general);
            }
        }
        for annotation in all {
            if matches!(
                annotation.definition,
                PmiDefinition::GeometricTolerance { .. }
            ) {
                self.tolerance(annotation);
            }
        }
        for annotation in all {
            self.composite(annotation);
        }
        self.presentations(all);
        for annotation in all {
            if !self.records.contains_key(annotation.id.as_str()) {
                continue;
            }
            if annotation.unstated.is_some() {
                self.charges.reduced(
                    annotation,
                    "the mark that its source states more than it does",
                );
            }
            let presented = matches!(annotation.definition, PmiDefinition::Presentation(_));
            if annotation.visible.is_some() && !presented {
                self.charges
                    .reduced(annotation, "the visibility of a semantic annotation");
            }
        }
    }

    fn name(annotation: &PmiAnnotation) -> &str {
        annotation.name.as_deref().unwrap_or("")
    }

    /// The aspect of the targets of `annotation`, which is charged where it
    /// does not identify all of them.
    fn target_aspect(&mut self, annotation: &'a PmiAnnotation) -> Ref {
        let side = self.side(&annotation.targets);
        self.charge_side(annotation, &side);
        self.semantic_aspect(&side)
    }

    fn charge_side(&mut self, annotation: &'a PmiAnnotation, side: &Side) {
        if annotation.targets.is_empty() {
            self.charges.reduced(
                annotation,
                "a target; a shape aspect with no item stands for it",
            );
        } else if !side.complete {
            self.charges
                .reduced(annotation, "a target that has no item in the file");
        }
    }

    fn datum(&mut self, annotation: &'a PmiAnnotation, identification: &str) {
        let side = self.side(&annotation.targets);
        let datum = self.b.emitter.emit(
            "DATUM",
            &format!(
                "{},$,{},.F.,{}",
                string(Self::name(annotation)),
                side.shape,
                string(identification)
            ),
        );
        self.records.insert(annotation.id.as_str(), datum);
        self.datum_shapes.insert(datum, side.shape);
        if !side.complete {
            self.charges
                .reduced(annotation, "a target that has no item in the file");
        }
        if !side.parts.is_empty() {
            let feature = self.new_aspect(DATUM_FEATURE, &side);
            self.relate(feature, datum);
        }
    }

    fn relate(&mut self, relating: Ref, related: Ref) {
        self.b.emitter.emit(
            "SHAPE_ASPECT_RELATIONSHIP",
            &format!("'','',{relating},{related}"),
        );
    }

    fn datum_target(&mut self, annotation: &'a PmiAnnotation) {
        let PmiDefinition::DatumTarget {
            form,
            identification,
            datum,
            placement,
            movable,
            basis,
        } = &annotation.definition
        else {
            return;
        };
        let shape = self
            .contexts
            .of_datum_target(annotation)
            .and_then(|definition| self.b.definition_shapes.get(definition).copied());
        let side = match shape {
            Some(shape) => self.side_of_shape(&annotation.targets, shape),
            None => self.side(&annotation.targets),
        };
        let parameters =
            self.datum_target_parameters(form.as_ref(), placement.as_ref(), movable.as_ref());
        if placement.is_some_and(|placement| placement.proper_rigid_frame().is_none()) {
            self.charges
                .reduced(annotation, "its placement, whose axes are not rigid");
        }
        if movable.is_some_and(|movable| movable.direction.is_none()) {
            self.charges.reduced(
                annotation,
                "the fact that a datum target moves, which has no direction",
            );
        }
        let placed = !parameters.is_empty() && form.as_ref().is_some_and(is_placed_form);
        let target = self.b.emitter.emit(
            if placed {
                "PLACED_DATUM_TARGET_FEATURE"
            } else {
                "DATUM_TARGET"
            },
            &format!(
                "{},{},{},.T.,{}",
                string(Self::name(annotation)),
                form.as_ref()
                    .map_or_else(|| "$".to_owned(), |form| string(form_text(form))),
                side.shape,
                string(identification.as_ref().map_or("", |text| text.as_str()))
            ),
        );
        self.records.insert(annotation.id.as_str(), target);
        if !side.complete {
            self.charges
                .reduced(annotation, "a target that has no item in the file");
        }
        if !side.parts.is_empty() {
            let feature = self.semantic_aspect(&side);
            self.b.emitter.emit(
                "FEATURE_FOR_DATUM_TARGET_RELATIONSHIP",
                &format!("'','',{feature},{target}"),
            );
        }
        let region = self.side(basis);
        let items = region.items();
        if !basis.is_empty() && (items.is_none() || !region.complete) {
            self.charges
                .reduced(annotation, "the geometry that gives its region");
        }
        if let Some(items) = items {
            self.aspects.usage(target, items);
        }
        if let Some(datum) = datum {
            match self.records.get(datum.as_str()).copied() {
                Some(datum) => self.relate(target, datum),
                None => self.charges.reduced(annotation, "its datum"),
            }
        }
        if !parameters.is_empty() {
            let property = self
                .b
                .emitter
                .emit("PROPERTY_DEFINITION", &format!("'','',{target}"));
            let representation = self.b.emitter.emit(
                "SHAPE_REPRESENTATION_WITH_PARAMETERS",
                &format!("'',{},{}", refs(&parameters), self.context),
            );
            self.b.emitter.emit(
                "SHAPE_DEFINITION_REPRESENTATION",
                &format!("{property},{representation}"),
            );
        }
    }

    fn datum_target_parameters(
        &mut self,
        form: Option<&DatumTargetForm>,
        placement: Option<&Transform>,
        movable: Option<&Movable>,
    ) -> Vec<Ref> {
        let placement = placement.and_then(|placement| self.placement("orientation", placement));
        let mut items = placement.into_iter().collect::<Vec<_>>();
        let sizes = match form {
            Some(DatumTargetForm::Line { length }) => [("target length", *length), ("", None)],
            Some(DatumTargetForm::Rectangle { length, width }) => {
                [("target length", *length), ("target width", *width)]
            }
            Some(
                DatumTargetForm::Circle { diameter } | DatumTargetForm::CircularCurve { diameter },
            ) => [("target diameter", *diameter), ("", None)],
            _ => [("", None); 2],
        };
        for (name, size) in sizes {
            let size = size.and_then(|size| PmiValue::new(size.get(), PmiQuantity::Length));
            if let Some(size) = size {
                items.push(self.b.emit_pmi_measure_item(size, name, &[]));
            }
        }
        if let Some(direction) = movable.and_then(|movable| movable.direction) {
            items.push(self.direction("movable direction", &direction));
        }
        items
    }

    /// A named `AXIS2_PLACEMENT_3D`. A transform that is not rigid has none.
    fn placement(&mut self, name: &str, transform: &Transform) -> Option<Ref> {
        let frame = transform.proper_rigid_frame()?;
        let rows = transform.rows();
        let origin = cadmpeg_ir::math::Point3::new(rows[0][3], rows[1][3], rows[2][3]);
        let emitter = &mut self.b.emitter;
        let origin = geometry::point(emitter, origin);
        let axis = geometry::direction(emitter, (*frame.axis()).into());
        let reference = geometry::direction(emitter, (*frame.reference()).into());
        Some(emitter.emit(
            "AXIS2_PLACEMENT_3D",
            &format!("{},{origin},{axis},{reference}", string(name)),
        ))
    }

    fn direction(&mut self, name: &str, direction: &NonzeroVector<3>) -> Ref {
        let [x, y, z] = *direction.as_raw();
        self.b.emitter.emit(
            "DIRECTION",
            &format!(
                "{},({},{},{})",
                string(name),
                Emitter::real(x),
                Emitter::real(y),
                Emitter::real(z)
            ),
        )
    }

    fn datum_system(&mut self, annotation: &'a PmiAnnotation, references: &'a [DatumReference]) {
        let mut compartments = BTreeMap::<u32, Vec<_>>::new();
        for reference in references {
            let datum = self.records.get(reference.datum.as_str()).copied();
            let Some(datum) = datum else {
                let why = "a datum system names a datum that was not written";
                return self.charges.not_written(annotation, why);
            };
            let Some(modifiers) = measures::DatumModifier::all(&reference.modifiers) else {
                let why = "STEP has no name for a modifier of a datum reference";
                return self.charges.not_written(annotation, why);
            };
            let group = compartments.entry(reference.precedence.get()).or_default();
            group.push((datum, modifiers, reference.common_group.is_some()));
        }
        if compartments.is_empty() {
            let why = "a datum system has no datum reference";
            return self.charges.not_written(annotation, why);
        }
        if compartments
            .keys()
            .copied()
            .zip(1..)
            .any(|(precedence, position)| precedence != position)
        {
            self.charges
                .reduced(annotation, "the precedences of its compartments");
        }
        let first = compartments.values().flatten().next();
        let shape = first.and_then(|(datum, ..)| self.datum_shapes.get(datum).copied());
        let shape = shape.unwrap_or(self.aspects.default_shape);
        let mut constituents = Vec::new();
        for members in compartments.into_values() {
            let common = members.iter().any(|(.., common)| *common);
            let mut elements = Vec::new();
            for (datum, modifiers, _) in members {
                let modifiers = self.b.emit_datum_modifiers(&modifiers);
                elements.push((datum, modifiers));
            }
            let (base, modifiers) = match &elements[..] {
                [(datum, modifiers)] if !common => (datum.to_string(), modifiers.clone()),
                _ => {
                    let members = elements.iter().map(|(datum, modifiers)| {
                        self.b.emitter.emit(
                            "DATUM_REFERENCE_ELEMENT",
                            &format!("'',$,{shape},.F.,{datum},{modifiers}"),
                        )
                    });
                    let members = members.collect::<Vec<_>>();
                    (
                        format!("COMMON_DATUM_LIST({})", refs(&members)),
                        "$".to_owned(),
                    )
                }
            };
            constituents.push(self.b.emitter.emit(
                "DATUM_REFERENCE_COMPARTMENT",
                &format!("'',$,{shape},.F.,{base},{modifiers}"),
            ));
        }
        let system = self.b.emitter.emit(
            "DATUM_SYSTEM",
            &format!(
                "{},'',{shape},.F.,{}",
                string(Self::name(annotation)),
                refs(&constituents)
            ),
        );
        self.records.insert(annotation.id.as_str(), system);
        if !annotation.targets.is_empty() {
            self.charges
                .reduced(annotation, "the targets of a datum system");
        }
    }
}

/// Whether a `placed_datum_target_feature` can state the size of `form`.
fn is_placed_form(form: &DatumTargetForm) -> bool {
    match form {
        DatumTargetForm::Point
        | DatumTargetForm::Line { .. }
        | DatumTargetForm::Rectangle { .. }
        | DatumTargetForm::Circle { .. }
        | DatumTargetForm::CircularCurve { .. } => true,
        DatumTargetForm::Area | DatumTargetForm::Curve | DatumTargetForm::Other(_) => false,
    }
}

fn form_text(form: &DatumTargetForm) -> &str {
    match form {
        DatumTargetForm::Point => "point",
        DatumTargetForm::Line { .. } => "line",
        DatumTargetForm::Rectangle { .. } => "rectangle",
        DatumTargetForm::Circle { .. } => "circle",
        DatumTargetForm::CircularCurve { .. } => "circular curve",
        DatumTargetForm::Area => "area",
        DatumTargetForm::Curve => "curve",
        DatumTargetForm::Other(text) => text.as_str(),
    }
}
