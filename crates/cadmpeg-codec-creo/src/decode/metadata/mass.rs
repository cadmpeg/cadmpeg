// SPDX-License-Identifier: Apache-2.0
//! `BasicText` material, density, and units, and stored material assignments.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::fields::{Token, Walker};
use super::{section, Notes};
use crate::container::ContainerScan;
use crate::loss::CreoLossCode;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::physics::{MassProperties, PhysicalMaterial, PhysicsTarget};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::scalar::PositiveReal;
use std::collections::{BTreeMap, BTreeSet};

fn unit(kind: i64, name: &[u8]) -> Option<(f64, Option<cadmpeg_ir::design::units::UnitSymbol>)> {
    use cadmpeg_ir::design::units::UnitSymbol::{Cm, In, Kg, Lb, Mm, G, M, S};
    Some(match (kind, name) {
        (0, b"MM") => (1.0, Some(Mm)),
        (0, b"CM") => (10.0, Some(Cm)),
        (0, b"M") => (1000.0, Some(M)),
        (0, b"INCH") => (25.4, Some(In)),
        (1, b"KILOGRAM") => (1.0, Some(Kg)),
        (1, b"GRAM") => (0.001, Some(G)),
        (1, b"LBM" | b"POUND") => (0.453_592_37, Some(Lb)),
        (1, b"TONNE") => (1000.0, None),
        (2, b"SECS") => (1.0, Some(S)),
        _ => return None,
    })
}
fn material(
    ir: &mut CadIr,
    name: &str,
    density: Option<PositiveReal>,
) -> Result<cadmpeg_ir::ids::PhysicalMaterialId, CodecError> {
    if let Some(found) = ir
        .model
        .physical_materials
        .iter()
        .find(|material| material.name.as_deref() == Some(name))
    {
        return Ok(found.id.clone());
    }
    let id: cadmpeg_ir::ids::PhysicalMaterialId = crate::identity::compose_checked(
        &cadmpeg_ir::identity_namespace!("creo", "metadata", "material"),
        ir.model.physical_materials.len(),
    )?;
    ir.model.physical_materials.push(PhysicalMaterial {
        name: Some(name.to_owned()),
        density,
        ..PhysicalMaterial::new(id.clone())
    });
    Ok(id)
}
fn bodies(scan: &ContainerScan<'_>, ir: &CadIr) -> BTreeMap<u32, cadmpeg_ir::ids::BodyId> {
    let mut found = BTreeMap::<u32, BTreeSet<cadmpeg_ir::ids::BodyId>>::new();
    let owners = ir.geometry.body_owners();
    let present: BTreeSet<_> = ir.geometry.bodies.iter().map(|body| &body.id).collect();
    let mut owned = BTreeMap::<_, BTreeSet<_>>::new();
    for face in &ir.geometry.faces {
        let Some(body) = owners.of_face(face).filter(|body| present.contains(body)) else {
            continue;
        };
        let surface =
            crate::identity::numbered_identity(face.surface.as_str(), "creo:visibgeom:surface#");
        let owner = cadmpeg_core::decode::exactly_one(
            scan.surfaces
                .row_owners
                .iter()
                .filter(|row| Some(row.surface_id) == surface),
        )
        .map(|row| row.owner);
        owned.entry(body).or_default().insert(owner);
    }
    for (body, owners) in owned {
        if owners.len() != 1 {
            continue;
        }
        if let Some(Some(crate::surface::owners::SurfaceOwner::Body(mut owner))) =
            owners.first().copied()
        {
            if let [0, 0xf5, high @ 0x80..=0xbf, low] = owner.to_be_bytes() {
                if let Some(decoded) = u32::from(high & 0x3f)
                    .checked_mul(256)
                    .and_then(|shifted| shifted.checked_add(u32::from(low)))
                {
                    owner = decoded;
                }
            }
            found.entry(owner).or_default().insert(body.clone());
        }
    }
    found
        .into_iter()
        .filter(|(_, bodies)| bodies.len() == 1)
        .filter_map(|(owner, bodies)| bodies.into_iter().next().map(|body| (owner, body)))
        .collect()
}

fn unread(notes: &mut Notes, reason: &'static str) {
    notes.add(CreoLossCode::MetadataUnread, reason);
}

/// Whether a field of the mass record states a calculated result: a revision,
/// or a measure that is not zero.
fn states_result(name: &[u8], token: Token<'_>) -> bool {
    match (name, token) {
        (b"revnum" | b"vrevnum", Token::Integer(revision)) => revision.is_some(),
        (b"value" | b"mass" | b"volume" | b"aver_density" | b"surfarea", Token::Real(measure)) => {
            measure != Some(0.0)
        }
        _ => false,
    }
}

pub(super) fn transfer(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    ir: &mut CadIr,
    notes: &mut Notes,
    attributes: Option<&crate::attributes::AttributeTable<'_>>,
) -> Result<(), CodecError> {
    let mut density = None;
    let mut relative_density = None;
    let (mut initialized, mut relative, mut material_name) = (None, None, None);
    let mut units = BTreeMap::new();
    let mut complete = false;
    let mut calculated = false;
    let mut density_mode = false;
    let mut result_mode = false;
    if let Some(mut walker) = section(scan, "BasicText").and_then(Walker::new) {
        let (mut unit_name, mut unit_mode) = (&b""[..], false);
        loop {
            let Some((field, token)) = walker.event() else {
                unread(notes, "BasicText mass or unit records are incomplete");
                break;
            };
            let Some(name) = walker.name(field) else {
                break;
            };
            if matches!(token, Token::Open | Token::Array(_)) {
                density_mode = matches!(name, b"gen_mass_prop_data" | b"p_leg_dens_data");
                if matches!(name, b"p_calc_obj_mp" | b"mass_prop_ptr") {
                    result_mode = true;
                } else if !matches!(
                    name,
                    b"mass" | b"volume" | b"aver_density" | b"surfarea" | b"cg" | b"inertia"
                ) {
                    result_mode = false;
                }
            }
            if name == b"p_unit_info" {
                complete = (0..=2).all(|kind| units.contains_key(&kind));
                if !complete {
                    unread(notes, "The unit array has missing or repeated kinds");
                }
                break;
            }
            if name == b"unit_arr" {
                if !matches!(token, Token::Array(3) | Token::Open) {
                    unread(notes, "The unit array does not declare three entries");
                    break;
                }
                unit_mode = true;
            }
            calculated |= result_mode && states_result(name, token);
            match (name, token) {
                (b"density", Token::Real(value)) if density_mode => density = value,
                (b"rel_density", Token::Real(value)) if density_mode => relative_density = value,
                (b"init_dens", Token::Integer(value)) if density_mode => initialized = value,
                (b"init_rel_dens", Token::Integer(value)) if density_mode => relative = value,
                (b"mat_name_ptr", Token::Text(value)) => {
                    material_name = std::str::from_utf8(value).ok();
                    if material_name.is_some_and(|name| !name.is_empty() && name.trim().is_empty())
                    {
                        material_name = None;
                    }
                    if material_name.is_none() {
                        unread(
                            notes,
                            "The part material name is not nonblank UTF-8 and is left out",
                        );
                    }
                }
                (b"name", Token::Text(value)) if unit_mode => unit_name = value,
                (b"unit_type", Token::Integer(Some(kind))) if unit_mode => {
                    if units.insert(kind, unit_name).is_some() {
                        units.clear();
                        unread(notes, "Unit kinds repeat");
                        break;
                    }
                    if unit(kind, unit_name).is_none() {
                        notes.add(
                            CreoLossCode::MetadataUnitUnresolved,
                            "Unit names of the part are not known",
                        );
                    }
                    unit_name = b"";
                }
                _ => {}
            }
        }
    } else if section(scan, "BasicText").is_some() {
        unread(notes, "BasicText has no readable root field");
    }
    if calculated {
        unread(
            notes,
            "A calculated mass result is stored and is left out: its validity is not read",
        );
    }
    let scale = |kind| units.get(&kind).and_then(|name| unit(kind, name));
    let density =
        if complete
            && initialized == Some(1)
            && relative == Some(0)
            && relative_density == Some(0.0)
        {
            let converted = density.zip(scale(0)).zip(scale(1)).and_then(
                |((value, (length, _)), (mass, _))| {
                    PositiveReal::new(value * mass / length.powi(3))
                },
            );
            if converted.is_some() {
                notes.add(
                    CreoLossCode::MetadataDensityFlagAssumed,
                    "init_dens = 1 is assumed to mark a set density",
                );
            } else {
                unread(
                    notes,
                    "A set density has no positive finite value in understood units",
                );
            }
            converted
        } else {
            if (initialized.is_some()
                || density.is_some()
                || relative.is_some()
                || relative_density.is_some())
                && (initialized != Some(0)
                    || density != Some(0.0)
                    || relative != Some(0)
                    || relative_density != Some(0.0))
            {
                unread(
                    notes,
                    "Density flags or relative density do not define an absolute density",
                );
            }
            None
        };
    let definition = super::super::root_definition(ctx, ir)?;
    if let Some(length) = scan
        .framing
        .principal_unit
        .and_then(crate::legacy::PrincipalUnitSystem::length_unit)
        .or_else(|| {
            if complete {
                scale(0).and_then(|(_, symbol)| symbol)
            } else {
                None
            }
        })
    {
        definition
            .units
            .get_or_insert_with(|| cadmpeg_ir::design::units::UnitSystem::new(length));
    }
    if let Some(record) = definition.units.as_mut().filter(|_| complete) {
        record.mass = scale(1).and_then(|(_, symbol)| symbol);
        record.time = scale(2).and_then(|(_, symbol)| symbol);
        if let Some((_, None)) = scale(1) {
            notes.add(
                CreoLossCode::MetadataUnitUnresolved,
                "The mass unit of the part has no neutral unit symbol",
            );
        }
    }
    let master = material_name.filter(|name| !name.is_empty() && *name != "PTC_SYSTEM_MTRL_PROPS");
    if let Some(name) = master {
        material(ir, name, density)?;
    }
    let unnamed = density.filter(|_| master.is_none());
    if unnamed.is_some() && scan.framing.declared_body_count != Some(1) {
        unread(
            notes,
            "A set density has no material name and no single body and is left out",
        );
    }
    if let Some(density) = unnamed.filter(|_| scan.framing.declared_body_count == Some(1)) {
        let definition = super::super::root_definition(ctx, ir)?.id.clone();
        let id = crate::identity::compose_checked(
            &cadmpeg_ir::identity_namespace!("creo", "metadata", "mass"),
            "density",
        )?;
        let mut record = MassProperties::new(
            id,
            InstanceTarget::new(PhysicsTarget::Definition { definition }),
        );
        record.density = Some(density);
        ir.model.mass_properties.push(record);
    }
    let Some(attributes) = attributes else {
        if master.is_some() {
            unread(notes, "The part material has no stored body assignment");
        }
        return Ok(());
    };
    let Ok(rows) = attributes else {
        unread(notes, "Material assignment attributes are incomplete");
        return Ok(());
    };
    let bodies = bodies(scan, ir);
    let assigned: Vec<_> = rows
        .iter()
        .flatten()
        .filter(|row| row.name == b"PTC_ASSIGNED_MATERIAL")
        .collect();
    for row in &assigned {
        let name = match row.value {
            crate::attributes::Value::Text(bytes) => std::str::from_utf8(bytes).ok(),
            _ => None,
        }
        .and_then(|name| {
            if name == "PTC_MASTER_MATERIAL" {
                material_name
            } else {
                Some(name)
            }
        });
        if matches!(name, Some("" | "PTC_SYSTEM_MTRL_PROPS")) {
            continue;
        }
        let Some(name) = name.filter(|name| !name.trim().is_empty()) else {
            unread(notes, "A material assignment name is unread");
            continue;
        };
        let material = material(ir, name, if Some(name) == master { density } else { None })?;
        let body = row
            .owner
            .filter(|_| row.owner_type == Some(98))
            .and_then(|owner| bodies.get(&owner));
        let unique = assigned
            .iter()
            .filter(|other| other.owner == row.owner && other.owner_type == row.owner_type)
            .take(2)
            .count()
            == 1;
        let (Some(body), true) = (body, unique) else {
            unread(
                notes,
                "A material assignment has no unique stored body identifier or material name",
            );
            continue;
        };
        let id = crate::identity::compose_checked(
            &cadmpeg_ir::identity_namespace!("creo", "metadata", "mass"),
            row.offset,
        )?;
        let mut record = MassProperties::new(
            id,
            InstanceTarget::new(PhysicsTarget::Body { body: body.clone() }),
        );
        record.material = Some(material);
        ir.model.mass_properties.push(record);
    }
    if master.is_some() && ir.model.mass_properties.is_empty() {
        unread(notes, "The part material has no stored body assignment");
    }
    Ok(())
}

#[cfg(test)]
mod tests;
