// SPDX-License-Identifier: Apache-2.0
//! Extrusion extents and the records their targets use.

use super::*;
use crate::feature::extrusion::Output;
use crate::feature::maps::ProfileRead;
use crate::feature::operation::{BodyBoolean, Extent, ExtrudeOrigin, Operation, Termination};
use crate::test_support::sketch_curves::closed_spline_profile;

/// A caller slot `(23, NULL_REPEATED_PATCH)` leaves slot 23 null.
const NULL_REPEATED_PATCH: u32 = u32::MAX;

fn reals(values: [f64; 3]) -> [cadmpeg_ir::scalar::FiniteReal; 3] {
    values.map(|value| cadmpeg_ir::scalar::FiniteReal::new(value).expect("finite fixture value"))
}

fn work_plane(ordinal: u32) -> PmDcWorkPlane {
    Located::new(
        PmDcWorkPlanePayload {
            save_version_major: 19,
            header: test_header(),
            entity_flags: 0x80_8000,
            values: vec![0; 3],
            marker: false,
            origin: reals([1.0, -2.0, 0.5]),
            u_axis: reals([1.0, 0.0, 0.0]),
            v_axis: reals([0.0, 1.0, 0.0]),
        },
        crate::record_identity::RecordTypeId::from_bytes(WORK_PLANE_TYPE),
        segment(),
        ordinal,
    )
}

/// [`work_plane`] at `origin`, in centimetres, with +x as its u axis and +y as
/// its v axis.
fn work_plane_at(ordinal: u32, origin: [f64; 3]) -> PmDcWorkPlane {
    let mut plane = work_plane(ordinal);
    plane.edit(|payload| payload.origin = reals(origin));
    plane
}

/// [`work_plane`] whose normal tilts from +z by 45 degrees, so the plane is
/// not perpendicular to a +z travel.
fn work_plane_tilted(ordinal: u32) -> PmDcWorkPlane {
    let mut plane = work_plane(ordinal);
    let s = std::f64::consts::FRAC_1_SQRT_2;
    plane.edit(|payload| payload.v_axis = reals([0.0, s, s]));
    plane
}

/// [`work_plane`] at `origin`, in centimetres, whose v axis is `v_axis`. The
/// stored axes need not be orthonormal.
fn work_plane_with_v_axis(ordinal: u32, origin: [f64; 3], v_axis: [f64; 3]) -> PmDcWorkPlane {
    let mut plane = work_plane_at(ordinal, origin);
    plane.edit(|payload| payload.v_axis = reals(v_axis));
    plane
}

/// Extrusion fixture with a kernel-entity profile link, a configurable
/// extent value and symmetric Boolean, and additional slots.
fn extent_extrusion(
    extent: u16,
    symmetric: bool,
    slots: &[(usize, u32)],
    extra: Vec<PmDcFeatureProperty>,
) -> Option<Operation> {
    configured_extent_extrusion(extent, symmetric, slots, extra, |_| {}, |_, _, _, _| {})
}

const IDENTITY_MATRIX: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

fn configured_extent_extrusion(
    extent: u16,
    symmetric: bool,
    slots: &[(usize, u32)],
    extra: Vec<PmDcFeatureProperty>,
    configure: impl FnOnce(&mut crate::feature::ProjectionIndex<'_>),
    check: impl FnOnce(
        &PmDcFeature,
        &PmDcFeatureLabel,
        &crate::feature::ProjectionIndex<'_>,
        Option<&Operation>,
    ),
) -> Option<Operation> {
    placed_extent_extrusion(
        extent,
        symmetric,
        slots,
        extra,
        IDENTITY_MATRIX,
        configure,
        check,
    )
}

/// An extent fixture whose consumed sketch is placed by `matrix`, in
/// centimetres. The sketch direction record and the feature direction record
/// are the sketch normal, +z for the identity, unless the slots say otherwise.
fn placed_extent_extrusion(
    extent: u16,
    symmetric: bool,
    slots: &[(usize, u32)],
    extra: Vec<PmDcFeatureProperty>,
    matrix: [[f64; 4]; 4],
    configure: impl FnOnce(&mut crate::feature::ProjectionIndex<'_>),
    check: impl FnOnce(
        &PmDcFeature,
        &PmDcFeatureLabel,
        &crate::feature::ProjectionIndex<'_>,
        Option<&Operation>,
    ),
) -> Option<Operation> {
    build_extent_extrusion(
        ExtentCase {
            output: Output::Solid,
            operation: 3,
            extent,
            symmetric,
            solid_input: SolidInput::None,
            plane_side_assumed: false,
            slot_count: 30,
            closed_spline: false,
        },
        slots,
        extra,
        matrix,
        configure,
        check,
    )
}

/// The body kind, part operation, extent, and symmetric Boolean of an extent
/// fixture.
#[derive(Clone, Copy)]
struct ExtentCase {
    output: Output,
    operation: u16,
    extent: u16,
    symmetric: bool,
    /// A new-body solid extrusion stores the slot-14 wrapper as its result.
    solid_input: SolidInput,
    /// The terminating plane states no side of the profile plane, so the
    /// stored reverse Boolean supplies the travel.
    plane_side_assumed: bool,
    /// Property slots of the feature record, at least the highest slot in
    /// use plus one and at least 30.
    slot_count: usize,
    closed_spline: bool,
}

/// Where the solid extrusion that stores the slot-14 wrapper stands in the
/// history relative to the extrusion under test.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SolidInput {
    None,
    Later,
}

/// History positions of the extrusion under test and of the solid extrusion
/// that precedes or follows it.
fn test_positions<'a>(
    feature: &'a PmDcFeature,
    prior: Option<&'a PmDcFeature>,
    input: SolidInput,
) -> std::collections::HashMap<(&'a str, u32), u64> {
    let key = |feature: &'a PmDcFeature| {
        (
            feature.identity.segment_token.as_str(),
            feature.identity.record_ordinal,
        )
    };
    let mut positions = std::collections::HashMap::new();
    positions.insert(key(feature), 1);
    if let Some(prior) = prior {
        positions.insert(key(prior), if input == SolidInput::Later { 2 } else { 0 });
    }
    positions
}

/// The extent fixture of either body kind. A surface extrusion has the
/// surface part operation, its result in slot 16, and a null slot 26.
fn build_extent_extrusion(
    case: ExtentCase,
    slots: &[(usize, u32)],
    extra: Vec<PmDcFeatureProperty>,
    matrix: [[f64; 4]; 4],
    configure: impl FnOnce(&mut crate::feature::ProjectionIndex<'_>),
    check: impl FnOnce(
        &PmDcFeature,
        &PmDcFeatureLabel,
        &crate::feature::ProjectionIndex<'_>,
        Option<&Operation>,
    ),
) -> Option<Operation> {
    let ExtentCase {
        output,
        operation,
        extent,
        symmetric,
        solid_input,
        plane_side_assumed,
        slot_count,
        closed_spline,
    } = case;
    let raw_parameters = vec![
        raw_parameter(70),
        raw_parameter(71),
        raw_parameter(72),
        raw_parameter(73),
        raw_parameter(74),
        raw_parameter(75),
    ];
    let neutral_parameters = vec![
        neutral_parameter(
            &raw_parameters[0],
            ParameterValue::Length(Length::new(12.0).expect("finite length fixture")),
        ),
        neutral_parameter(
            &raw_parameters[1],
            ParameterValue::Angle(Angle::new(0.0).expect("finite angle fixture")),
        ),
        neutral_parameter(
            &raw_parameters[2],
            ParameterValue::Length(Length::new(3.0).expect("finite length fixture")),
        ),
        neutral_parameter(
            &raw_parameters[3],
            ParameterValue::Angle(Angle::new(0.2).expect("finite angle fixture")),
        ),
        neutral_parameter(
            &raw_parameters[4],
            ParameterValue::Length(Length::new(0.0).expect("finite length fixture")),
        ),
        neutral_parameter(
            &raw_parameters[5],
            ParameterValue::Angle(Angle::new(-0.2).expect("finite angle fixture")),
        ),
    ];
    let raw_sketch = Located::new(
        crate::sketch::PmDcSketchPayload {
            save_version_major: 19,
            header: test_header(),
            state: 0,
            count_value: 0,
            entities: PmDcReferenceList::new(8, None, Vec::new()).expect("empty entity list"),
            transform: reference(91),
            direction: reference(61),
            values: [0; 2],
            auxiliary: None,
        },
        crate::record_identity::RecordTypeId::try_from(
            "114d8790d011f8d10008cabc0663dc09".to_owned(),
        )
        .expect("test GUID"),
        segment(),
        50,
    );
    let mut neutral_sketch = test_sketch(&raw_sketch);
    neutral_sketch.axes = crate::sketch::read::SketchAxes::new(
        Point3::new(
            matrix[0][3] * 10.0,
            matrix[1][3] * 10.0,
            matrix[2][3] * 10.0,
        ),
        Vector3::new(matrix[0][2], matrix[1][2], matrix[2][2]),
        Vector3::new(matrix[0][0], matrix[1][0], matrix[2][0]),
    )
    .expect("valid test fixture");
    neutral_sketch.frame = cadmpeg_ir::design::construction::FrameValue::from_normal_and_u_axis(
        neutral_sketch.axes.origin,
        neutral_sketch.axes.normal,
        neutral_sketch.axes.u_axis,
    );
    let direction = Located::new(
        crate::sketch::PmDcDirectionPayload {
            save_version_major: 19,
            header: test_header(),
            entity_flags: 0,
            parameter: cadmpeg_ir::scalar::FiniteReal::ZERO,
            extension: None,
            // The sketch normal: the third column of the placement matrix, +z
            // for the identity.
            direction: reals([matrix[0][2], matrix[1][2], matrix[2][2]]),
        },
        crate::record_identity::RecordTypeId::try_from(
            "40df52ced011d0d20008ccbc0663dc09".to_owned(),
        )
        .expect("test GUID"),
        segment(),
        60,
    );
    let sideways = Located::new(
        crate::sketch::PmDcDirectionPayload {
            save_version_major: 19,
            header: test_header(),
            entity_flags: 0,
            parameter: cadmpeg_ir::scalar::FiniteReal::ZERO,
            extension: None,
            direction: [
                cadmpeg_ir::scalar::FiniteReal::ONE,
                cadmpeg_ir::scalar::FiniteReal::ZERO,
                cadmpeg_ir::scalar::FiniteReal::ZERO,
            ],
        },
        crate::record_identity::RecordTypeId::try_from(
            "40df52ced011d0d20008ccbc0663dc09".to_owned(),
        )
        .expect("test GUID"),
        segment(),
        62,
    );
    let mut directions = vec![direction, sideways];
    for (ordinal, flags, parameter, extension, vector) in [
        (63, 1, 0.0, None, [0.0, 0.0, 1.0]),
        (64, 0, 1.0, None, [0.0, 0.0, 1.0]),
        (65, 0, 0.0, Some(1), [0.0, 0.0, 1.0]),
        (66, 0, 0.0, Some(0), [0.0, 0.0, 1.0]),
        (67, 0, 0.0, None, [1.0, 0.0, 1.0]),
    ] {
        let mut payload = (*directions[0]).clone();
        payload.entity_flags = flags;
        payload.parameter = cadmpeg_ir::scalar::FiniteReal::new(parameter).expect("finite");
        payload.extension = extension;
        payload.direction = reals(vector);
        directions.push(Located::new(
            payload,
            directions[0].identity.type_id.clone(),
            segment(),
            ordinal,
        ));
    }
    let transform = Located::new(
        crate::sketch::PmDcTransformPayload {
            save_version_major: 19,
            header: test_header(),
            prefix_present: false,
            matrix: crate::compact_matrix::CompactMatrix::try_from_rows(0, 0, matrix)
                .expect("finite test matrix"),
        },
        crate::record_identity::RecordTypeId::try_from(
            "184d8790d011f8d10008cabc0663dc09".to_owned(),
        )
        .expect("test GUID"),
        segment(),
        90,
    );
    let mut properties = vec![
        test_property(
            1,
            PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::PartOperation,
                type_value: 5,
                value: operation,
            },
        ),
        test_property(
            2,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::BoundaryPatch,
                items: reference_list(&[4]),
            },
        ),
        test_property(
            3,
            PmDcFeaturePropertyKind::ProfileSelection {
                entity_link: reference(52),
                value: 0,
            },
        ),
        test_property(
            4,
            PmDcFeaturePropertyKind::Boolean {
                name: String::new(),
                name_value: 0,
                value: false,
            },
        ),
        test_property(
            5,
            PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::Extent,
                type_value: 11,
                value: extent,
            },
        ),
        test_property(
            6,
            PmDcFeaturePropertyKind::Boolean {
                name: String::new(),
                name_value: 0,
                value: symmetric,
            },
        ),
        test_property(
            7,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::ObjectCollection,
                items: reference_list(&[9]),
            },
        ),
        test_property(
            8,
            PmDcFeaturePropertyKind::SurfaceBody {
                body: reference(30),
            },
        ),
    ];
    properties.retain(|property| {
        extra
            .iter()
            .all(|other| other.identity.record_ordinal != property.identity.record_ordinal)
    });
    properties.extend(extra);
    for property in &mut properties {
        let type_id = match property.kind {
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::BoundaryPatch,
                ..
            } => Some(crate::feature::BOUNDARY_PATCH_TYPE),
            PmDcFeaturePropertyKind::ProfileSelection { .. } => {
                Some(crate::feature::PROFILE_SELECTION_TYPE)
            }
            _ => None,
        };
        if let Some(type_id) = type_id {
            property.identity.type_id = crate::record_identity::RecordTypeId::from_bytes(type_id);
        }
    }
    let null_repeat = slots
        .iter()
        .any(|(slot, ordinal)| *slot == 23 && *ordinal == NULL_REPEATED_PATCH);
    let mut all_slots = vec![
        (0, 1),
        (1, 2),
        (2, 60),
        (3, 4),
        (4, 70),
        (5, 71),
        (6, 5),
        (7, 6),
    ];
    if !null_repeat {
        all_slots.push((23, 2));
    }
    all_slots.push(if output == Output::Surface {
        (16, 8)
    } else {
        (26, 7)
    });
    all_slots.extend(
        slots
            .iter()
            .copied()
            .filter(|(slot, ordinal)| !(*slot == 23 && *ordinal == NULL_REPEATED_PATCH)),
    );
    let slot_count = slot_count.max(
        all_slots
            .iter()
            .map(|(slot, _)| *slot + 1)
            .max()
            .unwrap_or(0),
    );
    let feature = test_feature(100, slot_count, &all_slots);
    let label = test_label(
        100,
        5,
        if output == Output::Surface {
            SURFACE_EXTRUSION_CLASS_ID
        } else {
            EXTRUSION_CLASS_ID
        },
        &[51],
    );
    // An earlier new-body solid extrusion whose result collection holds the
    // slot-14 wrapper.
    let wrapper = all_slots
        .iter()
        .find_map(|(slot, ordinal)| (*slot == 14).then_some(*ordinal));
    let prior = (solid_input != SolidInput::None).then(|| {
        let wrapper = wrapper.expect("solid input names slot 14");
        let mut operation = test_property(
            80,
            PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::PartOperation,
                type_value: 5,
                value: 1,
            },
        );
        operation.identity.type_id =
            crate::record_identity::RecordTypeId::from_bytes(crate::feature::PART_OPERATION_TYPE);
        properties.push(operation);
        properties.push(test_property(
            81,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::ObjectCollection,
                items: reference_list(&[wrapper + 1]),
            },
        ));
        (
            test_feature(101, 30, &[(0, 80), (26, 81)]),
            test_label(101, 6, EXTRUSION_CLASS_ID, &[51]),
        )
    });
    let planes = vec![
        work_plane(40),
        work_plane(41),
        work_plane_at(42, [1.0, -2.0, -0.5]),
        work_plane_at(43, [1.0, -2.0, 0.0]),
        work_plane_tilted(44),
        work_plane_with_v_axis(45, [1.0, -2.0, -0.5], [0.6, 0.8, 0.0]),
        work_plane_with_v_axis(46, [1.0, -2.0, -0.5], [0.0, 1.0, 1.0]),
    ];
    let spline = closed_spline
        .then(|| closed_spline_profile(&raw_sketch, &transform, &directions, &mut neutral_sketch));
    let mut index = test_projection_index(
        &properties,
        &raw_parameters,
        &neutral_parameters,
        std::slice::from_ref(&raw_sketch),
        std::slice::from_ref(&neutral_sketch),
        &directions,
        std::slice::from_ref(&transform),
        &[],
    );
    if let Some((inventory, projected, links)) = &spline {
        index.profiles = crate::feature::profile::ProfileIndex::new(
            &[],
            &[],
            links,
            &inventory.entities,
            &projected.reads.entities,
        );
    }
    index.entity_style_links.insert(("generated", 51));
    for plane in &planes {
        index.work_planes.insert(
            (
                plane.identity.segment_token.as_str(),
                plane.identity.record_ordinal,
            ),
            Some(plane),
        );
    }
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("projection context");
    if let Some((prior_feature, _)) = &prior {
        index.positions = test_positions(&feature, Some(prior_feature), solid_input);
        index.solid_wrappers = crate::feature::extrusion::solid_result_wrappers(
            std::slice::from_ref(prior_feature),
            |_| true,
            &index.properties,
            &index.positions,
        );
    }
    configure(&mut index);
    let mut losses = Vec::new();
    let projected = match output {
        Output::Solid => {
            crate::feature::extrusion::project(&ctx, &feature, &label, &index, &mut losses)
        }
        Output::Surface => {
            crate::feature::extrusion::project_surface(&ctx, &feature, &label, &index, &mut losses)
        }
    }
    .map(|projected| projected.expect("extrusion projection"))
    .map(|result| {
        if output == Output::Surface {
            let wrapper = test_property(
                8,
                PmDcFeaturePropertyKind::SurfaceBody {
                    body: reference(30),
                },
            )
            .id();
            assert_eq!(
                result
                    .bodies
                    .iter()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
                    .collect::<Vec<_>>(),
                [wrapper.as_str()]
            );
        }
        index
            .operations
            .borrow()
            .get(&feature.id())
            .expect("operation")
            .clone()
    });
    // The decoder charges a face item that did not join after all the joins.
    if projected.is_some() {
        losses.extend(crate::feature::face_selection::native_losses(
            &index.operations.borrow(),
        ));
    }
    let unresolved_face = |flag: usize, surface: Option<usize>, item: Option<usize>| -> bool {
        let slots = feature.properties.references();
        if slots.get(flag).is_none_or(|slot| slot.index() == 0) {
            return false;
        }
        let kind = |slot: usize| -> Option<&PmDcFeaturePropertyKind> {
            let ordinal = slots.get(slot)?.index();
            if ordinal == 0 {
                return None;
            }
            // The feature fixture stores a slot as the property ordinal plus one.
            properties
                .iter()
                .find(|property| property.identity.record_ordinal.saturating_add(1) == ordinal)
                .map(|property| &property.kind)
        };
        matches!(
            surface.and_then(kind),
            Some(PmDcFeaturePropertyKind::ParametricSurface { .. })
        ) || item.is_some_and(|item| {
            matches!(kind(item), Some(PmDcFeaturePropertyKind::FaceItem { .. }))
        })
    };
    // A form-25 plane is the stated extent. A parametric surface or a face
    // item still has no body-face identity.
    // Only a solid extrusion charges a parametric surface target.
    let solid = output == Output::Solid;
    let face_targets = if projected.is_some() && matches!(extent, 6 | 7 | 12) {
        usize::from(unresolved_face(13, solid.then_some(18), Some(12)))
            + usize::from(solid && matches!(extent, 6 | 12) && unresolved_face(10, Some(17), None))
    } else {
        0
    };
    assert_eq!(
        losses
            .iter()
            .filter(|note| note.code.local_code()
                == crate::loss::InventorLossCode::FeatureExtrusionTargetFaceNative.code())
            .count(),
        face_targets
    );
    losses.retain(|note| {
        note.code.local_code()
            != crate::loss::InventorLossCode::FeatureExtrusionTargetFaceNative.code()
    });
    assert_eq!(
        losses
            .iter()
            .filter(|note| note.code.local_code()
                == crate::loss::InventorLossCode::FeatureExtrusionStartControlUnread.code())
            .count(),
        usize::from(output == Output::Solid && extent == 12 && projected.is_some())
    );
    losses.retain(|note| {
        note.code.local_code()
            != crate::loss::InventorLossCode::FeatureExtrusionStartControlUnread.code()
    });
    assert_eq!(
        losses
            .iter()
            .filter(|note| note.code.local_code()
                == crate::loss::InventorLossCode::FeatureExtrusionPlaneSideAssumed.code())
            .count(),
        usize::from(plane_side_assumed)
    );
    losses.retain(|note| {
        note.code.local_code()
            != crate::loss::InventorLossCode::FeatureExtrusionPlaneSideAssumed.code()
    });
    if output == Output::Surface {
        let profile_losses = losses
            .iter()
            .filter(|note| {
                note.code.local_code()
                    == crate::loss::InventorLossCode::FeatureExtrusionProfileNative.code()
            })
            .count();
        let bound_losses = losses
            .iter()
            .filter(|note| {
                note.code.local_code()
                    == crate::loss::InventorLossCode::FeatureSurfaceExtrusionSolidBoundAssumed
                        .code()
            })
            .count();
        assert_eq!(losses.len(), profile_losses + bound_losses);
        assert_eq!(
            bound_losses,
            usize::from(projected.is_some() && solid_input != SolidInput::None)
        );
        assert_eq!(
            profile_losses,
            usize::from(projected.as_ref().is_some_and(has_native_profile))
        );
    } else if projected.as_ref().is_some_and(has_native_profile) {
        assert!(losses.iter().any(|note| note.code.local_code()
            == crate::loss::InventorLossCode::FeatureExtrusionProfileNative.code()));
    } else if projected.is_none() {
        assert!(losses.iter().any(|note| note.code.local_code()
            == crate::loss::InventorLossCode::FeatureExtrusionOperandsNative.code()));
    } else {
        assert!(losses.is_empty());
    }
    check(&feature, &label, &index, projected.as_ref());
    projected
}

fn extrude_definition(feature: &Operation) -> (&Extent, &ExtrudeOrigin) {
    let Operation::Extrude { extent, origin, .. } = feature else {
        panic!("not an extrusion")
    };
    (extent, origin)
}

fn plane_surface_with(ordinal: u32, extension: Option<u32>, z: f64) -> PmDcFeatureProperty {
    let mut surface = test_property(
        ordinal,
        PmDcFeaturePropertyKind::PlaneSurface {
            references: [reference(0); 3],
            extension,
            state: 1,
            surface_form: PLANE_SURFACE_FORM,
            value: 0,
            origin: reals([0.0, 0.0, z]),
            u_axis: reals([1.0, 0.0, 0.0]),
            v_axis: reals([0.0, 1.0, 0.0]),
        },
    );
    surface.edit(|payload| payload.save_version_major = if extension.is_some() { 22 } else { 19 });
    surface
}

/// Whether the operand records state `definition`.
fn operands_state(
    index: &crate::feature::ProjectionIndex<'_>,
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    operation: &Operation,
) -> bool {
    let Operation::Extrude {
        direction,
        origin,
        extent,
        op,
        solid,
        ..
    } = operation
    else {
        return false;
    };
    let output = if *solid {
        Output::Solid
    } else {
        Output::Surface
    };
    crate::feature::extrusion::indexed_operands(source, label, index, output).is_some_and(|read| {
        *direction == read.direction
            && *origin == read.origin
            && **extent == read.extent
            && *op == read.op
    })
}

#[test]
fn fixed_distance_cut_with_zero_length_keeps_native_operands_and_loss() {
    let case = ExtentCase {
        output: Output::Solid,
        operation: 2,
        extent: 1,
        symmetric: false,
        solid_input: SolidInput::None,
        plane_side_assumed: false,
        slot_count: 30,
        closed_spline: false,
    };
    let reversed = || {
        vec![test_property(
            4,
            PmDcFeaturePropertyKind::Boolean {
                name: String::new(),
                name_value: 0,
                value: true,
            },
        )]
    };
    let positive = build_extent_extrusion(
        case,
        &[],
        reversed(),
        IDENTITY_MATRIX,
        |_| {},
        |_, _, _, _| {},
    )
    .expect("positive fixed-distance cut");
    assert!(matches!(
        positive,
        Operation::Extrude {
            op: BodyBoolean::Cut,
            ..
        }
    ));
    assert!(build_extent_extrusion(
        case,
        &[(4, 74)],
        reversed(),
        IDENTITY_MATRIX,
        |_| {},
        |source, label, index, projected| {
            assert!(projected.is_none());
            assert!(crate::feature::extrusion::indexed_operands(
                source,
                label,
                index,
                Output::Solid
            )
            .is_none());
            let arena = DecodeArena::new();
            let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
                .expect("projection context");
            let mut losses = Vec::new();
            assert!(
                crate::feature::extrusion::project(&ctx, source, label, index, &mut losses)
                    .is_none()
            );
            assert_eq!(losses.len(), 1);
            assert_eq!(losses[0].code.namespace(), "inventor");
            assert_eq!(
                losses[0].code.local_code(),
                "feature.extrusion-operands-native"
            );
        }
    )
    .is_none());
}

fn work_point(ordinal: u32, origin: [f64; 3]) -> PmDcFeatureProperty {
    work_point_with(ordinal, 0, vec![0, 0], origin, [&[], &[]])
}

fn work_point_with(
    ordinal: u32,
    entity_flags: u32,
    values: Vec<u32>,
    origin: [f64; 3],
    lists: [&[u32]; 2],
) -> PmDcFeatureProperty {
    let mut point = test_property(
        ordinal,
        PmDcFeaturePropertyKind::WorkPoint {
            entity_flags,
            values,
            origin: reals(origin),
            references: lists.map(reference_list),
        },
    );
    point.identity.type_id =
        crate::record_identity::RecordTypeId::from_bytes(crate::feature::WORK_POINT_TYPE);
    point
}

/// The slot of a work point in the point fixtures: record 24.
const POINT_SLOTS: [(usize, u32); 1] = [(25, 24)];

fn point_extrusion(point: PmDcFeatureProperty, slots: &[(usize, u32)]) -> Option<Operation> {
    let mut all = POINT_SLOTS.to_vec();
    all.extend_from_slice(slots);
    extent_extrusion(7, false, &all, vec![point])
}

#[test]
fn work_point_extent_requires_a_point_ahead_of_the_profile_plane() {
    assert!(point_extrusion(work_point(24, [0.0, 0.0, 2.5]), &[]).is_some());
    // On the profile plane and behind it.
    assert!(point_extrusion(work_point(24, [1.0, 2.0, 0.0]), &[]).is_none());
    assert!(point_extrusion(work_point(24, [0.0, 0.0, -2.5]), &[]).is_none());
    // A true reverse Boolean turns the travel direction toward -z.
    let reverse = || {
        vec![test_property(
            20,
            PmDcFeaturePropertyKind::Boolean {
                name: String::new(),
                name_value: 0,
                value: true,
            },
        )]
    };
    for (z, projects) in [(2.5, false), (-2.5, true)] {
        let mut extra = reverse();
        extra.push(work_point(24, [0.0, 0.0, z]));
        assert_eq!(
            extent_extrusion(7, false, &[(25, 24), (3, 20)], extra).is_some(),
            projects,
            "reverse travel and point z {z}"
        );
    }
    // A travel direction that is not perpendicular to the profile plane.
    assert!(point_extrusion(work_point(24, [2.5, 0.0, 0.0]), &[(2, 62)]).is_none());
    // A sketch placed with a normal that disagrees with its direction record.
    assert!(placed_extent_extrusion(
        7,
        false,
        &POINT_SLOTS,
        vec![work_point(24, [0.0, 0.0, 2.5])],
        [
            [0.0, 0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
        |_| {},
        |_, _, _, _| {},
    )
    .is_none());
    // The profile plane sits at z 1 cm, so the point at z 0.5 cm is behind it.
    let raised = |z: f64| {
        placed_extent_extrusion(
            7,
            false,
            &POINT_SLOTS,
            vec![work_point(24, [0.0, 0.0, z])],
            [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 1.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
            |_| {},
            |_, _, _, _| {},
        )
    };
    assert!(raised(0.5).is_none());
    assert!(raised(1.5).is_some());
}

mod closed_spline;
mod plane_side;
mod surface;
mod work_point;

fn has_native_profile(operation: &Operation) -> bool {
    matches!(
        operation,
        Operation::Extrude {
            profile: ProfileRead::Native(_),
            ..
        }
    )
}
