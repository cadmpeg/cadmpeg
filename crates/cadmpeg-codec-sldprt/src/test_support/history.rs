// SPDX-License-Identifier: Apache-2.0
//! Synthetic feature-history and `ResolvedFeatures` payload builders for crate tests.

use super::container::make_block;
use super::container::sldprt_with_body;
use super::container::zlib;
use super::parasolid::arc_sketch_body;
use super::parasolid::circular_sketch_body;
use super::parasolid::nurbs_sketch_body;
use super::parasolid::parasolid_with_body;
use super::parasolid::triangle_body;
use crate::records::{Feature, FeatureHistory, FeatureInputLane, FeatureSource};
use std::collections::BTreeMap;

use crate::records::{
    FeatureInputComponentPathEntry, FeatureInputSurfaceSelection, FeatureInputSurfaceSelectionKind,
};

/// The feature-input lane `id` with no configuration, payload or records.
pub(crate) fn bare_lane(id: &str) -> FeatureInputLane {
    FeatureInputLane {
        id: id.into(),
        configuration: None,
        native_payload: Vec::new().into(),
        classes: Vec::new(),
        names: Vec::new(),
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    }
}

/// The history `history` that holds `features` and states nothing else.
pub(crate) fn history(features: Vec<Feature>) -> FeatureHistory {
    FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features,
    }
}

/// The record `id` of the history `history`, a `Feature` element named after
/// its identity that states no source id, class, parameter or content.
pub(crate) fn bare_feature(id: &str) -> Feature {
    Feature {
        id: id.into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: None,
        ordinal: 0,
        name: id.into(),
        kind: "Feature".into(),
        input_class: None,
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    }
}

/// A bare record whose source id and ordinal are both `source`.
pub(crate) fn classed_feature(id: &str, source: u32, class: Option<&str>) -> Feature {
    Feature {
        source_id: FeatureSource::from_value(source),
        ordinal: source,
        input_class: class.map(Into::into),
        ..bare_feature(id)
    }
}

pub(crate) fn sldprt_with_keyword_classes(
    keywords: &[u8],
    classes: &[(&str, &str, u32)],
) -> Vec<u8> {
    super::container::native_envelope_fixture(&with_history(
        sldprt_with_body(&triangle_body()),
        keywords,
        classes,
    ))
}

/// A triangle body with the keyword history `keywords`.
pub(crate) fn sldprt_with_keywords(keywords: &[u8]) -> Vec<u8> {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x42, "swXmlContents/KeyWords", keywords));
    source
}

/// `source` with the keyword history `keywords` and a lane that declares
/// `classes`.
pub(crate) fn with_history(
    mut source: Vec<u8>,
    keywords: &[u8],
    classes: &[(&str, &str, u32)],
) -> Vec<u8> {
    source.extend(make_block(0x42, "swXmlContents/KeyWords", keywords));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(classes),
    ));
    source
}

pub(crate) fn revolution_axis_reference(
    source: u32,
    handle_count: usize,
    padding: usize,
    values: &[f64],
    trailing_zeros: usize,
    declared_boundary: bool,
) -> Vec<u8> {
    assert!((2..=3).contains(&handle_count));
    assert!([0, 4, 8].contains(&padding));
    let mut payload = vec![0; 32];
    payload.extend_from_slice(&source.to_le_bytes());
    payload.extend_from_slice(&1_u32.to_le_bytes());
    payload.extend_from_slice(&0x8001_u16.to_le_bytes());
    payload.extend_from_slice(&0_u16.to_le_bytes());
    payload.extend_from_slice(&[0xff; 4]);
    payload.extend_from_slice(&[0; 16]);
    for _ in 0..handle_count {
        payload.extend_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
    }
    payload.extend_from_slice(&0_u32.to_le_bytes());
    payload.extend_from_slice(&1_u32.to_le_bytes());
    payload.resize(payload.len() + padding, 0);
    for value in values {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.resize(payload.len() + trailing_zeros, 0);
    if declared_boundary {
        payload.extend_from_slice(&resolved_feature_classes_with_ids(&[(
            "moProfileFeature_c",
            "Sketch2",
            2,
        )]));
    } else {
        payload.extend_from_slice(&0x8002_u16.to_le_bytes());
    }
    payload
}

pub(crate) fn sldprt_with_body_and_history(body: &[u8]) -> Vec<u8> {
    let mut f = sldprt_with_body(body);
    f.extend(make_block(0x42, "swXmlContents/KeyWords", br#"<Keywords Name="Bracket"><Configuration Name="Default" SourceIndex="0" Material="Steel" DisplayState="Shaded"/><Extrusion Name="Boss" Type="BossExtrude" id="7" Scope="Body1"><Dimension Name="Depth">12.5mm</Dimension><EquationDrivenCurve Name="Profile" id="8"/></Extrusion></Keywords>"#));
    f
}

pub(crate) fn resolved_features_payload(codes: &[u32]) -> Vec<u8> {
    resolved_features_payload_with_names(codes, &["Sketch1", "Boss-Extrude1", "D1"])
}

pub(crate) fn resolved_features_payload_with_names(codes: &[u32], names: &[&str]) -> Vec<u8> {
    resolved_features_payload_with_names_and_relation(codes, names, "sgPntPntDist")
}

pub(crate) fn resolved_feature_classes_with_ids(entries: &[(&str, &str, u32)]) -> Vec<u8> {
    let mut payload = Vec::new();
    for (class, name, object_id) in entries {
        payload.extend_from_slice(&[0xff, 0xff, 0x01, 0x00]);
        payload.extend_from_slice(
            &(u16::try_from(class.len()).expect("length fits u16")).to_le_bytes(),
        );
        payload.extend_from_slice(class.as_bytes());
        payload.extend_from_slice(&[
            0x04,
            0x80,
            0xff,
            0xfe,
            0xff,
            u8::try_from(name.len()).expect("length fits u8"),
        ]);
        for unit in name.encode_utf16() {
            payload.extend_from_slice(&unit.to_le_bytes());
        }
        payload.extend_from_slice(&[0; 8]);
        payload.extend_from_slice(&object_id.to_le_bytes());
    }
    payload
}

/// Named feature objects, each a class declaration, a name object, a
/// named-object header with its empty string, and a feature-object block with
/// no inputs whose suppression flag is the entry's last field (`sldprt.md`
/// §2.3).
pub(crate) fn resolved_feature_objects(entries: &[(&str, &str, u32, u16)]) -> Vec<u8> {
    let mut payload = Vec::new();
    for &(class, name, object_id, flag) in entries {
        payload.extend(resolved_feature_classes_with_ids(&[(
            class, name, object_id,
        )]));
        payload.extend_from_slice(&[0; 4]);
        payload.extend_from_slice(&[0xff, 0xfe, 0xff, 0x00]);
        payload.extend_from_slice(&[0; 12]);
        payload.extend_from_slice(&flag.to_le_bytes());
        payload.extend_from_slice(&[0; 6]);
        payload.extend_from_slice(&[0; 35]);
        payload.extend_from_slice(&[0xff, 0xfe, 0xff, 0x00]);
        payload.extend_from_slice(&[0x00, 0xff, 0xff, 0x00, 0x00]);
        payload.extend_from_slice(&[0; 64]);
    }
    payload
}

/// The end of a feature-object block: `head`, the bytes from the end of its
/// inputs to its fixed bytes, then the fixed bytes, the +55 string and the
/// block tail (`sldprt.md` §2.3).
pub(crate) fn in_place_block(head: &[u8]) -> Vec<u8> {
    let mut bytes = head.to_vec();
    bytes.extend([0; 35]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend([0x00, 0xff, 0xff, 0x00, 0x00]);
    bytes.extend([0; 64]);
    bytes
}

/// A named object `name` with the identifier `object_id` whose block holds
/// one input written in place, an object of a class that it declares with the
/// body `input`, and ends with [`in_place_block`] of `head`.
pub(crate) fn in_place_feature(name: &str, object_id: u32, input: &[u8], head: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0x04, 0x80, 0xff, 0xfe, 0xff];
    bytes.push(u8::try_from(name.len()).expect("length fits u8"));
    bytes.extend(name.encode_utf16().flat_map(u16::to_le_bytes));
    bytes.extend([0; 8]);
    bytes.extend(object_id.to_le_bytes());
    bytes.extend([0; 4]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend([0, 0, 0, 0, 0, 0, 1, 0]);
    bytes.extend(crate::test_support::carchive::inline_declaration(
        "moInput_c",
    ));
    bytes.extend(input);
    bytes.extend(in_place_block(head));
    bytes
}

/// A feature object with a null name pointer, no object identifier and a
/// block with no inputs.
pub(crate) fn nameless_feature() -> Vec<u8> {
    let mut bytes = vec![0x05, 0x80, 0, 0];
    bytes.extend([0; 8]);
    bytes.extend([0xff; 4]);
    bytes.extend([0; 4]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend([0; 8]);
    bytes.extend(in_place_block(&[0; 12]));
    bytes
}

fn resolved_features_payload_with_names_and_relation(
    codes: &[u32],
    names: &[&str],
    relation_class: &str,
) -> Vec<u8> {
    resolved_features_payload_with_names_relation_and_scalar(codes, names, relation_class, 0.025)
}

pub(crate) fn resolved_features_payload_with_names_relation_and_scalar(
    codes: &[u32],
    names: &[&str],
    relation_class: &str,
    scalar_value: f64,
) -> Vec<u8> {
    let mut payload = Vec::new();
    for name in ["sgPointHandle", "sgLineHandle", "sgArcHandle"] {
        payload.extend_from_slice(&[0xff, 0xff, 0x01, 0x00]);
        payload.extend_from_slice(
            &(u16::try_from(name.len()).expect("length fits u16")).to_le_bytes(),
        );
        payload.extend_from_slice(name.as_bytes());
    }
    for name in names {
        if *name == "D1" {
            let class = relation_class;
            payload.extend_from_slice(&[0xff, 0xff, 0x01, 0x00]);
            payload.extend_from_slice(
                &(u16::try_from(class.len()).expect("length fits u16")).to_le_bytes(),
            );
            payload.extend_from_slice(class.as_bytes());
        }
        payload.extend_from_slice(&[
            0x04,
            0x80,
            0xff,
            0xfe,
            0xff,
            u8::try_from(name.len()).expect("length fits u8"),
        ]);
        for unit in name.encode_utf16() {
            payload.extend_from_slice(&unit.to_le_bytes());
        }
        if name.starts_with('D')
            && name[1..]
                .chars()
                .all(|character| character.is_ascii_digit())
        {
            payload.extend_from_slice(&[
                0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x40, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00,
                0x00, 0x00, 0xff, 0xfe, 0xff, 0x00, 0x00, 0x00,
            ]);
            payload.extend_from_slice(&scalar_value.to_le_bytes());
            payload.extend_from_slice(&[
                0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
                0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02,
                0x00, 0x00,
            ]);
            payload.extend_from_slice(&[0; 5]);
            for index in [0u16, 2] {
                payload.extend_from_slice(&[0xd6, 0x80]);
                payload.extend_from_slice(&index.to_le_bytes());
                payload.extend_from_slice(&[0xff; 4]);
                payload.extend_from_slice(&[0; 4]);
            }
        }
    }
    for (ordinal, code) in codes.iter().enumerate() {
        payload.extend_from_slice(&[0xff, 0xff, 0x1f, 0x00, 0x03]);
        let mut record = [0u8; 87];
        // o+5..13: shared-geometry header (eight 0xff bytes).
        record[..8].fill(0xff);
        // o+13..17: -1.0f32 geometry sentinel.
        record[8..12].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
        // o+17..21: native sketch-entity type code.
        record[12..16].copy_from_slice(&code.to_le_bytes());
        // o+21..27: profile-curve locus descriptor.
        record[16..22].copy_from_slice(&[0x00, 0x00, 0x04, 0x00, 0x02, 0x00]);
        // o+27..29: profile-curve role.
        record[22..24].copy_from_slice(&1u16.to_le_bytes());
        // o+31..39: -1.0f32 sentinel followed by the marker state descriptor.
        record[26..34].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00]);
        // o+48..56: state value.
        record[43..51].copy_from_slice(
            &(cadmpeg_core::convert::f64_from_index(ordinal).expect("ordinal is exact") + 1.0)
                .to_le_bytes(),
        );
        // o+70..80: local-link sentinel (zero selector padding, -1.0f64 marker).
        record[65..67].copy_from_slice(&[0, 0]);
        record[67..75].copy_from_slice(&(-1.0f64).to_le_bytes());
        // o+88..92: trailing local id.
        record[83..87].copy_from_slice(
            &u32::try_from(ordinal + 1)
                .expect("ordinal fits u32")
                .to_le_bytes(),
        );
        payload.extend_from_slice(&record);
    }
    payload
}

pub(crate) fn sldprt_with_body_and_resolved_features(body: &[u8], codes: &[u32]) -> Vec<u8> {
    let mut file = sldprt_with_body(body);
    file.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_features_payload(codes),
    ));
    file
}

/// `body` with a resolved-features block of `payload` and then one Parasolid
/// stream per (description, sketch body) of `streams`.
fn sldprt_with_feature_streams(
    body: &[u8],
    mut payload: Vec<u8>,
    streams: &[(&str, &[u8])],
) -> Vec<u8> {
    let mut file = sldprt_with_body(body);
    for (description, sketch) in streams {
        payload.extend(parasolid_with_body(
            description,
            super::parasolid::BODY_SCHEMA,
            sketch,
        ));
    }
    file.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &payload,
    ));
    file
}

/// `body` with the compact relation `payload`, whose operand tags become
/// `operand_tags` in turn, and a triangle sketch.
fn sldprt_with_compact_relation_payload(
    body: &[u8],
    mut payload: Vec<u8>,
    operand_tags: [[u8; 2]; 2],
) -> Vec<u8> {
    let operand_offsets = payload
        .windows(2)
        .enumerate()
        .filter_map(|(offset, bytes)| (bytes == [0xd6, 0x80]).then_some(offset))
        .collect::<Vec<_>>();
    for (ordinal, offset) in operand_offsets.into_iter().enumerate() {
        payload[offset..offset + 2].copy_from_slice(&operand_tags[ordinal % 2]);
    }
    let d1_marker = super::name_record("D1");
    let d1_offset = payload
        .windows(d1_marker.len())
        .position(|window| window == d1_marker.as_slice())
        .expect("D1 scalar name");
    payload[d1_offset + 69] = 1;
    sldprt_with_feature_streams(body, payload, &[("feature input sketch", &triangle_body())])
}

pub(crate) fn sldprt_with_nested_sketch_profile(body: &[u8]) -> Vec<u8> {
    sldprt_with_nested_sketch_profiles(body, 1)
}

pub(crate) fn sldprt_with_nested_sketch_profiles(body: &[u8], count: usize) -> Vec<u8> {
    sldprt_with_feature_streams(
        body,
        resolved_features_payload(&[0, 1, 1, 1]),
        &vec![("feature input sketch", triangle_body().as_slice()); count],
    )
}

pub(crate) fn sldprt_with_compact_relation_pair(body: &[u8]) -> Vec<u8> {
    sldprt_with_tagged_compact_relation(body, "sgPntPntDist", [[0xd6, 0x80]; 2])
}

pub(crate) fn sldprt_with_tagged_compact_relation(
    body: &[u8],
    relation_class: &str,
    operand_tags: [[u8; 2]; 2],
) -> Vec<u8> {
    sldprt_with_tagged_compact_relation_names(
        body,
        relation_class,
        operand_tags,
        &["Sketch1", "D1", "D2"],
    )
}

pub(crate) fn sldprt_with_tagged_compact_relation_names(
    body: &[u8],
    relation_class: &str,
    operand_tags: [[u8; 2]; 2],
    names: &[&str],
) -> Vec<u8> {
    sldprt_with_compact_relation_payload(
        body,
        resolved_features_payload_with_names_and_relation(&[0, 1, 1, 1], names, relation_class),
        operand_tags,
    )
}

pub(crate) fn sldprt_with_tagged_compact_relation_scalar(
    body: &[u8],
    relation_class: &str,
    operand_tags: [[u8; 2]; 2],
    scalar_value: f64,
) -> Vec<u8> {
    sldprt_with_compact_relation_payload(
        body,
        resolved_features_payload_with_names_relation_and_scalar(
            &[0, 1, 1, 1],
            &["Sketch1", "D1", "D2"],
            relation_class,
            scalar_value,
        ),
        operand_tags,
    )
}

pub(crate) fn sldprt_with_compressed_nested_sketch_profile(body: &[u8]) -> Vec<u8> {
    let mut file = sldprt_with_body(body);
    let mut payload = resolved_features_payload(&[0, 1, 1, 1]);
    payload.extend_from_slice(&[
        0x23, 0x1d, 0xd5, 0x71, 0xda, 0x81, 0x48, 0xa2, 0xa8, 0x58, 0x98, 0xb2, 0x1b, 0x89, 0xef,
        0x99, 0, 0, 0, 0,
    ]);
    payload.extend(zlib(&parasolid_with_body(
        "feature input compressed sketch",
        super::parasolid::BODY_SCHEMA,
        &triangle_body(),
    )));
    file.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &payload,
    ));
    file
}

pub(crate) fn sldprt_with_nested_circular_sketch(body: &[u8]) -> Vec<u8> {
    sldprt_with_feature_streams(
        body,
        resolved_features_payload(&[2]),
        &[("feature input circular sketch", &circular_sketch_body())],
    )
}

pub(crate) fn sldprt_with_nested_arc_sketch(body: &[u8]) -> Vec<u8> {
    sldprt_with_feature_streams(
        body,
        resolved_features_payload(&[0, 2, 1, 1]),
        &[("feature input arc sketch", &arc_sketch_body())],
    )
}

pub(crate) fn sldprt_with_nested_elliptical_sketch(body: &[u8]) -> Vec<u8> {
    sldprt_with_feature_streams(
        body,
        resolved_features_payload(&[2]),
        &[(
            "feature input elliptical sketch",
            &super::parasolid::elliptical_sketch_body(),
        )],
    )
}

/// `body` with one nested triangle sketch per entry of `names`, each stream
/// described by its name.
pub(crate) fn sldprt_with_named_nested_sketches(body: &[u8], names: &[&str]) -> Vec<u8> {
    let triangle = triangle_body();
    sldprt_with_feature_streams(
        body,
        resolved_features_payload(&vec![1; names.len()]),
        &names
            .iter()
            .map(|name| (*name, triangle.as_slice()))
            .collect::<Vec<_>>(),
    )
}

pub(crate) fn sldprt_with_nested_nurbs_sketches(body: &[u8]) -> Vec<u8> {
    sldprt_with_feature_streams(
        body,
        resolved_features_payload(&[1, 1]),
        &[
            ("feature input nurbs sketch", &nurbs_sketch_body(false)),
            ("feature input nurbs sketch", &nurbs_sketch_body(true)),
        ],
    )
}

/// The id of the history record of `native` whose name is `name`.
pub(crate) fn record_id(native: &crate::native::SldprtNative, name: &str) -> String {
    native.feature_histories[0]
        .features
        .iter()
        .find(|record| record.name == name)
        .unwrap()
        .id
        .clone()
}

/// The face selection `ordinal` of a lane: the face whose component path is
/// `path`, which `owner` produced and `consumer` selects.
pub(crate) fn component_face(
    consumer: &str,
    owner: String,
    ordinal: u32,
    path: impl IntoIterator<Item = u32>,
) -> FeatureInputSurfaceSelection {
    FeatureInputSurfaceSelection {
        id: format!("face:{ordinal}"),
        parent: "lane".into(),
        ordinal,
        offset: u64::from(ordinal),
        selector: 0,
        kind: FeatureInputSurfaceSelectionKind::Component,
        object_name_ref: "name".into(),
        feature_ref: consumer.to_owned(),
        producer_feature_refs: vec![owner.clone()],
        terminal_feature_ref: Some(owner),
        components: path
            .into_iter()
            .map(|local| FeatureInputComponentPathEntry {
                instance: Some(1),
                type_signature: [0; 12].into(),
                local_id: Some(local),
            })
            .collect(),
    }
}

/// A nine-scalar temporary-axis reference to the axis along `direction`
/// through `origin`, in metres. `compact` names its child by the compact
/// form; the other form declares the child class.
pub(crate) fn authored_temporary_axis(
    origin: [f64; 3],
    direction: [f64; 3],
    compact: bool,
) -> Vec<u8> {
    use crate::layout::temporary_axis_reference_nine_scalar as axis;
    let mut payload = vec![0; 360];
    payload[..4].copy_from_slice(&axis::CLASS_MARKER_VALUE);
    payload[4..6].copy_from_slice(&axis::NAME_LENGTH_VALUE.to_le_bytes());
    payload[6..21].copy_from_slice(&axis::NAME_VALUE);
    payload[223..231].copy_from_slice(&axis::HANDLES_VALUE);
    for (index, value) in [0.09, -0.08, 0.07]
        .into_iter()
        .chain(origin)
        .chain(direction)
        .enumerate()
    {
        let offset = axis::AXIS_FRAME + index * 8;
        payload[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    if compact {
        payload[318..324].copy_from_slice(&[255, 254, 255, 0, 4, 0]);
    } else {
        payload[312..318].copy_from_slice(&[255, 255, 1, 0, 11, 0]);
        payload[318..329].copy_from_slice(b"AxisChild_c");
    }
    payload
}
