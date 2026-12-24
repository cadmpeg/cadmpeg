// SPDX-License-Identifier: Apache-2.0
//! A pad, pocket, or part extrusion stated from the record its properties stored.

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::{PlaneValue, Relation, ScalarDimension};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::SlopeAngle;
use cadmpeg_ir::units::FinitePoint3;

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
    let travel = travel_direction(read, stating);
    // The second side runs against the direction.
    let against = travel.map(|travel| travel.scale(-1.0));
    let (span, first_draft, second_draft) = match &read.extent {
        ReadExtent::OneSided { side } => (
            Some(Span::Between {
                start: Box::new(Limit::AtOrigin),
                end: Box::new(side_limit(
                    side,
                    stating,
                    first_length,
                    travel,
                    &mut dropped,
                )),
            }),
            side.draft,
            None,
        ),
        ReadExtent::TwoSided { first, second } => (
            Some(Span::Between {
                start: Box::new(side_limit(
                    second,
                    stating,
                    second_length,
                    against,
                    &mut dropped,
                )),
                end: Box::new(side_limit(
                    first,
                    stating,
                    first_length,
                    travel,
                    &mut dropped,
                )),
            }),
            first.draft,
            second.draft,
        ),
        ReadExtent::Symmetric { side } => (
            match side_limit(side, stating, first_length, travel, &mut dropped) {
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
            reversed: Some(stating.sense("Reversed", false)),
        },
        ReadDirection::ReversedProfileNormal => ExtrudeDirection::ProfileNormal {
            reversed: Some(stating.sense("Reversed", true)),
        },
        ReadDirection::Explicit {
            vector,
            source: ReadDirectionSource::ProfileNormal,
        } => {
            let normal = profile_normal(read, stating);
            let reverse = normal.and_then(|normal| {
                let dot = Vector3::from(normal).dot(Vector3::from(*vector));
                ((dot.abs() - 1.0).abs() < PROFILE_NORMAL_PARALLEL_TOLERANCE)
                    .then(|| stating.sense("Reversed", dot < 0.0))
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

/// The normal of the profile: of its sketch where the whole profile is one, and
/// else the one that the profile stores.
fn profile_normal(read: &ReadExtrude, stating: &Stating<'_>) -> Option<UnitVector3> {
    let placed = match read.profile.whole() {
        ReadProfile::Sketch(id) => {
            stating
                .context
                .sketches
                .get(id.as_str())
                .copied()
                .and_then(|sketch| match &sketch.plane {
                    SketchPlane::Placed(frame) => frame.resolved.as_ref().map(|frame| frame.z_axis),
                    SketchPlane::Block => None,
                })
        }
        _ => None,
    };
    placed.or_else(|| read.profile_normal.and_then(UnitVector3::normalized))
}

/// The direction that the first side of the extrusion travels in.
fn travel_direction(read: &ReadExtrude, stating: &Stating<'_>) -> Option<Vector3> {
    match &read.direction {
        ReadDirection::ProfileNormal => profile_normal(read, stating).map(Vector3::from),
        ReadDirection::ReversedProfileNormal => {
            profile_normal(read, stating).map(|normal| Vector3::from(normal.reversed()))
        }
        ReadDirection::Explicit { vector, .. } => Some(Vector3::from(*vector)),
    }
}

/// The plane end `plane` moved by `offset` along `travel`, the direction of its
/// side. `FreeCAD` moves the end along that direction, so the plane moves by the
/// share of the offset along its normal. `offset` drives that distance only where
/// the plane faces along or against the direction.
fn offset_plane(
    mut plane: Construction<kinds::Plane>,
    offset: Length,
    name: &str,
    travel: Option<Vector3>,
    stating: &Stating<'_>,
    dropped: &mut Vec<&'static str>,
) -> Construction<kinds::Plane> {
    let moved = plane
        .resolved
        .as_ref()
        .zip(travel)
        .and_then(|(value, travel)| {
            let normal = Vector3::from(value.normal);
            let cosine = normal.dot(travel);
            let facing = (cosine.abs() - 1.0).abs() < PROFILE_NORMAL_PARALLEL_TOLERANCE;
            // The distance of the `Offset` input is along the normal.
            let along = match (facing, cosine < 0.0) {
                (true, false) => offset,
                (true, true) => offset.negated(),
                // An end cannot lie on a plane that holds the direction of its side.
                (false, _) if cosine.abs() < PROFILE_NORMAL_PARALLEL_TOLERANCE => return None,
                (false, _) => Length::new(offset.get() * cosine)?,
            };
            let origin = FinitePoint3::new(value.origin.get().translated(normal, along.get()))?;
            Some((
                PlaneValue {
                    origin,
                    ..value.clone()
                },
                along,
                facing,
            ))
        });
    match (moved, plane.inputs.as_mut_slice()) {
        (Some((value, along, facing)), [input]) => {
            input.role = input.role.take().map(|mut role| {
                role.relation = Relation::Offset;
                role
            });
            input.value = Some(ScalarDimension::Length(if facing {
                stating.dimension(name, along, along.get())
            } else {
                dropped.push("the property that drives the offset from a tilted plane");
                Dimension::Literal(along)
            }));
            plane.resolved = Some(value);
        }
        _ => dropped.push("termination offset"),
    }
    plane
}

fn side_limit(
    side: &ReadSide,
    stating: &Stating<'_>,
    name: &str,
    travel: Option<Vector3>,
    dropped: &mut Vec<&'static str>,
) -> Limit<Length> {
    match &side.termination {
        ReadTermination::Blind(length) => {
            Limit::Amount(stating.dimension(name, Length::from(*length), length.get()))
        }
        ReadTermination::ThroughAll => Limit::ThroughAll,
        ReadTermination::ToFirst => Limit::Next,
        ReadTermination::ToLast => Limit::Last,
        ReadTermination::ToFace { selection, offset } => {
            let offset = offset.filter(|value| value.get() != 0.0);
            let offset_name = if name == "Length2" {
                "Offset2"
            } else {
                "Offset"
            };
            match stating.end_plane(selection) {
                Some(plane) => Limit::ToPlane(match offset {
                    Some(value) => {
                        offset_plane(plane, value, offset_name, travel, stating, dropped)
                    }
                    None => plane,
                }),
                None => Limit::ToGeometry {
                    target: stating.ordered_selection(selection),
                    offset: offset.map(|value| {
                        LimitOffset::Translated(stating.dimension(offset_name, value, value.get()))
                    }),
                    extend: None,
                    far: None,
                },
            }
        }
        ReadTermination::ToShape { selection } => match stating.end_plane(selection) {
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
