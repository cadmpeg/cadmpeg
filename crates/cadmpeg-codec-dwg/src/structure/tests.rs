// SPDX-License-Identifier: Apache-2.0
//! Unit and validation tests for the `structure` decoder slice.

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::drawings::DrawingDefinition;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::presentation::PresentationItem;
use cadmpeg_ir::products::{ProductDefinitionKind, Storage};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::topology::{Body, BodyKind};

use crate::bits::{DwgColor, EedChunk, RawHandle};
use crate::dialect::DwgVersion;
use crate::ids::{self, ObjectKey};
use crate::loss::DwgLossCode;
use crate::model::{
    AppIdEntry, BlockHeaderEntry, DictionaryEntry, DwgDatabase, LayerEntry, LayoutEntry,
    ObjectPayload, ObjectRecord, UcsEntry, ViewEntry, VportEntry, XRecordData,
};
use crate::record::{CommonData, CommonEntityData, CommonObjectData};

use super::blocks::{
    build_insert_transform, AttributeEntityData, BlockRepData, InsertData, MinsertData,
};
use super::layers::{GroupData, LayerFilterData, LayerIndexData, SortEntsTableData};
use super::layouts::{GeoData, ViewportData};
use super::metadata_objs::{decode_eed_bytes, parse_xrecord};
use super::{decode_color_fields, map_database_structure, DocumentProperties};
use crate::dispatch::parse_dictionary;

fn test_ctx(arena: &DecodeArena) -> (DecodeContext<'_>, NativeToken) {
    let policy = DecodePolicy::service();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], arena, &policy).expect("empty test input fits policy");
    let token = cadmpeg_ir::codec::Codec::native_token(&crate::DwgCodec);
    (ctx, token)
}

fn entity_record(
    handle: u64,
    owner: u64,
    layer: u64,
    _type_name: &'static str,
    payload: ObjectPayload,
) -> ObjectRecord {
    ObjectRecord {
        key: ObjectKey::Handle(handle),
        handle,
        type_code: 0,
        is_entity: true,
        common: CommonData::Entity(Box::new(CommonEntityData {
            handle,
            owner: Some(owner),
            layer: Some(layer),
            ltype_scale: 1.0,
            ..CommonEntityData::default()
        })),
        payload,
        unconsumed_bits: 0,
    }
}

fn object_record(
    handle: u64,
    owner: u64,
    _type_name: &'static str,
    payload: ObjectPayload,
) -> ObjectRecord {
    ObjectRecord {
        key: ObjectKey::Handle(handle),
        handle,
        type_code: 0,
        is_entity: false,
        common: CommonData::Object(Box::new(CommonObjectData {
            handle,
            owner: Some(owner),
            ..CommonObjectData::default()
        })),
        payload,
        unconsumed_bits: 0,
    }
}

fn make_block_header(
    handle: u64,
    name: &str,
    base_point: [f64; 3],
    is_xref: bool,
    is_xref_overlaid: bool,
    is_loaded: bool,
    xref_path: Option<&str>,
) -> ObjectRecord {
    object_record(
        handle,
        1,
        "BLOCK_HEADER",
        ObjectPayload::BlockHeader(Box::new(BlockHeaderEntry {
            key: Some(ObjectKey::Handle(handle)),
            name: name.to_owned(),
            flags: u16::from(name.starts_with('*'))
                | if is_xref { 0x04 } else { 0 }
                | if is_xref_overlaid { 0x08 } else { 0 }
                | if is_loaded {
                    0x200 | crate::model::BLOCK_FLAG_LOADED
                } else {
                    0
                },
            base_point,
            xref_path: xref_path.map(str::to_owned),
            description: None,
            layout_handle: None,
            entities: Vec::new(),
            insert_handles: Vec::new(),
            block_entity: None,
            endblk_entity: None,
            insert_units: Some(4),
            explodable: Some(true),
            block_scaling: Some(0),
            preview_size: None,
            xref_handle: None,
        })),
    )
}

#[test]
fn maps_blocks_nested_inserts_minsert_cycles_xrefs_dynblocks_and_attribs_validly() {
    let arena = DecodeArena::new();
    let (ctx, token) = test_ctx(&arena);
    let mut db = DwgDatabase::new(DwgVersion::Ac1032, 30);
    db.header.parsed = true;
    db.header.insunits = Some(1); // inches -> 25.4 mm
    db.header.block_record_mspace = Some(0x10);
    db.header.block_record_pspace = Some(0x11);
    db.header.dict_named_object = Some(0x90);
    db.header.extmin = Some([0.0, 0.0, 0.0]);
    db.header.extmax = Some([10.0, 20.0, 30.0]);

    // Layers: 0 (on), Hidden (off), Frozen (frozen).
    db.push_object(
        &ctx,
        object_record(
            0x20,
            2,
            "LAYER",
            ObjectPayload::Layer(Box::new(LayerEntry {
                key: Some(ObjectKey::Handle(0x20)),
                name: "0".to_owned(),
                plottable: true,
                color: DwgColor {
                    rgb: 0xC300_0007,
                    ..DwgColor::default()
                },
                ..LayerEntry::default()
            })),
        ),
    )
    .unwrap();
    db.push_object(
        &ctx,
        object_record(
            0x21,
            2,
            "LAYER",
            ObjectPayload::Layer(Box::new(LayerEntry {
                key: Some(ObjectKey::Handle(0x21)),
                name: "Hidden".to_owned(),
                off: true,
                plottable: false,
                color: DwgColor {
                    rgb: 0xC2FF_0080,
                    ..DwgColor::default()
                },
                ..LayerEntry::default()
            })),
        ),
    )
    .unwrap();

    // Blocks: *Model_Space, PartA (with solid body + ATTDEF), CycleB -> CycleC -> CycleB, XrefD, DynAnonU.
    db.push_object(
        &ctx,
        make_block_header(0x10, "*Model_Space", [0.0; 3], false, false, true, None),
    )
    .unwrap();
    db.push_object(
        &ctx,
        make_block_header(0x11, "*Paper_Space", [0.0; 3], false, false, true, None),
    )
    .unwrap();
    db.push_object(
        &ctx,
        make_block_header(0x30, "PartA", [1.0, 0.0, 0.0], false, false, true, None),
    )
    .unwrap();
    db.push_object(
        &ctx,
        make_block_header(0x31, "CycleB", [0.0; 3], false, false, true, None),
    )
    .unwrap();
    db.push_object(
        &ctx,
        make_block_header(0x32, "CycleC", [0.0; 3], false, false, true, None),
    )
    .unwrap();
    db.push_object(
        &ctx,
        make_block_header(
            0x33,
            "XrefD",
            [0.0; 3],
            true,
            true,
            false,
            Some("ext/part.dwg"),
        ),
    )
    .unwrap();
    db.push_object(
        &ctx,
        make_block_header(0x34, "*U1", [0.0; 3], false, false, true, None),
    )
    .unwrap();

    // Dynamic block representation linking *U1 -> PartA.
    db.push_object(
        &ctx,
        object_record(
            0x35,
            0x34,
            "ACDB_BLOCKREPRESENTATION_DATA",
            ObjectPayload::Slice(Box::new(BlockRepData {
                flag: 1,
                source_block: 0x30,
            })),
        ),
    )
    .unwrap();

    // Solid body entity owned by PartA.
    let solid_h = 0x40;
    db.push_object(
        &ctx,
        entity_record(solid_h, 0x30, 0x20, "3DSOLID", ObjectPayload::Unparsed),
    )
    .unwrap();

    // ATTDEF inside PartA.
    db.push_object(
        &ctx,
        entity_record(
            0x41,
            0x30,
            0x20,
            "ATTDEF",
            ObjectPayload::Slice(Box::new(AttributeEntityData {
                is_definition: true,
                ins_pt: [0.0; 3],
                height: 2.5,
                rotation: 0.0,
                text_value: "DEFAULT".to_owned(),
                tag: "PART_NO".to_owned(),
                prompt: Some("Enter part number".to_owned()),
                flags: 0x01, // invisible
                field_length: 0,
                lock_position: Some(true),
                is_locked_in_block: Some(0),
                keep_duplicate_records: Some(0),
                style_handle: None,
                mtext_type: Some(1),
                has_embedded_mtext: false,
            })),
        ),
    )
    .unwrap();

    // INSERT of PartA in *Model_Space with ATTRIB and EED.
    let mut ins_rec = entity_record(
        0x50,
        0x10,
        0x20,
        "INSERT",
        ObjectPayload::Slice(Box::new(InsertData {
            ins_pt: [10.0, 0.0, 0.0],
            scale: [-2.0, 1.0, 1.0],
            rotation: 0.0,
            extrusion: [0.0, 0.0, 1.0],
            has_attribs: true,
            block_header: 0x30,
            first_attrib: None,
            last_attrib: None,
            attribs: vec![0x51],
            seqend: Some(0x52),
        })),
    );
    if let CommonData::Entity(ref mut e) = ins_rec.common {
        e.eed.push(EedChunk {
            app_handle: RawHandle {
                code: 0,
                size: 1,
                value: 0x80,
            },
            bytes: vec![0, 2, 0, b'o', 0, b'k', 0],
        });
        e.reactors.push(0x90);
        e.xdic = Some(0x91);
    }
    db.push_object(&ctx, ins_rec).unwrap();
    db.push_object(
        &ctx,
        entity_record(
            0x51,
            0x50,
            0x20,
            "ATTRIB",
            ObjectPayload::Slice(Box::new(AttributeEntityData {
                is_definition: false,
                ins_pt: [0.0; 3],
                height: 2.5,
                rotation: 0.0,
                text_value: "A-100".to_owned(),
                tag: "PART_NO".to_owned(),
                prompt: None,
                flags: 0,
                field_length: 0,
                lock_position: Some(true),
                is_locked_in_block: Some(0),
                keep_duplicate_records: None,
                style_handle: None,
                mtext_type: Some(1),
                has_embedded_mtext: false,
            })),
        ),
    )
    .unwrap();

    // MINSERT of PartA (2 rows x 3 cols).
    db.push_object(
        &ctx,
        entity_record(
            0x53,
            0x10,
            0x21,
            "MINSERT",
            ObjectPayload::Slice(Box::new(MinsertData {
                insert: InsertData {
                    ins_pt: [0.0, 0.0, 0.0],
                    scale: [1.0, 1.0, 1.0],
                    rotation: 0.0,
                    extrusion: [0.0, 0.0, 1.0],
                    has_attribs: false,
                    block_header: 0x30,
                    first_attrib: None,
                    last_attrib: None,
                    attribs: Vec::new(),
                    seqend: None,
                },
                num_cols: 3,
                num_rows: 2,
                col_spacing: 5.0,
                row_spacing: 4.0,
            })),
        ),
    )
    .unwrap();

    // Cycle: CycleB -> CycleC and CycleC -> CycleB.
    db.push_object(
        &ctx,
        entity_record(
            0x54,
            0x31,
            0x20,
            "INSERT",
            ObjectPayload::Slice(Box::new(InsertData {
                ins_pt: [0.0; 3],
                scale: [1.0; 3],
                rotation: 0.0,
                extrusion: [0.0, 0.0, 1.0],
                has_attribs: false,
                block_header: 0x32,
                first_attrib: None,
                last_attrib: None,
                attribs: Vec::new(),
                seqend: None,
            })),
        ),
    )
    .unwrap();
    db.push_object(
        &ctx,
        entity_record(
            0x55,
            0x32,
            0x20,
            "INSERT",
            ObjectPayload::Slice(Box::new(InsertData {
                ins_pt: [0.0; 3],
                scale: [1.0; 3],
                rotation: 0.0,
                extrusion: [0.0, 0.0, 1.0],
                has_attribs: false,
                block_header: 0x31,
                first_attrib: None,
                last_attrib: None,
                attribs: Vec::new(),
                seqend: None,
            })),
        ),
    )
    .unwrap();

    // APPID, NOD, XRECORD, GROUP, LAYOUT, VIEWPORT, VIEW, UCS, VPORT, GEODATA, SORTENTSTABLE, LAYER_FILTER, LAYER_INDEX.
    db.push_object(
        &ctx,
        object_record(
            0x80,
            3,
            "APPID",
            ObjectPayload::AppId(Box::new(AppIdEntry {
                key: Some(ObjectKey::Handle(0x80)),
                name: "CUSTOM_APP".to_owned(),
            })),
        ),
    )
    .unwrap();
    db.push_object(
        &ctx,
        object_record(
            0x90,
            0,
            "DICTIONARY",
            ObjectPayload::Dictionary(Box::new(DictionaryEntry {
                handle: 0x90,
                is_hard_owner: true,
                cloning: 1,
                entries: vec![("ACAD_LAYERSTATES".to_owned(), 0x92)],
                default_handle: None,
            })),
        ),
    )
    .unwrap();
    db.push_object(
        &ctx,
        object_record(
            0x91,
            0x50,
            "XRECORD",
            ObjectPayload::XRecord(Box::new(XRecordData {
                raw_bytes: vec![0x01, 0x02],
                cloning: Some(1),
                objid_handles: vec![0x30],
            })),
        ),
    )
    .unwrap();
    db.push_object(
        &ctx,
        object_record(
            0x92,
            0x90,
            "DICTIONARY",
            ObjectPayload::Dictionary(Box::new(DictionaryEntry {
                handle: 0x92,
                is_hard_owner: true,
                cloning: 1,
                entries: vec![("StateA".to_owned(), 0x91)],
                default_handle: None,
            })),
        ),
    )
    .unwrap();
    db.push_object(
        &ctx,
        object_record(
            0x93,
            0,
            "GROUP",
            ObjectPayload::Slice(Box::new(GroupData {
                name: "G1".to_owned(),
                unnamed: false,
                selectable: true,
                members: vec![0x50],
            })),
        ),
    )
    .unwrap();
    db.push_object(
        &ctx,
        object_record(
            0x94,
            0x11,
            "SORTENTSTABLE",
            ObjectPayload::Slice(Box::new(SortEntsTableData {
                block_owner: 0x11,
                pairs: vec![(0x50, 0x51)],
            })),
        ),
    )
    .unwrap();
    db.push_object(
        &ctx,
        object_record(
            0x95,
            0,
            "LAYER_FILTER",
            ObjectPayload::Slice(Box::new(LayerFilterData {
                names: vec!["0".to_owned()],
            })),
        ),
    )
    .unwrap();
    db.push_object(
        &ctx,
        object_record(
            0x96,
            0,
            "LAYER_INDEX",
            ObjectPayload::Slice(Box::new(LayerIndexData {
                entries: vec![(1, "0".to_owned(), 0x20)],
            })),
        ),
    )
    .unwrap();
    db.push_object(
        &ctx,
        object_record(
            0xA0,
            0x90,
            "LAYOUT",
            ObjectPayload::Layout(Box::new(LayoutEntry {
                key: Some(ObjectKey::Handle(0xA0)),
                name: "Sheet1".to_owned(),
                tab_order: 1,
                flags: 1 << 12, // 90 deg rotation swaps W/H
                paper_width: Some(215.9),
                paper_height: Some(279.4),
                plot_paper_units: Some(1),
                block_header_handle: Some(0x11),
                active_viewport_handle: Some(0xA1),
            })),
        ),
    )
    .unwrap();
    db.push_object(
        &ctx,
        entity_record(
            0xA1,
            0x11,
            0x20,
            "VIEWPORT",
            ObjectPayload::Slice(Box::new(ViewportData {
                center: [100.0, 80.0, 0.0],
                width: 200.0,
                height: 100.0,
                view_target: [0.0; 3],
                view_dir: [0.0, 0.0, 1.0],
                view_twist: 0.25,
                view_size: 10.0,
                lens_length: 50.0,
                front_z: 0.0,
                back_z: 0.0,
                view_center: [1.0, 2.0],
                status_flag: 0x20,
                style_sheet: String::new(),
                render_mode: 0,
                frozen_layers: vec![0x21],
                clip_boundary: Some(0x91),
                named_ucs: None,
                base_ucs: None,
            })),
        ),
    )
    .unwrap();
    db.push_object(
        &ctx,
        object_record(
            0xB0,
            5,
            "VIEW",
            ObjectPayload::View(Box::new(ViewEntry {
                key: Some(ObjectKey::Handle(0xB0)),
                name: "Plan".to_owned(),
                height: 10.0,
                width: 20.0,
                center: [0.0; 2],
                target: [0.0; 3],
                direction: [0.0, 0.0, 1.0],
                twist: 0.0,
                lens_length: 50.0,
                view_mode: 0,
                is_pspace: false,
            })),
        ),
    )
    .unwrap();
    db.push_object(
        &ctx,
        object_record(
            0xB1,
            6,
            "UCS",
            ObjectPayload::Ucs(Box::new(UcsEntry {
                key: Some(ObjectKey::Handle(0xB1)),
                name: "Shop".to_owned(),
                origin: [1.0, 2.0, 3.0],
                x_dir: [1.0, 0.0, 0.0],
                y_dir: [0.0, 1.0, 0.0],
            })),
        ),
    )
    .unwrap();
    db.push_object(
        &ctx,
        object_record(
            0xB2,
            7,
            "VPORT",
            ObjectPayload::Vport(Box::new(VportEntry {
                key: Some(ObjectKey::Handle(0xB2)),
                name: "*Active".to_owned(),
                height: 15.0,
                aspect_ratio: 1.5,
                center: [0.0; 2],
                target: [0.0; 3],
                direction: [0.0, 0.0, 1.0],
                twist: 0.0,
                lens_length: 50.0,
                view_mode: 0,
                lower_left: [0.0, 0.0],
                upper_right: [1.0, 1.0],
            })),
        ),
    )
    .unwrap();
    db.push_object(
        &ctx,
        object_record(
            0xC0,
            0x10,
            "GEODATA",
            ObjectPayload::Slice(Box::new(GeoData {
                class_version: 2,
                host_block: 0x10,
                coord_type: 1,
                design_point: [0.0; 3],
                ref_point: [-122.394, 37.795, 0.0],
                up_dir: [0.0, 0.0, 1.0],
                units_horiz: 6,
                units_vert: Some(6),
                coord_system_def: "EPSG:4326".to_owned(),
                geo_rss_tag: String::new(),
                mesh_point_count: 0,
                mesh_face_count: 0,
            })),
        ),
    )
    .unwrap();

    let mut losses = Vec::new();
    db.finalize_references(&ctx, &mut losses).unwrap();

    let mut ir = CadIr::empty();
    let solid_id = ids::body_id(ObjectKey::Handle(solid_h));
    ir.geometry
        .bodies
        .push(Body::new(solid_id.clone(), BodyKind::Solid));

    let props = DocumentProperties {
        title: Some("Valve".to_owned()),
        custom_properties: vec![("Rev".to_owned(), "B".to_owned())],
        ..DocumentProperties::default()
    };

    map_database_structure(
        &ctx,
        token,
        &db,
        &props,
        &std::collections::BTreeSet::new(),
        &mut ir,
        &mut losses,
    )
    .unwrap();

    // Validate neutral IR has zero error findings (root, single body owner, no cycles, valid views/layers/drawings).
    let report = validate_neutral(&ir).expect("validate_neutral succeeds");
    let errors: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .collect();
    assert!(
        errors.is_empty(),
        "unexpected validation errors: {errors:#?}"
    );

    // PartA owns the solid body and is classified as a Part; XrefD is External overlay.
    let part_a = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.source_name.as_deref() == Some("PartA"))
        .expect("PartA definition");
    assert_eq!(part_a.kind, Some(ProductDefinitionKind::Part));
    assert_eq!(part_a.bodies, vec![solid_id.clone()]);

    let xref = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.source_name.as_deref() == Some("XrefD"))
        .expect("XrefD definition");
    assert!(matches!(xref.storage, Storage::External(_)));

    // Occurrences: 1 INSERT + 6 MINSERT (2x3) + 1 non-cyclic CycleB->CycleC = 8.
    assert_eq!(ir.model.occurrences.len(), 8);
    assert!(losses
        .iter()
        .any(|l| DwgLossCode::XrefUnresolved.matches(l)));
    assert!(losses.iter().any(|l| DwgLossCode::BlockCycle.matches(l)));

    // Check mirrored INSERT placement with base point [1,0,0], scale [-2,1,1], inches (25.4 mm).
    let ins_occ = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.id == ids::occurrence_id(ObjectKey::Handle(0x10), ObjectKey::Handle(0x50)))
        .expect("insert occ");
    let xf = ins_occ.transform.expect("transform");
    let p_base = xf
        .apply_point(Point3::new(1.0 * 25.4, 0.0, 0.0))
        .expect("point");
    assert!((p_base.x - 254.0).abs() < 1e-6);
    let p_plus = xf
        .apply_point(Point3::new(2.0 * 25.4, 0.0, 0.0))
        .expect("point");
    assert!((p_plus.x - (254.0 - 50.8)).abs() < 1e-6);

    // Check ATTDEF / ATTRIB and EED attribute attachment.
    assert!(ir.model.attributes.iter().any(|a| {
        a.name == "dwg.attdef.PART_NO"
            && a.values.get(1)
                == Some(&Some(AttributeValue::String(
                    "Enter part number".to_owned(),
                )))
            && a.values.get(3) == Some(&Some(AttributeValue::Boolean(false)))
    }));
    assert!(ir.model.attributes.iter().any(|a| {
        a.name == "dwg.attrib.PART_NO"
            && matches!(a.target.entity, AttributeTarget::Occurrence(_))
            && a.values.get(1) == Some(&Some(AttributeValue::String("A-100".to_owned())))
    }));
    assert!(ir.model.attributes.iter().any(|a| {
        a.name == "dwg.eed.CUSTOM_APP"
            && a.values == vec![Some(AttributeValue::String("ok".to_owned()))]
    }));

    // Check layers: visibility and solid body membership.
    let layer0 = ir
        .model
        .presentation_layers
        .iter()
        .find(|l| l.name == "0")
        .expect("layer 0");
    assert_eq!(layer0.visible, Some(true));
    assert!(layer0
        .items
        .iter()
        .any(|i| matches!(&i.entity, PresentationItem::Body { body } if *body == solid_id)));
    let hidden = ir
        .model
        .presentation_layers
        .iter()
        .find(|l| l.name == "Hidden")
        .expect("layer Hidden");
    assert_eq!(hidden.visible, Some(false));

    // Check layout sheet rotation swapped 215.9 x 279.4 -> 279.4 x 215.9 and viewport view exists.
    let sheet = ir
        .model
        .drawings
        .iter()
        .find_map(|d| match &d.definition {
            DrawingDefinition::Sheet(s) => Some(s),
            _ => None,
        })
        .expect("sheet");
    let size = sheet.size.expect("sheet size");
    assert!((size.width.get() - 279.4).abs() < 1e-6);
    assert!((size.height.get() - 215.9).abs() < 1e-6);
    assert_eq!(sheet.items.len(), 1);

    // Check saved views (Plan + *Active home view).
    assert_eq!(ir.model.saved_views.len(), 2);
    assert_eq!(ir.model.saved_views.iter().filter(|v| v.home).count(), 1);
}

#[test]
fn decodes_r13_to_r2018_color_encodings_and_eed_and_insert_transform() {
    assert_eq!(
        decode_color_fields(&DwgColor {
            index: 7,
            ..DwgColor::default()
        }),
        (Some(7), None)
    );
    assert_eq!(
        decode_color_fields(&DwgColor {
            index: 0,
            rgb: 0xC300_0001,
            ..DwgColor::default()
        }),
        (Some(1), None)
    );
    assert_eq!(
        decode_color_fields(&DwgColor {
            index: 0,
            rgb: 0xC211_2233,
            ..DwgColor::default()
        }),
        (None, Some([0x11, 0x22, 0x33]))
    );
    assert!(decode_eed_bytes(&[0, 5, 0, b'a'], DwgVersion::Ac1018).is_none());
    assert!(decode_eed_bytes(&[0, 5, 0, b'a'], DwgVersion::Ac1032).is_none());
    let xf = build_insert_transform(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
        0.0,
        [1.0, 0.0, 0.0],
        [0.0, 0.0],
        1.0,
    )
    .unwrap();
    let p = xf.apply_point(Point3::new(1.0, 0.0, 0.0)).unwrap();
    assert!((p.y - 1.0).abs() < 1e-9);
}

#[test]
fn ac1012_dictionary_and_xrecord_padding_parse_cleanly() {
    use crate::bits::BitReader;
    use crate::record::{CommonData, CommonObjectData, RecordStreams};

    // AC1012 DICTIONARY with 0 items: BL(0) = "10" (2 bits), no cloning, no is_hardowner.
    let data = [0x80_u8];
    let mut rec = RecordStreams {
        data: BitReader::window(&data, 0, 2, DwgVersion::Ac1012, 30).unwrap(),
        strings: None,
        handles: BitReader::window(&[], 0, 0, DwgVersion::Ac1012, 30).unwrap(),
        raw_bytes: &data,
        version: DwgVersion::Ac1012,
        codepage: 30,
        type_code: 0x2A,
        type_name: "DICTIONARY".to_owned(),
        is_entity: false,
        common: CommonData::Object(Box::new(CommonObjectData {
            handle: 0x0C,
            ..CommonObjectData::default()
        })),
    };
    let parsed = parse_dictionary(&mut rec).expect("AC1012 dictionary parses");
    assert!(matches!(parsed, ObjectPayload::Dictionary(d) if d.entries.is_empty()));
    assert!(rec.finish().is_exact());

    // AC1015 XRECORD with 0 payload bytes, cloning=0 (BS "10"), and 6 padding bits in handle stream.
    let xr_data = [0xA0_u8]; // BL(0)="10", BS(0)="10"
    let xr_hdl = [0xFC_u8];
    let mut xr = RecordStreams {
        data: BitReader::window(&xr_data, 0, 4, DwgVersion::Ac1015, 30).unwrap(),
        strings: None,
        handles: BitReader::window(&xr_hdl, 0, 6, DwgVersion::Ac1015, 30).unwrap(),
        raw_bytes: &xr_data,
        version: DwgVersion::Ac1015,
        codepage: 30,
        type_code: 0x4F,
        type_name: "XRECORD".to_owned(),
        is_entity: false,
        common: CommonData::Object(Box::new(CommonObjectData {
            handle: 0x111,
            ..CommonObjectData::default()
        })),
    };
    let xr_parsed = parse_xrecord(&mut xr).expect("AC1015 xrecord parses with padding");
    assert!(matches!(xr_parsed, ObjectPayload::XRecord(_)));
    assert!(xr.finish().is_clean());
}

#[test]
fn decodes_structure_metadata_through_public_codec_path() {
    use std::io::Cursor;

    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    use crate::test_support::{build_db_dwg, DbFault};

    let options = DecodeOptions::default();
    for (tag, insunits, meas, expected_unit) in [
        (*b"AC1015", 4_u16, Some(0_u16), "millimeters"),
        (*b"AC1021", 1_u16, None, "inches"),
        (*b"AC1032", 0_u16, Some(1_u16), "millimeters"),
    ] {
        let dwg = build_db_dwg(tag, insunits, meas, DbFault::None);
        let decoded = crate::DwgCodec
            .decode(&mut Cursor::new(&dwg), &options)
            .expect("public DwgCodec::decode succeeds");
        let ir = decoded.ir();
        let src_attrs = &ir.source.as_ref().expect("source meta").attributes;
        assert_eq!(
            src_attrs.get("dwg.units").map(String::as_str),
            Some(expected_unit)
        );
        assert!(
            ir.model
                .attributes
                .iter()
                .any(|a| a.name == "dwg.header.units"),
            "missing dwg.header.units attribute"
        );
        let report = validate_neutral(ir).expect("validate_neutral succeeds");
        let errors: Vec<_> = report
            .findings
            .iter()
            .filter(|f| f.severity == Severity::Error)
            .collect();
        assert!(
            errors.is_empty(),
            "unexpected errors for {}: {errors:#?}",
            String::from_utf8_lossy(&tag)
        );
    }
}
