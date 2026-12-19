// SPDX-License-Identifier: Apache-2.0
//! Extent-7 targets whose surface record has form 29 or 73.

use super::*;

fn parametric_surface(ordinal: u32, form: u32) -> PmDcFeatureProperty {
    parametric_surface_at(ordinal, form, 19, None)
}

fn parametric_surface_at(
    ordinal: u32,
    form: u32,
    version: u8,
    extension: Option<u32>,
) -> PmDcFeatureProperty {
    Located::new(
        PmDcFeaturePropertyPayload {
            save_version_major: version,
            header: test_header(),
            kind: PmDcFeaturePropertyKind::ParametricSurface {
                references: [reference(0); 3],
                extension,
                state: 1,
                surface_form: form,
                value: 1,
            },
        },
        crate::record_identity::RecordTypeId::from_bytes(crate::feature::SURFACE_TYPE),
        segment(),
        ordinal,
    )
}

fn changed_surface(case: usize) -> PmDcFeatureProperty {
    let mut surface = parametric_surface(21, 73);
    surface.edit(|payload| {
        let PmDcFeaturePropertyKind::ParametricSurface {
            references,
            extension,
            state,
            value,
            ..
        } = &mut payload.kind
        else {
            panic!("parametric surface fixture");
        };
        match case {
            0..=2 => references[case] = crate::pmdc::PmDcReference::from_packed(1),
            3 => *state = 0,
            4 => *value = 0,
            5 => *extension = Some(0),
            _ => panic!("control case"),
        }
    });
    surface
}

#[test]
fn a_parametric_face_target_is_a_native_face_termination() {
    for form in [29, 73] {
        let feature = extent_extrusion(
            7,
            false,
            &[(13, 20), (18, 21)],
            vec![
                test_property(20, PmDcFeaturePropertyKind::TerminationFlag { value: 1 }),
                parametric_surface(21, form),
            ],
        )
        .expect("parametric face target");
        let (extent, start) = extrude_definition(&feature);
        assert!(matches!(start, ExtrudeOrigin::ProfilePlane));
        let Extent::One(side) = extent else {
            panic!("one-sided extrusion");
        };
        let Termination::ToFace { native, source } = &side.termination else {
            panic!("native face termination")
        };
        assert_eq!(*source, crate::feature::operation::FaceSelection::Surface);
        assert_eq!(*native, parametric_surface(21, form).id());
        let definition = &feature;
        assert_eq!(
            super::face_targets::native_selected_face_targets(definition),
            1
        );
        assert_eq!(super::face_targets::native_face_targets(definition), 0);
    }
}

#[test]
fn parametric_face_controls_keep_other_forms_native() {
    for case in 0..=5 {
        let feature = extent_extrusion(
            7,
            false,
            &[(13, 20), (18, 21)],
            vec![
                test_property(20, PmDcFeaturePropertyKind::TerminationFlag { value: 1 }),
                changed_surface(case),
            ],
        );
        assert!(feature.is_none(), "control case {case}");
    }
}

#[test]
fn the_extension_control_depends_on_the_segment_major_version() {
    const WITH_EXTENSION: u8 = 22;
    const NONZERO_EXTENSION: u32 = 7;
    for (version, extension, projects) in [
        (WITH_EXTENSION, Some(0), true),
        (WITH_EXTENSION + 3, Some(0), true),
        (WITH_EXTENSION, None, false),
        (WITH_EXTENSION, Some(NONZERO_EXTENSION), false),
        (WITH_EXTENSION + 3, None, false),
        (WITH_EXTENSION + 3, Some(NONZERO_EXTENSION), false),
        (WITH_EXTENSION - 1, Some(0), false),
        (WITH_EXTENSION - 1, None, true),
    ] {
        let feature = extent_extrusion(
            7,
            false,
            &[(13, 20), (18, 21)],
            vec![
                test_property(20, PmDcFeaturePropertyKind::TerminationFlag { value: 1 }),
                parametric_surface_at(21, 73, version, extension),
            ],
        );
        assert_eq!(
            feature.is_some(),
            projects,
            "version {version}, extension {extension:?}"
        );
    }
}

#[test]
fn a_parametric_target_face_projection_pushes_one_note() {
    configured_extent_extrusion(
        7,
        false,
        &[(13, 20), (18, 21)],
        vec![
            test_property(20, PmDcFeaturePropertyKind::TerminationFlag { value: 1 }),
            parametric_surface(21, 73),
        ],
        |_| {},
        |source, label, index, projected| {
            assert!(projected.is_some());
            let arena = DecodeArena::new();
            let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
                .expect("projection context");
            let mut losses = Vec::new();
            assert!(
                crate::feature::extrusion::project(&ctx, source, label, index, &mut losses)
                    .is_some()
            );
            let notes = losses
                .iter()
                .filter(|note| note.code.local_code() == "feature.extrusion-target-face-native")
                .collect::<Vec<_>>();
            assert_eq!(notes.len(), 1);
            assert_eq!(
                notes[0].message,
                "Extrusion target retains its parametric surface record as a native face selection; the stored parameters do not identify the body face."
            );
        },
    );
}

#[test]
fn a_form_25_target_plane_states_the_extent() {
    let feature = extent_extrusion(
        7,
        false,
        &[(13, 20), (18, 21)],
        vec![
            test_property(20, PmDcFeaturePropertyKind::TerminationFlag { value: 1 }),
            plane_surface(21),
        ],
    )
    .expect("form-25 extent");
    let (extent, _) = extrude_definition(&feature);
    let Extent::One(side) = extent else {
        panic!("one-sided extent")
    };
    assert!(matches!(
        &side.termination,
        Termination::ToPlane(target) if target.source == PlaneSource::FaceSurface
    ));
}

#[test]
fn a_parametric_face_start_stays_native() {
    let feature = extent_extrusion(
        6,
        false,
        &[(10, 20), (17, 21), (13, 22), (18, 23)],
        vec![
            test_property(20, PmDcFeaturePropertyKind::TerminationFlag { value: 1 }),
            parametric_surface(21, 73),
            test_property(22, PmDcFeaturePropertyKind::TerminationFlag { value: 1 }),
            parametric_surface(23, 73),
        ],
    );
    assert!(feature.is_none());
}

#[test]
fn parses_parametric_surfaces_by_form_and_parameter_length() {
    for (form, bytes) in [(29u32, 116usize), (73, 156)] {
        for (version, stamps, extended) in [
            (19, &[][..], false),
            (23, &[-1][..], true),
            (25, &[-1, -1][..], true),
        ] {
            let build = |length: usize| {
                let mut surface =
                    crate::test_support::test_fixtures::content_at(11, version, stamps);
                surface.extend_from_slice(&[0; 12]);
                if extended {
                    surface.extend_from_slice(&0u32.to_le_bytes());
                }
                surface.push(1);
                surface.extend_from_slice(&form.to_le_bytes());
                surface.extend_from_slice(&1u32.to_le_bytes());
                surface.extend_from_slice(&vec![0u8; length]);
                surface
            };
            let parsed = parse(&build(bytes), |_, source| {
                crate::feature::parse_surface(source, version).expect("surface")
            })
            .expect("parametric surface");
            let PmDcFeaturePropertyKind::ParametricSurface {
                extension,
                state,
                surface_form,
                value,
                ..
            } = parsed.kind
            else {
                panic!("parametric surface kind");
            };
            assert_eq!(extension, extended.then_some(0));
            assert_eq!((state, surface_form, value), (1, form, 1));
            for length in [bytes - 4, bytes + 4] {
                assert!(parse(&build(length), |_, source| {
                    crate::feature::parse_surface(source, version)
                })
                .is_err());
            }
        }
    }
}

#[test]
fn from_plane_to_parametric_face_retains_both_targets() {
    for form in [29, 73] {
        for face_start in [false, true] {
            let target = parametric_surface(21, form);
            let mut properties = vec![
                test_property(20, PmDcFeaturePropertyKind::TerminationFlag { value: 1 }),
                target.clone(),
            ];
            let mut slots = vec![(13, 20), (18, 21)];
            if face_start {
                slots.extend([(10, 22), (17, 23)]);
                properties.extend([
                    test_property(22, PmDcFeaturePropertyKind::TerminationFlag { value: 1 }),
                    plane_surface(23),
                ]);
            } else {
                slots.push((8, 40));
            }
            let feature =
                extent_extrusion(6, false, &slots, properties).expect("from plane to native face");
            let (extent, origin) = extrude_definition(&feature);
            let ExtrudeOrigin::Plane(start) = origin else {
                panic!("stored start plane")
            };
            assert_eq!(
                start.source,
                if face_start {
                    PlaneSource::FaceSurface
                } else {
                    PlaneSource::WorkPlane
                }
            );
            let Extent::One(side) = extent else {
                panic!("one-sided extent")
            };
            assert!(
                matches!(&side.termination, Termination::ToFace { native, source } if *native == target.id() && *source == crate::feature::operation::FaceSelection::Surface)
            );
        }
    }
}
