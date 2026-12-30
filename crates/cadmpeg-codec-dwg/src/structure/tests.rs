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
    ObjectPayload, ObjectRecord, UcsEntry, ViewEntry, VportEntry, VxEntry, XRecordData,
};
use crate::record::{CommonData, CommonEntityData, CommonObjectData};

use super::blocks::{
    build_insert_transform, AttributeEntityData, BlockRepData, InsertData, MinsertData,
};
use super::layers::{GroupData, LayerFilterData, LayerIndexData, SortEntsTableData};
use super::layouts::{GeoData, ViewportData};
use super::metadata_objs::{decode_eed_bytes, parse_xrecord};
use super::{map_database_structure, DocumentProperties};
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
            first_entity: None,
            last_entity: None,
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
                viewport_handles: vec![0xA1, 0xA2],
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
                center: [139.7, 107.95, 0.0],
                width: 279.4,
                height: 215.9,
                view_target: [0.0; 3],
                view_dir: [0.0, 0.0, 1.0],
                view_twist: 0.0,
                view_size: 215.9,
                lens_length: 50.0,
                front_z: 0.0,
                back_z: 0.0,
                view_center: [139.7, 107.95],
                status_flag: 0x8020,
                style_sheet: String::new(),
                render_mode: 0,
                frozen_layers: Vec::new(),
                clip_boundary: None,
                named_ucs: None,
                base_ucs: None,
            })),
        ),
    )
    .unwrap();
    db.push_object(
        &ctx,
        entity_record(
            0xA2,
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
                frozen_layers: vec![0x21, 0x0],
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

    let display_only = std::collections::BTreeSet::new();
    super::blocks::seed_product_definitions(&db, &props, &display_only, &mut ir);
    let solid_owner = ids::block_definition_id(ObjectKey::Handle(0x30));
    ir.model
        .product_definitions
        .iter_mut()
        .find(|d| d.id == solid_owner)
        .expect("PartA seeded")
        .bodies
        .push(solid_id.clone());

    map_database_structure(
        &ctx,
        token,
        &db,
        &props,
        &display_only,
        &mut ir,
        &mut losses,
    )
    .unwrap();
    super::metadata_objs::bind_eed_and_dictvars(&ctx, token, &db, &mut ir, &mut losses).unwrap();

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
    // Overall sheet viewport (0xA1, id 1) is skipped; model viewport (0xA2, id 2) is emitted with shows=[#root].
    assert_eq!(sheet.items.len(), 1);
    assert_eq!(
        sheet.items[0].drawing,
        ids::drawing_view_id(ObjectKey::Handle(0xA2))
    );
    let view_drawing = ir
        .model
        .drawings
        .iter()
        .find(|d| d.id == ids::drawing_view_id(ObjectKey::Handle(0xA2)))
        .expect("model viewport drawing");
    let DrawingDefinition::View(view) = &view_drawing.definition else {
        panic!("expected View definition");
    };
    assert_eq!(
        view.shows,
        vec![cadmpeg_ir::references::InstanceTarget::new(
            cadmpeg_ir::pmi::PmiTarget::Product {
                product: ids::root_definition_id(),
            }
        )]
    );
    let vp_details = ir
        .model
        .attributes
        .iter()
        .find(|a| a.name == "dwg.viewport.details")
        .expect("viewport details attribute");
    let expected_layer_id = ids::layer_id(ObjectKey::Handle(0x21));
    assert!(vp_details.values.iter().any(|v| {
        matches!(v, Some(cadmpeg_ir::attributes::AttributeValue::String(s)) if s == expected_layer_id.as_str())
    }));
    assert!(losses
        .iter()
        .any(|l| DwgLossCode::ViewportLayerFreezeNotApplied.matches(l)));

    // Check saved views (Plan + *Active home view).
    assert_eq!(ir.model.saved_views.len(), 2);
    assert_eq!(ir.model.saved_views.iter().filter(|v| v.home).count(), 1);
}

#[test]
fn decodes_r13_to_r2018_color_encodings_and_eed_and_insert_transform() {
    assert_eq!(
        DwgColor {
            index: 7,
            ..DwgColor::default()
        }
        .resolved_aci(),
        Some(7)
    );
    assert_eq!(
        DwgColor {
            index: 0,
            rgb: 0xC000_0000,
            ..DwgColor::default()
        }
        .resolved_aci(),
        Some(256)
    );
    assert_eq!(
        DwgColor {
            index: 0,
            rgb: 0xC100_0000,
            ..DwgColor::default()
        }
        .resolved_aci(),
        Some(0)
    );
    assert_eq!(
        DwgColor {
            index: 0,
            rgb: 0xC300_0001,
            ..DwgColor::default()
        }
        .resolved_aci(),
        Some(1)
    );
    let rgb = DwgColor {
        index: 0,
        rgb: 0xC211_2233,
        ..DwgColor::default()
    };
    assert_eq!(rgb.resolved_aci(), None);
    assert_eq!(rgb.true_rgb(), Some([0x11, 0x22, 0x33]));
    assert!(decode_eed_bytes(&[0, 5, 0, b'a'], DwgVersion::Ac1018, 30).is_none());
    assert!(decode_eed_bytes(&[0, 5, 0, b'a'], DwgVersion::Ac1032, 30).is_none());
    assert_eq!(
        decode_eed_bytes(&[3, 3, 0, 30, b'F', b'o', b'o'], DwgVersion::Ac1018, 30),
        Some(vec![super::metadata_objs::ResbufValue::Text(
            "Foo".to_owned()
        )])
    );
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

#[test]
fn resolves_entmode3_block_chain_and_polyline_vertices() {
    use crate::entities::curves::{OwnedVertices, Polyline2dEntity, Vertex2dEntity};

    let arena = DecodeArena::new();
    let (ctx, _token) = test_ctx(&arena);
    let mut db = DwgDatabase::new(DwgVersion::Ac1015, 30);
    db.header.parsed = true;
    db.header.block_record_mspace = Some(0x10);
    db.header.block_record_pspace = Some(0x11);

    let make_ent3 = |h: u64, next: Option<u64>, payload: ObjectPayload| ObjectRecord {
        key: ObjectKey::Handle(h),
        handle: h,
        type_code: 0,
        is_entity: true,
        common: CommonData::Entity(Box::new(CommonEntityData {
            handle: h,
            entmode: 3,
            owner: None,
            layer: Some(0x20),
            next_entity: next,
            ltype_scale: 1.0,
            ..CommonEntityData::default()
        })),
        payload,
        unconsumed_bits: 0,
    };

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
        object_record(
            0x30,
            1,
            "BLOCK_HEADER",
            ObjectPayload::BlockHeader(Box::new(BlockHeaderEntry {
                key: Some(ObjectKey::Handle(0x30)),
                name: "BlockA".to_owned(),
                block_entity: Some(0x31),
                endblk_entity: Some(0x36),
                first_entity: Some(0x32),
                last_entity: Some(0x32),
                ..BlockHeaderEntry::default()
            })),
        ),
    )
    .unwrap();
    db.push_object(
        &ctx,
        make_ent3(
            0x31,
            None,
            ObjectPayload::Slice(Box::new(super::blocks::BlockEntityData {
                name: "BlockA".to_owned(),
            })),
        ),
    )
    .unwrap();
    db.push_object(
        &ctx,
        make_ent3(
            0x32,
            None,
            ObjectPayload::Slice(Box::new(Polyline2dEntity {
                flags: 0,
                curve_type: 0,
                start_width: 0.0,
                end_width: 0.0,
                thickness: 0.0,
                elevation: 0.0,
                extrusion: [0.0, 0.0, 1.0],
                vertices: OwnedVertices::Chain {
                    first: 0x33,
                    last: 0x34,
                    seqend: 0x35,
                },
            })),
        ),
    )
    .unwrap();
    db.push_object(
        &ctx,
        make_ent3(
            0x33,
            Some(0x34),
            ObjectPayload::Slice(Box::new(Vertex2dEntity {
                flags: 0,
                point_ocs: [0.0, 0.0, 0.0],
                start_width: 0.0,
                end_width: 0.0,
                bulge: 0.0,
                id: 0,
                tangent_dir: 0.0,
            })),
        ),
    )
    .unwrap();
    db.push_object(
        &ctx,
        make_ent3(
            0x34,
            None,
            ObjectPayload::Slice(Box::new(Vertex2dEntity {
                flags: 0,
                point_ocs: [1.0, 0.0, 0.0],
                start_width: 0.0,
                end_width: 0.0,
                bulge: 0.0,
                id: 0,
                tangent_dir: 0.0,
            })),
        ),
    )
    .unwrap();
    db.push_object(
        &ctx,
        make_ent3(
            0x35,
            None,
            ObjectPayload::Slice(Box::new(super::blocks::SeqEndData)),
        ),
    )
    .unwrap();
    db.push_object(
        &ctx,
        make_ent3(
            0x36,
            None,
            ObjectPayload::Slice(Box::new(super::blocks::EndBlkData)),
        ),
    )
    .unwrap();

    let mut losses = Vec::new();
    db.finalize_references(&ctx, &mut losses).unwrap();
    super::blocks::resolve_entmode3_owners(&mut db, &mut losses);

    for h in 0x31..=0x36 {
        let oi = db.handle_index[&h];
        assert_eq!(
            db.objects[oi.index()].common.owner(),
            Some(0x30),
            "handle 0x{h:x} must belong to BlockA (0x30)"
        );
    }
    let blk_oi = db.handle_index[&0x30];
    let ObjectPayload::BlockHeader(bh) = &db.objects[blk_oi.index()].payload else {
        panic!("expected BlockHeader");
    };
    assert_eq!(bh.entities.len(), 6);
    assert!(
        losses
            .iter()
            .all(|n| !DwgLossCode::ContainerNoncanonical.matches(n)),
        "unexpected noncanonical loss: {losses:?}"
    );
}

#[test]
fn attdef_r2018_multiline_consumes_embedded_mtext_header_and_handles() {
    use crate::bits::{BitReader, BitWriter};
    use crate::record::RecordStreams;

    let mut dw = BitWriter::new(DwgVersion::Ac1032);
    // dataflags: elev/align/oblique/rot/width/gen/halign/valign all defaulted except none.
    dw.write_rc(0xFF);
    dw.write_rd(0.0); // ins_pt.x
    dw.write_rd(0.0); // ins_pt.y
    dw.write_b(true); // extrusion = (0, 0, 1)
    dw.write_b(true); // thickness = 0.0
    dw.write_rd(2.5); // height
    dw.write_rc(0); // is_locked_in_block
    dw.write_rc(4); // mtext_type = 4 (multi-line ATTDEF)

    // Embedded MTEXT common entity header:
    dw.write_bb(0); // entmode = 0 -> reads owner handle
    dw.write_bl(0); // num_reactors = 0
    dw.write_b(true); // is_xdic_missing = true
    dw.write_b(false); // has_ds_data = false
    dw.write_bs(256); // color.raw = ByLayer
    dw.write_bd(1.0); // ltype_scale
    dw.write_bb(3); // ltype_flags = 3 -> reads ltype handle
    dw.write_bb(3); // material_flags = 3 -> reads material handle
    dw.write_bb(0); // plotstyle_flags = 0
    dw.write_rc(0); // shadow_flags = 0
    dw.write_b(false); // has_fvs
    dw.write_b(false); // has_facevs
    dw.write_b(false); // has_evs
    dw.write_bs(0); // invisible
    dw.write_rc(29); // linewt = ByLayer

    // Embedded MTEXT body:
    for v in [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0] {
        dw.write_bd(v);
    }
    dw.write_bd(0.0); // rect_width
    dw.write_bd(0.0); // rect_height
    dw.write_bd(2.5); // text_height
    dw.write_bs(1); // attachment
    dw.write_bs(5); // flow_dir
    dw.write_bd(0.0); // extents_height
    dw.write_bd(0.0); // extents_width
    dw.write_bs(1); // linespace_style
    dw.write_bd(1.0); // linespace_factor
    dw.write_b(false); // unk
    dw.write_bl(0); // bg_fill_flag = 0
    dw.write_b(false); // is_not_annotative = false

    dw.write_bs(0); // emb_pad
    dw.write_bs(0); // field_length
    dw.write_rc(0); // flags
    dw.write_b(false); // lock_position
    dw.write_rc(0); // keep_duplicate_records
    let data_bits = dw.bit_len();
    let data_bytes = dw.finish();

    let mut sw = BitWriter::new(DwgVersion::Ac1032);
    sw.write_tu(""); // text
    sw.write_tu("Line1"); // mtext.text
    sw.write_tu("TAG"); // tag
    sw.write_tu("Prompt"); // prompt
    let str_bits = sw.bit_len();
    let str_bytes = sw.finish();

    let mut hw = BitWriter::new(DwgVersion::Ac1032);
    hw.write_h(5, 0x11); // ATTDEF style
    hw.write_h(4, 0x00); // embedded MTEXT owner
    hw.write_h(5, 0x10); // embedded MTEXT layer
    hw.write_h(5, 0x15); // embedded MTEXT ltype
    hw.write_h(5, 0x96); // embedded MTEXT material
    hw.write_h(5, 0x11); // embedded MTEXT style
    let hdl_bits = hw.bit_len();
    let hdl_bytes = hw.finish();

    let mut rec = RecordStreams {
        data: BitReader::window(&data_bytes, 0, data_bits, DwgVersion::Ac1032, 30)
            .expect("data reader"),
        strings: Some(
            BitReader::window(&str_bytes, 0, str_bits, DwgVersion::Ac1032, 30).expect("str reader"),
        ),
        handles: BitReader::window(&hdl_bytes, 0, hdl_bits, DwgVersion::Ac1032, 30)
            .expect("hdl reader"),
        raw_bytes: &data_bytes,
        version: DwgVersion::Ac1032,
        codepage: 30,
        type_code: 3,
        type_name: "ATTDEF".to_owned(),
        is_entity: true,
        common: CommonData::Entity(Box::new(CommonEntityData {
            handle: 0x100,
            ..CommonEntityData::default()
        })),
    };

    let ObjectPayload::Slice(box_any) = super::blocks::parse_attdef(&mut rec).expect("attdef")
    else {
        panic!("expected slice payload");
    };
    let att = box_any.downcast_ref::<AttributeEntityData>().expect("att");
    assert_eq!(att.mtext_type, Some(4));
    assert!(att.has_embedded_mtext);
    assert_eq!(att.text_value, "Line1");
    assert_eq!(att.tag, "TAG");
    assert_eq!(att.prompt.as_deref(), Some("Prompt"));
    assert!(rec.finish().is_clean(), "leftover bits: {:?}", rec.finish());
}

#[test]
fn binds_eed_and_dictvar_to_dimension_and_text_pmi_after_notes_emit() {
    let arena = DecodeArena::new();
    let (ctx, token) = test_ctx(&arena);
    let mut db = DwgDatabase::new(DwgVersion::Ac1032, 30);

    // APPID "MYAPP" at handle 0x10
    let mut app = ObjectRecord {
        key: ObjectKey::Handle(0x10),
        handle: 0x10,
        type_code: 0x43,
        is_entity: false,
        common: CommonData::Object(Box::new(CommonObjectData {
            handle: 0x10,
            ..CommonObjectData::default()
        })),
        payload: ObjectPayload::AppId(Box::new(AppIdEntry {
            key: Some(ObjectKey::Handle(0x10)),
            name: "MYAPP".to_owned(),
        })),
        unconsumed_bits: 0,
    };
    app.type_code = 0x43;
    db.push_object(&ctx, app).unwrap();

    // Dimension entity at handle 0x20 with one UTF-16LE EED string "dimnote"
    let mut eed_bytes = vec![0_u8, 7, 0];
    for ch in "dimnote".encode_utf16() {
        eed_bytes.extend_from_slice(&ch.to_le_bytes());
    }
    let dim_rec = ObjectRecord {
        key: ObjectKey::Handle(0x20),
        handle: 0x20,
        type_code: 0x15,
        is_entity: true,
        common: CommonData::Entity(Box::new(CommonEntityData {
            handle: 0x20,
            eed: vec![EedChunk {
                app_handle: RawHandle {
                    code: 0,
                    size: 1,
                    value: 0x10,
                },
                bytes: eed_bytes,
            }],
            ..CommonEntityData::default()
        })),
        payload: ObjectPayload::Unparsed,
        unconsumed_bits: 0,
    };
    db.push_object(&ctx, dim_rec).unwrap();

    // DICTIONARYVAR owned by handle 0x20
    db.push_object(
        &ctx,
        ObjectRecord {
            key: ObjectKey::Handle(0x21),
            handle: 0x21,
            type_code: 0x1F4,
            is_entity: false,
            common: CommonData::Object(Box::new(CommonObjectData {
                handle: 0x21,
                owner: Some(0x20),
                ..CommonObjectData::default()
            })),
            payload: ObjectPayload::DictionaryVar {
                schema: 0,
                value: "varval".to_owned(),
            },
            unconsumed_bits: 0,
        },
    )
    .unwrap();

    let mut ir = CadIr::empty();
    let dim_pmi_id = ids::pmi_id("dim", ObjectKey::Handle(0x20));
    ir.model.pmi.push(cadmpeg_ir::pmi::PmiAnnotation::new(
        dim_pmi_id.clone(),
        Vec::new(),
        cadmpeg_ir::pmi::PmiDefinition::Note {
            text: "dim".to_owned(),
        },
    ));
    let mut losses = Vec::new();
    super::metadata_objs::bind_eed_and_dictvars(&ctx, token, &db, &mut ir, &mut losses).unwrap();

    assert!(ir.model.attributes.iter().any(|a| {
        a.name == "dwg.eed.MYAPP"
            && matches!(&a.target.entity, AttributeTarget::Pmi(id) if *id == dim_pmi_id)
    }));
    assert!(ir.model.attributes.iter().any(|a| {
        a.name == "dwg.dictvar.h21"
            && matches!(&a.target.entity, AttributeTarget::Pmi(id) if *id == dim_pmi_id)
    }));
    ctx.finish_session().unwrap();
}

struct SheetVpFixture {
    version: DwgVersion,
    active_viewport_handle: Option<u64>,
    layout_viewport_handles: Vec<u64>,
    vx_entries: Vec<(u64, &'static str, u64)>,
    viewports: Vec<(u64, ViewportData, Vec<EedChunk>)>,
}

fn build_mview_eed_chunk(app_handle: u64, view_size: f64, view_center: [f64; 2]) -> EedChunk {
    let mut bytes = Vec::new();
    // Pre-AC1021 code-0 string: (len: u8, codepage: u16 BE, ASCII bytes).
    bytes.extend_from_slice(&[0x00, 5, 0, 30, b'M', b'V', b'I', b'E', b'W', 0x02, 0, 0x46]);
    bytes.extend_from_slice(&16_i16.to_le_bytes());
    for pt in [[0.0_f64; 3], [0.0, 0.0, 1.0]] {
        bytes.push(0x0A);
        for c in pt {
            bytes.extend_from_slice(&c.to_le_bytes());
        }
    }
    for val in [
        0.0_f64,
        view_size,
        view_center[0],
        view_center[1],
        50.0,
        0.0,
        0.0,
    ] {
        bytes.push(0x28);
        bytes.extend_from_slice(&val.to_le_bytes());
    }
    bytes.push(0x46);
    bytes.extend_from_slice(&0_i16.to_le_bytes());
    EedChunk {
        app_handle: RawHandle {
            code: 0x05,
            size: 1,
            value: app_handle,
        },
        bytes,
    }
}

fn map_single_sheet_viewports(fixture: SheetVpFixture) -> Vec<u64> {
    let arena = DecodeArena::new();
    let (ctx, token) = test_ctx(&arena);
    let mut db = DwgDatabase::new(fixture.version, 30);
    db.header.parsed = true;
    db.header.block_record_mspace = Some(0x10);
    db.header.block_record_pspace = Some(0x11);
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
            0x91,
            0x42,
            "APPID",
            ObjectPayload::AppId(Box::new(AppIdEntry {
                key: Some(ObjectKey::Handle(0x91)),
                name: "ACAD".to_owned(),
            })),
        ),
    )
    .unwrap();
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
        object_record(
            0xA0,
            0x90,
            "LAYOUT",
            ObjectPayload::Layout(Box::new(LayoutEntry {
                key: Some(ObjectKey::Handle(0xA0)),
                name: "Sheet1".to_owned(),
                tab_order: 1,
                flags: 0,
                paper_width: Some(279.4),
                paper_height: Some(215.9),
                plot_paper_units: Some(1),
                block_header_handle: Some(0x11),
                active_viewport_handle: fixture.active_viewport_handle,
                viewport_handles: fixture.layout_viewport_handles,
            })),
        ),
    )
    .unwrap();
    for (vx_h, vx_name, vp_h) in fixture.vx_entries {
        db.push_object(
            &ctx,
            object_record(
                vx_h,
                0x46,
                "VX_TABLE_RECORD",
                ObjectPayload::Vx(Box::new(VxEntry {
                    key: Some(ObjectKey::Handle(vx_h)),
                    name: vx_name.to_owned(),
                    flags: 0,
                    is_on: true,
                    viewport_handle: (vp_h != 0).then_some(vp_h),
                })),
            ),
        )
        .unwrap();
    }
    let expected_handles: Vec<u64> = fixture.viewports.iter().map(|(h, _, _)| *h).collect();
    for (h, vp, eed) in fixture.viewports {
        let mut rec = entity_record(
            h,
            0x11,
            0x20,
            "VIEWPORT",
            ObjectPayload::Slice(Box::new(vp)),
        );
        if let CommonData::Entity(ref mut ent) = rec.common {
            ent.eed = eed;
        }
        db.push_object(&ctx, rec).unwrap();
    }
    let mut losses = Vec::new();
    db.finalize_references(&ctx, &mut losses).unwrap();
    let mut ir = CadIr::empty();
    let props = DocumentProperties::default();
    let display_only = std::collections::BTreeSet::new();
    super::blocks::seed_product_definitions(&db, &props, &display_only, &mut ir);
    let mut targets = super::HandleTargets::default();
    super::layouts::map_layouts_views_and_geo(&ctx, token, &db, &mut targets, &mut ir, &mut losses)
        .unwrap();
    ir.model
        .product_definitions
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model
        .drawings
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model
        .attributes
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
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
    let sheet = ir
        .model
        .drawings
        .iter()
        .find_map(|d| match &d.definition {
            DrawingDefinition::Sheet(s) => Some(s),
            _ => None,
        })
        .expect("sheet drawing");
    let emitted: Vec<u64> = expected_handles
        .into_iter()
        .filter(|&h| {
            let id = ids::drawing_view_id(ObjectKey::Handle(h));
            sheet.items.iter().any(|item| item.drawing == id)
        })
        .collect();
    ctx.finish_session().unwrap();
    emitted
}

fn frame_viewport() -> ViewportData {
    ViewportData {
        center: [139.7, 107.95, 0.0],
        width: 279.4,
        height: 215.9,
        view_target: [0.0; 3],
        view_dir: [0.0, 0.0, 1.0],
        view_twist: 0.0,
        view_size: 215.9,
        lens_length: 50.0,
        front_z: 0.0,
        back_z: 0.0,
        view_center: [139.7, 107.95],
        status_flag: 0x8020,
        style_sheet: String::new(),
        render_mode: 0,
        frozen_layers: Vec::new(),
        clip_boundary: None,
        named_ucs: None,
        base_ucs: None,
    }
}

fn model_viewport() -> ViewportData {
    ViewportData {
        center: [100.0, 80.0, 0.0],
        width: 200.0,
        height: 100.0,
        view_size: 250.0,
        view_center: [12.0, 34.0],
        ..frame_viewport()
    }
}

fn run_vp_case(
    version: DwgVersion,
    active: Option<u64>,
    lvp: &[u64],
    vx: &[(u64, &'static str, u64)],
    vps: Vec<(u64, ViewportData, Vec<EedChunk>)>,
) -> Vec<u64> {
    map_single_sheet_viewports(SheetVpFixture {
        version,
        active_viewport_handle: active,
        layout_viewport_handles: lvp.to_vec(),
        vx_entries: vx.to_vec(),
        viewports: vps,
    })
}

#[test]
fn frame_named_by_layout_is_skipped_even_when_not_first() {
    let vps = vec![
        (0xA1, model_viewport(), vec![]),
        (0xA2, frame_viewport(), vec![]),
        (0xA3, model_viewport(), vec![]),
    ];
    let emitted = run_vp_case(
        DwgVersion::Ac1032,
        Some(0xA1),
        &[0xA2, 0xA1, 0xA3],
        &[],
        vps,
    );
    assert_eq!(emitted, vec![0xA1, 0xA3]);
}

#[test]
fn frame_with_frozen_layers_is_skipped() {
    let frozen = ViewportData {
        frozen_layers: vec![0x20],
        ..frame_viewport()
    };
    let vps = vec![(0xA1, frozen, vec![]), (0xA2, model_viewport(), vec![])];
    assert_eq!(
        run_vp_case(
            DwgVersion::Ac1024,
            Some(0xA1),
            &[0xA1, 0xA2],
            &[],
            vps.clone()
        ),
        vec![0xA2]
    );
    assert_eq!(
        run_vp_case(DwgVersion::Ac1024, Some(0xA1), &[], &[], vps),
        vec![0xA2]
    );
}

#[test]
fn frame_with_unset_camera_is_skipped_only_when_named() {
    let unset = ViewportData {
        view_size: 0.0,
        view_center: [0.0, 0.0],
        ..frame_viewport()
    };
    let vps = vec![
        (0xA1, unset.clone(), vec![]),
        (0xA2, model_viewport(), vec![]),
    ];
    assert_eq!(
        run_vp_case(DwgVersion::Ac1032, None, &[0xA1, 0xA2], &[], vps),
        vec![0xA2]
    );
    assert_eq!(
        run_vp_case(
            DwgVersion::Ac1032,
            None,
            &[],
            &[],
            vec![(0xA1, unset, vec![])]
        ),
        vec![0xA1]
    );
}

#[test]
fn sheet_without_frame_keeps_all_views() {
    let views = vec![
        (0xA1, model_viewport(), vec![]),
        (0xA2, model_viewport(), vec![]),
    ];
    assert_eq!(
        run_vp_case(DwgVersion::Ac1027, None, &[], &[], views),
        vec![0xA1, 0xA2]
    );
    let f = vec![(0xA1, frame_viewport(), vec![])];
    assert_eq!(
        run_vp_case(
            DwgVersion::Ac1015,
            Some(0xA1),
            &[],
            &[(0xB1, "", 0xA1)],
            f.clone()
        ),
        vec![0xA1]
    );
    assert_eq!(
        run_vp_case(DwgVersion::Ac1032, Some(0xA1), &[0xFF], &[], f),
        vec![0xA1]
    );
}

#[test]
fn old_release_handles_frame_via_vx_and_mview_eed_and_keeps_without_frame() {
    let legacy = ViewportData {
        view_center: [0.0, 0.0],
        ..frame_viewport()
    };
    let vx = [(0xB0, "", 0), (0xB1, "1", 0xA2), (0xB2, "", 0xA1)];
    let vps = vec![
        (0xA1, model_viewport(), vec![]),
        (0xA2, legacy.clone(), vec![]),
    ];
    assert_eq!(
        run_vp_case(DwgVersion::Ac1014, Some(0xA2), &[], &vx, vps),
        vec![0xA1]
    );
    assert_eq!(
        run_vp_case(
            DwgVersion::Ac1014,
            None,
            &[],
            &[],
            vec![(0xA1, legacy.clone(), vec![])]
        ),
        vec![0xA1]
    );
    let frame_eed = vec![build_mview_eed_chunk(0x91, 215.9, [139.7, 107.95])];
    let view_eed = vec![build_mview_eed_chunk(0x91, 250.0, [12.0, 34.0])];
    let mview_vps = vec![
        (0xA1, legacy, frame_eed),
        (0xA2, model_viewport(), view_eed.clone()),
    ];
    assert_eq!(
        run_vp_case(DwgVersion::Ac1014, Some(0xA1), &[], &[], mview_vps),
        vec![0xA2]
    );
    assert_eq!(
        run_vp_case(
            DwgVersion::Ac1014,
            None,
            &[],
            &[],
            vec![(0xA2, model_viewport(), view_eed)]
        ),
        vec![0xA2]
    );
}

#[test]
fn camera_fallback_handles_origin_active_frame_and_keeps_ambiguous_cases() {
    let origin = ViewportData {
        center: [0.0; 3],
        view_center: [128.5, 97.5],
        ..frame_viewport()
    };
    assert_eq!(
        run_vp_case(
            DwgVersion::Ac1015,
            Some(0xA1),
            &[],
            &[],
            vec![(0xA1, origin.clone(), vec![])]
        ),
        Vec::<u64>::new()
    );
    assert_eq!(
        run_vp_case(
            DwgVersion::Ac1015,
            None,
            &[],
            &[],
            vec![(0xA1, origin, vec![])]
        ),
        vec![0xA1]
    );
    let pair = vec![
        (0xA1, frame_viewport(), vec![]),
        (0xA2, frame_viewport(), vec![]),
    ];
    assert_eq!(
        run_vp_case(DwgVersion::Ac1015, None, &[], &[], pair),
        vec![0xA1, 0xA2]
    );
    let cases = [
        ViewportData {
            view_center: [0.0, 0.0],
            ..frame_viewport()
        },
        ViewportData {
            clip_boundary: Some(0x99),
            ..frame_viewport()
        },
        ViewportData {
            view_twist: 0.25,
            ..frame_viewport()
        },
        ViewportData {
            status_flag: 0x8021,
            ..frame_viewport()
        },
    ];
    for vp in cases {
        assert_eq!(
            run_vp_case(DwgVersion::Ac1032, None, &[], &[], vec![(0xA2, vp, vec![])]),
            vec![0xA2]
        );
    }
}

#[test]
fn parse_vx_consumes_exact_record_and_links_viewport() {
    use crate::bits::BitWriter;
    use crate::record::frame_object_record;

    let mut body = BitWriter::new(DwgVersion::Ac1015);
    body.write_h(0x00, 0x2B5);
    body.write_bs(0); // no EED
    body.write_bl(0); // num_reactors
    body.write_tv("1");
    body.write_b(true); // is_xref_ref
    body.write_bs(0); // is_xref_resolved
    body.write_b(false); // is_xref_dep
    body.write_b(true); // is_on
    let body_bits = body.bit_len();
    let body_bytes = body.finish();

    let mut w = BitWriter::new(DwgVersion::Ac1015);
    w.write_bs(0x47);
    let header_bits = w.bit_len();
    let bitsize = u32::try_from(header_bits + 32 + body_bits).unwrap();
    w.write_rl(bitsize);
    for i in 0..body_bits {
        w.write_b(((body_bytes[i >> 3] >> (7 - (i & 7))) & 1) != 0);
    }
    w.write_h(0x04, 0x0B); // owner (VX_CONTROL)
    w.write_h(0x03, 0); // xdic
    w.write_h(0x05, 0); // xref_handle
    w.write_h(0x04, 0x26A); // viewport_handle
    w.write_h(0x05, 0); // prev_vx_handle
    w.write_align_byte();
    let raw = w.finish();

    let mut framed = BitWriter::new(DwgVersion::Ac1015);
    framed.write_ms(u32::try_from(raw.len()).unwrap());
    framed.write_bytes(&raw);
    let buf = framed.finish();

    let arena = DecodeArena::new();
    let (ctx, _) = test_ctx(&arena);
    let mut rec = frame_object_record(
        &ctx,
        &buf,
        0,
        DwgVersion::Ac1015,
        30,
        &[],
        &std::collections::HashMap::new(),
    )
    .unwrap();
    let payload = super::layouts::parse_vx(&mut rec).unwrap();
    let cons = rec.finish();
    assert_eq!((cons.data, cons.strings), (0, 0));
    assert!(cons.handles < 8);
    let ObjectPayload::Vx(vx) = payload else {
        panic!("expected Vx payload");
    };
    assert_eq!(vx.name, "1");
    assert!(vx.is_on);
    assert_eq!(vx.viewport_handle, Some(0x26A));
    ctx.finish_session().unwrap();
}
