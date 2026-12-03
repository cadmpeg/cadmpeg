// SPDX-License-Identifier: Apache-2.0
//! Configuration sketch states bind the profile bodies of a whole archive
//! walk (spec §2.3).

use std::io::Cursor;

use crate::design_read::nodes::Role;
use crate::design_read::DesignRead;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::CadIr;

use crate::resolved_features::profiles::ExactProfiles;
use crate::test_support::container::{make_block, scan};
use crate::test_support::history::sldprt_with_nested_sketch_profiles;
use crate::test_support::native::sldprt_native;
use crate::test_support::parasolid::triangle_body;
use crate::SldprtCodec;

/// A decoded part whose lane holds two nested sketch streams after the name of
/// `Sketch1`, so its interval holds both, and a profile body held by
/// `Sketch1`'s object that binds the second.
fn decoded() -> (CadIr, cadmpeg_ir::SourceFidelity, ExactProfiles, Vec<u8>) {
    let mut file = sldprt_with_nested_sketch_profiles(&triangle_body(), 2);
    file.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Configuration Name="Default" id="0" SourceIndex="0"/><Sketch Name="Sketch1" Type="Sketch" id="0"/></Keywords>"#,
    ));
    let stream = scan(&file)
        .sections()
        .find(|section| {
            section
                .name()
                .is_some_and(|name| name.ends_with("ResolvedFeatures"))
        })
        .and_then(|section| section.ps_streams().get(1).map(|stream| stream.offset))
        .unwrap();
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(file.clone()), &DecodeOptions::default())
        .unwrap();
    let (ir, _, fidelity) = decoded.into_parts();
    let native = sldprt_native(&ir);
    let lane = &native.feature_input_lanes[0];
    let name = lane
        .names
        .iter()
        .find(|name| name.value == "Sketch1")
        .unwrap();
    let start = usize::try_from(name.offset).unwrap();
    let mut exact = ExactProfiles::default();
    exact.insert(
        &lane.id,
        vec![crate::carchive::SketchProfile {
            stream,
            owner_start: start,
            owner_end: start + 1,
        }],
    );
    (ir, fidelity, exact, file)
}

/// `ir` with its configuration sketch states projected with `exact`.
fn projected(
    ir: &CadIr,
    annotations: &cadmpeg_ir::Annotations,
    exact: &ExactProfiles,
    file: &[u8],
) -> DesignRead {
    let native = sldprt_native(ir);
    let bytes = native
        .feature_input_lanes
        .iter()
        .flat_map(|lane| lane.native_payload.iter().copied())
        .collect::<Vec<_>>();
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).unwrap();
    let mut projected = ir.clone();
    let configurations =
        crate::design_read::configurations::read(&native.feature_histories).unwrap();
    let nodes = crate::design_read::nodes::read(
        &native.feature_histories,
        &crate::resolved_features::datums::Datums::default(),
        &native.feature_input_lanes,
    )
    .unwrap();
    let configuration_nodes = configurations
        .iter()
        .map(|configuration| (configuration.id.clone(), nodes.clone()))
        .collect();
    let mut read = DesignRead {
        nodes,
        configuration_nodes,
        configurations,
        ..DesignRead::default()
    };
    let mut source_annotations = annotations.clone();
    let projected_sketches = crate::resolved_features::sketch_projection::sketches(
        &ctx,
        &scan(file),
        &mut source_annotations,
        &mut Vec::new(),
        &mut Vec::new(),
    )
    .unwrap();
    read.sketches = projected_sketches.sketches;
    read.sketch_entities = projected_sketches.entities;
    read.sketch_constraints = projected_sketches.constraints;
    super::project_configuration_sketch_states_with_cache(
        &ctx,
        &mut projected,
        crate::history::configuration::ConfigurationSketchSources {
            read: &mut read,
            histories: &native.feature_histories,
            exact,
        },
        crate::resolved_features::lane_cache::CachedLanes {
            lanes: &native.feature_input_lanes,
            context: crate::resolved_features::lane_cache::CachedLaneContext::default(),
        },
        &mut annotations.clone(),
        &mut crate::resolved_features::compact_reference_planes::PlaneBindings::default(),
    )
    .unwrap();
    read
}

fn sketch1_binding(read: &DesignRead) -> Option<cadmpeg_ir::design::ids::SketchId> {
    let nodes = &read.configuration_nodes[&read.configurations[0].id];
    let node = nodes
        .iter()
        .find(|node| node.name.as_deref() == Some("Sketch1"))
        .unwrap();
    match &node.role {
        Role::Sketch(sketch) => sketch.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_configuration_binds_the_profile_body_the_interval_rule_leaves_unbound() {
    let (ir, fidelity, exact, file) = decoded();
    let annotations = fidelity.annotations;
    assert_eq!(
        sketch1_binding(&projected(
            &ir,
            &annotations,
            &ExactProfiles::default(),
            &file
        )),
        None
    );
    let bound = sketch1_binding(&projected(&ir, &annotations, &exact, &file)).unwrap();
    assert!(bound.as_str().ends_with(":1:0"), "{bound:?}");
}
