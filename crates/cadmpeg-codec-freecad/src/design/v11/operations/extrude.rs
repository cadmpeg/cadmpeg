// SPDX-License-Identifier: Apache-2.0
//! A pad, pocket, or part extrusion stated from the record its properties stored.

use std::collections::BTreeMap;

use cadmpeg_ir::features::geometry::FeatureDirection3;
use cadmpeg_ir::features::sweeps::FaceMaker;
use cadmpeg_ir::scalar::SlopeAngle;

use crate::design::extrude::{
    ExtrudeClass, ReadBoolean, ReadDirection, ReadDirectionSource, ReadExtent, ReadExtrude,
    ReadInnerTaper, ReadProfile, ReadSide, ReadTermination,
};

use super::{
    dimension, face_maker_loops, kinds, picked, targets, unread, Anchor, Angle, BodyForm, Boolean,
    BooleanOp, Construction, ConstructionInput, Dimension, Extrude, ExtrudeDirection, ExtrudeDraft,
    ExtrudeOrigin, Feature, FeatureOperation, FreecadLossCode, HoleDraft, InputReference, Length,
    Limit, LimitOffset, LoopNesting, LossNote, NativeOption, PickTarget, Sketch, SketchPlane,
    SolidOutput, Span, SymmetricMeasure, UnitVector3, Vector3, PROFILE_NORMAL_PARALLEL_TOLERANCE,
};

/// The design extrude of `read`, and whether a stored operand is not in it.
pub(super) fn state(
    read: &ReadExtrude,
    feature: &Feature,
    ordered: bool,
    parameters: &[super::DesignParameter],
    sketches: &[Sketch],
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let part_extrusion = matches!(read.class, ExtrudeClass::PartExtrusion);
    let (first_length, second_length) = if part_extrusion {
        ("LengthFwd", "LengthRev")
    } else {
        ("Length", "Length2")
    };
    let anchor = if ordered {
        Anchor::Input
    } else {
        Anchor::Current
    };
    let mut dropped = Vec::new();
    let (profile, partial) = stated_profile(&read.profile, sketches, &anchor);
    if partial {
        dropped.push("profile");
    }
    let direction = stated_direction(
        &read.direction,
        &read.profile,
        sketches,
        read.along_profile_normal,
        read.profile_normal,
        &anchor,
        &mut dropped,
    );
    let (span, first_draft, second_draft) = match &read.extent {
        ReadExtent::OneSided { side } => (
            side_limit(side, feature, parameters, first_length, &anchor).map(|end| Span::Between {
                start: Box::new(Limit::AtOrigin),
                end: Box::new(end),
            }),
            side.draft,
            None,
        ),
        ReadExtent::TwoSided { first, second } => (
            side_limit(first, feature, parameters, first_length, &anchor)
                .zip(side_limit(
                    second,
                    feature,
                    parameters,
                    second_length,
                    &anchor,
                ))
                .map(|(end, start)| Span::Between {
                    start: Box::new(start),
                    end: Box::new(end),
                }),
            first.draft,
            second.draft,
        ),
        ReadExtent::Symmetric { side } => (
            match side_limit(side, feature, parameters, first_length, &anchor) {
                Some(Limit::Amount(amount)) => Some(Span::Symmetric {
                    amount: Some(amount),
                    measure: Some(SymmetricMeasure::Total),
                }),
                Some(Limit::ThroughAll) => Some(Span::Between {
                    start: Box::new(Limit::ThroughAll),
                    end: Box::new(Limit::ThroughAll),
                }),
                Some(_) => {
                    dropped.push("mirrored termination");
                    None
                }
                None => None,
            },
            side.draft,
            None,
        ),
    };
    if span.is_none() && matches!(read.extent, ReadExtent::TwoSided { .. }) {
        dropped.push("two-sided extent");
    }
    let draft = stated_draft(
        read,
        feature,
        parameters,
        part_extrusion,
        span.as_ref(),
        first_draft,
        second_draft,
    );
    let maker = read
        .face_maker
        .as_deref()
        .and_then(|class| FaceMaker::new(class.to_owned()));
    let mut native_options = BTreeMap::new();
    if maker
        .as_ref()
        .is_some_and(|maker| face_maker_loops(maker).is_none())
    {
        dropped.push("face maker");
        if let Some(name) = maker
            .as_ref()
            .and_then(|maker| cadmpeg_core::text::NonBlankString::new(maker.as_str().to_owned()))
        {
            native_options.insert(
                cadmpeg_ir::codec_name!("fcstd:FaceMakerClass"),
                NativeOption::Text(Dimension::Literal(name)),
            );
        }
    }
    if draft.is_none() {
        if let Some(mode) = read.inner_wire_taper {
            let value = match mode {
                ReadInnerTaper::Inverted => 0,
                ReadInnerTaper::SameAsOuter => 1,
            };
            native_options.insert(
                cadmpeg_ir::codec_name!("fcstd:InnerWireTaper"),
                NativeOption::Integer(Dimension::Literal(value)),
            );
        }
    }
    let loops = maker.as_ref().and_then(face_maker_loops).or_else(|| {
        if maker.is_some() {
            None
        } else if part_extrusion {
            Some(LoopNesting::OneLevel)
        } else {
            read.allow_multi_profile_faces.map(|allow| {
                if allow {
                    LoopNesting::Alternate
                } else {
                    LoopNesting::OneLevel
                }
            })
        }
    });
    for operand in &dropped {
        losses.push(FreecadLossCode::FeatureOperandNotTransferred.note(format!(
            "{}: {operand} has no complete design projection",
            feature.id
        )));
    }
    let unstated = span.is_none() || dropped.iter().any(|operand| *operand != "profile");
    let operation = FeatureOperation::Extrude(Box::new(Extrude {
        profile,
        loops,
        direction,
        origin: Some(ExtrudeOrigin::ProfilePlane),
        span,
        draft,
        fit: None,
        outside: None,
        sheet_cut: None,
        output: SolidOutput {
            body: read.solid.map(|solid| {
                if solid {
                    BodyForm::Solid
                } else {
                    BodyForm::Sheet
                }
            }),
            boolean: Some(stated_boolean(read.boolean, &anchor)),
        },
        native_options,
        source_settings: BTreeMap::new(),
    }));
    (operation, unstated)
}

fn stated_profile(
    profile: &ReadProfile,
    sketches: &[Sketch],
    anchor: &Anchor,
) -> (cadmpeg_ir::design::selection::OrderedSelection, bool) {
    match profile {
        ReadProfile::Sketch(id) if sketches.iter().any(|sketch| sketch.id == *id) => {
            (picked(PickTarget::Sketch(id.clone()), anchor), false)
        }
        ReadProfile::Feature(id) => (picked(PickTarget::FeatureResult(id.clone()), anchor), false),
        ReadProfile::Native(name) => (unread(Some(name), anchor), false),
        ReadProfile::Unresolved(_) => (unread(None, anchor), false),
        ReadProfile::Sketch(_) => (unread(None, anchor), true),
    }
}

fn stated_direction(
    direction: &ReadDirection,
    profile: &ReadProfile,
    sketches: &[Sketch],
    along_normal: Option<bool>,
    source_normal: Option<Vector3>,
    anchor: &Anchor,
    dropped: &mut Vec<&'static str>,
) -> Option<ExtrudeDirection> {
    match direction {
        ReadDirection::ProfileNormal => Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(false)),
        }),
        ReadDirection::ReversedProfileNormal => Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(true)),
        }),
        ReadDirection::Explicit {
            vector,
            source: ReadDirectionSource::ProfileNormal,
        } => {
            let normal = match profile {
                ReadProfile::Sketch(id) => sketches
                    .iter()
                    .find(|sketch| sketch.id == *id)
                    .and_then(|sketch| match &sketch.plane {
                        SketchPlane::Placed(frame) => {
                            frame.resolved.as_ref().map(|frame| frame.z_axis)
                        }
                        SketchPlane::Block => None,
                    }),
                _ => source_normal.and_then(UnitVector3::normalized),
            };
            let stored = FeatureDirection3::from(*vector);
            let reverse = normal
                .or_else(|| source_normal.and_then(UnitVector3::normalized))
                .and_then(|normal| {
                    let vector = UnitVector3::normalized_nonzero(stored.into())?;
                    let dot = Vector3::from(normal).dot(Vector3::from(vector));
                    ((dot.abs() - 1.0).abs() < PROFILE_NORMAL_PARALLEL_TOLERANCE)
                        .then_some(Dimension::Literal(dot < 0.0))
                });
            if reverse.is_none() {
                dropped.push("resolved extrusion direction");
            }
            Some(ExtrudeDirection::ProfileNormal { reversed: reverse })
        }
        ReadDirection::Explicit { vector, source } => {
            let resolved = UnitVector3::normalized_nonzero(FeatureDirection3::from(*vector).into());
            let inputs = match source {
                ReadDirectionSource::Edge(name) => vec![ConstructionInput {
                    role: None,
                    reference: Some(InputReference::Picks(unread(Some(name), anchor))),
                    value: None,
                    reversed: None,
                }],
                ReadDirectionSource::Custom | ReadDirectionSource::ProfileNormal => Vec::new(),
            };
            resolved.map(|resolved| ExtrudeDirection::Along {
                direction: Box::new(Construction::<kinds::Direction> {
                    inputs,
                    resolved: Some(resolved),
                    after: Vec::new(),
                    solution: None,
                    mode: None,
                    resolved_in: BTreeMap::new(),
                }),
                lengths_along_normal: along_normal.map(Dimension::Literal),
            })
        }
    }
}

fn side_limit(
    side: &ReadSide,
    feature: &Feature,
    parameters: &[super::DesignParameter],
    name: &str,
    anchor: &Anchor,
) -> Option<Limit<Length>> {
    Some(match &side.termination {
        ReadTermination::Blind(length) => {
            let value = Length::new(length.get())?;
            Limit::Amount(dimension(feature, parameters, name, value, value.get()))
        }
        ReadTermination::ThroughAll => Limit::ThroughAll,
        ReadTermination::ToFirst => Limit::Next,
        ReadTermination::ToLast => Limit::Last,
        ReadTermination::ToFace { property, offset } => Limit::ToGeometry {
            target: unread(Some(property), anchor),
            offset: offset.filter(|value| value.get() != 0.0).map(|value| {
                let offset_name = if name == "Length2" {
                    "Offset2"
                } else {
                    "Offset"
                };
                LimitOffset::Translated(dimension(
                    feature,
                    parameters,
                    offset_name,
                    value,
                    value.get(),
                ))
            }),
            extend: None,
            far: None,
        },
        ReadTermination::ToShape { property } => Limit::ToGeometry {
            target: unread(Some(property), anchor),
            offset: None,
            extend: None,
            far: None,
        },
    })
}

fn stated_draft(
    read: &ReadExtrude,
    feature: &Feature,
    parameters: &[super::DesignParameter],
    part_extrusion: bool,
    span: Option<&Span<Length>>,
    first_draft: Option<SlopeAngle>,
    second_draft: Option<SlopeAngle>,
) -> Option<ExtrudeDraft> {
    let draft_angle = |angle: SlopeAngle, name| {
        let value = Angle::from(angle).negated();
        dimension(feature, parameters, name, value, value.get())
    };
    let mirrored = matches!(read.extent, ReadExtent::Symmetric { .. })
        && matches!(span, Some(Span::Between { .. }));
    (first_draft.is_some() || second_draft.is_some()).then(|| ExtrudeDraft {
        end: first_draft.map(|angle| draft_angle(angle, "TaperAngle")),
        start: if mirrored {
            first_draft.map(|angle| draft_angle(angle, "TaperAngle"))
        } else {
            second_draft.map(|angle| {
                draft_angle(
                    angle,
                    if part_extrusion {
                        "TaperAngleRev"
                    } else {
                        "TaperAngle2"
                    },
                )
            })
        },
        neutral: None,
        holes: if part_extrusion {
            read.inner_wire_taper.map(|mode| match mode {
                ReadInnerTaper::Inverted => HoleDraft::WithRegion,
                ReadInnerTaper::SameAsOuter => HoleDraft::WithOuter,
            })
        } else {
            Some(HoleDraft::WithOuter)
        },
    })
}

fn stated_boolean(op: ReadBoolean, anchor: &Anchor) -> Boolean {
    let apply = |op| Boolean::Apply {
        op,
        targets: targets(anchor),
    };
    match op {
        ReadBoolean::NewBody => Boolean::NewBody,
        ReadBoolean::Join => apply(BooleanOp::Join),
        ReadBoolean::Cut => apply(BooleanOp::Cut),
    }
}
