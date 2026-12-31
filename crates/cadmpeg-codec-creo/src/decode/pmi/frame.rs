// SPDX-License-Identifier: Apache-2.0
//! Stored zone and modifier fields of a tolerance segment.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::NativeName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::pmi::modifiers::{DefinedAreaUnit, ToleranceModifier};
use cadmpeg_ir::pmi::zones::ToleranceZoneForm;
use cadmpeg_ir::pmi::{PmiQuantity, PmiValue};
use cadmpeg_ir::scalar::{Length, PositiveLength};

use crate::attributes::Value;

const VALUE_TOLERANCE: f64 = 1.0e-9;

pub(super) fn magnitude_matches(shown: f64, stored: f64) -> bool {
    (shown - stored).abs() <= VALUE_TOLERANCE
}
const LOGICALS: [&[u8]; 7] = [
    b"PTC_GTOL_DIAMETER_SYMBOL",
    b"PTC_GTOL_FREE_STATE",
    b"PTC_GTOL_STATICAL_TOL",
    b"PTC_GTOL_TANGENT_PLANE",
    b"PTC_GTOL_SET_BOUNDARY",
    b"PTC_GTOL_ALLOVER_SYMBOL",
    b"PTC_GTOL_PROFBOUNDARY_OUTSIDE",
];

#[derive(Default)]
pub(super) struct Flags<'a> {
    logicals: [Option<bool>; 7],
    material: Option<&'a [u8]>,
    projection: Option<&'a [u8]>,
    projection_length: Option<f64>,
    profile: Option<&'a [u8]>,
    share_datums: Option<bool>,
    unit_area_display: Option<&'a [u8]>,
    invalid: bool,
}

pub(super) fn flag(name: &[u8]) -> bool {
    LOGICALS.contains(&name)
        || matches!(
            name,
            b"PTC_GTOL_MATERIAL_CONDITION"
                | b"PTC_GTOL_PROJTOLZONE_TYPE"
                | b"PTC_GTOL_PROJTOLZONE_TOL"
                | b"PTC_PROFBOUNDARY_TYPE"
                | b"PTC_GTOL_COMP_SHARE_DTM_REFS"
                | b"PTC_GTOL_UNITAREA_DISP_TYPE"
        )
}

impl<'a> Flags<'a> {
    pub(super) fn add(&mut self, name: &[u8], value: Value<'a>) -> bool {
        if let Some(slot) = LOGICALS.iter().position(|known| *known == name) {
            let Value::Logical(Some(value)) = value else {
                self.invalid = true;
                return false;
            };
            let Some(held) = self.logicals.get_mut(slot) else {
                return false;
            };
            return *held.get_or_insert(value) != value;
        }
        if name == b"PTC_GTOL_COMP_SHARE_DTM_REFS" {
            let Value::Logical(Some(value)) = value else {
                self.invalid = true;
                return false;
            };
            return *self.share_datums.get_or_insert(value) != value;
        }
        if name == b"PTC_GTOL_PROJTOLZONE_TOL" {
            let Value::Real(Some(value)) = value else {
                self.invalid = true;
                return false;
            };
            return self.projection_length.get_or_insert(value).to_bits() != value.to_bits();
        }
        let held = match name {
            b"PTC_GTOL_MATERIAL_CONDITION" => &mut self.material,
            b"PTC_GTOL_PROJTOLZONE_TYPE" => &mut self.projection,
            b"PTC_PROFBOUNDARY_TYPE" => &mut self.profile,
            b"PTC_GTOL_UNITAREA_DISP_TYPE" => &mut self.unit_area_display,
            _ => return false,
        };
        let Value::Text(value) = value else {
            self.invalid = true;
            return false;
        };
        *held.get_or_insert(value) != value
    }
}

#[derive(Debug, Default)]
pub(super) struct Frame {
    pub(super) modifiers: Vec<ToleranceModifier>,
    pub(super) zone: Option<ToleranceZoneForm>,
    pub(super) displacement: Option<Length>,
    pub(super) maximum: Option<PositiveLength>,
    pub(super) unit: Option<PmiValue>,
    pub(super) area: Option<DefinedAreaUnit>,
    pub(super) second_unit: Option<PmiValue>,
    pub(super) native_options: NativeOptions,
    pub(super) unread: bool,
    pub(super) tangent_display_assumed: bool,
}

pub(super) fn displayed(bytes: &[u8]) -> Option<&str> {
    std::str::from_utf8(bytes.strip_prefix(b"\xe8").unwrap_or(bytes)).ok()
}

pub(super) fn magnitude(bytes: &[u8]) -> Option<f64> {
    let text = displayed(bytes)?;
    let text = text
        .strip_prefix("S⌀")
        .or_else(|| text.strip_prefix('⌀'))
        .unwrap_or(text);
    number(text).map(|(value, _)| value)
}

fn number_with_precision(text: &str) -> Option<(f64, usize, &str)> {
    let count = text
        .bytes()
        .take_while(|b| b.is_ascii_digit() || *b == b'.')
        .count();
    let token = text.get(..count)?;
    let decimals = token.split_once('.').map_or(0, |(_, frac)| frac.len());
    let value = token.parse::<f64>().ok()?;
    value
        .is_finite()
        .then_some((value, decimals, text.get(count..)?))
}

fn number(text: &str) -> Option<(f64, &str)> {
    number_with_precision(text).map(|(value, _, rest)| (value, rest))
}

fn dual_unit_matches(primary: f64, secondary: f64, decimals: usize, scale: f64) -> bool {
    use cadmpeg_ir::design::units::UnitSymbol;
    const MM_PER_INCH: f64 = UnitSymbol::In.canonical().0;
    if decimals > 15 {
        return false;
    }
    let Ok(exponent) = i32::try_from(decimals) else {
        return false;
    };
    let Some(negative) = exponent.checked_neg() else {
        return false;
    };
    let tolerance = 0.5 * 10.0_f64.powi(negative) + VALUE_TOLERANCE;
    let expected = match UnitSymbol::from_canonical_scale(
        &[UnitSymbol::Mm, UnitSymbol::In],
        scale,
        VALUE_TOLERANCE,
    ) {
        Some(UnitSymbol::Mm) => primary / MM_PER_INCH,
        Some(_) => primary * MM_PER_INCH,
        None => return false,
    };
    (secondary - expected).abs() <= tolerance
}

impl Frame {
    pub(super) fn has_lengths(&self) -> bool {
        self.displacement.is_some()
            || self.maximum.is_some()
            || self.unit.is_some()
            || self.modifiers.iter().any(|modifier| {
                matches!(
                    modifier,
                    ToleranceModifier::ProjectedZone { length: Some(_) }
                )
            })
    }
    pub(super) fn read(text: Option<&[u8]>, scale: f64, model_unit: bool) -> Self {
        let mut frame = Self::default();
        let complete = text
            .and_then(displayed)
            .and_then(|text| frame.parse(text, scale));
        frame.unread = text.is_some_and(|text| !text.is_empty()) && complete.is_none();
        if !model_unit && frame.has_lengths() {
            frame.displacement = None;
            frame.maximum = None;
            frame.unit = None;
            frame.area = None;
            frame.second_unit = None;
            for modifier in &mut frame.modifiers {
                if let ToleranceModifier::ProjectedZone { length } = modifier {
                    *length = None;
                }
            }
            frame.unread = true;
        }
        if frame.unread {
            frame.keep_text(text);
        }
        frame
    }

    fn parse(&mut self, text: &str, scale: f64) -> Option<()> {
        let text = if let Some(rest) = text.strip_prefix("S⌀") {
            self.zone = Some(ToleranceZoneForm::Spherical);
            rest
        } else if let Some(rest) = text.strip_prefix('⌀') {
            self.zone = Some(ToleranceZoneForm::CylindricalOrCircular);
            rest
        } else {
            text
        };
        let (magnitude, mut rest) = number(text)?;
        if let Some(after) = rest.strip_prefix(" [") {
            let (secondary, decimals, after) = number_with_precision(after)?;
            let after = after.strip_prefix(']')?;
            dual_unit_matches(magnitude, secondary, decimals, scale).then_some(())?;
            rest = after;
        }
        while !rest.trim_start_matches(' ').is_empty() {
            rest = rest.trim_start_matches(' ');
            let mut chars = rest.chars();
            let symbol = chars.next()?;
            rest = chars.as_str();
            match symbol {
                'Ⓜ' => self.symbol(ToleranceModifier::MaximumMaterialRequirement)?,
                'Ⓛ' => self.symbol(ToleranceModifier::LeastMaterialRequirement)?,
                'Ⓕ' => self.symbol(ToleranceModifier::FreeState)?,
                'Ⓣ' => self.symbol(ToleranceModifier::TangentPlane)?,
                '\u{e002}' => self.symbol(ToleranceModifier::StatisticalTolerance)?,
                'Ⓟ' => {
                    let (value, after) = number(rest)?;
                    self.symbol(ToleranceModifier::ProjectedZone {
                        length: Some(PositiveLength::new(value * scale)?),
                    })?;
                    rest = after;
                }
                'Ⓤ' => {
                    self.displacement.is_none().then_some(())?;
                    let (value, after) = number(rest)?;
                    self.displacement = Some(Length::new(value * scale)?);
                    rest = after;
                }
                '⌀' => {
                    (self.maximum.is_none() && self.has_material()).then_some(())?;
                    let (value, after) = number(rest)?;
                    (value > magnitude).then_some(())?;
                    rest = after.strip_prefix(" MAX")?;
                    self.maximum = Some(PositiveLength::new(value * scale)?);
                }
                '/' => {
                    self.unit.is_none().then_some(())?;
                    rest = rest.trim_start_matches(' ');
                    let (mut area, body) = if let Some(after) = rest.strip_prefix('⌀') {
                        (Some(DefinedAreaUnit::Circular), after)
                    } else {
                        (None, rest)
                    };
                    let (value, after) = number(body)?;
                    let first = unit(value, scale)?;
                    rest = after;
                    let mut second = None;
                    if let Some(after) = rest.trim_start_matches(' ').strip_prefix('X') {
                        area.is_none().then_some(())?;
                        let (value, after) = number(after.trim_start_matches(' '))?;
                        second = Some(unit(value, scale)?);
                        area = Some(DefinedAreaUnit::Rectangular);
                        rest = after;
                    }
                    self.unit = Some(first);
                    self.area = area;
                    self.second_unit = second;
                }
                _ => return None,
            }
        }
        Some(())
    }

    fn has_material(&self) -> bool {
        self.modifiers.iter().any(|modifier| {
            matches!(
                modifier,
                ToleranceModifier::MaximumMaterialRequirement
                    | ToleranceModifier::LeastMaterialRequirement
            )
        })
    }

    fn symbol(&mut self, modifier: ToleranceModifier) -> Option<()> {
        if self
            .modifiers
            .iter()
            .any(|held| std::mem::discriminant(held) == std::mem::discriminant(&modifier))
            || (matches!(
                modifier,
                ToleranceModifier::MaximumMaterialRequirement
                    | ToleranceModifier::LeastMaterialRequirement
            ) && self.has_material())
        {
            return None;
        }
        self.modifiers.push(modifier);
        Some(())
    }

    fn keep_text(&mut self, text: Option<&[u8]>) {
        if let Some(text) = text.and_then(displayed).and_then(NonBlankString::new) {
            self.native_options.insert(
                cadmpeg_ir::codec_name!("creo:tolerance_text"),
                NativeOption::Text(Dimension::Literal(text)),
            );
        }
    }

    pub(super) fn attributes(&mut self, flags: &Flags<'_>, text: Option<&[u8]>, scale: f64) {
        let [diameter, free, statistical, tangent, boundary, all_over, outside] = flags.logicals;
        self.tangent_display_assumed =
            tangent == Some(false) && self.modifiers.contains(&ToleranceModifier::TangentPlane);
        let complete = text.is_some_and(|text| !text.is_empty()) && !self.unread;
        if complete
            && (diameter.is_some_and(|v| v != self.zone.is_some())
                || free
                    .is_some_and(|v| v != self.modifiers.contains(&ToleranceModifier::FreeState))
                || statistical.is_some_and(|v| {
                    v != self
                        .modifiers
                        .contains(&ToleranceModifier::StatisticalTolerance)
                }))
        {
            self.unread = true;
        }
        if diameter == Some(true) && self.zone.is_none() {
            self.zone = Some(ToleranceZoneForm::CylindricalOrCircular);
        }
        for (set, modifier) in [
            (free, ToleranceModifier::FreeState),
            (statistical, ToleranceModifier::StatisticalTolerance),
            (tangent, ToleranceModifier::TangentPlane),
        ] {
            if set == Some(true) && !self.modifiers.contains(&modifier) {
                self.unread |= complete;
                self.modifiers.push(modifier);
            }
        }
        for (set, name) in [
            (
                boundary,
                cadmpeg_core::nonblank_literal!("PTC_GTOL_SET_BOUNDARY"),
            ),
            (
                all_over,
                cadmpeg_core::nonblank_literal!("PTC_GTOL_ALLOVER_SYMBOL"),
            ),
        ] {
            if set == Some(true) {
                self.modifiers
                    .push(ToleranceModifier::Native(NativeName::text(
                        cadmpeg_ir::codec_id!("creo"),
                        name,
                    )));
            }
        }
        let material = match flags.material {
            Some(b"MMC") => Some(ToleranceModifier::MaximumMaterialRequirement),
            Some(b"LMC") => Some(ToleranceModifier::LeastMaterialRequirement),
            None | Some(b"None") => None,
            Some(value) => {
                self.keep(cadmpeg_ir::codec_name!("creo:material_condition"), value);
                None
            }
        };
        if let Some(modifier) = material {
            if !self.modifiers.contains(&modifier) {
                self.unread |= complete;
                if self.symbol(modifier).is_none() {
                    self.unread = true;
                }
            }
        } else if complete && flags.material == Some(b"None") && self.has_material() {
            self.unread = true;
        }
        let projected = self.modifiers.iter().find_map(|modifier| match modifier {
            ToleranceModifier::ProjectedZone { length } => Some(*length),
            _ => None,
        });
        if let Some(value) = flags.projection_length {
            let length = Length::new(value * scale);
            if !length
                .zip(projected.flatten())
                .is_some_and(|(a, b)| (a.get() - b.get()).abs() <= VALUE_TOLERANCE * scale)
            {
                self.unread = true;
                if let Some(length) = length {
                    self.native_options.insert(
                        cadmpeg_ir::codec_name!("creo:projection_length"),
                        NativeOption::Length(Dimension::Literal(length)),
                    );
                }
            }
        }
        if let Some(value) = flags
            .projection
            .filter(|v| !matches!(*v, b"None" | b"Inside GTOL"))
        {
            self.keep(cadmpeg_ir::codec_name!("creo:projection_type"), value);
        }
        if self.displacement.is_none() {
            self.unread |= outside == Some(true);
            self.unread |= flags.profile == Some(b"Unequal");
        }
        if let Some(value) = flags
            .profile
            .filter(|v| !matches!(*v, b"Bilateral" | b"Biliteral" | b"Unequal"))
        {
            self.keep(cadmpeg_ir::codec_name!("creo:profile_boundary"), value);
        }
        if flags.share_datums == Some(true) {
            self.unread = true;
        }
        if let Some(value) = flags.unit_area_display.filter(|v| *v != b"DXD") {
            self.keep(cadmpeg_ir::codec_name!("creo:unit_area_display"), value);
        }
        self.unread |= flags.invalid;
        if self.unread {
            self.keep_text(text);
        }
    }

    fn keep(&mut self, name: cadmpeg_ir::design::names::CodecName, value: &[u8]) {
        self.unread = true;
        if let Some(value) = std::str::from_utf8(value)
            .ok()
            .and_then(NonBlankString::new)
        {
            self.native_options
                .insert(name, NativeOption::Text(Dimension::Literal(value)));
        }
    }
}

fn unit(value: f64, scale: f64) -> Option<PmiValue> {
    PmiValue::new(
        PositiveLength::new(value * scale)?.get(),
        PmiQuantity::Length,
    )
}

#[cfg(test)]
mod tests;
