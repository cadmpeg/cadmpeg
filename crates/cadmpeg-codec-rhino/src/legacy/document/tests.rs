// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::json;
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::presentation::PresentationItem;
use cadmpeg_ir::unknown::part::{gives_up, record_unreadable_kind};

use super::super::tests::{
    archive, chunk, decode_v1, legacy_chunk, legacy_line, short, unit_record, v1_plane, v1_string,
};
use super::{
    BITMAP_PREVIEW, CPLANE, CURRENT_LAYER, DISPLAY_MODE, END_OF_TABLE, LAYER, LAYER_NAME,
    LAYER_REFERENCE, LAYER_STATE, MAXIMIZED, NAME, NAMED_CPLANE, NAMED_VIEW, NEAR_CLIP_PLANE,
    NOTES, REVISION_HISTORY, RGB, SHOW_GRID, SHOW_GRID_AXES, SHOW_WORLD_AXES, SNAP_SIZE, SPOTLIGHT,
    TRACE_IMAGE, VIEW, VIEWPORT, VIEWPORT_POSITION, WALLPAPER,
};

fn i32s(values: &[i32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn f64s(values: &[f64]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

/// A record whose body is `children` and the end marker.
fn parent(typecode: u32, children: &[Vec<u8>]) -> Vec<u8> {
    let mut body = children.concat();
    body.extend(short(END_OF_TABLE, 0));
    chunk(typecode, &body)
}

/// The decode of a file in millimetres that holds `records`.
fn decoded(records: &[Vec<u8>]) -> DecodeResult {
    let mut data = archive(&[]);
    data.extend(unit_record(1, 2));
    data.extend(records.concat());
    crate::decode::seal_for_test(decode_v1(&data).expect("V1 archive decodes"), false)
}

/// The payload of each typed record, as the native arena stores it.
fn payloads(result: &DecodeResult) -> Vec<serde_json::Value> {
    result
        .ir()
        .native
        .namespace_any("rhino")
        .and_then(|namespace| namespace.arenas().get("legacy_v1_records"))
        .map(|records| {
            records
                .iter()
                .map(|record| {
                    record
                        .field("payload")
                        .expect("a typed record has a payload")["fields"]
                        .clone()
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The payload of `record`, which must decode without a loss.
fn payload(record: Vec<u8>) -> serde_json::Value {
    let result = decoded(&[record]);
    assert_eq!(result.report().losses, []);
    let [payload] = payloads(&result).try_into().expect("one typed record");
    payload
}

fn assert_given_up(record: Vec<u8>) {
    let result = decoded(&[record, short(CURRENT_LAYER, 3)]);
    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| gives_up(&loss.code))
        .collect::<Vec<_>>();
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert_eq!(losses[0].code, record_unreadable_kind());
    assert_eq!(
        payloads(&result),
        [json!({"kind": "CurrentLayer", "fields": {"layer_index": 3}})],
        "the next record still decodes"
    );
}

fn preview(header: &[i32; 3], depth: u16, sizes: &[i32; 6], payload: usize) -> Vec<u8> {
    let mut body = i32s(header);
    body.extend(1_u16.to_le_bytes());
    body.extend(depth.to_le_bytes());
    body.extend(i32s(sizes));
    body.extend(vec![0; payload]);
    chunk(BITMAP_PREVIEW, &body)
}

fn layer(name: &str, state: Option<i32>) -> Vec<u8> {
    let mut children = vec![chunk(LAYER_NAME, &v1_string(name)), short(RGB, 0x0003_0201)];
    children.extend(state.map(|state| short(LAYER_STATE, state)));
    parent(LAYER, &children)
}

#[test]
fn a_revision_history_states_both_editors_and_the_count() {
    let created = [1, 2, 3, 4, 5, 98, 6, 154];
    let edited = [9, 8, 7, 6, 5, 99, 4, 156];
    let mut body = v1_string("first");
    body.extend(i32s(&created));
    body.extend(i32s(&[0]));
    body.extend(v1_string("second"));
    body.extend(i32s(&edited));
    body.extend(i32s(&[0, 12]));

    let payload = payload(legacy_chunk(REVISION_HISTORY, &body));
    assert_eq!(payload["kind"], "RevisionHistory");
    let fields = &payload["fields"];
    assert_eq!(fields["created_by"]["text"], "first");
    assert_eq!(fields["create_time"], json!(created));
    assert_eq!(fields["last_edited_by"]["text"], "second");
    assert_eq!(fields["last_edit_time"], json!(edited));
    assert_eq!(fields["revision_count"], 12);
}

#[test]
fn notes_state_their_window_and_text() {
    let mut body = i32s(&[1, 10, 20, 30, 40]);
    body.extend(v1_string("a note"));

    let payload = payload(chunk(NOTES, &body));
    assert_eq!(payload["kind"], "Notes");
    assert_eq!(payload["fields"]["visible"], 1);
    assert_eq!(payload["fields"]["window"], json!([10, 20, 30, 40]));
    assert_eq!(payload["fields"]["text"]["text"], "a note");
}

#[test]
fn a_note_longer_than_its_record_is_given_up() {
    let mut body = i32s(&[1, 0, 0, 0, 0, 9]);
    body.extend(b"short");
    assert_given_up(chunk(NOTES, &body));
}

#[test]
fn a_note_of_negative_length_is_given_up() {
    assert_given_up(chunk(NOTES, &i32s(&[1, 0, 0, 0, 0, -1])));
}

#[test]
fn a_preview_without_a_palette_count_has_the_palette_of_its_depth() {
    for (depth, used, colors) in [
        (1_u16, 0, 2_usize),
        (4, 0, 16),
        (8, 0, 256),
        (24, 0, 0),
        (8, 7, 7),
    ] {
        let payload = payload(preview(
            &[40, 5, 2],
            depth,
            &[0, 32, 11, 12, used, 0],
            colors * 4 + 32,
        ));
        assert_eq!(
            payload,
            json!({"kind": "PreviewImage", "fields": {
                "width": 5,
                "height": 2,
                "planes": 1,
                "bits_per_pixel": depth,
                "compression": 0,
                "pixels_per_meter": [11, 12],
                "palette_colors": colors,
                "image_bytes": 32,
            }})
        );
    }
}

#[test]
fn a_preview_with_a_truncated_palette_or_image_is_given_up() {
    assert_given_up(preview(&[40, 5, 2], 24, &[0, 32, 0, 0, 0, 0], 31));
    assert_given_up(preview(&[40, 5, 2], 8, &[0, 32, 0, 0, 0, 0], 256 * 4 + 31));
}

#[test]
fn a_preview_of_negative_size_is_given_up() {
    assert_given_up(preview(&[40, 5, 2], 24, &[0, -1, 0, 0, 0, 0], 0));
    assert_given_up(preview(&[40, 5, 2], 24, &[0, 0, 0, 0, -1, 0], 0));
}

#[test]
fn a_layer_is_hidden_only_in_state_one() {
    let result = decoded(&[
        layer("normal", Some(0)),
        layer("hidden", Some(1)),
        layer("locked", Some(2)),
        layer("silent", None),
    ]);
    assert_eq!(result.report().losses, []);
    let layers = result
        .ir()
        .model
        .presentation_layers
        .iter()
        .map(|layer| (layer.name.as_str(), layer.visible))
        .collect::<Vec<_>>();
    assert_eq!(
        layers,
        [
            ("normal", Some(true)),
            ("hidden", Some(false)),
            ("locked", Some(true)),
            ("silent", None),
        ]
    );
    let payloads = payloads(&result);
    assert_eq!(payloads[1]["fields"]["layer_index"], 1);
    assert_eq!(payloads[1]["fields"]["color"], "010203");
}

#[test]
fn a_layer_without_an_end_marker_keeps_the_index_of_the_next_layer() {
    let result = decoded(&[
        chunk(LAYER, &chunk(LAYER_NAME, &v1_string("open"))),
        layer("second", Some(0)),
    ]);
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| gives_up(&loss.code))
            .count(),
        1
    );
    assert_eq!(payloads(&result)[0]["fields"]["layer_index"], 1);
    assert_eq!(result.ir().model.presentation_layers.len(), 1);
}

#[test]
fn an_object_is_on_the_layer_its_attributes_name() {
    let mut point = f64s(&[1.0, 2.0, 3.0]);
    point.extend(short(LAYER_REFERENCE, 1));
    point.extend(short(END_OF_TABLE, 0));
    let line = legacy_line([0.0; 3], [1.0, 0.0, 0.0], 3);
    let mut attributed_line = short(LAYER_REFERENCE, 0);
    attributed_line.extend(&line[8..line.len() - 2]);

    let result = decoded(&[
        layer("curves", None),
        layer("points", None),
        chunk(super::super::TCODE_RH_POINT, &point),
        legacy_chunk(super::super::TCODE_LEGACY_CRV, &attributed_line),
        line,
    ]);
    assert_eq!(result.report().losses, []);
    assert_eq!(result.ir().geometry.bodies.len(), 3);
    let body_on = |name: &str| {
        let layer = result
            .ir()
            .model
            .presentation_layers
            .iter()
            .find(|layer| layer.name == name)
            .expect("the layer is transferred");
        let items = layer.items.iter().collect::<Vec<_>>();
        let [item] = items.as_slice() else {
            panic!("one item on {name}: {items:?}");
        };
        match &item.entity {
            PresentationItem::Body { body } => body.as_str().to_owned(),
            other => panic!("not a body: {other:?}"),
        }
    };
    assert_eq!(body_on("curves"), "rhino:object:body#curve-legacy-000000");
    assert_eq!(body_on("points"), "rhino:object:body#legacy-000000");
}

#[test]
fn a_two_segment_legacy_curve_produces_one_wire_body() {
    let mut curve = vec![3, 0];
    curve.extend(2_u16.to_le_bytes());
    curve.extend([0_u8; 48]);
    let seg = |from: [f64; 3], to: [f64; 3]| {
        let mut spline = vec![3_u8, 0, 2];
        spline.extend(2_u16.to_le_bytes());
        spline.extend([0, 0]);
        for value in from.iter().chain(&to) {
            spline.extend(value.to_le_bytes());
        }
        spline.extend(0.0_f64.to_le_bytes());
        spline.extend(1.0_f64.to_le_bytes());
        for point in [from, to] {
            for value in point {
                spline.extend(value.to_le_bytes());
            }
        }
        legacy_chunk(
            super::super::TCODE_LEGACY_SPL,
            &legacy_chunk(super::super::TCODE_LEGACY_SPLSTUFF, &spline),
        )
    };
    curve.extend(seg([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]));
    curve.extend(seg([1.0, 0.0, 0.0], [1.0, 1.0, 0.0]));
    let record = legacy_chunk(
        super::super::TCODE_LEGACY_CRV,
        &legacy_chunk(super::super::TCODE_LEGACY_CRVSTUFF, &curve),
    );
    let result = decoded(&[record]);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    let source = result.ir().geometry.curves[0].source_object.as_ref();
    assert_eq!(
        source.and_then(|source| source.geometry_role),
        Some(cadmpeg_ir::SourceGeometryRole::Independent)
    );
}

#[test]
fn a_gapped_legacy_curve_stays_composite_without_moving_endpoints() {
    let mut curve = vec![3, 0];
    curve.extend(2_u16.to_le_bytes());
    curve.extend([0_u8; 48]);
    let seg = |from: [f64; 3], to: [f64; 3]| {
        let mut spline = vec![3_u8, 0, 2];
        spline.extend(2_u16.to_le_bytes());
        spline.extend([0, 0]);
        for value in from.iter().chain(&to) {
            spline.extend(value.to_le_bytes());
        }
        spline.extend(0.0_f64.to_le_bytes());
        spline.extend(1.0_f64.to_le_bytes());
        for point in [from, to] {
            for value in point {
                spline.extend(value.to_le_bytes());
            }
        }
        legacy_chunk(
            super::super::TCODE_LEGACY_SPL,
            &legacy_chunk(super::super::TCODE_LEGACY_SPLSTUFF, &spline),
        )
    };
    curve.extend(seg([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]));
    curve.extend(seg([5.0, 0.0, 0.0], [6.0, 0.0, 0.0]));
    let record = legacy_chunk(
        super::super::TCODE_LEGACY_CRV,
        &legacy_chunk(super::super::TCODE_LEGACY_CRVSTUFF, &curve),
    );
    let result = decoded(&[record]);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    let composite = result
        .ir()
        .geometry
        .curves
        .iter()
        .find_map(|curve| match &curve.geometry {
            cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Composite { segments, .. },
            ) => Some(segments),
            _ => None,
        })
        .expect("gapped V1 curve stays composite");
    assert_eq!(composite.len(), 2);
    assert!(composite.iter().all(|segment| {
        segment.transition == cadmpeg_ir::geometry::CompositeCurveTransition::Discontinuous
    }));
    assert_eq!(
        result.report().losses,
        [],
        "no midpoint-join warning should be emitted for a stored gap"
    );
}

#[test]
fn an_object_with_unreadable_attributes_is_transferred_with_a_note() {
    let mut point = f64s(&[1.0, 2.0, 3.0]);
    point.extend([0xde, 0xad]);
    let result = decoded(&[chunk(super::super::TCODE_RH_POINT, &point)]);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert!(result
        .report()
        .notes
        .iter()
        .any(|note| note.starts_with("V1 object attributes at offset")));
}

#[test]
fn the_topology_around_a_stored_v1_point_is_derived() {
    let result = decoded(&[chunk(super::super::TCODE_RH_POINT, &f64s(&[1.0, 2.0, 3.0]))]);
    let geometry = &result.ir().geometry;
    let exactness = result.source_fidelity().annotations.exactness();
    for built in [
        geometry.vertices[0].id.as_str(),
        geometry.shells[0].id.as_str(),
        geometry.regions[0].id.as_str(),
        geometry.bodies[0].id.as_str(),
    ] {
        let note = exactness.get(built).expect("a built record has a mark");
        assert_eq!(note.entity(), cadmpeg_ir::Exactness::Derived, "{built}");
    }
    assert!(!exactness.contains_key(geometry.points[0].id.as_str()));
}

fn construction_plane() -> Vec<u8> {
    let mut body = v1_plane();
    body.extend(f64s(&[0.5]));
    body.extend(i32s(&[20, 5]));
    chunk(CPLANE, &body)
}

#[test]
fn a_named_construction_plane_states_its_plane_and_grid() {
    let payload = payload(parent(
        NAMED_CPLANE,
        &[chunk(NAME, &v1_string("roof")), construction_plane()],
    ));
    assert_eq!(payload["kind"], "NamedConstructionPlane");
    assert_eq!(payload["fields"]["name"]["text"], "roof");
    assert_eq!(
        payload["fields"]["construction_plane"],
        json!({
            "origin": [0.0, 0.0, 0.0],
            "x_axis": [1.0, 0.0, 0.0],
            "y_axis": [0.0, 1.0, 0.0],
            "grid_spacing": 0.5,
            "grid_line_count": 20,
            "grid_thick_frequency": 5,
        })
    );
}

#[test]
fn a_view_states_each_child() {
    let mut projection = i32s(&[2, 1]);
    projection.extend(f64s(&[1.0, 2.0, 3.0, 0.1, 0.2, 0.3, 40.0, 50.0]));
    let mut trace = v1_plane();
    trace.extend(f64s(&[6.0, 7.0]));
    trace.extend(v1_string("trace.bmp"));
    let children = [
        chunk(NAME, &v1_string("front")),
        construction_plane(),
        chunk(VIEW, &projection),
        short(SHOW_GRID, 1),
        short(SHOW_GRID_AXES, 0),
        short(SHOW_WORLD_AXES, 1),
        chunk(SNAP_SIZE, &f64s(&[0.25])),
        chunk(NEAR_CLIP_PLANE, &f64s(&[0.125])),
        chunk(VIEWPORT_POSITION, &f64s(&[0.0, 0.5, 0.75, 1.0])),
        chunk(TRACE_IMAGE, &trace),
        chunk(WALLPAPER, &v1_string("wall.bmp")),
        short(MAXIMIZED, 1),
        short(DISPLAY_MODE, 4),
    ];
    for (typecode, kind) in [(NAMED_VIEW, "NamedView"), (VIEWPORT, "Viewport")] {
        let payload = payload(parent(typecode, &children));
        assert_eq!(payload["kind"], kind);
        let fields = &payload["fields"];
        assert_eq!(fields["name"]["text"], "front");
        assert_eq!(fields["construction_plane"]["grid_line_count"], 20);
        assert_eq!(
            fields["view"],
            json!({
                "projection": 2,
                "valid": 1,
                "target": [1.0, 2.0, 3.0],
                "angles": [0.1, 0.2, 0.3],
                "view_size": 40.0,
                "camera_distance": 50.0,
            })
        );
        assert_eq!(fields["show_grid"], 1);
        assert_eq!(fields["show_grid_axes"], 0);
        assert_eq!(fields["show_world_axes"], 1);
        assert_eq!(fields["snap_size"], 0.25);
        assert_eq!(fields["near_clip_distance"], 0.125);
        assert_eq!(fields["position"], json!([0.0, 0.5, 0.75, 1.0]));
        assert_eq!(fields["trace_image"]["width"], 6.0);
        assert_eq!(fields["trace_image"]["path"]["text"], "trace.bmp");
        assert_eq!(fields["wallpaper"]["text"], "wall.bmp");
        assert_eq!(fields["maximized"], 1);
        assert_eq!(fields["display_mode"], 4);
    }
}

#[test]
fn a_view_without_an_end_marker_is_given_up_and_bad_snap_size_is_dropped() {
    assert_given_up(chunk(VIEWPORT, &short(SHOW_GRID, 1)));
    let result = decoded(&[parent(VIEWPORT, &[chunk(SNAP_SIZE, &f64s(&[f64::NAN]))])]);
    let [rec] = payloads(&result).try_into().expect("one view record");
    assert!(rec["fields"]["snap_size"].is_null());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::RhinoLossCode::PresentationRecordDropped.kind()));
}

#[test]
fn a_spotlight_reads_with_and_without_attributes() {
    let mut body = v1_plane();
    body.extend(f64s(&[1.0, 2.0, 0.5]));
    let bare = payload(chunk(SPOTLIGHT, &body));
    assert_eq!(bare["kind"], "Spotlight");
    assert_eq!(bare["fields"]["radius"], 1.0);
    assert_eq!(bare["fields"]["height"], 2.0);
    assert_eq!(bare["fields"]["hotspot"], 0.5);
    assert_eq!(bare["fields"]["layer_index"], json!(null));

    body.extend(chunk(NAME, &v1_string("key")));
    body.extend(short(LAYER_REFERENCE, 2));
    body.extend(short(RGB, 0x0003_0201));
    body.extend(short(END_OF_TABLE, 0));
    let attributed = payload(chunk(SPOTLIGHT, &body));
    assert_eq!(attributed["fields"]["name"]["text"], "key");
    assert_eq!(attributed["fields"]["layer_index"], 2);
    assert_eq!(attributed["fields"]["color"], "010203");
}

#[test]
fn v1_view_reports_repeated_name_and_keeps_last() {
    let view_record = parent(
        NAMED_VIEW,
        &[
            chunk(NAME, &v1_string("first")),
            chunk(NAME, &v1_string("second")),
        ],
    );
    let result = decoded(&[view_record]);
    let [rec] = payloads(&result).try_into().expect("one view record");
    assert_eq!(rec["fields"]["name"]["text"], "second");
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.code == crate::loss::RhinoLossCode::DuplicateRecordResolved.kind()
        }),
        "{:?}",
        result.report().losses
    );
}

#[test]
fn v1_view_drops_only_bad_target_child_and_keeps_name_and_plane() {
    let mut bad_view = i32s(&[0, 1]);
    bad_view.extend(f64s(&[f64::NAN, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.0]));
    let mut cplane = v1_plane();
    cplane.extend(f64s(&[1.0]));
    cplane.extend(i32s(&[10, 5]));
    let view_record = parent(
        NAMED_VIEW,
        &[
            chunk(NAME, &v1_string("kept")),
            chunk(CPLANE, &cplane),
            chunk(VIEW, &bad_view),
        ],
    );
    let result = decoded(&[view_record]);
    let recs = payloads(&result);
    assert_eq!(recs.len(), 1, "view must survive bad VIEW child: {recs:?}");
    assert_eq!(recs[0]["fields"]["name"]["text"], "kept");
    assert!(recs[0]["fields"]["construction_plane"].is_object());
    assert!(recs[0]["fields"]["view"].is_null());
    assert!(
        !result.report().losses.is_empty(),
        "bad VIEW child must be reported"
    );
}

#[test]
fn v1_layer_and_spotlight_drop_only_bad_child_and_keep_siblings() {
    let bad_layer = parent(
        LAYER,
        &[
            chunk(LAYER_NAME, &v1_string("kept-layer")),
            chunk(LAYER_NAME, &[0xff, 0xff, 0xff, 0xff]),
        ],
    );
    let mut spot_body = v1_plane();
    spot_body.extend(f64s(&[1.0, 2.0, 0.5]));
    let bad_spotlight = parent(
        SPOTLIGHT,
        &[
            spot_body,
            chunk(NAME, &v1_string("kept-spot")),
            chunk(NAME, &[0xff, 0xff, 0xff, 0xff]),
        ],
    );
    let result = decoded(&[bad_layer, bad_spotlight]);
    let recs = payloads(&result);
    assert_eq!(recs.len(), 2, "layer and spotlight must survive: {recs:?}");
    assert_eq!(recs[0]["fields"]["name"]["text"], "kept-layer");
    assert_eq!(recs[1]["fields"]["name"]["text"], "kept-spot");
    assert!(
        result.report().losses.len() >= 2,
        "expected dropped-child losses for layer and spotlight: {:?}",
        result.report().losses
    );
}

#[test]
fn v1_layer_reference_uses_last_child_and_reports_duplicate_resolved() {
    let object = parent(
        super::super::TCODE_RH_POINT,
        &[
            vec![0_u8; 24],
            short(LAYER_REFERENCE, 1),
            short(LAYER_REFERENCE, 2),
        ],
    );
    let parsed = crate::chunks::chunk_at(
        &object,
        0,
        object.len(),
        crate::chunks::ArchiveVersion::V1,
        false,
    )
    .expect("object chunk");
    let mut losses = Vec::new();
    let layer = super::layer_reference(&object, &parsed, &mut losses)
        .expect("layer reference")
        .expect("present layer reference");
    assert_eq!(layer, 2, "last layer reference child must win");
    assert!(
        losses
            .iter()
            .any(|loss| loss.code == crate::loss::RhinoLossCode::DuplicateRecordResolved.kind()),
        "expected DuplicateRecordResolved for duplicate layer reference: {losses:?}"
    );
}
