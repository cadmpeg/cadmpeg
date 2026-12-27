// SPDX-License-Identifier: Apache-2.0
//! Semantic PMI and its presentations.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_check::validate::PmiContexts;
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::pmi::{
    DatumReference, DatumTargetForm, Movable, PmiAnnotation, PmiDefinition, PmiQuantity, PmiValue,
};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::NonzeroVector;
use cadmpeg_ir::CadIr;

use super::drawing::{Placement as DrawingPlacement, Plan};
use super::Builder;
use crate::geometry;
use crate::loss::StepLossCode;
use crate::pmi_words;
use crate::writer::{refs, string, Emitter, Ref};

mod aspects;
mod dimensions;
mod measures;
mod notes;
mod presentations;
mod tolerances;

use aspects::{Aspects, Side};
pub(super) use presentations::{literal, occurrence, Drawn};

const SHAPE_ASPECT: &str = "SHAPE_ASPECT";
const DATUM_FEATURE: &str = "DATUM_FEATURE";

#[derive(Default)]
struct Charges<'a> {
    not_written: BTreeMap<&'static str, BTreeSet<&'a str>>,
    reduced: BTreeMap<&'static str, BTreeSet<&'a str>>,
    restated: BTreeMap<&'static str, BTreeSet<&'a str>>,
    assumed_kinds: BTreeSet<&'a str>,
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

    fn fit_restated(&mut self, annotation: &'a PmiAnnotation, why: &'static str) {
        let ids = self.restated.entry(why).or_default();
        ids.insert(annotation.id.as_str());
    }
}

pub(super) fn listed<'i>(ids: impl IntoIterator<Item = &'i str>) -> String {
    ids.into_iter().collect::<Vec<_>>().join(", ")
}

enum ValueFormat<'a> {
    Text(&'a str),
    Number { decimals: u8, trimmed: bool },
}

struct Writer<'b, 'a> {
    b: &'b mut Builder<'a>,
    context: Ref,
    contexts: PmiContexts<'a>,
    aspects: Aspects,
    charges: Charges<'a>,
    records: HashMap<&'a str, Ref>,
    shapes: HashMap<&'a str, Ref>,
    options: HashSet<(&'a str, &'static str)>,
    formats: HashMap<&'a str, ValueFormat<'a>>,
    formatted: HashMap<&'a str, String>,
    surfaces: HashMap<&'a str, Vec<FaceId>>,
    /// The parameters that a nominal can bind.
    parameters: HashMap<&'a str, &'a DesignParameter>,
    assumed: HashSet<&'a str>,
    systems: HashSet<(Ref, String)>,
    text_property: Option<Ref>,
    drawn: Vec<DrawingPlacement<'a>>,
}

impl<'a> Builder<'a> {
    pub(super) fn emit_pmi(
        &mut self,
        context: Ref,
        drawings: &Plan<'a>,
    ) -> Vec<DrawingPlacement<'a>> {
        let ir = self.ir;
        let count = ir.model.pmi.len();
        if count == 0 {
            return Vec::new();
        }
        let all = || ir.model.pmi.iter().map(|annotation| annotation.id.as_str());
        if !self.schema.supports_semantic_pmi() {
            let schema = self.schema.file_schema();
            let (notes, others) = ir.model.pmi.iter().partition::<Vec<_>, _>(|annotation| {
                matches!(annotation.definition, PmiDefinition::Note { .. })
            });
            if !others.is_empty() {
                self.loss(
                    StepLossCode::PmiAnnotationNotWritten,
                    format!(
                        "{} PMI annotation(s) were not written to STEP; {schema} does not carry semantic PMI, which requires an AP242 edition target: {}",
                        others.len(),
                        listed(others.iter().map(|annotation| annotation.id.as_str()))
                    ),
                );
            }
            for note in notes {
                self.loss(
                    StepLossCode::PmiAnnotationNotWritten,
                    format!(
                        "the note {} was not written to STEP; {schema} does not carry semantic text, which requires an AP242 edition target",
                        note.id
                    ),
                );
            }
            return Vec::new();
        }
        let Some(shape) = self.default_product_definition_shape else {
            self.loss(
                StepLossCode::PmiAnnotationNotWritten,
                format!(
                    "{count} PMI annotation(s) were not written to STEP: no product definition was written: {}",
                    listed(all())
                ),
            );
            return Vec::new();
        };
        let written = ir
            .model
            .product_definitions
            .iter()
            .filter_map(|definition| {
                let shape = self.definition_shapes.get(definition.id.as_str())?;
                Some((definition, *shape))
            });
        let mut whole = written
            .clone()
            .filter(|(definition, _)| !definition.bodies.is_empty());
        let only = whole.next().filter(|_| whole.next().is_none());
        let mut written = written;
        let root = written.find(|(definition, _)| definition.is_root());
        let assumed = only.or(root).map_or(shape, |(_, shape)| shape);
        let mut surfaces = HashMap::<_, Vec<_>>::new();
        for face in &ir.geometry.faces {
            let faces = surfaces.entry(face.surface.as_str()).or_default();
            faces.push(face.id.clone());
        }
        let parameters = ir.design.parameters.iter();
        let parameters = parameters
            .map(|parameter| (parameter.id.as_str(), parameter))
            .collect();
        let mut writer = Writer {
            b: self,
            context,
            contexts: PmiContexts::new(ir),
            aspects: Aspects::new(assumed),
            charges: Charges::default(),
            records: HashMap::new(),
            shapes: HashMap::new(),
            options: HashSet::new(),
            formats: HashMap::new(),
            formatted: HashMap::new(),
            surfaces,
            parameters,
            assumed: HashSet::new(),
            systems: HashSet::new(),
            text_property: None,
            drawn: Vec::new(),
        };
        writer.annotations(ir, drawings);
        writer.usages();
        let Writer {
            charges,
            records,
            drawn,
            ..
        } = writer;
        for (id, reference) in records {
            self.pmi_step_refs.insert(id.to_owned(), reference);
        }
        self.charge_pmi(&charges);
        drawn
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
                    _ => "were not written to STEP;",
                };
                self.loss(
                    code,
                    format!(
                        "{} PMI annotation(s) {verb} {what}: {}",
                        ids.len(),
                        listed(ids.iter().copied())
                    ),
                );
            }
        }
        for (why, ids) in &charges.restated {
            let restated = cadmpeg_ir::codec::write::fit_restated("STEP", why, ids.iter().copied());
            self.losses.extend(restated);
        }
        let assumed = &charges.assumed_kinds;
        if !assumed.is_empty() {
            self.loss(
                StepLossCode::PmiDimensionKindAssumed,
                format!(
                    "{} PMI dimension(s) were written under an assumed or restated characteristic: {}",
                    assumed.len(),
                    listed(assumed.iter().copied())
                ),
            );
        }
    }
}

impl<'a> Writer<'_, 'a> {
    fn annotations(&mut self, ir: &'a CadIr, drawings: &Plan<'a>) {
        let all = &ir.model.pmi;
        let mut established = HashMap::<&str, Vec<&PmiAnnotation>>::new();
        for annotation in all {
            if let PmiDefinition::DatumTarget {
                datum: Some(datum), ..
            } = &annotation.definition
            {
                established
                    .entry(datum.as_str())
                    .or_default()
                    .push(annotation);
            }
        }
        for annotation in all {
            if let PmiDefinition::Datum { identification } = &annotation.definition {
                let identification = identification.as_ref().map_or("", |text| text.as_str());
                let established = established.remove(annotation.id.as_str());
                self.datum(annotation, identification, established.unwrap_or_default());
            }
        }
        for annotation in all {
            if matches!(annotation.definition, PmiDefinition::DatumTarget { .. }) {
                self.datum_target(annotation);
            }
        }
        for annotation in all {
            if let PmiDefinition::DatumSystem { references } = &annotation.definition {
                self.datum_system(annotation, references);
            }
        }
        self.plan_formats(all);
        for annotation in all {
            if let PmiDefinition::Dimension(dimension) = &annotation.definition {
                self.dimension(annotation, dimension);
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
        for annotation in all {
            if let PmiDefinition::Note { text } = &annotation.definition {
                self.semantic_text(annotation, text);
            }
        }
        self.presentations(all, drawings);
        for annotation in all {
            let id = annotation.id.as_str();
            if !self.records.contains_key(id) {
                continue;
            }
            if self.assumed.contains(id) {
                self.charges.reduced(
                    annotation,
                    "the product definition that it is of, which the document does not state",
                );
            }
            let mut options = annotation.native_options.keys();
            if !options.all(|name| self.options.contains(&(id, name.as_str()))) {
                self.charges
                    .reduced(annotation, "a native value of its source");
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

    fn record(&mut self, annotation: &'a PmiAnnotation, record: Ref, shape: Ref) {
        self.records.insert(annotation.id.as_str(), record);
        self.shapes.insert(annotation.id.as_str(), shape);
    }

    fn target_aspect(&mut self, annotation: &'a PmiAnnotation, side: &Side) -> Ref {
        self.charge_side(annotation, side);
        self.semantic_aspect(side)
    }

    fn charge_side(&mut self, annotation: &'a PmiAnnotation, side: &Side) {
        if annotation.targets.is_empty() {
            self.charges.reduced(
                annotation,
                "a target; a shape aspect with no item stands for it",
            );
        }
        self.charge_lost(annotation, side);
    }

    fn charge_lost(&mut self, annotation: &'a PmiAnnotation, side: &Side) {
        if !side.complete {
            self.charges
                .reduced(annotation, "a target that has no item in the file");
        }
        if side.named() {
            self.charges
                .reduced(annotation, "the item of a target that only its name states");
        }
    }

    fn datum(
        &mut self,
        annotation: &'a PmiAnnotation,
        identification: &str,
        established: Vec<&'a PmiAnnotation>,
    ) {
        let targets = &annotation.targets;
        let established = established.into_iter().flat_map(|target| &target.targets);
        let shape = if targets
            .iter()
            .any(|target| self.definition(target).is_some())
        {
            self.owner(annotation, targets)
        } else {
            self.owner(annotation, established)
        };
        let shape = match shape {
            Ok(shape) => shape,
            Err(why) => return self.charges.not_written(annotation, why),
        };
        let side = self.side_of_shape(targets, shape);
        let datum = self.b.emitter.emit(
            "DATUM",
            &format!(
                "{},$,{shape},.F.,{}",
                string(Self::name(annotation)),
                string(identification)
            ),
        );
        self.record(annotation, datum, shape);
        self.charge_lost(annotation, &side);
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
        let of_datum = datum
            .as_ref()
            .and_then(|datum| self.shapes.get(datum.as_str()).copied());
        let shape = match (self.named_owner(&annotation.targets), of_datum) {
            (Ok(None), Some(shape)) => Ok(shape),
            _ => self.owner(annotation, &annotation.targets),
        };
        let shape = match shape {
            Ok(shape) => shape,
            Err(why) => return self.charges.not_written(annotation, why),
        };
        let side = self.side_of_shape(&annotation.targets, shape);
        let placement = placement.as_ref().and_then(|placement| {
            let written = self.placement("orientation", placement);
            if written.is_none() {
                self.charges
                    .reduced(annotation, "its placement, whose axes are not rigid");
            }
            written
        });
        if movable.is_some_and(|movable| movable.direction.is_none()) {
            self.charges.reduced(
                annotation,
                "the fact that a datum target moves, which has no direction",
            );
        }
        let sizes = form.as_ref().and_then(form_sizes);
        let placed = placement.is_some()
            && sizes
                .as_ref()
                .is_some_and(|sizes| sizes.iter().all(|(_, size)| size.is_some()));
        let sizes = sizes.unwrap_or_default();
        let parameters = self.datum_target_parameters(placement, &sizes, movable.as_ref());
        if !placed && !parameters.is_empty() {
            self.charges.reduced(
                annotation,
                "the placed feature of its parameters, which needs an orientation and each size of a standard form",
            );
        }
        let description = form.as_ref().and_then(form_text);
        if form.is_some() && description.is_none() {
            self.charges.reduced(
                annotation,
                "the form of a datum target, which STEP has no name for",
            );
        }
        let target = self.b.emitter.emit(
            if placed {
                "PLACED_DATUM_TARGET_FEATURE"
            } else {
                "DATUM_TARGET"
            },
            &format!(
                "{},{},{shape},.T.,{}",
                string(Self::name(annotation)),
                description.map_or_else(|| "$".to_owned(), string),
                string(identification.as_ref().map_or("", |text| text.as_str()))
            ),
        );
        self.record(annotation, target, shape);
        self.charge_lost(annotation, &side);
        if !side.parts.is_empty() {
            let feature = self.semantic_aspect(&side);
            self.b.emitter.emit(
                "FEATURE_FOR_DATUM_TARGET_RELATIONSHIP",
                &format!("'','',{feature},{target}"),
            );
        }
        let region = self.side_of_shape(basis, shape);
        let items = region.items();
        if !basis.is_empty() && (items.is_none() || !region.complete) {
            self.charges
                .reduced(annotation, "the geometry that gives its region");
        }
        if let Some(items) = items {
            self.aspects.usage(shape, target, items);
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
        placement: Option<Ref>,
        sizes: &[(&'static str, Option<PmiValue>)],
        movable: Option<&Movable>,
    ) -> Vec<Ref> {
        let mut items = placement.into_iter().collect::<Vec<_>>();
        for (name, size) in sizes {
            if let Some(size) = size {
                items.push(self.b.emit_pmi_measure_item(*size, name, &[]));
            }
        }
        if let Some(direction) = movable.and_then(|movable| movable.direction) {
            items.push(self.direction("movable direction", &direction));
        }
        items
    }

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
            if !reference
                .modifiers
                .iter()
                .all(measures::states_datum_modifier)
            {
                let why = "STEP has no name for a modifier of a datum reference";
                return self.charges.not_written(annotation, why);
            }
            let group = compartments.entry(reference.precedence.get()).or_default();
            group.push((datum, reference.modifiers.as_slice()));
        }
        if compartments.is_empty() {
            let why = "a datum system has no datum reference";
            return self.charges.not_written(annotation, why);
        }
        if compartments.len() > 3 {
            let why = "a datum system has more than three compartments";
            return self.charges.not_written(annotation, why);
        }
        let mut shapes = references
            .iter()
            .filter_map(|reference| self.shapes.get(reference.datum.as_str()).copied());
        let shape = shapes.next().unwrap_or(self.aspects.default_shape);
        if shapes.any(|other| other != shape) {
            let why = "a datum system has datums of several product definitions";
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
        let mut constituents = Vec::new();
        for members in compartments.into_values() {
            let mut elements = Vec::new();
            for (datum, modifiers) in members {
                let modifiers = self.b.emit_datum_modifiers(modifiers);
                elements.push((datum, modifiers));
            }
            let (base, modifiers) = match &elements[..] {
                [(datum, modifiers)] => (datum.to_string(), modifiers.clone()),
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
        let name = self.system_name(annotation, shape);
        let system = self.b.emitter.emit(
            "DATUM_SYSTEM",
            &format!("{},'',{shape},.F.,{}", string(&name), refs(&constituents)),
        );
        self.record(annotation, system, shape);
        if !annotation.targets.is_empty() {
            self.charges
                .reduced(annotation, "the targets of a datum system");
        }
    }

    /// The name of a datum system, which ISO 10303-47 `datum_system` UR1 makes
    /// unique in `shape`.
    fn system_name(&mut self, annotation: &'a PmiAnnotation, shape: Ref) -> String {
        let own = Self::name(annotation);
        if self.systems.insert((shape, own.to_owned())) {
            return own.to_owned();
        }
        self.charges.reduced(
            annotation,
            "its name; the name of a datum system is unique in a product definition",
        );
        let mut number = self.systems.len() + 1;
        loop {
            let name = format!("{own} {number}").trim().to_owned();
            if self.systems.insert((shape, name.clone())) {
                return name;
            }
            number += 1;
        }
    }
}

fn form_sizes(form: &DatumTargetForm) -> Option<Vec<(&'static str, Option<PmiValue>)>> {
    let size = |size: &Option<PositiveLength>| {
        size.and_then(|size| PmiValue::new(size.get(), PmiQuantity::Length))
    };
    Some(match form {
        DatumTargetForm::Point => Vec::new(),
        DatumTargetForm::Line { length } => vec![("target length", size(length))],
        DatumTargetForm::Rectangle { length, width } => vec![
            ("target length", size(length)),
            ("target width", size(width)),
        ],
        DatumTargetForm::Circle { diameter } | DatumTargetForm::CircularCurve { diameter } => {
            vec![("target diameter", size(diameter))]
        }
        DatumTargetForm::Area | DatumTargetForm::Curve | DatumTargetForm::Native(_) => return None,
    })
}

fn form_text(form: &DatumTargetForm) -> Option<&str> {
    match form {
        DatumTargetForm::Native(name) => pmi_words::free_text(name, pmi_words::is_target_form),
        form => pmi_words::target_form_name(form),
    }
}
