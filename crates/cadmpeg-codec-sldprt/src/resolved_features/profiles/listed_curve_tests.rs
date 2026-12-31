// SPDX-License-Identifier: Apache-2.0

//! The curve records of an `sgSketch` list that the list reading takes no
//! geometry from (`docs/formats/sldprt.md`, "Sketch objects").

use crate::test_support::sketch_records::coded_point_record;
use cadmpeg_core::serde_erase::json;
use cadmpeg_test_support::bytes::push_fields;
use cadmpeg_test_support::ids::mint;
use cadmpeg_test_support::losses::charged_kind;
use std::collections::BTreeMap;

use crate::design_read::nodes::{Node, Role};
use crate::design_read::sketches::{SketchEntity, SketchGeometryDefinition};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::report::loss::LossNote;

use super::{
    project_marker_backed_sketches, HeldMarkerGeometry, MarkerSketchEntities, MarkerSources,
};
use crate::loss::SldprtLossCode;
use crate::records::{
    Feature as NativeFeature, FeatureHistory, FeatureInputLane, FeatureSource, SketchInputKind,
};
use crate::resolved_features::markers::sketch_input_entities;
use crate::test_support::sketch_records::coded_record_head;

/// Bytes +5 to +12 of a record head that no marker layout admits.
const UNMARKED_HEAD: [u8; 8] = [0xff, 0xff, 0xff, 0xff, 0, 0, 0xff, 0xff];
const F64_MINUS_ONE: [u8; 8] = [0, 0, 0, 0, 0, 0, 0xf0, 0xbf];
fn point(out: &mut Vec<u8>, u: f64, v: f64) -> usize {
    coded_point_record(out, 0, u, v)
}

fn line(
    out: &mut Vec<u8>,
    code: u32,
    selector: u16,
    indices: [u16; 2],
    trailer: u32,
    identity: u32,
) -> usize {
    let at = out.len();
    coded_record_head(out, code, selector);
    out.extend_from_slice(&indices[0].to_le_bytes());
    out.extend_from_slice(&indices[1].to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&F64_MINUS_ONE);
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&[0; 2]);
    out.extend_from_slice(&trailer.to_le_bytes());
    out.extend_from_slice(&identity.to_le_bytes());
    at
}

fn sketch_with_line(
    code: u32,
    selector: u16,
    indices: [u16; 2],
    trailer: u32,
    identity: u32,
) -> (Vec<u8>, usize) {
    let mut payload = vec![0; 7];
    push_fields(&mut payload, "u32:2 00*6 u32:1");
    point(&mut payload, 0.0, 0.0);
    point(&mut payload, 0.01, 0.0);
    payload.extend_from_slice(&0u32.to_le_bytes());
    let offset = line(&mut payload, code, selector, indices, trailer, identity);
    (payload, offset)
}

fn projection(
    payload: Vec<u8>,
    curve: usize,
    sketch: Option<SketchId>,
) -> (
    SketchInputKind,
    String,
    Vec<SketchEntity>,
    HeldMarkerGeometry,
    Vec<LossNote>,
) {
    projection_beside(payload, curve, sketch, None)
}

/// [`projection`], where another feature owns the marker at `other`.
fn projection_beside(
    payload: Vec<u8>,
    curve: usize,
    sketch: Option<SketchId>,
    other: Option<usize>,
) -> (
    SketchInputKind,
    String,
    Vec<SketchEntity>,
    HeldMarkerGeometry,
    Vec<LossNote>,
) {
    let mut markers = sketch_input_entities(&payload, "lane");
    for marker in &mut markers {
        let other = other.is_some_and(|other| usize::try_from(marker.offset()) == Ok(other));
        marker.feature_ref = Some(if other { "other" } else { "feature-native" }.into());
    }
    let marker = markers
        .iter()
        .find(|marker| usize::try_from(marker.offset()) == Ok(curve))
        .expect("the curve record is a sketch marker");
    let kind = marker.kind();
    let marker_id = marker.id().to_owned();
    let histories = vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![NativeFeature {
            id: "feature-native".into(),
            parent: "history".into(),
            xml_tag: "Sketch".into(),
            tree_parent: None,
            source_id: FeatureSource::from_value(1),
            ordinal: 1,
            name: "generated-profile".into(),
            kind: String::new(),
            input_class: None,
            suppressed: false,
            parameters: BTreeMap::new(),
            dimension_properties: BTreeMap::new(),
            properties: BTreeMap::new(),
            text: None,
            content: Vec::new(),
        }],
    }];
    let mut nodes = vec![Node {
        id: mint::<FeatureId>("synthetic:test:id#feature"),
        name: Some("generated-profile".into()),
        suppressed: false,
        native_ref: "feature-native".into(),
        role: Role::Sketch(sketch),
        references: Vec::new(),
        repeats: None,
    }];
    let lanes = vec![FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: payload.into(),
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
        sketch_entities: markers,
    }];
    let wire = json::to_value(&lanes).expect("lane serializes");
    let restored: Vec<FeatureInputLane> = json::from_value(wire).expect("lane re-admits");
    assert_eq!(restored, lanes);
    let mut sketches = Vec::new();
    let mut entities = Vec::new();
    let mut held = HeldMarkerGeometry::default();
    let mut losses = Vec::new();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("fixture fits service policy");
    project_marker_backed_sketches(
        &ctx,
        &mut nodes,
        &mut sketches,
        MarkerSketchEntities {
            projected: &mut entities,
            held: &mut held,
            texts: &mut Vec::new(),
        },
        MarkerSources {
            histories: &histories,
            lanes: &lanes,
            solid: &crate::resolved_features::stream_readings::SolidEdges::default(),
        },
        &mut losses,
    )
    .expect("projection fits service policy");
    (kind, marker_id, entities, held, losses)
}

fn unread_record_notes(losses: &[LossNote]) -> Vec<&str> {
    charged_kind(losses, &SldprtLossCode::SketchCurveRecordUnread.kind())
}

/// `docs/formats/sldprt.md` §2: a curve record with selector bit 0 set that
/// no marker layout admits (here one with `ff ff ff ff 00 00 ff ff` at +5)
/// gives no curve. A line of selector `5` or `69` is a helper (§2.3), which no
/// loss names; the projection names a line of selector `65` in a loss.
#[test]
fn an_unmarked_open_curve_record_is_charged() {
    for (selector, charged) in [(5, false), (69, false), (65, true)] {
        let (mut payload, curve) = sketch_with_line(0, 4, [0, 1], 0, 7);
        let open = line(&mut payload, 0, selector, [1, 0], 0, 8);
        payload[open + 5..open + 13].copy_from_slice(&UNMARKED_HEAD);
        payload.extend_from_slice(&[0; 36]);
        let (_, _, _, _, losses) = projection(payload, curve, None);
        let notes = unread_record_notes(&losses);
        if !charged {
            assert!(notes.is_empty(), "{notes:?}");
            continue;
        }
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(
            notes[0].contains(&format!(
                "at {open} (curve-index-selector-bit-0-unresolved)"
            )),
            "{}",
            notes[0]
        );
    }
}

/// A curve of the record list whose marker belongs to another feature is no curve of this one.
#[test]
fn a_listed_curve_with_the_marker_of_another_feature_stays_with_that_feature() {
    for (owned, count) in [(true, 1), (false, 2)] {
        let (mut payload, curve) = sketch_with_line(0, 4, [0, 1], 0, 7);
        let second = line(&mut payload, 0, 4, [1, 0], 0, 8);
        payload.extend_from_slice(&[0; 36]);
        let other = owned.then_some(second);
        let (_, _, entities, _, _) = projection_beside(payload, curve, None, other);
        let lines = entities.iter().filter(|entity| {
            matches!(
                entity.geometry.definition(),
                SketchGeometryDefinition::Line { .. }
            )
        });
        assert_eq!(lines.count(), count);
    }
}

/// `docs/formats/sldprt.md` §2: a point record that is no marker places a listed curve record of the same feature object that is no marker.
#[test]
fn a_point_record_without_a_marker_places_an_unmarked_curve_record() {
    let mut payload = vec![0; 7];
    push_fields(&mut payload, "u32:3 00*6 u32:1");
    point(&mut payload, 0.0, 0.0);
    point(&mut payload, 0.01, 0.0);
    let unmarked = point(&mut payload, 0.01, 0.02);
    payload.extend_from_slice(&0u32.to_le_bytes());
    let marked = line(&mut payload, 0, 4, [0, 1], 0, 7);
    let curve = line(&mut payload, 0, 4, [1, 2], 0, 8);
    payload.extend_from_slice(&[0; 36]);
    for at in [unmarked, curve] {
        payload[at + 5..at + 13].copy_from_slice(&UNMARKED_HEAD);
    }
    let (_, _, entities, _, losses) = projection(payload, marked, None);
    assert!(unread_record_notes(&losses).is_empty());
    let ends = entities.iter().filter_map(|entity| {
        let SketchGeometryDefinition::Line { start, end } = entity.geometry.definition() else {
            return None;
        };
        entity
            .native_ref
            .is_none()
            .then(|| [start.get(), end.get()])
    });
    let ends = ends.collect::<Vec<_>>();
    let [[start, end]] = ends[..] else {
        panic!("one unmarked line: {ends:?}");
    };
    let length = (end.u - start.u).hypot(end.v - start.v);
    assert!((length - 20.0).abs() < 1e-9, "{length}");
}
