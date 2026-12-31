// SPDX-License-Identifier: Apache-2.0
//! Material properties of a part: the material name, density, mass, centre of
//! mass, moments of inertia (with principal axes frame), and directional
//! thermal expansion (with environment temperature applicability interval) that
//! a `PROPERTY_DEFINITION` named `material property` states for a
//! `PRODUCT_DEFINITION`.

use std::collections::{BTreeMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{MassPropertiesId, PhysicalMaterialId, ProductDefinitionId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::physics::material_data::{
    MaterialAxes, MaterialBasis, MaterialConditions, MaterialData, MaterialProperty,
    MaterialSource, MaterialValue,
};
use cadmpeg_ir::physics::{MassProperties, PhysicalMaterial, PhysicsTarget, PrincipalInertia};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteReal, NonNegativeReal, PositiveReal};
use cadmpeg_ir::transform::Transform;

use crate::ids::{self, kind};
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord};

use super::super::geometry::GeometryData;
use super::super::{decode_text, measures, representation, string_text, RecordExt, ValueExt};

const DENSITY: Quantity = Quantity::of(-3, 1, 0, 0);
const MASS: Quantity = Quantity::of(0, 1, 0, 0);
const INERTIA: Quantity = Quantity::of(2, 1, 0, 0);

const DENSITY_AGREEMENT_RELATIVE_TOLERANCE: f64 = 1.0e-12;
const AXIS_VECTOR_MIN_LENGTH: f64 = 1.0e-12;
const EXPONENT_MATCH_TOLERANCE: f64 = 1.0e-12;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Name,
    Density,
    Mass,
    CenterOfMass,
    Inertia,
    ThermalExpansion,
}

struct Read {
    property: u64,
    value: Value,
    records: Vec<u64>,
    units: Vec<u64>,
}

#[derive(Clone)]
struct ThermalExpansionRead {
    axes: MaterialAxes,
    expansion: [FiniteReal; 3],
    conditions: MaterialConditions,
    source: Option<String>,
    basis: Option<MaterialBasis>,
}

enum Value {
    Name(String),
    Density(PositiveReal),
    Mass(PositiveReal),
    CenterOfMass(FinitePoint3),
    Inertia(PrincipalInertia),
    ThermalExpansion(ThermalExpansionRead),
}

impl Value {
    fn agrees(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Name(left), Self::Name(right)) => left == right,
            (Self::Density(left), Self::Density(right)) => {
                (left.get() - right.get()).abs()
                    <= DENSITY_AGREEMENT_RELATIVE_TOLERANCE * left.get().max(right.get())
            }
            (Self::Mass(left), Self::Mass(right)) => {
                (left.get() - right.get()).abs()
                    <= DENSITY_AGREEMENT_RELATIVE_TOLERANCE * left.get().max(right.get())
            }
            (Self::CenterOfMass(left), Self::CenterOfMass(right)) => {
                let (a, b) = (left.get(), right.get());
                let scale = a.x.abs().max(a.y.abs()).max(a.z.abs()).max(1.0);
                (a.x - b.x).hypot(a.y - b.y).hypot(a.z - b.z)
                    <= DENSITY_AGREEMENT_RELATIVE_TOLERANCE * scale
            }
            (Self::Inertia(left), Self::Inertia(right)) => {
                left.moments.iter().zip(right.moments).all(|(a, b)| {
                    (a.get() - b.get()).abs()
                        <= DENSITY_AGREEMENT_RELATIVE_TOLERANCE * a.get().max(b.get()).max(1.0)
                }) && left.axes == right.axes
            }
            (Self::ThermalExpansion(left), Self::ThermalExpansion(right)) => {
                left.axes == right.axes
                    && left.conditions == right.conditions
                    && left.source == right.source
                    && left.basis == right.basis
                    && left.expansion.iter().zip(right.expansion).all(|(a, b)| {
                        (a.get() - b.get()).abs()
                            <= DENSITY_AGREEMENT_RELATIVE_TOLERANCE
                                * a.get().abs().max(b.get().abs()).max(1.0e-18)
                    })
            }
            _ => false,
        }
    }
}

#[derive(Default)]
struct TargetReads {
    names: Vec<Read>,
    densities: Vec<Read>,
    masses: Vec<Read>,
    centroids: Vec<Read>,
    inertias: Vec<Read>,
    thermal_expansions: Vec<Read>,
}

impl TargetReads {
    fn all(&self) -> impl Iterator<Item = &Read> {
        self.names
            .iter()
            .chain(&self.densities)
            .chain(&self.masses)
            .chain(&self.centroids)
            .chain(&self.inertias)
            .chain(&self.thermal_expansions)
    }
}

pub(super) fn decode(
    exchange: &Exchange,
    geometry: &GeometryData,
    definitions_by_shape: &BTreeMap<u64, ProductDefinitionId>,
    ir: &mut CadIr,
    ctx: &DecodeContext<'_>,
) -> Result<(HashSet<u64>, Vec<LossNote>), CodecError> {
    let mut losses = Vec::new();
    let unread = |property: u64, reason: &str| {
        StepLossCode::MaterialPropertyUnread.note(format!(
            "material property #{property} is not read: {reason}"
        ))
    };
    let mut prototypes = BTreeMap::<u64, &ProductDefinitionId>::new();
    for (shape, record) in exchange.entities("PRODUCT_DEFINITION_SHAPE") {
        if let (Some(definition), Some(prototype)) = (
            record
                .partial("PRODUCT_DEFINITION_SHAPE")
                .and_then(|partial| partial.parameters.get(2))
                .and_then(ValueExt::reference),
            definitions_by_shape.get(&shape),
        ) {
            prototypes.insert(definition, prototype);
        }
    }
    let mut properties = BTreeMap::new();
    for (id, record) in exchange.entities("PROPERTY_DEFINITION") {
        let Some(property) = record.partial("PROPERTY_DEFINITION") else {
            continue;
        };
        let text = |index: usize| {
            property
                .parameters
                .get(index)
                .and_then(|value| string_text(exchange, value, id, "property").ok().flatten())
        };
        if !text(0).is_some_and(|name| name.eq_ignore_ascii_case("material property")) {
            continue;
        }
        let desc = text(1);
        let Some(desc_str) = desc.as_deref() else {
            losses.push(unread(
                id,
                "its description names no quantity that the decoder reads",
            ));
            continue;
        };
        let desc_lower = desc_str.to_ascii_lowercase();
        let (kind, desc_meta) = if desc_lower == "material name" {
            (Kind::Name, None)
        } else if desc_lower == "density of part" {
            (Kind::Density, None)
        } else if desc_lower == "mass of part" || desc_lower == "mass" {
            (Kind::Mass, None)
        } else if desc_lower == "centre of mass" || desc_lower == "center of mass" {
            (Kind::CenterOfMass, None)
        } else if desc_lower == "moments of inertia" || desc_lower == "principal moments of inertia"
        {
            (Kind::Inertia, None)
        } else if desc_lower == "thermal expansion"
            || desc_lower == "coefficient of thermal expansion"
        {
            (Kind::ThermalExpansion, None)
        } else if let Some(rest) = ["thermal expansion;", "coefficient of thermal expansion;"]
            .into_iter()
            .find_map(|prefix| {
                desc_str
                    .get(..prefix.len())
                    .filter(|head| head.eq_ignore_ascii_case(prefix))
                    .and_then(|_| desc_str.get(prefix.len()..))
            })
        {
            (Kind::ThermalExpansion, Some(rest.to_owned()))
        } else {
            losses.push(unread(
                id,
                "its description names no quantity that the decoder reads",
            ));
            continue;
        };
        let definition = property.parameters.get(2).and_then(ValueExt::reference);
        let target = definition.and_then(|definition| {
            let record = exchange.records().get(definition)?;
            if record.partial("PRODUCT_DEFINITION_SHAPE").is_some() {
                definitions_by_shape.get(&definition)
            } else {
                prototypes.get(&definition).copied()
            }
        });
        let Some(target) = target else {
            losses.push(unread(
                id,
                "its definition is not a product definition or product definition shape that \
                 the decode reads",
            ));
            continue;
        };
        properties.insert(id, (kind, target, desc_meta));
    }
    if properties.is_empty() {
        return Ok((HashSet::new(), losses));
    }
    let relations = representation::of_properties(exchange);
    let env_relationships = applicability_relationships(exchange);

    let mut by_target = BTreeMap::<(&ProductDefinitionId, Kind), Vec<Read>>::new();
    let mut unread_of = BTreeMap::<(&ProductDefinitionId, Kind), Vec<u64>>::new();
    for (&property, &(kind, target, ref desc_meta)) in &properties {
        let mut unread = |reason: &str| {
            unread_of.entry((target, kind)).or_default().push(property);
            unread(property, reason)
        };
        let listed = relations.get(&property).map_or(&[][..], Vec::as_slice);
        let (value, mut records, units) = match kind {
            Kind::Name | Kind::Density | Kind::Mass | Kind::CenterOfMass => {
                let single = match kind {
                    Kind::Name => SingleKind::Name,
                    Kind::Density => SingleKind::Density,
                    Kind::Mass => SingleKind::Mass,
                    Kind::CenterOfMass => SingleKind::CenterOfMass,
                    Kind::Inertia | Kind::ThermalExpansion => continue,
                };
                let (rep, item, value, units) =
                    match read_single_item(single, exchange, geometry, listed, ctx, &mut losses)? {
                        Ok(read) => read,
                        Err(reason) => {
                            losses.push(unread(reason));
                            continue;
                        }
                    };
                let mut records = vec![property, rep, item];
                records.extend(listed.iter().map(|(relation, _)| *relation));
                (value, records, units)
            }
            Kind::Inertia => {
                let (rep, items) = match single_property_representation(exchange, listed) {
                    Ok(found) => found,
                    Err(reason) => {
                        losses.push(unread(reason));
                        continue;
                    }
                };
                let (value, mut records, units) = match inertia(exchange, rep, &items, ctx)? {
                    Ok(read) => read,
                    Err(reason) => {
                        losses.push(unread(reason));
                        continue;
                    }
                };
                records.push(property);
                records.push(rep);
                records.extend(listed.iter().map(|(relation, _)| *relation));
                (value, records, units)
            }
            Kind::ThermalExpansion => {
                let (rep, items) = match single_property_representation(exchange, listed) {
                    Ok(found) => found,
                    Err(reason) => {
                        losses.push(unread(reason));
                        continue;
                    }
                };
                let (value, mut records, units) = match thermal_expansion(
                    exchange,
                    rep,
                    &items,
                    desc_meta.as_deref(),
                    &env_relationships,
                    &mut losses,
                ) {
                    Ok(read) => read,
                    Err(reason) => {
                        losses.push(unread(reason));
                        continue;
                    }
                };
                records.push(property);
                records.push(rep);
                records.extend(listed.iter().map(|(relation, _)| *relation));
                (value, records, units)
            }
        };
        records.sort_unstable();
        records.dedup();
        by_target.entry((target, kind)).or_default().push(Read {
            property,
            value,
            records,
            units,
        });
    }

    let mut claims = HashSet::new();
    let mut targets = BTreeMap::<&ProductDefinitionId, TargetReads>::new();
    for ((target, kind), reads) in by_target {
        if !reads
            .iter()
            .all(|read| reads.iter().all(|other| read.value.agrees(&other.value)))
        {
            let listed = reads
                .iter()
                .map(|read| format!("#{}", read.property))
                .collect::<Vec<_>>()
                .join(", ");
            losses.push(StepLossCode::MaterialPropertyUnread.note(format!(
                "material properties {listed} state different values of one quantity of \
                 product definition {target}; none is read"
            )));
            continue;
        }
        if let Some(passed) = unread_of.get(&(target, kind)) {
            let read = reads
                .iter()
                .map(|read| format!("#{}", read.property))
                .collect::<Vec<_>>()
                .join(", ");
            let passed = passed
                .iter()
                .map(|property| format!("#{property}"))
                .collect::<Vec<_>>()
                .join(", ");
            losses.push(StepLossCode::MaterialPropertyUnread.note(format!(
                "material properties {read} of product definition {target} are read beside the unread properties {passed} of the same quantity"
            )));
        }
        let slot = targets.entry(target).or_default();
        match kind {
            Kind::Name => slot.names = reads,
            Kind::Density => slot.densities = reads,
            Kind::Mass => slot.masses = reads,
            Kind::CenterOfMass => slot.centroids = reads,
            Kind::Inertia => slot.inertias = reads,
            Kind::ThermalExpansion => slot.thermal_expansions = reads,
        }
    }

    for (target, reads) in targets {
        let name_entry = reads.names.first().and_then(|read| match &read.value {
            Value::Name(name) => Some((read.property, name.clone())),
            _ => None,
        });
        let cte_entry = reads
            .thermal_expansions
            .first()
            .and_then(|read| match &read.value {
                Value::ThermalExpansion(cte) => Some((read.property, cte.clone())),
                _ => None,
            });
        let material = if let Some(key) = name_entry
            .as_ref()
            .map(|(prop, _)| *prop)
            .or_else(|| cte_entry.as_ref().map(|(prop, _)| *prop))
        {
            let id = PhysicalMaterialId::from(ids::data(kind!("physical_material"), key));
            let data = cte_entry.map(|(_, cte)| {
                let mut data = MaterialData::default();
                if let Some(source_key) = &cte.source {
                    data.sources.push(MaterialSource::new(source_key.clone()));
                }
                let mut prop = MaterialProperty::new(
                    MaterialValue::ThermalExpansion {
                        axes: cte.axes,
                        expansion: cte.expansion,
                    },
                    cte.conditions,
                );
                prop.basis = cte.basis;
                prop.source = cte.source;
                data.properties.push(prop);
                Box::new(data)
            });
            ir.model.physical_materials.push(PhysicalMaterial {
                name: name_entry.map(|(_, name)| name),
                data,
                ..PhysicalMaterial::new(id.clone())
            });
            Some(id)
        } else {
            None
        };

        let density_value = reads.densities.first().and_then(|read| match read.value {
            Value::Density(value) => Some(value),
            _ => None,
        });
        let mass_value = reads.masses.first().and_then(|read| match read.value {
            Value::Mass(value) => Some(value),
            _ => None,
        });
        let center_value = reads.centroids.first().and_then(|read| match read.value {
            Value::CenterOfMass(value) => Some(value),
            _ => None,
        });
        let inertia_value = reads.inertias.first().and_then(|read| match &read.value {
            Value::Inertia(value) => Some(value.clone()),
            _ => None,
        });
        let Some(key) = reads.all().map(|read| read.property).min() else {
            continue;
        };
        ir.model.mass_properties.push(MassProperties {
            id: MassPropertiesId::from(ids::data(kind!("mass_properties"), key)),
            target: InstanceTarget::new(PhysicsTarget::Definition {
                definition: target.clone(),
            }),
            mass: mass_value,
            density: density_value,
            center_of_mass: center_value,
            inertia: inertia_value,
            material,
        });
        for read in reads.all() {
            claims.extend(read.records.iter().copied());
            for &unit in &read.units {
                measures::claim_unit(exchange, unit, &mut claims, ctx)?;
            }
        }
    }
    Ok((claims, losses))
}

#[derive(Clone, Copy)]
enum SingleKind {
    Name,
    Density,
    Mass,
    CenterOfMass,
}

type SingleRead = (u64, u64, Value, Vec<u64>);
type MultiRead = (Value, Vec<u64>, Vec<u64>);

fn read_single_item(
    kind: SingleKind,
    exchange: &Exchange,
    geometry: &GeometryData,
    listed: &[(u64, Option<u64>)],
    ctx: &DecodeContext<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Result<SingleRead, &'static str>, CodecError> {
    let (rep, item, record) = match representation::single_property_item(exchange, listed) {
        Ok(found) => found,
        Err(reason) => return Ok(Err(reason)),
    };
    let parsed = match kind {
        SingleKind::Name => material_name(exchange, item, record, losses)
            .map(|name| (Value::Name(name), Vec::new())),
        SingleKind::Density => density(exchange, record, ctx)?,
        SingleKind::Mass => mass(exchange, record, ctx)?,
        SingleKind::CenterOfMass => center_of_mass(geometry, rep, item, record),
    };
    Ok(parsed.map(|(value, units)| (rep, item, value, units)))
}

fn single_property_representation(
    exchange: &Exchange,
    listed: &[(u64, Option<u64>)],
) -> Result<(u64, Vec<u64>), &'static str> {
    let Some(rep) = representation::single_property_representation(listed) else {
        return Err("it has no single property definition representation");
    };
    let record = exchange
        .records()
        .get(rep)
        .ok_or("its representation does not exist")?;
    let items: Vec<u64> = representation::items(record)
        .into_iter()
        .flatten()
        .collect();
    if items.is_empty() {
        return Err("its representation has no items");
    }
    Ok((rep, items))
}

fn material_name(
    exchange: &Exchange,
    id: u64,
    record: &RawRecord,
    losses: &mut Vec<LossNote>,
) -> Result<String, &'static str> {
    let item = record
        .partial("DESCRIPTIVE_REPRESENTATION_ITEM")
        .ok_or("its item is not a descriptive representation item")?;
    item.parameters
        .last()
        .and_then(|value| {
            decode_text(
                exchange,
                value,
                losses,
                id,
                "material name",
                StepLossCode::MetadataStringInvalid,
            )
        })
        .filter(|name| !name.trim().is_empty())
        .ok_or("its item states no material name in its description")
}

fn density(
    exchange: &Exchange,
    record: &RawRecord,
    ctx: &DecodeContext<'_>,
) -> Result<Result<(Value, Vec<u64>), &'static str>, CodecError> {
    if record.partial("MEASURE_REPRESENTATION_ITEM").is_none() {
        return Ok(Err("its item is not a measure representation item"));
    }
    let Some((value, unit)) = measures::value_and_unit(record) else {
        return Ok(Err("its measure states no number and unit"));
    };
    let Ok((scale, DENSITY)) = measures::canonical(exchange, unit, ctx)? else {
        return Ok(Err(
            "its unit is not one mass unit over the cube of one length unit",
        ));
    };
    Ok(PositiveReal::new(value * scale)
        .map(|density| (Value::Density(density), vec![unit]))
        .ok_or("its density is not a positive number"))
}

fn mass(
    exchange: &Exchange,
    record: &RawRecord,
    ctx: &DecodeContext<'_>,
) -> Result<Result<(Value, Vec<u64>), &'static str>, CodecError> {
    if record.partial("MEASURE_REPRESENTATION_ITEM").is_none() {
        return Ok(Err("its item is not a measure representation item"));
    }
    let Some((value, unit)) = measures::value_and_unit(record) else {
        return Ok(Err(
            "its measure states no number and unit (missing mass unit)",
        ));
    };
    let Ok((scale, MASS)) = measures::canonical(exchange, unit, ctx)? else {
        return Ok(Err("its unit is not a mass unit"));
    };
    Ok(PositiveReal::new(value * scale)
        .map(|mass| (Value::Mass(mass), vec![unit]))
        .ok_or("its mass is not a positive number"))
}

fn center_of_mass(
    geometry: &GeometryData,
    rep: u64,
    item_id: u64,
    record: &RawRecord,
) -> Result<(Value, Vec<u64>), &'static str> {
    let Some(point) = record.partial("CARTESIAN_POINT") else {
        return Err("its item is not a single cartesian point");
    };
    let coordinates = if record.simple_name() == Some("CARTESIAN_POINT") {
        point.parameters.get(1)
    } else {
        point.parameters.first()
    };
    let Some([x, y, z]) = coordinates.and_then(ValueExt::list) else {
        return Err("its centre of mass point does not state 3 coordinates");
    };
    let (Some(x), Some(y), Some(z)) = (x.number(), y.number(), z.number()) else {
        return Err("its centre of mass point coordinates are not numeric");
    };
    let scale = geometry.units.length([item_id, rep]).get();
    FinitePoint3::new(Point3::new(x * scale, y * scale, z * scale))
        .map(|pt| (Value::CenterOfMass(pt), Vec::new()))
        .ok_or("its centre of mass is not finite after unit conversion")
}

fn inertia(
    exchange: &Exchange,
    _rep: u64,
    items: &[u64],
    ctx: &DecodeContext<'_>,
) -> Result<Result<MultiRead, &'static str>, CodecError> {
    let mut moments = Vec::new();
    let mut placement_id = None;
    let mut records = Vec::new();
    let mut units = Vec::new();
    for &item_id in items {
        let Some(record) = exchange.records().get(item_id) else {
            return Ok(Err("its inertia representation references a missing item"));
        };
        if record.partial("AXIS2_PLACEMENT_3D").is_some() {
            if placement_id.is_some() {
                return Ok(Err("its inertia representation has multiple axis frames"));
            }
            placement_id = Some(item_id);
            records.push(item_id);
            continue;
        }
        if record.partial("MEASURE_REPRESENTATION_ITEM").is_none() {
            return Ok(Err(
                "its inertia item is not a measure representation item or axis frame",
            ));
        }
        let Some((value, unit)) = measures::value_and_unit(record) else {
            return Ok(Err(
                "its inertia measure states no number and unit (missing inertia unit)",
            ));
        };
        let Ok((scale, INERTIA)) = measures::canonical(exchange, unit, ctx)? else {
            return Ok(Err(
                "its inertia unit is not one mass unit times length squared",
            ));
        };
        let Some(moment) = NonNegativeReal::new(value * scale) else {
            return Ok(Err(
                "its principal moment of inertia is negative or non-finite",
            ));
        };
        moments.push(moment);
        records.push(item_id);
        units.push(unit);
    }
    let [m0, m1, m2] = match moments.as_slice() {
        [a, b, c] => [*a, *b, *c],
        _ => {
            return Ok(Err(
                "its inertia tensor is incomplete (expected 3 principal moments); absent components are never treated as zero",
            ));
        }
    };
    let axes = match placement_id {
        Some(id) => match decode_axis2_placement_rotation(exchange, id, &mut records) {
            Ok(transform) => Some(transform),
            Err(reason) => return Ok(Err(reason)),
        },
        None => None,
    };
    let mut inertia = PrincipalInertia::new([m0, m1, m2]);
    inertia.axes = axes;
    Ok(Ok((Value::Inertia(inertia), records, units)))
}

fn decode_axis2_placement_rotation(
    exchange: &Exchange,
    placement_id: u64,
    records: &mut Vec<u64>,
) -> Result<Transform, &'static str> {
    let record = exchange
        .records()
        .get(placement_id)
        .ok_or("its principal axes placement is missing")?;
    let partial = record
        .partial("AXIS2_PLACEMENT_3D")
        .ok_or("its principal axes item is not an AXIS2_PLACEMENT_3D")?;
    let origin_id = partial.parameters.get(1).and_then(ValueExt::reference);
    if let Some(origin_id) = origin_id {
        records.push(origin_id);
    }
    let read_dir = |param_idx: usize, records: &mut Vec<u64>| -> Result<[f64; 3], &'static str> {
        let dir_id = partial
            .parameters
            .get(param_idx)
            .and_then(ValueExt::reference)
            .ok_or("its principal axes direction is missing")?;
        records.push(dir_id);
        let dir_rec = exchange
            .records()
            .get(dir_id)
            .ok_or("its principal axes direction record is missing")?;
        let dir = dir_rec
            .partial("DIRECTION")
            .ok_or("its principal axes item is not a DIRECTION")?;
        let [x, y, z] = dir
            .parameters
            .get(1)
            .and_then(ValueExt::list)
            .ok_or("its principal axes direction has no 3 components")?
        else {
            return Err("its principal axes direction has no 3 components");
        };
        let v = [
            x.number().ok_or("non-numeric direction component")?,
            y.number().ok_or("non-numeric direction component")?,
            z.number().ok_or("non-numeric direction component")?,
        ];
        let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if !len.is_finite() || len <= AXIS_VECTOR_MIN_LENGTH {
            return Err("its principal axes direction has zero length");
        }
        Ok([v[0] / len, v[1] / len, v[2] / len])
    };
    let z = read_dir(2, records)?;
    let x_raw = read_dir(3, records)?;
    let dot = x_raw[0] * z[0] + x_raw[1] * z[1] + x_raw[2] * z[2];
    let x_proj = [
        x_raw[0] - dot * z[0],
        x_raw[1] - dot * z[1],
        x_raw[2] - dot * z[2],
    ];
    let x_len = (x_proj[0] * x_proj[0] + x_proj[1] * x_proj[1] + x_proj[2] * x_proj[2]).sqrt();
    if !x_len.is_finite() || x_len <= AXIS_VECTOR_MIN_LENGTH {
        return Err("its principal axes X and Z directions are parallel");
    }
    let x = [x_proj[0] / x_len, x_proj[1] / x_len, x_proj[2] / x_len];
    let y = [
        z[1] * x[2] - z[2] * x[1],
        z[2] * x[0] - z[0] * x[2],
        z[0] * x[1] - z[1] * x[0],
    ];
    Transform::affine([
        [x[0], y[0], z[0], 0.0],
        [x[1], y[1], z[1], 0.0],
        [x[2], y[2], z[2], 0.0],
    ])
    .ok_or("its principal axes matrix is not a valid transform")
}

fn applicability_relationships(exchange: &Exchange) -> BTreeMap<u64, Vec<(u64, u64)>> {
    let mut map = BTreeMap::<u64, Vec<(u64, u64)>>::new();
    for (rel_id, record) in exchange.entities("REPRESENTATION_RELATIONSHIP") {
        let Some(partial) = record.partial("REPRESENTATION_RELATIONSHIP") else {
            continue;
        };
        let is_applicability = partial
            .parameters
            .first()
            .and_then(|v| {
                string_text(exchange, v, rel_id, "relationship")
                    .ok()
                    .flatten()
            })
            .is_some_and(|name| {
                name.eq_ignore_ascii_case("applicability interval")
                    || name.eq_ignore_ascii_case("temperature interval")
            });
        if !is_applicability {
            continue;
        }
        let (Some(rep1), Some(rep2)) = (
            partial.parameters.get(2).and_then(ValueExt::reference),
            partial.parameters.get(3).and_then(ValueExt::reference),
        ) else {
            continue;
        };
        map.entry(rep2).or_default().push((rel_id, rep1));
    }
    map
}

fn thermal_expansion(
    exchange: &Exchange,
    rep_id: u64,
    items: &[u64],
    desc_meta: Option<&str>,
    env_relationships: &BTreeMap<u64, Vec<(u64, u64)>>,
    losses: &mut Vec<LossNote>,
) -> Result<(Value, Vec<u64>, Vec<u64>), &'static str> {
    let mut coeffs = Vec::new();
    let mut records = Vec::new();
    let mut units = Vec::new();
    for &item_id in items {
        let Some(record) = exchange.records().get(item_id) else {
            return Err("its thermal expansion representation references a missing item");
        };
        if record.partial("MEASURE_REPRESENTATION_ITEM").is_none() {
            return Err("its thermal expansion item is not a measure representation item");
        }
        let Some((value, unit)) = measures::value_and_unit(record) else {
            return Err("its thermal expansion measure states no number and unit");
        };
        let Some(scale) = inv_kelvin_scale(exchange, unit) else {
            return Err("its thermal expansion unit is not reciprocal temperature (K^-1)");
        };
        let Some(coeff) = FiniteReal::new(value * scale) else {
            return Err("its thermal expansion coefficient is not finite");
        };
        coeffs.push(coeff);
        records.push(item_id);
        units.push(unit);
    }
    let [a0, a1, a2] = match coeffs.as_slice() {
        [a, b, c] => [*a, *b, *c],
        _ => {
            return Err(
                "its thermal expansion tensor is incomplete (expected 3 components); absent components are never treated as zero",
            );
        }
    };
    let rep_name = exchange
        .records()
        .get(rep_id)
        .and_then(representation::parameters)
        .and_then(|p| p.first())
        .and_then(|v| {
            decode_text(
                exchange,
                v,
                losses,
                rep_id,
                "thermal expansion representation name",
                StepLossCode::MetadataStringInvalid,
            )
        })
        .unwrap_or_default();
    let axes = if rep_name.ends_with(":wood_grain") {
        MaterialAxes::WoodGrain
    } else {
        MaterialAxes::Principal
    };

    let Some(linked_envs) = env_relationships.get(&rep_id) else {
        return Err(
            "its environment or temperature applicability condition is missing (unresolved condition)",
        );
    };
    let mut conditions = MaterialConditions::default();
    let mut found_temp = false;
    for &(rel_id, env_rep_id) in linked_envs {
        records.push(rel_id);
        records.push(env_rep_id);
        let Some(env_rec) = exchange.records().get(env_rep_id) else {
            continue;
        };
        for item_id in representation::items(env_rec).into_iter().flatten() {
            let Some(item_rec) = exchange.records().get(item_id) else {
                continue;
            };
            let item_name = item_rec
                .partial("MEASURE_REPRESENTATION_ITEM")
                .and_then(|p| p.parameters.first())
                .and_then(|v| {
                    string_text(exchange, v, item_id, "temperature")
                        .ok()
                        .flatten()
                })
                .unwrap_or_default()
                .to_ascii_lowercase();
            let Some((value, unit)) = measures::value_and_unit(item_rec) else {
                return Err("its temperature condition states no number and unit");
            };
            let Some(kelvin) = to_kelvin(exchange, unit, value) else {
                return Err("its temperature condition unit is not kelvin or celsius");
            };
            let Some(temp) = PositiveReal::new(kelvin) else {
                return Err("its temperature condition is not positive in kelvin");
            };
            match item_name.as_str() {
                "min temperature" => {
                    conditions.temperature_range.get_or_insert([None, None])[0] = Some(temp);
                    found_temp = true;
                }
                "max temperature" => {
                    conditions.temperature_range.get_or_insert([None, None])[1] = Some(temp);
                    found_temp = true;
                }
                "temperature" => {
                    conditions.temperature = Some(temp);
                    found_temp = true;
                }
                _ => {}
            }
            records.push(item_id);
            units.push(unit);
        }
    }
    if !found_temp {
        return Err(
            "its environment applicability interval contains no temperature bound (unresolved condition)",
        );
    }
    if let Some([Some(low), Some(high)]) = conditions.temperature_range {
        if low.get() > high.get() {
            return Err("its temperature applicability interval is reversed");
        }
    }
    let (source, basis) = parse_property_metadata(desc_meta);
    Ok((
        Value::ThermalExpansion(ThermalExpansionRead {
            axes,
            expansion: [a0, a1, a2],
            conditions,
            source,
            basis,
        }),
        records,
        units,
    ))
}

fn inv_kelvin_scale(exchange: &Exchange, unit_id: u64) -> Option<f64> {
    let record = exchange.records().get(unit_id)?;
    let elements = record
        .partial("DERIVED_UNIT")
        .and_then(|p| p.parameters.first())
        .and_then(ValueExt::list)?;
    let [elem_val] = elements else {
        return None;
    };
    let elem = exchange.records().get(elem_val.reference()?)?;
    let elem = elem.partial("DERIVED_UNIT_ELEMENT")?;
    let base_id = elem.parameters.first()?.reference()?;
    let exponent = elem.parameters.get(1)?.number()?;
    if (exponent + 1.0).abs() > EXPONENT_MATCH_TOLERANCE {
        return None;
    }
    if is_kelvin_unit(exchange, base_id) {
        Some(1.0)
    } else {
        None
    }
}

fn is_kelvin_unit(exchange: &Exchange, unit_id: u64) -> bool {
    let Some(record) = exchange.records().get(unit_id) else {
        return false;
    };
    record.partial("THERMODYNAMIC_TEMPERATURE_UNIT").is_some()
        && record.partial("SI_UNIT").is_some_and(|si| {
            si.parameters
                .first()
                .and_then(ValueExt::enumeration)
                .is_none()
                && si.parameters.get(1).and_then(ValueExt::enumeration) == Some("KELVIN")
        })
}

fn to_kelvin(exchange: &Exchange, unit_id: u64, value: f64) -> Option<f64> {
    if is_kelvin_unit(exchange, unit_id) {
        return Some(value);
    }
    let record = exchange.records().get(unit_id)?;
    let cbu = record.partial("CONVERSION_BASED_UNIT")?;
    let name = cbu
        .parameters
        .first()
        .and_then(|v| string_text(exchange, v, unit_id, "unit").ok().flatten())?;
    if name.eq_ignore_ascii_case("CELSIUS") || name.eq_ignore_ascii_case("DEGREE CELSIUS") {
        Some(value + 273.15)
    } else {
        None
    }
}

fn parse_property_metadata(meta: Option<&str>) -> (Option<String>, Option<MaterialBasis>) {
    let Some(meta) = meta else {
        return (None, None);
    };
    let mut source = None;
    let mut basis = None;
    for part in meta.split(';') {
        if let Some(s) = part.strip_prefix("source=") {
            if !s.trim().is_empty() {
                source = Some(s.to_owned());
            }
        } else if let Some(b) = part.strip_prefix("basis=") {
            basis = match b {
                "minimum" => Some(MaterialBasis::Minimum),
                "typical" => Some(MaterialBasis::Typical),
                "nominal" => Some(MaterialBasis::Nominal),
                "characteristic" => Some(MaterialBasis::Characteristic),
                "a_basis" => Some(MaterialBasis::ABasis),
                "b_basis" => Some(MaterialBasis::BBasis),
                "maximum" => Some(MaterialBasis::Maximum),
                _ => None,
            };
        }
    }
    (source, basis)
}

#[cfg(test)]
mod tests;
