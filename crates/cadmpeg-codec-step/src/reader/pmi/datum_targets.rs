// SPDX-License-Identifier: Apache-2.0
//! The parameters that place and size a datum target.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::pmi::{DatumTargetForm, PmiQuantity};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{NonzeroVector, UnitVector3};

use super::super::geometry::{placement_transform, GeometryData};
use super::super::{decode_text, named_parameter, representation, RecordExt, ValueExt};
use super::{is_datum_target_name, measure, measure_context};
use crate::loss::StepLossCode;
use crate::parse::{Exchange, Value};

/// What the representations of one datum target state.
#[derive(Default)]
pub(super) struct Parameters {
    pub(super) placement: Option<Transform>,
    pub(super) movable: Option<NonzeroVector<3>>,
    lengths: BTreeMap<String, PositiveLength>,
}

impl Parameters {
    /// The form that `description` names, with the sizes it has.
    pub(super) fn form(&mut self, description: &str) -> Option<DatumTargetForm> {
        let mut size = |name: &str| self.lengths.remove(name);
        let name = description.trim().to_ascii_lowercase();
        Some(match name.as_str() {
            "point" => DatumTargetForm::Point,
            "line" => DatumTargetForm::Line {
                length: size("target length"),
            },
            "rectangle" => DatumTargetForm::Rectangle {
                length: size("target length"),
                width: size("target width"),
            },
            "circle" => DatumTargetForm::Circle {
                diameter: size("target diameter"),
            },
            "circular curve" => DatumTargetForm::CircularCurve {
                diameter: size("target diameter"),
            },
            "area" => DatumTargetForm::Area,
            "curve" => DatumTargetForm::Curve,
            _ => DatumTargetForm::Other(NonBlankString::new(description)?),
        })
    }

    /// Charges each size that the form of target `id` does not have.
    pub(super) fn charge_unplaced(&self, id: u64, losses: &mut Vec<LossNote>) {
        for name in self.lengths.keys() {
            losses.push(StepLossCode::PmiDatumTargetParameterUnread.note(format!(
                "datum target #{id} states a {name:?}, which its form does not have"
            )));
        }
    }
}

/// The parameters by datum target, from the
/// `SHAPE_REPRESENTATION_WITH_PARAMETERS` that represent it.
pub(super) fn parameters(
    exchange: &Exchange,
    geometry: &GeometryData,
    typed: &mut HashSet<u64>,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) -> Result<BTreeMap<u64, Parameters>, CodecError> {
    let mut all = BTreeMap::<u64, Parameters>::new();
    let links = [
        "SHAPE_DEFINITION_REPRESENTATION",
        "PROPERTY_DEFINITION_REPRESENTATION",
    ]
    .into_iter()
    .flat_map(|name| exchange.entities(name))
    .filter_map(|(id, link)| {
        let property = link.parameter(0)?.reference()?;
        let used = link.parameter(1)?.reference()?;
        let record = exchange.records().get(&property)?;
        let target = named_parameter(record, "PROPERTY_DEFINITION", 2)?.reference()?;
        let mut partials = exchange.records().get(&target)?.partials.iter();
        let represents = partials.any(|partial| is_datum_target_name(&partial.name));
        let parametric = exchange
            .records()
            .get(&used)?
            .partial("SHAPE_REPRESENTATION_WITH_PARAMETERS")
            .is_some();
        (represents && parametric).then_some((id, property, target, used))
    })
    .collect::<BTreeSet<_>>();
    for (link, property, target, used) in links {
        let items = exchange
            .records()
            .get(&used)
            .and_then(representation::items);
        let mut complete = true;
        for item in items.into_iter().flatten() {
            let parameters = all.entry(target).or_default();
            match parameter(item, used, parameters, exchange, geometry, losses, ctx)? {
                Ok(()) => {
                    typed.insert(item);
                }
                Err(why) => {
                    complete = false;
                    losses.push(
                        StepLossCode::PmiDatumTargetParameterUnread
                            .note(format!("datum target #{target}: item #{item} {why}")),
                    );
                }
            }
        }
        if complete {
            typed.extend([link, property, used]);
        }
    }
    Ok(all)
}

/// Reads one item of the representation `used`, or says why it is not read.
fn parameter(
    item: u64,
    used: u64,
    parameters: &mut Parameters,
    exchange: &Exchange,
    geometry: &GeometryData,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) -> Result<Result<(), String>, CodecError> {
    let Some(record) = exchange.records().get(&item) else {
        return Ok(Err("is no record".into()));
    };
    let name = named_parameter(record, "REPRESENTATION_ITEM", 0)
        .or_else(|| record.simple_name().and_then(|_| record.parameter(0)))
        .and_then(|name| {
            decode_text(
                exchange,
                name,
                losses,
                item,
                "datum target parameter name",
                StepLossCode::MetadataStringInvalid,
            )
        });
    let name = name.unwrap_or_default().trim().to_ascii_lowercase();
    let read = match name.as_str() {
        "orientation" => {
            let placement = geometry.placements.get(&item).copied();
            let placement = placement.and_then(placement_transform);
            hold(&mut parameters.placement, placement)
        }
        "movable direction" => {
            let direction = geometry.directions.get(&item).map(UnitVector3::as_raw);
            let direction = direction.and_then(|axis| NonzeroVector::new([axis.x, axis.y, axis.z]));
            hold(&mut parameters.movable, direction)
        }
        "target diameter" | "target length" | "target width" => {
            let mut measurements = measure_context(geometry, used, losses);
            let length = measure(&Value::Reference(item), exchange, &mut measurements, ctx)?
                .filter(|value| value.quantity == PmiQuantity::Length)
                .and_then(|value| PositiveLength::new(value.value.get()));
            let mut held = parameters.lengths.get(&name).copied();
            let read = hold(&mut held, length);
            parameters
                .lengths
                .extend(held.map(|length| (name.clone(), length)));
            read
        }
        _ => Err("has a name that states no parameter of a datum target"),
    };
    Ok(read.map_err(|why| format!("{name:?} {why}")))
}

fn hold<T: PartialEq>(slot: &mut Option<T>, value: Option<T>) -> Result<(), &'static str> {
    let Some(value) = value else {
        return Err("does not decode");
    };
    if slot.as_ref().is_some_and(|held| *held != value) {
        return Err("differs from another item of the same name, which is kept");
    }
    *slot = Some(value);
    Ok(())
}
