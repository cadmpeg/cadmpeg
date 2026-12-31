// SPDX-License-Identifier: Apache-2.0
//! The skeleton's object streams read to their end with the decoder's exact
//! walker, and its `KeyWords` and class map take the native form.

use super::{skeleton, Body, Facts, Numbering};
use crate::test_support::cstring;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

fn streams(bodies: usize) -> Vec<(String, Vec<u8>)> {
    streams_of_kinds(&vec![false; bodies])
}

fn streams_of_kinds(sheets: &[bool]) -> Vec<(String, Vec<u8>)> {
    let numbering = Numbering::new(sheets.len(), &[]).expect("the part numbers");
    let bodies = sheets
        .iter()
        .enumerate()
        .map(|(index, &sheet)| Body::numbered("Bracket", &numbering, index, sheet))
        .collect::<Result<Vec<_>, _>>()
        .expect("bodies number");
    let (streams, dropped) = skeleton(&Facts {
        numbering,
        name: "Bracket",
        active: "Default",
        features: &[],
        bodies: &bodies,
        linear_resolution: cadmpeg_parasolid::precision::DEFAULT_LINEAR_RESOLUTION,
    })
    .expect("the skeleton writes");
    assert!(dropped.is_empty());
    streams
}

fn stream<'a>(streams: &'a [(String, Vec<u8>)], name: &str) -> &'a [u8] {
    streams
        .iter()
        .find(|(candidate, _)| candidate == name)
        .map_or_else(
            || panic!("{name} is written"),
            |(_, payload)| payload.as_slice(),
        )
}

#[test]
fn object_streams_walk_to_their_end_with_a_reconciled_class_map() {
    for bodies in [0, 1, 3] {
        let streams = streams(bodies);
        let config = stream(&streams, "Contents/Config-0");
        let resolved = stream(&streams, "Contents/Config-0-ResolvedFeatures");
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(config, &arena, &DecodePolicy::desktop())
            .expect("context");
        let count = crate::archive::resolved_count(resolved).expect("map count");
        let map = crate::archive::class_index_map(config, count, resolved, &ctx)
            .expect("class map")
            .expect("the Config-0 map reaches the ResolvedFeatures count");
        assert_eq!(map.get(&2).map(String::as_str), Some("moPart_c"));
        assert_eq!(map.get(&4).map(String::as_str), Some("moNodeName_c"));
        let version = crate::container::stated_walk_version(None, config, None);
        assert_eq!(version, Some(super::VERSION));
        let opening = crate::carchive::Opening::stated(resolved).expect("opening");
        let walk = crate::carchive::walk_configuration(&ctx, &map, resolved, opening, version, &[])
            .expect("walk");
        assert_eq!(walk.status, crate::carchive::Status::End, "{bodies} bodies");
        let marks = walk.marks.iter().filter_map(|mark| mark.owner.as_deref());
        let owners = marks.collect::<Vec<_>>();
        let expected = (1..=bodies)
            .map(|index| format!("Imported{index}"))
            .collect::<Vec<_>>();
        assert_eq!(owners, expected);
    }
}

fn keyword_ids(streams: &[(String, Vec<u8>)]) -> std::collections::BTreeMap<String, u32> {
    let keywords = stream(streams, "swXmlContents/KeyWords");
    let text = std::str::from_utf8(&keywords[1..]).expect("UTF-8");
    let document = roxmltree::Document::parse(text).expect("XML");
    document
        .root_element()
        .children()
        .filter(|node| node.is_element() && node.tag_name().name() != "Configuration")
        .map(|node| {
            let id = node.attribute("id").and_then(|id| id.parse().ok());
            (
                node.attribute("Name").unwrap_or_default().to_owned(),
                id.expect("a numeric identifier"),
            )
        })
        .collect()
}

#[test]
fn the_default_tree_takes_the_native_identifiers_and_user_objects_follow_it() {
    let (streams, walk) = extruded_top_sketch_streams();
    let ids = keyword_ids(&streams);
    let expected = [
        ("Annotations", 1),
        ("Front Plane", 2),
        ("Top Plane", 3),
        ("Right Plane", 4),
        ("Origin", 5),
        ("Lights, Cameras and Scene", 6),
        ("Design Binder", 7),
        ("Comments", 8),
        ("Solid Bodies", 9),
        ("Surface Bodies", 10),
        (super::nodes::MATERIAL.name, 11),
        ("Ambient", 12),
        ("Directional1", 13),
        ("Directional2", 14),
        ("Equations", 16),
        ("", 17),
        ("Sensors", 19),
        ("Favorites", 20),
        ("History", 21),
        ("Selection Sets", 22),
        ("Sketch1", 23),
        ("Boss-Extrude1", 24),
        ("Notes", 28),
        ("Notes1___EndTag___", 29),
        ("Markups", 30),
    ]
    .map(|(name, id)| (name.to_owned(), id));
    assert_eq!(ids, std::collections::BTreeMap::from(expected));
    let resolved = stream(&streams, "Contents/Config-0-ResolvedFeatures");
    let parameters = walk
        .parameters
        .iter()
        .map(|parameter| u32_at(resolved, parameter.value_at + 11))
        .collect::<Vec<_>>();
    assert_eq!(parameters, [25, 26, 27]);
}

fn top_sketch() -> super::sketch::Sketch {
    use super::sketch::{Curve, Dimension, DimensionClass, Operand, Point, Relation, Sketch};
    let point = |at: [f64; 2], kind: u32| Point { at, kind };
    Sketch {
        name: "Sketch1".into(),
        feature_id: 23,
        plane: crate::classification::PrincipalPlane::Top,
        points: vec![
            point([0.0, 0.0], 1),
            point([0.01, 0.0], 1),
            point([0.01, 0.01], 2),
            point([0.0, 0.01], 2),
            point([0.03, 0.0], 1),
            point([0.02, 0.0], 1),
        ],
        curves: vec![
            Curve::Line { start: 0, end: 1 },
            Curve::Arc {
                start: 1,
                end: 3,
                centre: 0,
            },
            Curve::Circle { on: 4, centre: 5 },
        ],
        relations: vec![
            Relation {
                code: 4,
                operands: vec![Operand::Line(0)],
            },
            Relation {
                code: 6,
                operands: vec![Operand::Line(0), Operand::Arc(0)],
            },
        ],
        dimensions: vec![
            Dimension {
                class: DimensionClass::Circle,
                name: "d1".into(),
                value: 0.01,
                code: 15,
                operands: vec![Operand::Arc(1)],
            },
            Dimension {
                class: DimensionClass::PointPoint,
                name: "d2".into(),
                value: 0.01,
                code: 1,
                operands: vec![Operand::Point(0), Operand::Point(1)],
            },
        ],
        chains: vec![vec![0, 1], vec![2]],
    }
}

#[test]
fn a_user_sketch_walks_to_the_end_without_a_profile_body() {
    let features = [super::Feature::Sketch(top_sketch())];
    let numbering = Numbering::new(1, &features).expect("the part numbers");
    let bodies = [Body::numbered("Bracket", &numbering, 0, false).expect("body numbers")];
    let (streams, dropped) = skeleton(&Facts {
        numbering,
        name: "Bracket",
        active: "Default",
        features: &features,
        bodies: &bodies,
        linear_resolution: cadmpeg_parasolid::precision::DEFAULT_LINEAR_RESOLUTION,
    })
    .expect("the skeleton writes");
    assert!(dropped.is_empty());
    let config = stream(&streams, "Contents/Config-0");
    let resolved = stream(&streams, "Contents/Config-0-ResolvedFeatures");
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(resolved, &arena, &DecodePolicy::desktop())
        .expect("context");
    let count = crate::archive::resolved_count(resolved).expect("map count");
    let map = crate::archive::class_index_map(config, count, resolved, &ctx)
        .expect("class map")
        .expect("the Config-0 map reaches the ResolvedFeatures count");
    let opening = crate::carchive::Opening::stated(resolved).expect("opening");
    let walk = crate::carchive::walk_configuration(
        &ctx,
        &map,
        resolved,
        opening,
        Some(super::VERSION),
        &[],
    )
    .expect("walk");
    assert_eq!(walk.status, crate::carchive::Status::End);
    let profiles = walk
        .trace
        .iter()
        .filter(|object| &*object.class == "moProfileFeature_c")
        .count();
    assert_eq!(profiles, 1);
    let chains = walk
        .trace
        .iter()
        .filter(|object| &*object.class == "moSketchChain_c")
        .count();
    assert_eq!(chains, 2, "one chain per profile chain");
    assert!(walk.sketch_profiles.is_empty());
    let marks = walk.marks.iter().filter_map(|mark| mark.owner.as_deref());
    assert_eq!(marks.collect::<Vec<_>>(), ["Imported1"]);
}

fn extruded_top_sketch_streams() -> (Vec<(String, Vec<u8>)>, crate::carchive::Walk) {
    let features = [
        super::Feature::Sketch(top_sketch()),
        super::Feature::Extrusion(super::extrude::Extrusion {
            name: "Boss-Extrude1".into(),
            feature_id: 24,
            sketch_id: 23,
            depth: 0.005,
            reversed: false,
        }),
    ];
    let (streams, dropped) = skeleton(&Facts {
        numbering: Numbering::new(0, &features).expect("the part numbers"),
        name: "Bracket",
        active: "Default",
        features: &features,
        bodies: &[],
        linear_resolution: cadmpeg_parasolid::precision::DEFAULT_LINEAR_RESOLUTION,
    })
    .expect("the skeleton writes");
    assert!(dropped.is_empty());
    let config = stream(&streams, "Contents/Config-0");
    let resolved = stream(&streams, "Contents/Config-0-ResolvedFeatures");
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(resolved, &arena, &DecodePolicy::desktop())
        .expect("context");
    let count = crate::archive::resolved_count(resolved).expect("map count");
    let map = crate::archive::class_index_map(config, count, resolved, &ctx)
        .expect("class map")
        .expect("the Config-0 map reaches the ResolvedFeatures count");
    let opening = crate::carchive::Opening::stated(resolved).expect("opening");
    let walk = crate::carchive::walk_configuration(
        &ctx,
        &map,
        resolved,
        opening,
        Some(super::VERSION),
        &[],
    )
    .expect("walk");
    assert_eq!(walk.status, crate::carchive::Status::End);
    (streams, walk)
}

fn extruded_top_sketch() -> (Vec<u8>, crate::carchive::Walk) {
    let (streams, walk) = extruded_top_sketch_streams();
    let resolved = stream(&streams, "Contents/Config-0-ResolvedFeatures").to_vec();
    (resolved, walk)
}

#[test]
fn chains_name_curves_by_the_chain_identifiers_their_records_store() {
    let (resolved, walk) = extruded_top_sketch();
    let mut head = vec![0xff, 0xff, 0x1f, 0x00, 0x03];
    head.extend([0xff; 8]);
    head.extend((-1.0_f32).to_le_bytes());
    let sketch = cstring_at(&resolved, "Sketch1");
    let records = resolved[sketch..]
        .windows(head.len())
        .enumerate()
        .filter(|(_, window)| *window == head.as_slice())
        .map(|(at, _)| sketch + at)
        .collect::<Vec<_>>();
    let sketch = top_sketch();
    let curves = &records[sketch.points.len()..sketch.points.len() + sketch.curves.len()];
    let stored = curves
        .iter()
        .map(|&record| u32_at(&resolved, record - 8))
        .collect::<Vec<_>>();
    let chains = walk
        .trace
        .iter()
        .filter(|object| &*object.class == "moSketchChain_c")
        .map(|object| {
            let count = u16::from_le_bytes([resolved[object.body], resolved[object.body + 1]]);
            (0..usize::from(count))
                .map(|index| u32_at(&resolved, object.body + 2 + 4 * index))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let expected = sketch
        .chains
        .iter()
        .map(|chain| chain.iter().map(|&curve| stored[curve]).collect::<Vec<_>>())
        .collect::<Vec<_>>();
    assert_eq!(chains, expected);
    let mut distinct = stored.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(distinct.len(), stored.len(), "{stored:?}");
    assert!(!stored.contains(&0), "{stored:?}");
}

fn class_map(streams: &[(String, Vec<u8>)]) -> std::collections::BTreeMap<u32, String> {
    let config = stream(streams, "Contents/Config-0");
    let resolved = stream(streams, "Contents/Config-0-ResolvedFeatures");
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(config, &arena, &DecodePolicy::desktop()).expect("context");
    let count = crate::archive::resolved_count(resolved).expect("map count");
    crate::archive::class_index_map(config, count, resolved, &ctx)
        .expect("class map")
        .expect("the Config-0 map reaches the ResolvedFeatures count")
}

#[test]
fn a_sheet_body_takes_the_surface_body_class() {
    let streams = streams_of_kinds(&[false, true]);
    let classes = class_map(&streams);
    for class in ["moCompSolidBody_c", "moCompSurfaceBody_c"] {
        assert!(classes.values().any(|name| name == class), "{class}");
    }
    let config = stream(&streams, "Contents/Config-0");
    let resolved = stream(&streams, "Contents/Config-0-ResolvedFeatures");
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(config, &arena, &DecodePolicy::desktop()).expect("context");
    let version = crate::container::stated_walk_version(None, config, None);
    let count = crate::archive::resolved_count(resolved).expect("map count");
    let map = crate::archive::class_index_map(config, count, resolved, &ctx)
        .expect("class map")
        .expect("the Config-0 map reaches the ResolvedFeatures count");
    let opening = crate::carchive::Opening::stated(resolved).expect("opening");
    let walk = crate::carchive::walk_configuration(&ctx, &map, resolved, opening, version, &[])
        .expect("walk");
    assert_eq!(walk.status, crate::carchive::Status::End);
}

fn cstring_at(bytes: &[u8], text: &str) -> usize {
    let needle = cstring(text);
    bytes
        .windows(needle.len())
        .position(|window| window == needle)
        .unwrap_or_else(|| panic!("{text} is written"))
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("four bytes"))
}

#[test]
fn the_right_plane_keeps_the_signs_of_its_zeros() {
    let streams = streams(0);
    let resolved = stream(&streams, "Contents/Config-0-ResolvedFeatures");
    let rotation = [-0.0, 0.0, 1.0, -0.0, 1.0, 0.0, -1.0, 0.0, 0.0]
        .map(f64::to_le_bytes)
        .concat();
    assert!(resolved
        .windows(rotation.len())
        .any(|window| window == rotation));
}

#[test]
fn the_keywords_of_a_sketch_state_its_dimensions() {
    let (streams, _) = extruded_top_sketch_streams();
    let keywords = stream(&streams, "swXmlContents/KeyWords");
    let text = std::str::from_utf8(&keywords[1..]).expect("UTF-8");
    let document = roxmltree::Document::parse(text).expect("XML");
    let sketch = document
        .descendants()
        .find(|node| node.attribute("Name") == Some("Sketch1"))
        .expect("the sketch");
    let dimensions = sketch
        .children()
        .map(|node| (node.attribute("Name"), node.text()))
        .collect::<Vec<_>>();
    assert_eq!(
        dimensions,
        [(Some("d1"), Some("<MOD-DIAM>10")), (Some("d2"), Some("10"))]
    );
}
