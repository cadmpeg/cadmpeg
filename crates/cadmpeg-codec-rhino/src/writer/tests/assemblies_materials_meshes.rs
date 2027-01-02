// SPDX-License-Identifier: Apache-2.0
//! Round-trip and omission tests for assemblies (`IDef`/`IRef`), materials/appearances,
//! face styles, and named/colored meshes (#1597).

use std::collections::BTreeMap;
use std::io::Cursor;

use cadmpeg_core::nonblank_literal;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::codec::write::target::TargetRequest;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::design::nested_override::NestedOverride;
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::TessellationId;
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::FiniteVector3;
use cadmpeg_ir::tessellation::{
    ColorAddressing, MeshColors, Meshed, Tessellation, TessellationMesh,
};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::ExternalDocument;

use crate::{RhinoArchiveVersion, RhinoCodec};

fn encode_and_decode(
    ir: &CadIr,
    version: RhinoArchiveVersion,
) -> (DecodeResult, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let validation = cadmpeg_check::validate::validate_neutral(ir).expect("validate source CADIR");
    assert!(validation.is_ok(), "{:?}", validation.findings);

    let plan = RhinoCodec
        .plan(
            EncodeInput::new(ir, None)
                .with_target(TargetRequest::Explicit(version.descriptor().id.as_str())),
        )
        .expect("plan write");
    let losses = plan.report().losses.clone();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).expect("write 3DM archive");

    let decoded = RhinoCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode written 3DM archive");
    let decoded_validation =
        cadmpeg_check::validate::validate_neutral(decoded.ir()).expect("validate decoded CADIR");
    assert!(
        decoded_validation.is_ok(),
        "{:?}",
        decoded_validation.findings
    );
    (decoded, losses)
}

fn empty_definition(id: ProductDefinitionId, name: &str) -> ProductDefinition {
    ProductDefinition {
        id,
        kind: Some(ProductDefinitionKind::Part),
        source_name: Some(name.to_owned()),
        label: None,
        description: None,
        part_number: None,
        title: None,
        bom_properties: BTreeMap::new(),
        generated_from: None,
        bodies: Vec::new(),
        native_ref: None,
        storage: Storage::Embedded,
        occurrences: Vec::new(),
        instance_bodies: Vec::new(),
        representations: None,
        default_representation: None,
        units: None,
        general_tolerance: None,
        unstated: None,
        active: None,
    }
}

fn clear_face_names(ir: &mut CadIr) {
    for face in &mut ir.geometry.faces {
        face.name = None;
    }
}

#[test]
fn single_level_assembly_round_trips_across_v8_and_v5() {
    for version in [RhinoArchiveVersion::V8, RhinoArchiveVersion::V5] {
        let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube");
        clear_face_names(&mut ir);
        let body_id = ir.geometry.bodies[0].id.clone();

        let part_id = ProductDefinitionId::mint("cadir:model:product#cube-part").expect("id");
        let mut part = empty_definition(part_id.clone(), "Widget");
        part.description = Some("Machined block".to_owned());
        part.bodies = vec![body_id];

        let occ_a = OccurrenceId::mint("cadir:model:occurrence#widget-a").expect("id");
        let occ_b = OccurrenceId::mint("cadir:model:occurrence#widget-b").expect("id");
        let mut root = ProductDefinition::root(
            ProductDefinitionId::mint("cadir:model:product#root").expect("id"),
            ExternalDocument::default(),
        );
        root.occurrences = vec![occ_a.clone(), occ_b.clone()];

        ir.model.product_definitions = vec![part, root];
        ir.model.occurrences = vec![
            Occurrence {
                visible: Some(true),
                name: Some("Widget-A".to_owned()),
                ..Occurrence::new(
                    occ_a,
                    part_id.clone(),
                    Some(Transform::identity().with_translation(
                        FiniteVector3::new(Vector3::new(100.0, 0.0, 0.0)).expect("finite"),
                    )),
                )
            },
            Occurrence {
                visible: Some(false),
                name: Some("Widget-B".to_owned()),
                ..Occurrence::new(
                    occ_b,
                    part_id,
                    Some(
                        Transform::affine([
                            [0.0, -1.0, 0.0, 0.0],
                            [1.0, 0.0, 0.0, 50.0],
                            [0.0, 0.0, 1.0, 0.0],
                        ])
                        .expect("rigid affine"),
                    ),
                )
            },
        ];
        ir.finalize();

        let (decoded, write_losses) = encode_and_decode(&ir, version);
        assert!(
            !write_losses
                .iter()
                .any(|loss| loss.code.namespace() == "export"),
            "{version:?}: {write_losses:#?}"
        );

        let rhino = decoded
            .ir()
            .native
            .namespace_any("rhino")
            .expect("rhino native namespace");
        let defs = &rhino.arenas()["product_definitions"];
        let occs = &rhino.arenas()["product_occurrences"];
        assert_eq!(defs.len(), 1, "{version:?}: {defs:#?}");
        assert_eq!(occs.len(), 2, "{version:?}: {occs:#?}");
        let def_fields = defs[0].fields().expect("def fields");
        assert_eq!(def_fields["name"], "Widget");
        assert_eq!(def_fields["description"], "Machined block");
        assert_eq!(def_fields["unit_system"], 2);

        let occ_names: Vec<String> = occs
            .iter()
            .filter_map(|occ| {
                occ.field("name")
                    .and_then(|v| v.as_str().map(str::to_owned))
            })
            .collect();
        assert!(occ_names.iter().any(|n| n == "Widget-A"));
        assert!(occ_names.iter().any(|n| n == "Widget-B"));

        assert_eq!(decoded.ir().geometry.bodies.len(), 2);
        let min_xs: Vec<f64> = decoded
            .ir()
            .geometry
            .bodies
            .iter()
            .map(|body| {
                let b_regions: Vec<&str> = decoded
                    .ir()
                    .geometry
                    .regions
                    .iter()
                    .filter(|r| r.body == body.id)
                    .map(|r| r.id.as_str())
                    .collect();
                let b_shells: Vec<&str> = decoded
                    .ir()
                    .geometry
                    .shells
                    .iter()
                    .filter(|s| b_regions.contains(&s.region.as_str()))
                    .map(|s| s.id.as_str())
                    .collect();
                let face_ids: Vec<&str> = decoded
                    .ir()
                    .geometry
                    .faces
                    .iter()
                    .filter(|f| b_shells.contains(&f.shell.as_str()))
                    .map(|f| f.id.as_str())
                    .collect();
                let loop_ids: Vec<&str> = decoded
                    .ir()
                    .geometry
                    .loops
                    .iter()
                    .filter(|l| face_ids.contains(&l.face.as_str()))
                    .map(|l| l.id.as_str())
                    .collect();
                let edge_ids: Vec<&str> = decoded
                    .ir()
                    .geometry
                    .coedges
                    .iter()
                    .filter(|c| loop_ids.contains(&c.owner_loop.as_str()))
                    .map(|c| c.edge.as_str())
                    .collect();
                let mut min_x = f64::INFINITY;
                for edge in decoded
                    .ir()
                    .geometry
                    .edges
                    .iter()
                    .filter(|e| edge_ids.contains(&e.id.as_str()))
                {
                    if let Some(ends) = &edge.ends {
                        for v_id in [&ends.start, &ends.end] {
                            let v = decoded
                                .ir()
                                .geometry
                                .vertices
                                .iter()
                                .find(|v| &v.id == v_id)
                                .expect("vertex");
                            let pt = decoded
                                .ir()
                                .geometry
                                .points
                                .iter()
                                .find(|p| p.id == v.point)
                                .expect("point");
                            min_x = min_x.min(pt.position().get().x);
                        }
                    }
                }
                min_x
            })
            .collect();
        assert!(
            min_xs.iter().any(|&x| (x - 100.0).abs() < 1e-6),
            "expected Widget-A min_x=100 in {min_xs:?}"
        );
        assert!(
            min_xs.iter().any(|&x| (x + 10.0).abs() < 1e-6),
            "expected Widget-B min_x=-10 in {min_xs:?}"
        );
    }
}

#[test]
fn a_definition_with_a_blank_source_name_is_written_with_its_label() {
    let part_id = ProductDefinitionId::mint("cadir:model:product#part").expect("id");
    let mut part = empty_definition(part_id.clone(), "   ");
    part.label = Some("Bolt".to_owned());
    let occurrence = OccurrenceId::mint("cadir:model:occurrence#part").expect("id");
    let mut root = ProductDefinition::root(
        ProductDefinitionId::mint("cadir:model:product#root").expect("id"),
        ExternalDocument::default(),
    );
    root.occurrences = vec![occurrence.clone()];
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube");
    clear_face_names(&mut ir);
    part.bodies = vec![ir.geometry.bodies[0].id.clone()];
    ir.model.product_definitions = vec![part, root];
    ir.model.occurrences = vec![Occurrence::new(
        occurrence,
        part_id,
        Some(Transform::identity()),
    )];
    ir.finalize();

    let (decoded, _) = encode_and_decode(&ir, RhinoArchiveVersion::V8);
    let rhino = decoded.ir().native.namespace_any("rhino").expect("rhino");
    let definitions = &rhino.arenas()["product_definitions"];
    let names = definitions.iter().map(|record| {
        let fields = record.fields().expect("definition fields");
        fields["name"].as_str().expect("name").to_owned()
    });
    assert_eq!(names.collect::<Vec<_>>(), ["Bolt"]);
}

#[test]
fn nested_assembly_with_definition_appearance_round_trips() {
    for version in [RhinoArchiveVersion::V8, RhinoArchiveVersion::V5] {
        let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube");
        clear_face_names(&mut ir);
        let body_id = ir.geometry.bodies[0].id.clone();

        let leaf_id = ProductDefinitionId::mint("cadir:model:product#leaf").expect("id");
        let sub_id = ProductDefinitionId::mint("cadir:model:product#sub").expect("id");
        let root_id = ProductDefinitionId::mint("cadir:model:product#root").expect("id");

        let mut leaf = empty_definition(leaf_id.clone(), "Leaf");
        leaf.bodies = vec![body_id];

        let occ_leaf = OccurrenceId::mint("cadir:model:occurrence#leaf-in-sub").expect("id");
        let mut sub = empty_definition(sub_id.clone(), "SubAsm");
        sub.occurrences = vec![occ_leaf.clone()];

        let occ_sub = OccurrenceId::mint("cadir:model:occurrence#sub-in-root").expect("id");
        let mut root = ProductDefinition::root(root_id, ExternalDocument::default());
        root.occurrences = vec![occ_sub.clone()];

        let app_id = AppearanceId::mint("cadir:model:appearance#bronze").expect("id");
        let bronze = Color::new(0.8, 0.6, 0.2, 1.0).expect("valid color");
        ir.model.appearances.push(Appearance {
            id: app_id.clone(),
            name: Some("Bronze".to_owned()),
            asset_guid: None,
            library_id: None,
            visual_guid: None,
            physical_token: None,
            schema: None,
            category: None,
            base_color: Some(bronze),
            properties: BTreeMap::new(),
            textures: Vec::new(),
        });
        ir.model.appearance_bindings.push(AppearanceBinding {
            id: AppearanceBindingId::mint("cadir:model:appearance-binding#leaf").expect("id"),
            target: InstanceTarget {
                entity: AppearanceTarget::Definition(leaf_id.clone()),
                path: None,
                state: None,
            },
            appearance: app_id,
            precedence: None,
            source_entity_id: None,
            visible: Some(true),
            channels: BTreeMap::new(),
            native_ref: None,
        });

        ir.model.product_definitions = vec![leaf, sub, root];
        ir.model.occurrences = vec![
            Occurrence {
                name: Some("Leaf-1".to_owned()),
                ..Occurrence::new(
                    occ_leaf,
                    leaf_id,
                    Some(Transform::identity().with_translation(
                        FiniteVector3::new(Vector3::new(0.0, 20.0, 0.0)).expect("finite"),
                    )),
                )
            },
            Occurrence {
                name: Some("Sub-1".to_owned()),
                ..Occurrence::new(
                    occ_sub,
                    sub_id,
                    Some(Transform::identity().with_translation(
                        FiniteVector3::new(Vector3::new(15.0, 0.0, 5.0)).expect("finite"),
                    )),
                )
            },
        ];
        ir.finalize();

        let (decoded, write_losses) = encode_and_decode(&ir, version);
        assert!(
            !write_losses
                .iter()
                .any(|loss| loss.code.namespace() == "export"),
            "{version:?}: {write_losses:#?}"
        );
        let rhino = decoded.ir().native.namespace_any("rhino").expect("rhino");
        assert_eq!(rhino.arenas()["product_definitions"].len(), 2);
        assert_eq!(rhino.arenas()["product_occurrences"].len(), 2);
        assert_eq!(rhino.arenas()["materials"].len(), 1);
        assert_eq!(decoded.ir().geometry.bodies.len(), 1);
        assert_eq!(decoded.ir().geometry.bodies[0].color, Some(bronze));
        let first_pt = decoded.ir().geometry.points[0].position().get();
        assert!(first_pt.x >= 14.9 && first_pt.y >= 19.9 && first_pt.z >= 4.9);
    }
}

#[test]
fn suppressed_external_and_cyclic_occurrences_report_omissions() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube");
    clear_face_names(&mut ir);
    let body_id = ir.geometry.bodies[0].id.clone();

    let part_id = ProductDefinitionId::mint("cadir:model:product#part").expect("id");
    let ext_id = ProductDefinitionId::mint("cadir:model:product#external").expect("id");
    let cyc_id = ProductDefinitionId::mint("cadir:model:product#cyclic").expect("id");
    let root_id = ProductDefinitionId::mint("cadir:model:product#root").expect("id");

    let mut part = empty_definition(part_id.clone(), "Part");
    part.bodies = vec![body_id];

    let mut ext = empty_definition(ext_id.clone(), "ExternalPart");
    ext.storage = Storage::External(ExternalDocument::default());

    let occ_cyc = OccurrenceId::mint("cadir:model:occurrence#cyc").expect("id");
    let mut cyc = empty_definition(cyc_id.clone(), "CyclicDef");
    cyc.occurrences = vec![occ_cyc.clone()];

    let occ_sup = OccurrenceId::mint("cadir:model:occurrence#suppressed").expect("id");
    let occ_ext = OccurrenceId::mint("cadir:model:occurrence#external").expect("id");
    let occ_ok = OccurrenceId::mint("cadir:model:occurrence#ok").expect("id");
    let mut root = ProductDefinition::root(root_id, ExternalDocument::default());
    root.occurrences = vec![occ_sup.clone(), occ_ext.clone(), occ_ok.clone()];

    ir.model.product_definitions = vec![part, ext, cyc, root];
    ir.model.occurrences = vec![
        Occurrence {
            suppressed: Some(true),
            ..Occurrence::new(occ_sup, part_id.clone(), None)
        },
        Occurrence::new(occ_ext, ext_id, None),
        Occurrence::new(occ_cyc, cyc_id, None),
        Occurrence {
            name: Some("PlacedPart".to_owned()),
            ..Occurrence::new(occ_ok, part_id, None)
        },
    ];
    ir.finalize();

    let (decoded, losses) = {
        let plan = RhinoCodec
            .plan(
                EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(
                    RhinoArchiveVersion::V8.descriptor().id.as_str(),
                )),
            )
            .expect("plan cyclic/suppressed/external assembly");
        let losses = plan.report().losses.clone();
        let mut bytes = Vec::new();
        plan.write_to(&mut bytes).expect("write 3DM");
        let decoded = RhinoCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode written 3DM");
        let v = cadmpeg_check::validate::validate_neutral(decoded.ir()).expect("validate decoded");
        assert!(v.is_ok(), "{:?}", v.findings);
        (decoded, losses)
    };
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert!(losses
        .iter()
        .any(|l| l.message.contains("suppressed occurrences")));
    assert!(losses
        .iter()
        .any(|l| l.message.contains("external or unrepresentable")));
    assert!(losses
        .iter()
        .any(|l| l.message.contains("definition cycle")));
}

#[test]
fn inactive_prototype_is_not_double_reported_as_unwritable_deactivation() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube");
    clear_face_names(&mut ir);
    let body_id = ir.geometry.bodies[0].id.clone();

    let inactive_id = ProductDefinitionId::mint("cadir:model:product#inactive").expect("id");
    let root_id = ProductDefinitionId::mint("cadir:model:product#root").expect("id");
    let occ_id = OccurrenceId::mint("cadir:model:occurrence#inactive-place").expect("id");

    let mut inactive = empty_definition(inactive_id.clone(), "InactivePart");
    inactive.active = Some(false);
    inactive.bodies = vec![body_id];

    let mut root = ProductDefinition::root(root_id, ExternalDocument::default());
    root.occurrences = vec![occ_id.clone()];

    ir.model.product_definitions = vec![inactive, root];
    ir.model.occurrences = vec![Occurrence::new(occ_id, inactive_id, None)];
    ir.finalize();

    let plan = RhinoCodec
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(
                RhinoArchiveVersion::V8.descriptor().id.as_str(),
            )),
        )
        .expect("plan inactive assembly");
    let losses = &plan.report().losses;
    let omitted = crate::loss::RhinoLossCode::WriterRecordOmitted.kind();
    let unwritable = cadmpeg_ir::codec::write::ListedExportLoss::ValueUnwritable
        .note("rhino", "", ["x"])
        .expect("loss note")
        .code;
    assert!(
        losses.iter().any(|l| l.code == omitted),
        "expected omitted occurrence loss ({omitted:?}): {losses:?}"
    );
    assert!(
        !losses.iter().any(|l| l.code == unwritable),
        "unexpected duplicate unwritable-value loss ({unwritable:?}): {losses:?}"
    );
}

#[test]
fn an_occurrence_placed_after_the_rollback_is_not_written() {
    for built in [false, true] {
        let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube");
        clear_face_names(&mut ir);
        let part_id = ProductDefinitionId::mint("cadir:model:product#part").expect("id");
        let root_id = ProductDefinitionId::mint("cadir:model:product#root").expect("id");
        let mut part = empty_definition(part_id.clone(), "Part");
        part.bodies = vec![ir.geometry.bodies[0].id.clone()];
        let placed = ["first", "second"]
            .map(|key| OccurrenceId::mint(format!("cadir:model:occurrence#{key}")).expect("id"));
        let mut root = ProductDefinition::root(root_id, ExternalDocument::default());
        root.occurrences = placed.to_vec();
        ir.model.product_definitions = vec![part, root];
        ir.model.occurrences = placed
            .iter()
            .map(|id| {
                Occurrence::new(
                    id.clone(),
                    part_id.clone(),
                    Some(cadmpeg_ir::transform::Transform::identity()),
                )
            })
            .collect();
        cadmpeg_test_support::assembly::push_placing_timeline(&mut ir, &placed[1], built);
        ir.finalize();
        let plan = RhinoCodec
            .plan(
                EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(
                    RhinoArchiveVersion::V8.descriptor().id.as_str(),
                )),
            )
            .expect("plan");
        let omitted = plan
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains(placed[1].as_str()));
        assert_eq!(omitted, !built);
        let mut bytes = Vec::new();
        plan.write_to(&mut bytes).expect("write 3DM");
        let decoded = RhinoCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode written 3DM");
        let bodies = decoded.ir().geometry.bodies.len();
        assert_eq!(bodies, 1 + usize::from(built));
    }
}

#[test]
fn materials_pbr_face_channels_and_face_colors_round_trip() {
    let mut base = cadmpeg_ir::examples::unit_cube().expect("unit cube");
    clear_face_names(&mut base);
    let body_id = base.geometry.bodies[0].id.clone();
    let face0_id = base.geometry.faces[0].id.clone();
    let green = Color::new(0.0, 1.0, 0.0, 1.0).expect("green");
    base.geometry.faces[1].color = Some(green);

    let steel_id = AppearanceId::mint("cadir:model:appearance#steel").expect("id");
    let red_id = AppearanceId::mint("cadir:model:appearance#red").expect("id");
    let steel_color = Color::new(0.2, 0.4, 0.8, 0.75).expect("steel color");
    let red_color = Color::new(1.0, 0.0, 0.0, 1.0).expect("red color");

    let mut props = BTreeMap::new();
    props.insert(
        nonblank_literal!("metallic"),
        FiniteReal::new(0.85).expect("finite"),
    );
    props.insert(
        nonblank_literal!("roughness"),
        FiniteReal::new(0.25).expect("finite"),
    );
    props.insert(
        nonblank_literal!("index_of_refraction"),
        FiniteReal::new(1.45).expect("finite"),
    );

    base.model.appearances = vec![
        Appearance {
            id: steel_id.clone(),
            name: Some("AnodizedSteel".to_owned()),
            asset_guid: None,
            library_id: None,
            visual_guid: None,
            physical_token: None,
            schema: None,
            category: None,
            base_color: Some(steel_color),
            properties: props,
            textures: Vec::new(),
        },
        Appearance {
            id: red_id.clone(),
            name: Some("AccentRed".to_owned()),
            asset_guid: None,
            library_id: None,
            visual_guid: None,
            physical_token: None,
            schema: None,
            category: None,
            base_color: Some(red_color),
            properties: BTreeMap::new(),
            textures: Vec::new(),
        },
    ];
    base.model.appearance_bindings = vec![
        AppearanceBinding {
            id: AppearanceBindingId::mint("cadir:model:appearance-binding#body").expect("id"),
            target: InstanceTarget {
                entity: AppearanceTarget::Body(body_id),
                path: None,
                state: None,
            },
            appearance: steel_id,
            precedence: None,
            source_entity_id: None,
            visible: Some(true),
            channels: BTreeMap::new(),
            native_ref: None,
        },
        AppearanceBinding {
            id: AppearanceBindingId::mint("cadir:model:appearance-binding#face0").expect("id"),
            target: InstanceTarget {
                entity: AppearanceTarget::Face(face0_id),
                path: None,
                state: None,
            },
            appearance: red_id,
            precedence: None,
            source_entity_id: None,
            visible: None,
            channels: BTreeMap::new(),
            native_ref: None,
        },
    ];
    base.finalize();

    let (decoded_v8, losses_v8) = encode_and_decode(&base, RhinoArchiveVersion::V8);
    assert!(
        !losses_v8
            .iter()
            .any(|l| l.message.contains("Brep faces without")),
        "V8 writes face colors directly: {losses_v8:#?}"
    );
    let rhino_v8 = decoded_v8
        .ir()
        .native
        .namespace_any("rhino")
        .expect("rhino");
    let mats_v8 = &rhino_v8.arenas()["materials"];
    assert_eq!(mats_v8.len(), 2, "{mats_v8:#?}");
    let steel_mat = mats_v8
        .iter()
        .find(|m| {
            m.field("name")
                .and_then(|v| v.as_str().map(str::to_owned))
                .as_deref()
                == Some("AnodizedSteel")
        })
        .expect("AnodizedSteel material")
        .fields()
        .expect("steel fields");
    let pbr = steel_mat["physically_based"]
        .as_object()
        .expect("PBR fields");
    assert!((pbr["metallic"].as_f64().unwrap() - 0.85).abs() < 1e-6);
    assert!((pbr["roughness"].as_f64().unwrap() - 0.25).abs() < 1e-6);
    assert!((pbr["opacity_ior"].as_f64().unwrap() - 1.45).abs() < 1e-6);

    let pres = &rhino_v8.arenas()["object_presentation"];
    assert_eq!(
        pres[0].fields().unwrap()["material_index"],
        steel_mat["archive_index"]
    );
    assert_eq!(pres[0].fields().unwrap()["material_source"], 1);

    let body_v8 = &decoded_v8.ir().geometry.bodies[0];
    assert!(body_v8.color.is_some());
    assert!((body_v8.color.unwrap().a() - 0.75).abs() < 0.01);

    let faces_v8 = &decoded_v8.ir().geometry.faces;
    assert_eq!(faces_v8.len(), 6);
    assert_eq!(faces_v8[0].color, Some(red_color));
    assert_eq!(faces_v8[1].color, Some(green));
    assert_eq!(faces_v8[2].color, None);
    assert_eq!(faces_v8[5].color, None);

    let (decoded_v5, losses_v5) = encode_and_decode(&base, RhinoArchiveVersion::V5);
    assert!(losses_v5
        .iter()
        .any(|l| l.message.contains("Brep faces without their name or color")));
    let rhino_v5 = decoded_v5
        .ir()
        .native
        .namespace_any("rhino")
        .expect("rhino");
    assert_eq!(rhino_v5.arenas()["materials"].len(), 2);
}

#[test]
fn named_colored_and_vertex_colored_meshes_round_trip() {
    for version in [RhinoArchiveVersion::V8, RhinoArchiveVersion::V5] {
        let mut ir = CadIr::empty();
        let def_id = ProductDefinitionId::mint("cadir:model:product#root").expect("id");
        let root = ProductDefinition::root(def_id.clone(), ExternalDocument::default());
        ir.model.product_definitions.push(root);

        let yellow = Color::new(1.0, 1.0, 0.0, 1.0).expect("yellow");
        let v_colors = vec![
            Color::new(1.0, 0.0, 0.0, 1.0).expect("red"),
            Color::new(0.0, 1.0, 0.0, 1.0).expect("green"),
            Color::new(0.0, 0.0, 1.0, 0.5).expect("blue-half"),
        ];
        let mesh1_id = TessellationId::mint("cadir:model:tessellation#rotor").expect("id");
        let mesh1 = Tessellation::new(
            mesh1_id.clone(),
            TessellationMesh::List {
                vertices: vec![
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(4.0, 0.0, 0.0),
                    Point3::new(0.0, 4.0, 0.0),
                ],
                triangles: vec![[0, 1, 2]],
            },
            Vec::new(),
        )
        .expect("mesh")
        .with_of(Meshed::Definition {
            definition: def_id.clone(),
            name: Some(NonBlankString::new("MotorHousing".to_owned()).expect("non-blank")),
            color: Some(yellow),
            visible: Some(true),
        })
        .with_colors(Some(MeshColors {
            values: v_colors,
            ..MeshColors::new(ColorAddressing::Vertex)
        }))
        .expect("vertex colors match vertex count");

        let cover_id = TessellationId::mint("cadir:model:tessellation#cover").expect("id");
        let mesh2 = Tessellation::new(
            cover_id.clone(),
            TessellationMesh::List {
                vertices: vec![
                    Point3::new(0.0, 0.0, 1.0),
                    Point3::new(2.0, 0.0, 1.0),
                    Point3::new(0.0, 2.0, 1.0),
                ],
                triangles: vec![[0, 1, 2]],
            },
            Vec::new(),
        )
        .expect("mesh")
        .with_of(Meshed::Definition {
            definition: def_id,
            name: Some(NonBlankString::new("Cover".to_owned()).expect("non-blank")),
            color: None,
            visible: Some(false),
        });

        let mat_id = AppearanceId::mint("cadir:model:appearance#cover-coat").expect("id");
        let cyan = Color::new(0.0, 1.0, 1.0, 1.0).expect("cyan");
        ir.model.appearances.push(Appearance {
            id: mat_id.clone(),
            name: Some("CoverCoat".to_owned()),
            asset_guid: None,
            library_id: None,
            visual_guid: None,
            physical_token: None,
            schema: None,
            category: None,
            base_color: Some(cyan),
            properties: BTreeMap::new(),
            textures: Vec::new(),
        });
        ir.model.appearance_bindings.push(AppearanceBinding {
            id: AppearanceBindingId::mint("cadir:model:appearance-binding#cover").expect("id"),
            target: InstanceTarget {
                entity: AppearanceTarget::Tessellation(cover_id),
                path: None,
                state: None,
            },
            appearance: mat_id,
            precedence: None,
            source_entity_id: None,
            visible: None,
            channels: BTreeMap::new(),
            native_ref: None,
        });

        ir.model.tessellations = vec![mesh1, mesh2];
        ir.finalize();

        let (decoded, write_losses) = encode_and_decode(&ir, version);
        assert!(
            !write_losses
                .iter()
                .any(|l| l.message.contains("without its colors")),
            "{version:?}: {write_losses:#?}"
        );
        assert_eq!(decoded.ir().model.tessellations.len(), 2);

        let rotor = decoded
            .ir()
            .model
            .tessellations
            .iter()
            .find(|t| matches!(&t.of, Meshed::Definition { name: Some(n), .. } if n.as_str() == "MotorHousing"))
            .expect("MotorHousing decoded");
        match &rotor.of {
            Meshed::Definition { color, visible, .. } => {
                assert_eq!(*color, Some(yellow));
                assert_eq!(*visible, Some(true));
            }
            other => panic!("unexpected mesh owner: {other:?}"),
        }
        let color_chan = rotor
            .channels()
            .iter()
            .find(|c| c.kind() == "rhino:color")
            .expect("rhino:color channel decoded");
        assert_eq!(
            color_chan.data(),
            &[255, 0, 0, 0, 0, 255, 0, 0, 0, 0, 255, 128]
        );

        let cover = decoded
            .ir()
            .model
            .tessellations
            .iter()
            .find(|t| matches!(&t.of, Meshed::Definition { name: Some(n), .. } if n.as_str() == "Cover"))
            .expect("Cover decoded");
        match &cover.of {
            Meshed::Definition { color, visible, .. } => {
                assert_eq!(*color, Some(cyan));
                assert_eq!(*visible, Some(false));
            }
            other => panic!("unexpected mesh owner: {other:?}"),
        }
    }
}

#[test]
fn non_vertex_mesh_colors_report_writer_mesh_data_omitted() {
    let mut ir = CadIr::empty();
    ir.model.product_definitions.push(ProductDefinition::root(
        ProductDefinitionId::mint("cadir:model:product#root").expect("id"),
        ExternalDocument::default(),
    ));
    let mesh = Tessellation::new(
        TessellationId::mint("cadir:model:tessellation#corner-colors").expect("id"),
        TessellationMesh::List {
            vertices: vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
            ],
            triangles: vec![[0, 1, 2]],
        },
        Vec::new(),
    )
    .expect("mesh")
    .with_colors(Some(MeshColors {
        values: vec![Color::new(1.0, 0.0, 0.0, 1.0).expect("red"); 3],
        ..MeshColors::new(ColorAddressing::Corner)
    }))
    .expect("corner colors match triangle corners");
    ir.model.tessellations.push(mesh);
    ir.finalize();

    let (_, losses) = encode_and_decode(&ir, RhinoArchiveVersion::V8);
    assert!(losses
        .iter()
        .any(|l| l.message.contains("without its colors")));
}

#[test]
fn appearance_binding_edges_and_conflicts_report_losses() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube");
    clear_face_names(&mut ir);
    let body_id = ir.geometry.bodies[0].id.clone();

    let app_a = AppearanceId::mint("cadir:model:appearance#a").expect("id");
    let app_b = AppearanceId::mint("cadir:model:appearance#b").expect("id");
    ir.model.appearances = vec![
        Appearance {
            id: app_a.clone(),
            name: Some("MatA".to_owned()),
            asset_guid: None,
            library_id: None,
            visual_guid: None,
            physical_token: None,
            schema: None,
            category: None,
            base_color: Some(Color::new(1.0, 0.0, 0.0, 1.0).expect("red")),
            properties: BTreeMap::new(),
            textures: Vec::new(),
        },
        Appearance {
            id: app_b.clone(),
            name: Some("MatB".to_owned()),
            asset_guid: None,
            library_id: None,
            visual_guid: None,
            physical_token: None,
            schema: None,
            category: None,
            base_color: Some(Color::new(0.0, 0.0, 1.0, 1.0).expect("blue")),
            properties: BTreeMap::new(),
            textures: Vec::new(),
        },
    ];
    let missing_body = cadmpeg_ir::ids::BodyId::mint("cadir:model:body#never-written").expect("id");
    ir.model.appearance_bindings = vec![
        AppearanceBinding {
            id: AppearanceBindingId::mint("cadir:model:appearance-binding#first").expect("id"),
            target: InstanceTarget {
                entity: AppearanceTarget::Body(body_id.clone()),
                path: None,
                state: None,
            },
            appearance: app_a.clone(),
            precedence: None,
            source_entity_id: None,
            visible: None,
            channels: BTreeMap::new(),
            native_ref: None,
        },
        AppearanceBinding {
            id: AppearanceBindingId::mint("cadir:model:appearance-binding#conflict").expect("id"),
            target: InstanceTarget {
                entity: AppearanceTarget::Body(body_id),
                path: None,
                state: None,
            },
            appearance: app_b,
            precedence: None,
            source_entity_id: None,
            visible: None,
            channels: BTreeMap::new(),
            native_ref: None,
        },
        AppearanceBinding {
            id: AppearanceBindingId::mint("cadir:model:appearance-binding#unwritten").expect("id"),
            target: InstanceTarget {
                entity: AppearanceTarget::Body(missing_body),
                path: None,
                state: None,
            },
            appearance: app_a,
            precedence: None,
            source_entity_id: None,
            visible: None,
            channels: BTreeMap::new(),
            native_ref: None,
        },
    ];
    ir.finalize();

    let plan = RhinoCodec
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(
                RhinoArchiveVersion::V8.descriptor().id.as_str(),
            )),
        )
        .expect("plan defensive binding losses");
    let losses = plan.report().losses.clone();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).expect("write 3DM");
    let decoded = RhinoCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode 3DM");
    assert!(decoded.ir().geometry.bodies[0].color.is_some());
    assert!(losses
        .iter()
        .any(|l| l.message.contains("conflicting appearance bindings")));
    assert!(losses
        .iter()
        .any(|l| l.message.contains("target entities that were not written")));
}

#[test]
fn transparent_white_face_color_reports_unset_collision() {
    let mut ir = super::right_triangle_sheet();
    ir.geometry.faces[0].color = Some(Color::new(1.0, 1.0, 1.0, 0.0).expect("transparent white"));
    ir.finalize();
    let (report, decoded) = super::write_and_decode(&ir, RhinoArchiveVersion::V8);
    assert!(decoded.ir().geometry.faces[0].color.is_none());
    assert!(
        report.losses.iter().any(|loss| {
            loss.code == crate::loss::RhinoLossCode::WriterValueOmitted.kind()
                && loss.message.contains(ir.geometry.faces[0].id.as_str())
        }),
        "expected loss for transparent white face color collision with ON_UNSET_COLOR, got {:?}",
        report.losses
    );
}

#[test]
fn occurrence_placing_root_definition_is_not_called_external() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube");
    clear_face_names(&mut ir);
    let root_id = ProductDefinitionId::mint("cadir:model:product#root").expect("id");
    let occ_id = OccurrenceId::mint("cadir:model:occurrence#self").expect("id");
    let mut root = ProductDefinition::root(root_id.clone(), ExternalDocument::default());
    root.bodies = vec![ir.geometry.bodies[0].id.clone()];
    root.occurrences = vec![occ_id.clone()];
    ir.model.product_definitions = vec![root];
    ir.model.occurrences = vec![Occurrence::new(occ_id.clone(), root_id, None)];
    ir.finalize();
    let plan = RhinoCodec
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(
                RhinoArchiveVersion::V8.descriptor().id.as_str(),
            )),
        )
        .expect("plan");
    let losses = &plan.report().losses;
    assert!(
        losses.iter().any(|l| l.message.contains(occ_id.as_str())),
        "expected omission loss for occurrence, got {losses:?}"
    );
    assert!(
        !losses
            .iter()
            .any(|l| l.message.contains("external or unrepresentable")),
        "root definition must not be called external: {losses:?}"
    );
}

#[test]
fn root_definition_reports_omitted_name_and_description() {
    // Different body name: root name is genuinely omitted; description goes to document notes.
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube");
    clear_face_names(&mut ir);
    let root_id = ProductDefinitionId::mint("cadir:model:product#root").expect("id");
    let mut root = ProductDefinition::root(root_id.clone(), ExternalDocument::default());
    root.source_name = Some("Widget".to_owned());
    root.description = Some("Main assembly".to_owned());
    root.bodies = vec![ir.geometry.bodies[0].id.clone()];
    ir.model.product_definitions = vec![root];
    ir.finalize();
    let (decoded, losses) = encode_and_decode(&ir, RhinoArchiveVersion::V8);
    assert!(
        losses.iter().any(|l| l.message.contains("omits its name")),
        "expected omitted root name loss when body has different name, got {losses:?}"
    );
    assert!(
        !losses
            .iter()
            .any(|l| l.message.contains("omits its description")),
        "root description must be written to document notes: {losses:?}"
    );
    let ns = decoded
        .ir()
        .native
        .namespace_any("rhino")
        .expect("rhino namespace");
    let notes = &ns.arenas()["document_notes"];
    assert_eq!(notes.len(), 1);
    assert_eq!(
        notes[0]
            .fields()
            .expect("notes fields")
            .get("text")
            .and_then(|v| v.as_str()),
        Some("Main assembly")
    );

    // Unnamed single body receives root name: no omitted name or description loss.
    let mut unnamed = cadmpeg_ir::examples::unit_cube().expect("unit cube");
    clear_face_names(&mut unnamed);
    unnamed.geometry.bodies[0].name = None;
    let mut root = ProductDefinition::root(root_id.clone(), ExternalDocument::default());
    root.source_name = Some("Widget".to_owned());
    root.description = Some("Main assembly".to_owned());
    root.bodies = vec![unnamed.geometry.bodies[0].id.clone()];
    unnamed.model.product_definitions = vec![root];
    unnamed.finalize();
    let (decoded, losses) = encode_and_decode(&unnamed, RhinoArchiveVersion::V8);
    assert!(
        !losses
            .iter()
            .any(|l| l.message.contains("omits its name")
                || l.message.contains("omits its description")),
        "single unnamed body and document notes should carry root name and description: {losses:?}"
    );
    assert_eq!(
        decoded.ir().geometry.bodies[0].name.as_deref(),
        Some("Widget")
    );

    // Body already sharing the root name: no omitted name loss.
    let mut same = cadmpeg_ir::examples::unit_cube().expect("unit cube");
    clear_face_names(&mut same);
    let body_name = same.geometry.bodies[0].name.clone();
    let mut root = ProductDefinition::root(root_id, ExternalDocument::default());
    root.source_name = body_name;
    root.bodies = vec![same.geometry.bodies[0].id.clone()];
    same.model.product_definitions = vec![root];
    same.finalize();
    let (_, losses) = encode_and_decode(&same, RhinoArchiveVersion::V8);
    assert!(
        !losses.iter().any(|l| l.message.contains("omits its name")),
        "matching body name must suppress omitted root name loss: {losses:?}"
    );
}

#[test]
fn refused_mesh_does_not_charge_normal_precision_loss() {
    let mut ir = CadIr::empty();
    let mesh = Tessellation::new(
        TessellationId::mint("cadir:model:tessellation#empty").expect("id"),
        cadmpeg_ir::tessellation::TessellationMesh::from_list_lanes(
            vec![Point3::new(1.0e40, 0.0, 0.0)],
            Vec::new(),
            Some(vec![cadmpeg_ir::math::Vector3::new(0.1, 0.2, 0.3)]),
        )
        .expect("mesh exceeding f32 range with non-f32 normal"),
        Vec::new(),
    )
    .expect("tessellation");
    ir.model.tessellations.push(mesh);
    ir.finalize();
    let plan = RhinoCodec
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(
                RhinoArchiveVersion::V8.descriptor().id.as_str(),
            )),
        )
        .expect("plan");
    assert!(
        !plan
            .report()
            .losses
            .iter()
            .any(|l| l.code == crate::loss::RhinoLossCode::MeshNormalPrecisionReduced.kind()),
        "refused empty mesh must not charge MeshNormalPrecisionReduced: {:?}",
        plan.report().losses
    );
}

#[test]
fn precedence_library_id_and_unplaced_occurrence_charge_accurate_losses() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube");
    clear_face_names(&mut ir);
    let body_id = ir.geometry.bodies[0].id.clone();

    let app_id = AppearanceId::mint("cadir:model:appearance#meta").expect("id");
    ir.model.appearances.push(Appearance {
        base_color: Some(Color::new(0.2, 0.4, 0.6, 1.0).expect("color")),
        library_id: Some("lib".to_owned()),
        ..Appearance::new(app_id.clone())
    });
    let binding_id = AppearanceBindingId::mint("cadir:model:binding#prec").expect("id");
    ir.model.appearance_bindings.push(AppearanceBinding {
        precedence: Some(AppearancePrecedence::Outer),
        ..AppearanceBinding::new(
            binding_id.clone(),
            AppearanceTarget::Body(body_id.clone()),
            app_id,
        )
    });

    let part_id = ProductDefinitionId::mint("cadir:model:product#part").expect("id");
    let mut part = empty_definition(part_id.clone(), "Part");
    part.bodies = vec![body_id];
    let root_id = ProductDefinitionId::mint("cadir:model:product#root").expect("id");
    let occ_id = OccurrenceId::mint("cadir:model:occurrence#unplaced").expect("id");
    let mut root = ProductDefinition::root(root_id, ExternalDocument::default());
    root.occurrences = vec![occ_id.clone()];
    ir.model.product_definitions = vec![part, root];
    ir.model.occurrences = vec![Occurrence::new(occ_id.clone(), part_id, None)];
    ir.finalize();

    let plan = RhinoCodec
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(
                RhinoArchiveVersion::V8.descriptor().id.as_str(),
            )),
        )
        .expect("plan");
    let losses = &plan.report().losses;
    assert!(
        losses.iter().any(|l| {
            l.code == crate::loss::RhinoLossCode::WriterValueOmitted.kind()
                && l.message.contains("library_id")
        }),
        "library_id must charge WriterValueOmitted: {losses:?}"
    );
    assert!(
        losses.iter().any(|l| {
            l.code == crate::loss::RhinoLossCode::WriterValueOmitted.kind()
                && l.message.contains(binding_id.as_str())
                && l.message.contains("precedence")
        }),
        "binding precedence must charge WriterValueOmitted: {losses:?}"
    );
    assert!(
        !losses.iter().any(|l| {
            l.code == crate::loss::RhinoLossCode::WriterRecordOmitted.kind()
                && l.message.contains(binding_id.as_str())
        }),
        "applied binding with precedence must not charge WriterRecordOmitted: {losses:?}"
    );
    assert!(
        losses.iter().any(|l| l.message.contains(occ_id.as_str())),
        "unplaced occurrence must charge loss naming its id: {losses:?}"
    );
}

fn key_definition(key: &str) -> ProductDefinitionId {
    ProductDefinitionId::mint(format!("cadir:model:product#{key}")).expect("id")
}

fn key_occurrence(key: &str) -> OccurrenceId {
    OccurrenceId::mint(format!("cadir:model:occurrence#{key}")).expect("id")
}

fn moved(x: f64, y: f64, z: f64) -> Transform {
    Transform::identity()
        .with_translation(FiniteVector3::new(Vector3::new(x, y, z)).expect("finite"))
}

/// A `unit` that `root` places at `uses` and that places the `part` holding the
/// cube, with `change` stated by the use `high` on that inner occurrence.
fn placed_unit(uses: &[&str], change: &NestedOverride) -> CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube");
    clear_face_names(&mut ir);
    let mut part = empty_definition(key_definition("part"), "Part");
    part.bodies = vec![ir.geometry.bodies[0].id.clone()];
    let mut unit = empty_definition(key_definition("unit"), "Unit");
    unit.occurrences = vec![key_occurrence("cube")];
    let mut root = ProductDefinition::root(key_definition("root"), ExternalDocument::default());
    root.occurrences = uses.iter().map(|key| key_occurrence(key)).collect();
    ir.model.product_definitions = vec![part, unit, root];
    ir.model.occurrences = vec![Occurrence::new(
        key_occurrence("cube"),
        key_definition("part"),
        Some(moved(1.0, 2.0, 3.0)),
    )];
    for &key in uses {
        let at = if key == "low" {
            moved(0.0, 100.0, 0.0)
        } else {
            moved(0.0, 0.0, 200.0)
        };
        let mut occurrence = Occurrence::new(key_occurrence(key), key_definition("unit"), Some(at));
        if key == "high" {
            occurrence.overrides.push(NestedOverride {
                path: OccurrencePath(vec![PathStep::new(StepRef::Occurrence(key_occurrence(
                    "cube",
                )))]),
                ..change.clone()
            });
        }
        ir.model.occurrences.push(occurrence);
    }
    ir.finalize();
    ir
}

fn moved_cube() -> NestedOverride {
    NestedOverride {
        transform: Some(moved(-30.0, 0.0, 0.0)),
        ..NestedOverride::new(OccurrencePath(Vec::new()))
    }
}

fn corners(ir: &CadIr) -> Vec<[f64; 3]> {
    let mut corners = cadmpeg_measure::body_boxes(ir)
        .expect("boxes")
        .iter()
        .map(|row| {
            let min = row.bbox().measured().expect("measured").value().min.get();
            [min.x, min.y, min.z].map(f64::round)
        })
        .collect::<Vec<_>>();
    corners.sort_by(|a, b| a.partial_cmp(b).expect("finite corners"));
    corners
}

fn assert_expansion_is_valid(ir: &CadIr) {
    let expanded = cadmpeg_ir::queries::instances::without_nested_overrides(ir).expect("expanded");
    let report = cadmpeg_check::validate::validate_neutral(&expanded).expect("validate");
    assert!(report.is_ok(), "{:?}", report.findings);
}

/// The colour of each occurrence that places a definition holding no
/// occurrence, once the nested overrides are expanded.
fn inner_colors(ir: &CadIr) -> Vec<Option<Color>> {
    let expanded = cadmpeg_ir::queries::instances::without_nested_overrides(ir).expect("expanded");
    let display = cadmpeg_ir::display::DisplayIndex::of(&expanded);
    expanded
        .model
        .occurrences
        .iter()
        .filter(|occurrence| {
            expanded.model.product_definitions.iter().any(|definition| {
                definition.id == occurrence.prototype && definition.occurrences.is_empty()
            })
        })
        .map(|occurrence| display.color(&occurrence.id))
        .collect()
}

/// The colour of each decoded body and whether it is shown, the hidden ones
/// first. The decoder places one body for each use of a part.
fn body_looks(ir: &CadIr) -> Vec<(Option<Color>, bool)> {
    let display = cadmpeg_ir::display::DisplayIndex::of(ir);
    let mut looks = ir
        .geometry
        .bodies
        .iter()
        .map(|body| {
            let shown = body.visible != Some(false) && display.is_shown(&body.id);
            (display.color(&body.id), shown)
        })
        .collect::<Vec<_>>();
    looks.sort_by_key(|(_, shown)| *shown);
    looks
}

fn assert_no_record_omitted(losses: &[cadmpeg_ir::report::loss::LossNote]) {
    let omitted = losses
        .iter()
        .filter(|loss| loss.code.local_code() == "writer.record-omitted")
        .collect::<Vec<_>>();
    assert!(omitted.is_empty(), "{omitted:?}");
}

#[test]
fn a_nested_override_moves_the_part_in_one_use_of_a_subassembly() {
    let ir = placed_unit(&["low", "high"], &moved_cube());
    assert_expansion_is_valid(&ir);

    let (decoded, _) = encode_and_decode(&ir, RhinoArchiveVersion::V8);

    assert_eq!(
        corners(decoded.ir()),
        [[-30.0, 0.0, 200.0], [1.0, 102.0, 3.0]]
    );
}

#[test]
fn a_subassembly_used_once_with_a_moved_part_omits_no_record() {
    let ir = placed_unit(&["high"], &moved_cube());

    let (decoded, losses) = encode_and_decode(&ir, RhinoArchiveVersion::V8);

    assert_eq!(corners(decoded.ir()), [[-30.0, 0.0, 200.0]]);
    assert_no_record_omitted(&losses);
}

#[test]
fn a_use_that_only_hides_a_part_is_written_with_the_part_hidden() {
    let ir = placed_unit(
        &["low", "high"],
        &NestedOverride {
            visible: Some(false),
            ..NestedOverride::new(OccurrencePath(Vec::new()))
        },
    );
    assert_expansion_is_valid(&ir);

    let (decoded, _) = encode_and_decode(&ir, RhinoArchiveVersion::V8);

    let shown = body_looks(decoded.ir())
        .into_iter()
        .map(|(_, shown)| shown)
        .collect::<Vec<_>>();
    assert_eq!(shown, [false, true]);
}

#[test]
fn a_colour_of_an_inner_occurrence_holds_on_each_of_its_copies() {
    let color = Color::from_rgba8(10, 20, 30, 255);
    for uses in [&["low", "high"][..], &["high"]] {
        let mut ir = placed_unit(uses, &moved_cube());
        let appearance = AppearanceId::mint("cadir:model:appearance#inner").expect("id");
        ir.model.appearances.push(Appearance {
            base_color: Some(color),
            ..Appearance::new(appearance.clone())
        });
        ir.model.appearance_bindings.push(AppearanceBinding {
            precedence: Some(AppearancePrecedence::Outer),
            ..AppearanceBinding::new(
                AppearanceBindingId::mint("cadir:model:binding#inner").expect("id"),
                AppearanceTarget::Occurrence(key_occurrence("cube")),
                appearance,
            )
        });
        ir.finalize();
        assert_expansion_is_valid(&ir);

        assert_eq!(inner_colors(&ir), vec![Some(color); uses.len()]);
    }
}

#[test]
fn a_moved_part_leaves_the_bodies_of_the_subassembly_in_one_definition() {
    let color = Color::from_rgba8(10, 20, 30, 255);
    let mut ir = placed_unit(&["low", "high"], &moved_cube());
    // The unit holds a cylinder of its own, and the colour of the unit.
    let pin = cadmpeg_test_support::solids::solid_cylinder().geometry;
    let own = pin.bodies[0].id.clone();
    macro_rules! extend {
        ($($arena:ident),*) => {$(ir.geometry.$arena.extend(pin.$arena);)*};
    }
    extend!(
        bodies, regions, shells, faces, loops, coedges, edges, vertices, points, curves, surfaces
    );
    clear_face_names(&mut ir);
    (ir.model.product_definitions.iter_mut())
        .find(|definition| definition.id == key_definition("unit"))
        .expect("unit")
        .bodies = vec![own];
    let appearance = AppearanceId::mint("cadir:model:appearance#unit").expect("id");
    ir.model.appearances.push(Appearance {
        base_color: Some(color),
        ..Appearance::new(appearance.clone())
    });
    ir.model.appearance_bindings.push(AppearanceBinding {
        precedence: Some(AppearancePrecedence::Outer),
        ..AppearanceBinding::new(
            AppearanceBindingId::mint("cadir:model:binding#unit").expect("id"),
            AppearanceTarget::Definition(key_definition("unit")),
            appearance,
        )
    });
    ir.finalize();
    assert_expansion_is_valid(&ir);
    let expanded = cadmpeg_ir::queries::instances::without_nested_overrides(&ir).expect("expanded");
    assert_eq!(expanded.geometry.bodies.len(), ir.geometry.bodies.len());

    let (decoded, losses) = encode_and_decode(&ir, RhinoArchiveVersion::V8);

    assert_no_record_omitted(&losses);
    // Each use of the unit shows its cylinder and its cube.
    assert_eq!(
        corners(decoded.ir()),
        [
            [-30.0, 0.0, 200.0],
            [-10.0, -10.0, 200.0],
            [-10.0, 90.0, 0.0],
            [1.0, 102.0, 3.0]
        ]
    );
    let display = cadmpeg_ir::display::DisplayIndex::of(decoded.ir());
    let coloured = decoded
        .ir()
        .geometry
        .bodies
        .iter()
        .filter(|body| display.color(&body.id) == Some(color))
        .count();
    assert_eq!(coloured, 2);
}

#[test]
fn a_selected_representation_of_a_nested_instance_keeps_its_loss() {
    let ir = placed_unit(&["low", "high"], &moved_cube());
    let mut stated = ir.clone();
    let high = (stated.model.occurrences.iter_mut())
        .find(|occurrence| occurrence.id == key_occurrence("high"))
        .expect("high");
    high.overrides[0].representation =
        Some(cadmpeg_ir::design::nested_override::RepresentationRef::Full);

    let (_, losses) = encode_and_decode(&stated, RhinoArchiveVersion::V8);

    assert!(losses.iter().any(|loss| {
        loss.code.local_code() == "writer.value-omitted" && loss.message.contains("#high")
    }));
}

#[test]
fn a_kept_representation_of_a_moved_part_names_the_copy_of_that_part() {
    let mut ir = placed_unit(&["low", "high"], &moved_cube());
    (ir.model.occurrences.iter_mut())
        .find(|occurrence| occurrence.id == key_occurrence("high"))
        .expect("high")
        .overrides[0]
        .representation = Some(cadmpeg_ir::design::nested_override::RepresentationRef::Full);
    assert_expansion_is_valid(&ir);
}

#[test]
fn a_binding_with_a_path_into_a_moved_part_names_the_copy_of_that_part() {
    let mut ir = placed_unit(&["low", "high"], &moved_cube());
    let appearance = AppearanceId::mint("cadir:model:appearance#placed").expect("id");
    ir.model
        .appearances
        .push(Appearance::new(appearance.clone()));
    let mut binding = AppearanceBinding::new(
        AppearanceBindingId::mint("cadir:model:binding#placed").expect("id"),
        AppearanceTarget::Body(ir.geometry.bodies[0].id.clone()),
        appearance,
    );
    binding.target.path = Some(OccurrencePath(
        ["high", "cube"]
            .map(|key| PathStep::new(StepRef::Occurrence(key_occurrence(key))))
            .to_vec(),
    ));
    ir.model.appearance_bindings.push(binding);
    ir.finalize();

    let expanded = cadmpeg_ir::queries::instances::without_nested_overrides(&ir).expect("expanded");

    let path = expanded.model.appearance_bindings[0]
        .target
        .path
        .as_ref()
        .expect("path");
    let mut definition = key_definition("root");
    for step in &path.0 {
        let id = step.occurrence.occurrence_id().expect("occurrence");
        let holder = (expanded.model.product_definitions.iter())
            .find(|candidate| candidate.id == definition)
            .expect("definition");
        assert!(holder.occurrences.contains(id), "{path:?}");
        definition = (expanded.model.occurrences.iter())
            .find(|occurrence| occurrence.id == *id)
            .expect("occurrence")
            .prototype
            .clone();
    }
    assert_eq!(definition, key_definition("part"));
}
