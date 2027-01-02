// SPDX-License-Identifier: Apache-2.0
//! Sheet-metal style defaults in the part scope.

use cadmpeg_core::decode::{unique_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::SheetMetalRuleId;
use cadmpeg_ir::design::ops::sheet_metal::{
    BendAllowance, BendSpec, Relief, ReliefShape, SheetMetalRule,
};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, Length, NonNegativeLength, PositiveLength};
use cadmpeg_ir::CadIr;

use super::FinishIndex;
use crate::design::{PmDcUnitDimension, ReadParameter};
use crate::feature::sheet_metal::{style::Style, unfold};
use crate::feature::FeatureInventory;
use crate::loss::InventorLossCode;
use crate::pmdc::PmDcReference;

pub(crate) mod attachments;

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    inventory: &FeatureInventory,
    parameters: &[crate::design::PmDcParameter],
    finish_index: &FinishIndex<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let index = &finish_index.parameters;
    let properties = &finish_index.properties;
    let named = |style: &Style, reference: PmDcReference| {
        index.at(
            style.identity.segment_token.as_str(),
            reference.record_ordinal()?,
        )
    };
    let length = |style: &Style, reference| stored_length(named(style, reference)?);
    let style_factor = |style: &Style| {
        let parameter = match style_factor_source(parameters, style) {
            FactorSource::Absent => return StyleFactor::Absent,
            FactorSource::Several => return StyleFactor::Unresolved,
            FactorSource::One(parameter) => parameter,
        };
        match index.read(&parameter.id()) {
            Some(ReadParameter {
                dimension: PmDcUnitDimension::Dimensionless,
                number: Some(value),
                ..
            }) => StyleFactor::Value(*value),
            _ => StyleFactor::Unresolved,
        }
    };
    let active = unfold::active_rule(
        &inventory.sheet_metal_unfold_rules,
        &inventory.sheet_metal_unfold_selections,
    )
    .map(|rule| DocumentRule {
        id: rule.id(),
        expression: &rule.expression,
    });
    let design = unique_index(
        ir.design
            .parameters
            .iter()
            .filter_map(|parameter| Some((parameter.native_ref.as_ref()?.as_str(), parameter))),
    );
    let binding = |style: &Style, reference: PmDcReference| {
        let read = named(style, reference)?;
        let parameter = design.get(read.native_ref.as_str())?.as_ref()?;
        (parameter.kind
            == Some(cadmpeg_ir::design::units::ValueKind::Quantity(
                cadmpeg_ir::design::units::Quantity::LENGTH,
            )))
        .then(|| parameter.id.clone())
    };
    let mut projected = rules(
        ctx,
        ir,
        &inventory.sheet_metal_styles,
        length,
        style_factor,
        active.as_ref(),
        losses,
    )?;
    for (rule, style) in projected.iter_mut().zip(&inventory.sheet_metal_styles) {
        if active.is_none() && matches!(rule.allowance, Some(BendAllowance::KFactor(_))) {
            if let FactorSource::One(source) = style_factor_source(parameters, style) {
                if let Some(parameter) = design
                    .get(source.id().as_str())
                    .and_then(Option::as_ref)
                    .filter(|parameter| {
                        parameter.kind
                            == Some(cadmpeg_ir::design::units::ValueKind::Quantity(
                                cadmpeg_ir::design::units::Quantity::REAL,
                            ))
                    })
                {
                    rule.allowance = Some(BendAllowance::KFactor(Dimension::Parameter(
                        parameter.id.clone(),
                    )));
                }
            }
        }
        rule.thickness = binding(style, style.thickness)
            .map(Dimension::Parameter)
            .or_else(|| rule.thickness.take());
        rule.bend.radius = binding(style, style.bend_radius)
            .map(Dimension::Parameter)
            .or_else(|| rule.bend.radius.take());
        let shape = style
            .bend_relief_form
            .record_ordinal()
            .and_then(|ordinal| properties.get(&(style.identity.segment_token.as_str(), ordinal)))
            .and_then(Option::as_ref)
            .and_then(|property| crate::feature::sheet_metal::operands::enumeration(property))
            .and_then(|(family, value)| {
                cadmpeg_core::text::NonBlankString::new(format!(
                    "inventor:bend_relief:{family}:{value}"
                ))
            })
            .map(ReliefShape::Native);
        let positive = |reference| {
            let value = PositiveLength::try_from(length(style, reference)?).ok()?;
            Some(binding(style, reference).map_or(Dimension::Literal(value), Dimension::Parameter))
        };
        let width = positive(style.bend_relief_width);
        let depth = positive(style.bend_relief_depth);
        if style.bend_relief_form.index() != 0
            || (style.bend_relief_width.index() != 0 && width.is_none())
            || (style.bend_relief_depth.index() != 0 && depth.is_none())
        {
            losses.push(InventorLossCode::FeatureSheetMetalReliefNative.note(format!(
                "Sheet-metal rule {} keeps its relief-form source and unadmitted relief dimensions in native records.", rule.id
            )));
        }
        if shape.is_some() || width.is_some() || depth.is_some() {
            rule.bend.relief = Some(Relief {
                shape,
                width,
                depth,
                ..Relief::new()
            });
        }
        if let Some(active) = &active {
            rule.source_settings.insert(
                cadmpeg_ir::codec_name!("inventor:unfold_rule"),
                cadmpeg_ir::design::options::NativeOption::Text(Dimension::Literal(
                    cadmpeg_core::text::NonBlankString::new(active.id.clone()).ok_or_else(
                        || CodecError::malformed("Inventor unfold rule identity is blank"),
                    )?,
                )),
            );
        }
        let enum_setting = |reference: PmDcReference, prefix: &str| {
            reference
                .record_ordinal()
                .and_then(|ordinal| {
                    properties.get(&(style.identity.segment_token.as_str(), ordinal))
                })
                .and_then(Option::as_ref)
                .and_then(|property| crate::feature::sheet_metal::operands::enumeration(property))
                .and_then(|(family, value)| {
                    cadmpeg_core::text::NonBlankString::new(format!(
                        "inventor:{prefix}:{family}:{value}"
                    ))
                })
                .map(|text| {
                    cadmpeg_ir::design::options::NativeOption::Text(Dimension::Literal(text))
                })
        };
        let length_setting = |reference: PmDcReference| {
            let value = length(style, reference)?;
            Some(cadmpeg_ir::design::options::NativeOption::Length(
                binding(style, reference).map_or(Dimension::Literal(value), Dimension::Parameter),
            ))
        };
        for (key, option) in [
            (
                cadmpeg_ir::codec_name!("inventor:corner_relief_form"),
                enum_setting(style.corner_relief_form, "corner_relief"),
            ),
            (
                cadmpeg_ir::codec_name!("inventor:corner_relief_size"),
                length_setting(style.corner_relief_size),
            ),
            (
                cadmpeg_ir::codec_name!("inventor:seam_gap"),
                length_setting(style.seam_gap),
            ),
            (
                cadmpeg_ir::codec_name!("inventor:minimum_remnant"),
                length_setting(style.minimum_remnant),
            ),
            (
                cadmpeg_ir::codec_name!("inventor:transition_form"),
                enum_setting(style.transition_form, "transition_form"),
            ),
            (
                cadmpeg_ir::codec_name!("inventor:transition_radius"),
                length_setting(style.transition_radius),
            ),
        ] {
            if let Some(option) = option {
                rule.source_settings.insert(key, option);
            }
        }
    }
    losses.extend(
        cadmpeg_ir::design::ops::sheet_metal::refuse_k_factors_outside_sheet(
            &mut projected,
            &ir.design.parameters,
        )
        .into_iter()
        .map(|refused| InventorLossCode::FeatureSheetMetalStyleFactorConflict.note(refused)),
    );
    ir.design.sheet_metal_rules.extend(projected);
    ir.design.sheet_metal_rules.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(())
}

const STYLE_FACTOR_NAME: &str = "KFactor";

enum FactorSource<'a> {
    Absent,
    Several,
    One(&'a crate::design::PmDcParameter),
}

fn style_factor_source<'a>(
    parameters: &'a [crate::design::PmDcParameter],
    style: &Style,
) -> FactorSource<'a> {
    let mut named = parameters.iter().filter(|parameter| {
        parameter.identity.segment_token == style.identity.segment_token
            && parameter.name == STYLE_FACTOR_NAME
    });
    match (named.next(), named.next()) {
        (None, _) => FactorSource::Absent,
        (Some(parameter), None) => FactorSource::One(parameter),
        (Some(_), Some(_)) => FactorSource::Several,
    }
}

struct DocumentRule<'a> {
    id: String,
    expression: &'a str,
}

fn stored_length(parameter: &ReadParameter) -> Option<Length> {
    match parameter.dimension {
        PmDcUnitDimension::Length => Length::new(parameter.number?.get()),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum StyleFactor {
    Absent,
    Value(FiniteReal),
    Unresolved,
}

fn rules(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    styles: &[Style],
    length: impl Fn(&Style, PmDcReference) -> Option<Length>,
    style_factor: impl Fn(&Style) -> StyleFactor,
    active: Option<&DocumentRule<'_>>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<SheetMetalRule>, CodecError> {
    let Some(part) = ir.model.product_definitions.first() else {
        return Ok(Vec::new());
    };
    let factor = active.and_then(|rule| unfold::factor(rule.expression));
    if let Some(rule) = active.filter(|_| factor.is_none() && !styles.is_empty()) {
        losses.push(InventorLossCode::FeatureSheetMetalUnfoldFactorNative.note(format!(
            "Active unfold rule {} has expression {:?}, which states no decimal K-factor; the sheet-metal rules keep no bend allowance and the rule stays native.",
            rule.id, rule.expression
        )));
    }
    if active.is_none() && !styles.is_empty() {
        losses.push(InventorLossCode::FeatureSheetMetalUnfoldRuleUnresolved.note(
            "No active unfold rule resolves: the document has no single SheetMetalUnfold category with one entry that names an unfold rule by name and index; the unfold records stay native.",
        ));
    }
    let mut rules = Vec::new();
    for style in styles {
        ctx.charge_entities(1, "project Inventor v11 sheet-metal rule")?;
        let literal = |reference| {
            PositiveLength::try_from(length(style, reference)?)
                .ok()
                .map(Dimension::Literal)
        };
        let radius = length(style, style.bend_radius)
            .and_then(|radius| NonNegativeLength::try_from(radius).ok())
            .map(Dimension::Literal);
        let id = SheetMetalRuleId::mint(
            crate::record_identity::history_feature_id(&style.identity)?.as_str(),
        )
        .map_err(CodecError::malformed)?;
        let allowance = match (active.is_some(), factor, style_factor(style)) {
            (_, Some(rule), StyleFactor::Absent) => Some(rule),
            (_, Some(rule), StyleFactor::Value(parameter)) if parameter == rule => Some(rule),
            (_, Some(rule), other) => {
                let parameter = match other {
                    StyleFactor::Value(value) => format!("value {}", value.get()),
                    _ => "an unresolved value".to_owned(),
                };
                losses.push(InventorLossCode::FeatureSheetMetalStyleFactorConflict.note(format!(
                    "Sheet-metal rule {id} has a style KFactor parameter with {parameter} and an active unfold rule with K-factor {}; the rule keeps no bend allowance and both sources stay native.",
                    rule.get()
                )));
                None
            }
            (false, None, StyleFactor::Value(value)) => {
                losses.push(InventorLossCode::FeatureSheetMetalStyleFactorAssumed.note(format!(
                    "Sheet-metal rule {id} takes K-factor {} from its style KFactor parameter because no active unfold rule resolves.",
                    value.get()
                )));
                Some(value)
            }
            (false, None, StyleFactor::Unresolved) => {
                losses.push(InventorLossCode::FeatureSheetMetalStyleFactorConflict.note(format!(
                    "Sheet-metal rule {id} has a style KFactor parameter with an unresolved value and no active unfold rule; the rule keeps no bend allowance."
                )));
                None
            }
            (false, None, StyleFactor::Absent) | (true, None, _) => None,
        };
        rules.push(SheetMetalRule {
            thickness: literal(style.thickness),
            allowance: allowance.map(|value| BendAllowance::KFactor(Dimension::Literal(value))),
            native_ref: native_record_id(style.id()),
            ..SheetMetalRule::new(
                id,
                part.id.clone(),
                BendSpec {
                    radius,
                    ..BendSpec::new()
                },
            )
        });
    }
    Ok(rules)
}

#[cfg(test)]
mod tests;

pub(super) fn feature_reliefs(
    ir: &mut CadIr,
    inventory: &FeatureInventory,
    finish_index: &FinishIndex<'_>,
) -> Vec<LossNote> {
    use crate::feature::sheet_metal::{operands, SheetMetalProperty};
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
    let mut losses = Vec::new();
    let styles = unique_index(
        inventory
            .sheet_metal_styles
            .iter()
            .map(|style| (style.identity.segment_token.as_str(), style)),
    );
    let sources = &finish_index.sources;
    let properties = &finish_index.properties;
    let index = &finish_index.parameters;
    for feature in &mut ir.design.features {
        let FeatureOperation::SheetMetal(operation) = &mut feature.definition.operation else {
            continue;
        };
        let SheetMetalKind::ContourFlange { bend, .. } = &mut operation.kind else {
            continue;
        };
        let Some(source) = feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
            .and_then(|id| sources.get(id))
            .and_then(Option::as_ref)
        else {
            continue;
        };
        let token = source.identity.segment_token.as_str();
        let property = |reference: PmDcReference| {
            properties
                .get(&(token, reference.record_ordinal()?))
                .and_then(Option::as_ref)
                .copied()
        };
        let Some(relief) = source
            .properties
            .references()
            .get(10)
            .and_then(|reference| property(*reference))
            .and_then(operands::sheet)
        else {
            continue;
        };
        let SheetMetalProperty::Relief {
            control,
            width,
            depth,
            form,
            minimum_remnant,
            seam_gap,
            ..
        } = relief
        else {
            continue;
        };
        let local_form = property(*form).and_then(operands::enumeration);
        let style = styles.get(token).and_then(Option::as_ref);
        let admitted = style.is_some_and(|style| {
            style.save_version_major == source.save_version_major()
                && local_form.is_some()
                && property(style.bend_relief_form).and_then(operands::enumeration) == local_form
        }) && property(*control)
            .and_then(crate::feature::boolean_value)
            .is_some();
        losses.push(
            InventorLossCode::FeatureSheetMetalReliefNative.note(format!(
                "Feature {} retains its relief form and unadmitted relief controls natively.",
                feature.id
            )),
        );
        if !admitted {
            continue;
        }
        let shape = local_form
            .and_then(|(family, value)| {
                cadmpeg_core::text::NonBlankString::new(format!(
                    "inventor:bend_relief:{family}:{value}"
                ))
            })
            .map(ReliefShape::Native);
        let length = |reference: PmDcReference| {
            let parameter = index.at(token, reference.record_ordinal()?)?;
            Some((parameter.id.clone(), stored_length(parameter)?))
        };
        let positive = |reference| {
            let (id, value) = length(reference)?;
            PositiveLength::try_from(value).ok()?;
            Some(Dimension::Parameter(id))
        };
        bend.relief = Some(Relief {
            shape,
            width: positive(*width),
            depth: positive(*depth),
            ..Relief::new()
        });
        for (key, reference) in [
            (
                cadmpeg_ir::codec_name!("inventor:minimum_remnant"),
                minimum_remnant,
            ),
            (cadmpeg_ir::codec_name!("inventor:seam_gap"), seam_gap),
        ] {
            if let Some((id, _)) = length(*reference) {
                operation.native_options.insert(
                    key,
                    cadmpeg_ir::design::options::NativeOption::Length(Dimension::Parameter(id)),
                );
            }
        }
    }
    losses
}
