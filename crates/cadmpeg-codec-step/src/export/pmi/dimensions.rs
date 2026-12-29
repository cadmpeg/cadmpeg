// SPDX-License-Identifier: Apache-2.0
//! Dimensions and their characteristic representations.

use std::collections::HashMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::{
    DesignParameter, Deviations, FitDeviations, LimitSide, Tolerance,
};
use cadmpeg_ir::design::parameter::{FitStandard, FitZone, LimitsAndFits};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::pmi::display::NumberFormat;
use cadmpeg_ir::pmi::{
    AngleSelection, DimensionModifier, MeasuredAlong, MeasuredIn, PmiAnnotation, PmiDefinition,
    PmiDimension, PmiDimensionKind, PmiQuantity, PmiValue, PresentationForm,
};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::NonzeroVector;

use super::general_tolerance::{supports_general_tolerance_rule, GeneralScope};
use super::{ValueFormat, Writer, DATUM_FEATURE, SHAPE_ASPECT};
use crate::geometry;
use crate::pmi_words;
use crate::reader::pmi::dimensions::number_format;
use crate::reader::pmi::named_zone;
use crate::writer::{refs, string, Ref};

enum Ends {
    Size(Ref),
    Location(Ref, Ref),
}

enum GeneralEmission {
    None,
    Inherited { decimals: Option<u8> },
    Flattened(Deviations),
}

impl<'a> Writer<'_, 'a> {
    pub(super) fn dimension(&mut self, annotation: &'a PmiAnnotation, stated: &PmiDimension) {
        let dimension = &self.resolved(stated);
        let kind = &dimension.dimension;
        let quantity = dimension.quantity();
        if quantity == Some(PmiQuantity::Area) || matches!(kind, PmiDimensionKind::Area { .. }) {
            let why = "STEP has no entity for the dimension of an area";
            return self.charges.not_written(annotation, why);
        }
        if matches!(kind, PmiDimensionKind::Ordinate) {
            let why = "STEP has no entity for an ordinate dimension";
            return self.charges.not_written(annotation, why);
        }
        let why = match dimension.measured {
            Some(MeasuredIn::View(_)) => Some("a dimension measures a view of a drawing"),
            Some(MeasuredIn::Sheet(_)) => Some("a dimension measures a sheet"),
            Some(MeasuredIn::Model) | None => None,
        };
        if let Some(why) = why {
            return self.charges.not_written(annotation, why);
        }
        let follows = match kind {
            PmiDimensionKind::CurveLength { path } => path.as_slice(),
            _ => &[],
        };
        let Some(shape) =
            self.owner_or_report(annotation, annotation.targets.iter().chain(follows))
        else {
            return;
        };
        let ends = (|| {
            let path = (!follows.is_empty()).then(|| self.side_of_shape(follows, shape));
            if path.as_ref().is_some_and(|path| path.parts.is_empty()) {
                return Err(Some(
                    "the path that a length follows has no item in the file",
                ));
            }
            let ends = self.ends(annotation, dimension, shape, path.is_some())?;
            let path = path.map(|path| {
                if !path.complete {
                    self.charges
                        .reduced(annotation, "a part of the path that a length follows");
                }
                self.charge_named(annotation, &path);
                self.aspect(&path, &[DATUM_FEATURE, SHAPE_ASPECT])
            });
            Ok((shape, path, ends))
        })();
        let (shape, path, ends) = match ends {
            Ok(ends) => ends,
            Err(Some(why)) => return self.charges.not_written(annotation, why),
            Err(None) => return,
        };
        let is_location = matches!(ends, Ends::Location(..));
        let characteristic = self.characteristic(annotation, dimension, &ends, path);
        self.record(annotation, characteristic, shape);
        let counts = self.emitted_counts.entry(shape.0).or_default();
        if is_location {
            counts.locations += 1;
        } else {
            counts.sizes += 1;
        }
        self.dimensions.insert(
            annotation.id.as_str(),
            super::presentation_check::WrittenDimension {
                kind: dimension.dimension.clone(),
                nominal: dimension.literal_nominal(),
            },
        );
        let general = if matches!(dimension.tolerance, Some(Tolerance::General)) {
            self.resolve_general_tolerance(annotation, dimension, quantity)
        } else {
            GeneralEmission::None
        };
        let mark_general = matches!(general, GeneralEmission::Inherited { .. });
        let decimals_written = matches!(
            general,
            GeneralEmission::Inherited {
                decimals: Some(_),
                ..
            }
        );
        self.represent(
            annotation,
            dimension,
            characteristic,
            quantity,
            mark_general,
        );
        match general {
            GeneralEmission::Inherited {
                decimals: Some(decimals),
                ..
            } => {
                self.emit_dimension_decimals(characteristic, decimals);
            }
            GeneralEmission::Flattened(deviations) => {
                if let Some(quantity) = quantity {
                    self.emit_plus_minus_deviations(characteristic, &deviations, quantity);
                }
            }
            GeneralEmission::Inherited { decimals: None, .. } | GeneralEmission::None => {
                self.plus_minus(annotation, dimension, characteristic, quantity);
            }
        }
        let bound = stated.nominal.is_some() && stated.literal_nominal().is_none();
        let resolved = dimension.literal_nominal().is_some();
        let turned_fit = stated.tolerance.is_none()
            && matches!(&stated.nominal, Some(Dimension::Negated(id))
            if self.parameters.get(id.as_str()).is_some_and(|parameter| {
                matches!(parameter.tolerance, Some(Tolerance::Fit { .. }))
            }));
        let dropped = [
            (bound && !resolved, "a nominal that a parameter drives"),
            (
                bound && resolved,
                "the parameter that drives their nominal, whose value is written",
            ),
            (
                turned_fit,
                "the fit of a parameter whose negative drives a nominal",
            ),
            (
                dimension.decimals.is_some() && !decimals_written,
                "the number of decimals of a dimension",
            ),
            (
                matches!(
                    dimension.along,
                    Some(MeasuredAlong::SheetX | MeasuredAlong::SheetY)
                ),
                "the axis of the sheet that a dimension is measured along",
            ),
        ];
        for (dropped, what) in dropped {
            if dropped {
                self.charges.reduced(annotation, what);
            }
        }
    }

    /// `dimension` with the value and the tolerance of the parameter that its
    /// nominal binds, which a dimension does not restate. The numbers of a
    /// parameter with no quantity, or with one that the dimension does not
    /// measure, are not in the unit of the dimension.
    fn resolved(&self, dimension: &PmiDimension) -> PmiDimension {
        let mut resolved = dimension.clone();
        let (id, negated) = match &dimension.nominal {
            Some(Dimension::Parameter(id)) => (id, false),
            Some(Dimension::Negated(id)) => (id, true),
            Some(Dimension::Literal(_)) | None => return resolved,
        };
        let Some(parameter) = self.parameters.get(id.as_str()) else {
            return resolved;
        };
        let Some(quantity) = parameter_quantity(parameter) else {
            return resolved;
        };
        let measured = dimension.dimension.quantity();
        if measured.is_some_and(|measured| measured != quantity) {
            return resolved;
        }
        let bound = if negated {
            Dimension::<FiniteReal>::Negated(id.clone())
        } else {
            Dimension::<FiniteReal>::Parameter(id.clone())
        };
        if let Ok(Some(value)) = self.b.ir.dimension_value(&bound) {
            resolved.nominal = PmiValue::new(value.get(), quantity).map(Dimension::Literal);
        }
        if resolved.tolerance.is_none() {
            resolved.tolerance = match &parameter.tolerance {
                Some(tolerance) if negated => opposite(tolerance),
                tolerance => tolerance.clone(),
            };
        }
        resolved
    }

    fn ends(
        &mut self,
        annotation: &'a PmiAnnotation,
        dimension: &PmiDimension,
        shape: Ref,
        follows: bool,
    ) -> Result<Ends, Option<&'static str>> {
        let targets = &annotation.targets;
        let locates = matches!(
            dimension.dimension,
            PmiDimensionKind::Location
                | PmiDimensionKind::DirectedLocation
                | PmiDimensionKind::AngularLocation
        );
        let located = locates
            || matches!(
                dimension.dimension,
                PmiDimensionKind::Linear | PmiDimensionKind::Angular
            )
            || follows;
        let divided = dimension
            .first_side
            .and_then(|side| usize::try_from(side.get()).ok())
            .and_then(|side| targets.split_at_checked(side));
        if let Some((first_targets, second_targets)) = divided.filter(|_| located) {
            let first = self.side_of_shape(first_targets, shape);
            let second = self.side_of_shape(second_targets, shape);
            if first.parts.is_empty() {
                self.report_missing_side(annotation, "first", first_targets, shape);
                return Err(None);
            }
            if second.parts.is_empty() {
                self.report_missing_side(annotation, "second", second_targets, shape);
                return Err(None);
            }
            self.charge_side_targets(annotation, first_targets, &first);
            self.charge_side_targets(annotation, second_targets, &second);
            let first = self.aspect(&first, &[DATUM_FEATURE, SHAPE_ASPECT]);
            let mut other = self.aspect(&second, &[DATUM_FEATURE, SHAPE_ASPECT]);
            if other == first {
                other = self.new_aspect(SHAPE_ASPECT, &second);
            }
            return Ok(Ends::Location(first, other));
        }
        if locates {
            return Err(Some("a location does not state its sides"));
        }
        let side = self.side_of_shape(targets, shape);
        if side.parts.is_empty() && !targets.is_empty() {
            self.report_missing_targets(annotation, targets, shape);
            return Err(None);
        }
        if divided.is_some() {
            self.charges
                .reduced(annotation, "the division of its targets into sides");
        }
        Ok(Ends::Size(self.target_aspect(annotation, &side)))
    }

    fn characteristic(
        &mut self,
        annotation: &'a PmiAnnotation,
        dimension: &PmiDimension,
        ends: &Ends,
        path: Option<Ref>,
    ) -> Ref {
        let kind = &dimension.dimension;
        let entity = match kind {
            PmiDimensionKind::Native(name) if name.codec.as_str() == "step" => {
                pmi_words::free_text(name, |_| false)
            }
            _ => None,
        };
        let native = matches!(kind, PmiDimensionKind::Native(_));
        let angular =
            kind.is_angular() || native && dimension.quantity() == Some(PmiQuantity::Angle);
        let own = Self::name(annotation);
        let name = match (kind, ends) {
            (PmiDimensionKind::Diameter, _) => "diameter",
            (PmiDimensionKind::Radius, _) => "radius",
            (PmiDimensionKind::SphericalDiameter, _) => "spherical diameter",
            (PmiDimensionKind::SphericalRadius, _) => "spherical radius",
            (PmiDimensionKind::CurveLength { .. }, Ends::Size(_)) if path.is_none() => {
                "curve length"
            }
            (PmiDimensionKind::CurveLength { .. }, _) => own,
            (_, Ends::Size(_)) if !angular && is_size_category(own) => "",
            _ => own,
        };
        if !own.is_empty() && name != own {
            self.charges.reduced(
                annotation,
                "its name; the name of a size states its category",
            );
        }
        let selection = if angular {
            let selection = match dimension.angle_selection {
                Some(AngleSelection::Small) => "SMALL",
                Some(AngleSelection::Large) => "LARGE",
                Some(AngleSelection::Equal) => "EQUAL",
                None => {
                    self.charges.reduced(
                        annotation,
                        "a stated angle selection; STEP requires one and it is written as SMALL",
                    );
                    "SMALL"
                }
            };
            format!(",.{selection}.")
        } else {
            String::new()
        };
        let assumed = match kind {
            PmiDimensionKind::Linear | PmiDimensionKind::Angular | PmiDimensionKind::Extent => true,
            PmiDimensionKind::Native(_) => entity != Some("dimensional_size"),
            _ => false,
        };
        if assumed {
            self.charges
                .assumed(annotation, "or restated characteristic");
        }
        let name = string(name);
        let path = path.map(|path| format!(",{path}")).unwrap_or_default();
        match ends {
            Ends::Location(first, second) => {
                let entity = match kind {
                    PmiDimensionKind::DirectedLocation => "DIRECTED_DIMENSIONAL_LOCATION",
                    _ if angular => "ANGULAR_LOCATION",
                    _ if !path.is_empty() => "DIMENSIONAL_LOCATION_WITH_PATH",
                    _ => "DIMENSIONAL_LOCATION",
                };
                self.b.emitter.emit(
                    entity,
                    &format!("{name},$,{first},{second}{selection}{path}"),
                )
            }
            Ends::Size(aspect) => {
                let entity = match kind {
                    _ if angular => "ANGULAR_SIZE",
                    _ if !path.is_empty() => "DIMENSIONAL_SIZE_WITH_PATH",
                    _ => "DIMENSIONAL_SIZE",
                };
                self.b
                    .emitter
                    .emit(entity, &format!("{aspect},{name}{selection}{path}"))
            }
        }
    }

    fn resolve_general_tolerance(
        &mut self,
        annotation: &'a PmiAnnotation,
        dimension: &PmiDimension,
        quantity: Option<PmiQuantity>,
    ) -> GeneralEmission {
        let scope = self.general_scope(annotation, dimension);
        let (definition_id, definition_label) = match scope {
            GeneralScope::One(id) => (Some(id), Some(id.to_owned())),
            GeneralScope::Several(ids) => (None, Some(ids.join(", "))),
            GeneralScope::None => (None, None),
        };
        let rule = definition_id.and_then(|id| {
            let def = self
                .b
                .ir
                .model
                .product_definitions
                .iter()
                .find(|def| def.id.as_str() == id)?;
            let general = def.general_tolerance.as_ref()?;
            let shape = self.b.definition_shapes.get(id).copied()?;
            Some((id, shape, general))
        });
        let nominal = dimension.literal_nominal().map(|value| value.value.get());
        let resolved = rule.zip(quantity).and_then(|((id, shape, general), q)| {
            let dev =
                pmi_words::resolve_general_deviations(general, q, dimension.decimals, nominal)?;
            let decimals = if Self::uses_by_decimals(general, q) {
                dimension.decimals
            } else {
                None
            };
            Some((id, shape, general, dev, decimals))
        });
        if supports_general_tolerance_rule(self.b.schema) {
            if let Some((id, shape, general, _, decimals)) = resolved {
                self.emit_general_tolerance_for(id, shape, general);
                return GeneralEmission::Inherited { decimals };
            }
            let loss = cadmpeg_ir::codec::write::general_tolerance_dropped(
                "STEP",
                annotation.id.as_str(),
                definition_label.as_deref(),
            );
            self.b.losses.push(loss);
            return GeneralEmission::None;
        }
        // AP242 Edition 1 cannot carry part-scoped general-tolerance inheritance;
        // emit the resolved deviations explicitly when resolvable and always
        // report the loss of inheritance naming the dimension and definition.
        let loss = cadmpeg_ir::codec::write::general_tolerance_dropped(
            "STEP",
            annotation.id.as_str(),
            definition_label.as_deref(),
        );
        self.b.losses.push(loss);
        match resolved {
            Some((_, _, _, deviations, _)) => GeneralEmission::Flattened(deviations),
            None => GeneralEmission::None,
        }
    }

    fn emit_plus_minus_deviations(
        &mut self,
        characteristic: Ref,
        deviations: &Deviations,
        quantity: PmiQuantity,
    ) {
        let [first, second] = [deviations.lower, deviations.upper].map(|value| {
            self.b
                .emit_pmi_measure(PmiValue::from_parts(value, quantity))
        });
        let range = self
            .b
            .emitter
            .emit("TOLERANCE_VALUE", &format!("{first},{second}"));
        self.b
            .emitter
            .emit("PLUS_MINUS_TOLERANCE", &format!("{range},{characteristic}"));
    }

    fn represent(
        &mut self,
        annotation: &'a PmiAnnotation,
        dimension: &PmiDimension,
        characteristic: Ref,
        quantity: Option<PmiQuantity>,
        mark_general: bool,
    ) {
        let nominal = dimension.literal_nominal();
        let mut items = self.values(annotation, dimension, nominal);
        if matches!(dimension.tolerance, Some(Tolerance::Basic)) {
            items.push(self.note(pmi_words::THEORETICAL));
        }
        if mark_general {
            items.push(self.note(pmi_words::GENERAL_TOLERANCE));
        }
        if let Some(MeasuredAlong::Direction(direction)) = &dimension.along {
            items.extend(self.orientation(direction));
        }
        let mut notes = Vec::new();
        let mut principle = "";
        let toleranced = match dimension.tolerance {
            Some(Tolerance::Fit { .. }) => true,
            Some(Tolerance::Deviations(_)) => quantity.is_some(),
            Some(Tolerance::SingleLimit(_)) => nominal.is_some(),
            Some(Tolerance::Basic | Tolerance::General) | None => {
                let limit = |name| native_limit(annotation, name).is_some();
                nominal.is_none() && limit("step:lower_limit") && limit("step:upper_limit")
            }
        };
        for modifier in &dimension.modifiers {
            if !toleranced && pmi_words::is_theoretical_modifier(modifier) {
                self.charges.reduced(
                    annotation,
                    "the note theoretical beside a tolerance that the file does not hold",
                );
                continue;
            }
            let text = match modifier {
                DimensionModifier::Reference => {
                    items.push(self.note("auxiliary"));
                    continue;
                }
                DimensionModifier::Statistical => "statistical",
                DimensionModifier::ControlledRadius => "controlled radius",
                DimensionModifier::Envelope => "envelope requirement",
                DimensionModifier::Independency => "independency",
                DimensionModifier::TheoreticallyExact => {
                    items.push(self.note(pmi_words::THEORETICAL));
                    continue;
                }
                DimensionModifier::Native(name) => {
                    let Some(text) = pmi_words::free_text(name, pmi_words::is_dimension_note)
                    else {
                        self.charges.reduced(
                            annotation,
                            "a modifier of a dimension, which STEP has no name for",
                        );
                        continue;
                    };
                    text
                }
            };
            let principled = matches!(
                modifier,
                DimensionModifier::Envelope | DimensionModifier::Independency
            );
            if principled && principle.is_empty() && !items.is_empty() {
                principle = text;
            } else {
                notes.push(self.note(text));
            }
        }
        if !notes.is_empty() {
            items.push(self.b.emitter.emit(
                "COMPOUND_REPRESENTATION_ITEM",
                &format!("'modifiers',{}", compound(&notes)),
            ));
        }
        if items.is_empty() {
            return;
        }
        let representation = self.b.emitter.emit(
            "SHAPE_DIMENSION_REPRESENTATION",
            &format!("{},{},{}", string(principle), refs(&items), self.context),
        );
        self.b.emitter.emit(
            "DIMENSIONAL_CHARACTERISTIC_REPRESENTATION",
            &format!("{characteristic},{representation}"),
        );
    }

    fn note(&mut self, text: &str) -> Ref {
        self.b.emitter.emit(
            "DESCRIPTIVE_REPRESENTATION_ITEM",
            &format!("'dimensional note',{}", string(text)),
        )
    }

    fn values(
        &mut self,
        annotation: &'a PmiAnnotation,
        dimension: &PmiDimension,
        nominal: Option<PmiValue>,
    ) -> Vec<Ref> {
        let id = annotation.id.as_str();
        let mut format = self.formats.remove(id);
        if format.is_some() && nominal.is_some_and(|value| value.quantity == PmiQuantity::Angle) {
            self.charges.reduced(
                annotation,
                "the value format of an angle, which is shown in another unit than it is written in",
            );
            format = None;
        }
        let mut qualifiers = Vec::new();
        if let Some(Tolerance::SingleLimit(side)) = dimension.tolerance {
            if nominal.is_some() {
                let name = match side {
                    LimitSide::Maximum => "maximum",
                    LimitSide::Minimum => "minimum",
                };
                qualifiers.push(self.b.emitter.emit("TYPE_QUALIFIER", &string(name)));
            } else {
                self.charges
                    .reduced(annotation, "the single limit of a value not stated");
            }
        }
        if let (Some(format), Some(nominal)) = (format, nominal) {
            let text = match format {
                ValueFormat::Text(text) => text.to_owned(),
                ValueFormat::Number { decimals, trimmed } => {
                    let mark = if trimmed { ".." } else { " " };
                    let digits = whole_digits(nominal.value.get(), decimals);
                    format!("NR2{mark}{digits}.{decimals}")
                }
            };
            let qualifier = self
                .b
                .emitter
                .emit("VALUE_FORMAT_TYPE_QUALIFIER", &string(&text));
            qualifiers.push(qualifier);
            self.formatted.insert(id, text);
        }
        let mut items = nominal
            .map(|value| {
                self.b
                    .emit_pmi_measure_item(value, "nominal value", &qualifiers)
            })
            .into_iter()
            .collect::<Vec<_>>();
        let limits = match nominal {
            Some(nominal) => limits(annotation, dimension).and_then(|deviations| {
                let limit = |deviation: FiniteReal| {
                    PmiValue::new(nominal.value.get() + deviation.get(), nominal.quantity)
                };
                limit(deviations.lower).zip(limit(deviations.upper))
            }),
            None => {
                let (lower, upper) = ("step:lower_limit", "step:upper_limit");
                let limits = native_limit(annotation, lower).zip(native_limit(annotation, upper));
                if limits.is_some() {
                    self.options.extend([(id, lower), (id, upper)]);
                }
                limits
            }
        };
        if let Some((lower, upper)) = limits {
            for (value, name) in [(lower, "lower limit"), (upper, "upper limit")] {
                items.push(self.b.emit_pmi_measure_item(value, name, &[]));
            }
        }
        items
    }

    fn fit_restated(&mut self, annotation: &'a PmiAnnotation, why: &'static str) {
        let ids = self.restated.entry(why).or_default();
        ids.insert(annotation.id.as_str());
    }

    fn orientation(&mut self, direction: &NonzeroVector<3>) -> Option<Ref> {
        let [x, y, z] = *direction.as_raw();
        let along =
            cadmpeg_ir::scalar::UnitVector3::normalized(cadmpeg_ir::math::Vector3::new(x, y, z))?;
        let axis = along.derived_reference();
        let emitter = &mut self.b.emitter;
        let origin = geometry::point(emitter, cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0));
        let axis = geometry::direction(emitter, axis.into());
        let reference = self.direction("", direction);
        Some(self.b.emitter.emit(
            "AXIS2_PLACEMENT_3D",
            &format!("'orientation',{origin},{axis},{reference}"),
        ))
    }

    /// The one `plus_minus_tolerance` that ISO 10303-47 UR1 admits for a
    /// dimension.
    fn plus_minus(
        &mut self,
        annotation: &'a PmiAnnotation,
        dimension: &PmiDimension,
        characteristic: Ref,
        quantity: Option<PmiQuantity>,
    ) {
        let range = match &dimension.tolerance {
            Some(Tolerance::Deviations(deviations)) => {
                let shown = limits(annotation, dimension).is_some();
                if shown && dimension.literal_nominal().is_some() {
                    return;
                }
                let Some(quantity) = quantity else {
                    let what = "the deviations of a dimension whose quantity is not stated";
                    return self.charges.reduced(annotation, what);
                };
                let values = [deviations.lower, deviations.upper];
                let values = values.map(|value| {
                    self.b
                        .emit_pmi_measure(PmiValue::from_parts(value, quantity))
                });
                let [first, second] = values;
                self.b
                    .emitter
                    .emit("TOLERANCE_VALUE", &format!("{first},{second}"))
            }
            Some(Tolerance::Fit {
                fit,
                mate,
                deviations,
            }) => {
                if mate.is_some() {
                    self.fit_restated(
                        annotation,
                        "leaves out the fit of the mating feature of these dimensions",
                    );
                }
                if deviations.is_some() && dimension.literal_nominal().is_none() {
                    self.charges.reduced(
                        annotation,
                        "the deviations of a fit, whose nominal is not stated",
                    );
                } else if matches!(
                    deviations,
                    Some(FitDeviations::Cell(_) | FitDeviations::Own(_))
                ) {
                    self.fit_restated(
                        annotation,
                        "leaves out the origin of the deviations of these fits",
                    );
                }
                self.fit(annotation, fit)
            }
            _ => return,
        };
        self.b
            .emitter
            .emit("PLUS_MINUS_TOLERANCE", &format!("{range},{characteristic}"));
    }

    fn fit(&mut self, annotation: &'a PmiAnnotation, fit: &LimitsAndFits) -> Ref {
        let form_variance = match fit.zone {
            FitZone::Hole => fit.form_variance.as_str().to_ascii_uppercase(),
            FitZone::Shaft => fit.form_variance.as_str().to_ascii_lowercase(),
        };
        let option = "step:zone_variance";
        let stated = match annotation.native_options.get(option) {
            Some(NativeOption::Text(Dimension::Literal(text))) => Some(text.as_str()),
            _ => None,
        };
        let stated = stated.filter(|text| named_zone(text).is_none_or(|zone| zone == fit.zone));
        if stated.is_some() {
            self.options.insert((annotation.id.as_str(), option));
        }
        let zone_variance = stated.unwrap_or("");
        let source = match &fit.source {
            Some(FitStandard::Iso286) => "ISO 286",
            Some(FitStandard::AnsiB41) => "ANSI B4.1",
            Some(FitStandard::Native(name)) => {
                match pmi_words::free_text(name, pmi_words::is_fit_standard) {
                    Some(text) => text,
                    None => {
                        self.charges.reduced(
                            annotation,
                            "the standard of a fit, which STEP has no name for",
                        );
                        ""
                    }
                }
            }
            None => "",
        };
        self.b.emitter.emit(
            "LIMITS_AND_FITS",
            &format!(
                "{},{},{},{}",
                string(&form_variance),
                string(zone_variance),
                string(fit.grade.as_str()),
                string(source)
            ),
        )
    }

    pub(super) fn plan_formats(&mut self, annotations: &'a [PmiAnnotation]) {
        let mut depicting = HashMap::<&str, Vec<Option<&NumberFormat>>>::new();
        for annotation in annotations {
            let PmiDefinition::Presentation(presentation) = &annotation.definition else {
                continue;
            };
            if let Some(PresentationForm::Dimension(display)) = &presentation.form {
                for semantic in &presentation.semantics {
                    let rows = depicting.entry(semantic.as_str()).or_default();
                    rows.push(display.number_format.as_ref());
                }
            }
        }
        for annotation in annotations {
            if !matches!(annotation.definition, PmiDefinition::Dimension(_)) {
                continue;
            }
            let id = annotation.id.as_str();
            let shown = depicting.get(id).map_or(&[][..], Vec::as_slice);
            let text = setting(annotation, "step:value_format");
            let text = text.filter(|text| shown.iter().flatten().all(|format| shows(text, format)));
            let format = match (text, shown) {
                (Some(text), _) => Some(ValueFormat::Text(text)),
                (None, [Some(format)]) => format
                    .decimals
                    .zip(format.trim_zeros)
                    .map(|(decimals, trimmed)| ValueFormat::Number { decimals, trimmed }),
                (None, _) => None,
            };
            if let Some(format) = format {
                self.formats.insert(id, format);
            }
        }
    }
}

/// The quantity of a dimension that `parameter` can drive. No dimension of an
/// area is written.
fn parameter_quantity(parameter: &DesignParameter) -> Option<PmiQuantity> {
    match parameter.kind.as_ref()? {
        ValueKind::Quantity(Quantity::LENGTH) => Some(PmiQuantity::Length),
        ValueKind::Quantity(Quantity::ANGLE) => Some(PmiQuantity::Angle),
        ValueKind::Quantity(Quantity::REAL) => Some(PmiQuantity::Ratio),
        _ => None,
    }
}

/// `tolerance` of a value with the opposite sign.
///
/// The zone of a fit is about a positive size, so only the deviations of a fit
/// remain.
fn opposite(tolerance: &Tolerance) -> Option<Tolerance> {
    let turned = |deviations: &Deviations| {
        Some(Deviations {
            lower: FiniteReal::new(0.0 - deviations.upper.get())?,
            upper: FiniteReal::new(0.0 - deviations.lower.get())?,
        })
    };
    Some(match tolerance {
        Tolerance::Deviations(deviations) => Tolerance::Deviations(turned(deviations)?),
        Tolerance::Fit { .. } => Tolerance::Deviations(turned(tolerance.deviations()?)?),
        Tolerance::SingleLimit(LimitSide::Minimum) => Tolerance::SingleLimit(LimitSide::Maximum),
        Tolerance::SingleLimit(LimitSide::Maximum) => Tolerance::SingleLimit(LimitSide::Minimum),
        Tolerance::General | Tolerance::Basic => tolerance.clone(),
    })
}

pub(super) fn shows(text: &str, format: &NumberFormat) -> bool {
    let stated = number_format(text);
    let decimals = stated.as_ref().and_then(|stated| stated.decimals);
    let trimmed = stated.as_ref().and_then(|stated| stated.trim_zeros);
    (format.decimals.is_none() || format.decimals == decimals)
        && (format.trim_zeros.is_none() || format.trim_zeros == trimmed)
}

fn whole_digits(value: f64, decimals: u8) -> usize {
    let text = format!("{:.*}", usize::from(decimals), value.abs());
    text.split('.').next().map_or(1, str::len)
}

fn limits<'d>(annotation: &PmiAnnotation, dimension: &'d PmiDimension) -> Option<&'d Deviations> {
    let tolerance = dimension.tolerance.as_ref()?;
    let written = matches!(tolerance, Tolerance::Fit { .. })
        || setting(annotation, "step:tolerance_display") == Some("limits");
    written.then(|| tolerance.deviations())?
}

fn setting<'n>(annotation: &'n PmiAnnotation, name: &str) -> Option<&'n str> {
    match annotation.source_settings.get(name)? {
        NativeOption::Text(Dimension::Literal(text)) => Some(text.as_str()),
        _ => None,
    }
}

fn native_limit(annotation: &PmiAnnotation, name: &str) -> Option<PmiValue> {
    match annotation.native_options.get(name)? {
        NativeOption::Length(Dimension::Literal(value)) => {
            PmiValue::new(value.get(), PmiQuantity::Length)
        }
        NativeOption::Angle(Dimension::Literal(value)) => {
            PmiValue::new(value.get(), PmiQuantity::Angle)
        }
        NativeOption::Area(Dimension::Literal(value)) => {
            PmiValue::new(value.get(), PmiQuantity::Area)
        }
        NativeOption::Real(Dimension::Literal(value)) => {
            Some(PmiValue::from_parts(*value, PmiQuantity::Ratio))
        }
        _ => None,
    }
}

fn is_size_category(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "diameter" | "radius" | "spherical diameter" | "spherical radius" | "curve length"
    )
}

fn compound(items: &[Ref]) -> String {
    format!("SET_REPRESENTATION_ITEM({})", refs(items))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::units::Area;
    use cadmpeg_ir::ids::PmiId;
    use cadmpeg_ir::pmi::PmiDefinition;

    #[test]
    fn native_limit_preserves_area_option_quantity() {
        let mut annotation = PmiAnnotation::new(
            PmiId::mint("test:model:pmi#area").unwrap(),
            Vec::new(),
            PmiDefinition::Dimension(cadmpeg_ir::pmi::PmiDimension::new(PmiDimensionKind::Size)),
        );
        annotation.native_options.insert(
            cadmpeg_ir::codec_name!("step:lower_limit"),
            NativeOption::Area(Dimension::Literal(Area::new(12.5).unwrap())),
        );
        assert_eq!(
            native_limit(&annotation, "step:lower_limit"),
            PmiValue::new(12.5, PmiQuantity::Area)
        );
    }
}
