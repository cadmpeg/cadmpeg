// SPDX-License-Identifier: Apache-2.0
//! The material and the density of a part document
//! (`docs/formats/solidedge.md` §2.3).
//!
//! The material property set names the material, and the variable table of
//! §15.1 stores the density. A mass and a volume that `PartsLiteData` stores
//! are the check of that density.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_container::property_set::frame::{PropertySetStream, Section};
use cadmpeg_container::property_set::value::{Value, ValueHeader, CODE_PAGE_UTF16, VT_LPWSTR};
use cadmpeg_core::decode::insert_unique_with;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{
    AttributeId, BodyId, MassPropertiesId, PhysicalMaterialId, ProductDefinitionId,
};
use cadmpeg_ir::physics::{
    MassProperties, PhysicalMaterial, PhysicsTarget, KG_PER_M3_TO_KG_PER_MM3,
};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveReal;

use crate::container::DocStreams;
use crate::layout::material_set_header as header;
use crate::loss::SolidEdgeLossCode;
use crate::sheet_metal;

pub(crate) const STREAM: &str = "\u{5}K4teagxwOttdbfkuIaamtae3Ie";

const NAME: u32 = 3;
const FACE_STYLE: u32 = 20;
const FACE_STYLE_NAME: &str = "Face Style";
/// The other named properties of §2.3.
const PROPERTIES: [(u32, &str); 11] = [
    (FACE_STYLE, FACE_STYLE_NAME),
    (21, "Fill Style"),
    (22, "Virtual Style"),
    (24, "Coef. of Thermal Exp"),
    (25, "Thermal Conductivity"),
    (26, "Specific Heat"),
    (27, "Modulus of Elasticity"),
    (28, "Poisson's Ratio"),
    (29, "Yield Stress"),
    (30, "Ultimate Stress"),
    (31, "Elongation"),
];
/// The property type of an IEEE 754 binary64 value.
const TYPE_REAL: u16 = 5;

const UNIT_MASS: u32 = 3;
const UNIT_VOLUME: u32 = 56;

const DENSITY_AGREEMENT: f64 = 1.0e-6;

#[derive(Debug, Default)]
struct Stored {
    name: String,
    properties: Vec<(u32, &'static str, AttributeValue)>,
    unread: Vec<&'static str>,
}

/// The set properties of a stated material that have no neutral field, and
/// the face style among them.
#[derive(Debug, Default)]
pub(crate) struct Untyped {
    names: Vec<&'static str>,
    pub(crate) face_style: Option<String>,
}

impl Untyped {
    /// Charges the properties that stay attributes only. The face style is
    /// not one of them when each body of `bodies` is bound to the appearance
    /// that it names.
    pub(crate) fn charge(self, bodies: &[BodyId], ir: &CadIr, losses: &mut Vec<LossNote>) {
        let bound = self.face_style.as_ref().is_some_and(|style| {
            !bodies.is_empty() && bodies.iter().all(|body| shows_style(ir, body, style))
        });
        let names: Vec<_> = self
            .names
            .into_iter()
            .filter(|name| !bound || *name != FACE_STYLE_NAME)
            .collect();
        if !names.is_empty() {
            losses.push(SolidEdgeLossCode::MaterialPropertyUntyped.note(format!(
                "material properties without a neutral field stay attributes of the material, \
                 with the stored values: {}",
                names.join(", ")
            )));
        }
    }
}

/// Whether `body` is bound to an appearance with the name `style`.
fn shows_style(ir: &CadIr, body: &BodyId, style: &str) -> bool {
    ir.model
        .appearance_bindings
        .iter()
        .filter(|binding| {
            matches!(&binding.target.entity, AppearanceTarget::Body(bound) if bound == body)
        })
        .any(|binding| {
            ir.model.appearances.iter().any(|appearance| {
                appearance.id == binding.appearance && appearance.name.as_deref() == Some(style)
            })
        })
}

pub(crate) fn mass_per_volume(bytes: &[u8]) -> Option<f64> {
    let mass = variable(bytes, "Mass", UNIT_MASS)?;
    let volume = variable(bytes, "Volume", UNIT_VOLUME)?;
    (mass > 0.0 && volume > 0.0)
        .then(|| mass / volume)
        .filter(|density| density.is_finite())
}

fn variable(bytes: &[u8], name: &str, unit: u32) -> Option<f64> {
    let units = u32::try_from(name.encode_utf16().count()).ok()?;
    let mut pattern = units.to_le_bytes().to_vec();
    pattern.extend(name.encode_utf16().flat_map(u16::to_le_bytes));
    pattern.extend_from_slice(&unit.to_le_bytes());
    let mut values = bytes
        .windows(pattern.len())
        .enumerate()
        .filter(|(_, window)| *window == pattern)
        .filter_map(|(at, _)| {
            let zero = View::u32_le_at(bytes, at.checked_sub(8)?)?;
            if zero != 0 {
                return None;
            }
            View::f64_le_at(bytes, at.checked_add(pattern.len())?)
        });
    let value = values.next()?;
    values.next().is_none().then_some(value)
}

fn property_set(
    ctx: &DecodeContext<'_>,
    stream: View<'_>,
) -> Result<Result<Stored, String>, CodecError> {
    let parsed = match PropertySetStream::read(stream) {
        Ok(parsed) => parsed,
        Err(fault) => return Ok(Err(fault.reason().to_owned())),
    };
    let Some(first) = parsed.sections().next() else {
        return Ok(Err("the property set has no sections".into()));
    };
    if first.fmtid != header::FORMAT_IDENTIFIER_VALUE {
        return Ok(Err("the first section is not the material section".into()));
    }
    let section = match Section::read(stream, first.offset) {
        Ok(section) => section,
        Err(fault) => return Ok(Err(fault.reason().to_owned())),
    };
    let slots = match section.slots(ctx) {
        Ok(slots) => slots,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => return Ok(Err(error.to_string())),
    };
    let mut name: Option<String> = None;
    let mut entries: BTreeMap<(u32, &'static str), Option<AttributeValue>> = BTreeMap::new();
    for slot in slots.iter() {
        if slot.id == NAME {
            if name.is_some() {
                return Ok(Err(
                    "the property set lists the material name more than once".into(),
                ));
            }
            let Some(AttributeValue::String(text)) = value(slot.view) else {
                return Ok(Err("the material name does not read".into()));
            };
            name = Some(text);
        } else if let Some((_, prop_name)) = PROPERTIES.iter().find(|(known, _)| *known == slot.id)
        {
            // A repeated property is unread, as one that does not decode is.
            insert_unique_with(&mut entries, (slot.id, *prop_name), || value(slot.view));
        }
    }
    let Some(name) = name else {
        return Ok(Err("the property set stores no material name".into()));
    };
    let mut found = Stored {
        name,
        properties: Vec::new(),
        unread: Vec::new(),
    };
    for ((id, prop_name), decoded) in entries {
        match decoded {
            Some(value) => found.properties.push((id, prop_name, value)),
            None => found.unread.push(prop_name),
        }
    }
    Ok(Ok(found))
}

fn value(mut slot: View<'_>) -> Option<AttributeValue> {
    let header = ValueHeader::read_padded(&mut slot).ok()?;
    match header.type_code {
        TYPE_REAL => match Value::read(&mut slot, header.type_code, CODE_PAGE_UTF16).ok()? {
            Value::Float(real) => AttributeValue::float(real),
            _ => None,
        },
        VT_LPWSTR => match Value::read(&mut slot, header.type_code, CODE_PAGE_UTF16).ok()? {
            Value::Text(text) => text.decode().ok().map(AttributeValue::String),
            _ => None,
        },
        _ => None,
    }
}

fn is_set(value: &AttributeValue) -> bool {
    match value {
        AttributeValue::String(text) => !text.is_empty(),
        AttributeValue::Float(real) => real.get().abs() > 0.0,
        _ => true,
    }
}

fn table_density<'a>(
    ctx: &DecodeContext<'a>,
    member: &DocStreams<'_, 'a>,
) -> Result<Result<Option<f64>, String>, CodecError> {
    let Some(entry) = member.stream(sheet_metal::STREAM) else {
        return Ok(Ok(None));
    };
    match member.open(ctx, entry) {
        Ok(table) => Ok(sheet_metal::density(table.window())),
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Err(error) => Ok(Err(error.to_string())),
    }
}

pub(crate) fn project<'a>(
    ctx: &DecodeContext<'a>,
    member: &DocStreams<'_, 'a>,
    mass_per_volume: Option<f64>,
    bodies: &[BodyId],
    definition: &ProductDefinitionId,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<Untyped, CodecError> {
    let Some(stream) = member.stream(STREAM) else {
        return Ok(Untyped::default());
    };
    let stored = match member.open(ctx, stream) {
        Ok(stream) => property_set(ctx, stream)?,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => Err(error.to_string()),
    }
    .unwrap_or_else(|reason| {
        losses.push(SolidEdgeLossCode::MaterialRecordUnread.note(format!(
            "the material property set does not read: {reason}; the part states no material name"
        )));
        Stored::default()
    });
    let density = density(ctx, member, mass_per_volume, &stored, losses)?;
    let (material, untyped) = material(ctx, stored, ir, losses)?;
    if material.is_none() && density.is_none() {
        return Ok(untyped);
    }
    let targets: Vec<_> = if bodies.is_empty() {
        vec![PhysicsTarget::Definition {
            definition: definition.clone(),
        }]
    } else {
        bodies
            .iter()
            .map(|body| PhysicsTarget::Body { body: body.clone() })
            .collect()
    };
    ctx.charge_entities(
        u64_from_index(targets.len()),
        "project Solid Edge mass properties",
    )?;
    for (rank, target) in targets.into_iter().enumerate() {
        ir.model.mass_properties.push(MassProperties {
            id: MassPropertiesId::compose(
                &cadmpeg_ir::identity_namespace!("solidedge", "model", "mass-properties"),
                u64_from_index(rank),
            ),
            target: InstanceTarget::new(target),
            mass: None,
            density,
            center_of_mass: None,
            inertia: None,
            material: material.clone(),
        });
    }
    Ok(untyped)
}

fn density<'a>(
    ctx: &DecodeContext<'a>,
    member: &DocStreams<'_, 'a>,
    mass_per_volume: Option<f64>,
    stored: &Stored,
    losses: &mut Vec<LossNote>,
) -> Result<Option<PositiveReal>, CodecError> {
    let table = match table_density(ctx, member)? {
        Ok(density) => density,
        Err(reason) => {
            losses.push(SolidEdgeLossCode::MaterialDensityUnread.note(format!(
                "the variable table does not read: {reason}; the part states no density"
            )));
            return Ok(None);
        }
    };
    let density = table.and_then(|value| PositiveReal::new(value * KG_PER_M3_TO_KG_PER_MM3));
    match (table, density) {
        (Some(table), Some(_)) => {
            if let Some(other) = mass_per_volume
                .filter(|other| (other - table).abs() > DENSITY_AGREEMENT * table.abs())
            {
                losses.push(SolidEdgeLossCode::MaterialDensityDisagrees.note(format!(
                    "the variable table stores the density {table} kg/m^3 and the stored mass and \
                     volume give {other} kg/m^3; the density of the variable table is stated, and \
                     the mass and the volume are assumed to be out of date"
                )));
            }
        }
        (table, _) => {
            // A stored zero states no density.
            if !stored.name.is_empty() || table.is_some_and(|value| value != 0.0) {
                let reason = match table {
                    Some(value) => format!("the variable table stores the density {value}"),
                    None => "the document stores no density variable".to_owned(),
                };
                losses.push(
                    SolidEdgeLossCode::MaterialDensityUnread
                        .note(format!("{reason}; the material of the part has no density")),
                );
            }
        }
    }
    Ok(density)
}

fn material(
    ctx: &DecodeContext<'_>,
    stored: Stored,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(Option<PhysicalMaterialId>, Untyped), CodecError> {
    let Stored {
        name,
        properties,
        unread,
    } = stored;
    let set: Vec<_> = properties
        .iter()
        .filter(|(_, _, value)| is_set(value))
        .map(|(_, name, _)| *name)
        .collect();
    if !unread.is_empty() {
        losses.push(SolidEdgeLossCode::MaterialPropertyUnread.note(format!(
            "material properties do not read: {}",
            unread.join(", ")
        )));
    }
    if name.is_empty() {
        if !set.is_empty() {
            losses.push(SolidEdgeLossCode::MaterialPropertyUnread.note(format!(
                "the document names no material and stores material properties, which are not \
                 transferred: {}",
                set.join(", ")
            )));
        }
        return Ok((None, Untyped::default()));
    }
    let untyped = Untyped {
        names: set,
        face_style: properties
            .iter()
            .find_map(|(property, _, value)| match value {
                AttributeValue::String(style) if *property == FACE_STYLE && !style.is_empty() => {
                    Some(style.clone())
                }
                _ => None,
            }),
    };
    let entity_count = u64_from_index(properties.len())
        .checked_add(1_u64)
        .ok_or_else(|| CodecError::Malformed("material entity count overflow".into()))?;
    ctx.charge_entities(entity_count, "project Solid Edge material")?;
    let id = PhysicalMaterialId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "physical-material"),
        cadmpeg_ir::identity_key!("root"),
    );
    ir.model.physical_materials.push(PhysicalMaterial {
        name: Some(name),
        ..PhysicalMaterial::new(id.clone())
    });
    for (property, name, value) in properties {
        ir.model.attributes.push(SourceAttribute {
            values: vec![Some(value)],
            ..SourceAttribute::new(
                AttributeId::compose(
                    &cadmpeg_ir::identity_namespace!("solidedge", "model", "material-property"),
                    u64::from(property),
                ),
                AttributeTarget::Record {
                    arena: cadmpeg_core::nonblank_literal!("physical_materials"),
                    id: id.clone().into(),
                }
                .into(),
                name.to_owned(),
            )
        });
    }
    Ok((Some(id), untyped))
}

#[cfg(test)]
pub(crate) mod tests;
