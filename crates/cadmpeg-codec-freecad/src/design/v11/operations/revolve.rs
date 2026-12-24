// SPDX-License-Identifier: Apache-2.0
//! A revolution or groove stated from the record its properties stored.

use std::collections::BTreeMap;

use crate::design::operand::ReadMultiFace;
use crate::design::revolve::{ReadAngular, ReadFuseOrder, ReadRevolve, ReadRevolveExtent};

use cadmpeg_ir::design::construction::Relation;

use super::{
    along_line, face_maker_loops, kinds, stated_boolean, unread, Angle, AxisValue, BodyForm,
    Construction, ConstructionInput, Dimension, FeatureOperation, InputReference, Limit,
    LoopNesting, LossNote, NativeOption, Revolve, SolidOutput, Span, Stating, SymmetricMeasure,
};

/// The design revolution of `read`, and whether a stored operand is not in it.
pub(super) fn state(
    read: &ReadRevolve,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let mut dropped = Vec::new();
    let profile = match &read.profile {
        Some(read_profile) => {
            let (selection, partial) = stating.profile(read_profile);
            if partial {
                dropped.push("profile");
            }
            selection
        }
        None => unread(None, &stating.anchor),
    };
    let axis = Construction::<kinds::Axis> {
        inputs: read
            .reference
            .iter()
            .map(|selection| {
                let mut input = ConstructionInput {
                    role: None,
                    reference: Some(InputReference::Picks(stating.ordered_selection(selection))),
                    value: None,
                    reversed: None,
                };
                along_line(&mut input, selection, Relation::Coincident);
                input
            })
            .collect(),
        resolved: Some(AxisValue {
            origin: read.origin,
            direction: read.direction,
        }),
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved_in: BTreeMap::new(),
    };
    let span = match &read.extent {
        ReadRevolveExtent::OneSided(angular) => Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(limit(angular, stating, "Angle")),
        },
        ReadRevolveExtent::TwoSided { first, second } => Span::Between {
            start: Box::new(limit(second, stating, "Angle2")),
            end: Box::new(limit(first, stating, "Angle")),
        },
        ReadRevolveExtent::Symmetric(angular) => match limit(angular, stating, "Angle") {
            Limit::Amount(amount) => Span::Symmetric {
                amount: Some(amount),
                measure: Some(SymmetricMeasure::Total),
                limit: None,
            },
            limit => Span::Between {
                start: Box::new(limit.clone()),
                end: Box::new(limit),
            },
        },
    };
    let mut native_options = BTreeMap::new();
    let loops = if let Some(class) = &read.face_maker {
        let mapped = face_maker_loops(class);
        if mapped.is_none() {
            if let Some(name) = cadmpeg_core::text::NonBlankString::new(class.clone()) {
                native_options.insert(
                    cadmpeg_ir::codec_name!("fcstd:FaceMakerClass"),
                    NativeOption::Text(Dimension::Literal(name)),
                );
            }
        }
        mapped
    } else {
        match read.allow_multi {
            ReadMultiFace::Stored(true) => Some(LoopNesting::Alternate),
            ReadMultiFace::Stored(false) | ReadMultiFace::None => Some(LoopNesting::OneLevel),
            ReadMultiFace::Absent => None,
        }
    };
    if let Some(order) = read.fuse_order {
        native_options.insert(
            cadmpeg_ir::codec_name!("fcstd:FuseOrder"),
            NativeOption::Integer(Dimension::Literal(match order {
                ReadFuseOrder::BaseFirst => 0,
                ReadFuseOrder::FeatureFirst => 1,
            })),
        );
    }
    stating.note(&dropped, losses);
    let operation = FeatureOperation::Revolve(Box::new(Revolve {
        profile,
        loops,
        axis: Some(axis),
        span: Some(span),
        fit: None,
        output: SolidOutput {
            body: Some(if read.solid {
                BodyForm::Solid
            } else {
                BodyForm::Sheet
            }),
            boolean: Some(stated_boolean(read.boolean, &stating.anchor)),
        },
        native_options,
        source_settings: BTreeMap::new(),
    }));
    (operation, false)
}

/// Where one side of the revolution ends.
fn limit(angular: &ReadAngular, stating: &Stating<'_>, name: &str) -> Limit<Angle> {
    match angular {
        ReadAngular::Angle(angle) => {
            Limit::Amount(stating.dimension(name, Angle::from(*angle), angle.get()))
        }
        ReadAngular::ThroughAll => Limit::ThroughAll,
        ReadAngular::ToFirst => Limit::Next,
        ReadAngular::ToLast => Limit::Last,
        ReadAngular::ToFace(selection) => match stating.end_plane(selection) {
            Some(plane) => Limit::ToPlane(plane),
            None => Limit::ToGeometry {
                target: stating.ordered_selection(selection),
                offset: None,
                extend: None,
                far: None,
            },
        },
    }
}
