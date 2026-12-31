// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::attributes::AttributeTarget;
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::CadIr;

use super::builtins::{
    builtin_category_name, builtin_param, class_default_category, param_group_label,
    BuiltInParamKind, COMPUTED_NOT_STORED_PARAMETERS,
};
use super::emit::{emit_params_ir, NativeArenas};
use super::units::{
    asset_length_to_mm, convert_double, density_kg_per_m3, pressure_pa, specific_heat_j_per_kgk,
    thermal_conductivity_w_per_mk, unit_quantity, unit_system_from_project_units,
};
use crate::loss::RvtLossCode;
use crate::model::{
    CategoryEntry, DisplayUnitEntry, ElementParamRaw, ElementSummary, EsEntityEntry, EsFieldEntry,
    EsFieldValue, ExportSettingEntry, GStyleEntry, KeynoteTableEntry, ParamBindingEntry,
    ParamDefEntry, ParamKind, PhaseFilterEntry, ProjectInfoEntry, ProjectUnitsEntry, RvtModel,
};
use crate::reader::{EsCatalog, EsField, EsSchema};
use crate::space::FEET_TO_MM;

fn test_ctx(arena: &DecodeArena) -> DecodeContext<'_> {
    DecodeContext::from_root_bytes(&[], arena, &DecodePolicy::default())
        .expect("empty test input")
        .0
}

#[test]
fn builtin_param_and_category_tables_cover_core_ids() {
    let height = builtin_param(-1_001_300).expect("height");
    assert_eq!(height.name, "Height");
    assert_eq!(height.group, "Dimensions");
    assert_eq!(height.kind, BuiltInParamKind::Length);
    assert_eq!(height.kind.slot_field(), "m_value");

    let mark = builtin_param(-1_001_203).expect("mark");
    assert_eq!(mark.name, "Mark");
    assert_eq!(mark.kind.storage_type(), "String");

    let phase = builtin_param(-1_012_100).expect("phase created");
    assert_eq!(phase.name, "Phase Created");
    assert_eq!(phase.kind, BuiltInParamKind::ElementId);

    assert_eq!(builtin_category_name(-2_000_011), Some("Walls"));
    assert_eq!(builtin_category_name(-2_000_023), Some("Doors"));
    assert_eq!(builtin_category_name(-2_000_014), Some("Windows"));
    assert_eq!(
        builtin_category_name(-2_000_150),
        Some("Generic Annotations")
    );
    assert_eq!(builtin_category_name(-2_000_280), Some("Title Blocks"));
    assert_eq!(
        builtin_category_name(-2_000_896),
        Some("Wall Reference Planes")
    );
    assert_eq!(builtin_category_name(-2_002_000), Some("Detail Items"));
    assert_eq!(builtin_param(-1_012_102).map(|p| p.name), Some("Phase"));
    assert_eq!(
        builtin_param(-1_012_103).map(|p| p.name),
        Some("Phase Filter")
    );
    assert_eq!(
        builtin_param(-1_011_002).map(|p| p.name),
        Some("Detail Level")
    );
    assert_eq!(
        builtin_param(-1_005_163).map(|p| p.name),
        Some("Discipline")
    );
    assert_eq!(
        builtin_param(-1_152_308).map(|p| p.name),
        Some("Thermal Conductivity")
    );
    assert_eq!(
        builtin_param(-1_152_312).map(|p| p.name),
        Some("Specific Heat")
    );
    assert_eq!(builtin_param(-1_152_313).map(|p| p.name), Some("Density"));
    assert_eq!(class_default_category("SWall"), Some(-2_000_011));
    assert_eq!(class_default_category("Floor"), Some(-2_000_032));
    assert_eq!(
        param_group_label(Some("autodesk.parameter.group:identityData-1.0.0"), None),
        "Identity Data"
    );
    assert_eq!(param_group_label(None, Some(-5_000_131)), "IFC Parameters");
    assert!(!COMPUTED_NOT_STORED_PARAMETERS.is_empty());
}

#[test]
fn unit_conversions_match_exact_revit_foot_basis() {
    let (mm, u) = convert_double(1.0, Some("autodesk.spec.aec:length-2.0.0"), None);
    assert_eq!(u, "mm");
    assert!((mm - FEET_TO_MM).abs() < 1e-12);

    let (rad, u) = convert_double(
        std::f64::consts::FRAC_PI_2,
        Some("autodesk.spec.aec:angle-2.0.0"),
        None,
    );
    assert_eq!(u, "rad");
    assert!((rad - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    assert!(
        (convert_double(std::f64::consts::PI, None, Some("rad")).0 - std::f64::consts::PI).abs()
            < 1e-12
    );
    let (mm2, u) = convert_double(1.0, Some("autodesk.spec.aec:area-2.0.0"), None);
    assert_eq!(u, "mm2");
    assert!((mm2 - FEET_TO_MM * FEET_TO_MM).abs() < 1e-6);
    let (mm3, u) = convert_double(1.0, Some("autodesk.spec.aec:volume-2.0.0"), None);
    assert_eq!(u, "mm3");
    assert!((mm3 - FEET_TO_MM * FEET_TO_MM * FEET_TO_MM).abs() < 1e-3);

    assert!((density_kg_per_m3(2_420.0 * 0.3048_f64.powi(3)) - 2_420.0).abs() < 1e-9);
    assert!((pressure_pa(70.0e9 * 0.3048) - 70.0e9).abs() < 1.0);
    assert!((thermal_conductivity_w_per_mk(1.05 / 0.3048) - 1.05).abs() < 1e-12);
    assert!((specific_heat_j_per_kgk(720.0 / (0.3048 * 0.3048)) - 720.0).abs() < 1e-9);

    let inches = asset_length_to_mm(12.0, "autodesk.unit.unit:inches-1.0.1").expect("inches");
    assert!((inches - 304.8).abs() < 1e-12);
    assert_eq!(
        asset_length_to_mm(2.0, "autodesk.unit.unit:feet-1.0.1"),
        Some(609.6)
    );
    assert_eq!(
        asset_length_to_mm(50.0, "autodesk.unit.unit:centimeters-1.0.1"),
        Some(500.0)
    );
    assert_eq!(asset_length_to_mm(10.0, "2"), Some(10.0));
    assert_eq!(asset_length_to_mm(1.0, "3"), Some(304.8));
    assert_eq!(asset_length_to_mm(1.0, "6"), Some(25.4));
    assert_eq!(asset_length_to_mm(1.0, "1"), Some(10.0));
    assert_eq!(asset_length_to_mm(1.0, "unknown"), None);

    let mut specs = BTreeMap::new();
    specs.insert(
        "autodesk.spec.aec:length-1.0.0".to_owned(),
        DisplayUnitEntry {
            unit: "autodesk.unit.unit:millimeters-1.0.1".to_owned(),
            ..DisplayUnitEntry::default()
        },
    );
    specs.insert(
        "autodesk.spec.aec:angle-1.0.0".to_owned(),
        DisplayUnitEntry {
            unit: "autodesk.unit.unit:degrees-1.0.1".to_owned(),
            ..DisplayUnitEntry::default()
        },
    );
    let pu = ProjectUnitsEntry {
        specs,
        ..ProjectUnitsEntry::default()
    };
    let sys = unit_system_from_project_units(&pu).expect("unit system");
    assert_eq!(sys.length, UnitSymbol::Mm);
    assert_eq!(sys.angle, Some(UnitSymbol::Deg));
}

#[test]
fn emit_params_writes_project_info_units_bindings_categories_and_es() {
    let arena = DecodeArena::new();
    let ctx = test_ctx(&arena);
    let mut ir = CadIr::empty();
    let mut model = RvtModel {
        project_info: Some(ProjectInfoEntry {
            number: Some("P-001".to_owned()),
            name: Some("Synthetic Project".to_owned()),
            status: Some("Design".to_owned()),
            building: Some("Block A".to_owned()),
            ..ProjectInfoEntry::default()
        }),
        ..RvtModel::default()
    };
    model.project_units = Some(ProjectUnitsEntry {
        element_id: 15,
        legacy_entry_count: Some(132),
        legacy_length_display_unit: Some(2),
        ..ProjectUnitsEntry::default()
    });
    model.categories.insert(
        50,
        CategoryEntry {
            id: 50,
            name: Some("Trim".to_owned()),
            parent_category_id: Some(-2_000_014),
            category_type: Some(1),
            gstyle_ids: vec![51],
            ..CategoryEntry::default()
        },
    );
    model.gstyles.insert(
        51,
        GStyleEntry {
            id: 51,
            category_id: Some(-2_000_014),
            gstyle_type: Some(1),
            pen_number: Some(2),
            color_rgb: Some([10, 20, 30]),
            ..GStyleEntry::default()
        },
    );
    model.param_defs.insert(
        500,
        ParamDefEntry {
            id: 500,
            owner_class: "ParamElemExternal".to_owned(),
            kind: ParamKind::Shared,
            name: Some("FireRating".to_owned()),
            storage_kind: Some("String".to_owned()),
            shared_guid: Some("00000000-0000-0000-0000-000000000001".to_owned()),
            binding_ids: vec![501],
            ..ParamDefEntry::default()
        },
    );
    model.param_bindings.insert(
        501,
        ParamBindingEntry {
            binding_id: 501,
            parameter_id: 500,
            category_id: -2_000_011,
            elem_or_symbol: 1,
        },
    );
    model.keynotes.push(KeynoteTableEntry {
        id: 8,
        name: Some("Standard".to_owned()),
        is_built_in: Some(true),
        ..KeynoteTableEntry::default()
    });
    model.phase_filters.push(PhaseFilterEntry {
        id: 9,
        name: Some("Show All".to_owned()),
        is_default: Some(true),
        status_presentations: vec![0, 1, 2, 0],
    });
    model.export_settings.push(ExportSettingEntry {
        id: 10,
        class_name: "ExportDWGSettings".to_owned(),
        name: Some("Default DWG".to_owned()),
        entries: vec![("m_version".to_owned(), "2018".to_owned())],
    });
    model.elements.insert(
        100,
        ElementSummary {
            id: 100,
            class_name: "SWall".to_owned(),
            category_id: Some(-2_000_011),
            ..ElementSummary::default()
        },
    );
    model.element_params.insert(
        100,
        vec![ElementParamRaw {
            parameter_id: 500,
            storage_type: "String".to_owned(),
            str_value: Some("EI60".to_owned()),
            ..ElementParamRaw::default()
        }],
    );
    model.es_entities.push(EsEntityEntry {
        owner_id: 100,
        owner_class: "SWall".to_owned(),
        schema_guid: "11111111-2222-3333-4444-555555555555".to_owned(),
        schema_name: "TestSchema".to_owned(),
        present: true,
        fields: vec![EsFieldEntry {
            name: "ref".to_owned(),
            type_name: "ElementId".to_owned(),
            container_type: 0,
            value: EsFieldValue::ElementId(200),
        }],
    });
    let mut catalog = EsCatalog::default();
    catalog
        .insert(EsSchema {
            guid: "11111111-2222-3333-4444-555555555555".to_owned(),
            name: "TestSchema".to_owned(),
            fields: vec![EsField {
                index: 0,
                name: "ref".to_owned(),
                type_name: "ElementId".to_owned(),
                container_type: 0,
                subschema_guid: None,
                spec_type_id: None,
            }],
        })
        .expect("insert schema");

    let mut arenas = NativeArenas::default();
    let mut losses = Vec::new();
    emit_params_ir(&ctx, &model, &catalog, &mut ir, &mut arenas, &mut losses).expect("emit params");

    assert!(ir
        .model
        .attributes
        .iter()
        .any(|a| { a.target.entity == AttributeTarget::Document && a.name == "Project Number" }));
    assert!(ir.model.attributes.iter().any(|a| {
        a.target.entity == AttributeTarget::Document
            && a.name == "rvt.computed_not_stored_parameters"
    }));
    assert!(losses
        .iter()
        .any(|n| RvtLossCode::UnitsLegacyLayout.matches(n)));
    assert_eq!(arenas.categories.len(), 1);
    assert_eq!(arenas.gstyles.len(), 1);
    assert_eq!(arenas.param_defs.len(), 1);
    assert_eq!(arenas.param_bindings.len(), 1);
    assert_eq!(arenas.keynotes.len(), 1);
    assert_eq!(arenas.phase_filters.len(), 1);
    assert_eq!(arenas.export_settings.len(), 1);
    assert_eq!(arenas.es_schemas.len(), 1);
    assert_eq!(arenas.es_entities.len(), 1);
    assert!(ir
        .model
        .presentation_layers
        .iter()
        .any(|l| l.name == "Windows"));
}

#[test]
fn discipline_forge_specs_convert_from_revit_internal_units() {
    use cadmpeg_ir::design::units::Quantity;

    // HVAC, piping, electrical, and structural lengths convert ft -> mm.
    for spec in [
        "autodesk.spec.aec.hvac:ductSize-1.0.0",
        "autodesk.spec.aec.piping:pipeSize-1.0.0",
        "autodesk.spec.aec.electrical:conduitSize-2.0.0",
        "autodesk.spec.aec.structural:reinforcementLength-1.0.0",
    ] {
        let (v, u) = convert_double(1.0, Some(spec), None);
        assert_eq!(u, "mm", "{spec}");
        assert!((v - FEET_TO_MM).abs() < 1e-9, "{spec}: {v}");
        assert_eq!(unit_quantity(u), Some(Quantity::LENGTH));
    }

    // Air flow: 14.83216002302521 ft^3/s = 420,000,000 mm^3/s (420 L/s).
    let (flow, u) = convert_double(
        14.832_160_023_025_21,
        Some("autodesk.spec.aec.hvac:airFlow-1.0.0"),
        None,
    );
    assert_eq!(u, "mm3/s");
    assert!((flow - 420_000_000.0).abs() < 1.0);
    assert_eq!(unit_quantity(u), Some(Quantity::of(3, 0, 0, -1)));

    let (pflow, u) = convert_double(1.0, Some("autodesk.spec.aec.piping:flow-1.0.0"), None);
    assert_eq!(u, "mm3/s");
    assert!((pflow - FEET_TO_MM * FEET_TO_MM * FEET_TO_MM).abs() < 1e-3);

    // Pressure: 64.6176 kg/(ft*s^2) = 212 Pa = 0.212 kg/(mm*s^2).
    let (press, u) = convert_double(64.6176, Some("autodesk.spec.aec.hvac:pressure-1.0.0"), None);
    assert_eq!(u, "kg/(mm*s2)");
    assert!((press - 0.212).abs() < 1e-9);
    assert_eq!(unit_quantity(u), Some(Quantity::of(-1, 1, 0, -2)));

    // Electrical power (0.5 HP = 372.85 W), voltage (208 V), apparent power (4368 VA), frequency (60 Hz).
    let (pwr, u) = convert_double(
        4_013.323_998_870_22,
        Some("autodesk.spec.aec.electrical:power-1.0.0"),
        None,
    );
    assert_eq!(u, "kg*mm2/s3");
    assert!((pwr - 372_850_000.0).abs() < 1.0);
    assert_eq!(unit_quantity(u), Some(Quantity::of(2, 1, 0, -3)));

    let (volt, u) = convert_double(
        2_238.893_366_675_622,
        Some("autodesk.spec.aec.electrical:potential-1.0.0"),
        None,
    );
    assert_eq!(u, "V");
    assert!((volt - 208.0).abs() < 1e-6);

    let (va, u) = convert_double(
        47_016.760_700_188_06,
        Some("autodesk.spec.aec.electrical:apparentPower-1.0.0"),
        None,
    );
    assert_eq!(u, "VA");
    assert!((va - 4_368.0).abs() < 1e-6);

    assert_eq!(
        convert_double(
            60.0,
            Some("autodesk.spec.aec.electrical:frequency-1.0.0"),
            None
        ),
        (60.0, "Hz")
    );
    assert_eq!(unit_quantity("Hz"), Some(Quantity::of(0, 0, 0, -1)));

    // Embodied carbon (mass equivalent) specs.
    let (co2_area, u) = convert_double(
        1.0,
        Some("autodesk.spec.aec:massEquivalentPerUnitArea-3.0.0"),
        None,
    );
    assert_eq!(u, "kgCO2e/m2");
    assert!((co2_area - 1.0 / (0.3048 * 0.3048)).abs() < 1e-9);
    assert_eq!(
        convert_double(2.0, Some("autodesk.spec.aec:massEquivalent-3.0.0"), None),
        (2.0, "kgCO2e")
    );

    // Structural mechanics.
    let (f, u) = convert_double(1.0, Some("autodesk.spec.aec.structural:force-1.0.0"), None);
    assert_eq!(u, "kg*mm/s2");
    assert!((f - FEET_TO_MM).abs() < 1e-9);
    assert_eq!(unit_quantity(u), Some(Quantity::of(1, 1, 0, -2)));

    let (m, u) = convert_double(1.0, Some("autodesk.spec.aec.structural:moment-1.0.0"), None);
    assert_eq!(u, "kg*mm2/s2");
    assert!((m - FEET_TO_MM * FEET_TO_MM).abs() < 1e-6);
    assert_eq!(unit_quantity(u), Some(Quantity::of(2, 1, 0, -2)));

    assert_eq!(
        convert_double(10.0, Some("autodesk.spec.aec.structural:mass-2.0.0"), None),
        (10.0, "kg")
    );
    assert_eq!(unit_quantity("kg"), Some(Quantity::of(0, 1, 0, 0)));

    // Energy / thermal, currency, dimensionless, and unknown future spec.
    assert_eq!(
        convert_double(
            2.5,
            Some("autodesk.spec.aec.energy:heatTransferCoefficient-2.0.0"),
            None
        ),
        (2.5, "W/(m2*K)")
    );
    let (k, u) = convert_double(
        1.0 / 0.3048,
        Some("autodesk.spec.aec.energy:thermalConductivity-2.0.0"),
        None,
    );
    assert_eq!(u, "W/(m*K)");
    assert!((k - 1.0).abs() < 1e-12);
    assert_eq!(
        convert_double(42.0, Some("autodesk.spec.measurable:currency-1.0.0"), None),
        (42.0, "currency")
    );
    assert_eq!(
        convert_double(
            0.75,
            Some("autodesk.spec.aec.electrical:demandFactor-1.0.0"),
            None
        ),
        (0.75, "")
    );
    assert_eq!(
        convert_double(3.5, Some("autodesk.spec.aec.future:widget-1.0.0"), None),
        (3.5, "revit_internal")
    );

    // End-to-end attribute emission writes Quantity for ductSize instead of bare Float.
    let arena = DecodeArena::new();
    let ctx = test_ctx(&arena);
    let mut ir = CadIr::empty();
    let def_id = crate::ids::inplace_definition_id(crate::ids::DocKey::Main, 100);
    ir.model
        .product_definitions
        .push(cadmpeg_ir::products::ProductDefinition::new(
            def_id,
            cadmpeg_ir::products::Storage::Embedded,
        ));
    let mut model = RvtModel::default();
    model.elements.insert(
        100,
        ElementSummary {
            id: 100,
            class_name: "RbsDuctCurve".to_owned(),
            ..ElementSummary::default()
        },
    );
    model.param_defs.insert(
        700,
        ParamDefEntry {
            id: 700,
            name: Some("Width1".to_owned()),
            spec_type_id: Some("autodesk.spec.aec.hvac:ductSize-1.0.0".to_owned()),
            ..ParamDefEntry::default()
        },
    );
    model.element_params.insert(
        100,
        vec![ElementParamRaw {
            parameter_id: 700,
            storage_type: "Double".to_owned(),
            double_value: Some(1.673_228_346_456_692_8),
            ..ElementParamRaw::default()
        }],
    );
    let mut arenas = NativeArenas::default();
    let mut losses = Vec::new();
    emit_params_ir(
        &ctx,
        &model,
        &EsCatalog::default(),
        &mut ir,
        &mut arenas,
        &mut losses,
    )
    .expect("emit params");
    let attr = ir
        .model
        .attributes
        .iter()
        .find(|a| a.name == "Width1")
        .expect("Width1 attribute");
    match attr.values.first().and_then(Option::as_ref) {
        Some(cadmpeg_ir::attributes::AttributeValue::Quantity { value, quantity }) => {
            assert_eq!(*quantity, Quantity::LENGTH);
            assert!((value.get() - 510.0).abs() < 1e-6);
        }
        other => panic!("expected length Quantity for Width1, got {other:?}"),
    }
}

#[test]
fn decodes_param_binding_and_double_set_from_raw_record_bytes() {
    use crate::reader::{decode_graph, GraphLimits};
    use crate::schema;
    use crate::test_support::SchemaBuilder;

    for id_base in [4_u32, 11] {
        let mut sb = SchemaBuilder::new(true);
        let id_field = if id_base == 4 { "m_id" } else { "m_id64" };
        let id_cls = sb.add_class("ElementId", 0, &[(id_field, id_base, None)]);
        let bind_cls = sb.add_class(
            "ParamBinding",
            0,
            &[
                ("m_paramId", 14, Some(id_cls)),
                ("m_categoryId", 14, Some(id_cls)),
                ("m_elemOrSymbol", 4, None),
            ],
        );
        let sch = schema::parse(None, &sb.finish()).unwrap().unwrap();
        let mut body = Vec::new();
        body.extend_from_slice(&bind_cls.to_le_bytes());
        if id_base == 4 {
            body.extend_from_slice(&500_i32.to_le_bytes());
            body.extend_from_slice(&(-2_000_011_i32).to_le_bytes());
        } else {
            body.extend_from_slice(&500_i64.to_le_bytes());
            body.extend_from_slice(&(-2_000_011_i64).to_le_bytes());
        }
        body.extend_from_slice(&1_i32.to_le_bytes());
        let limits = GraphLimits::for_body_len(body.len());
        let graph = decode_graph(None, &body, &sch, None, &limits)
            .unwrap()
            .unwrap();
        assert!(graph.is_complete());
        let mut model = RvtModel::default();
        let summary = ElementSummary {
            id: 77,
            class_name: "ParamBinding".to_owned(),
            ..ElementSummary::default()
        };
        super::handle_param_binding(&summary, &graph, &mut model);
        let b = model.param_bindings.get(&77).expect("binding decoded");
        assert_eq!(b.parameter_id, 500);
        assert_eq!(b.category_id, -2_000_011);
        assert_eq!(b.elem_or_symbol, 1);
    }

    // `finish_native_record` reports RecordMalformed (never ClassUnread) on failure.
    let arena = DecodeArena::new();
    let ctx = test_ctx(&arena);
    let mut losses = Vec::new();
    let writer = cadmpeg_ir::native::writer::CanonicalWriter::record("bad", 16);
    let res = super::emit::finish_native_record(
        &ctx,
        "bad",
        writer,
        RvtLossCode::RecordMalformed,
        &mut losses,
    )
    .unwrap();
    assert!(res.is_none());
    assert!(losses
        .iter()
        .any(|n| RvtLossCode::RecordMalformed.matches(n)));
    assert!(!losses.iter().any(|n| RvtLossCode::ClassUnread.matches(n)));
}

#[test]
fn extensible_storage_nest_depth_caps_nested_arrays() {
    use crate::params::extensible_storage::capture_element_es;
    use crate::reader::{GraphEdge, GraphObject, ObjectGraph};
    use crate::value::{FieldValue, ObjData};
    use std::sync::Arc;

    let mut nested = FieldValue::I64(42);
    for _ in 0..12 {
        nested = FieldValue::Array(vec![nested].into());
    }
    let guid = [0x11_u8; 16];
    let pair = FieldValue::Object(Box::new(ObjData {
        keys: Arc::from([Arc::from("first"), Arc::from("second")]),
        values: Box::new([
            FieldValue::Guid(guid),
            FieldValue::Object(Box::new(ObjData {
                keys: Arc::from([Arc::from("m_blob")]),
                values: Box::new([FieldValue::EsEntityRef {
                    schema_guid: Some(guid),
                    offset: 12,
                }]),
            })),
        ]),
    }));
    let cell = GraphObject {
        class_tag: 1,
        class_name: Arc::from("ESEntityCell"),
        token: 0,
        fields: ObjData {
            keys: Arc::from([Arc::from("m_entityMap")]),
            values: Box::new([FieldValue::Array(vec![pair].into())]),
        },
    };
    let entity = GraphObject {
        class_tag: 2,
        class_name: Arc::from("ExtensibleStorageEntity"),
        token: 1,
        fields: ObjData {
            keys: Arc::from([Arc::from("deep")]),
            values: Box::new([nested]),
        },
    };
    let graph = ObjectGraph::from_test_parts(
        vec![cell, entity],
        vec![GraphEdge {
            source: 0,
            pointer_offset: 12,
            pointer_token: 1,
            target: 1,
            target_class_tag: 2,
        }],
    );
    let mut model = RvtModel::default();
    let elem = ElementSummary {
        id: 1,
        class_name: "SWall".to_owned(),
        ..ElementSummary::default()
    };
    capture_element_es(&elem, &graph, &EsCatalog::default(), &mut model);
    assert_eq!(model.es_entities.len(), 1);
    let mut cur = &model.es_entities[0].fields[0].value;
    let mut depth = 0_usize;
    while let EsFieldValue::List(items) = cur {
        depth += 1;
        cur = &items[0];
    }
    assert!(depth <= 8, "nesting escaped cap: depth={depth}");
    assert!(
        matches!(cur, EsFieldValue::Null),
        "expected Null at depth cap, got {cur:?}"
    );
}
