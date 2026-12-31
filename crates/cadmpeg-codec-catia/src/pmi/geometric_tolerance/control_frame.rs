// SPDX-License-Identifier: Apache-2.0
//! The displayed feature control frame of a source tolerance
//! (`catia.md` §7.3.1).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;

use cadmpeg_core::decode::{u64_from_index, unique_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::pmi::modifiers::{DatumModifier, DefinedAreaUnit, ToleranceModifier};
use cadmpeg_ir::pmi::zones::{ToleranceZone, ToleranceZoneForm};
use cadmpeg_ir::pmi::PmiMagnitude;
use cadmpeg_ir::scalar::Length;

use super::lengths::{Lengths, UnitBasis};
use crate::native::named_records::{NamedRecord, NamedRecords};

const CONTROL_FRAME: &str = "DftGDT";
const LEADER: &str = "DrwLeader";
/// The tail symbol of a leader that applies the tolerance all around.
const ALL_AROUND_TAIL: i32 = 1;
/// The millimetres in each unit that a drawing displays.
const SCALES: [f64; 2] = [1.0, cadmpeg_ir::design::units::UnitSymbol::In.canonical().0];
const SEPARATE_REQUIREMENT: &str = "SEP REQT";

/// One run of a formatted text.
#[derive(Debug, PartialEq)]
enum Run<'t> {
    Text(String),
    Symbol(&'t str),
}

impl Run<'_> {
    fn is_blank(&self) -> bool {
        matches!(self, Self::Text(text) if text.trim().is_empty())
    }
}

/// The runs of `value`, or `None` where a part of the format is not known.
fn runs(value: &str) -> Option<Vec<Run<'_>>> {
    let mut runs = Vec::new();
    if value.is_empty() {
        return Some(runs);
    }
    let mut rest = value.strip_prefix('{')?.strip_suffix('}')?;
    while !rest.is_empty() {
        let group = rest.strip_prefix('{')?;
        if group.starts_with(r"\fonttbl") {
            rest = group.split_once("}}")?.1;
            continue;
        }
        let (group, after) = group.split_once('}')?;
        rest = after;
        if !group.starts_with(r"\colortbl") {
            runs.push(run(group)?);
        }
    }
    Some(runs)
}

fn run(group: &str) -> Option<Run<'_>> {
    let mut rest = group;
    let content = loop {
        let word = rest.strip_prefix('\\')?;
        let name = word.trim_start_matches(|it: char| it.is_ascii_alphabetic());
        let size = word.len().checked_sub(name.len())?;
        if !matches!(&word[..size], "ql" | "fs" | "f" | "cf" | "expnd") {
            return None;
        }
        rest = name.trim_start_matches(|it: char| it == '-' || it.is_ascii_digit());
        if let Some(content) = rest.strip_prefix(' ') {
            break content;
        }
    };
    if let Some(symbol) = content.strip_prefix(r"\symb ") {
        let symbol = symbol.trim_start_matches('_').strip_prefix('<')?;
        let (symbol, font) = symbol.split_once('>')?;
        return (font.is_empty() || font.starts_with("__")).then_some(Run::Symbol(symbol));
    }
    let text = content.replace("\r\\par ", "\n").replace("\r\\par", "\n");
    (!text.contains(['\\', '\r', '{'])).then_some(Run::Text(text))
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Number {
    value: f64,
    /// One unit in the last displayed place.
    step: f64,
}

impl Number {
    fn new(text: &str) -> Option<Self> {
        let places = text.split_once('.').map_or(0, |(_, places)| places.len());
        Some(Self {
            value: text.parse().ok()?,
            step: 0.1_f64.powi(i32::try_from(places).ok()?),
        })
    }

    fn shows(self, value: f64) -> bool {
        (value - self.value).abs() < self.step
    }
}

#[derive(Debug, PartialEq)]
enum Token<'t> {
    Symbol(&'t str),
    Number(Number),
    Per,
    By,
    Spherical,
}

fn tokens<'t>(runs: &[Run<'t>]) -> Option<Vec<Token<'t>>> {
    let mut tokens = Vec::new();
    for run in runs {
        let text = match run {
            Run::Symbol(symbol) => {
                tokens.push(Token::Symbol(symbol));
                continue;
            }
            Run::Text(text) => text,
        };
        let mut rest = text.trim_start();
        while let Some(first) = rest.chars().next() {
            let after = rest.trim_start_matches(|it: char| it == '.' || it.is_ascii_digit());
            let number = &rest[..rest.len().checked_sub(after.len())?];
            let (token, after) = match first {
                '/' => (Token::Per, after.strip_prefix(first)?),
                'X' => (Token::By, after.strip_prefix(first)?),
                'S' => (Token::Spherical, after.strip_prefix(first)?),
                _ => (Token::Number(Number::new(number)?), after),
            };
            tokens.push(token);
            rest = after.trim_start();
        }
    }
    Some(tokens)
}

/// What one row of a control frame states beside its value and its datums.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Statement {
    pub(super) modifiers: Vec<ToleranceModifier>,
    pub(super) zones: Vec<ToleranceZone>,
    pub(super) unit: Option<UnitBasis>,
    pub(super) displacement: Option<Length>,
    /// The modifiers of each datum of the row, in order.
    pub(super) datums: Vec<Vec<DatumModifier>>,
}

/// The conditions that the scalars of a source tolerance state.
#[derive(Clone, Copy)]
pub(super) struct Conditions {
    material: Option<Material>,
    free_state: bool,
    tangent_plane: Option<bool>,
}

#[derive(Clone, Copy, PartialEq)]
enum Material {
    Maximum,
    Least,
}

impl Conditions {
    /// Reads the third and the fourth scalar of the tolerance data, and the
    /// last scalar of the data with a reference frame.
    pub(super) fn new(material: u32, rigidity: u32, tangent: Option<u32>) -> Option<Self> {
        let flag = |value| match value {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        };
        Some(Self {
            material: match material.checked_shr(24)? {
                0 | 8 => None,
                9 => Some(Material::Maximum),
                10 => Some(Material::Least),
                _ => return None,
            },
            free_state: !flag(rigidity)?,
            tangent_plane: match tangent {
                Some(tangent) => Some(flag(tangent)?),
                None => None,
            },
        })
    }

    fn agree(self, modifiers: &[ToleranceModifier]) -> bool {
        let states = |modifier| modifiers.contains(&modifier);
        states(ToleranceModifier::MaximumMaterialRequirement)
            == (self.material == Some(Material::Maximum))
            && states(ToleranceModifier::LeastMaterialRequirement)
                == (self.material == Some(Material::Least))
            && states(ToleranceModifier::FreeState) == self.free_state
            && self
                .tangent_plane
                .is_none_or(|stated| states(ToleranceModifier::TangentPlane) == stated)
    }
}

/// The current reading of the source tolerance that a row displays.
pub(super) struct Row<'r> {
    pub(super) magnitude: PmiMagnitude,
    /// The labels of the datums of each precedence.
    pub(super) datums: Vec<Vec<&'r str>>,
    pub(super) conditions: Option<Conditions>,
    pub(super) lengths: Lengths,
}

pub(super) struct ControlFrame<'n> {
    rows: Vec<Vec<Vec<Run<'n>>>>,
    all_around: bool,
    separate: bool,
    /// The texts above and below the frame.
    pub(super) notes: Vec<String>,
    /// A text, a leader, or an indication beside the rows has no reading.
    pub(super) unread: bool,
}

impl ControlFrame<'_> {
    pub(super) fn rows(&self) -> usize {
        self.rows.len()
    }

    /// The statement of the row at `at`, where the row displays `stated`.
    pub(super) fn statement(&self, at: usize, stated: &Row<'_>) -> Option<Statement> {
        let (tolerance, datums) = self.rows.get(at)?.split_first()?;
        let mut statement = tolerance_cell(tolerance, stated)?;
        if datums.len() != stated.datums.len() {
            return None;
        }
        for (cell, labels) in datums.iter().zip(&stated.datums) {
            let cell = datum_cell(cell)?;
            if !cell.iter().map(|(label, _)| label).eq(labels) {
                return None;
            }
            statement.datums.extend(cell.into_iter().map(|it| it.1));
        }
        if let Some(conditions) = stated.conditions {
            conditions.agree(&statement.modifiers).then_some(())?;
        }
        if self.separate {
            statement
                .modifiers
                .push(ToleranceModifier::SeparateRequirement);
        }
        if self.all_around {
            statement.modifiers.push(ToleranceModifier::AllAround);
        }
        Some(statement)
    }
}

/// The display gives the form of the statement. Each of its lengths is a stored
/// length, and all displayed numbers must show these lengths in one unit.
fn tolerance_cell(cell: &[Run<'_>], stated: &Row<'_>) -> Option<Statement> {
    let tokens = tokens(cell)?;
    let (form, rest) = match tokens.as_slice() {
        [Token::Spherical, Token::Symbol("DIAMETER"), rest @ ..] => {
            (Some(ToleranceZoneForm::Spherical), rest)
        }
        [Token::Symbol("DIAMETER"), rest @ ..] => {
            (Some(ToleranceZoneForm::CylindricalOrCircular), rest)
        }
        rest => (None, rest),
    };
    let [Token::Number(value), rest @ ..] = rest else {
        return None;
    };
    let mut shown = vec![(*value, stated.magnitude.get().value.get())];
    let (area, sizes, mut rest) = match rest {
        [Token::Per, Token::Symbol("DIAMETER"), Token::Number(diameter), rest @ ..] => {
            (Some(DefinedAreaUnit::Circular), vec![*diameter], rest)
        }
        [Token::Per, Token::Number(first), Token::By, Token::Number(second), rest @ ..] => (
            Some(DefinedAreaUnit::Rectangular),
            vec![*first, *second],
            rest,
        ),
        [Token::Per, Token::Number(length), rest @ ..] => (None, vec![*length], rest),
        rest => (None, Vec::new(), rest),
    };
    let unit = if sizes.is_empty() {
        None
    } else {
        let unit = stated.lengths.unit.as_ref();
        let unit = unit.filter(|unit| unit.area == area)?;
        let stored = [Some(unit.size), unit.second].into_iter().flatten();
        shown.extend(sizes.into_iter().zip(stored.map(|size| size.value.get())));
        Some(unit.clone())
    };
    let mut statement = Statement {
        zones: form.into_iter().map(ToleranceZone::new).collect(),
        unit,
        ..Statement::default()
    };
    while let [Token::Symbol(symbol), after @ ..] = rest {
        rest = after;
        let modifier = match (*symbol, after) {
            ("MAXMATERIAL", _) => ToleranceModifier::MaximumMaterialRequirement,
            ("LEASTMATERIAL", _) => ToleranceModifier::LeastMaterialRequirement,
            ("FREESTATE", _) => ToleranceModifier::FreeState,
            ("TANGENTPLANE", _) => ToleranceModifier::TangentPlane,
            ("ST", _) => ToleranceModifier::StatisticalTolerance,
            ("PROJTOLZONE", [Token::Number(number), after @ ..]) => {
                rest = after;
                let length = stated.lengths.projection?;
                shown.push((*number, length.get()));
                ToleranceModifier::ProjectedZone {
                    length: Some(length),
                }
            }
            ("Unequally", [Token::Number(number), after @ ..])
                if statement.displacement.is_none() =>
            {
                rest = after;
                let displacement = stated.lengths.displacement?;
                shown.push((*number, displacement.get()));
                statement.displacement = Some(displacement);
                continue;
            }
            _ => return None,
        };
        if statement.modifiers.contains(&modifier) {
            return None;
        }
        statement.modifiers.push(modifier);
    }
    let agrees = SCALES.iter().any(|scale| {
        let mut shown = shown.iter();
        shown.all(|(number, length)| number.shows(length / scale))
    });
    (rest.is_empty() && agrees).then_some(statement)
}

/// The labels of the datums of one box and the modifiers of each.
fn datum_cell(cell: &[Run<'_>]) -> Option<Vec<(String, Vec<DatumModifier>)>> {
    let mut datums = Vec::<(String, Vec<DatumModifier>)>::new();
    for run in cell {
        match run {
            Run::Text(text) => {
                let labels = text.split('-').map(str::trim).filter(|it| !it.is_empty());
                datums.extend(labels.map(|label| (label.to_owned(), Vec::new())));
            }
            Run::Symbol(symbol) => {
                let modifier = match *symbol {
                    "MAXMATERIAL" => DatumModifier::MaximumMaterialRequirement,
                    "LEASTMATERIAL" => DatumModifier::LeastMaterialRequirement,
                    "FREESTATE" => DatumModifier::FreeState,
                    _ => return None,
                };
                let (_, modifiers) = datums.last_mut()?;
                if modifiers.contains(&modifier) {
                    return None;
                }
                modifiers.push(modifier);
            }
        }
    }
    Some(datums)
}

/// The entity of the control frame that an annotation link names.
fn linked(payload: &[u8]) -> Option<u32> {
    let mut link = View::over_retained(payload);
    if link.array::<2>()? != [0x11, 0x03] {
        return None;
    }
    link.skip(16)?;
    if link.array::<7>()? != [7, 0, 0, 0, 5, 0, 9] {
        return None;
    }
    let entity = link.u32_le()?;
    (link.array::<6>()? == *b"\x05CATIA").then_some(entity)
}

/// The control frames of the drawing container of a part.
pub(super) struct ControlFrames<'n, 'a> {
    named: &'n NamedRecords<'a>,
    frames: HashMap<u32, Option<&'n NamedRecord<'a>>>,
    leaders: HashMap<(&'n str, u32), Vec<&'n NamedRecord<'a>>>,
}

impl<'n, 'a> ControlFrames<'n, 'a> {
    pub(super) fn new(named: &'n NamedRecords<'a>) -> Self {
        let graphs = named.graphs().iter();
        let records = graphs
            .filter(|graph| graph.names(CONTROL_FRAME))
            .flat_map(|graph| named.records(graph));
        let mut leaders = HashMap::<_, Vec<_>>::new();
        for leader in records.clone().filter(|it| it.class() == LEADER) {
            if let Some(owner) = leader.object.owner_entity_id() {
                let graph = leader.entity.object_graph.as_str();
                leaders.entry((graph, owner)).or_default().push(leader);
            }
        }
        Self {
            named,
            frames: unique_index(
                records
                    .filter(|it| it.class() == CONTROL_FRAME)
                    .map(|it| (it.entity.entity_id, it)),
            ),
            leaders,
        }
    }

    pub(super) fn linked(
        &self,
        ctx: &DecodeContext<'_>,
        payload: &[u8],
    ) -> Result<Option<ControlFrame<'n>>, CodecError> {
        let record = linked(payload).and_then(|id| *self.frames.get(&id)?);
        let Some((record, cells)) =
            record.and_then(|it| Some((it, it.properties().texts("StringList")?)))
        else {
            return Ok(None);
        };
        ctx.charge_entities(
            u64_from_index(cells.len()),
            "read a CATIA feature control frame",
        )?;
        Ok(self.read(record, cells))
    }

    fn read(&self, record: &'n NamedRecord<'a>, cells: Vec<&'n str>) -> Option<ControlFrame<'n>> {
        let properties = record.properties();
        let mut cells = cells.into_iter().map(runs);
        let mut rows = Vec::new();
        for count in properties.integers("BoxNumber")? {
            let count = usize::try_from(count).ok()?;
            let row = cells.by_ref().take(count);
            let row = row.collect::<Option<Vec<_>>>()?;
            (row.len() == count).then_some(())?;
            rows.push(row);
        }
        cells
            .all(|cell| cell.is_some_and(|runs| runs.iter().all(Run::is_blank)))
            .then_some(())?;
        let mut frame = ControlFrame {
            rows,
            all_around: false,
            separate: false,
            notes: Vec::new(),
            unread: !self.indications_are_empty(record),
        };
        let graph = record.entity.object_graph.as_str();
        let leaders = self.leaders.get(&(graph, record.entity.entity_id));
        for leader in leaders.into_iter().flatten() {
            let leader = leader.properties();
            if leader.integer("SymbolTypeTail") == Some(ALL_AROUND_TAIL) {
                frame.all_around = true;
            } else if !leader.is_unset("SymbolTypeTail") {
                frame.unread = true;
            }
        }
        for name in ["UpperText", "LowerText"] {
            if properties.is_unset(name) {
                continue;
            }
            let text = properties
                .text(name)
                .and_then(|text| note(&runs(&text.entry.value)?));
            match text.as_deref() {
                None => frame.unread = true,
                Some("") => {}
                Some(SEPARATE_REQUIREMENT) => frame.separate = true,
                Some(text) => frame.notes.push(text.to_owned()),
            }
        }
        Some(frame)
    }

    fn indications_are_empty(&self, record: &NamedRecord<'_>) -> bool {
        let rows = record.fields().entities("IndicatorRows").iter();
        rows.map(|row| self.named.record(&record.entity.object_graph, *row))
            .all(|row| {
                row.is_some_and(|row| {
                    ["Indicators", "Indication"]
                        .iter()
                        .all(|name| row.fields().entities(name).is_empty())
                })
            })
    }
}

/// The plain text of `runs`, or `None` where a run is a symbol.
fn note(runs: &[Run<'_>]) -> Option<String> {
    let mut text = String::new();
    for run in runs {
        match run {
            Run::Text(part) => text.push_str(part),
            Run::Symbol(_) => return None,
        }
    }
    let lines = text.trim().lines().map(str::trim);
    Some(lines.collect::<Vec<_>>().join("\n"))
}

#[cfg(test)]
pub(super) mod tests;
