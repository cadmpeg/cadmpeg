// SPDX-License-Identifier: Apache-2.0
//! Partial Loft definitions with source selections and parameter bindings.

use cadmpeg_core::decode::{unique_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::{Loft, LoftShape, Section, SectionForm};
use cadmpeg_ir::design::options::{
    Boolean, BooleanOp, NativeOption, NativeOptions, SolidOutput, Targets,
};
use cadmpeg_ir::design::selection::{Anchor, OrderedSelection, Picks, Selection};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::design::{PmDcParameter, PmDcUnitDimension, ReadParameter};
use crate::feature::{FeatureInventory, PmDcFeature, PmDcFeatureProperty, PmDcFeaturePropertyKind};
use crate::loss::InventorLossCode;

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    inventory: &FeatureInventory,
    parameters: &[PmDcParameter],
    reads: &[ReadParameter],
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let sources = unique_index(
        inventory
            .features
            .iter()
            .map(|source| (source.id(), source)),
    );
    let properties = unique_index(inventory.properties.iter().map(|property| {
        (
            (
                property.identity.segment_token.as_str(),
                property.identity.record_ordinal,
            ),
            property,
        )
    }));
    let parameters = unique_index(parameters.iter().map(|parameter| {
        (
            (
                parameter.identity.segment_token.as_str(),
                parameter.identity.record_ordinal,
            ),
            parameter,
        )
    }));
    let reads = unique_index(
        reads
            .iter()
            .map(|parameter| (parameter.native_ref.as_str(), parameter)),
    );
    for feature in &mut ir.design.features {
        let FeatureOperation::Native {
            kind,
            native_options,
            source_settings,
            ..
        } = &feature.definition.operation
        else {
            continue;
        };
        if kind.as_str() != "inventor:Loft" {
            continue;
        }
        let Some(source) = feature
            .native_ref
            .as_ref()
            .and_then(|id| sources.get(id.as_str()))
            .and_then(Option::as_ref)
        else {
            continue;
        };
        let property = |ordinal| {
            properties
                .get(&(source.identity.segment_token.as_str(), ordinal))
                .and_then(Option::as_ref)
                .copied()
        };
        let Some((sections, boolean)) = loft_sections(source, property) else {
            continue;
        };
        ctx.charge_entities(1, "project partial Inventor Loft")?;
        let mut options = native_options.clone();
        for (slot, reference) in source.properties.references().iter().enumerate() {
            let Some(ordinal) = reference.record_ordinal().filter(|_| reference.qualified()) else {
                continue;
            };
            let key = cadmpeg_ir::design::names::CodecName::new(
                &cadmpeg_ir::codec_id!("inventor"),
                &format!("loft_slot_{slot}"),
            )
            .ok_or_else(|| CodecError::malformed("Inventor feature slot key is blank"))?;
            let value = parameters
                .get(&(source.identity.segment_token.as_str(), ordinal))
                .and_then(Option::as_ref)
                .and_then(|raw| reads.get(raw.id().as_str()))
                .and_then(Option::as_ref)
                .map(|read| parameter_option(read))
                .or_else(|| {
                    property(ordinal).and_then(|record| match record.kind {
                        PmDcFeaturePropertyKind::Boolean { value, .. } => {
                            Some(NativeOption::Bool(Dimension::Literal(value)))
                        }
                        PmDcFeaturePropertyKind::Enumeration { value, .. } => {
                            Some(NativeOption::Integer(Dimension::Literal(i64::from(value))))
                        }
                        _ => cadmpeg_core::text::NonBlankString::new(record.id())
                            .map(|id| NativeOption::Text(Dimension::Literal(id))),
                    })
                });
            if let Some(value) = value {
                ctx.charge_entities(1, "retain Inventor feature operand")?;
                options.insert(key, value);
            }
        }
        let settings = source_settings.clone();
        for (section_index, section) in sections.iter().enumerate() {
            let PmDcFeaturePropertyKind::LoftSection {
                parameters: references,
                ..
            } = section.kind
            else {
                continue;
            };
            for (index, reference) in references.iter().enumerate() {
                let Some(ordinal) = reference.record_ordinal().filter(|_| reference.qualified())
                else {
                    continue;
                };
                let Some(read) = parameters
                    .get(&(source.identity.segment_token.as_str(), ordinal))
                    .and_then(Option::as_ref)
                    .and_then(|raw| reads.get(raw.id().as_str()))
                    .and_then(Option::as_ref)
                else {
                    continue;
                };
                let key = cadmpeg_ir::design::names::CodecName::new(
                    &cadmpeg_ir::codec_id!("inventor"),
                    &format!("loft_section_{section_index}_parameter_{index}"),
                )
                .ok_or_else(|| CodecError::malformed("Inventor section parameter key is blank"))?;
                ctx.charge_entities(1, "retain Inventor loft section parameter")?;
                options.insert(key, parameter_option(read));
            }
        }
        let [first, last] = sections;
        let Some(first) = selection(first) else {
            continue;
        };
        let Some(last) = selection(last) else {
            continue;
        };
        feature.definition.operation = partial_loft([first, last], boolean, options, settings);
        losses.push(InventorLossCode::FeatureLoftDefinitionPartial.note("Loft section order and parameter bindings are retained; section members, correspondence, shape controls, and result-body joins remain unresolved."));
    }
    Ok(())
}

fn parameter_option(read: &ReadParameter) -> NativeOption {
    match read.dimension {
        PmDcUnitDimension::Length => NativeOption::Length(Dimension::Parameter(read.id.clone())),
        PmDcUnitDimension::Angle => NativeOption::Angle(Dimension::Parameter(read.id.clone())),
        PmDcUnitDimension::Dimensionless => {
            NativeOption::Real(Dimension::Parameter(read.id.clone()))
        }
    }
}

fn selection(record: &PmDcFeatureProperty) -> Option<OrderedSelection> {
    Some(Selection {
        at: Anchor::Input,
        picks: Picks::Unread,
        native: Some(vec![record.id()].try_into().ok()?),
    })
}

fn loft_sections<'a>(
    source: &PmDcFeature,
    property: impl Fn(u32) -> Option<&'a PmDcFeatureProperty>,
) -> Option<([&'a PmDcFeatureProperty; 2], Boolean)> {
    use crate::feature::{PmDcFeatureEnumFamily, PmDcFeatureReferenceFamily};
    let slots = source.properties.references();
    if source.properties.marker() != 2
        || slots.len() != 14
        || slots.iter().enumerate().any(|(slot, reference)| {
            reference.index() != 0 && ![0, 1, 2, 9, 10, 13].contains(&slot)
        })
    {
        return None;
    }
    let resolve = |reference: crate::pmdc::PmDcReference| {
        if !reference.qualified() {
            return None;
        }
        let record = property(reference.record_ordinal()?)?;
        (record.identity.segment_token == source.identity.segment_token
            && record.save_version_major == source.save_version_major())
        .then_some(record)
    };
    for slot in [2, 9] {
        if !matches!(
            resolve(slots[slot])?.kind,
            PmDcFeaturePropertyKind::Boolean { value: false, .. }
        ) {
            return None;
        }
    }
    let zero_control = |record: &PmDcFeatureProperty, type_id| {
        record.identity.type_id.as_str() == crate::pmdc::type_id_string(type_id)
            && matches!(
                record.kind,
                PmDcFeaturePropertyKind::Enumeration {
                    family: PmDcFeatureEnumFamily::Auxiliary,
                    type_value: 2,
                    value: 0
                }
            )
    };
    if !zero_control(
        resolve(slots[10])?,
        crate::feature::loft_sweep::LOFT_MODE_TYPE,
    ) {
        return None;
    }
    let boolean = match resolve(slots[1])?.kind {
        PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::PartOperation,
            type_value: 5,
            value: 1,
        } => Boolean::NewBody,
        PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::PartOperation,
            type_value: 5,
            value: 3,
        } => Boolean::Apply {
            op: BooleanOp::Join,
            targets: Some(Targets::unread(Anchor::Input)),
        },
        _ => return None,
    };
    if !matches!(&resolve(slots[13])?.kind, PmDcFeaturePropertyKind::References { family: PmDcFeatureReferenceFamily::ObjectCollection, items } if items.marker() == 2 && items.references().len() == 1 && items.references()[0].index() != 0)
    {
        return None;
    }
    let PmDcFeaturePropertyKind::References {
        family: PmDcFeatureReferenceFamily::LoftSections,
        items,
    } = &resolve(slots[0])?.kind
    else {
        return None;
    };
    let [first, last] = items.references() else {
        return None;
    };
    if first.index() == last.index() {
        return None;
    }
    let sections = [resolve(*first)?, resolve(*last)?];
    for section in sections {
        if section.identity.type_id.as_str()
            != crate::pmdc::type_id_string(crate::feature::loft_sweep::SECTION_TYPE)
        {
            return None;
        }
        let PmDcFeaturePropertyKind::LoftSection {
            entity_link,
            value: 0,
            condition,
            parameters,
            map_value: 0,
            source_value: 1,
            option,
        } = section.kind
        else {
            return None;
        };
        if entity_link.index() == 0
            || parameters
                .iter()
                .any(|reference| !reference.qualified() || reference.index() == 0)
            || !zero_control(
                resolve(condition)?,
                crate::feature::loft_sweep::SECTION_CONDITION_TYPE,
            )
        {
            return None;
        }
        if option.index() != 0
            && !matches!(
                resolve(option)?.kind,
                PmDcFeaturePropertyKind::Boolean { value: false, .. }
            )
        {
            return None;
        }
    }
    Some((sections, boolean))
}

fn partial_loft(
    selections: [OrderedSelection; 2],
    boolean: Boolean,
    native_options: NativeOptions,
    source_settings: NativeOptions,
) -> FeatureOperation {
    FeatureOperation::Loft(Box::new(Loft {
        start: None,
        sections: selections
            .into_iter()
            .map(|profile| Section {
                form: SectionForm::Profile(profile),
                flip: None,
                seam: None,
                condition: None,
                trim_support: None,
                spine_point: None,
            })
            .collect(),
        end: None,
        cross: Vec::new(),
        spine: None,
        guides: Vec::new(),
        correspondence: None,
        shape: LoftShape {
            style: None,
            max_degree: None,
            rebuild: None,
            ruled: None,
            closed: None,
            relimit: None,
            merge_tangent_faces: None,
            smoothing: None,
            section_law: None,
        },
        output: SolidOutput {
            body: None,
            boolean: Some(boolean),
        },
        native_options,
        source_settings,
    }))
}

#[cfg(test)]
mod tests;
