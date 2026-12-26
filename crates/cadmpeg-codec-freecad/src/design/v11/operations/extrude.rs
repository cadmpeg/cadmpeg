// SPDX-License-Identifier: Apache-2.0
//! A pad, pocket, or part extrusion stated from the record its properties stored.

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::{PlaneValue, Relation, ScalarDimension};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::units::FinitePoint3;

use crate::design::extrude::{
    ExtrudeClass, ReadDirection, ReadDirectionSource, ReadExtent, ReadExtrude, ReadInnerTaper,
    ReadSide, ReadTermination, SideNames,
};
use crate::design::operand::ReadProfile;

use super::{
    face_maker_loops, kinds, stated_boolean, Angle, BodyForm, Construction, ConstructionInput,
    Dimension, Extrude, ExtrudeDirection, ExtrudeDraft, ExtrudeOrigin, FeatureOperation, HoleDraft,
    InputReference, Length, Limit, LimitOffset, LoopNesting, LossNote, NativeOption, SketchPlane,
    SolidOutput, Span, Stating, SymmetricMeasure, UnitVector3,
};

const EPS_OFFSET_PERPENDICULAR: f64 = 1e-9;

pub(super) fn state(
    read: &ReadExtrude,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let part_extrusion = matches!(read.class, ExtrudeClass::PartExtrusion);
    let mut dropped = Vec::new();
    let (profile, partial) = stating.profile(&read.profile);
    if partial {
        dropped.push("profile");
    }
    let direction = stated_direction(&read.direction, read, stating, &mut dropped);
    let travel = travel_direction(read, stating);
    let against = travel.map(UnitVector3::reversed);
    let (span, first, second) = match &read.extent {
        ReadExtent::OneSided { side } => (
            Some(Span::one_side(side_limit(
                side,
                stating,
                travel,
                &mut dropped,
            ))),
            Some(side),
            None,
        ),
        ReadExtent::TwoSided { first, second } => (
            Some(Span::between(
                side_limit(second, stating, against, &mut dropped),
                side_limit(first, stating, travel, &mut dropped),
            )),
            Some(first),
            Some(second),
        ),
        ReadExtent::Symmetric { side } => (
            match side_limit(side, stating, travel, &mut dropped) {
                Limit::Amount(amount) => Some(Span::symmetric(amount, SymmetricMeasure::Total)),
                Limit::ThroughAll => Some(Span::each_side(Limit::ThroughAll)),
                _ => {
                    dropped.push("mirrored termination");
                    None
                }
            },
            Some(side),
            None,
        ),
    };
    let draft = stated_draft(read, stating, part_extrusion, span.as_ref(), first, second);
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
                ExtrudeDirection::reversal_against_normal(*vector, normal)
                    .map(|reversed| stating.sense("Reversed", reversed))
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
                direction: Box::new(Construction::new(inputs, Some(*vector))),
                lengths_along_normal: read.along_profile_normal.map(Dimension::Literal),
            }
        }
    }
}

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

fn travel_direction(read: &ReadExtrude, stating: &Stating<'_>) -> Option<UnitVector3> {
    match &read.direction {
        ReadDirection::ProfileNormal => profile_normal(read, stating),
        ReadDirection::ReversedProfileNormal => {
            profile_normal(read, stating).map(UnitVector3::reversed)
        }
        ReadDirection::Explicit { vector, .. } => Some(*vector),
    }
}

fn offset_plane(
    mut plane: Construction<kinds::Plane>,
    offset: Length,
    name: &str,
    travel: Option<UnitVector3>,
    stating: &Stating<'_>,
    dropped: &mut Vec<&'static str>,
) -> Construction<kinds::Plane> {
    let moved = plane
        .resolved
        .as_ref()
        .zip(travel)
        .and_then(|(value, travel)| {
            let normal = Vector3::from(value.normal);
            let (along, facing) =
                match ExtrudeDirection::reversal_against_normal(travel, value.normal) {
                    Some(false) => (offset, true),
                    Some(true) => (offset.negated(), true),
                    None => {
                        let cosine = normal.dot(Vector3::from(travel));
                        if cosine.abs() < EPS_OFFSET_PERPENDICULAR {
                            return None;
                        }
                        (Length::new(offset.get() * cosine)?, false)
                    }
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
    travel: Option<UnitVector3>,
    dropped: &mut Vec<&'static str>,
) -> Limit<Length> {
    let SideNames {
        length,
        offset: offset_name,
        ..
    } = side.names;
    match &side.termination {
        ReadTermination::Blind(amount) => {
            Limit::Amount(stating.dimension(length, Length::from(*amount), amount.get()))
        }
        ReadTermination::ThroughAll => Limit::ThroughAll,
        ReadTermination::ToFirst => Limit::Next,
        ReadTermination::ToLast => Limit::Last,
        ReadTermination::ToFace { selection, offset } => {
            let offset = offset.filter(|value| value.get() != 0.0);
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
    first: Option<&ReadSide>,
    second: Option<&ReadSide>,
) -> Option<ExtrudeDraft> {
    let draft = |side: Option<&ReadSide>| {
        side.and_then(|side| {
            let value = Angle::from(side.draft?).negated();
            Some(stating.dimension(side.names.taper, value, value.get()))
        })
    };
    let mirrored = matches!(read.extent, ReadExtent::Symmetric { .. })
        && matches!(span, Some(Span::Between { .. }));
    let end = draft(first);
    let start = draft(if mirrored { first } else { second });
    (end.is_some() || start.is_some()).then_some(ExtrudeDraft {
        end,
        start,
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
