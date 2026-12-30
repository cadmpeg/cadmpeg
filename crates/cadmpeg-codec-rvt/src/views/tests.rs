// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the `views` module helpers, RTF extraction, and CADIR projection.

use std::collections::BTreeMap;

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::assets::AssetContent;
use cadmpeg_ir::drawings::{CurveSource, DrawingDefinition};
use cadmpeg_ir::pmi::PmiDefinition;
use cadmpeg_ir::views::ViewProjection;
use cadmpeg_ir::CadIr;

use crate::ids::DocKey;
use crate::loss::RvtLossCode;
use crate::model::{LevelEntry, RvtModel};
use crate::test_support::minimal_png;

use super::helpers::{extract_rtf, is_user_view_class};
use super::settings_classes::is_settings_only_class;
use super::types::{
    BoundedSpace, CurveElemKind, CurveLineRecord, DimKind, DimSegment, DimensionRecord,
    GridGeometry, GridRecord, ImageHolderRecord, ImageSymbolRecord, ImportRecord,
    ImportSymbolRecord, LeaderRecord, ModelTextRecord, PointCloudTypeRecord, RawCurve3d,
    RevisionRecord, ScheduleCell, ScheduleField, ScheduleFilter, ScheduleRecord, ScheduleSort,
    SheetMeta, TagRecord, TextNoteRecord, ViewKind, ViewPlane, ViewRange, ViewRecord, ViewerRecord,
    ViewportRecord, ViewportStyle,
};

#[test]
fn extracts_plain_text_font_and_size_from_rtf() {
    let rtf = br"{\rtf1\ansi\ansicpg1252\deff0{\fonttbl{\f0\fnil Arial;}}{\colortbl ;\red0\green0\blue0;}\viewkind4\uc1\pard\cf1\f0\fs48 Exterior\par}";
    let (text, font, size_pt) = extract_rtf(rtf);
    assert_eq!(text.as_deref(), Some("Exterior"));
    assert_eq!(font.as_deref(), Some("Arial"));
    assert_eq!(size_pt, Some(24.0));

    // Multi-word font name, unicode escape, escaped braces, and CP-1252 byte.
    let rich = br"{\rtf1{\fonttbl{\f0\fnil\fcharset0 Times New Roman;}}{\*\generator Foo;}\fs20 A\u176? \{B\}\'96C\par}";
    let (text, font, size_pt) = extract_rtf(rich);
    assert_eq!(text.as_deref(), Some("A\u{b0} {B}\u{2013}C"));
    assert_eq!(font.as_deref(), Some("Times New Roman"));
    assert_eq!(size_pt, Some(10.0));

    // Non-RTF input returns empty fields without panicking.
    assert_eq!(extract_rtf(b"plain text"), (None, None, None));
}

#[test]
fn classifies_user_views_and_settings_only_classes() {
    assert!(is_user_view_class("DBViewPlan"));
    assert!(is_user_view_class("DBView3d"));
    assert!(is_user_view_class("DBViewSection"));
    assert!(is_user_view_class("DBViewDrafting"));
    assert!(is_user_view_class("DBViewSchedule"));
    assert!(is_user_view_class("DBViewLegend"));
    assert!(!is_user_view_class("DBViewProject"));
    assert!(!is_user_view_class("DBViewType"));
    assert!(!is_user_view_class("DBViewPlanCutter"));

    assert!(is_settings_only_class("<tag:None>"));
    assert!(is_settings_only_class("AutoJoinTracker"));
    assert!(is_settings_only_class("STEPExportSettings"));
    assert!(is_settings_only_class("BrowserOrganization"));
    assert!(is_settings_only_class("ViewSheetSet"));
    assert!(is_settings_only_class("MultiReferenceAnnotationType"));
    assert!(!is_settings_only_class("DBViewPlan"));
    assert!(!is_settings_only_class("TextNote"));
}

fn empty_view(id: u64, class_name: &str, kind: ViewKind, name: &str) -> ViewRecord {
    ViewRecord {
        id,
        doc: DocKey::Main,
        class_name: class_name.to_owned(),
        kind,
        name: name.to_owned(),
        description: None,
        scale: Some(100.0),
        plane: Some(ViewPlane {
            origin_ft: [0.0, 0.0, 0.0],
            horz_dir: [1.0, 0.0, 0.0],
            vert_dir: [0.0, 1.0, 0.0],
            view_dir: [0.0, 0.0, 1.0],
        }),
        viewer_id: None,
        template_id: None,
        is_template: Some(false),
        assoc_level_id: None,
        gen_elem_id: None,
        view_range: None,
        detail_level: Some(2),
        discipline: Some(1),
        display_mode: None,
        phase_id: None,
        phase_filter_id: None,
        parts_visibility: None,
        hidden_element_ids: Vec::new(),
        excluded_category_ids: Vec::new(),
        use_true_north: Some(false),
        sheet: None,
    }
}

#[test]
fn emits_views_sheets_cameras_datums_annotations_media_and_losses() {
    let mut model = RvtModel::default();
    let mut vdata = super::ViewsData::default();
    model.levels.insert(
        10,
        LevelEntry {
            name: Some("L1".to_owned()),
            elevation_ft: Some(0.0),
        },
    );

    // Plan view with view range, hidden element, excluded category, and detail line.
    let mut plan = empty_view(100, "DBViewPlan", ViewKind::Plan, "Level 1 Plan");
    plan.gen_elem_id = Some(10);
    plan.view_range = Some(ViewRange {
        bottom: 0.0,
        cut_plane: 4.0,
        view_depth: -1.0,
        top: 8.0,
    });
    plan.hidden_element_ids = vec![501];
    plan.excluded_category_ids = vec![-2_000_100];
    vdata.views.insert(100, plan);
    vdata.curves.insert(
        150,
        CurveLineRecord {
            kind: CurveElemKind::DetailLine,
            owner_view_id: Some(100),
            curve: Some(RawCurve3d::Line {
                start_ft: [0.0, 0.0, 0.0],
                end_ft: [10.0, 0.0, 0.0],
            }),
        },
    );
    vdata.curves.insert(
        151,
        CurveLineRecord {
            kind: CurveElemKind::ModelLine,
            owner_view_id: None,
            curve: Some(RawCurve3d::Line {
                start_ft: [0.0, 0.0, 0.0],
                end_ft: [5.0, 5.0, 0.0],
            }),
        },
    );

    // Orthographic 3D view with active section box.
    let mut v3d_ortho = empty_view(200, "DBView3d", ViewKind::ThreeD, "Ortho 3D");
    v3d_ortho.viewer_id = Some(201);
    vdata.views.insert(200, v3d_ortho);
    vdata.model_clip_boxes.insert(
        202,
        BoundedSpace {
            origin_ft: [0.0, 0.0, 0.0],
            basis: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            bounds_ft: [[-10.0, 10.0], [-10.0, 10.0], [0.0, 12.0]],
            active: [[true, true], [true, true], [true, true]],
            is_on: Some(true),
        },
    );
    vdata.viewers.insert(
        201,
        ViewerRecord {
            parent_view_id: None,
            model_clip_box_id: Some(202),
            bounded_space: Some(BoundedSpace {
                origin_ft: [0.0, 0.0, 10.0],
                basis: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]],
                bounds_ft: [[-20.0, 20.0], [-15.0, 15.0], [0.1, 100.0]],
                active: [[true, true], [true, true], [false, false]],
                is_on: Some(true),
            }),
            crop_on: true,
            annotation_crop_active: false,
            annotation_crop: None,
            reflected: Some(false),
            // Slightly off `look` within tolerance to verify `up` orthogonalizes against `eye -> target`.
            target_pos_ft: Some([0.0, 0.2, 0.0]),
            proj_method: Some(1),
            proj_dist_ft: Some(0.1),
        },
    );

    // Perspective 3D view (proj_method == 2) verifying FOV = 2 * atan(half_h / proj_dist).
    let mut v3d_persp = empty_view(210, "DBView3d", ViewKind::ThreeD, "Persp 3D");
    v3d_persp.viewer_id = Some(211);
    vdata.views.insert(210, v3d_persp);
    vdata.viewers.insert(
        211,
        ViewerRecord {
            parent_view_id: None,
            model_clip_box_id: None,
            bounded_space: Some(BoundedSpace {
                origin_ft: [0.0, 0.0, 10.0],
                basis: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]],
                bounds_ft: [
                    [-0.049_978_87, 0.049_978_87],
                    [-0.028_113_114, 0.028_113_114],
                    [0.2, 100.0],
                ],
                active: [[true, true], [true, true], [false, false]],
                is_on: Some(true),
            }),
            crop_on: true,
            annotation_crop_active: false,
            annotation_crop: None,
            reflected: Some(false),
            // Slightly off `look` within tolerance to verify `up` orthogonalizes against `eye -> target`.
            target_pos_ft: Some([0.0, 0.2, 0.0]),
            proj_method: Some(2),
            proj_dist_ft: Some(0.1),
        },
    );

    // Section view deriving from Plan 100.
    let mut section = empty_view(250, "DBViewSection", ViewKind::Section, "Section A");
    section.viewer_id = Some(251);
    vdata.views.insert(250, section);
    vdata.viewers.insert(
        251,
        ViewerRecord {
            parent_view_id: Some(100),
            model_clip_box_id: None,
            bounded_space: None,
            crop_on: false,
            annotation_crop_active: false,
            annotation_crop: None,
            reflected: None,
            target_pos_ft: None,
            proj_method: None,
            proj_dist_ft: None,
        },
    );

    // Sheet with revision and 3 viewports covering orientations 0, 1, 2.
    vdata.revisions.insert(
        310,
        RevisionRecord {
            number: Some("A".to_owned()),
        },
    );
    let mut sheet = empty_view(300, "DBViewDrafting", ViewKind::Sheet, "Plans");
    sheet.sheet = Some(SheetMeta {
        number: "A101".to_owned(),
        revision_ids: vec![310],
        ..SheetMeta::default()
    });
    vdata.views.insert(300, sheet);
    vdata.viewport_styles.insert(
        320,
        ViewportStyle {
            show_label: Some(1),
            show_extension_line: Some(true),
        },
    );
    for (vid, target, ori) in [(330, 100, 0), (331, 200, 1), (332, 250, 2)] {
        vdata.viewports.insert(
            vid,
            ViewportRecord {
                id: vid,
                sheet_id: Some(300),
                view_id: Some(target),
                attr_id: Some(320),
                detail_number: Some(format!("{}", vid - 329)),
                offset_ft: Some([1.0, 2.0, 0.0]),
                scale: Some(1.0 / 100.0),
                orientation: Some(ori),
            },
        );
    }

    // Schedule with columns, filter, sort, stored cells, and one editable cell.
    vdata.views.insert(
        400,
        empty_view(400, "DBViewSchedule", ViewKind::Schedule, "Room Schedule"),
    );
    vdata.schedules.insert(
        400,
        ScheduleRecord {
            name: "Room Schedule".to_owned(),
            category_id: Some(-2_000_160),
            itemized: Some(true),
            flags: 0,
            fields: vec![ScheduleField {
                id: 1,
                heading: "Name".to_owned(),
                param_id: Some(-1_006_901),
                hidden: false,
            }],
            filters: vec![ScheduleFilter {
                field_id: 1,
                filter_type: 1,
                value_summary: "A".to_owned(),
            }],
            sorts: vec![ScheduleSort {
                field_id: 1,
                descending: false,
            }],
            rows: vec![vec![
                ScheduleCell::Text("Lobby".to_owned()),
                ScheduleCell::Editable,
            ]],
            rows_truncated: false,
        },
    );

    // Grids: line, arc, and malformed (missing geometry costs only itself).
    vdata.grids.insert(
        500,
        GridRecord {
            id: 500,
            doc: DocKey::Main,
            name: "A".to_owned(),
            geometry: Some(GridGeometry::Line {
                start_ft: [0.0, -5.0],
                end_ft: [0.0, 20.0],
                reach_z_ft: [-2.0, 20.0],
            }),
        },
    );
    vdata.grids.insert(
        501,
        GridRecord {
            id: 501,
            doc: DocKey::Main,
            name: "B".to_owned(),
            geometry: Some(GridGeometry::Arc {
                center_ft: [0.0, 0.0],
                radius_ft: 10.0,
                start_ft: [10.0, 0.0],
                middle_ft: [7.071_067_811_865_475, 7.071_067_811_865_475],
                end_ft: [0.0, 10.0],
                anticlockwise: true,
                reach_z_ft: [-2.0, 20.0],
            }),
        },
    );
    vdata.grids.insert(
        502,
        GridRecord {
            id: 502,
            doc: DocKey::Main,
            name: "BAD".to_owned(),
            geometry: None,
        },
    );

    // Dimensions, tag, text note, and model text.
    vdata.dimensions.insert(
        600,
        DimensionRecord {
            id: 600,
            doc: DocKey::Main,
            class_name: "LinearDimString".to_owned(),
            kind: DimKind::Linear,
            owner_view_id: Some(100),
            style_id: None,
            origin_ft: Some([2.0, 3.0, 0.0]),
            segments: vec![DimSegment {
                value: Some(10.0),
                prefix: Some("TYP".to_owned()),
                value_override: Some("EQ".to_owned()),
                ..DimSegment::default()
            }],
            ref_elem_ids: vec![700],
            display_elevation: None,
        },
    );
    vdata.dimensions.insert(
        601,
        DimensionRecord {
            id: 601,
            doc: DocKey::Main,
            class_name: "SpotElevation".to_owned(),
            kind: DimKind::SpotSlope,
            owner_view_id: Some(100),
            style_id: None,
            origin_ft: Some([1.0, 1.0, 0.0]),
            segments: Vec::new(),
            ref_elem_ids: Vec::new(),
            display_elevation: Some(0.05),
        },
    );
    vdata.tags.insert(
        610,
        TagRecord {
            id: 610,
            doc: DocKey::Main,
            class_name: "RoomTag".to_owned(),
            owner_view_id: Some(100),
            symbol_id: Some(611),
            tagged_elem_ids: vec![701],
            head_pos_ft: Some([4.0, 5.0, 0.0]),
            rotation_rad: Some(0.0),
            text: Some("101".to_owned()),
            has_leader: true,
        },
    );
    vdata.text_notes.insert(
        620,
        TextNoteRecord {
            id: 620,
            doc: DocKey::Main,
            owner_view_id: Some(100),
            attr_id: None,
            text: Some("Note text".to_owned()),
            font_name: Some("Arial".to_owned()),
            rtf_font_size_pt: Some(12.0),
            origin_ft: Some([2.0, 2.0, 0.0]),
            base_vec: Some([1.0, 0.0, 0.0]),
            height_ft: None,
            width_ft: Some(5.0),
            line_width_ft: None,
            no_wrapping: false,
            leaders: vec![LeaderRecord {}],
        },
    );
    vdata.model_texts.insert(
        630,
        ModelTextRecord {
            id: 630,
            doc: DocKey::Main,
            attr_id: None,
            host_id: Some(702),
            extrusion_height_ft: Some(0.25),
            text: Some("SIGN".to_owned()),
            font_name: Some("Arial".to_owned()),
            height_ft: Some(1.0),
            bold: false,
            italic: false,
            origin_ft: Some([0.0, 0.0, 5.0]),
        },
    );

    // Import (via Slave -> Master), embedded raster ImageSymbol via ImageHolder, point cloud, decal.
    vdata.import_symbols.insert(
        800,
        ImportSymbolRecord {
            name: Some("plan.dwg".to_owned()),
            master_symbol_id: None,
            path: Some("imports/plan.dwg".to_owned()),
            file_name: Some("plan.dwg".to_owned()),
        },
    );
    vdata.import_symbols.insert(
        801,
        ImportSymbolRecord {
            name: None,
            master_symbol_id: Some(800),
            path: None,
            file_name: None,
        },
    );
    vdata.imports.insert(
        802,
        ImportRecord {
            id: 802,
            doc: DocKey::Main,
            symbol_id: Some(801),
            path: None,
            file_name: None,
        },
    );
    vdata.image_holders.insert(
        810,
        ImageHolderRecord {
            embedded_bytes: Some(minimal_png(2, 2)),
        },
    );
    vdata.image_symbols.insert(
        811,
        ImageSymbolRecord {
            id: 811,
            name: Some("logo.png".to_owned()),
            page_number: None,
            image_holder_id: Some(810),
            path: None,
            embedded_bytes: None,
        },
    );
    vdata.point_cloud_types.insert(
        820,
        PointCloudTypeRecord {
            id: 820,
            name: Some("scan.rcp".to_owned()),
            path: Some("scans/scan.rcp".to_owned()),
        },
    );
    vdata.point_clouds.insert(821);
    vdata.decals.insert(830);

    // Pending annotations & settings-only records.
    vdata.filled_regions.insert(900);
    vdata.revision_clouds.insert(901);
    vdata.matchlines.insert(902);
    vdata.legend_components.insert(903);
    vdata
        .settings_only_counts
        .insert("BrowserOrganization".to_owned(), 3);

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())
        .expect("decode context");
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    let mut ir = CadIr::empty();
    // discarded-value: stating the root definition on `ir` matches decode.rs
    let _ = ir
        .state_root_definition(
            &ctx,
            crate::ids::root_definition_id(),
            cadmpeg_ir::ExternalDocument::default(),
        )
        .expect("root definition");
    let mut losses = Vec::new();
    let placement = crate::structure::PlacementData::default();
    let elem_geoms = BTreeMap::new();
    super::emit(
        &ctx,
        &super::ViewEmitInputs {
            model: &model,
            views: &vdata,
            placement: &placement,
            elem_geoms: &elem_geoms,
        },
        &mut attributes,
        &mut ir,
        &mut losses,
    )
    .expect("emit succeeds");

    // Neutral IR validation must pass cleanly.
    crate::decode::sort_and_dedup_ir(&mut ir);
    let report = validate_neutral(&ir).expect("validate_neutral runs");
    assert!(
        report.is_ok(),
        "unexpected validation findings: {:?}",
        report.findings
    );

    // Zero building definitions/occurrences are created beyond the root definition.
    assert_eq!(ir.model.product_definitions.len(), 1);
    assert!(ir.model.occurrences.is_empty());

    // 5 non-sheet views + 1 sheet = 6 drawings.
    assert_eq!(ir.model.drawings.len(), 6);
    let plan_drawing = ir
        .model
        .drawings
        .iter()
        .find(|d| d.name.as_deref() == Some("Level 1 Plan"))
        .expect("plan drawing");
    if let DrawingDefinition::View(v) = &plan_drawing.definition {
        // 1 detail line + 2 valid grids (BAD grid skipped).
        assert_eq!(v.curves.len(), 3);
        let centerlines = v
            .curves
            .iter()
            .filter(|c| c.source == Some(CurveSource::CenterLine))
            .count();
        assert_eq!(centerlines, 2);
    } else {
        panic!("expected View definition for plan");
    }

    let sheet_drawing = ir
        .model
        .drawings
        .iter()
        .find(|d| d.name.as_deref() == Some("A101 - Plans"))
        .expect("sheet drawing");
    if let DrawingDefinition::Sheet(s) = &sheet_drawing.definition {
        assert_eq!(s.items.len(), 3);
        assert_eq!(s.revision.as_ref().map(NonBlankString::as_str), Some("A"));
        assert!(s.items[0].rotation.is_none());
        let r1 = s.items[1].rotation.expect("CW rotation").get();
        let r2 = s.items[2].rotation.expect("CCW rotation").get();
        assert!((r1 + std::f64::consts::FRAC_PI_2).abs() < 1.0e-9);
        assert!((r2 - std::f64::consts::FRAC_PI_2).abs() < 1.0e-9);
    } else {
        panic!("expected Sheet definition");
    }

    // Ortho & perspective cameras + section box.
    assert_eq!(ir.model.saved_views.len(), 2);
    let ortho_sv = ir
        .model
        .saved_views
        .iter()
        .find(|sv| sv.name.as_deref() == Some("Ortho 3D"))
        .expect("ortho saved view");
    assert!(matches!(
        ortho_sv.camera.as_ref().map(|c| &c.projection),
        Some(ViewProjection::Orthographic { .. })
    ));
    assert_eq!(ortho_sv.section.as_ref().map(|s| s.planes.len()), Some(6));

    let persp_sv = ir
        .model
        .saved_views
        .iter()
        .find(|sv| sv.name.as_deref() == Some("Persp 3D"))
        .expect("persp saved view");
    match persp_sv.camera.as_ref().map(|c| &c.projection) {
        Some(ViewProjection::Perspective { field_of_view }) => {
            let deg = field_of_view.get().to_degrees();
            assert!((deg - 31.40).abs() < 0.05, "unexpected vfov {deg}");
        }
        other => panic!("expected Perspective camera, got {other:?}"),
    }

    // Datums (3 grids), dimensions, tags, text note, model text.
    let datum_count = ir
        .model
        .pmi
        .iter()
        .filter(|p| matches!(p.definition, PmiDefinition::Datum { .. }))
        .count();
    assert_eq!(datum_count, 3);
    assert_eq!(
        attributes.get("rvt.dimension_count").map(String::as_str),
        Some("2")
    );
    assert_eq!(
        attributes.get("rvt.tag_count").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        attributes.get("rvt.text_note_count").map(String::as_str),
        Some("1")
    );

    // Assets: 1 external import (resolved Slave -> Master), 1 embedded PNG (ImageHolder), 1 point cloud.
    assert_eq!(ir.model.assets.len(), 3);
    assert!(ir.model.assets.iter().any(|a| matches!(
        &a.content,
        AssetContent::External { uri } if uri.as_str() == "imports/plan.dwg"
    )));
    assert!(ir
        .model
        .assets
        .iter()
        .any(|a| matches!(a.content, AssetContent::Embedded { .. })));

    // Named losses emitted for every partial/pending category.
    for code in [
        RvtLossCode::GridGeometryUnreadable,
        RvtLossCode::ScheduleContentPartial,
        RvtLossCode::ImportDrawingGeometryPending,
        RvtLossCode::MediaAssetUnresolved,
        RvtLossCode::AnnotationGeometryPending,
        RvtLossCode::SettingsRecordsOmitted,
    ] {
        assert!(
            losses.iter().any(|note| code.matches(note)),
            "missing expected loss {code:?}"
        );
    }
}

fn make_obj(pairs: Vec<(&str, crate::value::FieldValue)>) -> crate::value::ObjData {
    let mut items = pairs;
    items.sort_by(|a, b| a.0.cmp(b.0));
    let keys: std::sync::Arc<[std::sync::Arc<str>]> = items
        .iter()
        .map(|(k, _)| std::sync::Arc::from(*k))
        .collect::<Vec<_>>()
        .into();
    let values = items
        .into_iter()
        .map(|(_, v)| v)
        .collect::<Vec<_>>()
        .into_boxed_slice();
    crate::value::ObjData { keys, values }
}

fn make_graph(objs: Vec<(&str, crate::value::ObjData)>) -> crate::reader::ObjectGraph {
    let objects = objs
        .into_iter()
        .enumerate()
        .map(|(i, (cls, fields))| crate::reader::GraphObject {
            class_tag: u16::try_from(12 + i).unwrap_or(12),
            class_name: std::sync::Arc::from(cls),
            token: 0,
            fields,
        })
        .collect();
    crate::reader::ObjectGraph::from_test_parts(objects, Vec::new())
}

#[test]
fn text_note_and_tag_note_decode_rtf_from_bytes_and_array() {
    use crate::model::ElementSummary;
    use crate::value::FieldValue;

    let rtf = br"{\rtf1\ansi{\fonttbl{\f0\fnil Arial;}}\fs24 Sample note\par}".to_vec();
    let bytes_rtf_graph = make_graph(vec![
        (
            "TextNote",
            make_obj(vec![
                ("m_arrTextFragments", FieldValue::Array(Box::new([]))),
                ("m_bNoWrapping", FieldValue::Bool(true)),
            ]),
        ),
        (
            "RtfData",
            make_obj(vec![(
                "m_arrRtfStream",
                FieldValue::Bytes(rtf.clone().into_boxed_slice()),
            )]),
        ),
    ]);
    let array_rtf_graph = make_graph(vec![
        ("TextNote", make_obj(vec![])),
        (
            "RtfData",
            make_obj(vec![(
                "m_arrRtfStream",
                FieldValue::Array(
                    rtf.iter()
                        .map(|&b| FieldValue::Char(b))
                        .collect::<Vec<_>>()
                        .into_boxed_slice(),
                ),
            )]),
        ),
    ]);
    let tag_bytes_graph = make_graph(vec![
        ("TagNote", make_obj(vec![])),
        (
            "RtfData",
            make_obj(vec![(
                "m_arrRtfStream",
                FieldValue::Bytes(rtf.into_boxed_slice()),
            )]),
        ),
    ]);

    let entries = super::dispatch_entries();
    let tn_handler = entries
        .iter()
        .find(|(name, _)| *name == "TextNote")
        .expect("TextNote handler")
        .1;
    let tag_handler = entries
        .iter()
        .find(|(name, _)| *name == "TagNote")
        .expect("TagNote handler")
        .1;

    let mut vdata = super::ViewsData::default();
    tn_handler(
        &ElementSummary {
            id: 1001,
            class_name: "TextNote".to_owned(),
            ..ElementSummary::default()
        },
        &bytes_rtf_graph,
        &mut vdata,
    );
    tn_handler(
        &ElementSummary {
            id: 1002,
            class_name: "TextNote".to_owned(),
            ..ElementSummary::default()
        },
        &array_rtf_graph,
        &mut vdata,
    );
    tag_handler(
        &ElementSummary {
            id: 1003,
            class_name: "TagNote".to_owned(),
            ..ElementSummary::default()
        },
        &tag_bytes_graph,
        &mut vdata,
    );

    let tn1 = vdata.text_notes.get(&1001).expect("bytes text note");
    assert_eq!(tn1.text.as_deref(), Some("Sample note"));
    assert_eq!(tn1.font_name.as_deref(), Some("Arial"));
    assert_eq!(tn1.rtf_font_size_pt, Some(12.0));

    let tn2 = vdata.text_notes.get(&1002).expect("array text note");
    assert_eq!(tn2.text.as_deref(), Some("Sample note"));

    let tag = vdata.tags.get(&1003).expect("bytes tag note");
    assert_eq!(tag.text.as_deref(), Some("Sample note"));
}

#[test]
fn sheet_size_computed_from_rotated_titleblock_wire_bounds() {
    use cadmpeg_ir::brep::wire_body::WireBodyIds;
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds, Point, Vertex};
    use cadmpeg_ir::transform::Transform;

    use crate::geometry::ElementGeometry;
    use crate::ids;
    use crate::structure::{FamilyInstanceRecord, FamilyMetaRecord, PlacementData, SymbolRecord};

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())
        .expect("decode context");
    let mut ir = CadIr::empty();
    // discarded-value: stating the root definition on `ir` matches decode.rs
    let _ = ir
        .state_root_definition(
            &ctx,
            ids::root_definition_id(),
            cadmpeg_ir::ExternalDocument::default(),
        )
        .expect("root definition");

    // Wire rectangle [2.5, -1.0]..[842.5, 593.0] => 840 x 594 mm in symbol space.
    let corners = [
        [2.5, -1.0, 0.0],
        [842.5, -1.0, 0.0],
        [842.5, 593.0, 0.0],
        [2.5, 593.0, 0.0],
    ];
    let mut vids = Vec::new();
    for (i, c) in corners.iter().enumerate() {
        let ord = u32::try_from(i).unwrap_or(0);
        let pid = ids::point_id(DocKey::Main, 50, ord);
        let vid = ids::vertex_id(DocKey::Main, 50, ord);
        ir.geometry.points.push(Point::new(
            pid.clone(),
            FinitePoint3::new((*c).into()).expect("pt"),
            None,
        ));
        ir.geometry.vertices.push(Vertex::new(vid.clone(), pid));
        vids.push(vid);
    }
    let mut eids = Vec::new();
    for i in 0..4_u32 {
        let a = corners[usize::try_from(i).unwrap_or(0)];
        let b = corners[usize::try_from((i + 1) % 4).unwrap_or(0)];
        let dir =
            cadmpeg_ir::scalar::UnitVector3::normalized([b[0] - a[0], b[1] - a[1], 0.0].into())
                .expect("dir");
        let cid = ids::curve_id(DocKey::Main, 50, i);
        let line = LineCurve::new(FinitePoint3::new(a.into()).expect("a"), dir);
        ir.geometry.curves.push(Curve::new(
            cid.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
        ));
        let eid = ids::edge_id(DocKey::Main, 50, i);
        let mut edge = Edge::new(eid.clone(), EdgeCarrier::unbounded(Some(cid)));
        edge.ends = Some(EdgeEnds::new(
            vids[usize::try_from(i).unwrap_or(0)].clone(),
            vids[usize::try_from((i + 1) % 4).unwrap_or(0)].clone(),
        ));
        ir.geometry.edges.push(edge);
        eids.push(eid);
    }
    let body_id = ids::body_id(DocKey::Main, 50, 0);
    let region_id = ids::region_id(DocKey::Main, 50, 0);
    let shell_id = ids::shell_id(DocKey::Main, 50, 0);
    ir.geometry
        .push_wire_body(
            WireBodyIds {
                body: body_id.clone(),
                region: region_id,
                shell: shell_id,
            },
            eids,
            Vec::new(),
        )
        .expect("wire body");

    let mut elem_geoms = BTreeMap::new();
    elem_geoms.insert(
        50,
        ElementGeometry {
            bodies: vec![body_id],
            ..ElementGeometry::default()
        },
    );

    let mut placement = PlacementData::default();
    placement.families.insert(
        40,
        FamilyMetaRecord {
            name: Some("TitleBlock".to_owned()),
            category_id: Some(-2_000_280),
        },
    );
    placement.symbols.insert(
        50,
        SymbolRecord {
            class_name: "FamilySymbol".to_owned(),
            name: Some("A1".to_owned()),
            family_id: Some(40),
            master_id: None,
            category_id: None,
        },
    );
    // Rotate titleblock 90 degrees so width and height swap to 594 x 840 mm.
    let rot90 = Transform::affine([
        [0.0, -1.0, 0.0, 0.0],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .expect("rot90");
    placement.family_instances.insert(
        60,
        FamilyInstanceRecord {
            id: 60,
            owner_view_id: Some(300),
            drawn_symbol_id: Some(50),
            transform_mm: Some(rot90),
            ..FamilyInstanceRecord::default()
        },
    );

    let mut vdata = super::ViewsData::default();
    let mut sheet = empty_view(300, "DBViewDrafting", ViewKind::Sheet, "Cover");
    sheet.sheet = Some(SheetMeta {
        number: "A001".to_owned(),
        ..SheetMeta::default()
    });
    vdata.views.insert(300, sheet);

    let mut attributes = BTreeMap::new();
    let mut losses = Vec::new();
    let rvt_model = RvtModel::default();
    super::emit(
        &ctx,
        &super::ViewEmitInputs {
            model: &rvt_model,
            views: &vdata,
            placement: &placement,
            elem_geoms: &elem_geoms,
        },
        &mut attributes,
        &mut ir,
        &mut losses,
    )
    .expect("emit succeeds");

    let sheet_drawing = ir
        .model
        .drawings
        .iter()
        .find(|d| d.name.as_deref() == Some("A001 - Cover"))
        .expect("sheet drawing");
    let DrawingDefinition::Sheet(s) = &sheet_drawing.definition else {
        panic!("expected sheet");
    };
    let sz = s.size.expect("sheet size");
    assert!((sz.width.get() - 594.0).abs() < 1.0e-6);
    assert!((sz.height.get() - 840.0).abs() < 1.0e-6);
}

#[test]
fn dimension_and_tag_resolve_emitted_occurrence_and_product_targets() {
    use cadmpeg_ir::pmi::PmiTarget;
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};

    use crate::ids;
    use crate::structure::PlacementData;

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())
        .expect("decode context");
    let mut ir = CadIr::empty();
    // discarded-value: stating the root definition on `ir` matches decode.rs
    let _ = ir
        .state_root_definition(
            &ctx,
            ids::root_definition_id(),
            cadmpeg_ir::ExternalDocument::default(),
        )
        .expect("root definition");

    let def_700 = ids::inplace_definition_id(DocKey::Main, 700);
    let occ_700 = ids::occurrence_id(DocKey::Main, 700, 0);
    let def_701 = ids::inplace_definition_id(DocKey::Main, 701);
    let mut pd700 = ProductDefinition::new(def_700.clone(), Storage::Embedded);
    pd700.kind = Some(ProductDefinitionKind::Object);
    let mut pd701 = ProductDefinition::new(def_701.clone(), Storage::Embedded);
    pd701.kind = Some(ProductDefinitionKind::Object);
    ir.model.product_definitions.push(pd700);
    ir.model.product_definitions.push(pd701);
    ir.model.product_definitions.sort_by(|a, b| a.id.cmp(&b.id));
    ir.model
        .occurrences
        .push(Occurrence::new(occ_700.clone(), def_700, None));
    let root_idx = ir
        .model
        .product_definitions
        .iter()
        .position(|pd| pd.id == ids::root_definition_id())
        .expect("root_def index");
    ir.model.product_definitions[root_idx]
        .occurrences
        .push(occ_700.clone());

    let mut vdata = super::ViewsData::default();
    vdata.dimensions.insert(
        900,
        DimensionRecord {
            id: 900,
            doc: DocKey::Main,
            class_name: "LinearDimString".to_owned(),
            kind: DimKind::Linear,
            owner_view_id: None,
            style_id: None,
            origin_ft: None,
            segments: vec![DimSegment {
                value: Some(1.0),
                ..DimSegment::default()
            }],
            ref_elem_ids: vec![700, 701, 702],
            display_elevation: None,
        },
    );

    let mut attributes = BTreeMap::new();
    let mut losses = Vec::new();
    let rvt_model = RvtModel::default();
    let placement = PlacementData::default();
    let elem_geoms = BTreeMap::new();
    super::emit(
        &ctx,
        &super::ViewEmitInputs {
            model: &rvt_model,
            views: &vdata,
            placement: &placement,
            elem_geoms: &elem_geoms,
        },
        &mut attributes,
        &mut ir,
        &mut losses,
    )
    .expect("emit succeeds");

    let dim = ir
        .model
        .pmi
        .iter()
        .find(|p| matches!(p.definition, PmiDefinition::Dimension(_)))
        .expect("dimension pmi");
    assert_eq!(dim.targets.len(), 3);
    assert!(
        matches!(&dim.targets[0].entity, PmiTarget::Occurrence { occurrence } if occurrence == &occ_700)
    );
    assert!(
        matches!(&dim.targets[1].entity, PmiTarget::Product { product } if product == &def_701)
    );
    assert!(matches!(
        &dim.targets[2].entity,
        PmiTarget::Unresolved { .. }
    ));

    let report = validate_neutral(&ir).expect("validate_neutral");
    assert!(report.is_ok(), "findings: {:?}", report.findings);
}
