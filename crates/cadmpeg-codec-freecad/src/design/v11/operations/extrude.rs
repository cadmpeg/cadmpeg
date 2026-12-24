// SPDX-License-Identifier: Apache-2.0
//! A pad, pocket, or part extrusion stated from the record its properties stored.

use std::collections::BTreeMap;

use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::SlopeAngle;

use crate::design::extrude::{
    ExtrudeClass, ReadDirection, ReadDirectionSource, ReadExtent, ReadExtrude, ReadInnerTaper,
    ReadSide, ReadTermination,
};
use crate::design::operand::ReadProfile;

use super::{
    face_maker_loops, kinds, stated_boolean, Angle, BodyForm, Construction, ConstructionInput,
    Dimension, Extrude, ExtrudeDirection, ExtrudeDraft, ExtrudeOrigin, FeatureOperation, HoleDraft,
    InputReference, Length, Limit, LimitOffset, LoopNesting, LossNote, NativeOption, SketchPlane,
    SolidOutput, Span, Stating, SymmetricMeasure, UnitVector3, PROFILE_NORMAL_PARALLEL_TOLERANCE,
};

/// The design extrude of `read`, and whether a stored operand is not in it.
pub(super) fn state(
    read: &ReadExtrude,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let part_extrusion = matches!(read.class, ExtrudeClass::PartExtrusion);
    let (first_length, second_length) = if part_extrusion {
        ("LengthFwd", "LengthRev")
    } else {
        ("Length", "Length2")
    };
    let mut dropped = Vec::new();
    let (profile, partial) = stating.profile(&read.profile);
    if partial {
        dropped.push("profile");
    }
    let direction = stated_direction(&read.direction, read, stating, &mut dropped);
    let (span, first_draft, second_draft) = match &read.extent {
        ReadExtent::OneSided { side } => (
            Some(Span::Between {
                start: Box::new(Limit::AtOrigin),
                end: Box::new(side_limit(side, stating, first_length)),
            }),
            side.draft,
            None,
        ),
        ReadExtent::TwoSided { first, second } => (
            Some(Span::Between {
                start: Box::new(side_limit(second, stating, second_length)),
                end: Box::new(side_limit(first, stating, first_length)),
            }),
            first.draft,
            second.draft,
        ),
        ReadExtent::Symmetric { side } => (
            match side_limit(side, stating, first_length) {
                Limit::Amount(amount) => Some(Span::Symmetric {
                    amount: Some(amount),
                    measure: Some(SymmetricMeasure::Total),
                    limit: None,
                }),
                Limit::ThroughAll => Some(Span::Between {
                    start: Box::new(Limit::ThroughAll),
                    end: Box::new(Limit::ThroughAll),
                }),
                _ => {
                    dropped.push("mirrored termination");
                    None
                }
            },
            side.draft,
            None,
        ),
    };
    let draft = stated_draft(
        read,
        stating,
        part_extrusion,
        span.as_ref(),
        first_draft,
        second_draft,
    );
    let class = read.face_maker.as_deref();
    let mapped = class.and_then(face_maker_loops);
    let mut native_options = BTreeMap::new();
    if class.is_some() && mapped.is_none() {
        if let Some(name) =
            class.and_then(|class| cadmpeg_core::text::NonBlankString::new(class.to_owned()))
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
    let loops = mapped.or_else(|| {
        if class.is_some() {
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
    stating.note(&dropped, losses);
    let unstated = span.is_none() || dropped.iter().any(|operand| *operand != "profile");
    let operation = FeatureOperation::Extrude(Box::new(Extrude {
        profile,
        loops,
        direction: Some(direction),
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
            boolean: Some(stated_boolean(read.boolean, &stating.anchor)),
        },
        native_options,
        source_settings: BTreeMap::new(),
    }));
    (operation, unstated)
}

fn stated_direction(
    direction: &ReadDirection,
    read: &ReadExtrude,
    stating: &Stating<'_>,
    dropped: &mut Vec<&'static str>,
) -> ExtrudeDirection {
    match direction {
        ReadDirection::ProfileNormal => ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(false)),
        },
        ReadDirection::ReversedProfileNormal => ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(true)),
        },
        ReadDirection::Explicit {
            vector,
            source: ReadDirectionSource::ProfileNormal,
        } => {
            let normal = match read.profile.whole() {
                ReadProfile::Sketch(id) => stating
                    .context
                    .sketches
                    .get(id.as_str())
                    .copied()
                    .and_then(|sketch| match &sketch.plane {
                        SketchPlane::Placed(frame) => {
                            frame.resolved.as_ref().map(|frame| frame.z_axis)
                        }
                        SketchPlane::Block => None,
                    }),
                _ => read.profile_normal.and_then(UnitVector3::normalized),
            };
            let reverse = normal
                .or_else(|| read.profile_normal.and_then(UnitVector3::normalized))
                .and_then(|normal| {
                    let dot = Vector3::from(normal).dot(Vector3::from(*vector));
                    ((dot.abs() - 1.0).abs() < PROFILE_NORMAL_PARALLEL_TOLERANCE)
                        .then_some(Dimension::Literal(dot < 0.0))
                });
            if reverse.is_none() {
                dropped.push("resolved extrusion direction");
            }
            ExtrudeDirection::ProfileNormal { reversed: reverse }
        }
        ReadDirection::Explicit { vector, source } => {
            let inputs = match source {
                ReadDirectionSource::Edge(selection) => vec![ConstructionInput {
                    role: None,
                    reference: Some(InputReference::Picks(stating.ordered_selection(selection))),
                    value: None,
                    reversed: None,
                }],
                ReadDirectionSource::Custom | ReadDirectionSource::ProfileNormal => Vec::new(),
            };
            ExtrudeDirection::Along {
                direction: Box::new(Construction::<kinds::Direction> {
                    inputs,
                    resolved: Some(*vector),
                    after: Vec::new(),
                    solution: None,
                    mode: None,
                    resolved_in: BTreeMap::new(),
                }),
                lengths_along_normal: read.along_profile_normal.map(Dimension::Literal),
            }
        }
    }
}

fn side_limit(side: &ReadSide, stating: &Stating<'_>, name: &str) -> Limit<Length> {
    match &side.termination {
        ReadTermination::Blind(length) => {
            Limit::Amount(stating.dimension(name, Length::from(*length), length.get()))
        }
        ReadTermination::ThroughAll => Limit::ThroughAll,
        ReadTermination::ToFirst => Limit::Next,
        ReadTermination::ToLast => Limit::Last,
        ReadTermination::ToFace { selection, offset } => Limit::ToGeometry {
            target: stating.ordered_selection(selection),
            offset: offset.filter(|value| value.get() != 0.0).map(|value| {
                let offset_name = if name == "Length2" {
                    "Offset2"
                } else {
                    "Offset"
                };
                LimitOffset::Translated(stating.dimension(offset_name, value, value.get()))
            }),
            extend: None,
            far: None,
        },
        ReadTermination::ToShape { selection } => Limit::ToGeometry {
            target: stating.ordered_selection(selection),
            offset: None,
            extend: None,
            far: None,
        },
    }
}

fn stated_draft(
    read: &ReadExtrude,
    stating: &Stating<'_>,
    part_extrusion: bool,
    span: Option<&Span<Length>>,
    first_draft: Option<SlopeAngle>,
    second_draft: Option<SlopeAngle>,
) -> Option<ExtrudeDraft> {
    let draft_angle = |angle: SlopeAngle, name| {
        let value = Angle::from(angle).negated();
        stating.dimension(name, value, value.get())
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
