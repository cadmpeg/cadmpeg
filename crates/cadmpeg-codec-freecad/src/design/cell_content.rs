// SPDX-License-Identifier: Apache-2.0
//! A spreadsheet cell's content, read as `FreeCAD`'s `Cell::setContent`
//! reads it: an `=` content is a formula, a number, a number with a unit, or
//! a fraction of those is a value, and every other content is text.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::units::{Quantity, Unit as IrUnit, UnitFactor, UnitSymbol};

pub(crate) mod formula;
pub(crate) mod neutral;

pub(super) enum CellContent<'a> {
    Formula(&'a str),
    Text(&'a str),
    Value(CellValue),
}

pub(super) struct CellValue {
    pub(super) number: f64,
    pub(super) kind: CellKind,
    pub(super) neutral: Option<String>,
}

pub(super) enum CellKind {
    Quantity(Quantity),
    Native(NonBlankString),
}

pub(super) fn read(content: &str) -> CellContent<'_> {
    if let Some(formula) = content.strip_prefix('=') {
        return CellContent::Formula(formula);
    }
    if let Some(text) = content.strip_prefix('\'') {
        return CellContent::Text(text);
    }
    let trimmed = content.trim();
    if let Some(number) = c_number(trimmed) {
        return CellContent::Value(CellValue {
            number,
            kind: CellKind::Quantity(Quantity::REAL),
            neutral: number.is_finite().then(|| format!("{number}")),
        });
    }
    value(trimmed).map_or(CellContent::Text(content), CellContent::Value)
}

/// `text` as C's `strtod` reads a whole number: a decimal, a hexadecimal
/// such as `0x1.8p1`, an infinity, or a NaN.
fn c_number(text: &str) -> Option<f64> {
    text.parse().ok().or_else(|| hexadecimal(text))
}

fn hexadecimal(text: &str) -> Option<f64> {
    let (negative, unsigned) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let digits = unsigned
        .strip_prefix("0x")
        .or_else(|| unsigned.strip_prefix("0X"))?;
    let (mantissa, exponent) = match digits.split_once(['p', 'P']) {
        Some((mantissa, exponent)) => (mantissa, exponent.parse::<i32>().ok()?),
        None => (digits, 0),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if whole.is_empty() && fraction.is_empty() {
        return None;
    }
    let mut value = 0.0_f64;
    for digit in whole.chars().chain(fraction.chars()) {
        value = value * 16.0 + f64::from(digit.to_digit(16)?);
    }
    let shift = i32::try_from(fraction.len()).ok()?.checked_mul(4)?;
    let value = value * 2.0_f64.powi(exponent.checked_sub(shift)?);
    Some(if negative { -value } else { value })
}

pub(super) fn neutral_unit(text: &str) -> Option<(Quantity, IrUnit)> {
    let mut cursor = Cursor::new(text);
    cursor.skip_space();
    let unit = parse_unit_expression(&mut cursor, &mut 0)?;
    cursor.skip_space();
    if !cursor.done() || unit.native {
        return None;
    }
    let quantity = unit.quantity;
    let factors = unit
        .symbols?
        .into_iter()
        .map(|(symbol, power)| {
            Some(UnitFactor {
                symbol,
                power: std::num::NonZeroI8::new(i8::try_from(power).ok()?)?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some((quantity, IrUnit(factors)))
}

fn value(text: &str) -> Option<CellValue> {
    let mut cursor = Cursor::new(text);
    let top = cursor.number()?;
    let numerator = cursor.term(top, 0);
    cursor.skip_space();
    let denominator = if cursor.eat('/') {
        cursor.skip_space();
        Some(cursor.denominator()?)
    } else {
        None
    };
    cursor.skip_space();
    if !cursor.done() {
        return None;
    }
    if denominator.is_none() && numerator.1.as_ref().is_some_and(|unit| unit.compound) {
        return None;
    }
    let one = Unit::one();
    let (top, top_unit) = (numerator.0, numerator.1.as_ref().unwrap_or(&one));
    let (bottom, bottom_unit) = denominator.as_ref().map_or((1.0, &one), |(number, unit)| {
        (*number, unit.as_ref().unwrap_or(&one))
    });
    let unit = top_unit.clone().times(bottom_unit.clone(), -1)?;
    if unit.native {
        let name = match (&numerator.1, &denominator) {
            (Some(top), Some((_, Some(bottom)))) => format!("{}/{}", top.text, bottom.text),
            (None, Some((_, Some(bottom)))) => format!("1/{}", bottom.text),
            (Some(top), _) => top.text.clone(),
            (None, _) => return None,
        };
        return Some(CellValue {
            number: top / bottom,
            kind: CellKind::Native(NonBlankString::new(name)?),
            neutral: None,
        });
    }
    let number = (top * top_unit.scale) / (bottom * bottom_unit.scale);
    let spell = |number: f64, unit: Option<&Unit>| -> Option<String> {
        match unit {
            None => Some(format!("{number}")),
            Some(unit) => Some(format!("{number}[{}]", unit.spelling()?)),
        }
    };
    let neutral = number
        .is_finite()
        .then(|| {
            let top = spell(numerator.0, numerator.1.as_ref())?;
            match &denominator {
                None => Some(top),
                Some((number, unit)) => Some(format!("{top} / {}", spell(*number, unit.as_ref())?)),
            }
        })
        .flatten();
    Some(CellValue {
        number,
        kind: CellKind::Quantity(unit.quantity),
        neutral,
    })
}

#[derive(Debug, Clone)]
pub(crate) struct Unit {
    quantity: Quantity,
    scale: f64,
    compound: bool,
    native: bool,
    symbols: Option<Vec<(UnitSymbol, i32)>>,
    text: String,
}

impl Unit {
    fn one() -> Self {
        Self {
            quantity: Quantity::REAL,
            scale: 1.0,
            compound: false,
            native: false,
            symbols: Some(Vec::new()),
            text: String::new(),
        }
    }

    fn times(self, other: Self, sign: i8) -> Option<Self> {
        let symbols = match (self.symbols, other.symbols) {
            (Some(mut left), Some(right)) => {
                for (symbol, power) in right {
                    left.push((symbol, power.checked_mul(i32::from(sign))?));
                }
                Some(left)
            }
            _ => None,
        };
        Some(Self {
            quantity: self.quantity.combined(other.quantity, sign)?,
            scale: if sign < 0 {
                self.scale / other.scale
            } else {
                self.scale * other.scale
            },
            compound: true,
            native: self.native || other.native,
            symbols,
            text: format!(
                "{}{}{}",
                self.text,
                if sign < 0 { '/' } else { '*' },
                other.text
            ),
        })
    }

    fn power(self, power: i8) -> Option<Self> {
        let symbols = match self.symbols {
            Some(symbols) => Some(
                symbols
                    .into_iter()
                    .map(|(symbol, exponent)| {
                        Some((symbol, exponent.checked_mul(i32::from(power))?))
                    })
                    .collect::<Option<Vec<_>>>()?,
            ),
            None => None,
        };
        Some(Self {
            quantity: Quantity::REAL.combined(self.quantity, power)?,
            scale: self.scale.powi(i32::from(power)),
            compound: true,
            native: self.native,
            symbols,
            text: format!("{}^{power}", self.text),
        })
    }

    pub(crate) fn spelling(&self) -> Option<String> {
        let symbols = self.symbols.as_ref()?;
        let factors = symbols
            .iter()
            .map(|(symbol, power)| match power {
                1 => symbol.name().to_owned(),
                _ => format!("{}^{power}", symbol.name()),
            })
            .collect::<Vec<_>>();
        (!factors.is_empty()).then(|| factors.join("*"))
    }
}

trait UnitCursor {
    fn atom(&mut self) -> Option<(Unit, bool)>;
    fn eat(&mut self, ch: char) -> bool;
    fn integer(&mut self) -> Option<i8>;
    fn close(&mut self, unit: Unit) -> Unit {
        unit
    }
    fn over_limit(&mut self) {}
}

fn parse_unit_term<S: UnitCursor>(source: &mut S, nesting: &mut usize) -> Option<(Unit, bool)> {
    let (mut unit, mut bare) = if source.eat('(') {
        if *nesting == formula::MAX_NESTING {
            source.over_limit();
            return None;
        }
        *nesting = nesting.checked_add(1)?;
        let inner = parse_unit_expression(source, nesting);
        *nesting = nesting.checked_sub(1)?;
        let inner = inner?;
        if !source.eat(')') {
            return None;
        }
        (source.close(inner), false)
    } else {
        source.atom()?
    };
    while source.eat('^') {
        let negative = source.eat('-');
        if !negative {
            source.eat('+');
        }
        let power = source.integer()?;
        let power = if negative {
            power.checked_neg()?
        } else {
            power
        };
        unit = unit.power(power)?;
        bare = false;
    }
    Some((unit, bare))
}

fn parse_unit_expression<S: UnitCursor>(source: &mut S, nesting: &mut usize) -> Option<Unit> {
    let mut unit = parse_unit_term(source, nesting)?.0;
    loop {
        let sign = if source.eat('*') {
            1
        } else if source.eat('/') {
            -1
        } else {
            return Some(unit);
        };
        unit = unit.times(parse_unit_term(source, nesting)?.0, sign)?;
    }
}

struct Cursor<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Cursor<'a> {
    const fn new(text: &'a str) -> Self {
        Self { text, at: 0 }
    }
    fn peek(&self) -> Option<char> {
        self.text[self.at..].chars().next()
    }

    fn done(&self) -> bool {
        self.at == self.text.len()
    }

    fn eat(&mut self, expected: char) -> bool {
        let found = self.peek() == Some(expected);
        if found {
            if let Some(next) = self.at.checked_add(expected.len_utf8()) {
                self.at = next;
            }
        }
        found
    }

    fn skip_space(&mut self) {
        while let Some(ch) = self.peek().filter(|ch| ch.is_whitespace()) {
            let Some(next) = self.at.checked_add(ch.len_utf8()) else {
                break;
            };
            self.at = next;
        }
    }

    fn digits(&mut self) -> usize {
        let start = self.at;
        while self.peek().is_some_and(|ch| ch.is_ascii_digit()) {
            let Some(next) = self.at.checked_add(1) else {
                break;
            };
            self.at = next;
        }
        self.text.get(start..self.at).map_or(0, str::len)
    }

    fn number(&mut self) -> Option<f64> {
        let start = self.at;
        let whole = self.digits();
        let rest = self.text.as_bytes().get(self.at..)?;
        if matches!(rest, [b'.' | b',', next, ..] if next.is_ascii_digit()) {
            self.at = self.at.checked_add(1)?;
            self.digits();
        } else if whole == 0 {
            self.at = start;
            return None;
        }
        let rest = self.text.as_bytes().get(self.at..)?;
        let exponent = match rest {
            [b'e' | b'E', next, ..] if next.is_ascii_digit() => 1,
            [b'e' | b'E', b'+' | b'-', next, ..] if next.is_ascii_digit() => 2,
            _ => 0,
        };
        if exponent > 0 {
            self.at = self.at.checked_add(exponent)?;
            self.digits();
        }
        self.text
            .get(start..self.at)?
            .replace(',', ".")
            .parse()
            .ok()
    }

    fn term(&mut self, number: f64, nesting: usize) -> (f64, Option<Unit>) {
        let before = self.at;
        self.skip_space();
        let unit = self.unit(nesting);
        if unit.is_none() {
            self.at = before;
        }
        (number, unit)
    }

    fn denominator(&mut self) -> Option<(f64, Option<Unit>)> {
        let mut groups = 0_usize;
        while self.eat('(') {
            groups = groups.checked_add(1)?;
            if groups > formula::MAX_NESTING {
                return None;
            }
            self.skip_space();
        }
        let term = if let Some(number) = self.number().or_else(|| self.constant()) {
            self.term(number, groups)
        } else {
            (1.0, Some(self.word()?))
        };
        for _ in 0..groups {
            self.skip_space();
            if !self.eat(')') {
                return None;
            }
        }
        Some(term)
    }

    fn constant(&mut self) -> Option<f64> {
        let text = &self.text[self.at..];
        let end = text
            .find(|ch: char| !ch.is_alphanumeric() && ch != '_')
            .unwrap_or(text.len());
        let number = formula::math_constant(text.get(..end)?)?;
        self.at = self.at.checked_add(end)?;
        Some(number)
    }

    fn unit(&mut self, mut nesting: usize) -> Option<Unit> {
        let start = self.at;
        let result = parse_unit_term(self, &mut nesting).map(|(unit, _)| unit);
        if result.is_none() {
            self.at = start;
        }
        result
    }

    fn word(&mut self) -> Option<Unit> {
        let rest = &self.text[self.at..];
        let length = match rest.chars().next()? {
            ch if ch.is_alphabetic() => rest
                .char_indices()
                .find(|(_, ch)| !ch.is_alphabetic())
                .map_or(rest.len(), |(at, _)| at),
            ch @ ('°' | '′' | '″' | '\'' | '"') => ch.len_utf8(),
            _ => return None,
        };
        let word = rest.get(..length)?;
        let unit = unit_word(word)?;
        self.at = self.at.checked_add(length)?;
        Some(unit)
    }
}

impl UnitCursor for Cursor<'_> {
    fn atom(&mut self) -> Option<(Unit, bool)> {
        self.skip_space();
        self.word().map(|unit| (unit, false))
    }

    fn eat(&mut self, ch: char) -> bool {
        let before = self.at;
        self.skip_space();
        if Self::eat(self, ch) {
            true
        } else {
            self.at = before;
            false
        }
    }

    fn integer(&mut self) -> Option<i8> {
        self.skip_space();
        let digits_start = self.at;
        self.digits();
        self.text[digits_start..self.at].parse().ok()
    }

    fn close(&mut self, mut unit: Unit) -> Unit {
        unit.text = format!("({})", unit.text);
        unit
    }
}

const VOLUME: Quantity = Quantity::of(3, 0, 0, 0);
const MASS: Quantity = Quantity::of(0, 1, 0, 0);
const FREQUENCY: Quantity = Quantity::of(0, 0, 0, -1);
const SPEED: Quantity = Quantity::of(1, 0, 0, -1);
const FORCE: Quantity = Quantity::of(1, 1, 0, -2);
const PRESSURE: Quantity = Quantity::of(-1, 1, 0, -2);
const POWER: Quantity = Quantity::of(2, 1, 0, -3);
const ENERGY: Quantity = Quantity::of(2, 1, 0, -2);

const MICRO: f64 = 1e-6;
const NANO: f64 = 1e-9;
const POUND: f64 = UnitSymbol::Lb.canonical().0;
const PSI: f64 = 6_894.757_293_168;
const ELECTRONVOLT: f64 = 1.602_176_634e-19;

fn unit_word(word: &str) -> Option<Unit> {
    let symbol = match word {
        "nm" => Some(UnitSymbol::Nm),
        "um" | "µm" | "μm" => Some(UnitSymbol::Um),
        "mm" => Some(UnitSymbol::Mm),
        "cm" => Some(UnitSymbol::Cm),
        "m" => Some(UnitSymbol::M),
        "km" => Some(UnitSymbol::Km),
        "in" | "\"" => Some(UnitSymbol::In),
        "ft" | "'" => Some(UnitSymbol::Ft),
        "yd" => Some(UnitSymbol::Yd),
        "mi" => Some(UnitSymbol::Mi),
        "g" => Some(UnitSymbol::G),
        "kg" => Some(UnitSymbol::Kg),
        "lb" | "lbm" => Some(UnitSymbol::Lb),
        "s" => Some(UnitSymbol::S),
        "min" => Some(UnitSymbol::Min),
        "h" => Some(UnitSymbol::H),
        "°" | "deg" => Some(UnitSymbol::Deg),
        "rad" => Some(UnitSymbol::Rad),
        "gon" => Some(UnitSymbol::Grad),
        "M" | "′" => Some(UnitSymbol::Arcmin),
        "AS" | "″" => Some(UnitSymbol::Arcsec),
        _ => None,
    };
    if let Some(symbol) = symbol {
        let (scale, quantity) = symbol.canonical();
        return Some(Unit {
            quantity,
            scale,
            compound: false,
            native: false,
            symbols: Some(vec![(symbol, 1)]),
            text: word.to_owned(),
        });
    }
    let (quantity, scale) = match word {
        "dm" => (Quantity::LENGTH, 100.0),
        "thou" | "mil" => (Quantity::LENGTH, 0.0254),
        "sqft" => (Quantity::AREA, 92_903.04),
        "cft" => (VOLUME, 28_316_846.592),
        "l" => (VOLUME, 1e6),
        "ml" => (VOLUME, 1e3),
        "ug" | "µg" | "μg" => (MASS, NANO),
        "mg" => (MASS, MICRO),
        "t" => (MASS, 1e3),
        "oz" => (MASS, POUND / 16.0),
        "st" => (MASS, POUND * 14.0),
        "cwt" => (MASS, POUND * 112.0),
        "Hz" => (FREQUENCY, 1.0),
        "kHz" => (FREQUENCY, 1e3),
        "MHz" => (FREQUENCY, 1e6),
        "GHz" => (FREQUENCY, 1e9),
        "THz" => (FREQUENCY, 1e12),
        "mph" => (SPEED, 447.04),
        "mN" => (FORCE, 1.0),
        "N" => (FORCE, 1e3),
        "kN" => (FORCE, 1e6),
        "MN" => (FORCE, 1e9),
        "lbf" => (FORCE, POUND * 9.806_65 * 1e3),
        "Pa" => (PRESSURE, 1e-3),
        "kPa" => (PRESSURE, 1.0),
        "MPa" => (PRESSURE, 1e3),
        "GPa" => (PRESSURE, 1e6),
        "bar" => (PRESSURE, 1e2),
        "mbar" => (PRESSURE, 1e-1),
        "Torr" => (PRESSURE, 101_325.0 / 760.0 * 1e-3),
        "mTorr" => (PRESSURE, 101_325.0 / 760.0 * MICRO),
        "uTorr" | "µTorr" | "μTorr" => (PRESSURE, 101_325.0 / 760.0 * NANO),
        "psi" => (PRESSURE, PSI * 1e-3),
        "ksi" => (PRESSURE, PSI),
        "Mpsi" => (PRESSURE, PSI * 1e3),
        "nW" => (POWER, 1e-3),
        "uW" | "µW" | "μW" => (POWER, 1.0),
        "mW" => (POWER, 1e3),
        "W" | "VA" => (POWER, 1e6),
        "kW" => (POWER, 1e9),
        "mJ" => (ENERGY, 1e3),
        "J" | "Nm" | "VAs" | "CV" | "Ws" => (ENERGY, 1e6),
        "kJ" => (ENERGY, 1e9),
        "kWh" => (ENERGY, 3.6e12),
        "eV" => (ENERGY, ELECTRONVOLT * 1e6),
        "keV" => (ENERGY, ELECTRONVOLT * 1e9),
        "MeV" => (ENERGY, ELECTRONVOLT * 1e12),
        "cal" => (ENERGY, 4.184e6),
        "kcal" => (ENERGY, 4.184e9),
        "A" | "nA" | "uA" | "µA" | "μA" | "mA" | "kA" | "MA" | "K" | "mK" | "µK" | "μK" | "uK"
        | "mol" | "nmol" | "µmol" | "μmol" | "umol" | "mmol" | "cd" | "V" | "kV" | "mV" | "MS"
        | "kS" | "S" | "mS" | "uS" | "µS" | "μS" | "Ohm" | "kOhm" | "MOhm" | "C" | "T" | "mT"
        | "G" | "Wb" | "F" | "mF" | "µF" | "μF" | "uF" | "nF" | "pF" | "H" | "mH" | "µH" | "μH"
        | "uH" | "nH" => {
            return Some(Unit {
                quantity: Quantity::REAL,
                scale: 1.0,
                compound: false,
                native: true,
                symbols: None,
                text: word.to_owned(),
            })
        }
        _ => return None,
    };
    Some(Unit {
        quantity,
        scale,
        compound: false,
        native: false,
        symbols: None,
        text: word.to_owned(),
    })
}

#[cfg(test)]
mod tests;
