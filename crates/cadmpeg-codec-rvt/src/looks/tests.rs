// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::physics::material_data::MaterialFamily;
use cadmpeg_ir::physics::KG_PER_M3_TO_KG_PER_MM3;
use cadmpeg_ir::CadIr;

use super::emit::emit_looks_ir;
use super::resolve::{resolve_face_material, FaceMaterialQuery, MaterialSource};
use crate::loss::RvtLossCode;
use crate::model::{
    AppearanceAssetEntry, AppearanceTextureEntry, CompoundLayerEntry, ElementParamRaw,
    ElementSummary, GStyleEntry, MaterialEntry, PropertySetEntry, RvtModel, TypeMaterialEntry,
};
use crate::params::colorref_to_rgb;

fn test_ctx(arena: &DecodeArena) -> DecodeContext<'_> {
    DecodeContext::from_root_bytes(&[], arena, &DecodePolicy::default())
        .expect("empty test input")
        .0
}

#[test]
fn colorref_unpacks_bbggrr_order() {
    assert_eq!(colorref_to_rgb(0x00ff_0000), Some([0, 0, 255]));
    assert_eq!(colorref_to_rgb(0x0000_7f00), Some([0, 127, 0]));
    assert_eq!(colorref_to_rgb(0x0000_00ff), Some([255, 0, 0]));
    assert_eq!(colorref_to_rgb(0x007f_7f7f), Some([127, 127, 127]));
}

#[test]
fn material_resolution_follows_revit_precedence() {
    let mut model = RvtModel::default();
    for id in [10_u64, 20, 30, 40, 50, 60] {
        model.materials.insert(
            id,
            MaterialEntry {
                id,
                name: Some(format!("Mat{id}")),
                ..MaterialEntry::default()
            },
        );
    }
    model.elements.insert(
        100,
        ElementSummary {
            id: 100,
            type_id: Some(200),
            category_id: Some(-2_000_011),
            ..ElementSummary::default()
        },
    );
    model.gstyles.insert(
        300,
        GStyleEntry {
            id: 300,
            category_id: Some(-2_000_011),
            gstyle_type: Some(2),
            material_id: Some(60),
            ..GStyleEntry::default()
        },
    );
    model.gstyles.insert(
        301,
        GStyleEntry {
            id: 301,
            category_id: Some(-2_000_011),
            gstyle_type: Some(1),
            material_id: Some(50),
            ..GStyleEntry::default()
        },
    );
    model.type_materials.insert(
        200,
        TypeMaterialEntry {
            type_id: 200,
            class_name: "BasicWallType".to_owned(),
            geom_tag_materials: vec![(7, Some(40))],
            layers: vec![CompoundLayerEntry {
                width_mm: 200.0,
                function: Some(1),
                material_id: Some(40),
            }],
            ..TypeMaterialEntry::default()
        },
    );

    // Category projection wins over cut when nothing higher is set.
    let res = resolve_face_material(
        &model,
        FaceMaterialQuery {
            element_id: 999,
            category_id: Some(-2_000_011),
            ..FaceMaterialQuery::default()
        },
    )
    .expect("category material");
    assert_eq!(res.material_id, 50);
    assert_eq!(res.source, MaterialSource::Category);

    // Type wins over category.
    let res = resolve_face_material(
        &model,
        FaceMaterialQuery {
            element_id: 100,
            geom_tag: Some(7),
            ..FaceMaterialQuery::default()
        },
    )
    .expect("type material");
    assert_eq!(res.material_id, 40);
    assert_eq!(res.source, MaterialSource::Type);

    // Instance parameter wins over type.
    model.element_params.insert(
        100,
        vec![ElementParamRaw {
            parameter_id: -1_005_500,
            storage_type: "ElementId".to_owned(),
            elem_id_value: Some(30),
            ..ElementParamRaw::default()
        }],
    );
    let res = resolve_face_material(
        &model,
        FaceMaterialQuery {
            element_id: 100,
            geom_tag: Some(7),
            ..FaceMaterialQuery::default()
        },
    )
    .expect("instance material");
    assert_eq!(res.material_id, 30);
    assert_eq!(res.source, MaterialSource::InstanceParameter);

    // Solid face wins over instance parameter.
    let res = resolve_face_material(
        &model,
        FaceMaterialQuery {
            element_id: 100,
            solid_face_material: Some(20),
            ..FaceMaterialQuery::default()
        },
    )
    .expect("solid face material");
    assert_eq!(res.material_id, 20);
    assert_eq!(res.source, MaterialSource::SolidFace);

    // Painted face wins over solid face.
    let res = resolve_face_material(
        &model,
        FaceMaterialQuery {
            element_id: 100,
            solid_face_material: Some(20),
            painted_face_material: Some(10),
            ..FaceMaterialQuery::default()
        },
    )
    .expect("painted face material");
    assert_eq!(res.material_id, 10);
    assert_eq!(res.source, MaterialSource::PaintedFace);
}

#[test]
fn emit_looks_produces_appearance_textures_and_physical_material() {
    let arena = DecodeArena::new();
    let ctx = test_ctx(&arena);
    let mut ir = CadIr::empty();
    let mut model = RvtModel::default();

    model.appearance_assets.insert(
        900,
        AppearanceAssetEntry {
            id: 900,
            name: Some("Glass Clear".to_owned()),
            root_schema: "GlazingSchema".to_owned(),
            base_color_rgba: Some([0.8, 0.9, 1.0, 1.0]),
            roughness: Some(0.05),
            metallic: Some(0.0),
            ior: Some(1.52),
            textures: vec![AppearanceTextureEntry {
                slot: "generic_diffuse".to_owned(),
                schema: "UnifiedBitmapSchema".to_owned(),
                paths: vec!["1/Mats/tex.png".to_owned()],
                scale_mm: (Some(300.0), Some(300.0)),
                offset_mm: (Some(0.0), Some(0.0)),
                rotation_deg: Some(90.0),
                repeat_uv: Some((true, true)),
                is_bump: false,
                ..AppearanceTextureEntry::default()
            }],
            ..AppearanceAssetEntry::default()
        },
    );
    model.property_sets.insert(
        800,
        PropertySetEntry {
            id: 800,
            pset_type: Some(1),
            schema_name: Some("Glazing:structural:generic".to_owned()),
            material_class: Some("Glass".to_owned()),
            density_kg_m3: Some(2_420.0),
            young_modulus_pa: Some(70.0e9),
            poisson_ratio: Some(0.23),
            thermal_conductivity_w_mk: Some(1.05),
            specific_heat_j_kgk: Some(720.0),
            ..PropertySetEntry::default()
        },
    );
    model.materials.insert(
        700,
        MaterialEntry {
            id: 700,
            name: Some("Window Glass".to_owned()),
            color_rgb: Some([0, 0, 255]),
            transparency: Some(0.75),
            shininess: Some(64.0),
            smoothness: Some(0.5),
            material_class: Some("Glass".to_owned()),
            appearance_asset_id: Some(900),
            structural_pset_id: Some(800),
            ..MaterialEntry::default()
        },
    );

    let mut losses = Vec::new();
    let (mats, psets, assets) =
        emit_looks_ir(&ctx, &model, &mut ir, &mut losses).expect("emit looks");

    assert_eq!(mats.len(), 1);
    assert_eq!(psets.len(), 1);
    assert_eq!(assets.len(), 1);
    assert_eq!(ir.model.appearances.len(), 1);
    let app = &ir.model.appearances[0];
    assert_eq!(app.name.as_deref(), Some("Window Glass"));
    assert_eq!(app.schema.as_deref(), Some("GlazingSchema"));
    assert_eq!(app.textures.len(), 1);
    assert_eq!(app.textures[0].paths, vec!["1/Mats/tex.png"]);
    assert!(
        (app.textures[0].mapping.rotation.expect("rotation").get() - std::f64::consts::FRAC_PI_2)
            .abs()
            < 1e-12
    );
    assert!(losses
        .iter()
        .any(|n| RvtLossCode::ExternalTextureMissing.matches(n)));

    assert_eq!(ir.model.physical_materials.len(), 1);
    let pm = &ir.model.physical_materials[0];
    assert!((pm.density.expect("density").get() - 2_420.0 * KG_PER_M3_TO_KG_PER_MM3).abs() < 1e-15);
    let data = pm.data.as_ref().expect("material data");
    assert_eq!(data.family, Some(MaterialFamily::Glass));
    assert!(data.properties.len() >= 4);
}

#[test]
fn physical_material_deduplicates_and_prefers_thermal_asset() {
    use cadmpeg_ir::physics::material_data::MaterialValue;

    let arena = DecodeArena::new();
    let ctx = test_ctx(&arena);
    let mut ir = CadIr::empty();
    let mut model = RvtModel::default();

    model.property_sets.insert(
        10,
        PropertySetEntry {
            id: 10,
            pset_type: Some(1),
            material_class: Some("Plastic".to_owned()),
            young_modulus_pa: Some(2.0e9),
            poisson_ratio: Some(0.35),
            thermal_conductivity_w_mk: Some(0.25),
            specific_heat_j_kgk: Some(1_750.0),
            thermal_expansion_per_k: Some(1.0e-5),
            ..PropertySetEntry::default()
        },
    );
    model.property_sets.insert(
        20,
        PropertySetEntry {
            id: 20,
            pset_type: Some(2),
            material_class: Some("Plastic".to_owned()),
            thermal_conductivity_w_mk: Some(0.502),
            specific_heat_j_kgk: Some(2_301.0),
            thermal_expansion_per_k: Some(2.0e-5),
            ..PropertySetEntry::default()
        },
    );
    model.materials.insert(
        30,
        MaterialEntry {
            id: 30,
            name: Some("Polymer".to_owned()),
            structural_pset_id: Some(10),
            thermal_pset_id: Some(20),
            ..MaterialEntry::default()
        },
    );

    let mut losses = Vec::new();
    // discarded-value: native records are not under test
    let _ = emit_looks_ir(&ctx, &model, &mut ir, &mut losses).expect("emit looks");

    let pm = ir
        .model
        .physical_materials
        .first()
        .expect("physical material");
    let props = &pm.data.as_ref().expect("data").properties;
    let ks: Vec<f64> = props
        .iter()
        .filter_map(|p| match &p.value {
            MaterialValue::ThermalConductivity { conductivity, .. } => Some(conductivity[0].get()),
            _ => None,
        })
        .collect();
    let cps: Vec<f64> = props
        .iter()
        .filter_map(|p| match &p.value {
            MaterialValue::SpecificHeat { heat } => Some(heat.get()),
            _ => None,
        })
        .collect();
    let alphas: Vec<f64> = props
        .iter()
        .filter_map(|p| match &p.value {
            MaterialValue::ThermalExpansion { expansion, .. } => Some(expansion[0].get()),
            _ => None,
        })
        .collect();
    let elastic_count = props
        .iter()
        .filter(|p| matches!(p.value, MaterialValue::Elasticity { .. }))
        .count();

    assert_eq!(ks, vec![0.502]);
    assert_eq!(cps, vec![2_301.0]);
    assert_eq!(alphas, vec![2.0e-5]);
    assert_eq!(elastic_count, 1);
}

#[test]
fn decodes_material_elem_from_raw_record_bytes_and_reports_unfinished_native_record() {
    use crate::reader::{decode_graph, GraphLimits};
    use crate::schema;
    use crate::test_support::SchemaBuilder;

    let mut sb = SchemaBuilder::new(true);
    let mat_cls = sb.add_class(
        "Material",
        0,
        &[("m_name", 0x6008, None), ("m_color", 5, None)],
    );
    let elem_cls = sb.add_class("MaterialElem", 0, &[("m_pMaterial", 0x010e, None)]);
    let sch = schema::parse(None, &sb.finish()).unwrap().unwrap();

    let mut body = Vec::new();
    body.extend_from_slice(&elem_cls.to_le_bytes());
    body.extend_from_slice(&1_u32.to_le_bytes()); // pointer to Material
    body.extend_from_slice(&mat_cls.to_le_bytes());
    let name: Vec<u16> = "Oak".encode_utf16().collect();
    body.extend_from_slice(&u32::try_from(name.len()).unwrap().to_le_bytes());
    for u in name {
        body.extend_from_slice(&u.to_le_bytes());
    }
    body.extend_from_slice(&0x0011_2233_u32.to_le_bytes()); // COLORREF BBGGRR
    let limits = GraphLimits::for_body_len(body.len());
    let graph = decode_graph(None, &body, &sch, None, &limits)
        .unwrap()
        .unwrap();
    assert!(graph.is_complete());

    let mut model = RvtModel::default();
    let summary = ElementSummary {
        id: 123,
        class_name: "MaterialElem".to_owned(),
        ..ElementSummary::default()
    };
    super::materials::handle_material_elem(&summary, &graph, &mut model);
    let mat = model.materials.get(&123).expect("material extracted");
    assert_eq!(mat.name.as_deref(), Some("Oak"));
    assert_eq!(mat.color_rgb, Some([0x33, 0x22, 0x11]));

    // Passing a record with an invalid/non-finite write or empty native record reports loss.
    let arena = DecodeArena::new();
    let ctx = test_ctx(&arena);
    let mut losses = Vec::new();
    let writer = cadmpeg_ir::native::writer::CanonicalWriter::record("bad-id", 16);
    let out = crate::params::emit::finish_native_record(
        &ctx,
        "bad-id",
        writer,
        RvtLossCode::MaterialUnreadable,
        &mut losses,
    )
    .unwrap();
    assert!(out.is_none());
    assert!(losses
        .iter()
        .any(|n| RvtLossCode::MaterialUnreadable.matches(n)));
}

#[test]
fn a_surface_value_outside_the_unit_range_is_reported() {
    let arena = DecodeArena::new();
    let ctx = test_ctx(&arena);
    let mut ir = CadIr::empty();
    let mut model = RvtModel::default();
    model.appearance_assets.insert(
        900,
        AppearanceAssetEntry {
            id: 900,
            root_schema: "GenericSchema".to_owned(),
            roughness: Some(2.0),
            ..AppearanceAssetEntry::default()
        },
    );
    model.materials.insert(
        700,
        MaterialEntry {
            id: 700,
            appearance_asset_id: Some(900),
            ..MaterialEntry::default()
        },
    );

    let mut losses = Vec::new();
    emit_looks_ir(&ctx, &model, &mut ir, &mut losses).expect("emit looks");

    assert!(losses
        .iter()
        .any(|note| RvtLossCode::MaterialValueClamped.matches(note)));
}

#[test]
fn a_negative_density_adds_a_loss() {
    let arena = DecodeArena::new();
    let ctx = test_ctx(&arena);
    let mut ir = CadIr::empty();
    let mut model = RvtModel::default();
    model.property_sets.insert(
        10,
        PropertySetEntry {
            id: 10,
            pset_type: Some(1),
            density_kg_m3: Some(-1.0),
            ..PropertySetEntry::default()
        },
    );
    model.materials.insert(
        30,
        MaterialEntry {
            id: 30,
            structural_pset_id: Some(10),
            ..MaterialEntry::default()
        },
    );
    let mut losses = Vec::new();
    // discarded-value: native records are not under test
    let _ = emit_looks_ir(&ctx, &model, &mut ir, &mut losses).expect("emit looks");
    let charged = losses
        .iter()
        .filter(|loss| loss.code == crate::loss::RvtLossCode::MaterialUnreadable.kind());
    assert_eq!(charged.count(), 1, "{losses:?}");
}
