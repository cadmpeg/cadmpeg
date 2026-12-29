// SPDX-License-Identifier: Apache-2.0
//! Assembly membership and placement through the public writer and reader.

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::unknown::part::record_unreadable_kind;
use cadmpeg_ir::CadIr;
use cadmpeg_ir::ExternalDocument;
use cadmpeg_measure::test_support::round_trip::measured;
use cadmpeg_measure::value::Quantity;
use serde_json::Value;

use crate::loss::IgesLossCode;
use crate::test_support::{assert_valid_model, decode, plan_at};
use crate::IgesVersion;

fn definition_id(key: &str) -> ProductDefinitionId {
    format!("test:model:product-definition#{key}")
        .try_into()
        .unwrap()
}

fn occurrence_id(key: &str) -> OccurrenceId {
    format!("test:model:occurrence#{key}").try_into().unwrap()
}

fn occurrence(key: &str, prototype: &str, rows: [[f64; 4]; 3]) -> Occurrence {
    Occurrence::new(
        occurrence_id(key),
        definition_id(prototype),
        Transform::affine(rows),
    )
}

fn assembly() -> CadIr {
    let mut ir = unit_cube().unwrap();
    let mut part = ProductDefinition::new(definition_id("part"), Storage::Embedded);
    part.source_name = Some("shared part".into());
    part.bodies = vec![ir.geometry.bodies[0].id.clone()];
    let mut parent = ProductDefinition::new(definition_id("parent"), Storage::Embedded);
    parent.source_name = Some("parent".into());
    parent.occurrences = vec![occurrence_id("turned"), occurrence_id("shifted")];
    let mut root = ProductDefinition::root(definition_id("root"), ExternalDocument::default());
    root.occurrences = vec![occurrence_id("parent"), occurrence_id("mirrored")];
    ir.model.product_definitions = vec![root, parent, part];
    ir.model.occurrences = vec![
        occurrence(
            "parent",
            "parent",
            [[0., -1., 0., 10.], [1., 0., 0., 20.], [0., 0., 1., 0.]],
        ),
        occurrence(
            "turned",
            "part",
            [[0., -2., 0., 2.], [2., 0., 0., 3.], [0., 0., 2., 0.]],
        ),
        occurrence(
            "shifted",
            "part",
            [[1., 0., 0., 5.], [0., 1., 0., 0.], [0., 0., 1., 0.]],
        ),
        occurrence(
            "mirrored",
            "part",
            [[-1., 0., 0., -30.], [0., 1., 0., 40.], [0., 0., 1., 0.]],
        ),
    ];
    ir
}

fn written(ir: &CadIr, version: IgesVersion) -> (Vec<u8>, Vec<LossNote>, DecodeResult) {
    let plan = plan_at(version, ir, None).unwrap();
    let mut bytes = Vec::new();
    let report = plan.write_to(&mut bytes).unwrap();
    let read = decode(bytes.clone());
    (bytes, report.losses, read)
}

fn arena(read: &DecodeResult, name: &str) -> Vec<Value> {
    read.ir().native.namespace_any("iges").unwrap().arenas()[name]
        .iter()
        .map(|record| {
            let mut fields = record.fields().unwrap();
            fields.insert("id".into(), record.id().into());
            Value::Object(fields)
        })
        .collect()
}

fn rows(value: &Value) -> [[f64; 4]; 3] {
    std::array::from_fn(|i| std::array::from_fn(|j| value[i][j].as_f64().unwrap()))
}

fn close(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1.0e-8, "{actual} != {expected}");
}

#[test]
fn two_levels_three_uses_and_a_mirror_keep_world_places_and_volumes() {
    let ir = assembly();
    let (_, losses, read) = written(&ir, IgesVersion::V5_3);
    assert_valid_model(read.ir());
    assert_eq!(
        losses
            .iter()
            .filter(|l| l.code == IgesLossCode::WriterOccurrenceFlattened.kind())
            .count(),
        1
    );
    assert_eq!(arena(&read, "subfigure_definitions").len(), 2);
    assert_eq!(arena(&read, "subfigure_instances").len(), 3);
    let leaves = arena(&read, "product_occurrences")
        .into_iter()
        .filter(|record| !record["member"].is_null())
        .collect::<Vec<_>>();
    assert_eq!(leaves.len(), 2);
    let mut frames = leaves
        .iter()
        .map(|leaf| rows(&leaf["world_transform"]))
        .collect::<Vec<_>>();
    frames.sort_by(|a, b| a[0][3].total_cmp(&b[0][3]));
    let expected = [
        [[-2., 0., 0., 7.], [0., -2., 0., 22.], [0., 0., 2., 0.]],
        [[0., -1., 0., 10.], [1., 0., 0., 25.], [0., 0., 1., 0.]],
    ];
    for (actual, expected) in frames.iter().zip(expected) {
        for (actual, expected) in actual.iter().flatten().zip(expected.iter().flatten()) {
            close(*actual, *expected);
        }
    }
    let transformed = Transform::affine(frames[0])
        .unwrap()
        .apply_point(Point3::new(10., 0., 0.))
        .unwrap();
    close(transformed.get().x, -13.);
    close(transformed.get().y, 22.);
    let mirror = read
        .ir()
        .geometry
        .bodies
        .iter()
        .filter_map(|body| body.transform)
        .find(|transform| transform.orientation().is_some_and(|d| d < 0.))
        .unwrap();
    let origin = mirror.apply_point(Point3::new(0., 0., 0.)).unwrap();
    close(origin.get().x, -30.);
    close(origin.get().y, 40.);
    let measures = measured("assembly bodies", read.ir()).unwrap();
    assert_eq!(measures.bodies().len(), 2);
    for body in measures.bodies() {
        let volume = body.volume().as_ref().and_then(Quantity::measured).unwrap();
        close(volume.value().value.get(), 1000.);
    }
    let reused_volume = frames
        .iter()
        .map(|frame| {
            (frame[0][0] * (frame[1][1] * frame[2][2] - frame[1][2] * frame[2][1])
                - frame[0][1] * (frame[1][0] * frame[2][2] - frame[1][2] * frame[2][0])
                + frame[0][2] * (frame[1][0] * frame[2][1] - frame[1][1] * frame[2][0]))
                .abs()
                * 1000.
        })
        .sum::<f64>();
    close(reused_volume + 1000., 10_000.);
}

#[test]
fn subfigures_have_canonical_status_depth_and_member_ownership_at_every_target() {
    for version in IgesVersion::ALL {
        let mut ir = assembly();
        ir.model
            .occurrences
            .retain(|item| item.id != occurrence_id("mirrored"));
        ir.model.product_definitions[0].occurrences.pop();
        let (_, _, read) = written(&ir, version);
        assert_valid_model(read.ir());
        let refused = [
            IgesLossCode::DirectoryMetadataNoncanonical.kind(),
            IgesLossCode::EntityOutsideEnvelope.kind(),
            record_unreadable_kind(),
        ];
        assert!(!read
            .report()
            .losses
            .iter()
            .any(|loss| refused.contains(&loss.code)));
        let definitions = arena(&read, "subfigure_definitions");
        assert_eq!(definitions.len(), 2);
        // A version without Type 186 states the cube as its six faces.
        let cube = match version {
            IgesVersion::V4_0 | IgesVersion::V5_0 => 6,
            _ => 1,
        };
        for (name, depth, members) in [(b"shared part".as_slice(), 0, cube), (b"parent", 1, 2)] {
            let name = cadmpeg_ir::native::bytes::NativeBytes::from(name).to_string();
            let definition = definitions
                .iter()
                .find(|definition| definition["name"] == name)
                .unwrap();
            assert_eq!(definition["depth"], depth);
            assert_eq!(definition["members"].as_array().unwrap().len(), members);
        }
        let entities = arena(&read, "entities");
        for definition in &definitions {
            let entry = entities
                .iter()
                .find(|e| e["id"] == definition["source_entity"])
                .unwrap();
            assert_eq!(entry["use_flag"], 2);
            assert_eq!(entry["subordinate_status"], 0);
            assert_eq!(entry["hierarchy_status"], 0);
            if version == IgesVersion::V4_0 {
                assert_eq!(entry["line_font"], 1);
            }
            for member in definition["members"].as_array().unwrap() {
                let entry = entities
                    .iter()
                    .find(|entry| entry["id"] == *member)
                    .unwrap();
                assert_eq!(entry["subordinate_status"], 1);
            }
        }
        assert_eq!(arena(&read, "subfigure_instances").len(), 3);
    }
}

#[test]
fn hidden_occurrences_are_blank_and_ascii_names_are_kept() {
    let mut ir = assembly();
    ir.model.occurrences[0].visible = Some(false);
    ir.model.occurrences[0].name = Some("parent placement".into());
    ir.model.occurrences[1].excluded_from_bom = Some(true);
    ir.model.product_definitions[2].source_name = Some("pi=\u{3c0}".into());
    let (_, losses, read) = written(&ir, IgesVersion::V5_3);
    assert!(losses
        .iter()
        .any(|l| l.code == IgesLossCode::WriterAssemblyNameNotRepresented.kind()));
    assert!(losses
        .iter()
        .any(|l| l.code == IgesLossCode::WriterProductMetadataNotRepresented.kind()));
    let instances = arena(&read, "entities")
        .into_iter()
        .filter(|e| e["entity_type"] == 408)
        .collect::<Vec<_>>();
    assert_eq!(
        instances.iter().filter(|e| e["blank_status"] == 1).count(),
        1
    );
    assert!(arena(&read, "properties")
        .iter()
        .any(|p| p["property_kind"] == "name"
            && p["value"]
                == cadmpeg_ir::native::bytes::NativeBytes::<&[u8]>::from(b"parent placement")
                    .to_string()));
}

#[test]
fn occurrence_names_and_order_survive_a_round_trip() {
    let mut ir = assembly();
    for (occurrence, name) in ir.model.occurrences.iter_mut().zip([
        "parent placement",
        "turned placement",
        "shifted placement",
        "mirrored placement",
    ]) {
        occurrence.name = Some(name.into());
    }
    let (_, _, read) = written(&ir, IgesVersion::V5_3);
    assert_valid_model(read.ir());
    let model = &read.ir().model;
    let names = |definition: &ProductDefinition| {
        definition
            .occurrences
            .iter()
            .map(|id| {
                let occurrence = model.occurrences.iter().find(|o| &o.id == id).unwrap();
                occurrence.name.clone().unwrap()
            })
            .collect::<Vec<_>>()
    };
    let root = model
        .product_definitions
        .iter()
        .find(|d| d.is_root())
        .unwrap();
    let parent = model
        .product_definitions
        .iter()
        .find(|d| d.source_name.as_deref() == Some("parent"))
        .unwrap();
    assert_eq!(names(root), ["parent placement"]);
    assert_eq!(names(parent), ["turned placement", "shifted placement"]);
}

type Change = Box<dyn Fn(&mut CadIr)>;

#[test]
fn suppressed_occurrences_and_what_only_they_place_are_omitted() {
    // The occurrences that the file holds, and the definitions, where one
    // occurrence of the assembly is suppressed or one definition is inactive.
    fn suppress(key: &'static str) -> Change {
        Box::new(move |ir| {
            let id = occurrence_id(key);
            let mut occurrences = ir.model.occurrences.iter_mut();
            let occurrence = occurrences.find(|item| item.id == id).unwrap();
            occurrence.suppressed = Some(true);
        })
    }
    let cases: [(Change, usize, usize, usize); 4] = [
        (suppress("turned"), 2, 2, 1),
        (suppress("mirrored"), 3, 2, 1),
        (suppress("parent"), 0, 0, 1),
        (
            Box::new(|ir| ir.model.product_definitions[2].active = Some(false)),
            1,
            1,
            3,
        ),
    ];
    for (index, (change, instances, definitions, omitted)) in cases.iter().enumerate() {
        let mut ir = assembly();
        change(&mut ir);
        let (_, losses, read) = written(&ir, IgesVersion::V5_3);
        assert_valid_model(read.ir());
        assert_eq!(
            arena(&read, "subfigure_instances").len(),
            *instances,
            "{index}"
        );
        assert_eq!(
            arena(&read, "subfigure_definitions").len(),
            *definitions,
            "{index}"
        );
        let count = losses
            .iter()
            .filter(|loss| loss.code == IgesLossCode::WriterSuppressedOccurrenceOmitted.kind())
            .count();
        assert_eq!(count, *omitted, "{index}: {losses:#?}");
    }
}

#[test]
fn nonuniform_scale_and_shear_are_written_in_place_and_overflow_is_charged() {
    for transform in [
        [[2., 0., 0., 10.], [0., 3., 0., 20.], [0., 0., 4., 30.]],
        [[1., 1., 0., 10.], [0., 1., 0., 20.], [0., 0., 1., 30.]],
        [[f64::MAX, 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.]],
    ] {
        let mut ir = assembly();
        ir.model.occurrences[3].transform = Transform::affine(transform);
        let (_, losses, read) = written(&ir, IgesVersion::V5_3);
        assert_valid_model(read.ir());
        assert!(losses
            .iter()
            .any(|l| l.code == IgesLossCode::WriterOccurrenceFlattened.kind()));
        if transform[0][0] == f64::MAX {
            assert!(losses
                .iter()
                .any(|l| l.code == IgesLossCode::WriterBodyOmitted.kind()
                    || l.code == IgesLossCode::WriterFaceOmitted.kind()));
        } else {
            let measures = measured("placed bodies", read.ir()).unwrap();
            let expected = if transform[0][0] == 2. {
                24_000.
            } else {
                1000.
            };
            assert!(measures.bodies().iter().any(|body| body
                .volume()
                .as_ref()
                .and_then(Quantity::measured)
                .is_some_and(|v| (v.value().value.get() - expected).abs() < 1.0e-7)));
        }
    }
}

#[test]
fn a_single_definition_without_occurrences_has_identical_geometry_cards() {
    let ir = unit_cube().unwrap();
    let (before, _, read) = written(&ir, IgesVersion::V5_3);
    assert!(arena(&read, "subfigure_definitions").is_empty());
    let mut without_definition = ir.clone();
    without_definition.model.product_definitions.clear();
    let (after, _, _) = written(&without_definition, IgesVersion::V5_3);
    let geometry_cards = |bytes: &[u8]| {
        bytes
            .split(|b| *b == b'\n')
            .filter(|line| {
                line.get(72)
                    .is_some_and(|section| matches!(section, b'D' | b'P'))
            })
            .map(<[u8]>::to_vec)
            .collect::<Vec<_>>()
    };
    assert_eq!(geometry_cards(&before), geometry_cards(&after));
}

#[test]
fn finite_transforms_whose_composition_overflows_omit_the_occurrence_body() {
    let mut ir = assembly();
    ir.geometry.bodies[0].transform =
        Transform::affine([[1., 0., 0., f64::MAX], [0., 1., 0., 0.], [0., 0., 1., 0.]]);
    ir.model.occurrences[3].transform =
        Transform::affine([[2., 0., 0., f64::MAX], [0., 1., 0., 0.], [0., 0., 1., 0.]]);
    let (_, losses, _) = written(&ir, IgesVersion::V5_3);
    assert!(losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::WriterOccurrenceOmitted.kind()));
}

#[test]
fn root_bodies_stay_independent_beside_instances() {
    let mut ir = unit_cube().unwrap();
    ir.model.product_definitions[0]
        .occurrences
        .push(occurrence_id("empty"));
    ir.model.product_definitions.push(ProductDefinition::new(
        definition_id("empty"),
        Storage::Embedded,
    ));
    ir.model.occurrences.push(Occurrence::new(
        occurrence_id("empty"),
        definition_id("empty"),
        None,
    ));
    let (_, _, read) = written(&ir, IgesVersion::V5_3);
    assert_valid_model(read.ir());
    assert_eq!(arena(&read, "subfigure_definitions").len(), 1);
    let entities = arena(&read, "entities");
    let body = entities
        .iter()
        .find(|entity| entity["entity_type"] == 186)
        .unwrap();
    assert_eq!(body["subordinate_status"], 0);
    let instance = entities
        .iter()
        .find(|entity| entity["entity_type"] == 408)
        .unwrap();
    assert_eq!(instance["subordinate_status"], 0);
}

#[test]
fn definition_hollerith_names_keep_spaces_delimiters_and_pointer_like_text() {
    let mut ir = assembly();
    let name = "  ,;@R999999@ part  ";
    ir.model.product_definitions[2].source_name = Some(name.into());
    let (_, _, read) = written(&ir, IgesVersion::V5_3);
    assert_eq!(
        arena(&read, "subfigure_definitions")[0]["name"],
        cadmpeg_ir::native::bytes::NativeBytes::<&[u8]>::from(name.as_bytes()).to_string()
    );
}

#[test]
fn flattened_children_reduce_the_emitted_definition_depth() {
    let mut ir = assembly();
    ir.model.product_definitions[1].occurrences = vec![occurrence_id("turned")];
    ir.model
        .occurrences
        .retain(|item| item.id != occurrence_id("shifted"));
    let turned = ir
        .model
        .occurrences
        .iter_mut()
        .find(|item| item.id == occurrence_id("turned"))
        .unwrap();
    turned.transform = Transform::affine([[-1., 0., 0., 2.], [0., 1., 0., 3.], [0., 0., 1., 0.]]);
    let (_, _, read) = written(&ir, IgesVersion::V5_3);
    let definitions = arena(&read, "subfigure_definitions");
    // The part has no instance left, thus no definition.
    assert_eq!(definitions.len(), 1);
    assert!(definitions
        .iter()
        .all(|definition| definition["depth"] == 0));
}
