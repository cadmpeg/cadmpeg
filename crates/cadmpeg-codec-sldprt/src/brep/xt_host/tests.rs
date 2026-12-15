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

/// A triangle sheet with a CONE whose half-angle sine is negative: the decode
/// gives the CONE up as a `parasolid-record` part.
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

/// Two streams of one section, each decoded as its own site, give up their
/// records at one stream offset as two parts, which one model commits.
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
