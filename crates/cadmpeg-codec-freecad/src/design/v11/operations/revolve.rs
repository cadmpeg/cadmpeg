// SPDX-License-Identifier: Apache-2.0
//! A revolution or groove stated from the record its properties stored.

use std::collections::BTreeMap;

use cadmpeg_ir::features::extents::AngularTermination;
use cadmpeg_ir::features::geometry::{FeatureDirection3, FinitePoint3};
use cadmpeg_ir::features::selections::FaceSelection;
use cadmpeg_ir::units::UnitVector3;

use crate::design::extrude::as_profile_ref;
use crate::design::revolve::{ReadAngular, ReadRevolve, ReadRevolveExtent};

use super::{
    angular, face_maker_loops, kinds, profile, stated_boolean, unread, Anchor, AxisValue, BodyForm,
    Construction, ConstructionInput, Dimension, Feature, FeatureOperation, FreecadLossCode,
    InputReference, Limit, LoopNesting, LossNote, NativeOption, Revolve, SolidOutput, Span,
    SymmetricMeasure,
};

/// The design revolution of `read`, and whether a stored operand is not in it.
pub(super) fn state(
    read: &ReadRevolve,
    feature: &Feature,
    ordered: bool,
    parameters: &[super::DesignParameter],
    sketches: &[super::Sketch],
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let anchor = if ordered {
        Anchor::Input
    } else {
        Anchor::Current
    };
    let mut dropped = Vec::new();
    let profile = match &read.profile {
        Some(read_profile) => {
            let (selection, partial) = profile(&as_profile_ref(read_profile), sketches, &anchor);
            if partial {
                dropped.push("profile");
            }
            selection
        }
        None => unread(None, &anchor),
    };
    let axis = UnitVector3::normalized_nonzero(FeatureDirection3::from(read.direction).into()).map(
        |direction| {
            let inputs = match &read.reference {
                Some(name) => vec![ConstructionInput {
                    role: None,
                    reference: Some(InputReference::Picks(unread(Some(name), &anchor))),
                    value: None,
                    reversed: None,
                }],
                None => Vec::new(),
            };
            Construction::<kinds::Axis> {
                inputs,
                resolved: Some(AxisValue {
                    origin: FinitePoint3::new(read.origin).unwrap_or(FinitePoint3::ZERO),
                    direction,
                }),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved_in: BTreeMap::new(),
            }
        },
    );
    let span = match &read.extent {
        ReadRevolveExtent::OneSided(termination) => angular(
            &termination_of(termination),
            feature,
            parameters,
            "Angle",
            &anchor,
            &mut dropped,
        )
        .map(|end| Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(end),
        }),
        ReadRevolveExtent::TwoSided { first, second } => {
            let first = angular(
                &termination_of(first),
                feature,
                parameters,
                "Angle",
                &anchor,
                &mut dropped,
            );
            let second = angular(
                &termination_of(second),
                feature,
                parameters,
                "Angle2",
                &anchor,
                &mut dropped,
            );
            if first.is_none() || second.is_none() {
                dropped.push("two-sided angular extent");
            }
            first.zip(second).map(|(end, start)| Span::Between {
                start: Box::new(start),
                end: Box::new(end),
            })
        }
        ReadRevolveExtent::Symmetric(termination) => {
            match angular(
                &termination_of(termination),
                feature,
                parameters,
                "Angle",
                &anchor,
                &mut dropped,
            ) {
                Some(Limit::Amount(amount)) => Some(Span::Symmetric {
                    amount: Some(amount),
                    measure: Some(SymmetricMeasure::Total),
                }),
                Some(limit) => Some(Span::Between {
                    start: Box::new(limit.clone()),
                    end: Box::new(limit),
                }),
                None => None,
            }
        }
    };
    let mut native_options = BTreeMap::new();
    let loops = if let Some(class) = read
        .face_maker
        .as_deref()
        .filter(|class| class.chars().any(|character| !character.is_whitespace()))
    {
        let mapped = face_maker_loops(class);
        if mapped.is_none() {
            dropped.push("face maker");
            if let Some(name) = cadmpeg_core::text::NonBlankString::new(class.to_owned()) {
                native_options.insert(
                    cadmpeg_ir::codec_name!("fcstd:FaceMakerClass"),
                    NativeOption::Text(Dimension::Literal(name)),
                );
            }
        }
        mapped
    } else {
        Some(match read.allow_multi {
            Some(true) => LoopNesting::Alternate,
            Some(false) | None => LoopNesting::OneLevel,
        })
    };
    if read.fuse_order.is_some() {
        dropped.push("revolution fuse order");
    }
    for operand in &dropped {
        losses.push(FreecadLossCode::FeatureOperandNotTransferred.note(format!(
            "{}: {operand} has no complete design projection",
            feature.id
        )));
    }
    let unstated =
        span.is_none() || axis.is_none() || dropped.iter().any(|operand| *operand != "profile");
    let operation = FeatureOperation::Revolve(Box::new(Revolve {
        profile,
        loops,
        axis,
        span,
        fit: None,
        output: SolidOutput {
            body: Some(if read.solid {
                BodyForm::Solid
            } else {
                BodyForm::Sheet
            }),
            boolean: Some(stated_boolean(read.boolean, &anchor)),
        },
        native_options,
        source_settings: BTreeMap::new(),
    }));
    (operation, unstated)
}

fn termination_of(angular: &ReadAngular) -> AngularTermination {
    match angular {
        ReadAngular::Angle(angle) => AngularTermination::Angle { angle: *angle },
        ReadAngular::ThroughAll => AngularTermination::ThroughAll {},
        ReadAngular::ToFirst => AngularTermination::ToFirst {},
        ReadAngular::ToLast => AngularTermination::ToLast {},
        ReadAngular::ToFace(property) => AngularTermination::ToFace {
            face: FaceSelection::Native(property.clone()),
            offset: None,
        },
    }
}
