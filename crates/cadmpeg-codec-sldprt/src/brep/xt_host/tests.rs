// SPDX-License-Identifier: Apache-2.0
//! Identity scoping of the body streams one site decodes together.

use std::collections::BTreeSet;

use crate::test_support::parasolid as syn;

fn keyed_triangle_stream() -> Vec<u8> {
    let mut nodes = syn::triangle_nodes();
    syn::face_key_attribute(&mut nodes, 10, 0x4173_00a6);
    syn::parasolid_with_body(
        syn::PLAIN_DESCRIPTION,
        syn::BODY_SCHEMA,
        &nodes.stream_body(),
    )
}

#[test]
fn two_body_streams_of_one_site_mint_distinct_identities() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let first = keyed_triangle_stream();
    let second = keyed_triangle_stream();
    let first_header = crate::parasolid::stream_header(&first)
        .expect("header reads")
        .expect("transmit header");
    let second_header = crate::parasolid::stream_header(&second)
        .expect("header reads")
        .expect("transmit header");
    let decoded = super::decode_bodies(
        &ctx,
        &[
            super::BodyStream::new(
                &first,
                &first_header,
                cadmpeg_ir::stream_name!("parasolid@0"),
            ),
            super::BodyStream::new(
                &second,
                &second_header,
                cadmpeg_ir::stream_name!("parasolid@1"),
            ),
        ],
        &cadmpeg_ir::stream_name!("parasolid"),
    )
    .expect("both streams decode");
    let model = &decoded;
    assert_eq!(model.faces.len(), 2);
    assert!(!model.attributes.is_empty());
    let mut ids = BTreeSet::new();
    let all = model
        .faces
        .iter()
        .map(|face| face.id.as_str())
        .chain(model.edges.iter().map(|edge| edge.id.as_str()))
        .chain(model.curves.iter().map(|curve| curve.id.as_str()))
        .chain(model.surfaces.iter().map(|surface| surface.id.as_str()))
        .chain(
            model
                .attributes
                .iter()
                .map(|attribute| attribute.id.as_str()),
        );
    for id in all {
        assert!(ids.insert(id), "{id} repeats");
    }
}

fn triangle_with_refused_cone() -> Vec<u8> {
    let mut nodes = syn::triangle_nodes();
    nodes.cone(
        200,
        [0.0; 3],
        [0.0, 0.0, 1.0],
        1.0,
        -0.6,
        0.8,
        [1.0, 0.0, 0.0],
    );
    syn::parasolid_with_body(
        syn::PLAIN_DESCRIPTION,
        syn::BODY_SCHEMA,
        &nodes.stream_body(),
    )
}

#[test]
fn records_at_one_offset_of_two_streams_of_one_section_are_two_parts() {
    use cadmpeg_ir::SourceFidelity;
    let stream = triangle_with_refused_cone();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, root) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&stream, &arena, &policy)
            .expect("test root is admitted");
    let header = crate::parasolid::stream_header(&stream)
        .expect("header reads")
        .expect("transmit header");
    let section = cadmpeg_ir::stream_name!("Config-0-FeatureBodies");
    let mut given_up = Vec::new();
    for part_stream in [
        cadmpeg_ir::stream_name!("Config-0-FeatureBodies@0"),
        cadmpeg_ir::stream_name!("Config-0-FeatureBodies@20"),
    ] {
        let decoded = super::decode_bodies(
            &ctx,
            &[super::BodyStream::new(
                &stream,
                &header,
                part_stream.clone(),
            )],
            &section,
        )
        .expect("the stream decodes");
        let [part] = &decoded.given_up[..] else {
            panic!("one record part: {:?}", decoded.given_up);
        };
        assert_eq!(part.kind(), "parasolid-record");
        assert_eq!(part.stream(), Some(&part_stream));
        given_up.push(part.clone());
    }
    assert_ne!(given_up[0].id(), given_up[1].id());
    let mut ir = cadmpeg_ir::CadIr::empty();
    let mut fidelity = SourceFidelity::for_root(root);
    for part in given_up {
        part.commit(&ctx, &mut ir, &mut fidelity)
            .expect("each part commits once");
    }
}

fn spindle_torus_brep(major: f64, points: &[[f64; 3]]) -> crate::brep::site::Brep {
    decode_streams(&[spindle_torus_stream(major, points)])
}

/// The bodies that `streams` of one section hold.
fn decode_streams(streams: &[Vec<u8>]) -> crate::brep::site::Brep {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let headers = streams.iter().map(|stream| {
        let header = crate::parasolid::stream_header(stream).expect("header reads");
        header.expect("transmit header")
    });
    let headers = headers.collect::<Vec<_>>();
    let names = [
        cadmpeg_ir::stream_name!("parasolid@0"),
        cadmpeg_ir::stream_name!("parasolid@1"),
    ];
    let bodies = streams.iter().zip(&headers).zip(names);
    let bodies =
        bodies.map(|((stream, header), name)| super::BodyStream::new(stream, header, name));
    let bodies = bodies.collect::<Vec<_>>();
    super::decode_bodies(&ctx, &bodies, &cadmpeg_ir::stream_name!("parasolid"))
        .expect("the streams decode")
}

fn spindle_torus_stream(major: f64, points: &[[f64; 3]]) -> Vec<u8> {
    use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;
    const POLE: u16 = 100;
    let mut nodes = XtNodes::new();
    nodes
        .body(2, 3, 3, 5)
        .region(5, 2, 3, (1, 1), b'S')
        .shell(3, 2, 5, 10);
    nodes.torus(4, [0.0; 3], [0.0, 0.0, 1.0], major, 0.005, [1.0, 0.0, 0.0]);
    for (i, point) in points.iter().enumerate() {
        let id = 10 + u16::try_from(i).unwrap() * 10;
        let next = if i + 1 == points.len() { 1 } else { id + 10 };
        let previous = if i == 0 { 1 } else { id - 10 };
        nodes.face(id, 3, id + 1, 4, true, (next, previous), 1);
        let pole_loop = if points.len() > 1 { id + 5 } else { 1 };
        nodes.loop_(id + 1, id + 2, id, pole_loop);
        nodes
            .fin(id + 2, id + 1, id + 2, id + 2, id + 3, 1, 1, true)
            .byte_at(22, b'?');
        nodes.vertex(id + 3, id + 2, id + 4).point(id + 4, *point);
        if points.len() > 1 {
            nodes.loop_(id + 5, id + 6, id, 1);
            nodes
                .fin(id + 6, id + 5, id + 6, id + 6, POLE, 1, 1, true)
                .byte_at(22, b'?');
        }
    }
    if points.len() > 1 {
        nodes
            .vertex(POLE, 16, POLE + 1)
            .point(POLE + 1, [0.0, 0.0, 0.004]);
    }
    syn::parasolid_with_body(
        syn::PLAIN_DESCRIPTION,
        syn::BODY_SCHEMA,
        &nodes.stream_body(),
    )
}

#[test]
fn the_spindle_tori_of_two_streams_with_one_key_keep_two_sheets() {
    let stream = || spindle_torus_stream(0.003, &[[0.008, 0.0, 0.0]]);
    let brep = decode_streams(&[stream(), stream()]);
    let [first, second] = &brep.surfaces[..] else {
        panic!("one torus for each stream");
    };
    assert_eq!(first.id.key_str(), second.id.key_str());
    assert_eq!(brep.procedural_surfaces.len(), 2);
    assert!(!has_loss(
        &brep,
        crate::loss::SldprtLossCode::SurfaceTorusSheetUnresolved
    ));
}

fn has_loss(brep: &crate::brep::site::Brep, code: crate::loss::SldprtLossCode) -> bool {
    let target = code.note("").code;
    brep.losses.iter().any(|loss| loss.code == target)
}

#[test]
fn spindle_torus_selects_outer_and_inner_sheets_for_both_major_signs() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    for major in [0.003, -0.003] {
        for (point, expected) in [([0.008, 0.0, 0.0], true), ([0.002, 0.0, 0.0], false)] {
            let brep = spindle_torus_brep(major, &[point]);
            assert_eq!(brep.faces.len(), 1);
            assert_eq!(brep.procedural_surfaces.len(), 1);
            let key = |id: &str| id.rsplit_once('#').map(|(_, key)| key.to_owned());
            let surface = key(brep.surfaces[0].id.as_str()).unwrap();
            assert_eq!(
                key(brep.procedural_surfaces[0].id.as_str()),
                Some(format!("brep:{surface}"))
            );
            assert!(matches!(
                brep.procedural_surfaces[0].definition(),
                ProceduralSurfaceDefinition::DegenerateTorus { select_outer }
                    if *select_outer == expected
            ));
            assert!(!has_loss(
                &brep,
                crate::loss::SldprtLossCode::SurfaceTorusSheetUnresolved
            ));
            assert!(!has_loss(
                &brep,
                crate::loss::SldprtLossCode::SurfaceTorusSheetAssumed
            ));
        }
    }
}

#[test]
fn spindle_torus_outside_both_tolerances_reports_assumed_sheet() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    let brep = spindle_torus_brep(0.003, &[[0.0081, 0.0, 0.0]]);
    assert_eq!(brep.procedural_surfaces.len(), 1);
    assert!(matches!(
        brep.procedural_surfaces[0].definition(),
        ProceduralSurfaceDefinition::DegenerateTorus { select_outer: true }
    ));
    assert!(has_loss(
        &brep,
        crate::loss::SldprtLossCode::SurfaceTorusSheetAssumed
    ));
}

#[test]
fn spindle_torus_faces_on_different_sheets_report_unresolved() {
    let brep = spindle_torus_brep(0.003, &[[0.008, 0.0, 0.0], [0.002, 0.0, 0.0]]);
    assert_eq!(brep.faces.len(), 2, "{:?}", brep.losses);
    assert!(brep.procedural_surfaces.is_empty());
    assert!(has_loss(
        &brep,
        crate::loss::SldprtLossCode::SurfaceTorusSheetUnresolved
    ));
    assert!(brep
        .losses
        .iter()
        .any(|loss| loss.message.contains("outer sheet") && loss.message.contains("inner sheet")));
}

#[test]
fn spindle_torus_with_only_pole_boundary_reports_unresolved() {
    let brep = spindle_torus_brep(0.003, &[[0.0, 0.0, 0.004]]);
    assert_eq!(brep.faces.len(), 1);
    assert!(brep.procedural_surfaces.is_empty());
    assert!(has_loss(
        &brep,
        crate::loss::SldprtLossCode::SurfaceTorusSheetUnresolved
    ));
    assert!(brep.losses.iter().any(|loss| loss
        .message
        .contains("no boundary point away from the poles")));
}

#[test]
fn ring_torus_stays_plain_without_sheet_losses() {
    let brep = spindle_torus_brep(0.007, &[[0.012, 0.0, 0.0]]);
    assert_eq!(brep.faces.len(), 1);
    assert!(brep.procedural_surfaces.is_empty());
    assert!(!has_loss(
        &brep,
        crate::loss::SldprtLossCode::SurfaceTorusSheetUnresolved
    ));
    assert!(!has_loss(
        &brep,
        crate::loss::SldprtLossCode::SurfaceTorusSheetAssumed
    ));
}

#[test]
fn the_decode_of_a_body_stream_retains_no_copy_of_it() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let stream = keyed_triangle_stream();
    let header = crate::parasolid::stream_header(&stream)
        .expect("header reads")
        .expect("transmit header");
    let before = ctx.usage().retained;
    super::decode_bodies(
        &ctx,
        &[super::BodyStream::new(
            &stream,
            &header,
            cadmpeg_ir::stream_name!("parasolid@0"),
        )],
        &cadmpeg_ir::stream_name!("parasolid"),
    )
    .expect("the stream decodes");
    let retained = usize::try_from(ctx.usage().retained - before).expect("a size");
    assert!(retained < stream.len(), "{retained} of {}", stream.len());
}
