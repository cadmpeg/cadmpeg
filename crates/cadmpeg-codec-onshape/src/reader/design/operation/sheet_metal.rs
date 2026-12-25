// SPDX-License-Identifier: Apache-2.0
//! Stored sheet-metal construction controls.

use super::{bound, picks, signed, source_profile, Context, Source};
use crate::reader::refusal::Reading;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ops::sheet_metal::{
    BendAllowance, BendPosition, BendSet, BendSpec, Convert, ConvertFrom, CornerBreak, Flange,
    FlangeHeight, HeightDatum, Hem, HemForm, NormalSide, RadiusSide, Relief, ReliefShape,
    SheetMetal, SheetMetalKind, SheetMetalRule,
};
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length, NonNegativeLength, PositiveLength};

/// How far (rad) a bend may lie from a right angle and still state the outer-sharp datum.
const RIGHT_ANGLE_TOLERANCE: f64 = 1e-9;

fn owned(source: &Source<'_>, role: &str) -> Option<ParameterId> {
    source.parameters.iter().find_map(|parameter| {
        matches!(parameter.kind, crate::reader::parameter::Kind::Quantity(value) if value == role)
            .then(|| parameter.id.clone())
    })
}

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

fn required_flag(source: &Source<'_>, key: &'static str) -> Reading<bool> {
    if source
        .record
        .get("parameters")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|rows| rows.iter().any(|row| row["parameterId"] == key))
    {
        source.flag(key)
    } else {
        Err(format!("{key} is absent; its default is unresolved").into())
    }
}

pub(super) fn assumption(source: &Source<'_>) -> Option<super::Assumption> {
    if source.kind() == Some("sheetMetalHem") && source.peek_tag("hemAlignment") == Some("OUTER") {
        return Some((
            crate::loss::OnshapeLossCode::HemPlacementAssumed,
            "the file does not state how hemAlignment OUTER places the fold; it is read as starting at the selected edge",
        ));
    }
    let keys: &[&str] = match source.kind() {
        Some("sheetMetalFlange") => &["isPartialFlange"],
        Some("sheetMetalCornerBreak") if source.peek_tag("blendType") == Some("FILLET") => {
            &["crossSection", "blendControlType", "isAsymmetric"]
        }
        _ => return None,
    };
    let rows = source.record.get("parameters")?.as_array()?;
    keys.iter()
        .any(|key| !rows.iter().any(|row| row["parameterId"] == *key))
        .then_some((
            crate::loss::OnshapeLossCode::SheetMetalControlsAssumed,
            "absent sheet-metal controls are read as full-edge flanges or circular symmetric radius corner breaks",
        ))
}

/// The readings of a flange that place its faces and its height datum by assumption.
pub(in crate::reader::design) fn flange_placement_assumed(
    kind: &SheetMetalKind,
) -> impl Iterator<Item = &'static str> {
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
            required_flag(source, "oppositeDirection")?;
            if source.tag("process") == Some("EXTRUDE") {
                for key in [
                    "oppositeExtrudeDirection",
                    "symmetric",
                    "hasSecondDirection",
                ] {
                    required_flag(source, key)?;
                }
            }
        }
        Some("sheetMetalHem") if required_flag(source, "oppositeDirection")? => {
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
                extent: Some(extrusion_span(source)?),
                thickness: Some(cadmpeg_ir::design::options::Thickness::OneSide {
                    value: Some(positive("thickness")?),
                    side: Some(if source.flag("oppositeDirection")? {
                        cadmpeg_ir::design::options::WallSide::Inside
                    } else {
                        cadmpeg_ir::design::options::WallSide::Outside
                    }),
                }),
                bend: shared_bend(source),
                vertex_bends: Vec::new(),
                rule: rule_id.clone(),
            }
        }
        Some("sheetMetalStart") if source.tag("process") == Some("CONVERT") => {
            SheetMetalKind::Convert(conversion(
                source,
                context.state(source).as_deref(),
                rule_id.clone(),
            )?)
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
            let edges =
                picks::selection(picks::edge_picks(source, "edges", &ids, input.as_deref())?)?;
            let reverse = required_flag(source, "oppositeDirection")?;
            let angle = signed(
                source,
                "bendAngle",
                context.owned(source, "Angle"),
                || source.quantity("bendAngle", |v| Angle::new(if reverse { -v } else { v })),
                reverse,
            )?;

            let bend = source.quantity("bendAngle", Some)?;
            let height_datum = ((bend - std::f64::consts::FRAC_PI_2).abs()
                <= RIGHT_ANGLE_TOLERANCE)
                .then_some(HeightDatum::OuterSharp);
            let radius = if required_flag(source, "useDefaultRadius")? {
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
                edges,
                height: Some(FlangeHeight::Distance(positive("distance")?)),
                angle: Some(angle),
                width: None,
                bend: BendSpec {
                    radius,
                    radius_side: Some(RadiusSide::Inside),
                    relief: None,
                },
                rule: rule_id.clone(),
                height_datum,
                position: Some(position),
                corner: None,
                outline: None,
            })
        }
        Some("sheetMetalHem") => {
            let input = context.state(source);
            let ids = picks::references(source, "edges")?;
            let edges =
                picks::selection(picks::edge_picks(source, "edges", &ids, input.as_deref())?)?;
            let form = hem_form(source, shared)?;
            let position = hem_position(source.tag("hemAlignment"))?;
            SheetMetalKind::Hem(Hem {
                edges,
                form,
                side: None,
                position: Some(position),
                rule: rule_id.clone(),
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
    Ok(FeatureOperation::SheetMetal(Box::new(SheetMetal {
        kind,
        allowance: None,
        native_options: source.unread(),
        source_settings: std::collections::BTreeMap::default(),
    })))
}

/// A corner break of the circular fillet or the equal-offset chamfer form.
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
    let (shape, size) = match source.tag("blendType") {
        Some("FILLET") => {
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
        }
        Some("CHAMFER") => {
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
        }
        _ => return Err("blendType is neither FILLET nor CHAMFER".into()),
    };
    Ok(SheetMetalKind::BreakCorner {
        corners: picks::selected(source, "entities")?,
        size: Some(size),
        shape,
    })
}

/// An unfold of every bend of the part about its held face. The part
/// parameter `partToUnfold` has no IR field and stays a native option.
fn unfold(source: &Source<'_>, context: &Context<'_, '_>) -> Reading<SheetMetalKind> {
    if !required_flag(source, "unfoldAll")? {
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

fn hem_form(source: &Source<'_>, shared: Option<&Source<'_>>) -> Reading<HemForm> {
    let positive = |key| {
        source
            .quantity(key, PositiveLength::new)
            .map(|v| bound(role(key).and_then(|role| owned(source, role)), v))
    };
    let form = match source.tag("hemType") {
        Some("ROLLED") => HemForm::Rolled {
            radius: Some(positive("innerRadius")?),
            angle: Some(bound(
                owned(source, "Angle"),
                source.quantity("angle", Angle::new)?,
            )),
        },
        Some("TEAR_DROP") => HemForm::Teardrop {
            radius: Some(positive("innerRadius")?),
            length: Some(positive("length")?),
            gap: Some(if required_flag(source, "useMinimalGapForTipGap")? {
                minimal_gap(shared)?
            } else {
                positive("tipGap")?
            }),
        },
        Some("STRAIGHT") => {
            if required_flag(source, "useMinimalGapForStraight")? {
                return Ok(HemForm::Open {
                    length: Some(positive("length")?),
                    length_basis: None,
                    gap: Some(minimal_gap(shared)?),
                });
            }
            if owned(source, "Radius").is_some() {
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

fn shared_bend(source: &Source<'_>) -> BendSpec {
    BendSpec {
        radius: source
            .quantity("radius", NonNegativeLength::new)
            .ok()
            .map(|v| bound(owned(source, "Radius"), v)),
        radius_side: Some(RadiusSide::Inside),
        relief: match source.peek_tag("defaultBendReliefStyle") {
            Some("OBROUND") => {
                source.usage.account(&["defaultBendReliefStyle"]);
                Some(Relief {
                    shape: Some(ReliefShape::Obround),
                    width: None,
                    width_ratio: None,
                    depth: None,
                })
            }
            _ => None,
        },
    }
}

pub(in crate::reader::design) fn rule(
    source: &Source<'_>,
    scope: cadmpeg_ir::ids::ProductDefinitionId,
) -> Reading<SheetMetalRule> {
    if source.peek_tag("bendCalculationType") == Some("K_FACTOR") {
        source.usage.account(&["bendCalculationType"]);
    }
    Ok(SheetMetalRule {
        id: rule_id(source)?,
        scope,
        name: None,
        thickness: source
            .quantity("thickness", PositiveLength::new)
            .ok()
            .map(|v| bound(owned(source, "Thickness"), v)),
        bend: shared_bend(source),
        allowance: source
            .quantity("kFactor", FiniteReal::new)
            .ok()
            .map(|v| BendAllowance::KFactor(bound(owned(source, "KFactor"), v))),
        native_options: super::super::options::stored(
            source
                .record
                .get("parameters")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
                .filter(|row| row["parameterId"] == "minimalClearance"),
        ),
        source_settings: std::collections::BTreeMap::default(),
        native_ref: None,
    })
}

fn minimal_gap(
    shared: Option<&Source<'_>>,
) -> Reading<cadmpeg_ir::design::dimension::Dimension<PositiveLength>> {
    Ok(bound(
        owned(
            shared.ok_or("shared minimal clearance is unresolved")?,
            "MinimalClearance",
        ),
        shared
            .ok_or("shared minimal clearance is unresolved")?
            .quantity_value("minimalClearance", PositiveLength::new)?,
    ))
}

/// The span of the extruded wall along its profile normal: a contour flange has no direction of
/// its own that a turned travel could state.
fn extrusion_span(source: &Source<'_>) -> Reading<cadmpeg_ir::design::ops::shared::Span<Length>> {
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::options::SymmetricMeasure;
    let reversed = source.flag("oppositeExtrudeDirection")?;
    let end = match source.tag("endBound") {
        Some("BLIND") => {
            let parameter = owned(source, "AlongDistance");
            Limit::Amount(super::signed_length(source, "depth", parameter, false)?)
        }
        Some("THROUGH_ALL") => Limit::ThroughAll,
        _ => return Err("sheet-metal extrusion bound remains native".into()),
    };
    let symmetric = source.flag("symmetric")?;
    let span = match end {
        Limit::Amount(total) if symmetric => Span::symmetric(total, SymmetricMeasure::Total),
        end if symmetric => Span::each_side(end),
        end if source.flag("hasSecondDirection")? => {
            let start = super::second_end(source, owned(source, "AgainstDistance"), reversed)?
                .filter(|limit| !matches!(limit, Limit::Next))
                .ok_or("sheet-metal second extrusion bound remains native")?;
            Span::between(start, end)
        }
        end => Span::one_side(end),
    };
    Ok(if reversed { span.turned() } else { span })
}

fn conversion(
    source: &Source<'_>,
    state: Option<&crate::reader::topology::InputState>,
    rule: Option<cadmpeg_ir::design::ids::SheetMetalRuleId>,
) -> Reading<Convert> {
    Ok(Convert {
        body: picks::selected(source, "parts")?,
        fixed: picks::selected_in(source, "faces", state)?,
        thickness: Some(bound(
            owned(source, "Thickness"),
            source.quantity("thickness", PositiveLength::new)?,
        )),
        from: ConvertFrom::ThinSolid,
        rips: Vec::new(),
        bend: shared_bend(source),
        keep_solid: None,
        rule,
    })
}
