// SPDX-License-Identifier: Apache-2.0

use super::{ElementMapGroup, ElementMapNode, ElementMapNodes, ElementMappedName, NameResolver};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::Codec;

#[test]
fn child_map_reference_is_rejected_by_complete_cadir_admission() {
    let mut ir = crate::FcstdCodec
        .decode(
            &mut std::io::Cursor::new(crate::test_support::test_archive::GEOMETRY),
            &cadmpeg_ir::DecodeOptions::default(),
        )
        .expect("geometry fixture decodes")
        .ir()
        .clone();
    let namespace = ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("fcstd"));
    let mut maps = namespace
        .arena_as::<serde_json::Value>("element_maps")
        .expect("element maps");
    let mut changed = false;
    'maps: for map in &mut maps {
        let Some(nodes) = map["maps"].as_array_mut() else {
            continue;
        };
        for node in nodes {
            let Some(groups) = node["groups"].as_array_mut() else {
                continue;
            };
            for group in groups {
                let Some(children) = group["children"].as_array_mut() else {
                    continue;
                };
                for child in children {
                    let Some(descriptor) = child.as_str().map(str::to_owned) else {
                        continue;
                    };
                    let mut fields = descriptor
                        .split_ascii_whitespace()
                        .map(str::to_owned)
                        .collect::<Vec<_>>();
                    if fields.len() < 5 {
                        continue;
                    }
                    fields[4] = "-1".to_owned();
                    *child = cadmpeg_core::json!(fields.join(" "));
                    changed = true;
                    break 'maps;
                }
            }
        }
    }
    assert!(
        changed,
        "geometry fixture must contain a child-map descriptor"
    );
    namespace
        .set_arena(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            "element_maps",
            &maps,
        )
        .expect("mutated element-map arena");
    let json = json::to_string(&ir).expect("serialize mutated CADIR");
    let reparsed =
        cadmpeg_ir::CadIr::from_json(&json).expect("complete CADIR document remains parseable");
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("validation context");
    let findings = crate::FcstdCodec
        .validate_native(&ctx, &reparsed, None)
        .expect("validation fits service policy");
    assert!(
        findings.iter().any(|finding| {
            finding.message.contains("mapIndex")
                && finding.check == cadmpeg_ir::report::check::Check::NativeLinks
        }),
        "invalid child mapIndex was not reported: {findings:#?}"
    );
}

#[test]
fn topology_binding_preserves_empty_indexed_name_slots() {
    let mapped_name = || ElementMappedName {
        encoded: ";stable.0".into(),
        resolved: Some("stable".into()),
        string_ids: Vec::new(),
        topology_ids: Vec::new(),
    };
    let group = ElementMapGroup {
        indexed_name: "Edge".into(),
        children: Vec::new(),
        names: vec![Vec::new(), vec![mapped_name()], Vec::new()],
    };
    let mut nodes = ElementMapNodes::try_from(vec![ElementMapNode {
        map_id: 0,
        groups: vec![group],
    }])
    .expect("valid name group");
    nodes.bind_root_topology("Edge", 1, "edge-first-placement");
    nodes.bind_root_topology("Edge", 2, "unmapped-edge");
    nodes.bind_root_topology("Edge", 1, "edge-second-placement");
    let group = &nodes.root().groups[0];

    assert_eq!(
        group.names[1][0].topology_ids,
        ["edge-first-placement", "edge-second-placement"]
    );
}

#[test]
fn a_name_resolves_through_the_first_child_that_holds_it() {
    let name = |encoded: &str| {
        vec![ElementMappedName {
            encoded: encoded.to_owned(),
            resolved: None,
            string_ids: Vec::new(),
            topology_ids: Vec::new(),
        }]
    };
    let node = |children: &[&str], names| ElementMapNode {
        map_id: 0,
        groups: vec![ElementMapGroup {
            indexed_name: "Face".to_owned(),
            children: children.iter().map(|child| (*child).to_owned()).collect(),
            names,
        }],
    };
    let maps = ElementMapNodes::try_from(vec![
        node(&[], vec![Vec::new(), name("a"), name("b")]),
        node(&["1 0 2 0 1 ;m 0"], Vec::new()),
        node(
            &[
                "7 6 1 0 0 0 0",
                "1 2 2 0 2 ;t 0",
                "4 0 5 0 0 ;u 0",
                "1 9 0 0 0 0 0",
            ],
            vec![Vec::new(), name("own")],
        ),
    ])
    .expect("element maps");
    let names = NameResolver::new(&maps);
    let resolved: Vec<_> = (0..=9)
        .map(|index| names.resolve("Face", index).unwrap_or_default())
        .collect();
    assert_eq!(
        resolved,
        ["", "own", "Face5;u", "a;m;t", "b;m;t", "Face8;u", "", "Face7", "", ""]
    );
    assert_eq!(names.resolve("Edge", 1), None);
}
