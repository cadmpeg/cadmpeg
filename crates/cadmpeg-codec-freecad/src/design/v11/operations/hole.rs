// SPDX-License-Identifier: Apache-2.0
//! Typed holes projected from decoded `FreeCAD` operations.

use std::collections::BTreeMap;

use super::{
    dimension, flag, kinds, linear, profile, unread, Anchor, Construction, ConstructionInput,
    Context, Dimension, Feature, FeatureOperation, FreecadLossCode, InputReference, Length,
    LossNote, NativeOption, OldOperation, ProfileRef, UnitVector3,
};

fn hole_label(
    value: Option<&str>,
    key: cadmpeg_ir::design::names::CodecName,
    options: &mut cadmpeg_ir::design::options::NativeOptions,
) -> Option<cadmpeg_core::text::NonBlankString> {
    let text = value?;
    if let Some(value) = cadmpeg_core::text::NonBlankString::new(text.to_owned()) {
        Some(value)
    } else {
        if let Some(blank) = cadmpeg_ir::design::options::BlankText::new(text.to_owned()) {
            options.insert(key, NativeOption::Blank(blank));
        }
        None
    }
}

pub(super) fn project(
    feature: &Feature,
    value: &OldOperation,
    context: &Context<'_>,
    ordered: bool,
    losses: &mut Vec<LossNote>,
) -> Option<FeatureOperation> {
    use cadmpeg_ir::design::construction::{InputRole, PostStep, Relation, Subject};
    use cadmpeg_ir::design::ops::dressup::{
        Bore, CenterSource, Cone, DepthTo, Hole, HoleBottom as Bottom, HoleHead, HolePositions,
        HoleShape as Shape, StandardSize, ThreadLength, ThreadSpec,
    };
    use cadmpeg_ir::design::options::Hand;
    use cadmpeg_ir::features::holes::{
        HoleBottom, HoleConstruction, HoleKind, HoleProfileFilter, HoleSpecification,
        HoleThreadDepth, ThreadHand,
    };
    use cadmpeg_ir::scalar::{Angle, SlopeAngle};
    let OldOperation::Hole {
        profile: old_profile,
        profile_filter,
        face: old_face,
        direction,
        placements,
        shape,
        extent,
        bottom,
        taper_angle,
        allow_multi_profile_faces,
    } = value
    else {
        return None;
    };
    if old_face.is_some() || placements.is_some() || shape.exit_kind().is_some() {
        return None;
    }
    let HoleConstruction::Form {
        kind,
        specification,
    } = shape.construction()
    else {
        return None;
    };
    let parameters = context.parameters;
    let anchor = if ordered {
        Anchor::Input
    } else {
        Anchor::Current
    };
    let mut dropped = Vec::new();
    let points = old_profile.as_ref().map_or_else(
        || unread(None, &anchor),
        |profile_ref| {
            let (picks, partial) = profile(
                &ProfileRef::Planar(profile_ref.clone()),
                context.sketches,
                &anchor,
            );
            if partial {
                dropped.push("hole profile");
            }
            picks
        },
    );
    let centers = profile_filter.map(|filter| {
        let sources = match filter {
            HoleProfileFilter::Points => &[CenterSource::Points][..],
            HoleProfileFilter::Circles => &[CenterSource::Circles][..],
            HoleProfileFilter::Arcs => &[CenterSource::Arcs][..],
            HoleProfileFilter::PointsAndCircles => {
                &[CenterSource::Points, CenterSource::Circles][..]
            }
            HoleProfileFilter::PointsAndArcs => &[CenterSource::Points, CenterSource::Arcs][..],
            HoleProfileFilter::CirclesAndArcs => &[CenterSource::Circles, CenterSource::Arcs][..],
            HoleProfileFilter::All => &[
                CenterSource::Points,
                CenterSource::Circles,
                CenterSource::Arcs,
            ][..],
        };
        sources.iter().copied().collect()
    });
    let positions = HolePositions::Points {
        points: points.clone(),
        centers,
    };
    let positive = |name: &str, v: cadmpeg_ir::scalar::PositiveLength| {
        dimension(&feature.id, parameters, name, v, v.get())
    };
    let interior = |name: &str, v: cadmpeg_ir::scalar::InteriorAngle| {
        dimension(&feature.id, parameters, name, v, v.get())
    };
    let head = match kind {
        HoleKind::Simple => Some(HoleHead::Plain),
        HoleKind::Counterbore { diameter, depth } => Some(HoleHead::Counterbore {
            diameter: Some(positive("HoleCutDiameter", *diameter)),
            depth: Some(positive("HoleCutDepth", *depth)),
        }),
        HoleKind::Countersink { diameter, angle } => Some(HoleHead::Countersink(Cone {
            diameter: Some(positive("HoleCutDiameter", *diameter)),
            depth: None,
            angle: Some(interior("HoleCutCountersinkAngle", *angle)),
        })),
        HoleKind::Counterdrill {
            diameters,
            depth,
            angle,
        } if diameters.entry_diameter().is_none() => Some(HoleHead::Counterdrill {
            diameter: Some(positive("HoleCutDiameter", diameters.diameter())),
            depth: Some(positive("HoleCutDepth", *depth)),
            angle: Some(interior("HoleCutCountersinkAngle", *angle)),
        }),
        _ => return None,
    };
    let bottom = bottom.map(|bottom| match bottom {
        HoleBottom::Flat => Bottom::Flat,
        HoleBottom::Angled {
            included_angle,
            depth_to_tip,
        } => Bottom::DrillPoint {
            angle: Some(interior("DrillPointAngle", included_angle)),
            depth_to: Some(if depth_to_tip {
                DepthTo::Tip
            } else {
                DepthTo::Shoulder
            }),
        },
    });
    let mut native_options = BTreeMap::new();
    let taper = taper_angle.and_then(|angle| {
        let slope = SlopeAngle::new(std::f64::consts::FRAC_PI_2 - angle.get())?;
        let source = Angle::new(angle.get())?;
        native_options.insert(
            cadmpeg_ir::codec_name!("fcstd:TaperedAngle"),
            NativeOption::Angle(dimension(
                &feature.id,
                parameters,
                "TaperedAngle",
                source,
                source.get(),
            )),
        );
        dropped.push("hole taper parameter relationship");
        Some(Dimension::Literal(slope))
    });
    let (standard, thread) = match specification.as_deref() {
        None => (None, None),
        Some(HoleSpecification::Clearance {
            standard,
            designation,
            fit,
            modeled,
            cosmetic,
            hand,
            depth,
            clearance,
        }) => {
            native_options.insert(
                cadmpeg_ir::codec_name!("fcstd:ModelThread"),
                NativeOption::Bool(flag(&feature.id, parameters, "ModelThread", *modeled)),
            );
            native_options.insert(
                cadmpeg_ir::codec_name!("fcstd:CosmeticThread"),
                NativeOption::Bool(flag(&feature.id, parameters, "CosmeticThread", *cosmetic)),
            );
            if let Some(clearance) = clearance {
                native_options.insert(
                    cadmpeg_ir::codec_name!("fcstd:CustomThreadClearance"),
                    NativeOption::Length(dimension(
                        &feature.id,
                        parameters,
                        "CustomThreadClearance",
                        *clearance,
                        clearance.get(),
                    )),
                );
            }
            let hand_code = match hand {
                ThreadHand::Right => 0,
                ThreadHand::Left => 1,
            };
            native_options.insert(
                cadmpeg_ir::codec_name!("fcstd:ThreadDirection"),
                NativeOption::Integer(Dimension::Literal(hand_code)),
            );
            let depth_code = match depth {
                HoleThreadDepth::HoleDepth => 0,
                HoleThreadDepth::Blind { depth } => {
                    native_options.insert(
                        cadmpeg_ir::codec_name!("fcstd:ThreadDepth"),
                        NativeOption::Length(dimension(
                            &feature.id,
                            parameters,
                            "ThreadDepth",
                            Length::from(*depth),
                            depth.get(),
                        )),
                    );
                    1
                }
                HoleThreadDepth::TappedStandard => 2,
            };
            native_options.insert(
                cadmpeg_ir::codec_name!("fcstd:ThreadDepthType"),
                NativeOption::Integer(Dimension::Literal(depth_code)),
            );
            (
                Some(StandardSize {
                    standard: standard.clone(),
                    kind: None,
                    size: hole_label(
                        designation.as_deref(),
                        cadmpeg_ir::codec_name!("fcstd:ThreadSize"),
                        &mut native_options,
                    )
                    .map(Dimension::Literal),
                    class: hole_label(
                        fit.as_deref(),
                        cadmpeg_ir::codec_name!("fcstd:ThreadFit"),
                        &mut native_options,
                    ),
                }),
                None,
            )
        }
        Some(HoleSpecification::Threaded {
            standard,
            designation,
            class,
            modeled,
            cosmetic,
            pitch,
            major_diameter,
            hand,
            depth,
            clearance,
        }) => {
            native_options.insert(
                cadmpeg_ir::codec_name!("fcstd:CosmeticThread"),
                NativeOption::Bool(flag(&feature.id, parameters, "CosmeticThread", *cosmetic)),
            );
            if let Some(clearance) = clearance {
                native_options.insert(
                    cadmpeg_ir::codec_name!("fcstd:CustomThreadClearance"),
                    NativeOption::Length(dimension(
                        &feature.id,
                        parameters,
                        "CustomThreadClearance",
                        *clearance,
                        clearance.get(),
                    )),
                );
            }
            let size = StandardSize {
                standard: standard.clone(),
                kind: None,
                size: hole_label(
                    designation.as_deref(),
                    cadmpeg_ir::codec_name!("fcstd:ThreadSize"),
                    &mut native_options,
                )
                .map(Dimension::Literal),
                class: hole_label(
                    class.as_deref(),
                    cadmpeg_ir::codec_name!("fcstd:ThreadClass"),
                    &mut native_options,
                ),
            };
            let length = match depth {
                HoleThreadDepth::HoleDepth => ThreadLength::Full,
                HoleThreadDepth::Blind { depth } => {
                    ThreadLength::Blind(positive("ThreadDepth", *depth))
                }
                HoleThreadDepth::TappedStandard => ThreadLength::Standard,
            };
            (
                None,
                Some(ThreadSpec {
                    standard: Some(size),
                    major_diameter: major_diameter.map(|v| positive("ThreadDiameter", v)),
                    minor_diameter: None,
                    pitch_diameter: None,
                    pitch: pitch.map(|v| positive("ThreadPitch", v)),
                    hand: Some(match hand {
                        ThreadHand::Right => Hand::Right,
                        ThreadHand::Left => Hand::Left,
                    }),
                    length: Some(length),
                    modeled: Some(flag(&feature.id, parameters, "ModelThread", *modeled)),
                }),
            )
        }
    };
    if let Some(allow) = allow_multi_profile_faces {
        native_options.insert(
            cadmpeg_ir::codec_name!("fcstd:AllowMultiFace"),
            NativeOption::Bool(flag(&feature.id, parameters, "AllowMultiFace", *allow)),
        );
    }
    let extent = extent
        .as_ref()
        .and_then(|limit| linear(limit, feature, parameters, "Depth", &anchor, &mut dropped));
    let direction = direction.and_then(|direction| {
        let resolved = UnitVector3::normalized_nonzero(direction.into())?;
        let owner = feature.native_ref.as_deref()?;
        let property = context.source.property(owner, "Reversed");
        let reversed = property
            .and_then(|p| p.values().iter().find(|v| v.tag == "Bool"))
            .and_then(|v| v.attributes.get("value"))
            .is_some_and(|v| v == "true" || v == "1");
        Some(Construction::<kinds::Direction> {
            inputs: vec![ConstructionInput {
                role: Some(InputRole {
                    subject: Subject::Whole,
                    relation: Relation::Perpendicular,
                }),
                reference: Some(InputReference::Picks(points)),
                value: None,
                reversed: None,
            }],
            after: if reversed {
                Vec::new()
            } else {
                vec![PostStep::Flip(Dimension::Literal(true))]
            },
            solution: None,
            mode: None,
            resolved: Some(resolved),
            resolved_in: BTreeMap::new(),
        })
    });
    for item in dropped {
        losses.push(FreecadLossCode::FeatureOperandNotTransferred.note(format!(
            "{}: {item} has no complete design projection",
            feature.id
        )));
    }
    Some(FeatureOperation::Hole(Box::new(Hole {
        positions,
        start: None,
        direction,
        shape: Shape::Bore(Bore {
            diameter: shape.diameter().map(|v| positive("Diameter", v)),
            head,
            taper,
            bottom,
            near_chamfer: None,
            neck_chamfer: None,
            far_chamfer: None,
        }),
        extent,
        standard,
        thread,
        targets: super::targets(&anchor),
        series: Vec::new(),
        native_options,
        source_settings: BTreeMap::new(),
    })))
}
