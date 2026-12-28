// SPDX-License-Identifier: Apache-2.0
//! Stored sheet-metal construction controls.

use std::collections::BTreeMap;

use super::{bound, picks, signed_angle, source_profile, Context, Source};
use crate::loss::OnshapeLossCode;
use crate::reader::features;
use crate::reader::refusal::Reading;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ops::sheet_metal::{
    BendAllowance, BendPosition, BendSet, BendSpec, Convert, ConvertFrom, CornerBreak, Flange,
    FlangeHeight, HeightDatum, Hem, HemForm, NormalSide, RadiusSide, Relief, ReliefShape,
    SheetMetal, SheetMetalKind, SheetMetalRule,
};
use cadmpeg_ir::scalar::{Angle, FiniteReal, NonNegativeLength, PositiveLength};

const RIGHT_ANGLE_TOLERANCE: f64 = 1e-9;

fn role(key: &str) -> Option<&'static str> {
    Some(match key {
        "thickness" => "Thickness",
        "radius" | "bendRadius" | "innerRadius" => "Radius",
        "kFactor" => "KFactor",
        "minimalClearance" => "MinimalClearance",
        "distance" | "width" => "Distance",
        "length" => "Length",
        "tipGap" => "Gap",
        "angle" | "bendAngle" => "Angle",
        _ => return None,
    })
}

fn assume_controls(source: &Source<'_>) {
    if source.kind() == Some("sheetMetalHem") && source.peek_tag("hemAlignment") == Some("OUTER") {
        source.assume(
            OnshapeLossCode::HemPlacementAssumed,
            "the file does not state how hemAlignment OUTER places the fold; it is read as starting at the selected edge",
        );
    }
    let keys: &[&str] = match source.kind() {
        Some("sheetMetalFlange") => &["isPartialFlange"],
        Some("sheetMetalCornerBreak") if source.peek_tag("blendType") == Some("FILLET") => {
            &["crossSection", "blendControlType", "isAsymmetric"]
        }
        _ => return,
    };
    if keys
        .iter()
        .any(|key| features::parameter(source.record, key).is_err())
    {
        source.assume(
            OnshapeLossCode::SheetMetalControlsAssumed,
            "absent sheet-metal controls are read as full-edge flanges or circular symmetric radius corner breaks",
        );
    }
}

fn flange_placement_assumed(kind: &SheetMetalKind) -> impl Iterator<Item = &'static str> {
    let flange = match kind {
        SheetMetalKind::Flange(flange) => Some(flange),
        _ => None,
    };
    let face = match flange.and_then(|flange| flange.position.as_ref()) {
        Some(BendPosition::MaterialInside) => Some(
            "flangeAlignment OUTER is read as the outer face of the flange on the selected edge (ONSHAPE-4440)",
        ),
        Some(BendPosition::MaterialOutside) => Some(
            "flangeAlignment INNER is read as the inner face of the flange on the selected edge (ONSHAPE-4440)",
        ),
        _ => None,
    };
    let datum = flange
        .is_some_and(|flange| flange.height_datum.is_some())
        .then_some(
            "the distance of a right-angle flange is read from the intersection of the outer faces (ONSHAPE-4440)",
        );
    face.into_iter().chain(datum)
}

pub(super) fn project<'a>(
    source: &Source<'a>,
    context: &Context<'_, 'a>,
) -> Reading<FeatureOperation> {
    let positive = |key| {
        source
            .quantity(key, PositiveLength::new)
            .map(|v| bound(role(key).and_then(|role| context.owned(source, role)), v))
    };
    match source.kind() {
        Some("sheetMetalStart") => {
            source.required_flag("oppositeDirection")?;
            if source.tag("process") == Some("EXTRUDE") {
                for key in [
                    "oppositeExtrudeDirection",
                    "symmetric",
                    "hasSecondDirection",
                ] {
                    source.required_flag(key)?;
                }
            }
        }
        Some("sheetMetalHem") if source.required_flag("oppositeDirection")? => {
            return Err("oppositeDirection hem placement is unresolved".into());
        }
        _ => {}
    }
    let shared = governing(source, context);
    let rule_id = shared.map(rule_id).transpose()?;
    let kind = match source.kind() {
        Some("sheetMetalStart") if source.tag("process") == Some("THICKEN") => {
            SheetMetalKind::Wall {
                profile: source_profile(source, "regions", context)?,
                thickness: Some(positive("thickness")?),
                side: Some(if source.flag("oppositeDirection")? {
                    NormalSide::Against
                } else {
                    NormalSide::Along
                }),
                rule: rule_id.clone(),
            }
        }
        Some("sheetMetalStart") if source.tag("process") == Some("EXTRUDE") => {
            SheetMetalKind::ContourFlange {
                profile: source_profile(source, "sketchCurves", context)?,
                edges: None,
                width: None,
                extent: Some({
                    let reversed = source.flag("oppositeExtrudeDirection")?;
                    let end = match source.tag("endBound") {
                        Some("BLIND") => {
                            cadmpeg_ir::design::ops::shared::Limit::Amount(super::signed_length(
                                source,
                                "depth",
                                context.owned(source, "AlongDistance"),
                                false,
                            )?)
                        }
                        Some("THROUGH_ALL") => cadmpeg_ir::design::ops::shared::Limit::ThroughAll,
                        _ => return Err("sheet-metal extrusion bound remains native".into()),
                    };
                    let symmetric = source.flag("symmetric")?;
                    let second = (!symmetric && source.flag("hasSecondDirection")?).then(|| {
                        super::second_end(
                            source,
                            context.owned(source, "AgainstDistance"),
                            reversed,
                        )?
                        .filter(|limit| {
                            !matches!(limit, cadmpeg_ir::design::ops::shared::Limit::Next)
                        })
                        .ok_or_else(|| {
                            super::Refusal::from(
                                "sheet-metal second extrusion bound remains native",
                            )
                        })
                    });
                    let span = features::assemble_extrusion_span(end, symmetric, second)?;
                    if reversed {
                        span.turned()
                    } else {
                        span
                    }
                }),
                thickness: Some(cadmpeg_ir::design::options::Thickness::OneSide {
                    value: Some(positive("thickness")?),
                    side: Some(if source.flag("oppositeDirection")? {
                        cadmpeg_ir::design::options::WallSide::Inside
                    } else {
                        cadmpeg_ir::design::options::WallSide::Outside
                    }),
                }),
                bend: shared_bend(source, context.owned),
                vertex_bends: Vec::new(),
                rule: rule_id.clone(),
            }
        }
        Some("sheetMetalStart") if source.tag("process") == Some("CONVERT") => {
            SheetMetalKind::Convert(conversion(source, context, rule_id.clone())?)
        }
        Some("sheetMetalFlange") => {
            if source.tag("limitType") != Some("BLIND") {
                return Err(
                    "limitType: flange termination target and offset are unresolved".into(),
                );
            }
            if source.tag("angleControlType") != Some("BEND_ANGLE") {
                return Err("angleControlType: flange angle reference is unresolved".into());
            }
            if source.flag("isPartialFlange")? {
                return Err(
                    "isPartialFlange: bounding entities cannot be stated as stored edge setbacks"
                        .into(),
                );
            }
            let position = flange_position(source.tag("flangeAlignment"))?;
            let input = context.state(source);
            let ids = picks::references(source, "edges")?;
            let edges = picks::selection(picks::witnessed_picks(
                source,
                "edges",
                &ids,
                input.as_deref(),
                picks::WitnessKind::Edge,
            )?)?;
            let reverse = source.required_flag("oppositeDirection")?;
            let angle = signed_angle(source, "bendAngle", context.owned(source, "Angle"), reverse)?;

            let bend = source.quantity("bendAngle", Some)?;
            let height_datum = ((bend - std::f64::consts::FRAC_PI_2).abs()
                <= RIGHT_ANGLE_TOLERANCE)
                .then_some(HeightDatum::OuterSharp);
            let radius = if source.required_flag("useDefaultRadius")? {
                Some(bound(
                    context.owned(
                        shared.ok_or("shared sheet-metal radius is unresolved")?,
                        "Radius",
                    ),
                    shared
                        .ok_or("shared sheet-metal radius is unresolved")?
                        .quantity_value("radius", NonNegativeLength::new)?,
                ))
            } else {
                Some(bound(
                    context.owned(source, "Radius"),
                    source.quantity("bendRadius", NonNegativeLength::new)?,
                ))
            };
            SheetMetalKind::Flange(Flange {
                height: Some(FlangeHeight::Distance(positive("distance")?)),
                angle: Some(angle),
                rule: rule_id.clone(),
                height_datum,
                position: Some(position),
                ..Flange::new(
                    edges,
                    BendSpec {
                        radius,
                        radius_side: Some(RadiusSide::Inside),
                        ..BendSpec::new()
                    },
                )
            })
        }
        Some("sheetMetalHem") => {
            let input = context.state(source);
            let ids = picks::references(source, "edges")?;
            let edges = picks::selection(picks::witnessed_picks(
                source,
                "edges",
                &ids,
                input.as_deref(),
                picks::WitnessKind::Edge,
            )?)?;
            let form = hem_form(source, shared, context)?;
            let position = hem_position(source.tag("hemAlignment"))?;
            SheetMetalKind::Hem(Hem {
                position: Some(position),
                rule: rule_id.clone(),
                ..Hem::new(edges, form)
            })
        }
        Some("sheetMetalCornerBreak") => corner_break(source, &positive)?,
        Some("sheetMetalUnfold") => unfold(source, context)?,
        Some("sheetMetalRefold") => SheetMetalKind::Refold {
            bends: Some(BendSet::Selected(picks::selected_in(
                source,
                "toRefold",
                context.state(source).as_deref(),
            )?)),
        },
        _ => {
            return Err("sheet-metal process or operation has no exact construction mapping".into())
        }
    };
    for reading in flange_placement_assumed(&kind) {
        source.assume(OnshapeLossCode::SheetMetalFlangePlacementAssumed, reading);
    }
    assume_controls(source);
    Ok(FeatureOperation::SheetMetal(Box::new(SheetMetal {
        native_options: source.unread(),
        ..SheetMetal::new(kind)
    })))
}

fn corner_break(
    source: &Source<'_>,
    positive: &impl Fn(
        &'static str,
    ) -> Reading<cadmpeg_ir::design::dimension::Dimension<PositiveLength>>,
) -> Reading<SheetMetalKind> {
    if source.peek_flag("allowEdgeOverflow")? {
        return Err("allowEdgeOverflow has no corner-break form".into());
    }
    source.usage.account(&["allowEdgeOverflow", "keepEdges"]);
    source.tag("blendType");
    let (shape, size) = if source.quantity_active("radius") {
        if source
            .tag("crossSection")
            .is_some_and(|value| value != "CIRCULAR")
            || source
                .tag("blendControlType")
                .is_some_and(|value| value != "RADIUS")
        {
            return Err("a filleted corner break requires a circular radius form".into());
        }
        if source.flag("isAsymmetric")? {
            return Err("an asymmetric corner break has no corner-break form".into());
        }
        source.usage.account(&[
            "chamferMethod",
            "chamferType",
            "width",
            "width1",
            "width2",
            "angle",
            "filletWidth",
            "otherRadius",
            "flipAsymmetric",
            "oppositeDirection",
            "directionOverrides",
            "rho",
            "magnitude",
        ]);
        (CornerBreak::Round, positive("radius")?)
    } else if source.quantity_active("width") {
        if source.tag("chamferType") != Some("EQUAL_OFFSETS")
            || source.tag("chamferMethod") != Some("FACE_OFFSET")
        {
            return Err("a chamfered corner break requires equal face offsets".into());
        }
        source.usage.account(&[
            "crossSection",
            "blendControlType",
            "radius",
            "isAsymmetric",
            "filletWidth",
            "otherRadius",
            "flipAsymmetric",
            "oppositeDirection",
            "directionOverrides",
            "width1",
            "width2",
            "angle",
            "rho",
            "magnitude",
        ]);
        (CornerBreak::Chamfer, positive("width")?)
    } else {
        return Err("blendType is neither FILLET nor CHAMFER".into());
    };
    Ok(SheetMetalKind::BreakCorner {
        corners: picks::selected(source, "entities")?,
        size: Some(size),
        shape,
    })
}

fn unfold(source: &Source<'_>, context: &Context<'_, '_>) -> Reading<SheetMetalKind> {
    if !source.required_flag("unfoldAll")? {
        return Err("unfoldAll is false; no stored parameter names the bends to unfold".into());
    }
    Ok(SheetMetalKind::Unfold {
        fixed: Some(picks::selected_in(
            source,
            "holdEntity",
            context.state(source).as_deref(),
        )?),
        bends: Some(BendSet::All),
    })
}

fn flange_position(value: Option<&str>) -> Reading<BendPosition> {
    match value {
        Some("INNER") => Ok(BendPosition::MaterialOutside),
        Some("OUTER") => Ok(BendPosition::MaterialInside),
        Some("BEND") => Ok(BendPosition::AtEdge),
        Some("MIDDLE") => Ok(BendPosition::TangentToSide),
        _ => Err("flangeAlignment has no exact bend placement".into()),
    }
}

fn hem_position(value: Option<&str>) -> Reading<BendPosition> {
    match value {
        Some("OUTER") => Ok(BendPosition::AtEdge),
        Some("IN_PLACE") => Ok(BendPosition::TangentToSide),
        _ => Err("hemAlignment has no exact fold placement".into()),
    }
}

fn hem_form(
    source: &Source<'_>,
    shared: Option<&Source<'_>>,
    context: &Context<'_, '_>,
) -> Reading<HemForm> {
    let positive = |key| {
        source
            .quantity(key, PositiveLength::new)
            .map(|v| bound(role(key).and_then(|role| context.owned(source, role)), v))
    };
    let form = match source.tag("hemType") {
        Some("ROLLED") => HemForm::Rolled {
            radius: Some(positive("innerRadius")?),
            angle: Some(bound(
                context.owned(source, "Angle"),
                source.quantity("angle", Angle::new)?,
            )),
        },
        Some("TEAR_DROP") => HemForm::Teardrop {
            radius: Some(positive("innerRadius")?),
            length: Some(positive("length")?),
            gap: Some(if source.required_flag("useMinimalGapForTipGap")? {
                minimal_gap(shared, context)?
            } else {
                positive("tipGap")?
            }),
        },
        Some("STRAIGHT") => {
            if source.required_flag("useMinimalGapForStraight")? {
                return Ok(HemForm::Open {
                    length: Some(positive("length")?),
                    length_basis: None,
                    gap: Some(minimal_gap(shared, context)?),
                });
            }
            if context.owned(source, "Radius").is_some() {
                return Err("explicit straight hem radius requires a scaled gap expression".into());
            }
            let radius = source.quantity("innerRadius", PositiveLength::new)?;
            HemForm::Open {
                length: Some(positive("length")?),
                length_basis: None,
                gap: Some(bound(
                    None,
                    PositiveLength::new(2.0 * radius.get()).ok_or("hem gap overflow")?,
                )),
            }
        }
        _ => return Err("hem type has no construction mapping".into()),
    };
    Ok(form)
}

fn rule_id(source: &Source<'_>) -> Reading<cadmpeg_ir::design::ids::SheetMetalRuleId> {
    cadmpeg_ir::design::ids::SheetMetalRuleId::mint(crate::reader::id(
        "sheet-metal-rule",
        &source.id,
    ))
    .map_err(|_| "invalid sheet-metal rule id".into())
}

fn governing<'c, 'a>(
    source: &'c Source<'a>,
    context: &'c Context<'_, 'a>,
) -> Option<&'c Source<'a>> {
    if source.kind() == Some("sheetMetalStart") {
        return Some(source);
    }
    let mut starts = context.sources.features.iter().filter(|candidate| {
        candidate.ordinal < source.ordinal
            && candidate.kind() == Some("sheetMetalStart")
            && candidate.suppressed != Some(true)
    });
    let first = starts.next()?;
    starts.next().is_none().then_some(first)
}

fn shared_bend(source: &Source<'_>, owned: &BTreeMap<(&str, &str), &ParameterId>) -> BendSpec {
    let param = |role| {
        owned
            .get(&(source.id.as_str(), role))
            .map(|id| (*id).clone())
    };
    BendSpec {
        radius: source
            .quantity("radius", NonNegativeLength::new)
            .ok()
            .map(|v| bound(param("Radius"), v)),
        radius_side: Some(RadiusSide::Inside),
        relief: match source.peek_tag("defaultBendReliefStyle") {
            Some("OBROUND") => {
                source.usage.account(&["defaultBendReliefStyle"]);
                Some(Relief {
                    shape: Some(ReliefShape::Obround),
                    ..Relief::new()
                })
            }
            _ => None,
        },
        ..BendSpec::new()
    }
}

pub(in crate::reader::design) fn rule(
    source: &Source<'_>,
    scope: cadmpeg_ir::ids::ProductDefinitionId,
    owned: &BTreeMap<(&str, &str), &ParameterId>,
) -> Reading<SheetMetalRule> {
    let param = |role| {
        owned
            .get(&(source.id.as_str(), role))
            .map(|id| (*id).clone())
    };
    let by_factor = match features::parameter(source.record, "bendCalculationType") {
        Ok(_) => source.peek_tag("bendCalculationType") == Some("K_FACTOR"),
        Err(_) => true,
    };
    if by_factor {
        source.usage.account(&["bendCalculationType"]);
    }
    Ok(SheetMetalRule {
        thickness: source
            .quantity("thickness", PositiveLength::new)
            .ok()
            .map(|v| bound(param("Thickness"), v)),
        allowance: by_factor
            .then(|| source.quantity("kFactor", FiniteReal::new).ok())
            .flatten()
            .map(|v| BendAllowance::KFactor(bound(param("KFactor"), v))),
        native_options: super::super::options::stored(
            source
                .record
                .get("parameters")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
                .filter(|row| row["parameterId"] == "minimalClearance"),
        ),
        ..SheetMetalRule::new(rule_id(source)?, scope, shared_bend(source, owned))
    })
}

fn minimal_gap(
    shared: Option<&Source<'_>>,
    context: &Context<'_, '_>,
) -> Reading<cadmpeg_ir::design::dimension::Dimension<PositiveLength>> {
    let shared = shared.ok_or("shared minimal clearance is unresolved")?;
    Ok(bound(
        context.owned(shared, "MinimalClearance"),
        shared.quantity_value("minimalClearance", PositiveLength::new)?,
    ))
}

fn conversion(
    source: &Source<'_>,
    context: &Context<'_, '_>,
    rule: Option<cadmpeg_ir::design::ids::SheetMetalRuleId>,
) -> Reading<Convert> {
    Ok(Convert {
        thickness: Some(bound(
            context.owned(source, "Thickness"),
            source.quantity("thickness", PositiveLength::new)?,
        )),
        rule,
        ..Convert::new(
            picks::selected(source, "parts")?,
            picks::selected_in(source, "faces", context.state(source).as_deref())?,
            ConvertFrom::ThinSolid,
            shared_bend(source, context.owned),
        )
    })
}
