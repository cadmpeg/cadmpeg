// SPDX-License-Identifier: Apache-2.0
//! Stored sheet-metal construction controls.

use super::{bound, picks, source_profile, Context, Source};
use crate::reader::refusal::Reading;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sheet_metal::*;
use cadmpeg_ir::scalar::{Angle, NonNegativeLength, PositiveLength};

pub(super) fn project(source: &Source<'_>, context: &Context<'_, '_>) -> Reading<FeatureOperation> {
    let positive = |key| {
        source
            .quantity(key, PositiveLength::new)
            .map(|v| bound(None, v))
    };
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
                rule: None,
            }
        }
        Some("sheetMetalFlange") => {
            if source.tag("limitType") != Some("BLIND")
                || source.tag("angleControlType") != Some("BEND_ANGLE")
                || source.flag("isPartialFlange")?
            {
                return Err("sheetMetalFlange requires a blind full-edge bend-angle form".into());
            }
            let position = flange_position(source.tag("flangeAlignment"))?;
            let input = context.state(source);
            let ids = picks::ids(source, "edges")?;
            let edges =
                picks::selection(picks::edge_picks(source, "edges", &ids, input.as_deref())?)?;
            let mut angle = source.quantity("bendAngle", Angle::new)?;
            if source.flag("oppositeDirection")? {
                angle = Angle::new(-angle.get()).ok_or("invalid bend angle")?;
            }
            let radius = if source.flag("useDefaultRadius")? {
                None
            } else {
                Some(bound(
                    None,
                    source.quantity("bendRadius", NonNegativeLength::new)?,
                ))
            };
            SheetMetalKind::Flange(Flange {
                edges,
                height: Some(FlangeHeight::Distance(positive("distance")?)),
                angle: Some(bound(None, angle)),
                width: None,
                bend: BendSpec {
                    radius,
                    radius_side: Some(RadiusSide::Inside),
                    relief: None,
                },
                rule: None,
                height_datum: None,
                position: Some(position),
                outline: None,
            })
        }
        Some("sheetMetalHem") => {
            let input = context.state(source);
            let ids = picks::ids(source, "edges")?;
            let edges =
                picks::selection(picks::edge_picks(source, "edges", &ids, input.as_deref())?)?;
            let form = hem_form(source)?;
            SheetMetalKind::Hem(Hem {
                edges,
                form,
                side: None,
                position: None,
                rule: None,
            })
        }
        _ => {
            return Err("sheet-metal process or operation has no exact construction mapping".into())
        }
    };
    Ok(FeatureOperation::SheetMetal(Box::new(SheetMetal {
        kind,
        native_options: source.unread(),
        source_settings: Default::default(),
    })))
}

fn flange_position(value: Option<&str>) -> Reading<BendPosition> {
    match value {
        Some("INNER") => Ok(BendPosition::MaterialInside),
        Some("OUTER") => Ok(BendPosition::MaterialOutside),
        Some("BEND") => Ok(BendPosition::AtEdge),
        _ => Err("flangeAlignment has no exact bend placement (MIDDLE remains native)".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flange_alignment_forms() {
        assert_eq!(
            flange_position(Some("INNER")).unwrap(),
            BendPosition::MaterialInside
        );
        assert_eq!(
            flange_position(Some("OUTER")).unwrap(),
            BendPosition::MaterialOutside
        );
        assert_eq!(flange_position(Some("BEND")).unwrap(), BendPosition::AtEdge);
        assert!(flange_position(Some("MIDDLE")).is_err());
    }
}

fn hem_form(source: &Source<'_>) -> Reading<HemForm> {
    let positive = |key| {
        source
            .quantity(key, PositiveLength::new)
            .map(|v| bound(None, v))
    };
    let form =
        match source.tag("hemType") {
            Some("ROLLED") => HemForm::Rolled {
                radius: Some(positive("innerRadius")?),
                angle: Some(bound(None, source.quantity("angle", Angle::new)?)),
            },
            Some("TEAR_DROP") if !source.flag("useMinimalGapForTipGap")? => HemForm::Teardrop {
                radius: Some(positive("innerRadius")?),
                length: Some(positive("length")?),
                gap: Some(positive("tipGap")?),
            },
            Some("STRAIGHT") if !source.flag("useMinimalGapForStraight")? => {
                let radius = source.quantity("innerRadius", PositiveLength::new)?;
                HemForm::Open {
                    length: Some(positive("length")?),
                    gap: Some(bound(
                        None,
                        PositiveLength::new(2.0 * radius.get()).ok_or("hem gap overflow")?,
                    )),
                }
            }
            _ => return Err(
                "hem requires an explicit gap or rolled radius; minimal-gap rule is not resolved"
                    .into(),
            ),
        };
    Ok(form)
}

#[cfg(test)]
mod hem_tests {
    use super::*;
    use crate::reader::{history::History, parameter_usage::ParameterUsage};
    use serde_json::json;

    #[test]
    fn explicit_hem_forms() {
        for kind in ["STRAIGHT", "ROLLED", "TEAR_DROP"] {
            let record = json!({"featureType":"sheetMetalHem", "parameters":[
                {"parameterId":"hemType", "value":kind},
                {"parameterId":"useMinimalGapForStraight", "value":false},
                {"parameterId":"useMinimalGapForTipGap", "value":false},
                {"parameterId":"innerRadius", "expression":"2 mm"},
                {"parameterId":"length", "expression":"10 mm"},
                {"parameterId":"tipGap", "expression":"1 mm"},
                {"parameterId":"angle", "expression":"270 deg"}
            ]});
            let source = Source::read(
                "hem".into(),
                "Hem",
                &record,
                0,
                ParameterUsage::new(&record),
                &History::default(),
            );
            let result = hem_form(&source).unwrap();
            match result {
                HemForm::Open { gap: Some(gap), .. } => assert_eq!(
                    match gap {
                        cadmpeg_ir::design::dimension::Dimension::Literal(v) => v.get(),
                        _ => panic!("literal required"),
                    },
                    4.0
                ),
                HemForm::Rolled {
                    radius: Some(radius),
                    ..
                } => assert_eq!(
                    match radius {
                        cadmpeg_ir::design::dimension::Dimension::Literal(v) => v.get(),
                        _ => panic!("literal required"),
                    },
                    2.0
                ),
                HemForm::Teardrop { gap: Some(gap), .. } => assert_eq!(
                    match gap {
                        cadmpeg_ir::design::dimension::Dimension::Literal(v) => v.get(),
                        _ => panic!("literal required"),
                    },
                    1.0
                ),
                _ => panic!("explicit hem form required"),
            }
        }
    }
}
