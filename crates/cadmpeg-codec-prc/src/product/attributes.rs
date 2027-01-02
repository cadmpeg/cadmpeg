// SPDX-License-Identifier: Apache-2.0
//! Attribute conversion, readable nested title formatting, producer/version
//! metadata extraction, and semantic product/physics/measure extraction for
//! PRC entities.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue as IrAttrValue, SourceAttribute};
use cadmpeg_ir::declared_measures::{
    DeclaredMeasure, DeclaredQuantity, DeclaredTarget, MeasureBasis,
};
use cadmpeg_ir::ids::{AttributeId, DeclaredMeasureId, MassPropertiesId, PhysicalMaterialId};
use cadmpeg_ir::physics::{MassProperties, PhysicalMaterial, PhysicsTarget};
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
use cadmpeg_ir::CadIr;

use crate::loss::PrcLossCode;
use crate::model::common::{AttributeEntry, AttributeTitle, AttributeValue as PrcAttrValue};
use crate::model::PrcStreamModel;
use crate::prc::format_uuid;

/// Reserved attribute carrying the internal PRC authoring version integer.
pub(super) const INTERNAL_VERSION_ATTR: &str = "__PRC_RESERVED_ATTRIBUTE_PRCInternalVersion";

const KG_PER_MM3_PER_G_PER_CM3: f64 = 1.0e-6;

/// Standard integer attribute titles defined by ISO 14739-1 (`2..=19`).
pub(super) fn integer_title_name(code: u32) -> Option<&'static str> {
    match code {
        2 => Some("Title"),
        3 => Some("Subject"),
        4 => Some("Author"),
        5 => Some("Keywords"),
        6 => Some("Comments"),
        7 => Some("Template"),
        8 => Some("Last Saved By"),
        9 => Some("Revision Number"),
        10 => Some("Total Editing Time"),
        11 => Some("Last Printed"),
        12 => Some("Create Time/Date"),
        13 => Some("Last Saved Time/Date"),
        14 => Some("Number of Pages"),
        15 => Some("Number of Words"),
        16 => Some("Number of Characters"),
        17 => Some("Thumbnail"),
        18 => Some("Name of Creating Application"),
        19 => Some("Security"),
        _ => None,
    }
}

/// Renders an [`AttributeTitle`] into readable text.
pub(super) fn format_title(title: &AttributeTitle) -> String {
    match title {
        AttributeTitle::Integer(code) => {
            integer_title_name(*code).map_or_else(|| format!("attribute_{code}"), str::to_owned)
        }
        AttributeTitle::Text(text) => text.clone(),
    }
}

/// Joins an outer attribute title and an inner key-value pair title in
/// readable order.
pub(super) fn format_nested_title(outer: &AttributeTitle, inner: &AttributeTitle) -> String {
    let outer_s = format_title(outer);
    let inner_s = format_title(inner);
    if outer_s.is_empty() {
        inner_s
    } else if inner_s.is_empty() {
        outer_s
    } else {
        format!("{outer_s}/{inner_s}")
    }
}

/// Semantic fields extracted from the attributes of a product definition.
#[derive(Debug, Default)]
pub(super) struct SemanticProductProps {
    pub(super) title: Option<String>,
    pub(super) description: Option<String>,
    pub(super) part_number: Option<String>,
    pub(super) bom_properties: BTreeMap<NonBlankString, String>,
    pub(super) volume_mm3: Option<f64>,
    pub(super) area_mm2: Option<f64>,
    pub(super) mass_kg: Option<f64>,
    pub(super) density_kg_per_mm3: Option<f64>,
    pub(super) material_name: Option<String>,
    pub(super) internal_version: Option<i32>,
    pub(super) creating_app: Option<String>,
}

impl SemanticProductProps {
    /// Takes from `other` what is not stated yet.
    pub(super) fn fill_from(&mut self, other: Self) {
        self.title = self.title.take().or(other.title);
        self.description = self.description.take().or(other.description);
        self.part_number = self.part_number.take().or(other.part_number);
        for (key, value) in other.bom_properties {
            self.bom_properties.entry(key).or_insert(value);
        }
        self.volume_mm3 = self.volume_mm3.or(other.volume_mm3);
        self.area_mm2 = self.area_mm2.or(other.area_mm2);
        self.mass_kg = self.mass_kg.or(other.mass_kg);
        self.density_kg_per_mm3 = self.density_kg_per_mm3.or(other.density_kg_per_mm3);
        self.material_name = self.material_name.take().or(other.material_name);
    }
}

/// Producer and version of the source program, for the source metadata.
pub(super) fn producer_attributes(
    stream: &PrcStreamModel,
    stream_idx: usize,
    props: &SemanticProductProps,
) -> Vec<(NonBlankString, String)> {
    let prefix = if stream_idx == 0 {
        String::new()
    } else {
        format!("stream.{stream_idx}.")
    };
    let application =
        (stream.application_uuid != [0; 4]).then(|| format_uuid(stream.application_uuid));
    [
        ("application_uuid", application),
        (
            "internal_version",
            props.internal_version.map(|version| version.to_string()),
        ),
        ("creating_application", props.creating_app.clone()),
    ]
    .into_iter()
    .filter_map(|(key, value)| {
        let key = NonBlankString::new(format!("prc.{prefix}{key}"))?;
        Some((key, value?))
    })
    .collect()
}

/// Records attributes on `target`, one entry per title path in file order, and
/// collects the values that have a neutral meaning into `props`. A value that
/// `props` already holds is kept.
///
/// Each use of a prototype copies its records, so each value is charged.
pub(super) fn lower_attributes<'a>(
    ctx: &DecodeContext<'_>,
    entries: impl IntoIterator<Item = &'a AttributeEntry>,
    target: &AttributeTarget,
    id_prefix: &str,
    ir: &mut CadIr,
    props: &mut SemanticProductProps,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut grouped: Vec<(String, Vec<Option<IrAttrValue>>)> = Vec::new();
    let mut positions: BTreeMap<String, usize> = BTreeMap::new();
    for entry in entries {
        let outer = format_title(&entry.title);
        let pairs = entry.pairs.iter().map(|pair| {
            let key = format_nested_title(&entry.title, &pair.title);
            observe_semantic(&key, &outer, &pair.value, props, losses);
            let value = convert_value(&pair.value, &key, losses);
            (key, value)
        });
        let mut pairs: Vec<_> = pairs.collect();
        if pairs.is_empty() {
            pairs.push((outer.clone(), None));
        }
        for (key, value) in pairs {
            let text = match &value {
                Some(IrAttrValue::String(text)) => text.len(),
                _ => 0,
            };
            for bytes in [key.len(), text, size_of::<Option<IrAttrValue>>()] {
                ctx.retain_bytes(u64_from_index(bytes), "PRC attribute value")?;
            }
            let position = *positions.entry(key.clone()).or_insert_with(|| {
                let position = grouped.len();
                grouped.push((key, Vec::new()));
                position
            });
            if let Some(group) = grouped.get_mut(position) {
                group.1.push(value);
            }
        }
    }

    for (index, (name, values)) in grouped.into_iter().enumerate() {
        let id = AttributeId::mint(format!("prc:model:attribute#{id_prefix}-{index}"))
            .map_err(|e| CodecError::malformed(format_args!("prc attribute id: {e}")))?;
        let name = if name.is_empty() {
            "attribute".to_owned()
        } else {
            name
        };
        ctx.charge_entities(1, "PRC attribute")?;
        ir.model.attributes.push(SourceAttribute {
            values,
            ..SourceAttribute::new(id, InstanceTarget::new(target.clone()), name)
        });
    }
    Ok(())
}

/// States the collected values on a definition and records the measures, the
/// material and the mass properties that the source declares for it.
pub(super) fn state_on_definition(
    definition: &mut ProductDefinition,
    props: SemanticProductProps,
    id_prefix: &str,
    ir: &mut CadIr,
) -> Result<(), CodecError> {
    let id_error = |e: cadmpeg_ir::ids::IdentityError| {
        CodecError::malformed(format_args!("prc measure id: {e}"))
    };
    definition.title = props.title;
    definition.description = props.description;
    definition.part_number = props.part_number;
    definition.bom_properties.extend(props.bom_properties);

    let target = definition.id.clone();
    let quantities = [
        (
            "volume",
            props
                .volume_mm3
                .and_then(FiniteReal::new)
                .map(|value| DeclaredQuantity::Volume { value }),
        ),
        (
            "area",
            props
                .area_mm2
                .and_then(FiniteReal::new)
                .map(|value| DeclaredQuantity::SolidArea { value }),
        ),
    ];
    for (name, quantity) in quantities {
        let Some(quantity) = quantity else { continue };
        let id = DeclaredMeasureId::mint(format!("prc:model:declared-measure#{id_prefix}-{name}"))
            .map_err(id_error)?;
        ir.model.declared_measures.push(
            DeclaredMeasure::new(
                id,
                DeclaredTarget::Definition {
                    definition: target.clone(),
                },
                quantity,
            )
            .with_basis(MeasureBasis::Cache),
        );
    }

    let mass = props.mass_kg.and_then(PositiveReal::new);
    let density = props.density_kg_per_mm3.and_then(PositiveReal::new);
    let material = match props.material_name {
        Some(name) => {
            let id = PhysicalMaterialId::mint(format!("prc:model:physical-material#{id_prefix}"))
                .map_err(id_error)?;
            let mut material = PhysicalMaterial::new(id.clone());
            material.name = Some(name);
            material.density = density;
            ir.model.physical_materials.push(material);
            Some(id)
        }
        None => None,
    };
    if mass.is_some() || density.is_some() || material.is_some() {
        let id = MassPropertiesId::mint(format!("prc:model:mass-properties#{id_prefix}"))
            .map_err(id_error)?;
        let mut properties = MassProperties::new(
            id,
            InstanceTarget::new(PhysicsTarget::Definition { definition: target }),
        );
        properties.mass = mass;
        properties.density = density;
        properties.material = material;
        ir.model.mass_properties.push(properties);
    }
    Ok(())
}

fn convert_value(
    value: &PrcAttrValue,
    key: &str,
    losses: &mut Vec<LossNote>,
) -> Option<IrAttrValue> {
    match value {
        PrcAttrValue::None => None,
        PrcAttrValue::Int(v) => Some(IrAttrValue::Integer(i64::from(*v))),
        PrcAttrValue::Double(v) => match IrAttrValue::float(*v) {
            Some(val) => Some(val),
            None => {
                losses.push(PrcLossCode::TreeAttributeUnsupported.note(format!(
                    "PRC attribute '{key}' has non-finite decimal value {v}"
                )));
                None
            }
        },
        PrcAttrValue::Time32(secs) => {
            if *secs >= 0 {
                Some(IrAttrValue::String(format_unix_utc(i64::from(*secs))))
            } else {
                Some(IrAttrValue::Integer(i64::from(*secs)))
            }
        }
        PrcAttrValue::Text(s) => Some(IrAttrValue::String(s.clone())),
        PrcAttrValue::Time64 { high, low } => {
            losses.push(PrcLossCode::TreeAttributeUnsupported.note(format!(
                "PRC attribute '{key}' uses 64-bit timestamp ({high}, {low}); stored as raw text"
            )));
            Some(IrAttrValue::String(format!("time64:{high}:{low}")))
        }
    }
}

/// Converts non-negative Unix epoch seconds into RFC 3339 UTC text using
/// Howard Hinnant's civil-from-days algorithm (no external time crate).
pub(super) fn format_unix_utc(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let hour = sod.div_euclid(3_600);
    let minute = sod.rem_euclid(3_600).div_euclid(60);
    let second = sod.rem_euclid(60);

    let Some((year, month, day)) = civil_from_days(days) else {
        return format!("time32:{secs}");
    };
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

fn civil_from_days(days: i64) -> Option<(i64, i64, i64)> {
    let z = days.checked_add(719_468)?;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = doe
        .checked_sub(doe.checked_div(1_460)?)?
        .checked_add(doe.checked_div(36_524)?)?
        .checked_sub(doe.checked_div(146_096)?)?
        .checked_div(365)?;
    let mut year = yoe.checked_add(era.checked_mul(400)?)?;
    let doy = doe.checked_sub(
        yoe.checked_mul(365)?
            .checked_add(yoe.checked_div(4)?)?
            .checked_sub(yoe.checked_div(100)?)?,
    )?;
    let mp = doy.checked_mul(5)?.checked_add(2)?.checked_div(153)?;
    let day = doy
        .checked_sub(mp.checked_mul(153)?.checked_add(2)?.checked_div(5)?)?
        .checked_add(1)?;
    let month = if mp < 10 {
        mp.checked_add(3)?
    } else {
        mp.checked_sub(9)?
    };
    if month <= 2 {
        year = year.checked_add(1)?;
    }
    Some((year, month, day))
}

fn value_as_nonblank_text(value: &PrcAttrValue) -> Option<String> {
    match value {
        PrcAttrValue::Text(s) => {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        _ => None,
    }
}

fn observe_semantic(
    full_key: &str,
    outer_key: &str,
    value: &PrcAttrValue,
    props: &mut SemanticProductProps,
    losses: &mut Vec<LossNote>,
) {
    if outer_key == INTERNAL_VERSION_ATTR {
        if let PrcAttrValue::Int(v) = value {
            props.internal_version = Some(*v);
        }
        return;
    }

    let text = || value_as_nonblank_text(value);
    // A stored zero states no value.
    let mut number = |factor: f64| {
        let PrcAttrValue::Double(stated) = value else {
            return None;
        };
        let converted = stated * factor;
        if converted.is_finite() && converted > 0.0 {
            return Some(converted);
        }
        if *stated != 0.0 {
            losses.push(PrcLossCode::TreeAttributeUnsupported.note(format!(
                "PRC attribute '{full_key}' states {stated}, which is not a positive finite \
                 number in the document units; it is not transferred"
            )));
        }
        None
    };
    let property = |props: &mut SemanticProductProps, key: NonBlankString| {
        if let Some(text) = text() {
            props.bom_properties.entry(key).or_insert(text);
        }
    };
    // The measure titles carry the units their producers use: cubic and square
    // millimetres and kilograms for the first set, centimetres and grams for
    // the second.
    match full_key {
        "Title" => props.title = props.title.take().or_else(text),
        "Description" | "DESCRIPTION" | "Comments" => {
            props.description = props.description.take().or_else(text);
        }
        "PartNumber"
        | "Part Number"
        | "PART_NUMBER"
        | "SW-Part Number"
        | "TS_PART_NUMBER"
        | "InventorDesignTrackingProperties/Part Number" => {
            props.part_number = props.part_number.take().or_else(text);
        }
        "Name of Creating Application" | "OWNERHISTORY/ApplicationFullName" => {
            props.creating_app = props.creating_app.take().or_else(text);
        }
        "Author" | "CREATOR" | "SW-Author" => {
            property(props, cadmpeg_core::nonblank_const!("author"));
        }
        "Company" => property(props, cadmpeg_core::nonblank_const!("company")),
        "Revision Number" => property(props, cadmpeg_core::nonblank_const!("revision")),
        "Material"
        | "MATERIAL"
        | "MATERIAL/Name"
        | "CAD_MATERIAL"
        | "PTC_MATERIAL_NAME"
        | "NX_Material"
        | "InventorDesignTrackingProperties/Material" => {
            props.material_name = props.material_name.take().or_else(text);
        }
        "NX_Volume" => props.volume_mm3 = props.volume_mm3.or_else(|| number(1.0)),
        "NX_Area" => props.area_mm2 = props.area_mm2.or_else(|| number(1.0)),
        "NX_Mass" => props.mass_kg = props.mass_kg.or_else(|| number(1.0)),
        "NX_Density" => {
            props.density_kg_per_mm3 = props.density_kg_per_mm3.or_else(|| number(1.0));
        }
        "InventorDesignTrackingProperties/kVolumeDesignTrackingProperties" => {
            props.volume_mm3 = props.volume_mm3.or_else(|| number(1.0e3));
        }
        "InventorDesignTrackingProperties/kSurfaceAreaDesignTrackingProperties" => {
            props.area_mm2 = props.area_mm2.or_else(|| number(1.0e2));
        }
        "InventorDesignTrackingProperties/kMassDesignTrackingProperties" => {
            props.mass_kg = props.mass_kg.or_else(|| number(1.0e-3));
        }
        "InventorDesignTrackingProperties/kDensityDesignTrackingProperties" => {
            props.density_kg_per_mm3 = props
                .density_kg_per_mm3
                .or_else(|| number(KG_PER_MM3_PER_G_PER_CM3));
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::common::AttributePair;
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};

    #[test]
    fn formats_integer_and_nested_titles() {
        assert_eq!(format_title(&AttributeTitle::Integer(4)), "Author");
        assert_eq!(format_title(&AttributeTitle::Integer(99)), "attribute_99");
        assert_eq!(
            format_nested_title(
                &AttributeTitle::Text("Dimensions".into()),
                &AttributeTitle::Text("Volume".into())
            ),
            "Dimensions/Volume"
        );
        assert_eq!(
            format_nested_title(
                &AttributeTitle::Text("Description".into()),
                &AttributeTitle::Text(String::new())
            ),
            "Description"
        );
    }

    #[test]
    fn formats_unix_epoch_seconds_as_utc_rfc3339() {
        assert_eq!(format_unix_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_unix_utc(1_240_428_288), "2009-04-22T19:24:48Z");
        assert_eq!(format_unix_utc(981_204_000), "2001-02-03T12:40:00Z");
    }

    #[test]
    fn lowers_all_attribute_types_and_extracts_nx_measures() {
        let entries = vec![
            AttributeEntry {
                title: AttributeTitle::Text(INTERNAL_VERSION_ATTR.into()),
                pairs: vec![AttributePair {
                    title: AttributeTitle::Text(String::new()),
                    value: PrcAttrValue::Int(18063),
                }],
            },
            AttributeEntry {
                title: AttributeTitle::Integer(4),
                pairs: vec![AttributePair {
                    title: AttributeTitle::Text(String::new()),
                    value: PrcAttrValue::Text("Engineer".into()),
                }],
            },
            AttributeEntry {
                title: AttributeTitle::Text("Empty".into()),
                pairs: vec![AttributePair {
                    title: AttributeTitle::Text(String::new()),
                    value: PrcAttrValue::None,
                }],
            },
            AttributeEntry {
                title: AttributeTitle::Text("NX_Volume".into()),
                pairs: vec![AttributePair {
                    title: AttributeTitle::Text(String::new()),
                    value: PrcAttrValue::Double(1000.0),
                }],
            },
            AttributeEntry {
                title: AttributeTitle::Text("NX_Mass".into()),
                pairs: vec![AttributePair {
                    title: AttributeTitle::Text(String::new()),
                    value: PrcAttrValue::Double(0.0078),
                }],
            },
            AttributeEntry {
                title: AttributeTitle::Text("NX_Density".into()),
                pairs: vec![AttributePair {
                    title: AttributeTitle::Text(String::new()),
                    value: PrcAttrValue::Double(7.8e-6),
                }],
            },
            AttributeEntry {
                title: AttributeTitle::Text("Material".into()),
                pairs: vec![AttributePair {
                    title: AttributeTitle::Text(String::new()),
                    value: PrcAttrValue::Text("Steel".into()),
                }],
            },
            AttributeEntry {
                title: AttributeTitle::Text("PartNumber".into()),
                pairs: vec![AttributePair {
                    title: AttributeTitle::Text(String::new()),
                    value: PrcAttrValue::Text("PN-42".into()),
                }],
            },
        ];

        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        let mut props = SemanticProductProps::default();
        let arena = DecodeArena::new();
        let ctx =
            DecodeContext::for_loaded_input(&arena, &DecodePolicy::default(), 0).expect("context");
        lower_attributes(
            &ctx,
            &entries,
            &AttributeTarget::Document,
            "test",
            &mut ir,
            &mut props,
            &mut losses,
        )
        .expect("attributes lower");
        assert_eq!(ir.model.attributes.len(), 8);
        assert!(losses.is_empty());
        assert_eq!(props.internal_version, Some(18063));
        assert_eq!(props.part_number.as_deref(), Some("PN-42"));
        assert_eq!(props.material_name.as_deref(), Some("Steel"));
        assert_eq!(props.volume_mm3, Some(1000.0));
        assert_eq!(ir.model.attributes[2].values, vec![None]);
    }

    #[test]
    fn a_negative_mass_adds_a_loss() {
        let entries = [AttributeEntry {
            title: AttributeTitle::Text("NX_Mass".into()),
            pairs: vec![AttributePair {
                title: AttributeTitle::Text(String::new()),
                value: PrcAttrValue::Double(-2.0),
            }],
        }];
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        let mut props = SemanticProductProps::default();
        let arena = DecodeArena::new();
        let ctx =
            DecodeContext::for_loaded_input(&arena, &DecodePolicy::default(), 0).expect("context");
        lower_attributes(
            &ctx,
            &entries,
            &AttributeTarget::Document,
            "test",
            &mut ir,
            &mut props,
            &mut losses,
        )
        .expect("attributes lower");
        assert_eq!(props.mass_kg, None);
        let [loss] = losses.as_slice() else {
            panic!("{losses:?}");
        };
        assert_eq!(loss.code, PrcLossCode::TreeAttributeUnsupported.kind());
    }
}
