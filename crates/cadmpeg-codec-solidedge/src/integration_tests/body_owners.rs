// SPDX-License-Identifier: Apache-2.0
//! What the owner records, the display caches and the other partitions state
//! about a body and its display meshes (§12.3 and §16).
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::codec::DecodeResult;

use crate::display::{cache, library};
use crate::material::tests::{property_set, text};
use crate::packed::encode_packed_stored;
use crate::test_support::{
    body_entry, body_record, decode, design_errors, document, messages, owner_streams,
    role_partition_with_identifier,
};

type Streams = Vec<(&'static str, Vec<u8>)>;

const ROLE: &str = "MONIKER/BODY_ID_ATTRIB";
const MODEL_STYLE: u32 = 0x8000_0007;
const OTHER_STYLE: u32 = 0x8000_0009;

fn partition(role: &str, identifier: f64) -> Vec<u8> {
    role_partition_with_identifier(ROLE, role, Some(identifier))
}

/// A part with design body 1 and these further streams.
fn part(extra: Streams) -> DecodeResult {
    let mut streams = vec![("PARASOLID/STREAM0.P_B", partition("SE 1.0.0.1 Type86", 1.0))];
    streams.extend(extra);
    let result = decode(document(&streams));
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(design_errors(&result), Vec::<String>::new());
    result
}

/// The owner record of body 1 with the style word `style`.
fn record(style: u32) -> Vec<u8> {
    let mut record = body_record(1, 0x0c, 10, &[10], "");
    record[12..16].copy_from_slice(&style.to_le_bytes());
    record
}

fn mesh(owner: u32, inherited: Option<u32>) -> Vec<u8> {
    encode_packed_stored(&cache::synthetic_level(&[cache::SyntheticFace {
        face_num: 10,
        owner_id: Some(owner),
        inherited,
        style_word: inherited.map(|_| 0),
        format: cache::VERTEX_FORMAT_UV,
        overstate: false,
    }]))
}

fn styles() -> Streams {
    let mut plain = library::synthetic_face_style(MODEL_STYLE, "Steel", [0.5, 0.5, 0.6, 1.0], 0.0);
    plain.extend(library::synthetic_face_style(
        OTHER_STYLE,
        "Brass",
        [0.8, 0.7, 0.2, 1.0],
        0.0,
    ));
    let defaults = [1, MODEL_STYLE, OTHER_STYLE]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    vec![
        ("Display/Styles/Library0", encode_packed_stored(&plain)),
        ("Display/Styles/DefaultStyles", defaults),
    ]
}

fn style_losses(owner: Streams, cache: Option<Vec<u8>>, face_style: Option<&str>) -> Vec<String> {
    let mut streams = styles();
    streams.extend(owner);
    streams.extend(cache.map(|cache| ("Display/Cache1/L0-T1", cache)));
    if let Some(style) = face_style {
        let set = property_set(&[(3, text("Synthetic Steel")), (20, text(style))]);
        streams.push((crate::material::STREAM, set));
    }
    let result = part(streams);
    let ir = result.ir();
    assert_eq!(ir.model.appearance_bindings.len(), 1);
    assert_eq!(ir.model.appearances[0].name.as_deref(), Some("Steel"));
    messages(&result, "display.body-style-assumed")
}

#[test]
fn an_owner_record_that_states_the_body_name_confirms_it() {
    let named = |name: &str, record: Vec<u8>| {
        let mut streams = owner_streams(&[record]);
        streams.push(("PartsLiteData", body_entry(0x0030_0803, 1, 1, name)));
        let result = part(streams);
        assert_eq!(result.ir().geometry.bodies[0].name.as_deref(), Some(name));
        messages(&result, "body.name-assumed").len()
    };
    assert_eq!(named("Design Body_1", record(0)), 0);
    assert_eq!(
        named("Bracket", body_record(1, 0x0d, 10, &[10], "Bracket")),
        0
    );
    assert_eq!(named("Design Body_2", record(0)), 1);
    assert_eq!(named("Bracket", record(0)), 1);
    assert_eq!(
        named("Bracket", body_record(1, 0x0d, 10, &[10], "Plate")),
        1
    );
}

#[test]
fn a_body_without_an_own_style_shows_the_default_style() {
    let owner = || owner_streams(&[record(0)]);
    assert!(style_losses(owner(), Some(mesh(1, None)), None).is_empty());
    assert!(style_losses(owner(), Some(mesh(1, Some(0))), None).is_empty());
    assert!(style_losses(owner(), Some(mesh(1, None)), Some("Steel")).is_empty());
}

#[test]
fn a_default_style_that_a_record_leaves_open_or_disputes_is_assumed() {
    let owner = || owner_streams(&[record(0)]);
    let cache = || Some(mesh(1, None));
    for losses in [
        style_losses(Vec::new(), cache(), None),
        style_losses(owner_streams(&[record(0x8000_0055)]), cache(), None),
        style_losses(owner(), None, None),
        style_losses(owner(), Some(mesh(1, Some(OTHER_STYLE))), None),
        style_losses(owner(), cache(), Some("Brass")),
    ] {
        assert_eq!(losses.len(), 1, "{losses:?}");
    }
}

#[test]
fn a_face_style_that_no_body_shows_stays_an_untyped_property() {
    for (style, charged) in [("Steel", 0), ("Brass", 1)] {
        let mut streams = styles();
        let set = property_set(&[(3, text("Synthetic Steel")), (20, text(style))]);
        streams.push((crate::material::STREAM, set));
        let losses = messages(&part(streams), "material.property-untyped");
        assert_eq!(losses.len(), charged, "{style}: {losses:?}");
    }
}

/// The attributes that state the owner of the one display mesh.
fn mesh_owner(result: &DecodeResult) -> Vec<(&str, AttributeValue)> {
    let [mesh] = result.ir().model.tessellations.as_slice() else {
        panic!("expected one display mesh");
    };
    result
        .ir()
        .model
        .attributes
        .iter()
        .filter(|attribute| {
            attribute.target.entity == AttributeTarget::Tessellation(mesh.id.clone())
        })
        .map(|attribute| {
            (
                attribute.name.as_str(),
                attribute.values[0].clone().unwrap(),
            )
        })
        .collect()
}

#[test]
fn a_mesh_of_another_partition_states_its_body_and_partition() {
    for path in ["PARASOLID/DESIGNREGIONS.P_B", "PARASOLID/STREAM0FLAT3.P_B"] {
        let result = part(vec![
            (path, partition("SE 1.0.0.1 Type96", 101.0)),
            ("Display/Cache101/L0-T1", mesh(101, None)),
        ]);
        assert_eq!(
            mesh_owner(&result),
            [
                ("owner-body-key", AttributeValue::Integer(101)),
                ("owner-partition", AttributeValue::String(path.to_owned())),
            ]
        );
        assert!(messages(&result, "display.mesh-face-unbound").is_empty());
    }
}

#[test]
fn a_mesh_whose_owner_no_partition_or_two_partitions_hold_stays_unbound() {
    let regions = |identifier| {
        (
            "PARASOLID/DESIGNREGIONS.P_B",
            partition("SE 1.0.0.1 Type96", identifier),
        )
    };
    let flat = (
        "PARASOLID/STREAM0FLAT3.P_B",
        partition("SE 1.0.0.1 Type87", 101.0),
    );
    for partitions in [vec![regions(102.0)], vec![regions(101.0), flat]] {
        let mut streams = partitions;
        streams.push(("Display/Cache101/L0-T1", mesh(101, None)));
        let result = part(streams);
        assert!(mesh_owner(&result).is_empty());
        assert_eq!(messages(&result, "display.mesh-face-unbound").len(), 1);
    }
}
