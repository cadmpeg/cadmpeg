// SPDX-License-Identifier: Apache-2.0
//! Dimensions and their characteristic representations.

use std::collections::HashMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::{Deviations, FitDeviations, LimitSide, Tolerance};
use cadmpeg_ir::pmi::{
    AngleSelection, DimensionModifier, FitStandard, FitZone, LimitsAndFits, MeasuredAlong,
    MeasuredIn, PmiAnnotation, PmiDefinition, PmiDimension, PmiDimensionKind, PmiQuantity,
    PmiTarget, PmiValue, PresentationForm,
};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::units::NonzeroVector;
use cadmpeg_ir::CadIr;

use super::{Writer, SHAPE_ASPECT};
use crate::geometry;
use crate::writer::{refs, string, Ref};

/// The aspects that a dimension names.
enum Ends {
    Size(Ref),
    Location(Ref, Ref),
}

/// The definition whose general tolerance each dimension takes.
pub(super) fn general_definitions(ir: &CadIr) -> HashMap<&str, &str> {
    let general = ir.model.pmi.iter().any(|annotation| {
        matches!(
            &annotation.definition,
            PmiDefinition::Dimension(dimension)
                if matches!(dimension.tolerance, Some(Tolerance::General))
        )
    });
    if general {
        cadmpeg_ir::validate::general_tolerance_contexts(ir)
    } else {
        HashMap::new()
    }
}

impl<'a> Writer<'_, 'a> {
    pub(super) fn dimension(
        &mut self,
        annotation: &'a PmiAnnotation,
        dimension: &'a PmiDimension,
        general: &HashMap<&str, &str>,
    ) {
        let kind = &dimension.dimension;
        let quantity = dimension.quantity().unwrap_or(PmiQuantity::Length);
        if quantity == PmiQuantity::Area || matches!(kind, PmiDimensionKind::Area { .. }) {
            let why = "STEP has no entity for the dimension of an area";
            return self.charges.not_written(annotation, why);
        }
        if matches!(kind, PmiDimensionKind::Ordinate) {
            let why = "STEP has no entity for an ordinate dimension";
            return self.charges.not_written(annotation, why);
        }
        if matches!(dimension.measured, Some(MeasuredIn::View(_))) {
            let why = "a dimension measures a view of a drawing";
            return self.charges.not_written(annotation, why);
        }
        let path = match kind {
            PmiDimensionKind::CurveLength { path } if !path.is_empty() => {
                self.path(annotation, path)
            }
            _ => None,
        };
        let ends = match self.ends(annotation, dimension, path) {
            Ok(ends) => ends,
            Err(why) => return self.charges.not_written(annotation, why),
        };
        let characteristic = self.characteristic(annotation, dimension, &ends, path);
        self.records.insert(annotation.id.as_str(), characteristic);
        self.represent(annotation, dimension, characteristic, quantity);
        self.plus_minus(annotation, dimension, characteristic, quantity);
        if matches!(dimension.tolerance, Some(Tolerance::General)) {
            let definition = general.get(annotation.id.as_str()).copied();
            let loss = cadmpeg_ir::codec::write::general_tolerance_dropped(
                "STEP",
                annotation.id.as_str(),
                definition,
            );
            self.b.losses.push(loss);
        }
        let dropped = [
            (
                dimension.nominal.is_some() && dimension.literal_nominal().is_none(),
                "a nominal that a parameter drives",
            ),
            (
                dimension.decimals.is_some(),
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

    fn path(
        &mut self,
        annotation: &'a PmiAnnotation,
        path: &[InstanceTarget<PmiTarget>],
    ) -> Option<Ref> {
        let side = self.side_of_shape(path, self.shape_of(&annotation.targets));
        if !side.complete {
            self.charges
                .reduced(annotation, "a part of the path that a length follows");
        }
        (!side.parts.is_empty()).then(|| self.semantic_aspect(&side))
    }

    /// The aspects of the targets. A location is between two sides that the
    /// document states, and no distance of a feature to itself is written.
    fn ends(
        &mut self,
        annotation: &'a PmiAnnotation,
        dimension: &PmiDimension,
        path: Option<Ref>,
    ) -> Result<Ends, &'static str> {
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
            || path.is_some();
        let divided = dimension
            .first_side
            .and_then(|side| usize::try_from(side.get()).ok())
            .and_then(|side| targets.split_at_checked(side));
        if let Some((first, second)) = divided.filter(|_| located) {
            let shape = self.shape_of(targets);
            let first = self.side_of_shape(first, shape);
            let second = self.side_of_shape(second, shape);
            if !first.parts.is_empty() && !second.parts.is_empty() {
                for side in [&first, &second] {
                    self.charge_side(annotation, side);
                }
                let first = self.semantic_aspect(&first);
                let mut other = self.semantic_aspect(&second);
                if other == first {
                    other = self.new_aspect(SHAPE_ASPECT, &second);
                }
                return Ok(Ends::Location(first, other));
            }
        }
        if locates {
            return Err(if divided.is_some() {
                "a side of a location has no item in the file"
            } else {
                "a location does not state its sides"
            });
        }
        if divided.is_some() {
            self.charges
                .reduced(annotation, "the division of its targets into sides");
        }
        Ok(Ends::Size(self.target_aspect(annotation)))
    }

    fn characteristic(
        &mut self,
        annotation: &'a PmiAnnotation,
        dimension: &PmiDimension,
        ends: &Ends,
        path: Option<Ref>,
    ) -> Ref {
        let kind = &dimension.dimension;
        let angular = kind.is_angular()
            || matches!(kind, PmiDimensionKind::Other(name) if name.as_str() == "angular_size");
        let own = Self::name(annotation);
        // The name of a size states its category.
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
            PmiDimensionKind::Other(name) => {
                !matches!(name.as_str(), "angular_size" | "dimensional_size")
            }
            _ => false,
        };
        self.charges.assumed_kinds += usize::from(assumed);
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

    fn represent(
        &mut self,
        annotation: &'a PmiAnnotation,
        dimension: &PmiDimension,
        characteristic: Ref,
        quantity: PmiQuantity,
    ) {
        let nominal = dimension.literal_nominal();
        let mut items = self.values(annotation, dimension, nominal, quantity);
        if matches!(dimension.tolerance, Some(Tolerance::Basic)) {
            if nominal.is_some() {
                items.push(self.note("theoretical"));
            } else {
                self.charges
                    .reduced(annotation, "the basic tolerance of a value not stated");
            }
        }
        if let Some(MeasuredAlong::Direction(direction)) = &dimension.along {
            items.extend(self.orientation(direction));
        }
        let mut notes = Vec::new();
        let mut principle = "";
        for modifier in &dimension.modifiers {
            let text = match modifier {
                DimensionModifier::Reference => {
                    items.push(self.note("auxiliary"));
                    continue;
                }
                DimensionModifier::Statistical => "statistical",
                DimensionModifier::ControlledRadius => "controlled radius",
                DimensionModifier::Envelope => "envelope requirement",
                DimensionModifier::Independency => "independency",
                DimensionModifier::Other(text) => text.as_str(),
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

    /// The nominal with its qualifiers, and the limits.
    fn values(
        &mut self,
        annotation: &'a PmiAnnotation,
        dimension: &PmiDimension,
        nominal: Option<PmiValue>,
        quantity: PmiQuantity,
    ) -> Vec<Ref> {
        let id = annotation.id.as_str();
        let format = self.formats.remove(id);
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
        if let (Some(format), Some(_)) = (format, nominal) {
            let qualifier = self
                .b
                .emitter
                .emit("VALUE_FORMAT_TYPE_QUALIFIER", &string(&format));
            qualifiers.push(qualifier);
            self.formatted.insert(id);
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
                let limit = |deviation: cadmpeg_ir::scalar::FiniteReal| {
                    PmiValue::new(nominal.value.get() + deviation.get(), quantity)
                };
                limit(deviations.lower).zip(limit(deviations.upper))
            }),
            None => native_limit(annotation, "step:lower_limit")
                .zip(native_limit(annotation, "step:upper_limit")),
        };
        if let Some((lower, upper)) = limits {
            for (value, name) in [(lower, "lower limit"), (upper, "upper limit")] {
                items.push(self.b.emit_pmi_measure_item(value, name, &[]));
            }
        }
        items
    }

    /// A placement whose x axis is `direction`.
    fn orientation(&mut self, direction: &NonzeroVector<3>) -> Option<Ref> {
        let [x, y, z] = *direction.as_raw();
        let along = cadmpeg_ir::math::Vector3::new(x, y, z).unit()?;
        let across = [(1.0, 0.0, 0.0), (0.0, 1.0, 0.0)]
            .into_iter()
            .map(|(x, y, z)| cadmpeg_ir::math::Vector3::new(x, y, z))
            .find(|axis| axis.dot(along).abs() < 0.9)?;
        let axis = cadmpeg_ir::units::UnitVector3::new(along.cross(across).unit()?)?;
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
        quantity: PmiQuantity,
    ) {
        let range = match &dimension.tolerance {
            Some(Tolerance::Deviations(deviations)) => {
                let shown = limits(annotation, dimension).is_some();
                if shown && dimension.literal_nominal().is_some() {
                    return;
                }
                let mut values = [deviations.lower, deviations.upper];
                if setting(annotation, "step:tol_order") == Some("upper_lower") {
                    values.reverse();
                }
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
                    self.charges
                        .reduced(annotation, "the fit of the mating feature");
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
                    self.charges
                        .reduced(annotation, "the origin of the deviations of a fit");
                }
                self.fit(annotation, fit)
            }
            _ => return,
        };
        self.b
            .emitter
            .emit("PLUS_MINUS_TOLERANCE", &format!("{range},{characteristic}"));
    }

    fn fit(&mut self, annotation: &PmiAnnotation, fit: &LimitsAndFits) -> Ref {
        let form_variance = match fit.zone {
            FitZone::Hole => fit.form_variance.as_str().to_ascii_uppercase(),
            FitZone::Shaft => fit.form_variance.as_str().to_ascii_lowercase(),
        };
        let zone_variance = match annotation.native_options.get("step:zone_variance") {
            Some(NativeOption::Text(Dimension::Literal(text))) => text.as_str(),
            _ => "",
        };
        let source = match &fit.source {
            Some(FitStandard::Iso286) => "ISO 286",
            Some(FitStandard::AnsiB41) => "ANSI B4.1",
            Some(FitStandard::Native(name)) => name.as_str(),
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

    /// Takes the value format of each dimension from the one dimension
    /// presentation that depicts it, or from the setting that the reader kept.
    pub(super) fn plan_formats(&mut self, annotations: &'a [PmiAnnotation]) {
        let mut depicting = HashMap::<&str, Vec<Option<String>>>::new();
        for annotation in annotations {
            if let PmiDefinition::Dimension(_) = &annotation.definition {
                if let Some(text) = setting(annotation, "step:value_format") {
                    self.formats.insert(annotation.id.as_str(), text.to_owned());
                }
            }
            let PmiDefinition::Presentation(presentation) = &annotation.definition else {
                continue;
            };
            let Some(PresentationForm::Dimension(display)) = &presentation.form else {
                continue;
            };
            let text = display.number_format.as_ref().and_then(|format| {
                let (decimals, trimmed) = (format.decimals?, format.trim_zeros?);
                let mark = if trimmed { ".." } else { " " };
                Some(format!("NR2{mark}1.{decimals}"))
            });
            for semantic in &presentation.semantics {
                let rows = depicting.entry(semantic.as_str()).or_default();
                rows.push(text.clone());
            }
        }
        for (dimension, texts) in depicting {
            if let [Some(text)] = &texts[..] {
                self.formats.insert(dimension, text.clone());
            }
        }
    }
}

/// The deviations that are written as limits about the nominal. Those of a
/// fit are, because the fit takes the one `plus_minus_tolerance`.
fn limits<'d>(annotation: &PmiAnnotation, dimension: &'d PmiDimension) -> Option<&'d Deviations> {
    match dimension.tolerance.as_ref()? {
        Tolerance::Deviations(deviations) => {
            let displayed = setting(annotation, "step:tolerance_display") == Some("limits");
            displayed.then_some(deviations)
        }
        Tolerance::Fit {
            deviations:
                Some(
                    FitDeviations::Cell(deviations)
                    | FitDeviations::Own(deviations)
                    | FitDeviations::Unchecked(deviations),
                ),
            ..
        } => Some(deviations),
        _ => None,
    }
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
        NativeOption::Real(Dimension::Literal(value)) => {
            Some(PmiValue::from_parts(*value, PmiQuantity::Ratio))
        }
        _ => None,
    }
}

/// Whether the reader takes `name` of a size as its category.
fn is_size_category(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "diameter" | "radius" | "spherical diameter" | "spherical radius" | "curve length"
    )
}

fn compound(items: &[Ref]) -> String {
    format!("SET_REPRESENTATION_ITEM({})", refs(items))
}
