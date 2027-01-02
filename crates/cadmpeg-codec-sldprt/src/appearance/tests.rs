// SPDX-License-Identifier: Apache-2.0
//! Material and face-color decode tests.

use crate::test_support::tessellation::sldprt_with_body_and_display_payload;
use std::io::Cursor;

use cadmpeg_core::convert::{f32_from_f64, f64_from_index, truncate_f64_to_u8};
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};

use crate::layout::visual_states_feature_appearance_prefix as feature_visual;
use crate::test_support::appearance::material_payload;
use crate::test_support::appearance::sldprt_with_body_and_material;
use crate::test_support::container::add_solidworks_version;
use crate::test_support::container::make_block;
use crate::test_support::container::outer_header;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::cstring;
use crate::test_support::parasolid::entity51;
use crate::test_support::parasolid::face_color_definition;
use crate::test_support::parasolid::owned_triangle;
use crate::test_support::parasolid::record_face_color;
use crate::test_support::parasolid::triangle_body;
use crate::test_support::parasolid::triangle_sheet;
use crate::test_support::tessellation::face_table;
use crate::SldprtCodec;
use cadmpeg_parasolid::test_support::parasolid::entity53_color;
use cadmpeg_parasolid::test_support::parasolid::FACE_COLOR_DEFINITION_ID;

fn definitions_of_block(payload: &[u8]) -> Vec<super::AppearanceDefinition> {
    let mut source = outer_header();
    source.extend(make_block(0x43, "", payload));
    let scan = crate::test_support::container::scan(&source);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &source,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    super::definitions(&ctx, &scan).unwrap()
}

fn bound_face_color(result: &DecodeResult) -> cadmpeg_ir::topology::Color {
    use cadmpeg_ir::appearance::AppearanceTarget;

    let binding = result
        .ir()
        .model
        .appearance_bindings
        .iter()
        .find(|binding| matches!(&binding.target.entity, AppearanceTarget::Face(_)))
        .expect("face binding");
    result
        .ir()
        .model
        .appearances
        .iter()
        .find(|appearance| appearance.id == binding.appearance)
        .unwrap()
        .base_color
        .unwrap()
}

#[test]
fn appearance_from_nameless_block_keeps_source_owner() {
    let payload = material_payload("Steel", [32, 64, 128]);
    let definitions = definitions_of_block(&payload);
    assert_eq!(definitions.len(), 1);
    assert_eq!(definitions[0].source_name.as_str(), "block@8");
}

#[test]
fn appearance_definition_skips_non_empty_leading_cstring() {
    let mut payload = b"moVisualProperties_c".to_vec();
    payload.extend_from_slice(&[10, 20, 30, 0]);
    payload.extend_from_slice(&0_u32.to_le_bytes());
    payload.extend_from_slice(&0x00c0_c0c0_u32.to_le_bytes());
    payload.extend_from_slice(&cstring("prefix"));
    payload.extend_from_slice(&cstring("Brass"));
    let definitions = definitions_of_block(&payload);
    assert_eq!(definitions.len(), 1);
    assert_eq!(definitions[0].name, "Brass");
    assert_eq!(definitions[0].packed_hex, "001e140a");
}

fn display_table(x: f32) -> Vec<u8> {
    face_table([x, 0.0, 0.0, x + 1.0, 0.0, x, 0.0, 1.0, x])
}

fn display_class(out: &mut Vec<u8>, name: &str) {
    out.extend_from_slice(&[0xff, 0xff, 0x01, 0x00]);
    out.extend_from_slice(&u16::try_from(name.len()).unwrap().to_le_bytes());
    out.extend_from_slice(name.as_bytes());
}

fn inline_display_appearance(name: &str, rgb: [u8; 3]) -> Vec<u8> {
    let payload = material_payload(name, rgb);
    let mut out = vec![0x33, 0x80];
    out.extend_from_slice(&payload[b"moVisualProperties_c".len()..]);
    out
}

fn feature_visual_record(source_id: u32, timestamp: u32, rgb: [u8; 3]) -> Vec<u8> {
    let mut record = vec![0; feature_visual::LEN];
    for (offset, value) in [
        (feature_visual::PRELUDE, 0),
        (feature_visual::FEATURE_SOURCE_ID, source_id),
        (feature_visual::FEATURE_TIMESTAMP, timestamp),
        (
            feature_visual::SELECTOR_ONE_A,
            feature_visual::SELECTOR_ONE_A_VALUE,
        ),
        (
            feature_visual::SELECTOR_ONE_B,
            feature_visual::SELECTOR_ONE_B_VALUE,
        ),
        (
            feature_visual::SELECTOR_TWO,
            feature_visual::SELECTOR_TWO_VALUE,
        ),
    ] {
        record[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    record[feature_visual::INSTANCE_PREFIX
        ..feature_visual::INSTANCE_PREFIX + feature_visual::INSTANCE_PREFIX_VALUE.len()]
        .copy_from_slice(&feature_visual::INSTANCE_PREFIX_VALUE);
    record[feature_visual::MARKER..feature_visual::MARKER + feature_visual::MARKER_VALUE.len()]
        .copy_from_slice(&feature_visual::MARKER_VALUE);
    let packed = u32::from(rgb[0]) | (u32::from(rgb[1]) << 8) | (u32::from(rgb[2]) << 16);
    record[feature_visual::PACKED_COLOR..feature_visual::PACKED_COLOR + 4]
        .copy_from_slice(&packed.to_le_bytes());
    record
}

fn framed_surface_reference(class: &str, source_id: u32, local_id: u32) -> Vec<u8> {
    cstring(&format!("{class},{source_id},{local_id},opaque"))
}

fn display_fixture(
    body: [u8; 3],
    faces: &[Vec<(&str, u32, u32)>],
    face_overrides: &[(usize, [u8; 3])],
    features: &[(u32, u32, [u8; 3])],
) -> Vec<u8> {
    let mut display = Vec::new();
    display_class(&mut display, "uoTempFaceTessData_c");
    display.extend(1_u32.to_le_bytes());
    display.extend(1_u32.to_le_bytes());
    for (index, references) in faces.iter().enumerate() {
        display.extend(display_table(
            f32_from_f64(f64_from_index(index).unwrap()).unwrap() * 10.0,
        ));
        for (class, source, local) in references {
            display.extend(framed_surface_reference(class, *source, *local));
        }
        for (_, rgb) in face_overrides.iter().filter(|(face, _)| *face == index) {
            display.extend(inline_display_appearance("Face override", *rgb));
        }
    }
    display_class(&mut display, "uoBodyPropInfo_c");
    display.extend(inline_display_appearance("Body default", body));

    let mut source = sldprt_with_body_and_display_payload(&triangle_body(), &display);
    if !features.is_empty() {
        let mut visual_states = Vec::new();
        display_class(&mut visual_states, "moCompFeature_c");
        for (source_id, timestamp, rgb) in features {
            visual_states.extend(feature_visual_record(*source_id, *timestamp, *rgb));
        }
        source.extend(make_block(
            0x42,
            "ThirdPtyStore/VisualStates",
            &visual_states,
        ));
    }
    source
}

fn display_colors(bytes: Vec<u8>) -> Vec<[u8; 3]> {
    use cadmpeg_ir::appearance::AppearanceTarget;

    let result = SldprtCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let colors = result
        .ir()
        .model
        .appearances
        .iter()
        .filter_map(|appearance| Some((appearance.id.clone(), appearance.base_color?)))
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut colors = result
        .ir()
        .model
        .tessellations
        .iter()
        .filter_map(|tessellation| {
            let binding = result
                .ir()
                .model
                .appearance_bindings
                .iter()
                .find(|binding| {
                    binding.target == AppearanceTarget::Tessellation(tessellation.id.clone()).into()
                })?;
            let color = colors[&binding.appearance];
            let table_index = tessellation
                .id
                .as_str()
                .rsplit(':')
                .next()
                .unwrap()
                .parse::<usize>()
                .unwrap();
            Some((
                table_index,
                [color.r(), color.g(), color.b()]
                    .map(|value| truncate_f64_to_u8((value * 255.0).round()).unwrap()),
            ))
        })
        .collect::<Vec<_>>();
    colors.sort_by_key(|(table_index, _)| *table_index);
    colors.into_iter().map(|(_, color)| color).collect()
}

const EPS_COLOR_COMPONENT: f64 = 1.0e-6;

#[test]
fn display_body_and_face_assignments_use_structural_precedence() {
    let faces = vec![Vec::new(), Vec::new(), Vec::new()];
    assert_eq!(
        display_colors(display_fixture([46, 255, 7], &faces, &[], &[])),
        [[46, 255, 7]; 3]
    );
    assert_eq!(
        display_colors(display_fixture(
            [202, 209, 238],
            &faces,
            &[(0, [247, 0, 23]), (1, [7, 15, 255])],
            &[],
        )),
        [[247, 0, 23], [7, 15, 255], [202, 209, 238]]
    );
}

#[test]
fn unresolved_history_and_display_state_do_not_bind_feature_appearances() {
    let classes = [
        "moFromSktEntSurfIdRep_c",
        "moFromSktEnt3IntSurfIdRep_c",
        "moEndFace3IntSurfIdRep_c",
    ];
    let faces = (0..12)
        .map(|index| {
            let source = match index {
                0..=5 => 36,
                6..=9 => 44,
                _ => 51,
            };
            vec![(
                classes[index % classes.len()],
                source,
                u32::try_from(index).unwrap() + 1,
            )]
        })
        .collect::<Vec<_>>();
    let features = [
        (36, 10, [236, 255, 0]),
        (44, 20, [239, 0, 0]),
        (51, 30, [7, 255, 43]),
    ];
    let expected = vec![[128; 3]; faces.len()];
    assert_eq!(
        display_colors(display_fixture([128; 3], &faces, &[], &features)),
        expected
    );
}

#[test]
fn unresolved_feature_scope_keeps_source_bound_display_colour() {
    let source = display_fixture(
        [128; 3],
        &[vec![("moFromSktEntSurfIdRep_c", 36, 1)]],
        &[],
        &[(36, 10, [236, 255, 0])],
    );
    let result = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let binding = result
        .ir()
        .model
        .appearance_bindings
        .iter()
        .find(|binding| {
            matches!(
                binding.target.entity,
                cadmpeg_ir::appearance::AppearanceTarget::Tessellation(_)
            )
        })
        .unwrap();
    let appearance = result
        .ir()
        .model
        .appearances
        .iter()
        .find(|appearance| appearance.id == binding.appearance)
        .unwrap();
    assert_eq!(
        appearance.base_color,
        Some(cadmpeg_ir::topology::Color::from_rgba8(128, 128, 128, 255))
    );
    assert_eq!(
        binding.channels.get("packed_color_hex").map(String::as_str),
        Some("00808080")
    );
    assert!(result
        .ir()
        .geometry
        .faces
        .iter()
        .all(|face| face.color.is_none()));
}

#[test]
fn face_local_wins_and_conflicting_or_missing_feature_sources_do_not_guess() {
    let faces = vec![
        vec![
            ("moFromSktEntSurfIdRep_c", 36, 1),
            ("moFromSktEntSurfIdRep_c", 36, 1),
        ],
        vec![
            ("moFromSktEntSurfIdRep_c", 36, 2),
            ("moFromSktEntSurfIdRep_c", 44, 2),
        ],
        vec![("moEndFace3IntSurfIdRep_c", 99, 1)],
    ];
    assert_eq!(
        display_colors(display_fixture(
            [128; 3],
            &faces,
            &[(0, [0, 0, 255])],
            &[(36, 10, [255, 0, 0]), (44, 20, [0, 255, 0])],
        )),
        [[0, 0, 255], [128; 3], [128; 3]]
    );
}

#[test]
fn decode_retains_visual_property_without_fabricating_body_ownership() {
    let f = sldprt_with_body_and_material(&triangle_body(), "Steel", [32, 64, 128]);
    let mut cur = Cursor::new(f);

    let result = SldprtCodec
        .decode(&mut cur, &DecodeOptions::default())
        .unwrap();

    assert!(result.ir().geometry.bodies[0].color.is_none());
    let color = result.ir().model.appearances[0].base_color.unwrap();
    assert!((color.r() - 32.0 / 255.0).abs() < EPS_COLOR_COMPONENT);
    assert!((color.g() - 64.0 / 255.0).abs() < EPS_COLOR_COMPONENT);
    assert!((color.b() - 128.0 / 255.0).abs() < EPS_COLOR_COMPONENT);
    assert_eq!(result.ir().model.appearances.len(), 1);
    assert!(result.ir().model.appearance_bindings.is_empty());
    assert_eq!(
        result.ir().model.appearances[0].name.as_deref(),
        Some("Steel")
    );
}

#[test]
fn decode_preserves_ambiguous_materials_without_fabricating_ownership() {
    let mut source = sldprt_with_body(&triangle_body());
    let mut materials = material_payload("Steel", [32, 64, 128]);
    materials.extend(material_payload("Aluminum", [160, 170, 180]));
    source.extend(make_block(0x40, "SWObjects", &materials));

    let result = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut result = cadmpeg_test_support::EditableDecodeResult::from(result);
    assert_eq!(result.ir().model.appearances.len(), 2);
    assert!(result.ir().model.appearance_bindings.is_empty());
    assert!(result
        .ir()
        .geometry
        .bodies
        .iter()
        .all(|body| body.color.is_none() && body.name.is_none()));

    let moved = result.ir_mut().geometry.points[0].position().get();
    result.ir_mut().geometry.points[0].set_position(
        cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            moved.x,
            moved.y,
            moved.z + 1.0,
        ))
        .expect("a finite position is a point"),
    );
    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        result.ir(),
        result.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    assert_eq!(regenerated.ir().model.appearances.len(), 2);
    assert_eq!(
        regenerated
            .ir()
            .model
            .appearances
            .iter()
            .filter_map(|appearance| appearance.name.as_deref())
            .collect::<Vec<_>>(),
        vec!["Steel", "Aluminum"]
    );
    assert!(regenerated.ir().model.appearance_bindings.is_empty());
}

#[test]
fn decode_binds_entity53_color_to_face() {
    let mut body_nodes = triangle_sheet(&[owned_triangle(0, 700, 0.0)]);
    face_color_definition(&mut body_nodes);
    record_face_color(&mut body_nodes, 700, 10, 900, [0.25, 0.5, 0.75]);
    let body = body_nodes.stream_body();
    let mut fixture = sldprt_with_body(&body);
    add_solidworks_version(&mut fixture, 13100);
    let mut cur = Cursor::new(fixture);
    let result = SldprtCodec
        .decode(&mut cur, &DecodeOptions::default())
        .unwrap();
    assert_eq!(
        result.report().losses.len(),
        2,
        "{:#?}",
        result.report().losses
    );
    assert!(result.report().losses.iter().any(|loss| loss.message ==
        "1 configuration state(s) are inferred from geometry partitions without native configuration definitions."));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "topology.shell-edge-unpaired"));
    let color = bound_face_color(&result);
    assert_eq!([color.r(), color.g(), color.b()], [0.25, 0.5, 0.75]);
}

#[test]
fn decode_does_not_bind_color_to_an_unemitted_face() {
    use cadmpeg_ir::appearance::AppearanceTarget;

    let mut body_nodes = triangle_sheet(&[owned_triangle(0, 700, 0.0)]);
    face_color_definition(&mut body_nodes);
    record_face_color(&mut body_nodes, 700, 10, 900, [0.25, 0.5, 0.75]);
    record_face_color(&mut body_nodes, 701, 110, 901, [0.75, 0.5, 0.25]);
    body_nodes
        .plane(200, [2.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .face(110, 901, 1, 200, true, (1, 1), 701);

    let body = body_nodes.stream_body();

    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(result.ir().model.appearances.len(), 2);
    assert_eq!(
        result
            .ir()
            .model
            .appearance_bindings
            .iter()
            .filter(|binding| matches!(&binding.target.entity, AppearanceTarget::Face(_)))
            .count(),
        1
    );
    let report =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(report.is_ok(), "{:?}", report.findings);
}

#[test]
fn decode_binds_adjacent_entity53_color_to_disc14_face() {
    let mut body_nodes = triangle_sheet(&[owned_triangle(0, 700, 0.0)]);
    face_color_definition(&mut body_nodes);
    body_nodes.record(&entity51(
        1,
        700,
        FACE_COLOR_DEFINITION_ID,
        &[10, 0, 0, 0, 0, 0],
    ));
    body_nodes.record(&entity53_color(901, [1.0, 0.125, 0.0]));
    let body = body_nodes.stream_body();
    let mut cur = Cursor::new(sldprt_with_body(&body));
    let result = SldprtCodec
        .decode(&mut cur, &DecodeOptions::default())
        .unwrap();
    let color = bound_face_color(&result);
    assert_eq!([color.r(), color.g(), color.b()], [1.0, 0.125, 0.0]);
}

#[test]
fn a_display_face_takes_the_colour_of_an_assumed_display_state_with_a_loss() {
    use crate::test_support::visual_states::{Shown, VisualStates};
    let mut display = Vec::new();
    display_class(&mut display, "uoTempFaceTessData_c");
    display.extend(1_u32.to_le_bytes());
    display.extend(1_u32.to_le_bytes());
    display.extend(display_table(0.0));
    display.extend(framed_surface_reference("moFromSktEntSurfIdRep_c", 36, 1));
    let red = [Shown::Rgb([255, 0, 0]); 2];
    let states = [(1, "A"), (2, "B")];
    for (stream, assumed) in [
        (VisualStates::single().feature(36, 10, &red[..1]), 0),
        (VisualStates::new(&[], &states).feature(36, 10, &red), 1),
    ] {
        let mut source = outer_header();
        source.extend(make_block(0x41, "Contents/DisplayLists", &display));
        source.extend(make_block(
            0x42,
            "ThirdPtyStore/VisualStates",
            &stream.bytes(),
        ));
        let scan = crate::test_support::container::scan(&source);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let (ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&source, &arena, &policy).unwrap();
        let section = scan
            .sections()
            .find(|section| section.name() == Some("Contents/DisplayLists"))
            .unwrap();
        let faces = crate::tessellation::section_display_faces(&ctx, section).unwrap();
        let features = super::feature_assignments(&ctx, &scan, &[]).unwrap();
        let eligible = [crate::brep::feature_source::FeatureSourceId::try_from(36).unwrap()];
        let resolved =
            super::resolve_display_appearances(&ctx, &features, section, &faces, &eligible.into())
                .unwrap();
        assert_eq!(resolved.by_face.len(), 1);
        assert_eq!(resolved.assumed_states.len(), assumed);
    }
}

#[test]
fn conflicting_feature_appearances_are_retained_as_unresolved_evidence() {
    use std::collections::BTreeSet;
    let faces = vec![vec![("moFromSktEntSurfIdRep_c", 36, 1)]];
    let mut display = Vec::new();
    display_class(&mut display, "uoTempFaceTessData_c");
    display.extend(1_u32.to_le_bytes());
    display.extend(1_u32.to_le_bytes());
    display.extend(display_table(0.0));
    display.extend(framed_surface_reference("moFromSktEntSurfIdRep_c", 36, 1));
    display_class(&mut display, "uoBodyPropInfo_c");
    display.extend(inline_display_appearance("Body default", [128; 3]));
    let mut visual_states = Vec::new();
    display_class(&mut visual_states, "moCompFeature_c");
    visual_states.extend(feature_visual_record(36, 10, [255, 0, 0]));
    visual_states.extend(feature_visual_record(36, 10, [0, 255, 0]));
    let mut source = outer_header();
    source.extend(make_block(0x41, "Contents/DisplayLists", &display));
    source.extend(make_block(
        0x42,
        "ThirdPtyStore/VisualStates",
        &visual_states,
    ));
    let scan = crate::test_support::container::scan(&source);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &source,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    let section = scan
        .sections()
        .find(|section| section.name() == Some("Contents/DisplayLists"))
        .unwrap();
    let display_faces = crate::tessellation::section_display_faces(&ctx, section).unwrap();
    let mut eligible = BTreeSet::new();
    eligible.insert(crate::brep::feature_source::FeatureSourceId::try_from(36).unwrap());
    let resolved = super::resolve_display_appearances(
        &ctx,
        &super::feature_assignments(&ctx, &scan, &[]).unwrap(),
        section,
        &display_faces,
        &eligible,
    )
    .unwrap();
    assert_eq!(resolved.unresolved.len(), 1);
    let unresolved = &resolved.unresolved[0];
    assert_eq!(unresolved.owner_class, "moCompFeature_c");
    assert_eq!(unresolved.identity, "36");
    assert_eq!(unresolved.appearance_index, 0);
    assert!(!unresolved.reason.is_empty());
    assert!(unresolved.source_offset > 0);
    assert!(unresolved.packed_hex.is_some());
    let _ = faces;
}

#[test]
fn appearance_utf16_name_decodes() {
    let mut payload = material_payload("x", [32, 64, 128]);
    let length = payload.len();
    payload[length - 2..].copy_from_slice(&0x0800_u16.to_le_bytes());
    assert_eq!(definitions_of_block(&payload)[0].name, "ࠀ");
}

#[test]
fn conflicting_inline_face_or_body_appearances_are_reported() {
    use std::collections::BTreeSet;
    let mut display_face = Vec::new();
    display_class(&mut display_face, "uoTempFaceTessData_c");
    display_face.extend(1_u32.to_le_bytes());
    display_face.extend(1_u32.to_le_bytes());
    display_face.extend(display_table(0.0));
    display_face.extend(inline_display_appearance("Red", [255, 0, 0]));
    display_face.extend(inline_display_appearance("Blue", [0, 0, 255]));
    let mut display_body = Vec::new();
    display_class(&mut display_body, "uoTempFaceTessData_c");
    display_body.extend(1_u32.to_le_bytes());
    display_body.extend(1_u32.to_le_bytes());
    display_body.extend(display_table(0.0));
    display_class(&mut display_body, "uoBodyPropInfo_c");
    display_body.extend(inline_display_appearance("Red", [255, 0, 0]));
    display_body.extend(inline_display_appearance("Blue", [0, 0, 255]));
    for (owner, display) in [
        ("uoTempFaceTessData_c", display_face),
        ("uoBodyPropInfo_c", display_body),
    ] {
        let mut source = outer_header();
        source.extend(make_block(0x41, "Contents/DisplayLists", &display));
        let scan = crate::test_support::container::scan(&source);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &source,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        let section = scan
            .sections()
            .find(|section| section.name() == Some("Contents/DisplayLists"))
            .unwrap();
        let faces = crate::tessellation::section_display_faces(&ctx, section).unwrap();
        let resolved =
            super::resolve_display_appearances(&ctx, &[], section, &faces, &BTreeSet::new())
                .unwrap();
        assert_eq!(resolved.unresolved.len(), 1, "{owner}");
        assert_eq!(resolved.unresolved[0].owner_class, owner);
    }
}

#[test]
fn feature_assignments_skips_inactive_configuration_visual_states() {
    let mut active_vs = Vec::new();
    display_class(&mut active_vs, "visStateKeyData_c");
    active_vs.extend(cstring("<Default>_Display"));
    display_class(&mut active_vs, "moCompFeature_c");
    active_vs.extend(feature_visual_record(36, 10, [255, 0, 0]));
    let mut inactive_vs = Vec::new();
    display_class(&mut inactive_vs, "visStateKeyData_c");
    inactive_vs.extend(cstring("<Other>_Display"));
    display_class(&mut inactive_vs, "moCompFeature_c");
    inactive_vs.extend(feature_visual_record(36, 10, [0, 255, 0]));
    let mut source = outer_header();
    source.extend(make_block(0x41, "ThirdPtyStore/VisualStates", &active_vs));
    source.extend(make_block(
        0x42,
        "ThirdPtyStore/VisualStates__ZLB",
        &inactive_vs,
    ));
    let scan = crate::test_support::container::scan(&source);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &source,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    let config =
        |id: u32, name: &str, active: bool| crate::design_read::configurations::Configuration {
            id: cadmpeg_ir::design::ids::ConfigurationId::mint(format!(
                "sldprt:model:configuration#{id}"
            ))
            .unwrap(),
            ordinal: id,
            active,
            source_index: None,
            name: Some(name.into()),
            material: None,
            properties: std::collections::BTreeMap::new(),
            bodies: Some(
                vec![cadmpeg_ir::ids::BodyId::mint(format!("sldprt:brep:body#{id}")).unwrap()]
                    .try_into()
                    .unwrap(),
            ),
            native_ref: None,
        };
    let configs = [config(1, "Default", true), config(2, "Other", false)];
    let found = super::feature_assignments(&ctx, &scan, &configs).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].packed_hex, "000000ff");
}

#[test]
fn conflicting_statements_of_a_higher_layer_leave_the_face_without_a_colour() {
    let face = vec![vec![("moFromSktEntSurfIdRep_c", 36, 1)]];
    let feature_conflict = [(36, 10, [255, 0, 0]), (36, 10, [0, 255, 0])];
    let source = display_fixture([128; 3], &face, &[], &feature_conflict);
    let scan = crate::test_support::container::scan(&source);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &source,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    let (section, faces) = scan
        .sections()
        .find_map(|section| {
            let faces = crate::tessellation::section_display_faces(&ctx, section).unwrap();
            (!faces.is_empty()).then_some((section, faces))
        })
        .unwrap();
    let features = super::feature_assignments(&ctx, &scan, &[]).unwrap();
    let eligible = [crate::brep::feature_source::FeatureSourceId::try_from(36_u32).unwrap()].into();
    let resolved =
        super::resolve_display_appearances(&ctx, &features, section, &faces, &eligible).unwrap();
    assert!(resolved.by_face.is_empty());
    let face_conflict = [(0, [0, 0, 255]), (0, [255, 0, 255])];
    assert_eq!(
        display_colors(display_fixture([128; 3], &face, &face_conflict, &[])),
        Vec::<[u8; 3]>::new()
    );
}
