// SPDX-License-Identifier: Apache-2.0
//! The attributes and the characteristic representations of a dimension.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::{LimitSide, Tolerance};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::pmi::display::NumberFormat;
use cadmpeg_ir::pmi::{
    AngleSelection, MeasuredAlong, PmiAnnotation, PmiDefinition, PmiDimension, PmiDimensionKind,
    Presentation, PresentationForm,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::units::NonzeroVector;

use super::super::geometry::GeometryData;
use super::super::{decode_text, named_parameter, representation, RecordExt, ValueExt};
use super::{introduced, is_dimension_name, pmi_id};
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord, Value};
use crate::pmi_words;

/// The aspects of a dimension by the attribute that names them.
pub(super) enum Sides {
    /// `dimensional_size.applies_to`.
    Size(u64),
    /// `relating_shape_aspect` and `related_shape_aspect`.
    Location(u64, u64),
}

/// The aspects that the dimension attributes name, `None` where an attribute
/// is not a reference.
pub(super) fn sides(record: &RawRecord) -> Option<Sides> {
    let inherited = match record.simple_name() {
        Some(name) if name.ends_with("_WITH_DATUM_FEATURE") => 4,
        _ => 0,
    };
    let size = match record.simple_name() {
        Some(name) => name.contains("_SIZE").then(|| record.parameters()),
        None => record
            .partial("DIMENSIONAL_SIZE")
            .map(|partial| partial.parameters.as_slice()),
    };
    if let Some(size) = size {
        return Some(Sides::Size(size.get(inherited)?.reference()?));
    }
    let location = match record.simple_name() {
        Some(_) => record.parameters().get(inherited..)?,
        None => &record.partial("SHAPE_ASPECT_RELATIONSHIP")?.parameters,
    };
    Some(Sides::Location(
        location.get(2)?.reference()?,
        location.get(3)?.reference()?,
    ))
}

/// The aspect that a dimension with a path follows.
pub(super) fn path(record: &RawRecord) -> Option<u64> {
    introduced(record, "DIMENSIONAL_SIZE_WITH_PATH", 2, 0)
        .or_else(|| introduced(record, "DIMENSIONAL_LOCATION_WITH_PATH", 4, 0))?
        .reference()
}

/// The `angle_relator` value of an angular size or location.
pub(super) fn angle_selection(record: &RawRecord) -> Result<Option<AngleSelection>, String> {
    let value = introduced(record, "ANGULAR_LOCATION", 4, 0)
        .or_else(|| introduced(record, "ANGULAR_SIZE", 2, 0));
    let Some(value) = value.and_then(ValueExt::enumeration) else {
        return Ok(None);
    };
    match value.to_ascii_uppercase().as_str() {
        "SMALL" => Ok(Some(AngleSelection::Small)),
        "LARGE" => Ok(Some(AngleSelection::Large)),
        "EQUAL" => Ok(Some(AngleSelection::Equal)),
        _ => Err(format!("states the angle selection .{value}.")),
    }
}

/// The limit that a type qualifier says the nominal is.
fn limit_side(qualifier: &str) -> Option<LimitSide> {
    match qualifier.to_ascii_lowercase().as_str() {
        "maximum" => Some(LimitSide::Maximum),
        "minimum" => Some(LimitSide::Minimum),
        _ => None,
    }
}

/// What the characteristic representations of one dimension state besides its
/// nominal, its limits and its notes.
#[derive(Default)]
pub(super) struct Statements {
    directions: BTreeMap<u64, NonzeroVector<3>>,
    formats: BTreeMap<u64, String>,
    qualifiers: BTreeSet<String>,
}

impl Statements {
    /// States the direction on `dimension`, and charges directions that disagree.
    pub(super) fn apply_direction(
        &self,
        id: u64,
        dimension: &mut PmiDimension,
        losses: &mut Vec<LossNote>,
    ) {
        let mut directions = self.directions.values();
        if let Some(direction) = directions.next() {
            if directions.all(|other| other == direction) {
                dimension.along = Some(MeasuredAlong::Direction(*direction));
            } else {
                losses.push(StepLossCode::PmiOrientationAmbiguous.note(format!(
                    "dimension #{id} states {} orientations that disagree; it keeps none",
                    self.directions.len()
                )));
            }
        }
    }

    /// The qualifier that the dimension is theoretically exact.
    pub(super) fn theoretical(&self) -> Option<&str> {
        let mut qualifiers = self.qualifiers.iter().map(String::as_str);
        qualifiers.find(|qualifier| pmi_words::is_theoretical(qualifier))
    }

    /// Whether a qualifier states that the nominal is a limit.
    pub(super) fn states_limit(&self) -> bool {
        self.qualifiers
            .iter()
            .any(|qualifier| limit_side(qualifier).is_some())
    }

    /// States the qualifiers except [`Self::theoretical`] on the dimension `annotation`, which
    /// holds its other tolerances, and charges what it cannot hold.
    pub(super) fn apply_qualifiers(
        &self,
        id: u64,
        annotation: &mut PmiAnnotation,
        losses: &mut Vec<LossNote>,
    ) {
        for qualifier in &self.qualifiers {
            if pmi_words::is_theoretical(qualifier) {
                continue;
            }
            let PmiDefinition::Dimension(dimension) = &mut annotation.definition else {
                return;
            };
            let side = limit_side(qualifier);
            match side {
                Some(side) if dimension.tolerance.is_none() && dimension.nominal.is_some() => {
                    dimension.tolerance = Some(Tolerance::SingleLimit(side));
                }
                _ => {
                    if side.is_some() {
                        losses.push(StepLossCode::PmiTypeQualifierUnread.note(format!(
                            "dimension #{id} holds a tolerance or no nominal, so its {qualifier} qualifier stays a modifier"
                        )));
                    }
                    dimension
                        .modifiers
                        .extend(pmi_words::dimension_modifier(qualifier));
                }
            }
        }
    }

    /// States the value format of dimension `id` on the one dimension
    /// presentation that depicts it, or else as a setting of the dimension.
    pub(super) fn apply_format(
        &self,
        id: u64,
        ir: &mut CadIr,
        typed: &mut HashSet<u64>,
        losses: &mut Vec<LossNote>,
    ) {
        let texts = self.formats.values().collect::<BTreeSet<_>>();
        let Some(text) = texts.first() else {
            return;
        };
        if texts.len() > 1 {
            losses.push(StepLossCode::PmiValueFormatDisagreed.note(format!(
                "dimension #{id} states {} value formats; it keeps none",
                texts.len()
            )));
            return;
        }
        let dimension = pmi_id(id);
        let depicts = |annotation: &&mut PmiAnnotation| match &annotation.definition {
            PmiDefinition::Presentation(presentation) => {
                matches!(presentation.form, Some(PresentationForm::Dimension(_)))
                    && presentation.semantics.contains(&dimension)
            }
            _ => false,
        };
        let mut presentations = ir.model.pmi.iter_mut().filter(depicts);
        let one = presentations
            .next()
            .filter(|_| presentations.next().is_none());
        let format = ValueFormat::parse(text);
        if let (Some(format), Some(presentation)) = (format, one) {
            if let PmiDefinition::Presentation(Presentation {
                form: Some(PresentationForm::Dimension(display)),
                ..
            }) = &mut presentation.definition
            {
                display.number_format = Some(format.number);
                if format.whole {
                    typed.extend(self.formats.keys());
                }
            }
            return;
        }
        let text = cadmpeg_core::text::NonBlankString::new(text.as_str());
        let annotation = ir.model.pmi.iter_mut().find(|row| row.id == dimension);
        if let (Some(text), Some(annotation)) = (text, annotation) {
            annotation.source_settings.insert(
                cadmpeg_ir::codec_name!("step:value_format"),
                NativeOption::Text(Dimension::Literal(text)),
            );
            typed.extend(self.formats.keys());
        }
    }
}

/// The reader of the statements of every dimension.
pub(super) struct StatementReader<'a, 'b> {
    pub(super) exchange: &'a Exchange,
    pub(super) geometry: &'a GeometryData,
    pub(super) typed: &'b mut HashSet<u64>,
    pub(super) losses: &'b mut Vec<LossNote>,
}

impl StatementReader<'_, '_> {
    /// The statements by dimension: those of each
    /// `DIMENSIONAL_CHARACTERISTIC_REPRESENTATION`, and the orientation that
    /// older files give through a property definition.
    pub(super) fn read(mut self) -> BTreeMap<u64, Statements> {
        let mut statements = BTreeMap::<u64, Statements>::new();
        let exchange = self.exchange;
        for (_, link) in exchange.entities("DIMENSIONAL_CHARACTERISTIC_REPRESENTATION") {
            let (Some(dimension), Some(representation)) = (
                link.parameter(0).and_then(ValueExt::reference),
                link.parameter(1).and_then(ValueExt::reference),
            ) else {
                continue;
            };
            let target = statements.entry(dimension).or_default();
            self.representation(representation, target);
        }
        for (id, link) in exchange.entities("PROPERTY_DEFINITION_REPRESENTATION") {
            let Some(property) = link.parameter(0).and_then(ValueExt::reference) else {
                continue;
            };
            let Some(dimension) = exchange
                .records()
                .get(&property)
                .and_then(|record| named_parameter(record, "PROPERTY_DEFINITION", 2))
                .and_then(ValueExt::reference)
            else {
                continue;
            };
            let is_dimension = exchange.records().get(&dimension).is_some_and(|record| {
                let mut partials = record.partials.iter();
                partials.any(|partial| is_dimension_name(&partial.name))
            });
            let Some(representation) = link.parameter(1).and_then(ValueExt::reference) else {
                continue;
            };
            if !is_dimension {
                continue;
            }
            let target = statements.entry(dimension).or_default();
            let before = target.directions.len();
            let items = self.items(representation);
            for item in &items {
                self.orientation(*item, target);
            }
            if target.directions.len() == before + items.len() {
                self.typed.extend([id, property, representation]);
            }
        }
        statements
    }

    fn items(&self, representation: u64) -> Vec<u64> {
        let record = self.exchange.records().get(&representation);
        let items = record.and_then(representation::items);
        items.map(Iterator::collect).unwrap_or_default()
    }

    fn text(&mut self, id: u64, value: Option<&Value>, field: &str) -> Option<String> {
        decode_text(
            self.exchange,
            value?,
            self.losses,
            id,
            field,
            StepLossCode::MetadataStringInvalid,
        )
    }

    fn representation(&mut self, representation: u64, target: &mut Statements) {
        let exchange = self.exchange;
        let Some(record) = exchange.records().get(&representation) else {
            return;
        };
        let name = representation::parameters(record).and_then(<[Value]>::first);
        let principle = self.text(representation, name, "dimension representation name");
        if let Some(principle) = principle.filter(|name| is_tolerance_principle(name)) {
            target.qualifiers.insert(principle.trim().to_owned());
        }
        for item in self.items(representation) {
            let Some(record) = exchange.records().get(&item) else {
                continue;
            };
            if record.partial("AXIS2_PLACEMENT_3D").is_some() {
                self.orientation(item, target);
            } else if let Some(qualified) = record.partial("QUALIFIED_REPRESENTATION_ITEM") {
                let name = super::measure_item_name(item, record, exchange, self.losses)
                    .map(|name| name.trim().to_ascii_lowercase());
                let limit = match name.as_deref() {
                    Some("lower limit") => Some("minimum"),
                    Some("upper limit") => Some("maximum"),
                    _ => None,
                };
                let qualifiers = qualified.parameters.last();
                for qualifier in qualifiers.and_then(ValueExt::list).unwrap_or_default() {
                    if let Some(qualifier) = qualifier.reference() {
                        self.qualifier(qualifier, limit, target);
                    }
                }
            }
        }
    }

    fn orientation(&mut self, item: u64, target: &mut Statements) {
        let exchange = self.exchange;
        let Some(record) = exchange.records().get(&item) else {
            return;
        };
        let name = named_parameter(record, "REPRESENTATION_ITEM", 0).or_else(|| {
            record
                .simple_name()
                .filter(|name| *name == "AXIS2_PLACEMENT_3D")
                .and_then(|_| record.parameter(0))
        });
        let name = self.text(item, name, "dimension orientation name");
        if !name.is_some_and(|name| name.trim().eq_ignore_ascii_case("orientation")) {
            return;
        }
        let x_axis = self.x_axis(item);
        if let Some(direction) = x_axis.and_then(|x| NonzeroVector::new([x.x, x.y, x.z])) {
            target.directions.insert(item, direction);
        }
    }

    /// The x axis of the placement `item`: its reference direction, less what
    /// of it lies along the z axis.
    fn x_axis(&self, item: u64) -> Option<cadmpeg_ir::math::Vector3> {
        const EPS_PERPENDICULAR: f64 = 1.0e-12;
        let (_, axis, x) = self.geometry.placements.get(&item)?;
        let record = self.exchange.records().get(&item)?;
        let reference = named_parameter(record, "AXIS2_PLACEMENT_3D", 3)
            .and_then(ValueExt::reference)
            .and_then(|id| self.geometry.directions.get(&id))
            .filter(|reference| reference.as_raw().dot(*axis.as_raw()).abs() < EPS_PERPENDICULAR);
        Some(*reference.unwrap_or(x).as_raw())
    }

    /// Reads a qualifier of the nominal, or of the limit item that the type
    /// qualifier `limit` restates.
    fn qualifier(&mut self, id: u64, limit: Option<&str>, target: &mut Statements) {
        let exchange = self.exchange;
        let Some(record) = exchange.records().get(&id) else {
            return;
        };
        match record.simple_name() {
            Some("TYPE_QUALIFIER") => {
                if let Some(name) = self.text(id, record.parameter(0), "type qualifier") {
                    let name = name.trim();
                    if let Some(limit) = limit {
                        if name.eq_ignore_ascii_case(limit) {
                            self.typed.insert(id);
                        }
                    } else if !name.is_empty() {
                        target.qualifiers.insert(name.to_owned());
                        self.typed.insert(id);
                    }
                }
            }
            Some("VALUE_FORMAT_TYPE_QUALIFIER") if limit.is_none() => {
                let Some(text) = self.text(id, record.parameter(0), "value format") else {
                    return;
                };
                target.formats.insert(id, text);
            }
            _ => {}
        }
    }
}

fn is_tolerance_principle(name: &str) -> bool {
    let name = name.trim();
    name.eq_ignore_ascii_case("independency") || name.eq_ignore_ascii_case("envelope requirement")
}

/// A value format of ISO 13584-42: `NR2 1.3`, one digit before the mark and
/// three after it. `NR2..1.3` removes zeros at the ends.
struct ValueFormat {
    number: NumberFormat,
    /// Whether `number` is all that the text states.
    whole: bool,
}

impl ValueFormat {
    fn parse(text: &str) -> Option<Self> {
        let body = text.trim().strip_prefix("NR2")?;
        let digits = body.trim_start_matches(|c: char| !c.is_ascii_digit());
        let (whole, places) = digits.split_once('.')?;
        let whole = whole.parse::<u8>().ok()?;
        let trimmed = body.contains("..");
        Some(Self {
            number: NumberFormat {
                prefix: None,
                suffix: None,
                decimals: Some(places.trim().parse().ok()?),
                trim_zeros: Some(trimmed),
                round_to: None,
                unit_shown: None,
            },
            whole: whole == 1 && body.starts_with(' ') && !trimmed,
        })
    }
}

/// The number format that a value format states.
pub(crate) fn number_format(text: &str) -> Option<NumberFormat> {
    ValueFormat::parse(text).map(|format| format.number)
}

/// The kind that the name of a `DIMENSIONAL_SIZE` states.
pub(super) fn named_size(category: &str) -> Option<PmiDimensionKind> {
    Some(match category.trim().to_ascii_lowercase().as_str() {
        "diameter" => PmiDimensionKind::Diameter,
        "radius" => PmiDimensionKind::Radius,
        "spherical diameter" => PmiDimensionKind::SphericalDiameter,
        "spherical radius" => PmiDimensionKind::SphericalRadius,
        "curve length" => PmiDimensionKind::CurveLength { path: Vec::new() },
        _ => return None,
    })
}
