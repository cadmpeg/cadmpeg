// SPDX-License-Identifier: Apache-2.0
//! Assembly placement, repeated occurrences, per-studio history ownership, and error isolation.
#![allow(clippy::indexing_slicing)]

use std::collections::BTreeSet;
use std::io::{Cursor, Write};

use cadmpeg_core::json;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, RepresentationRef, Storage};
use cadmpeg_ir::report::Severity;
use serde_json::Value;

use crate::test_support::assembly::{mate, placement};
use crate::test_support::{fixture, step};

const TRANSFORM_TOLERANCE: f64 = 1e-9;

fn studio_features(name: &str) -> Value {
    let bytes = fixture(name);
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut member = archive.by_name("partstudios/studio/features.json").unwrap();
    let mut buf = Vec::new();
    std::io::Read::read_to_end(&mut member, &mut buf).unwrap();
    cadmpeg_core::serde_erase::json::from_slice(&buf).unwrap()
}

fn quarter_turn_z(tx: f64, ty: f64, tz: f64) -> Value {
    json!([0., -1., 0., tx, 1., 0., 0., ty, 0., 0., 1., tz, 0., 0., 0., 1.])
}

fn translation(tx: f64, ty: f64, tz: f64) -> Value {
    json!([1., 0., 0., tx, 0., 1., 0., ty, 0., 0., 1., tz, 0., 0., 0., 1.])
}

fn write_json(
    zip: &mut zip::ZipWriter<Cursor<Vec<u8>>>,
    options: zip::write::SimpleFileOptions,
    path: &str,
    value: &Value,
) {
    zip.start_file(path, options).unwrap();
    zip.write_all(&cadmpeg_core::serde_erase::json::to_vec(value).unwrap())
        .unwrap();
}

fn build_bundle(
    manifest: &Value,
    definition: &Value,
    studios: &[(&str, Value, Option<&[u8]>)],
    extra_members: &[(&str, Vec<u8>)],
) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    write_json(&mut zip, options, "manifest.json", manifest);
    write_json(
        &mut zip,
        options,
        "assemblies/assembly/definition.json",
        definition,
    );
    write_json(
        &mut zip,
        options,
        "assemblies/assembly/features.json",
        &json!({"features": []}),
    );
    for (eid, features, step_bytes) in studios {
        write_json(
            &mut zip,
            options,
            &format!("partstudios/{eid}/features.json"),
            features,
        );
        write_json(
            &mut zip,
            options,
            &format!("partstudios/{eid}/bodydetails/index.json"),
            &json!([]),
        );
        if let Some(step_bytes) = step_bytes {
            zip.start_file(format!("partstudios/{eid}/export.step"), options)
                .unwrap();
            zip.write_all(step_bytes).unwrap();
        }
    }
    for (path, bytes) in extra_members {
        zip.start_file(path, options).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn decode_with_validation(bytes: &[u8]) -> DecodeResult {
    let result = crate::test_support::codec()
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        bytes,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .unwrap();
    let report = cadmpeg_ir::validate::validate_neutral_for_decode(&ctx, result.ir()).unwrap();
    assert!(
        !report
            .findings
            .iter()
            .any(|finding| finding.severity == Severity::Error),
        "{:#?}",
        report.findings
    );
    let validation =
        cadmpeg_ir::validate_neutral_with_source_fidelity(result.ir(), result.source_fidelity())
            .unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    result
}

fn find_occurrence<'a>(ir: &'a cadmpeg_ir::CadIr, name: &str) -> &'a Occurrence {
    ir.model
        .occurrences
        .iter()
        .find(|occ| occ.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("missing occurrence {name}"))
}

fn find_definition<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    id: &cadmpeg_ir::ids::ProductDefinitionId,
) -> &'a ProductDefinition {
    ir.model
        .product_definitions
        .iter()
        .find(|def| &def.id == id)
        .unwrap_or_else(|| panic!("missing product definition {id}"))
}

fn scope_features<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    def: &cadmpeg_ir::ids::ProductDefinitionId,
) -> Vec<&'a cadmpeg_ir::design::feature::Feature> {
    let scope = ir
        .design
        .scopes
        .iter()
        .find(|scope| &scope.definition == def)
        .unwrap_or_else(|| panic!("missing design scope for {def}"));
    assert_eq!(scope.roots.len(), 1);
    let container = ir
        .design
        .containers
        .iter()
        .find(|container| container.id() == &scope.roots[0])
        .expect("scope root container");
    let cadmpeg_ir::design::container::Container::Ordered { members, .. } = container else {
        panic!("expected ordered timeline container");
    };
    members
        .iter()
        .map(|member| {
            let Member::Feature(fid) = member else {
                panic!("expected feature member");
            };
            ir.design
                .features
                .iter()
                .find(|f| &f.id == fid)
                .expect("feature in design")
        })
        .collect()
}

#[test]
fn two_studios_with_distinct_histories_repeated_part_and_nested_assembly() {
    let plate_features = studio_features("plate-fillet");
    let ring_features = studio_features("revolve");
    let manifest = json!({
        "schema": "dutchman.onshape-bundle/1",
        "document": {"id": "document", "microversion": "synthetic-microversion"},
        "root_element": "assembly",
        "elements": [
            {"id": "assembly", "type": "ASSEMBLY"},
            {"id": "studio_a", "type": "PARTSTUDIO"},
            {"id": "studio_b", "type": "PARTSTUDIO"}
        ]
    });
    // Parent subassembly has quarter-turn rotation about Z and translation (10, 20, 5) mm.
    // Nested part has local translation (30, 40, 0) mm, so world translation is:
    // R_z(+90) * (30, 40, 0) + (10, 20, 5) = (-40, 30, 0) + (10, 20, 5) = (-30, 50, 5) mm.
    let definition = json!({
        "rootAssembly": {
            "instances": [
                {"id": "first_plate", "type": "Part", "name": "first_plate", "documentId": "document", "elementId": "studio_a", "partId": "part-a", "configuration": "default", "suppressed": false},
                {"id": "second_plate", "type": "Part", "name": "second_plate", "documentId": "document", "elementId": "studio_a", "partId": "part-a", "configuration": "default", "suppressed": false, "hidden": true},
                {"id": "sub", "type": "Assembly", "name": "sub", "documentId": "document", "elementId": "nested", "configuration": "default"}
            ],
            "occurrences": [
                {"path": ["first_plate"], "transform": translation(0.100, 0.0, 0.0), "fixed": true},
                {"path": ["second_plate"], "transform": translation(0.200, 0.050, 0.0), "hidden": true},
                {"path": ["sub"], "transform": quarter_turn_z(0.010, 0.020, 0.005)},
                {"path": ["sub", "nested_ring"], "transform": quarter_turn_z(-0.030, 0.050, 0.005)},
                {"path": ["sub", "suppressed_plate"], "transform": quarter_turn_z(0.010, 0.020, 0.020)}
            ],
            "features": [mate("rootFastened", "FASTENED")]
        },
        "subAssemblies": [
            {
                "documentId": "document",
                "elementId": "nested",
                "configuration": "default",
                "instances": [
                    {"id": "nested_ring", "type": "Part", "name": "nested_ring", "documentId": "document", "elementId": "studio_b", "partId": "part-b", "configuration": "default", "suppressed": false},
                    {"id": "suppressed_plate", "type": "Part", "name": "suppressed_plate", "documentId": "document", "elementId": "studio_a", "partId": "part-a", "configuration": "default", "suppressed": true}
                ],
                "features": []
            }
        ],
        "parts": [
            {"documentId": "document", "elementId": "studio_a", "partId": "part-a", "configuration": "default", "name": "unit cube"},
            {"documentId": "document", "elementId": "studio_b", "partId": "part-b", "configuration": "default", "name": "unit cube"}
        ]
    });
    // Adjust the root FASTENED mate to name the actual root instances.
    let mut definition = definition;
    definition["rootAssembly"]["features"][0]["featureData"]["matedEntities"][0]
        ["matedOccurrence"] = json!(["first_plate"]);
    definition["rootAssembly"]["features"][0]["featureData"]["matedEntities"][1]
        ["matedOccurrence"] = json!(["second_plate"]);

    let bytes = build_bundle(
        &manifest,
        &definition,
        &[
            ("studio_a", plate_features, Some(step())),
            ("studio_b", ring_features, Some(step())),
        ],
        &[],
    );
    let result = decode_with_validation(&bytes);
    let ir = result.ir();

    let first = find_occurrence(ir, "first_plate");
    let second = find_occurrence(ir, "second_plate");
    let sub = find_occurrence(ir, "sub");
    let nested_ring = find_occurrence(ir, "nested_ring");
    let suppressed_plate = find_occurrence(ir, "suppressed_plate");

    // Repeated occurrences stay distinct while sharing the same prototype.
    let occ_ids: BTreeSet<_> = [
        &first.id,
        &second.id,
        &sub.id,
        &nested_ring.id,
        &suppressed_plate.id,
    ]
    .into_iter()
    .collect();
    assert_eq!(occ_ids.len(), 5);
    assert_eq!(first.prototype, second.prototype);
    assert_eq!(first.prototype, suppressed_plate.prototype);
    assert_ne!(first.prototype, nested_ring.prototype);

    // Visibility, suppression, and occurrence names are preserved.
    assert_eq!(first.name.as_deref(), Some("first_plate"));
    assert_eq!(first.visible, None);
    assert_eq!(second.visible, Some(false));
    assert_eq!(suppressed_plate.suppressed, Some(true));

    // Composed world coordinates along occurrence paths in declared mm units.
    let sub_local = sub.transform.expect("sub transform");
    let ring_local = nested_ring.transform.expect("nested_ring local transform");
    let expected_local = [
        [1.0, 0.0, 0.0, 30.0],
        [0.0, 1.0, 0.0, 40.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    for (actual_row, expected_row) in ring_local.affine_rows().iter().zip(expected_local.iter()) {
        for (actual, expected) in actual_row.iter().zip(expected_row.iter()) {
            assert!((actual - expected).abs() < TRANSFORM_TOLERANCE);
        }
    }
    let world = sub_local.compose(ring_local).unwrap();
    let mapped = world.apply_point(Point3::new(1.0, 2.0, 3.0)).unwrap().get();
    assert!((mapped.x - (-32.0)).abs() < TRANSFORM_TOLERANCE);
    assert!((mapped.y - 51.0).abs() < TRANSFORM_TOLERANCE);
    assert!((mapped.z - 8.0).abs() < TRANSFORM_TOLERANCE);

    // Each prototype connects to its own Part Studio scope, operations, and current bodies without cross-studio mixing.
    let def_a = find_definition(ir, &first.prototype);
    let def_b = find_definition(ir, &nested_ring.prototype);
    assert!(matches!(
        def_a.storage,
        Storage::File {
            source: Some(_),
            ..
        }
    ));
    assert!(matches!(
        def_b.storage,
        Storage::File {
            source: Some(_),
            ..
        }
    ));
    assert_eq!(def_a.bodies.len(), 1);
    assert_eq!(def_b.bodies.len(), 1);
    assert_ne!(def_a.bodies[0], def_b.bodies[0]);

    let scope_a = ir
        .design
        .scopes
        .iter()
        .find(|s| s.definition == def_a.id)
        .expect("studio A scope");
    let scope_b = ir
        .design
        .scopes
        .iter()
        .find(|s| s.definition == def_b.id)
        .expect("studio B scope");
    assert_eq!(scope_a.current[0].bodies, def_a.bodies);
    assert_eq!(scope_b.current[0].bodies, def_b.bodies);

    let features_a = scope_features(ir, &def_a.id);
    let features_b = scope_features(ir, &def_b.id);
    let names_a: Vec<_> = features_a
        .iter()
        .filter_map(|f| f.name.as_deref())
        .collect();
    let names_b: Vec<_> = features_b
        .iter()
        .filter_map(|f| f.name.as_deref())
        .collect();
    assert_eq!(names_a, ["Base sketch", "Plate", "Corner round"]);
    assert_eq!(names_b, ["Ring sketch", "Ring"]);
    assert!(features_a
        .iter()
        .any(|f| matches!(f.definition.operation, FeatureOperation::Extrude(_))));
    assert!(!features_a
        .iter()
        .any(|f| matches!(f.definition.operation, FeatureOperation::Revolve(_))));
    assert!(features_b
        .iter()
        .any(|f| matches!(f.definition.operation, FeatureOperation::Revolve(_))));
    assert!(!features_b
        .iter()
        .any(|f| matches!(f.definition.operation, FeatureOperation::Extrude(_))));
    // Single-definition studio scopes keep Feature.component == None per CADIR §5.1.
    assert!(features_a.iter().all(|f| f.component.is_none()));
    assert!(features_b.iter().all(|f| f.component.is_none()));

    // Assembly root scope spans `sub` (`Embedded`), so the assembly Joint states Feature.component.
    let assembly_def = ir
        .model
        .product_definitions
        .iter()
        .find(|def| def.is_root())
        .expect("root assembly");
    let joints = scope_features(ir, &assembly_def.id);
    assert_eq!(joints.len(), 1);
    assert_eq!(joints[0].component.as_ref(), Some(&assembly_def.id));
}

fn names_from_step<'a>(
    ctx: &cadmpeg_core::decode::DecodeContext<'a>,
    view: cadmpeg_core::decode::View<'a>,
) -> Result<cadmpeg_ir::codec::Decoded, cadmpeg_core::CodecError> {
    use cadmpeg_ir::codec::CodecBackend;
    let mut decoded = cadmpeg_codec_step::StepCodec::default().decode_impl(
        ctx,
        cadmpeg_ir::codec::Codec::native_token(&cadmpeg_codec_step::StepCodec::default()),
        view,
    )?;
    for (body, name) in decoded.ir.geometry.bodies.iter_mut().zip(["left", "right"]) {
        body.name = Some(name.into());
    }
    Ok(decoded)
}

#[test]
fn multipart_studio_with_history_connects_occurrences_via_representations() {
    let features = studio_features("plate-fillet");
    let manifest = json!({
        "schema": "dutchman.onshape-bundle/1",
        "document": {"id": "document", "microversion": "synthetic-microversion"},
        "root_element": "assembly",
        "elements": [
            {"id": "assembly", "type": "ASSEMBLY"},
            {"id": "multi", "type": "PARTSTUDIO"}
        ]
    });
    let definition = json!({
        "rootAssembly": {
            "instances": [
                {"id": "left_a", "type": "Part", "name": "left_a", "documentId": "document", "elementId": "multi", "partId": "p-left", "configuration": "default"},
                {"id": "left_b", "type": "Part", "name": "left_b", "documentId": "document", "elementId": "multi", "partId": "p-left", "configuration": "default"},
                {"id": "right_a", "type": "Part", "name": "right_a", "documentId": "document", "elementId": "multi", "partId": "p-right", "configuration": "default"}
            ],
            "occurrences": [
                {"path": ["left_a"], "transform": translation(0.01, 0.0, 0.0)},
                {"path": ["left_b"], "transform": translation(0.02, 0.0, 0.0)},
                {"path": ["right_a"], "transform": translation(0.03, 0.0, 0.0)}
            ],
            "features": []
        },
        "subAssemblies": [],
        "parts": [
            {"documentId": "document", "elementId": "multi", "partId": "p-left", "configuration": "default", "name": "left"},
            {"documentId": "document", "elementId": "multi", "partId": "p-right", "configuration": "default", "name": "right"}
        ]
    });
    let bytes = build_bundle(
        &manifest,
        &definition,
        &[(
            "multi",
            features,
            Some(&crate::test_support::review::two_body_step()),
        )],
        &[],
    );
    let result = crate::OnshapeCodec::new(names_from_step)
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    let ir = result.ir();
    let left_a = find_occurrence(ir, "left_a");
    let left_b = find_occurrence(ir, "left_b");
    let right_a = find_occurrence(ir, "right_a");

    assert_ne!(left_a.id, left_b.id);
    assert_eq!(left_a.prototype, left_b.prototype);
    assert_eq!(left_a.prototype, right_a.prototype);
    assert_eq!(
        left_a.representation,
        Some(RepresentationRef::Named(
            cadmpeg_core::text::NonBlankString::new("p-left").unwrap()
        ))
    );
    assert_eq!(left_a.representation, left_b.representation);
    assert_eq!(
        right_a.representation,
        Some(RepresentationRef::Named(
            cadmpeg_core::text::NonBlankString::new("p-right").unwrap()
        ))
    );

    let studio_def = find_definition(ir, &left_a.prototype);
    assert_eq!(studio_def.bodies.len(), 2);
    let scope = ir
        .design
        .scopes
        .iter()
        .find(|s| s.definition == studio_def.id)
        .expect("multi-part studio scope");
    assert_eq!(scope.current[0].bodies, studio_def.bodies);
    assert_eq!(scope_features(ir, &studio_def.id).len(), 3);
    crate::test_support::review::validate(result);
}

#[test]
fn assembly_error_isolation_preserves_valid_studios_and_placements() {
    let plate_features = studio_features("plate-fillet");
    let manifest = json!({
        "schema": "dutchman.onshape-bundle/1",
        "document": {"id": "document", "microversion": "synthetic-microversion"},
        "root_element": "assembly",
        "elements": [
            {"id": "assembly", "type": "ASSEMBLY"},
            {"id": "valid_studio", "type": "PARTSTUDIO"}
        ]
    });
    let definition = json!({
        "rootAssembly": {
            "instances": [
                {"id": "good", "type": "Part", "name": "good", "documentId": "document", "elementId": "valid_studio", "partId": "part-a", "configuration": "default"},
                {"id": "missing_studio", "type": "Part", "name": "missing_studio", "documentId": "document", "elementId": "no_such_studio", "partId": "part-x", "configuration": "default"},
                {"id": "missing_transform", "type": "Part", "name": "missing_transform", "documentId": "document", "elementId": "valid_studio", "partId": "part-a", "configuration": "default"},
                {"id": "bad_config", "type": "Part", "name": "bad_config", "documentId": "document", "elementId": "valid_studio", "partId": "part-a", "configuration": "alternate"},
                {"id": "bad_part", "type": "Part", "name": "bad_part", "documentId": "document", "elementId": "valid_studio", "partId": "wrong-part", "configuration": "default"}
            ],
            "occurrences": [
                {"path": ["good"], "transform": translation(0.05, 0.0, 0.0)},
                {"path": ["good"], "transform": translation(0.99, 0.0, 0.0)},
                {"path": ["missing_studio"], "transform": translation(0.01, 0.0, 0.0)},
                {"path": ["bad_config"], "transform": translation(0.02, 0.0, 0.0)},
                {"path": ["bad_part"], "transform": translation(0.03, 0.0, 0.0)}
            ],
            "features": []
        },
        "subAssemblies": [],
        "parts": [
            {"documentId": "document", "elementId": "valid_studio", "partId": "part-a", "configuration": "default", "name": "unit cube"}
        ]
    });
    let bytes = build_bundle(
        &manifest,
        &definition,
        &[("valid_studio", plate_features, Some(step()))],
        &[],
    );
    let result = decode_with_validation(&bytes);
    let ir = result.ir();
    let losses = &result.report().losses;

    assert!(losses
        .iter()
        .any(|l| l.code.to_string() == "onshape/assembly.reference-unresolved"));
    assert!(losses
        .iter()
        .any(|l| l.code.to_string() == "onshape/assembly.record-unsupported"));
    assert!(losses.iter().any(|l| {
        cadmpeg_ir::unknown::part::gives_up(&l.code)
            && l.message.contains("onshape/assembly.record-repeated")
    }));

    // Valid occurrence keeps its first placement and links to valid_studio's DesignScope.
    let good = find_occurrence(ir, "good");
    assert_eq!(
        good.transform.unwrap().affine_rows(),
        [
            [1.0, 0.0, 0.0, 50.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0]
        ]
    );
    let valid_def = find_definition(ir, &good.prototype);
    assert_eq!(valid_def.bodies.len(), 1);
    assert_eq!(scope_features(ir, &valid_def.id).len(), 3);

    // Missing transform keeps placement unstated (`None`).
    let missing_transform = find_occurrence(ir, "missing_transform");
    assert_eq!(missing_transform.transform, None);
    assert_eq!(missing_transform.prototype, valid_def.id);

    // Unresolved references never attach valid_studio's prototype or bodies.
    for name in ["missing_studio", "bad_config", "bad_part"] {
        let occ = find_occurrence(ir, name);
        assert_ne!(occ.prototype, valid_def.id, "{name}");
        let def = find_definition(ir, &occ.prototype);
        assert!(def.bodies.is_empty(), "{name}");
        assert!(def.unstated.is_some(), "{name}");
        assert!(!ir.design.scopes.iter().any(|s| s.definition == def.id));
    }
}

#[test]
fn excessive_nesting_and_instance_count_limits_preserve_valid_occurrences() {
    let plate_features = studio_features("plate-fillet");
    let manifest = json!({
        "schema": "dutchman.onshape-bundle/1",
        "document": {"id": "document", "microversion": "synthetic-microversion"},
        "root_element": "assembly",
        "elements": [
            {"id": "assembly", "type": "ASSEMBLY"},
            {"id": "valid_studio", "type": "PARTSTUDIO"}
        ]
    });
    let mut instances = Vec::new();
    let mut occurrences = Vec::new();
    instances.push(json!({
        "id": "good",
        "type": "Part",
        "name": "good",
        "documentId": "document",
        "elementId": "valid_studio",
        "partId": "part-a",
        "configuration": "default"
    }));
    occurrences.push(json!({
        "path": ["good"],
        "transform": translation(0.025, 0.0, 0.0)
    }));
    let mut path = Vec::new();
    let mut subassemblies = Vec::new();
    instances.push(json!({
        "id": "deep-0",
        "type": "Assembly",
        "name": "deep-0",
        "documentId": "document",
        "elementId": "deep-0",
        "configuration": "default"
    }));
    for level in 0..65 {
        path.push(format!("deep-{level}"));
        occurrences.push(json!({
            "path": path,
            "transform": placement(0.0, 0.0)
        }));
        subassemblies.push(json!({
            "documentId": "document",
            "elementId": format!("deep-{level}"),
            "configuration": "default",
            "instances": [{
                "id": format!("deep-{}", level + 1),
                "type": "Assembly",
                "name": format!("deep-{}", level + 1),
                "documentId": "document",
                "elementId": format!("deep-{}", level + 1),
                "configuration": "default"
            }]
        }));
    }
    let bytes = build_bundle(
        &manifest,
        &json!({
            "rootAssembly": {"instances": instances, "occurrences": occurrences, "features": []},
            "subAssemblies": subassemblies,
            "parts": [{"documentId": "document", "elementId": "valid_studio", "partId": "part-a", "configuration": "default", "name": "unit cube"}]
        }),
        &[("valid_studio", plate_features.clone(), Some(step()))],
        &[],
    );
    let deep_result = decode_with_validation(&bytes);
    assert!(deep_result
        .report()
        .losses
        .iter()
        .any(|l| l.code.to_string() == "onshape/assembly.record-unsupported"));
    assert!(deep_result
        .report()
        .losses
        .iter()
        .any(|l| l.code.to_string() == "onshape/assembly.reference-unresolved"));
    let good = find_occurrence(deep_result.ir(), "good");
    assert_eq!(scope_features(deep_result.ir(), &good.prototype).len(), 3);

    // Expanded instance count limit (> 10,000 across subassemblies while each level stays <= 10,000).
    let half_instances: Vec<Value> = (0..5_005)
        .map(|index| {
            json!({
                "id": format!("extra-{index}"),
                "type": "Part",
                "name": format!("extra-{index}"),
                "documentId": "document",
                "elementId": "valid_studio",
                "partId": "part-a",
                "configuration": "default"
            })
        })
        .collect();
    let count_bytes = build_bundle(
        &manifest,
        &json!({
            "rootAssembly": {
                "instances": [
                    {
                        "id": "good",
                        "type": "Part",
                        "name": "good",
                        "documentId": "document",
                        "elementId": "valid_studio",
                        "partId": "part-a",
                        "configuration": "default"
                    },
                    {
                        "id": "sub_a",
                        "type": "Assembly",
                        "name": "sub_a",
                        "documentId": "document",
                        "elementId": "sub_a",
                        "configuration": "default"
                    },
                    {
                        "id": "sub_b",
                        "type": "Assembly",
                        "name": "sub_b",
                        "documentId": "document",
                        "elementId": "sub_b",
                        "configuration": "default"
                    }
                ],
                "occurrences": [
                    {"path": ["good"], "transform": translation(0.025, 0.0, 0.0)},
                    {"path": ["sub_a"], "transform": translation(0.0, 0.0, 0.0)},
                    {"path": ["sub_b"], "transform": translation(0.0, 0.0, 0.0)}
                ],
                "features": []
            },
            "subAssemblies": [
                {
                    "documentId": "document",
                    "elementId": "sub_a",
                    "configuration": "default",
                    "instances": half_instances
                },
                {
                    "documentId": "document",
                    "elementId": "sub_b",
                    "configuration": "default",
                    "instances": half_instances
                }
            ],
            "parts": [{"documentId": "document", "elementId": "valid_studio", "partId": "part-a", "configuration": "default", "name": "unit cube"}]
        }),
        &[("valid_studio", plate_features, Some(step()))],
        &[],
    );
    let count_result = decode_with_validation(&count_bytes);
    assert!(count_result
        .report()
        .losses
        .iter()
        .any(
            |l| l.code.to_string() == "onshape/assembly.record-unsupported"
                && l.message.contains("occurrence limit")
        ));
    let good = find_occurrence(count_result.ir(), "good");
    assert_eq!(scope_features(count_result.ir(), &good.prototype).len(), 3);
    assert_eq!(count_result.ir().model.occurrences.len(), 10_000);
}
