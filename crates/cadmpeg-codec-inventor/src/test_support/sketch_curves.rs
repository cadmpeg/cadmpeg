// SPDX-License-Identifier: Apache-2.0
//! Synthetic planar curves and midpoint controls.

use crate::pmdc::PmDcReference;
use crate::record_identity::{Located, RecordTypeId};
use crate::sketch::{PmDcSketchEntity, PmDcSketchEntityPayload};
use crate::test_support::test_fixtures::{content_at, parse};
use cadmpeg_core::serde_erase::json;

fn word(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn real(bytes: &mut Vec<u8>, value: f64) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn list(bytes: &mut Vec<u8>, values: &[u32]) {
    word(bytes, 0x3000_0002);
    word(bytes, u32::try_from(values.len()).expect("synthetic count"));
    if !values.is_empty() {
        word(bytes, 2);
        word(bytes, 0);
        for value in values {
            word(bytes, *value);
        }
    }
}

fn cubic(bytes: &mut Vec<u8>, pole_count: u32, t0: f64) {
    word(bytes, 0);
    word(bytes, 3);
    real(bytes, 1e-9);
    for value in [pole_count + 4, pole_count + 4, 8] {
        word(bytes, value);
    }
    for _ in 0..4 {
        real(bytes, t0);
    }
    for index in 1..=pole_count - 4 {
        real(bytes, t0 + f64::from(index) / f64::from(pole_count - 3));
    }
    for _ in 0..4 {
        real(bytes, t0 + 1.0);
    }
    for value in [0, 0, 8, pole_count, 8, 8] {
        word(bytes, value);
    }
    for index in 0..pole_count {
        let point = if index == 0 {
            [0.0, 0.0]
        } else if index == pole_count - 1 {
            [2.0, 0.0]
        } else {
            [f64::from(index - 1), 2.0]
        };
        for value in point {
            real(bytes, value);
        }
    }
    real(bytes, 1e-12);
    for value in [1, 1] {
        word(bytes, value);
    }
    for value in [t0, t0 + 1.0, 0.0] {
        real(bytes, value);
    }
    word(bytes, 8);
}

pub(crate) fn open_cubic_bytes() -> Vec<u8> {
    cubic_bytes(4, 0.0)
}

/// A spline record outside the two settled forms: save version 29, no entity
/// flags, curve state 6, a gate `1, 0` curve tail whose second list holds one
/// reference, and an order list that selects the two end points.
pub(crate) fn stored_spline_bytes() -> Vec<u8> {
    stored_spline_bytes_with_gate(1)
}

pub(crate) fn stored_spline_bytes_with_gate(gate: u32) -> Vec<u8> {
    let mut bytes = content_at(8, 29, &[-1, -1]);
    word(&mut bytes, 0);
    word(&mut bytes, 3);
    list(&mut bytes, &[4, 5]);
    word(&mut bytes, gate);
    word(&mut bytes, 0);
    list(&mut bytes, &[]);
    list(&mut bytes, &[9]);
    for _ in 0..7 {
        word(&mut bytes, 0);
    }
    list(&mut bytes, &[0, 1]);
    word(&mut bytes, 0);
    cubic(&mut bytes, 4, 0.0);
    bytes.push(6);
    list(&mut bytes, &[]);
    list(&mut bytes, &[]);
    for _ in 0..3 {
        word(&mut bytes, 0);
    }
    bytes.push(0);
    word(&mut bytes, 1);
    bytes.push(0);
    cubic(&mut bytes, 4, 0.0);
    for value in [2, 0, 0, 0, 0, 0, 0, 0, 0] {
        word(&mut bytes, value);
    }
    bytes
}

/// The point records and the stored-form spline record of
/// [`stored_spline_bytes`], which projects through the point-order list.
pub(crate) fn stored_spline_entities() -> Vec<PmDcSketchEntity> {
    let spline = parse(&stored_spline_bytes(), |ctx, source| {
        crate::sketch::spline::parse(ctx, source, 29).expect("synthetic stored spline")
    });
    let point = |ordinal, position: [f64; 2]| {
        let list = cadmpeg_core::json!({"marker": 2, "metadata": null, "references": []});
        let payload = json::from_value(cadmpeg_core::json!({
            "save_version_major": 29,
            "header": {"header_value": 0, "header_id": 0,
                "next": PmDcReference::from_packed(0), "flags": 0,
                "context": PmDcReference::from_packed(3), "source_index": 0,
                "stamps": [-1, -1]},
            "entity_flags": 0, "sketch": PmDcReference::from_packed(3),
            "kind": {"form": "point", "position": position,
                "endpoint_of": list, "center_of": list, "state": null, "associations": null}
        }))
        .expect("synthetic spline endpoint");
        located(payload, ordinal)
    };
    vec![
        point(3, [0.0, 0.0]),
        point(4, [2.0, 0.0]),
        located(spline, 7),
    ]
}

fn cubic_bytes(pole_count: u32, t0: f64) -> Vec<u8> {
    assert!(pole_count >= 4);
    let mut bytes = content_at(8, 23, &[-1]);
    word(&mut bytes, 0x40);
    word(&mut bytes, 3);
    list(&mut bytes, &[4, 5]);
    for value in [0x3000_0002, 0, 0, 0, 0, 0, 0, 0, 0] {
        word(&mut bytes, value);
    }
    list(&mut bytes, &[0, 1]);
    word(&mut bytes, 0);
    cubic(&mut bytes, pole_count, t0);
    bytes.push(2);
    list(&mut bytes, &[]);
    list(&mut bytes, &[]);
    for _ in 0..3 {
        word(&mut bytes, 0);
    }
    bytes.push(0);
    word(&mut bytes, 1);
    bytes.push(0);
    cubic(&mut bytes, pole_count, t0);
    for value in [2, 0, 0, 0, 0, 0, 0, 0, 0] {
        word(&mut bytes, value);
    }
    bytes
}

fn located(payload: PmDcSketchEntityPayload, ordinal: u32) -> PmDcSketchEntity {
    let kind = RecordTypeId::from_bytes(payload.kind.record_type_id());
    Located::new(
        payload,
        kind,
        cadmpeg_ir::identity_key!("generated"),
        ordinal,
    )
}

pub(crate) fn open_cubic_entities() -> Vec<PmDcSketchEntity> {
    open_cubic_entities_with(4, 0.0)
}

pub(crate) fn open_cubic_entities_with(pole_count: u32, t0: f64) -> Vec<PmDcSketchEntity> {
    let spline = parse(&cubic_bytes(pole_count, t0), |ctx, source| {
        crate::sketch::spline::parse(ctx, source, 23).expect("synthetic open cubic")
    });
    let point = |ordinal, position: [f64; 2]| {
        let list = cadmpeg_core::json!({"marker": 2, "metadata": null, "references": []});
        let payload = json::from_value(cadmpeg_core::json!({
            "save_version_major": 23,
            "header": {"header_value": 0, "header_id": 0,
                "next": PmDcReference::from_packed(0), "flags": 0,
                "context": PmDcReference::from_packed(3), "source_index": 0,
                "stamps": [-1]},
            "entity_flags": 0x40, "sketch": PmDcReference::from_packed(3),
            "kind": {"form": "point", "position": position,
                "endpoint_of": list, "center_of": list, "state": null, "associations": null}
        }))
        .expect("synthetic spline endpoint");
        located(payload, ordinal)
    };
    vec![
        point(3, [0.0, 0.0]),
        point(4, [2.0, 0.0]),
        located(spline, 7),
    ]
}

pub(crate) fn spline_midpoint() -> crate::sketch::PmDcSketchConstraint {
    let payload = json::from_value(cadmpeg_core::json!({
        "save_version_major": 23,
        "header": {
            "content": {"header_value": 0, "header_id": 0,
                "next": PmDcReference::from_packed(0), "flags": 0,
                "context": PmDcReference::from_packed(3), "source_index": 0},
            "state": -1, "group": PmDcReference::from_packed(3),
            "scalar_map": {"metadata": null, "entries": []},
            "reference_map": {"metadata": null, "entries": []},
            "parameter": PmDcReference::from_packed(0)
        },
        "kind": {"form": "midpoint", "entity": PmDcReference::from_packed(8),
            "point": PmDcReference::from_packed(4), "value": 0}
    }))
    .expect("synthetic spline midpoint");
    Located::new(
        payload,
        RecordTypeId::try_from("bf70e821d011d0d20008ccbc0663dc09".to_owned())
            .expect("midpoint type"),
        cadmpeg_ir::identity_key!("generated"),
        9,
    )
}

pub(crate) fn edit_entity(
    entity: &mut PmDcSketchEntity,
    edit: impl FnOnce(&mut PmDcSketchEntityPayload),
) {
    let mut payload = PmDcSketchEntityPayload::clone(entity);
    edit(&mut payload);
    *entity = Located::new(
        payload,
        entity.identity.type_id.clone(),
        entity.identity.segment_token.clone(),
        entity.identity.record_ordinal,
    );
}

pub(crate) fn line_midpoint_entities() -> Vec<PmDcSketchEntity> {
    let mut entities = open_cubic_entities();
    let mut start = entities[0].clone();
    start.identity.record_ordinal = 5;
    edit_entity(&mut start, |payload| {
        let crate::sketch::PmDcSketchEntityKind::Point { position, .. } = &mut payload.kind else {
            panic!("synthetic point");
        };
        position[0] = cadmpeg_ir::scalar::FiniteReal::new(-2.0).expect("start coordinate");
    });
    edit_entity(&mut entities[2], |payload| {
        payload.kind = crate::sketch::PmDcSketchEntityKind::Line {
            points: crate::pmdc::PmDcReferenceList::new(
                2,
                Some(crate::pmdc::PmDcListMetadata::U32([2, 0])),
                vec![PmDcReference::from_packed(6), PmDcReference::from_packed(5)],
            )
            .expect("line endpoints"),
            auxiliary: Vec::new(),
            origin: [cadmpeg_ir::scalar::FiniteReal::ZERO; 2],
            direction: [
                cadmpeg_ir::scalar::FiniteReal::ONE,
                cadmpeg_ir::scalar::FiniteReal::ZERO,
            ],
        };
    });
    entities[2].identity.type_id =
        RecordTypeId::try_from("3adf52ced011d0d20008ccbc0663dc09".to_owned())
            .expect("line record type");
    entities.push(start);
    entities
}

pub(crate) fn closed_stored_spline_entities() -> Vec<PmDcSketchEntity> {
    let mut entities = stored_spline_entities();
    edit_entity(&mut entities[2], |payload| {
        let crate::sketch::PmDcSketchEntityKind::Spline { data } = &mut payload.kind else {
            panic!("spline");
        };
        let mut value = json::to_value(&**data).expect("spline data");
        value["primary"]["poles"][3] = value["primary"]["poles"][0].clone();
        value["secondary"] = value["primary"].clone();
        value["point_values"]["values"] = cadmpeg_core::json!([0, 1, 0]);
        **data = json::from_value(value).expect("closed spline data");
    });
    entities
}

pub(crate) fn closed_spline_profile(
    raw_sketch: &crate::sketch::PmDcSketch,
    transform: &crate::sketch::PmDcTransform,
    directions: &[crate::sketch::PmDcDirection],
    neutral_sketch: &mut crate::sketch::read::ReadSketch,
) -> (
    crate::sketch::SketchInventory,
    crate::sketch::SketchProjection,
    [crate::feature::PmDcEntityStyleLink; 1],
) {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    let mut spline_entities = crate::test_support::sketch_curves::closed_stored_spline_entities();
    for entity in &mut spline_entities {
        crate::test_support::sketch_curves::edit_entity(entity, |payload| {
            payload.sketch = PmDcReference::from_packed(51);
        });
    }
    let spline_sketch = Located::new(
        crate::sketch::PmDcSketchPayload {
            entities: crate::pmdc::PmDcReferenceList::new(
                8,
                Some(crate::pmdc::PmDcListMetadata::U16([2, 0])),
                vec![4, 5, 8]
                    .into_iter()
                    .map(PmDcReference::from_packed)
                    .collect(),
            )
            .expect("sketch members"),
            ..crate::sketch::PmDcSketchPayload::clone(raw_sketch)
        },
        raw_sketch.identity.type_id.clone(),
        raw_sketch.identity.segment_token.clone(),
        50,
    );
    let spline_inventory = crate::sketch::SketchInventory {
        sketches: vec![spline_sketch],
        entities: spline_entities,
        transforms: vec![transform.clone()],
        directions: directions.to_vec(),
        constraints: Vec::new(),
        projection_links: Vec::new(),
        edge_items: Vec::new(),
        selector_sources: Vec::new(),
        text_members: Vec::new(),
        issues: Vec::new(),
    };
    let spline_arena = DecodeArena::new();
    let (spline_ctx, _) =
        DecodeContext::from_root_bytes(&[], &spline_arena, &DecodePolicy::service())
            .expect("spline context");
    let spline_projection =
        crate::sketch::project(&spline_ctx, &spline_inventory, &[]).expect("closed spline sketch");
    let spline_links = [Located::new(
        json::from_value(cadmpeg_core::json!({
            "save_version_major": 29,
            "header": {
                "header_value": 0, "header_id": 0, "values": [0, 0],
                "owner": PmDcReference::from_packed(8),
                "parent": PmDcReference::from_packed(0),
                "next": PmDcReference::from_packed(0)
            },
            "value": 0, "associative_id": 1, "entity_type": 2
        }))
        .expect("curve entity link"),
        crate::record_identity::RecordTypeId::from_bytes(crate::pmdc::inventor_id(0x9087_4d15)),
        raw_sketch.identity.segment_token.clone(),
        51,
    )];
    let [sketch] = spline_projection.reads.sketches.as_slice() else {
        panic!("one sketch");
    };
    assert!(matches!(sketch.profiles.as_slice(), [profile] if profile.len() == 1));
    *neutral_sketch = sketch.clone();
    (spline_inventory, spline_projection, spline_links)
}
