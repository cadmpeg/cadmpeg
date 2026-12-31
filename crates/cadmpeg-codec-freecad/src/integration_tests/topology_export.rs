// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::display::DisplayIndex;
use std::io::Cursor;

use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{Codec, DecodeOptions};
use cadmpeg_test_support::appearance::bind_color;

use crate::FcstdCodec;

#[test]
fn topology_export_round_trips_two_bodies_assembly_and_colors() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    ir.model.product_definitions.clear();
    let cylinder = cadmpeg_test_support::solids::solid_cylinder();
    ir.geometry.bodies.extend(cylinder.geometry.bodies);
    ir.geometry.regions.extend(cylinder.geometry.regions);
    ir.geometry.shells.extend(cylinder.geometry.shells);
    ir.geometry.faces.extend(cylinder.geometry.faces);
    ir.geometry.loops.extend(cylinder.geometry.loops);
    ir.geometry.coedges.extend(cylinder.geometry.coedges);
    ir.geometry.edges.extend(cylinder.geometry.edges);
    ir.geometry.vertices.extend(cylinder.geometry.vertices);
    ir.geometry.points.extend(cylinder.geometry.points);
    ir.geometry.curves.extend(cylinder.geometry.curves);
    ir.geometry.surfaces.extend(cylinder.geometry.surfaces);
    let colors = [
        Color::new(1.0, 0.0, 0.0, 1.0).unwrap(),
        Color::new(0.0, 0.0, 1.0, 0.5).unwrap(),
    ];
    for (index, body) in ir.geometry.bodies.iter_mut().enumerate() {
        body.name = Some(format!("Body{index}"));
        body.color = Some(colors[index]);
    }
    let body_transform = Transform::affine([
        [1.0, 0.0, 0.0, 4.0],
        [0.0, 1.0, 0.0, 5.0],
        [0.0, 0.0, 1.0, 6.0],
    ])
    .unwrap();
    ir.geometry.bodies[1].transform = Some(body_transform);
    let prototype_id =
        ProductDefinitionId::mint("test:model:product_definition#prototype").unwrap();
    let mut prototype = ProductDefinition::new(prototype_id.clone(), Storage::Embedded);
    prototype.bodies = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect();
    let occurrence_id = OccurrenceId::mint("test:model:occurrence#instance").unwrap();
    let transform = Transform::affine([
        [0.0, -1.0, 0.0, 25.0],
        [1.0, 0.0, 0.0, 12.0],
        [0.0, 0.0, 1.0, 3.0],
    ])
    .unwrap();
    let mut occurrence = Occurrence::new(occurrence_id.clone(), prototype_id, Some(transform));
    occurrence.name = Some("Instance".to_owned());
    let mut assembly = ProductDefinition::new(
        ProductDefinitionId::mint("test:model:product_definition#assembly").unwrap(),
        Storage::Embedded,
    );
    assembly.occurrences.push(occurrence_id);
    ir.model.product_definitions.extend([prototype, assembly]);
    ir.model.occurrences.push(occurrence);
    assert!(ir.native.namespace_any("fcstd").is_none());
    let mut bytes = Vec::new();
    FcstdCodec
        .plan(EncodeInput::new(&ir, None))
        .unwrap()
        .write_to(&mut bytes)
        .unwrap();
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    assert_eq!(decoded.ir().geometry.bodies.len(), 2);
    assert_eq!(decoded.ir().geometry.faces.len(), 9);
    let display = DisplayIndex::of(decoded.ir());
    let placed_body = decoded
        .ir()
        .geometry
        .bodies
        .iter()
        .find(|body| {
            display
                .color(&body.id)
                .is_some_and(|color| color.b.get() == 1.0)
        })
        .unwrap();
    assert!(placed_body.transform.is_none());
    let placed_definition = decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.bodies.contains(&placed_body.id))
        .unwrap();
    let placed_occurrence = decoded
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.prototype == placed_definition.id)
        .unwrap();
    for (actual, expected) in placed_occurrence
        .transform
        .unwrap()
        .affine_rows()
        .into_iter()
        .flatten()
        .zip(body_transform.affine_rows().into_iter().flatten())
    {
        assert!((actual - expected).abs() < 1.0e-12);
    }
    for expected in &colors {
        let body = decoded
            .ir()
            .geometry
            .bodies
            .iter()
            .find(|body| {
                display
                    .color(&body.id)
                    .is_some_and(|color| color.r == expected.r && color.b == expected.b)
            })
            .unwrap();
        let actual = display.color(&body.id).unwrap();
        for (actual, expected) in [
            actual.r.get(),
            actual.g.get(),
            actual.b.get(),
            actual.a.get(),
        ]
        .into_iter()
        .zip([
            expected.r.get(),
            expected.g.get(),
            expected.b.get(),
            expected.a.get(),
        ]) {
            assert!((actual - expected).abs() < 1.0e-6);
        }
    }
    let instance = decoded
        .ir()
        .model
        .occurrences
        .iter()
        .find(|item| item.id.as_str() == "fcstd:model:occurrence#Product0:container")
        .expect("the written App::Part of the prototype");
    for (actual, expected) in instance
        .transform
        .unwrap()
        .affine_rows()
        .into_iter()
        .flatten()
        .zip(transform.affine_rows().into_iter().flatten())
    {
        assert!((actual - expected).abs() < 1.0e-12);
    }
    let prototype = decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.id == instance.prototype)
        .unwrap();
    assert_eq!(prototype.occurrences.len(), 2);
    let body_count: usize = prototype
        .occurrences
        .iter()
        .map(|id| {
            let occurrence = decoded
                .ir()
                .model
                .occurrences
                .iter()
                .find(|item| item.id == *id)
                .unwrap();
            decoded
                .ir()
                .model
                .product_definitions
                .iter()
                .find(|item| item.id == occurrence.prototype)
                .unwrap()
                .bodies
                .len()
        })
        .sum();
    assert_eq!(body_count, 2);
}

#[test]
fn an_occurrence_that_mirrors_is_left_out_of_the_export_with_a_loss() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    ir.model.product_definitions.clear();
    let part_id = ProductDefinitionId::mint("test:model:product_definition#part").unwrap();
    let mut part = ProductDefinition::new(part_id.clone(), Storage::Embedded);
    part.bodies = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect();
    let mut assembly = ProductDefinition::new(
        ProductDefinitionId::mint("test:model:product_definition#assembly").unwrap(),
        Storage::Embedded,
    );
    for (key, x) in [("mirrored", -1.0), ("plain", 1.0)] {
        let id = OccurrenceId::mint(format!("test:model:occurrence#{key}")).unwrap();
        let transform = Transform::affine([
            [x, 0.0, 0.0, 25.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ]);
        ir.model
            .occurrences
            .push(Occurrence::new(id.clone(), part_id.clone(), transform));
        assembly.occurrences.push(id);
    }
    ir.model.product_definitions.extend([part, assembly]);
    let plan = FcstdCodec.plan(EncodeInput::new(&ir, None)).unwrap();
    let mut bytes = Vec::new();
    let report = plan.write_to(&mut bytes).unwrap();
    let omitted =
        cadmpeg_test_support::losses::charged_local(&report.losses, "writer.record-omitted");
    let omits = |id: &str| {
        omitted
            .iter()
            .any(|note| note.contains(id) && note.contains("mirrors"))
    };
    assert!(omits("test:model:occurrence#mirrored"));
    assert!(!omits("test:model:occurrence#plain"));

    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let placed = decoded
        .ir()
        .model
        .occurrences
        .iter()
        .filter(|occurrence| occurrence.prototype.as_str().contains("#Product0:"))
        .map(|occurrence| occurrence.transform)
        .collect::<Vec<_>>();
    assert_eq!(
        placed,
        [Some(cadmpeg_test_support::assembly::translation(
            25.0, 0.0, 0.0
        ))]
    );
}

#[test]
fn topology_export_reports_unwritten_arenas_and_geometry() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let curve = ir.geometry.edges[0].curve().cloned();
    ir.geometry.edges[0].carrier = cadmpeg_ir::topology::EdgeCarrier::unbounded(curve);
    let appearance_id =
        cadmpeg_ir::ids::AppearanceId::mint("test:model:appearance#material").unwrap();
    ir.model
        .appearances
        .push(cadmpeg_ir::appearance::Appearance {
            id: appearance_id.clone(),
            name: Some("Material".to_owned()),
            asset_guid: None,
            library_id: None,
            visual_guid: None,
            physical_token: None,
            schema: None,
            category: None,
            base_color: None,
            properties: std::collections::BTreeMap::new(),
            textures: Vec::new(),
        });
    let material_id =
        cadmpeg_ir::ids::PhysicalMaterialId::mint("test:model:physical_material#material").unwrap();
    ir.model
        .physical_materials
        .push(cadmpeg_ir::physics::PhysicalMaterial {
            name: Some("Material".to_owned()),
            ..cadmpeg_ir::physics::PhysicalMaterial::new(material_id.clone())
        });
    let pmi_id = cadmpeg_ir::ids::PmiId::mint("test:model:pmi#datum").unwrap();
    ir.model.pmi.push(cadmpeg_ir::pmi::PmiAnnotation::new(
        pmi_id.clone(),
        Vec::new(),
        cadmpeg_ir::pmi::PmiDefinition::Datum {
            identification: Some(cadmpeg_core::nonblank_literal!("A")),
        },
    ));
    let mut bytes = Vec::new();
    let report = FcstdCodec
        .plan(EncodeInput::new(&ir, None))
        .unwrap()
        .write_to(&mut bytes)
        .unwrap();
    assert!(ir
        .model
        .appearances
        .iter()
        .any(|row| row.id == appearance_id));
    assert!(ir
        .model
        .physical_materials
        .iter()
        .any(|row| row.id == material_id));
    assert!(ir.model.pmi.iter().any(|row| row.id == pmi_id));
    for (label, records) in [
        ("appearances", ir.model.appearances.len()),
        ("physical_materials", ir.model.physical_materials.len()),
        ("pmi", ir.model.pmi.len()),
    ] {
        let arena = format!("arena `{label}`");
        assert!(
            report
                .losses
                .iter()
                .any(|loss| loss.code.local_code() == "arena.omitted"
                    && loss.message.contains(&arena)
                    && loss.count == Some(u64::try_from(records).unwrap())),
            "{label}: {:#?}",
            report.losses
        );
    }
    for face in &ir.geometry.faces {
        assert!(report
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == "writer.record-omitted"
                && loss.message.contains(face.id.as_str())));
    }
}

#[test]
fn topology_export_states_the_display_of_a_bound_appearance() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    ir.geometry.bodies[0].color = None;
    ir.geometry.bodies[0].visible = None;
    let body = AppearanceTarget::Body(ir.geometry.bodies[0].id.clone());
    let red = Color::new(1.0, 0.0, 0.0, 1.0);
    bind_color(&mut ir, body, "red", red).visible = Some(false);
    let mut bytes = Vec::new();
    FcstdCodec
        .plan(EncodeInput::new(&ir, None))
        .unwrap()
        .write_to(&mut bytes)
        .unwrap();
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let body = &decoded.ir().geometry.bodies[0];
    assert_eq!(DisplayIndex::of(decoded.ir()).color(&body.id), red);
    assert_eq!(decoded.ir().geometry.bodies[0].visible, Some(false));
}
