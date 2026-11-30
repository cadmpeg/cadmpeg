// SPDX-License-Identifier: Apache-2.0
//! Extrude and hole projection.

use crate::classification::{classify, native_object_class, FeatureClass, NativeClassKind};
use crate::records::Feature;
use cadmpeg_ir::features::extents::{ExtrudeExtent, ExtrudeSide, LinearTermination};
use cadmpeg_ir::features::holes::{CounterdrillDiameters, HoleBottom, HoleConstruction, HoleKind};
use cadmpeg_ir::features::operation_settings::BooleanOp;
use cadmpeg_ir::features::profiles::{PlanarProfileRef, ProfileRef};
use cadmpeg_ir::features::selections::{FaceSelection, VertexSelection};
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
use cadmpeg_ir::scalar::{InteriorAngle, NonZeroLength, PositiveLength};
use std::collections::HashMap;

use crate::history::classify::{extrude_feature_op, is_legacy_history_extrusion, source_depth};
use crate::history::literals::{
    parse_angle_rad, parse_boolean_op, parse_bounded_angle_rad, parse_point3_mm,
    parse_positive_dimension_length_mm, parse_positive_length_mm, parse_vector3, valid_direction,
};
use crate::resolved_features::hole_profile::{
    hole_sketch_construction, HoleHead, HoleProfile, HoleTip,
};

pub(super) fn project_extrude(
    feature: &Feature,
    native_by_source: &HashMap<String, &str>,
    features_by_source: &HashMap<crate::records::FeatureSource, &Feature>,
) -> Option<FeatureDefinition> {
    let source_depth = source_depth(feature);
    let legacy_history_extrusion = is_legacy_history_extrusion(feature);
    let implicit_modern_blind =
        feature.input_class.as_deref() == Some("moExtrusion_c") && source_depth.is_some();
    let legacy_history_join = legacy_history_extrusion
        && feature.source_id.is_some_and(|source| {
            let source = source.value().map_or(-1i64, i64::from);
            features_by_source
                .iter()
                .any(|(candidate_source, candidate)| {
                    let candidate_source = candidate_source.value().map_or(-1i64, i64::from);
                    candidate_source < source
                        && classify(candidate) == Some(FeatureClass::Sketch)
                        && candidate.input_class.as_deref() != Some("moOriginProfileFeature_c")
                })
        });
    let op = feature
        .properties
        .get("Operation")
        .and_then(|value| parse_boolean_op(value))
        .or_else(|| extrude_feature_op(feature))
        .or_else(|| legacy_history_join.then_some(BooleanOp::Join))
        .unwrap_or(BooleanOp::Unresolved);
    let sole_length = || {
        crate::history::literals::sole_length_parameter(&feature.parameters)
            .map(|(_, length)| length)
    };
    let legacy_length = || {
        source_depth
            .and_then(|name| feature.parameters.get(name))
            .and_then(|value| {
                parse_positive_length_mm(value)
                    .or_else(|| parse_positive_dimension_length_mm(value))
            })
    };
    let length = |name| {
        feature
            .parameters
            .get(name)
            .and_then(|value| parse_positive_length_mm(value))
            .or_else(|| {
                let native = match name {
                    "Depth" => "D1",
                    "Depth2" => "D2",
                    _ => return None,
                };
                feature
                    .parameters
                    .get(native)
                    .and_then(|value| parse_positive_dimension_length_mm(value))
            })
    };
    let draft = match feature.parameters.get("Draft") {
        Some(value) => {
            let angle = parse_angle_rad(value)
                .and_then(|angle| cadmpeg_ir::scalar::SlopeAngle::try_from(angle).ok())?;
            Some(angle)
        }
        None => None,
    };
    let one_sided = |termination| ExtrudeExtent::OneSided {
        side: ExtrudeSide { termination, draft },
    };
    let extent = match feature.properties.get("EndCondition").map(String::as_str) {
        None if !feature.parameters.contains_key("Depth")
            && !feature.parameters.contains_key("D1")
            && !legacy_history_extrusion
            && !implicit_modern_blind =>
        {
            one_sided(LinearTermination::Unresolved {})
        }
        None | Some("Blind") => match length("Depth")
            .or_else(|| legacy_history_extrusion.then(legacy_length).flatten())
            .or_else(sole_length)
        {
            Some(length) => one_sided(LinearTermination::Blind {
                length: NonZeroLength::from(length),
            }),
            None => one_sided(LinearTermination::Unresolved {}),
        },
        Some("Symmetric") => match length("Depth").or_else(sole_length) {
            Some(length) => ExtrudeExtent::Symmetric {
                side: ExtrudeSide {
                    termination: LinearTermination::Blind {
                        length: NonZeroLength::from(length),
                    },
                    draft,
                },
            },
            None => one_sided(LinearTermination::Unresolved {}),
        },
        Some("TwoSided") => {
            let (Some(first), Some(second)) = (length("Depth"), length("Depth2")) else {
                return None;
            };
            ExtrudeExtent::TwoSided {
                first: ExtrudeSide {
                    termination: LinearTermination::Blind {
                        length: NonZeroLength::from(first),
                    },
                    draft,
                },
                second: ExtrudeSide {
                    termination: LinearTermination::Blind {
                        length: NonZeroLength::from(second),
                    },
                    draft: None,
                },
            }
        }
        Some("ThroughAll") => one_sided(LinearTermination::ThroughAll {}),
        Some("ThroughAllBoth") => ExtrudeExtent::TwoSided {
            first: ExtrudeSide {
                termination: LinearTermination::ThroughAll {},
                draft,
            },
            second: ExtrudeSide {
                termination: LinearTermination::ThroughAll {},
                draft: None,
            },
        },
        Some("ThroughNext") => one_sided(LinearTermination::ThroughNext {}),
        Some("ToFace") => {
            let face = feature.properties.get("Face")?;
            one_sided(LinearTermination::ToFace {
                face: FaceSelection::Native(face.to_owned()),
                offset: None,
            })
        }
        Some("ToVertex") => {
            let vertex = feature.properties.get("Vertex")?;
            one_sided(LinearTermination::ToVertex {
                vertex: VertexSelection::native(vertex.to_owned())
                    .unwrap_or(VertexSelection::Unresolved),
            })
        }
        Some("OffsetFromFace") => match length("Depth").or_else(sole_length) {
            Some(offset) => {
                let face = feature.properties.get("Face")?;
                one_sided(LinearTermination::OffsetFromFace {
                    face: FaceSelection::Native(face.to_owned()),
                    offset,
                })
            }
            None => one_sided(LinearTermination::Unresolved {}),
        },
        Some(_) => one_sided(LinearTermination::Unresolved {}),
    };
    let extent = explicit_second_termination(
        extent,
        feature.properties.get("EndCondition2").map(String::as_str),
        length("Depth2"),
    )?;
    let direction = match feature.properties.get("Direction") {
        Some(value) => {
            let vector = parse_vector3(value)
                .and_then(cadmpeg_ir::features::geometry::FeatureDirection3::new)?;
            cadmpeg_ir::features::extents::ExtrudeDirection::Explicit {
                vector,
                source: None,
            }
        }
        // The end-spec reversal flag is the travel of a one-sided extrusion
        // that adds material (sldprt.md §2). A cut keeps the normal, as the
        // flag does not give its side, and a two-direction extrusion keeps it
        // until its end caps confirm the reversal
        // (`extrude_direction::retain_contradicted_directions`). An operation
        // that binds later settles in `extrude_direction::settle_reversal`.
        None if crate::history::extrude_direction::reversal_flag(&feature.properties)
            && !matches!(op, BooleanOp::Cut | BooleanOp::Intersect)
            && matches!(extent, ExtrudeExtent::OneSided { .. }) =>
        {
            cadmpeg_ir::features::extents::ExtrudeDirection::ReversedProfileNormal {}
        }
        None => cadmpeg_ir::features::extents::ExtrudeDirection::ProfileNormal {},
    };
    if matches!(direction, cadmpeg_ir::features::extents::ExtrudeDirection::Explicit { vector, .. } if !valid_direction(vector.get()))
    {
        return None;
    }
    let profile = if let Some(source) = feature.properties.get("Profile") {
        ProfileRef::Planar(PlanarProfileRef::Native(
            (native_by_source
                .get(source.as_str())
                .copied()
                .unwrap_or(source.as_str()))
            .to_owned(),
        ))
    } else if let Some(children) = feature.properties.get("DissectableChildren") {
        let mut profiles = children
            .split(',')
            .map(str::trim)
            .filter(|source| !source.is_empty());
        let sole = profiles.next().filter(|_| profiles.next().is_none());
        match sole {
            Some(profile) => ProfileRef::Planar(PlanarProfileRef::Native(
                (native_by_source.get(profile).copied().unwrap_or(profile)).to_owned(),
            )),
            None => ProfileRef::Planar(PlanarProfileRef::Unresolved(feature.id.clone())),
        }
    } else {
        ProfileRef::Planar(PlanarProfileRef::Unresolved(feature.id.clone()))
    };
    Some(FeatureDefinition::Operation(FeatureOperation::Extrude {
        profile,
        direction,
        start: crate::resolved_features::extrusion_start::extrude_start(&feature.properties),
        extent,
        op,
        solid: Some(!matches!(
            feature.input_class.as_deref().map(native_object_class),
            Some(NativeClassKind::SurfaceExtrusion)
        )),
        face_maker: None,
        inner_wire_taper: None,
        length_along_profile_normal: None,
        allow_multi_profile_faces: None,
    }))
}

pub(super) fn project_hole(
    feature: &Feature,
    features_by_source: &HashMap<crate::records::FeatureSource, &Feature>,
    history_features: &[Feature],
) -> Option<FeatureDefinition> {
    let (shape, profile) = hole_shape_and_profile(feature, features_by_source, history_features)?;
    let extent = match feature.properties.get("EndCondition").map(String::as_str) {
        None | Some("Blind")
            if profile
                .as_ref()
                .is_some_and(|profile| profile.depth.is_none()) =>
        {
            Some(LinearTermination::ThroughAll {})
        }
        None | Some("Blind") => feature
            .parameters
            .get("Depth")
            .and_then(|value| parse_positive_length_mm(value))
            .or_else(|| profile.and_then(|profile| profile.depth))
            .map(|length| LinearTermination::Blind {
                length: NonZeroLength::from(length),
            }),
        Some("ThroughAll") => Some(LinearTermination::ThroughAll {}),
        Some(_) => None,
    };
    Some(FeatureDefinition::Operation(FeatureOperation::Hole {
        profile: None,
        profile_filter: None,
        face: feature
            .properties
            .get("Face")
            .cloned()
            .map(FaceSelection::Native),
        direction: None,
        placements: feature
            .properties
            .get("Position")
            .and_then(|value| parse_point3_mm(value))
            .zip(
                feature
                    .properties
                    .get("Direction")
                    .and_then(|value| parse_vector3(value))
                    .filter(|direction| valid_direction(*direction)),
            )
            .and_then(|(position, direction)| {
                Some(vec![cadmpeg_ir::features::holes::HolePlacement::Directed {
                    position,
                    direction: cadmpeg_ir::features::geometry::FeatureDirection3::new(direction)?,
                }])
            }),
        shape,
        extent,
        bottom: profile.as_ref().and_then(hole_bottom),
        taper_angle: profile.as_ref().and_then(hole_taper),
        allow_multi_profile_faces: None,
    }))
}
fn hole_shape_and_profile(
    feature: &Feature,
    features_by_source: &HashMap<crate::records::FeatureSource, &Feature>,
    history_features: &[Feature],
) -> Option<(cadmpeg_ir::features::holes::HoleShape, Option<HoleProfile>)> {
    let profile = hole_profile_construction(feature, features_by_source, history_features);
    let diameter = feature
        .parameters
        .get("Diameter")
        .and_then(|value| parse_positive_length_mm(value))
        .or_else(|| profile.as_ref().map(|profile| profile.diameter));
    let has_counterbore = feature.parameters.contains_key("CounterboreDiameter")
        || feature.parameters.contains_key("CounterboreDepth");
    let has_countersink = feature.parameters.contains_key("CountersinkDiameter")
        || feature.parameters.contains_key("CountersinkAngle");
    let counterbore_diameter = feature
        .parameters
        .get("CounterboreDiameter")
        .and_then(|value| parse_positive_length_mm(value));
    let counterbore_depth = feature
        .parameters
        .get("CounterboreDepth")
        .and_then(|value| parse_positive_length_mm(value));
    let countersink_diameter = feature
        .parameters
        .get("CountersinkDiameter")
        .and_then(|value| parse_positive_length_mm(value));
    let countersink_angle = feature
        .parameters
        .get("CountersinkAngle")
        .and_then(|value| parse_bounded_angle_rad(value));
    let drill_point_angle = feature
        .parameters
        .get("DrillPointAngle")
        .and_then(|value| parse_bounded_angle_rad(value));
    let thread = feature
        .parameters
        .get("ThreadMajorDiameter")
        .and_then(|value| parse_positive_length_mm(value))
        .zip(
            feature
                .parameters
                .get("ThreadDepth")
                .and_then(|value| parse_positive_length_mm(value)),
        )
        .zip(drill_point_angle)
        .map(|((major_diameter, thread_depth), drill_point_angle)| {
            HoleConstruction::NativeThread {
                major_diameter,
                thread_depth,
                pitch: feature
                    .parameters
                    .get("ThreadPitch")
                    .and_then(|value| parse_positive_length_mm(value)),
                drill_point_angle,
            }
        });
    let construction = if has_counterbore && has_countersink {
        hole_form(HoleKind::Unresolved(None))
    } else if has_counterbore {
        match (counterbore_diameter, counterbore_depth) {
            (Some(diameter), Some(depth)) => hole_form(drill_point_angle.map_or(
                HoleKind::Counterbore { diameter, depth },
                |drill_point_angle| HoleKind::CounterboreDrilled {
                    diameter,
                    depth,
                    drill_point_angle,
                },
            )),
            (Some(diameter), None) => hole_form(HoleKind::PartialCounterbore(
                cadmpeg_ir::features::holes::PartialPair::First(diameter),
            )),
            (None, Some(depth)) => hole_form(HoleKind::PartialCounterbore(
                cadmpeg_ir::features::holes::PartialPair::Second(depth),
            )),
            (None, None) => hole_form(HoleKind::Unresolved(Some(
                cadmpeg_ir::features::holes::HoleForm::Counterbore,
            ))),
        }
    } else if has_countersink {
        match (countersink_diameter, countersink_angle) {
            (Some(diameter), Some(angle)) => hole_form(HoleKind::Countersink { diameter, angle }),
            (Some(diameter), None) => hole_form(HoleKind::PartialCountersink(
                cadmpeg_ir::features::holes::PartialPair::First(diameter),
            )),
            (None, Some(angle)) => hole_form(HoleKind::PartialCountersink(
                cadmpeg_ir::features::holes::PartialPair::Second(angle),
            )),
            (None, None) => hole_form(HoleKind::Unresolved(Some(
                cadmpeg_ir::features::holes::HoleForm::Countersink,
            ))),
        }
    } else if let Some(thread) = thread {
        thread
    } else if let Some(drill_point_angle) = drill_point_angle {
        hole_form(HoleKind::SimpleDrilled { drill_point_angle })
    } else {
        match &profile {
            Some(profile) => hole_construction(profile),
            None => hole_form(HoleKind::Simple),
        }
    };
    let Ok(shape) = cadmpeg_ir::features::holes::HoleShape::new(
        construction,
        profile
            .and_then(|profile| profile.exit)
            .map(|(diameter, angle)| HoleKind::Countersink { diameter, angle }),
        diameter,
    ) else {
        return None;
    };
    Some((shape, profile))
}

pub(crate) fn threaded_hole_major_diameter(
    feature: &Feature,
    features_by_source: &HashMap<crate::records::FeatureSource, &Feature>,
    history_features: &[Feature],
) -> Option<f64> {
    if classify(feature) != Some(FeatureClass::Hole) {
        return None;
    }
    let (shape, _) = hole_shape_and_profile(feature, features_by_source, history_features)?;
    let HoleConstruction::NativeThread { major_diameter, .. } = shape.construction() else {
        return None;
    };
    Some(major_diameter.get())
}

fn hole_form(kind: HoleKind) -> HoleConstruction {
    HoleConstruction::Form {
        kind,
        specification: None,
    }
}

/// The v10 form of `profile`.
pub(crate) fn hole_kind(profile: &HoleProfile) -> HoleKind {
    match (profile.head, profile.tip) {
        (HoleHead::Plain, Some(HoleTip::Point(drill_point_angle))) => {
            HoleKind::SimpleDrilled { drill_point_angle }
        }
        (HoleHead::Plain, _) => HoleKind::Simple,
        (HoleHead::Counterbore { diameter, depth }, Some(HoleTip::Point(drill_point_angle))) => {
            HoleKind::CounterboreDrilled {
                diameter,
                depth,
                drill_point_angle,
            }
        }
        (HoleHead::Counterbore { diameter, depth }, _) => HoleKind::Counterbore { diameter, depth },
        (HoleHead::Countersink { diameter, angle }, _) => HoleKind::Countersink { diameter, angle },
        (
            HoleHead::Counterdrill {
                diameter,
                depth,
                entry_diameter,
                angle,
            },
            _,
        ) => CounterdrillDiameters::new(diameter, Some(entry_diameter)).map_or(
            HoleKind::Unresolved(None),
            |diameters| HoleKind::Counterdrill {
                diameters,
                depth,
                angle,
            },
        ),
    }
}

/// The v10 extent of `profile`.
pub(crate) fn hole_extent(profile: &HoleProfile) -> LinearTermination {
    profile
        .depth
        .map_or(LinearTermination::ThroughAll {}, |depth| {
            LinearTermination::Blind {
                length: NonZeroLength::from(depth),
            }
        })
}

/// The v10 bottom of `profile`.
pub(crate) fn hole_bottom(profile: &HoleProfile) -> Option<HoleBottom> {
    Some(match profile.tip? {
        HoleTip::Flat => HoleBottom::Flat,
        HoleTip::Point(included_angle) => HoleBottom::Angled {
            included_angle,
            depth_to_tip: false,
        },
    })
}

/// The included angle of the wall of `profile`.
pub(crate) fn hole_taper(profile: &HoleProfile) -> Option<InteriorAngle> {
    InteriorAngle::new(2.0 * profile.taper?.get().abs())
}

fn hole_construction(profile: &HoleProfile) -> HoleConstruction {
    match (profile.thread, profile.tip) {
        (Some((major_diameter, thread_depth)), Some(HoleTip::Point(drill_point_angle))) => {
            HoleConstruction::NativeThread {
                major_diameter,
                thread_depth,
                pitch: None,
                drill_point_angle,
            }
        }
        _ => hole_form(hole_kind(profile)),
    }
}

fn hole_profile_construction(
    feature: &Feature,
    features_by_source: &HashMap<crate::records::FeatureSource, &Feature>,
    history_features: &[Feature],
) -> Option<HoleProfile> {
    let children = feature.properties.get("DissectableChildren")?;
    let constructions = children
        .split(',')
        .map(str::trim)
        .filter(|source| !source.is_empty())
        .filter_map(|source| {
            crate::records::FeatureSource::try_from(source)
                .ok()
                .and_then(|source| features_by_source.get(&source).copied())
                .or_else(|| {
                    let mut profiles = history_features
                        .iter()
                        .filter(|candidate| candidate.id == source);
                    let profile = profiles.next()?;
                    profiles.next().is_none().then_some(profile)
                })
        })
        .filter(|profile| classify(profile) == Some(FeatureClass::Sketch));
    let mut sole = None;
    for profile in constructions {
        let Some(construction) = hole_sketch_construction(profile) else {
            continue;
        };
        if sole.is_some() {
            return None;
        }
        sole = Some(construction);
    }
    sole
}

/// Adds the second side of an enabled second direction. A blind second side
/// without its own depth stays unresolved.
fn explicit_second_termination(
    extent: ExtrudeExtent,
    second_condition: Option<&str>,
    second_length: Option<PositiveLength>,
) -> Option<ExtrudeExtent> {
    let second = |termination| ExtrudeSide {
        termination,
        draft: None,
    };
    match (second_condition, extent) {
        (None, extent) => Some(extent),
        (Some("ThroughAll"), ExtrudeExtent::OneSided { side }) => Some(ExtrudeExtent::TwoSided {
            first: side,
            second: second(LinearTermination::ThroughAll {}),
        }),
        (Some("Blind"), ExtrudeExtent::OneSided { side }) => Some(ExtrudeExtent::TwoSided {
            first: side,
            second: second(
                second_length.map_or(LinearTermination::Unresolved {}, |length| {
                    LinearTermination::Blind {
                        length: NonZeroLength::from(length),
                    }
                }),
            ),
        }),
        (Some("Unresolved"), ExtrudeExtent::OneSided { side }) => Some(ExtrudeExtent::TwoSided {
            first: side,
            second: second(LinearTermination::Unresolved {}),
        }),
        (
            Some("ThroughAll"),
            extent @ ExtrudeExtent::TwoSided {
                second:
                    ExtrudeSide {
                        termination: LinearTermination::ThroughAll {},
                        ..
                    },
                ..
            },
        ) => Some(extent),
        (Some(_), _) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_core::serde_erase::json;

    fn feature(second: Option<&str>) -> Feature {
        let mut feature: Feature = json::from_value(cadmpeg_core::json!({
            "id":"feature", "parent":"history", "ordinal":0,
            "name":"Extrude", "kind":"Extrude", "xml_tag":"Extrusion",
            "input_class":"moExtrusion_c", "parameters":{"Depth":"10mm", "Draft":"1deg"},
            "properties":{"EndCondition":"Blind"}
        }))
        .unwrap();
        if let Some(second) = second {
            feature.properties.insert(
                cadmpeg_core::nonblank_literal!("EndCondition2"),
                second.into(),
            );
        }
        feature
    }

    #[test]
    fn explicit_through_all_second_preserves_the_first_side_and_draft() {
        let absent = project_extrude(&feature(None), &HashMap::new(), &HashMap::new()).unwrap();
        let FeatureDefinition::Operation(FeatureOperation::Extrude {
            extent: ExtrudeExtent::OneSided { side: first },
            ..
        }) = absent
        else {
            panic!("ordinary one-sided extent")
        };
        assert!(first.draft.is_some());
        let projected = project_extrude(
            &feature(Some("ThroughAll")),
            &HashMap::new(),
            &HashMap::new(),
        )
        .unwrap();
        let FeatureDefinition::Operation(FeatureOperation::Extrude {
            extent:
                ExtrudeExtent::TwoSided {
                    first: actual,
                    second,
                },
            ..
        }) = projected
        else {
            panic!("explicit second side retained");
        };
        assert_eq!(actual, first);
        assert!(matches!(
            second.termination,
            LinearTermination::ThroughAll {}
        ));
        assert!(second.draft.is_none());
    }

    #[test]
    fn explicit_unsupported_second_does_not_fall_back_to_one_sided() {
        for second in ["Unknown", "ToFace", ""] {
            assert!(
                project_extrude(&feature(Some(second)), &HashMap::new(), &HashMap::new()).is_none()
            );
        }
    }

    fn two_sided(feature: &Feature) -> (ExtrudeSide, ExtrudeSide) {
        let Some(FeatureDefinition::Operation(FeatureOperation::Extrude {
            extent: ExtrudeExtent::TwoSided { first, second },
            ..
        })) = project_extrude(feature, &HashMap::new(), &HashMap::new())
        else {
            panic!("two-sided extent");
        };
        (first, second)
    }

    #[test]
    fn blind_second_direction_takes_its_own_depth() {
        let mut native = feature(Some("Blind"));
        native.parameters.clear();
        for (name, value) in [("D1", "0.5mm"), ("D2", "0.75mm")] {
            native.parameters.insert(
                cadmpeg_core::text::NonBlankString::new(name.to_owned()).unwrap(),
                value.to_owned(),
            );
        }
        let (first, second) = two_sided(&native);
        let blind = |mm| LinearTermination::Blind {
            length: NonZeroLength::from(PositiveLength::new(mm).unwrap()),
        };
        assert_eq!(first.termination, blind(0.5));
        assert_eq!(second.termination, blind(0.75));
    }

    #[test]
    fn blind_second_direction_without_its_depth_stays_unresolved() {
        let (first, second) = two_sided(&feature(Some("Blind")));
        assert!(matches!(first.termination, LinearTermination::Blind { .. }));
        assert!(first.draft.is_some());
        assert!(matches!(
            second.termination,
            LinearTermination::Unresolved {}
        ));
        let (_, second) = two_sided(&feature(Some("Unresolved")));
        assert!(matches!(
            second.termination,
            LinearTermination::Unresolved {}
        ));
    }

    #[test]
    fn explicit_second_requires_compatible_existing_extent() {
        let first = ExtrudeSide {
            termination: LinearTermination::ThroughAll {},
            draft: None,
        };
        let both = ExtrudeExtent::TwoSided {
            first: first.clone(),
            second: first.clone(),
        };
        assert_eq!(
            explicit_second_termination(both.clone(), Some("ThroughAll"), None),
            Some(both)
        );
        assert!(explicit_second_termination(
            ExtrudeExtent::Symmetric {
                side: first.clone()
            },
            Some("ThroughAll"),
            None
        )
        .is_none());
        let blind = ExtrudeSide {
            termination: LinearTermination::Blind {
                length: NonZeroLength::from(PositiveLength::new(2.0).unwrap()),
            },
            draft: None,
        };
        assert!(explicit_second_termination(
            ExtrudeExtent::TwoSided {
                first,
                second: blind
            },
            Some("ThroughAll"),
            None
        )
        .is_none());
    }
}
