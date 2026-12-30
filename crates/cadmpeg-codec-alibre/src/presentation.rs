// SPDX-License-Identifier: Apache-2.0
//! The document settings of `STEP_DATA`: the document profile, the part
//! configurations, the product versions, and the controls of the dimensions
//! (`alibre.md` §4.9).
//!
//! The settings stay in one native record, one text for each entity. The face color of a part is also
//! the appearance of its product definition, where the profile and the active
//! configuration state the same color.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{Identity, ProductDefinitionId};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Color;
use serde_json::{Map, Value as Json};

use crate::light_config::argb_i32_to_rgba;
use crate::loss::AlibreLossCode;
use crate::part21::{Instance, Part21, Value};

const FACE_COLOR: &str = "Face Color";
const OPAQUE: u8 = u8::MAX;
const CONFIGURATION_COLORS: usize = 11;

/// The entities whose references the settings follow without limit.
const ROOTS: [&str; 3] = ["PROFILE", "DESIGNPARTCONFIGURATION", "PRODUCTVERSION"];
/// The entities of a dimension that hold no geometry of the part.
const DIMENSION_RECORDS: [&str; 11] = [
    "DESIGNDIMENSION",
    "LINEARDIMENSION",
    "DIMENSIONANNOTATION",
    "COMPOSITEMEASUREMENT",
    "MEASUREMENT",
    "TOLERANCE",
    "MEASUREMENTFORMAT",
    "MEASUREMENTSEGMENTFORMAT",
    "TEXTBUNDLE",
    "FONTDESCRIPTION",
    "POINTHOLDERXYZ",
];

/// The names of the pairs that repeat a component reference with its path on
/// the drive of the author (`alibre.md` §5.3).
const COMPONENT_PAIRS: [&str; 2] = ["constituents\\", "__ConstituentMinorVersions\\"];

#[derive(Debug, Default)]
pub(crate) struct Settings {
    records: BTreeMap<u32, String>,
    face_color: Option<Color>,
    unmapped: Vec<String>,
}

fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Str(text) => text.is_empty(),
        Value::List(items) => items.iter().all(is_empty),
        _ => false,
    }
}

fn named<'a>(part: &'a Part21, class: &'a str) -> impl Iterator<Item = &'a Instance> {
    part.instances
        .values()
        .filter(move |instance| instance.name == class)
}

fn named_pair(record: &Instance) -> Option<(&str, &Value)> {
    let [name, value] = record.args.as_slice() else {
        return None;
    };
    let name = name.as_str()?;
    record.name.ends_with("PAIR").then_some((name, value))
}

/// The color that the `Face Color` pairs and attribute 11 of the active
/// configuration of the part both state.
fn face_color(part: &Part21, pairs: &[&Value]) -> Result<Option<Color>, String> {
    let mut roots = named(part, "DESIGNPART");
    let (Some(root), None) = (roots.next(), roots.next()) else {
        return Ok(None);
    };
    let Some((first, others)) = pairs.split_first() else {
        return Ok(None);
    };
    let configured = root
        .arg(27)
        .and_then(Value::as_ref)
        .and_then(|active| part.of(active, "DESIGNPARTCONFIGURATION"))
        .and_then(|active| active.arg(CONFIGURATION_COLORS)?.as_list()?.first());
    if others.iter().any(|other| other != first) || configured != Some(*first) {
        return Err(
            "the face color of the profile is not the color of the active configuration".to_owned(),
        );
    }
    let Some([red, green, blue, OPAQUE]) = first.as_int().and_then(argb_i32_to_rgba) else {
        return Err("the face color is not an opaque color of four bytes".to_owned());
    };
    let [red, green, blue] = [red, green, blue].map(|channel| f64::from(channel) / 255.0);
    Ok(Color::new(red, green, blue, 1.0))
}

pub(crate) fn read(part: &Part21) -> Settings {
    let mut settings = Settings::default();
    let mut colors = Vec::new();
    for profile in named(part, "PROFILE") {
        let mut pairs = BTreeMap::new();
        for item in profile.arg(0).and_then(Value::as_list).unwrap_or_default() {
            let Some((name, value)) = item.as_ref().and_then(|id| named_pair(part.get(id)?)) else {
                settings.unmapped.push(format!(
                    "profile #{} lists an entry that is no named pair",
                    profile.id
                ));
                continue;
            };
            if pairs
                .insert(name, value)
                .is_some_and(|other| other != value)
            {
                settings.unmapped.push(format!(
                    "profile #{} states two values for {name:?}",
                    profile.id
                ));
            }
            if name == FACE_COLOR {
                colors.push(value);
            }
        }
    }
    let configurations: Vec<_> = named(part, "DESIGNPARTCONFIGURATION").collect();
    if configurations.len() > 1 {
        settings.unmapped.push(format!(
            "the part has {} configurations, and only the active one decodes",
            configurations.len()
        ));
    }
    for configuration in configurations {
        let filled = configuration
            .args
            .iter()
            .enumerate()
            .skip(8)
            .filter(|(index, value)| *index != CONFIGURATION_COLORS && !is_empty(value))
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        if !filled.is_empty() {
            settings.unmapped.push(format!(
                "part configuration #{} fills attributes {filled:?}",
                configuration.id
            ));
        }
    }
    match face_color(part, &colors) {
        Ok(color) => settings.face_color = color,
        Err(reason) => settings.unmapped.push(reason),
    }
    let roots = |classes: &[&str]| {
        part.instances
            .values()
            .filter(|instance| classes.contains(&instance.name.as_str()))
            .map(|instance| instance.id)
            .collect::<Vec<_>>()
    };
    let mut records = part.reached(roots(&ROOTS), |record| {
        !named_pair(record).is_some_and(|(name, _)| {
            COMPONENT_PAIRS
                .iter()
                .any(|component| name.starts_with(component))
        })
    });
    records.extend(part.reached(roots(&["DESIGNDIMENSION"]), |record| {
        DIMENSION_RECORDS.contains(&record.name.as_str())
    }));
    settings.records = records
        .into_iter()
        .map(|(id, instance)| (id, instance.to_string()))
        .collect();
    settings
}

impl Settings {
    pub(crate) fn note(&self) -> Option<LossNote> {
        (!self.unmapped.is_empty()).then(|| {
            AlibreLossCode::HistoryPresentationUnmapped.note(format!(
                "document settings are not mapped: {}",
                self.unmapped.join("; ")
            ))
        })
    }

    pub(crate) fn state(
        self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        ir: &mut CadIr,
        definition: Option<&ProductDefinitionId>,
    ) -> Result<(), CodecError> {
        if !self.records.is_empty() {
            ctx.charge_entities(
                u64_from_index(self.records.len()),
                "store Alibre document settings",
            )?;
            let id = Identity::new("alibre:model:document-settings#root")
                .map_err(CodecError::malformed)?;
            let records: Map<_, _> = self
                .records
                .into_iter()
                .map(|(id, text)| (id.to_string(), Json::from(text)))
                .collect();
            let fields = Map::from_iter([("records".to_owned(), Json::Object(records))]);
            ir.native
                .own_mut(token)
                .arenas_mut()
                .entry(cadmpeg_core::nonblank_literal!("document_settings"))
                .or_default()
                .push(cadmpeg_ir::NativeRecord::new(id, fields)?);
        }
        if let Some((color, definition)) = self.face_color.zip(definition) {
            ctx.charge_entities(2, "state the Alibre part color")?;
            let id = cadmpeg_ir::ids::AppearanceId::try_from(
                "alibre:model:appearance#face-color".to_owned(),
            )
            .map_err(CodecError::malformed)?;
            ir.model
                .appearances
                .push(Appearance::of_color(id.clone(), FACE_COLOR, color));
            ir.model.appearance_bindings.push(AppearanceBinding::new(
                cadmpeg_ir::ids::AppearanceBindingId::try_from(
                    "alibre:model:appearance-binding#face-color".to_owned(),
                )
                .map_err(CodecError::malformed)?,
                AppearanceTarget::Definition(definition.clone()),
                id,
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
