// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::test_support::origin_plane_sketch;

#[test]
fn native_revolve_losses_identify_the_unresolved_form() {
    for (reason, code, detail) in [
        (
            NativeReason::Slot(16),
            "feature.revolve-operands-native",
            "slot 16",
        ),
        (
            NativeReason::Extent(7),
            "feature.revolve-extent-native",
            "extent value 7",
        ),
        (
            NativeReason::Direction(1),
            "feature.revolve-direction-native",
            "direction value 1",
        ),
    ] {
        let note = reason.note();
        assert_eq!(note.code.local_code(), code);
        assert!(note.message.contains(detail));
    }
}

fn dimension(bytes: &[u8]) -> Result<DimensionPayload, CodecError> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, source) = DecodeContext::from_root_bytes(
        bytes,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("dimension context");
    parse_dimension(&ctx, source)
}

#[test]
fn dimension_records_require_the_complete_frame_and_preserve_the_parameter() {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&37u16.to_le_bytes());
    bytes.extend_from_slice(&0x3000_0002u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.push(7);
    bytes.extend_from_slice(&19u32.to_le_bytes());
    bytes.extend_from_slice(&0x8000_0043u32.to_le_bytes());
    let parsed = dimension(&bytes).expect("dimension");
    assert_eq!(parsed.header_id, 37);
    assert_eq!(parsed.annotation.into_inner(), [7, 19, 0, 0, 0]);
    assert_eq!(parsed.parameter.index(), 67);
    assert_eq!(parsed.item_count, 0);
    assert!(parsed.items.into_inner().is_empty());
    for end in 0..bytes.len() {
        assert!(dimension(&bytes[..end]).is_err());
    }
    bytes.push(0);
    assert!(dimension(&bytes).is_err());
}

#[test]
fn dimension_item_counts_are_bounded_before_allocation() {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&37u16.to_le_bytes());
    bytes.extend_from_slice(&0x3000_0002u32.to_le_bytes());
    let count_position = bytes.len();
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&0x8000_000bu32.to_le_bytes());
    bytes.push(0);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&0x8000_0043u32.to_le_bytes());
    let parsed = dimension(&bytes).expect("dimension annotation list");
    assert_eq!(parsed.item_count, 1);
    assert_eq!(parsed.items.into_inner(), 0x8000_000bu32.to_le_bytes());
    assert_eq!(parsed.parameter.index(), 67);
    bytes[count_position..count_position + std::mem::size_of::<u32>()]
        .copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(dimension(&bytes).is_err());
}

#[test]
fn dimension_annotation_data_precedes_the_parameter_tail() {
    for data_len in [24, 128] {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&37u16.to_le_bytes());
        bytes.extend_from_slice(&0x3000_0002u32.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.resize(bytes.len() + data_len, 0x5a);
        bytes.extend_from_slice(&[7, 19, 0, 0, 0]);
        bytes.extend_from_slice(&0x8000_0043u32.to_le_bytes());
        let parsed = dimension(&bytes).expect("annotation frame");
        assert_eq!(parsed.item_count, 1);
        let items = parsed.items.into_inner();
        assert_eq!(items.len(), data_len);
        assert!(items.iter().all(|byte| *byte == 0x5a));
        assert_eq!(parsed.annotation.into_inner(), [7, 19, 0, 0, 0]);
        assert_eq!(parsed.parameter.index(), 67);
    }
}

mod axis_side {
    use super::*;
    use crate::sketch::read::CurveUse;
    use crate::sketch::read::ReadCurve;
    use crate::test_support::read_entity;
    use cadmpeg_core::json;
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_ir::design::ids::SketchId;
    use cadmpeg_ir::design::ops::sketch::PlanarCurve;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::units::FinitePoint2;

    fn sketch(profiles: Vec<Vec<CurveUse>>) -> ReadSketch {
        ReadSketch {
            profiles,
            ..origin_plane_sketch(
                SketchId::mint("inventor:test:sketch#1").expect("sketch"),
                "inventor:test:feature#sketch",
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(-1.0, 0.0, 0.0),
            )
        }
    }

    fn entity(index: usize, geometry: PlanarCurve) -> ReadEntity {
        read_entity(
            format!("inventor:test:entity#{index}"),
            SketchId::mint("inventor:test:sketch#1").expect("sketch"),
            ReadCurve::geometric(geometry),
        )
    }

    fn point(u: f64, v: f64) -> FinitePoint2 {
        FinitePoint2::new(Point2::new(u, v)).expect("point")
    }

    /// A square loop in the plane whose u axis is -X and whose v axis is +Z,
    /// with u in `[left, 4]` and v in `[0, 5]`.
    fn square(left: f64) -> (ReadSketch, Vec<ReadEntity>) {
        let corners = [[left, 0.0], [4.0, 0.0], [4.0, 5.0], [left, 5.0]];
        let entities = (0..4)
            .map(|index| {
                let (start, end) = (corners[index], corners[(index + 1) % 4]);
                entity(
                    index,
                    PlanarCurve::Line {
                        start: point(start[0], start[1]),
                        end: point(end[0], end[1]),
                    },
                )
            })
            .collect::<Vec<_>>();
        let chain = entities
            .iter()
            .map(|entity| CurveUse {
                entity: entity.id.clone(),
                reversed: false,
            })
            .collect();
        (sketch(vec![chain]), entities)
    }

    fn axis(origin: [f64; 3], direction: [f64; 3]) -> Axis {
        Axis {
            origin: json::from_value(json!({"x": origin[0], "y": origin[1], "z": origin[2]}))
                .expect("origin"),
            direction: json::from_value(
                json!({"x": direction[0], "y": direction[1], "z": direction[2]}),
            )
            .expect("direction"),
        }
    }

    /// The whole-loop region over the curves of `entities`. The arena index
    /// names no loop of the sketch, as for a loop that the read appends.
    fn profile(entities: &[ReadEntity]) -> ProfileRead {
        ProfileRead::Regions {
            sketch: cadmpeg_ir::design::ids::SketchId::mint("inventor:test:sketch#1")
                .expect("sketch id"),
            regions: vec![RegionRead::Loops {
                outer: entities.iter().map(|entity| entity.id.clone()).collect(),
                holes: Vec::new(),
            }],
        }
    }

    fn verdict(left: f64, axis: &Axis) -> Option<bool> {
        let (sketch, entities) = square(left);
        profile_crosses_axis(
            &profile(&entities),
            axis,
            |_| Some(&sketch),
            |id| entities.iter().find(|entity| entity.id == *id),
        )
    }

    #[test]
    fn a_profile_edge_on_the_axis_does_not_cross_it() {
        let z = axis([0.0; 3], [0.0, 0.0, -1.0]);
        assert_eq!(verdict(0.0, &z), Some(false));
        assert_eq!(verdict(0.0, &axis([0.0; 3], [0.0, 0.0, 1.0])), Some(false));
    }

    #[test]
    fn a_profile_on_both_sides_of_the_axis_crosses_it() {
        assert_eq!(verdict(-1.0, &axis([0.0; 3], [0.0, 0.0, -1.0])), Some(true));
        // Within the side tolerance the axis edge stays on the axis.
        assert_eq!(
            verdict(-EPS_AXIS_SIDE / 2.0, &axis([0.0; 3], [0.0, 0.0, 1.0])),
            Some(false)
        );
    }

    #[test]
    fn an_axis_off_the_sketch_plane_has_no_verdict() {
        assert_eq!(verdict(-1.0, &axis([0.0; 3], [0.0, 1.0, 0.0])), None);
        assert_eq!(verdict(-1.0, &axis([0.0, 1.0, 0.0], [0.0, 0.0, 1.0])), None);
    }

    #[test]
    fn an_unevaluated_profile_has_no_verdict() {
        let (sketch, entities) = square(-1.0);
        let z = axis([0.0; 3], [0.0, 0.0, 1.0]);
        let missing = profile_crosses_axis(&profile(&entities), &z, |_| Some(&sketch), |_| None);
        assert_eq!(missing, None);
        let native = ProfileRead::Native("native".into());
        assert_eq!(
            profile_crosses_axis(&native, &z, |_| Some(&sketch), |_| None),
            None
        );
    }

    /// One curve in the same plane as [`square`], as a one-entity profile loop.
    fn single_verdict(geometry: &PlanarCurve, axis: &Axis) -> Option<bool> {
        loop_verdict(std::slice::from_ref(geometry), axis)
    }

    /// The curves in the same plane as [`square`], as one profile loop.
    fn loop_verdict(curves: &[PlanarCurve], axis: &Axis) -> Option<bool> {
        let entities: Vec<_> = (0..)
            .zip(curves)
            .map(|(index, curve)| entity(index, curve.clone()))
            .collect();
        let sketch = sketch(vec![entities
            .iter()
            .map(|entity| CurveUse {
                entity: entity.id.clone(),
                reversed: false,
            })
            .collect()]);
        profile_crosses_axis(
            &profile(&entities),
            axis,
            |_| Some(&sketch),
            |id| entities.iter().find(|entity| entity.id == *id),
        )
    }

    #[test]
    fn a_circle_crosses_a_diagonal_axis_exactly_when_the_axis_is_within_one_radius() {
        // In-plane direction (0.707, 0.707): side = 0.707 * (v - u).
        let diagonal = axis([0.0; 3], [-1.0, 0.0, 1.0]);
        let circle = |offset: f64| PlanarCurve::Circle {
            center: point(0.0, offset / std::f64::consts::FRAC_1_SQRT_2),
            radius: cadmpeg_ir::scalar::PositiveLength::new(1.0).expect("radius"),
        };
        // The center is 0.8 radius from the axis: every cardinal point is on
        // one side, but the circle crosses.
        assert_eq!(single_verdict(&circle(0.8), &diagonal), Some(true));
        assert_eq!(single_verdict(&circle(1.2), &diagonal), Some(false));
        // Tangent to the axis: the touching point is on the axis.
        assert_eq!(single_verdict(&circle(1.0), &diagonal), Some(false));
    }

    #[test]
    fn an_arc_that_dips_across_the_axis_between_its_endpoints_crosses_it() {
        // Axis along u: side = v.
        let along_u = axis([0.0; 3], [-1.0, 0.0, 0.0]);
        let arc = |start: f64, end: f64| PlanarCurve::Arc {
            center: point(0.0, 0.95),
            radius: cadmpeg_ir::scalar::PositiveLength::new(1.0).expect("radius"),
            start: cadmpeg_ir::scalar::Angle::new(start.to_radians()).expect("start"),
            end: cadmpeg_ir::scalar::Angle::new(end.to_radians()).expect("end"),
        };
        // Both endpoints are above the axis; the lowest point, at 270 degrees,
        // lies 0.05 below it.
        assert_eq!(single_verdict(&arc(250.0, 290.0), &along_u), Some(true));
        assert_eq!(single_verdict(&arc(200.0, 340.0), &along_u), Some(true));
        // A short arc around 270 degrees lies wholly below the axis.
        assert_eq!(single_verdict(&arc(269.0, 271.0), &along_u), Some(false));
        // The upper arc never reaches the axis.
        assert_eq!(single_verdict(&arc(20.0, 160.0), &along_u), Some(false));
        // Arcs that wrap through zero degrees and miss 270 degrees stay above.
        assert_eq!(single_verdict(&arc(300.0, 240.0), &along_u), Some(false));
        assert_eq!(single_verdict(&arc(290.0, 250.0), &along_u), Some(false));
        assert_eq!(single_verdict(&arc(-10.0, 190.0), &along_u), Some(false));
    }

    #[test]
    fn an_ellipse_crosses_the_axis_by_its_drawn_part() {
        // Axis along u: side = v. The minor radius of 1 lies across the axis.
        let along_u = axis([0.0; 3], [-1.0, 0.0, 0.0]);
        let angle = |degrees: f64| cadmpeg_ir::scalar::Angle::new(degrees.to_radians());
        let ellipse = |height: f64, range: Option<[f64; 2]>| PlanarCurve::Ellipse {
            center: point(0.0, height),
            major: cadmpeg_ir::units::UnitVector2::new([1.0, 0.0]).expect("axis"),
            radii: [3.0, 1.0]
                .map(|radius| cadmpeg_ir::scalar::PositiveLength::new(radius).expect("radius")),
            range: range.map(|ends| ends.map(|end| angle(end).expect("angle"))),
        };
        assert_eq!(single_verdict(&ellipse(0.8, None), &along_u), Some(true));
        assert_eq!(single_verdict(&ellipse(1.2, None), &along_u), Some(false));
        let upper = ellipse(0.8, Some([0.0, 180.0]));
        assert_eq!(single_verdict(&upper, &along_u), Some(false));
    }

    #[test]
    fn a_spline_bounds_the_profile_by_its_poles() {
        let along_u = axis([0.0; 3], [-1.0, 0.0, 0.0]);
        let spline = |heights: [f64; 3]| {
            PlanarCurve::Nurbs(
                cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                    2,
                    vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    [0.0, 1.0, 2.0]
                        .into_iter()
                        .zip(heights)
                        .map(|(u, v)| Point2::new(u, v))
                        .collect(),
                    None,
                    false,
                )
                .expect("spline"),
            )
        };
        let line = |height: f64| PlanarCurve::Line {
            start: point(2.0, height),
            end: point(0.0, height),
        };
        let above = spline([1.0, 4.0, 1.0]);
        assert_eq!(
            loop_verdict(&[above.clone(), line(1.0)], &along_u),
            Some(false)
        );
        assert_eq!(loop_verdict(&[above, line(-1.0)], &along_u), Some(true));
        // Poles on both sides do not show on which side the curve runs.
        assert_eq!(
            loop_verdict(&[spline([1.0, -1.0, 1.0]), line(1.0)], &along_u),
            None
        );
    }

    #[test]
    fn a_crossing_profile_keeps_a_pinned_native_loss() {
        let note = NativeReason::ProfileCrossesAxis.note();
        assert_eq!(note.code.local_code(), "feature.revolve-operands-native");
        assert!(note.message.contains("both sides of the revolve axis"));
    }
}

mod body_form {
    use super::*;
    use crate::feature::tests::{reference, reference_list, test_feature_at, test_property};

    fn typed(
        ordinal: u32,
        type_id: [u8; 16],
        kind: PmDcFeaturePropertyKind,
    ) -> PmDcFeatureProperty {
        let record = test_property(ordinal, kind);
        Located::new(
            (*record).clone(),
            crate::record_identity::RecordTypeId::from_bytes(type_id),
            record.identity.segment_token.clone(),
            ordinal,
        )
    }

    fn flag(ordinal: u32, type_id: [u8; 16], value: bool) -> PmDcFeatureProperty {
        typed(
            ordinal,
            type_id,
            PmDcFeaturePropertyKind::Boolean {
                name: String::new(),
                name_value: 0,
                value,
            },
        )
    }

    /// The properties of a segment-major-10 revolve with extent value
    /// `extent`.
    fn properties(extent: u16) -> Vec<PmDcFeatureProperty> {
        let real = |value: f64| cadmpeg_ir::scalar::FiniteReal::new(value).expect("finite");
        vec![
            typed(
                1,
                PART_OPERATION_TYPE,
                PmDcFeaturePropertyKind::Enumeration {
                    family: PmDcFeatureEnumFamily::PartOperation,
                    type_value: 5,
                    value: 1,
                },
            ),
            typed(
                2,
                BOUNDARY_PATCH_TYPE,
                PmDcFeaturePropertyKind::References {
                    family: PmDcFeatureReferenceFamily::BoundaryPatch,
                    items: reference_list(&[4]),
                },
            ),
            typed(
                4,
                WORK_AXIS_TYPE,
                PmDcFeaturePropertyKind::WorkAxis {
                    entity_flags: 0,
                    values: vec![0, 0],
                    references: reference_list(&[]),
                    marker: false,
                    origin: [real(0.5), real(0.0), real(0.0)],
                    span: [real(0.0), real(2.0), real(0.0)],
                    state: 1,
                },
            ),
            typed(
                5,
                EXTENT_TYPE,
                PmDcFeaturePropertyKind::Enumeration {
                    family: PmDcFeatureEnumFamily::Extent,
                    type_value: 10,
                    value: extent,
                },
            ),
            typed(
                8,
                SURFACE_BODY_TYPE,
                PmDcFeaturePropertyKind::SurfaceBody {
                    body: reference(30),
                },
            ),
            flag(9, SPLIT_BOOLEAN_TYPE, true),
            typed(
                10,
                FEATURE_DIMENSIONS_TYPE,
                PmDcFeaturePropertyKind::References {
                    family: PmDcFeatureReferenceFamily::FeatureDimensions,
                    items: reference_list(&[81]),
                },
            ),
            typed(
                11,
                AUXILIARY_ENUM_TYPE,
                PmDcFeaturePropertyKind::Enumeration {
                    family: PmDcFeatureEnumFamily::Auxiliary,
                    type_value: 4,
                    value: 0,
                },
            ),
            flag(12, BOOLEAN_TYPE, true),
            flag(13, BOOLEAN_TYPE, false),
        ]
    }

    const SLOTS: [(usize, u32); 12] = [
        (0, 1),
        (1, 2),
        (2, 4),
        (3, 5),
        (4, 70),
        (5, 9),
        (6, 8),
        (7, 10),
        (9, 11),
        (10, 12),
        (11, 2),
        (12, 13),
    ];

    fn read(
        source: &PmDcFeature,
        properties: &[PmDcFeatureProperty],
    ) -> Result<Operands, NativeReason> {
        let dimension = Located::new(
            DimensionPayload {
                parameter: reference(71),
                ..Default::default()
            },
            crate::record_identity::RecordTypeId::from_bytes(DIMENSION_TYPE),
            properties[0].identity.segment_token.clone(),
            80,
        );
        operands(
            source,
            |slot| {
                let ordinal = source.properties.references().get(slot)?.record_ordinal()?;
                properties
                    .iter()
                    .find(|p| p.identity.record_ordinal == ordinal)
            },
            |_| Angle::new(1.25),
            |ordinal| (ordinal == 80).then_some(&dimension),
        )
    }

    #[test]
    fn a_segment_major_10_full_revolve_reads_its_surface_body_form() {
        let source = test_feature_at(10, 101, 13, &SLOTS);
        assert!(is_body_form(&source));
        let operands = read(&source, &properties(REVOLVE_EXTENT_FULL)).expect("body form");
        assert!((operands.angle.get() - std::f64::consts::TAU).abs() < f64::EPSILON);
        assert!(!operands.unresolved_control);
        assert!(matches!(operands.op, BodyBoolean::NewBody));
    }

    #[test]
    fn a_segment_major_10_fixed_angle_keeps_its_boolean_control_native() {
        let source = test_feature_at(10, 101, 13, &SLOTS);
        assert_eq!(
            read(&source, &properties(1)).err(),
            Some(NativeReason::Slot(5))
        );
    }

    #[test]
    fn the_body_form_requires_13_slots_and_a_split_boolean_control() {
        let long = test_feature_at(10, 101, 20, &SLOTS);
        assert_eq!(
            read(&long, &properties(REVOLVE_EXTENT_FULL)).err(),
            Some(NativeReason::Slots)
        );
        let source = test_feature_at(10, 101, 13, &SLOTS);
        let mut records = properties(REVOLVE_EXTENT_FULL);
        records[5] = flag(9, BOOLEAN_TYPE, true);
        assert_eq!(read(&source, &records).err(), Some(NativeReason::Slot(5)));
        // Segment major version 16 keeps the 20-slot form.
        let current = test_feature_at(16, 101, 13, &SLOTS);
        assert_eq!(
            read(&current, &properties(REVOLVE_EXTENT_FULL)).err(),
            Some(NativeReason::Slots)
        );
    }
}
