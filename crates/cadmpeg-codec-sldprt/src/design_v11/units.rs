// SPDX-License-Identifier: Apache-2.0
//! The part's length unit and length precision: the length unit object of
//! the `moUnitsTable_c` each configuration's `moPart_c` writes in
//! `Contents/Config-N` (`docs/formats/sldprt.md`).

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::units::UnitSymbol;

use crate::container::{is_configuration, ContainerScan, Section};
use crate::declaration::declaration_at;
use crate::layout::{
    units_length_unit_block as block, units_length_unit_compound_four_word as four_word,
    units_length_unit_compound_three_word as three_word,
};
use crate::sole::sole;

const TABLE_CLASS: &[u8] = b"moUnitsTable_c";
const LENGTH_DECLARATION: &[u8] = b"\xff\xff\x01\x00\x13\x00moLengthUserUnits_c";
const NUMBER_DECLARATION: &[u8] = b"\xff\xff\x01\x00\x13\x00moNumberUserUnits_c";
const NEW_CLASS: &[u8] = b"\xff\xff\x01\x00";
const UNIT_CLASS_SUFFIX: &str = "Units_c";
const DENSITY_CLASS: &str = "moDensityUnits_c";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Base {
    display_decimals: usize,
    unit_code: usize,
}

const COMPOUND_BASES: [Base; 2] = [
    Base {
        display_decimals: three_word::DISPLAY_DECIMALS,
        unit_code: three_word::UNIT_CODE,
    },
    Base {
        display_decimals: four_word::DISPLAY_DECIMALS,
        unit_code: four_word::UNIT_CODE,
    },
];
const BLOCK_BASES: [Base; 1] = [Base {
    display_decimals: block::DISPLAY_DECIMALS,
    unit_code: block::UNIT_CODE,
}];

/// Reads `(display_decimals, unit_code)` from a `moLengthUserUnits_c` body at the given offsets.
pub(crate) fn length_unit_at(
    fields: &[u8],
    display_decimals: usize,
    unit_code: usize,
) -> Option<(u32, u16)> {
    Some((
        View::u32_le_at(fields, display_decimals)?,
        View::u16_le_at(fields, unit_code)?,
    ))
}

pub(crate) fn length_settings(scan: &ContainerScan) -> (Option<UnitSymbol>, Option<u32>) {
    let mut agreed_unit: Option<Option<UnitSymbol>> = None;
    let mut places: Option<Option<u32>> = None;
    for (payload, bases) in configurations(scan) {
        let found = length_object(payload, bases).and_then(|(fields, base)| {
            length_unit_at(fields, base.display_decimals, base.unit_code)
        });
        let found_unit = found.and_then(|(_, code)| unit(code));
        agreed_unit = Some(match agreed_unit {
            None => found_unit,
            Some(Some(first)) if found_unit == Some(first) => Some(first),
            Some(_) => None,
        });
        let found_places = found.map(|(decimals, _)| decimals);
        places = Some(match places {
            None => found_places,
            Some(Some(largest)) => found_places.map(|next| largest.max(next)),
            Some(None) => None,
        });
    }
    (agreed_unit.flatten(), places.flatten())
}

pub(crate) fn length_unit(scan: &ContainerScan) -> Option<UnitSymbol> {
    length_settings(scan).0
}

pub(crate) fn length_places(scan: &ContainerScan) -> Option<u32> {
    length_settings(scan).1
}

fn configurations<'a>(
    scan: &'a ContainerScan<'a>,
) -> impl Iterator<Item = (&'a [u8], &'static [Base])> {
    scan.sections()
        .filter(|section| section.name().is_some_and(is_configuration))
        .map(|section| {
            let bases: &'static [Base] = match section {
                Section::Compound(_) => &COMPOUND_BASES,
                Section::Block(_) => &BLOCK_BASES,
            };
            (section.payload(), bases)
        })
}

fn length_object<'a>(payload: &'a [u8], bases: &[Base]) -> Option<(&'a [u8], Base)> {
    let table = find(payload, TABLE_CLASS)?.checked_add(TABLE_CLASS.len())?;
    let objects = payload.get(table.checked_add(2)?..)?;
    let object = find(objects, LENGTH_DECLARATION)?;
    if !declares_other_units(objects.get(..object)?) {
        return None;
    }
    let fields = objects.get(object.checked_add(LENGTH_DECLARATION.len())?..)?;
    Some((fields, base(objects, bases)?))
}

#[cfg(test)]
fn configuration_length_unit(payload: &[u8], bases: &[Base]) -> Option<UnitSymbol> {
    let (fields, base) = length_object(payload, bases)?;
    let (_, code) = length_unit_at(fields, base.display_decimals, base.unit_code)?;
    unit(code)
}

#[cfg(test)]
fn configuration_length_places(payload: &[u8], bases: &[Base]) -> Option<u32> {
    let (fields, base) = length_object(payload, bases)?;
    let (decimals, _) = length_unit_at(fields, base.display_decimals, base.unit_code)?;
    Some(decimals)
}

fn base(objects: &[u8], bases: &[Base]) -> Option<Base> {
    let fields = find(objects, NUMBER_DECLARATION)?.checked_add(NUMBER_DECLARATION.len())?;
    sole(bases.iter().copied().filter(|base| {
        fields
            .checked_add(base.unit_code)
            .and_then(|next| objects.get(next..))
            .is_some_and(|next| next.starts_with(NEW_CLASS))
    }))
}

fn declares_other_units(objects: &[u8]) -> bool {
    memchr::memmem::find_iter(objects, NEW_CLASS).all(|at| {
        declaration_at(objects, at).is_some_and(|class| {
            class.name.ends_with(UNIT_CLASS_SUFFIX) && class.name != DENSITY_CLASS
        })
    })
}

fn unit(code: u16) -> Option<UnitSymbol> {
    Some(match code {
        0 => UnitSymbol::Mm,
        1 => UnitSymbol::Cm,
        2 => UnitSymbol::M,
        3 => UnitSymbol::In,
        _ => return None,
    })
}

fn find(payload: &[u8], needle: &[u8]) -> Option<usize> {
    memchr::memmem::find(payload, needle)
}

#[cfg(test)]
mod tests;
