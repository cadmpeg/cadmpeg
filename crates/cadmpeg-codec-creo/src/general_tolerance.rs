// SPDX-License-Identifier: Apache-2.0
//! The model's general tolerance record (`tol_default_ptr`).

use cadmpeg_core::bytes::find_iter;
use cadmpeg_core::decode::View;
use cadmpeg_ir::design::parameter::Deviations;
use cadmpeg_ir::products::{AngularGeneral, GeneralTolerance, LinearGeneral, LinearGeneralClass};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
use std::collections::{BTreeMap, BTreeSet};

use crate::decode::pmi::attributes::{self, Value};
use crate::legacy::{NumericPayload, ObjectPayload, ObjectRecord, Persistence, RealRecord};
use crate::loss::CreoLossCode;
use crate::psb::{expect, framing};

const RECORD: &str = "tol_default_ptr";
/// The objects that own the record: the model object of an older text file,
/// and the basic-data section of a later one.
const OWNERS: [&str; 2] = ["Solid", "Sld_BasicData"];
const RECORD_TYPE: i32 = 10;
/// Entries of each array, one for each number of decimal places from 0.
const ENTRIES: usize = 7;
const ISO_RANGES: usize = 8;
/// The unit code of a table in millimetres.
const MILLIMETRES: i32 = 11;

/// A cell of the standard is stored as a rounded binary fraction, so the stored
/// and the decimal value differ by less than this.
const CELL_ROUNDING_MM: f64 = 1e-12;

/// The nominal ranges of ISO 2768-1 table 1, in millimetres.
const RANGES: [[f64; 2]; ISO_RANGES] = [
    [0.5, 3.0],
    [3.0, 6.0],
    [6.0, 30.0],
    [30.0, 120.0],
    [120.0, 400.0],
    [400.0, 1000.0],
    [1000.0, 2000.0],
    [2000.0, 4000.0],
];
/// The deviations of table 1 for each class in stored order; 0 is an empty
/// cell.
const CLASSES: [(LinearGeneralClass, [f64; ISO_RANGES]); 4] = [
    (
        LinearGeneralClass::Fine,
        [0.05, 0.05, 0.1, 0.15, 0.2, 0.3, 0.5, 0.0],
    ),
    (
        LinearGeneralClass::Medium,
        [0.1, 0.1, 0.2, 0.3, 0.5, 0.8, 1.2, 2.0],
    ),
    (
        LinearGeneralClass::Coarse,
        [0.2, 0.3, 0.5, 0.8, 1.2, 2.0, 3.0, 4.0],
    ),
    (
        LinearGeneralClass::VeryCoarse,
        [0.0, 0.5, 1.0, 1.5, 2.5, 4.0, 6.0, 8.0],
    ),
];

/// The rule in force for lengths.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Linear {
    /// The array by decimal places, in model length units.
    ByDecimals([f64; ENTRIES]),
    /// A class whose stored table equals ISO 2768-1 table 1.
    Iso2768(LinearGeneralClass),
}

/// One complete general tolerance record.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Record {
    linear: Result<Linear, &'static str>,
    /// In degrees.
    angular: [f64; ENTRIES],
}

/// Reads the general tolerance record of a text model. `None` is a model that
/// stores none.
pub(crate) fn from_text(persistence: &Persistence) -> Option<Result<Record, &'static str>> {
    let owners: BTreeSet<usize> = persistence
        .objects
        .iter()
        .filter(|object| OWNERS.contains(&object.name.as_str()))
        .map(|object| object.offset)
        .collect();
    let mut records = persistence.objects.iter().filter(|object| {
        object.name == RECORD && object.parent.is_some_and(|parent| owners.contains(&parent))
    });
    let record = records.next()?;
    if records.next().is_some() {
        return Some(Err("the model stores more than one record"));
    }
    if matches!(record.payload, ObjectPayload::Null) {
        return None;
    }
    Some(text_record(persistence, record).ok_or("its fields do not read"))
}

fn text_record(persistence: &Persistence, record: &ObjectRecord) -> Option<Record> {
    let at = record.offset;
    (persistence.unique_integer_scalar(at, "type")? == RECORD_TYPE).then_some(())?;
    let array = numbers::<ENTRIES>(only(reals(persistence, at, "value"))?)?;
    let angular = numbers::<ENTRIES>(only(reals(persistence, at, "ang_value"))?)?;
    // A record older than the two fields has no standard.
    let older = ["standard", "iso_tol_tbls_ptr"]
        .iter()
        .all(|field| persistence.lacks_field(record, field));
    let linear = if older {
        Ok(Linear::ByDecimals(array))
    } else {
        text_linear(persistence, at, array)
    };
    Some(Record { linear, angular })
}

/// The rule that the standard of the record at `record` puts in force.
fn text_linear(
    persistence: &Persistence,
    record: usize,
    array: [f64; ENTRIES],
) -> Result<Linear, &'static str> {
    match persistence.unique_integer_scalar(record, "standard") {
        Some(0) => Ok(Linear::ByDecimals(array)),
        Some(1) => {
            let tables = only(objects(persistence, record, "iso_tol_tbls_ptr"))
                .and_then(|tables| {
                    let class = persistence.unique_integer_scalar(tables.offset, "class")?;
                    Some((tables.offset, class))
                })
                .ok_or("its class does not read")?;
            match tables {
                // A class of -1 is no class: the array is in force.
                (_, -1) => Ok(Linear::ByDecimals(array)),
                (tables, class) => text_class(persistence, tables, class)
                    .map(Linear::Iso2768)
                    .ok_or("the stored class table is not ISO 2768-1 table 1"),
            }
        }
        _ => Err("its standard has no reading"),
    }
}

/// The class `class` of the ISO tables at `tables`, where the stored ranges
/// and the class's cells equal ISO 2768-1 table 1.
fn text_class(persistence: &Persistence, tables: usize, class: i32) -> Option<LinearGeneralClass> {
    let index = usize::try_from(class).ok()?;
    let (class, deviations) = CLASSES.get(index)?;
    let general = only(objects(persistence, tables, "p_general"))?.offset;
    for unit in ["unit", "range_unit"] {
        (persistence.unique_integer_scalar(general, unit)? == MILLIMETRES).then_some(())?;
    }
    let rows = elements(persistence, general, "class")?;
    let [ranges, ..] = rows.as_slice() else {
        return None;
    };
    (rows.len() == CLASSES.len() + 1).then_some(())?;
    let stored = cells(persistence, rows.get(index + 1)?.offset)?;
    (equal(cells(persistence, ranges.offset)?, RANGES)
        && equal(stored, deviations.map(|deviation| [deviation, -deviation])))
    .then_some(*class)
}

fn equal(stored: [[f64; 2]; ISO_RANGES], standard: [[f64; 2]; ISO_RANGES]) -> bool {
    stored
        .as_flattened()
        .iter()
        .zip(standard.as_flattened())
        .all(|(stored, standard)| (stored - standard).abs() <= CELL_ROUNDING_MM)
}

/// The two values of each cell of one table row.
fn cells(persistence: &Persistence, row: usize) -> Option<[[f64; 2]; ISO_RANGES]> {
    let cells = elements(persistence, row, "class_array")?;
    (cells.len() == ISO_RANGES).then_some(())?;
    let mut values = [[0.0; 2]; ISO_RANGES];
    for (value, cell) in values.iter_mut().zip(cells) {
        *value = numbers(only(reals(persistence, cell.offset, "tbl_entr"))?)?;
    }
    Some(values)
}

fn only<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    let item = items.next()?;
    items.next().is_none().then_some(item)
}

fn objects<'a>(
    persistence: &'a Persistence,
    parent: usize,
    name: &'static str,
) -> impl Iterator<Item = &'a ObjectRecord> {
    persistence
        .objects
        .iter()
        .filter(move |object| object.parent == Some(parent) && object.name == name)
}

fn reals<'a>(
    persistence: &'a Persistence,
    parent: usize,
    name: &'static str,
) -> impl Iterator<Item = &'a RealRecord> {
    persistence
        .real_values
        .rows
        .iter()
        .filter(move |record| record.parent == Some(parent) && record.name == name)
}

/// The elements of the unique complete one-dimensional object array `name`.
fn elements<'a>(
    persistence: &'a Persistence,
    parent: usize,
    name: &'static str,
) -> Option<Vec<&'a ObjectRecord>> {
    let array = only(objects(persistence, parent, name))?;
    let ObjectPayload::Array { dimensions, .. } = &array.payload else {
        return None;
    };
    (dimensions.len() == 1 && array.payload.is_complete()).then_some(())?;
    Some(objects(persistence, array.offset, name).collect())
}

/// The elements of a one-dimensional array of exactly `N` values.
fn numbers<const N: usize>(record: &RealRecord) -> Option<[f64; N]> {
    let NumericPayload::Array(array) = &record.payload else {
        return None;
    };
    (array.dimensions().len() == 1).then_some(())?;
    let mut values = [0.0; N];
    let mut slots = values.iter_mut();
    for run in array.runs() {
        for _ in 0..run.count {
            *slots.next()? = run.value.value();
        }
    }
    slots.next().is_none().then_some(values)
}

/// Reads the general tolerance record of a binary model from its `BasicData`
/// sections. `None` is a model that stores none.
pub(crate) fn from_binary<'a>(
    sections: impl IntoIterator<Item = &'a [u8]>,
) -> Option<Result<Record, &'static str>> {
    const FIELD: &[u8] = b"\xe0\x00tol_default_ptr\x00";
    let mut records = sections.into_iter().flat_map(|section| {
        find_iter(section, FIELD).map(move |offset| (section, offset + FIELD.len()))
    });
    let (section, offset) = records.next()?;
    if records.next().is_some() {
        return Some(Err("the model stores more than one record"));
    }
    let mut view = View::over_retained(section);
    view.seek(offset)?;
    framing(&mut view)?;
    if view.unread().first() == Some(&0xe1) {
        return None;
    }
    Some(binary_record(&mut view).ok_or("its fields do not read"))
}

fn binary_record(view: &mut View<'_>) -> Option<Record> {
    expect(view, b"\xe3\xe0\x01type\x00\x0a\xe0\x02value\x00")?;
    let linear = array(view, real)?;
    expect(view, b"\xe0\x02ang_value\x00")?;
    let angular = array(view, real)?;
    let linear = binary_by_decimals(view)
        .map(|()| Linear::ByDecimals(linear))
        .ok_or("its standard has no reading");
    Some(Record { linear, angular })
}

/// Whether the standard puts the array in force: it is none, or it is ISO 2768
/// with no class.
fn binary_by_decimals(view: &mut View<'_>) -> Option<()> {
    expect(view, b"\xe0\x01lin_digits\x00")?;
    array(view, digits)?;
    expect(view, b"\xe0\x01ang_digits\x00")?;
    array(view, digits)?;
    expect(view, b"\xe0\x01standard\x00")?;
    match view.u8()? {
        0 => Some(()),
        1 => expect(
            view,
            b"\xe0\x00iso_tol_tbls_ptr\x00\xe3\xe0\x01class\x00\xf6",
        ),
        _ => None,
    }
}

/// An array `f8 07` of seven elements. `e4`, `e5`, and `e6` repeat the
/// preceding element one, two, or three times, and `e7 <count>` repeats it
/// `count` times.
fn array<T: Copy + Default>(
    view: &mut View<'_>,
    element: impl Fn(&mut View<'_>) -> Option<T>,
) -> Option<[T; ENTRIES]> {
    expect(view, b"\xf8\x07")?;
    let mut values = [T::default(); ENTRIES];
    let mut filled = 0;
    while filled < ENTRIES {
        let repeats = match *view.unread().first()? {
            head @ 0xe4..=0xe6 => {
                view.skip(1)?;
                usize::from(head - 0xe3)
            }
            0xe7 => {
                view.skip(1)?;
                usize::from(view.u8()?)
            }
            _ => {
                *values.get_mut(filled)? = element(view)?;
                filled += 1;
                continue;
            }
        };
        let previous = *values.get(filled.checked_sub(1)?)?;
        (repeats > 0).then_some(())?;
        let end = filled + repeats;
        values.get_mut(filled..end)?.fill(previous);
        filled = end;
    }
    Some(values)
}

fn real(view: &mut View<'_>) -> Option<f64> {
    match attributes::real(view)? {
        Value::Real(value) => value,
        _ => None,
    }
}

/// Passes over one decimal-places element: a compact integer, or `f6` for none.
fn digits(view: &mut View<'_>) -> Option<()> {
    let length = match view.unread().first()? {
        0xf6 => 1,
        _ => crate::psb::compact_int(view.unread(), 0).1,
    };
    (length > 0).then_some(())?;
    view.skip(length)
}

impl Record {
    /// The general tolerance the record states, and why a part of it is not
    /// stated. `length_scale_mm` converts model lengths to millimetres.
    fn state(
        &self,
        length_scale_mm: Option<PositiveReal>,
    ) -> (Option<GeneralTolerance>, Vec<&'static str>) {
        let mut unstated = Vec::new();
        let linear = match (self.linear, length_scale_mm) {
            (Ok(Linear::Iso2768(class)), _) => Some(LinearGeneral::Iso2768(class)),
            (Ok(Linear::ByDecimals(values)), Some(scale)) => {
                by_decimals(values, |value| value * scale.get()).map_or_else(
                    || {
                        unstated.push("a linear deviation is negative");
                        None
                    },
                    |map| (!map.is_empty()).then_some(LinearGeneral::ByDecimals(map)),
                )
            }
            (Ok(Linear::ByDecimals(_)), None) => {
                unstated.push("the model's length unit is unread");
                None
            }
            (Err(why), _) => {
                unstated.push(why);
                None
            }
        };
        let angular = by_decimals(self.angular, f64::to_radians).map_or_else(
            || {
                unstated.push("an angular deviation is negative");
                None
            },
            |map| (!map.is_empty()).then_some(AngularGeneral::ByDecimals(map)),
        );
        let stated = linear.is_some() || angular.is_some();
        (
            stated.then_some(GeneralTolerance { linear, angular }),
            unstated,
        )
    }
}

/// The entries of `values` by decimal places. A zero entry states no
/// deviation. `None` is an array with a negative or overflowing entry.
fn by_decimals(
    values: [f64; ENTRIES],
    canonical: impl Fn(f64) -> f64,
) -> Option<BTreeMap<u8, Deviations>> {
    let mut map = BTreeMap::new();
    for (decimals, value) in (0_u8..).zip(values) {
        if value == 0.0 {
            continue;
        }
        let deviation = PositiveReal::new(canonical(value))?.get();
        map.insert(
            decimals,
            Deviations {
                lower: FiniteReal::new(-deviation)?,
                upper: FiniteReal::new(deviation)?,
            },
        );
    }
    Some(map)
}

/// The general tolerance that the scanned record states, and a note for each
/// part that it does not.
pub(crate) fn state(
    scanned: Option<&Result<Record, &'static str>>,
    length_scale_mm: Option<PositiveReal>,
) -> (Option<GeneralTolerance>, Vec<LossNote>) {
    let (stated, unstated) = match scanned {
        Some(Ok(record)) => record.state(length_scale_mm),
        Some(Err(why)) => (None, vec![*why]),
        None => (None, Vec::new()),
    };
    let notes = unstated
        .into_iter()
        .map(|why| {
            CreoLossCode::GeneralToleranceUnresolved.note(format!(
                "a part of the model's general tolerance is not stated: {why}"
            ))
        })
        .collect();
    (stated, notes)
}

#[cfg(test)]
mod tests;
