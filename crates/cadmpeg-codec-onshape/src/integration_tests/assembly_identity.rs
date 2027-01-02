// SPDX-License-Identifier: Apache-2.0
//! Assembly identity keys, repeated records, mate scope and malformed frames.
use crate::test_support::{assembly::*, Charge, Report};
use cadmpeg_core::json;

fn count(report: &Report, code: &str, detail: &str, charge: Charge) -> usize {
    report
        .losses()
        .iter()
        .filter(|loss| loss.states(code, charge) && loss.detail.contains(detail))
        .count()
}
fn parts(model: &crate::reader::Model) -> usize {
    model
        .ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| &occurrence.prototype)
        .collect::<std::collections::BTreeSet<_>>()
        .len()
}

#[test]
fn default_configuration_and_pinned_microversion_share_one_product() {
    for (field, value) in [
        ("configuration", None),
        ("configuration", Some("")),
        ("documentMicroversion", Some("microversion")),
    ] {
        let mut definition = definition();
        let instance = definition["rootAssembly"]["instances"][1]
            .as_object_mut()
            .unwrap();
        match value {
            Some(value) => instance.insert(field.into(), json!(value)),
            None => instance.remove(field),
        };
        let (model, _) = read(definition);
        assert_eq!(parts(&model), 1, "{field} {value:?}");
    }
    let mut definition = definition();
    definition["rootAssembly"]["instances"][0]["documentMicroversion"] = json!("microversion");
    let (model, _) = read(definition);
    assert_eq!(parts(&model), 1);
}
#[test]
fn a_mirrored_occurrence_keeps_its_stored_matrix() {
    let mut mirrored = definition();
    mirrored["rootAssembly"]["occurrences"][1]["transform"] =
        json!([-1.0, 0.0, 0.0, 0.01, 0.0, 1.0, 0.0, 0.02, 0.0, 0.0, 1.0, 0.03, 0.0, 0.0, 0.0, 1.0]);
    let (model, _) = read(mirrored);
    let mirror = [
        [-1.0, 0.0, 0.0, 10.0],
        [0.0, 1.0, 0.0, 20.0],
        [0.0, 0.0, 1.0, 30.0],
    ];
    assert!(model
        .ir
        .model
        .occurrences
        .iter()
        .any(|occurrence| occurrence
            .transform
            .is_some_and(|transform| transform.affine_rows() == mirror)));
}

#[test]
fn assembly_decode_keeps_the_nested_source_layers() {
    let (model, _) = read(definition());
    assert!(model
        .ir
        .source
        .as_ref()
        .and_then(|source| source.dialects())
        .is_some_and(|layers| layers.iter().any(|m| m.format() == "step")));
}
#[test]
fn repeated_and_conflicting_element_ids_decode_once_with_a_loss() {
    for element in [
        json!({"id":"studio","type":"PARTSTUDIO"}),
        json!({"id":"studio","type":"ASSEMBLY"}),
        json!({"id":"assembly","type":"PARTSTUDIO"}),
    ] {
        let bytes = edited(definition(), |members| {
            members["manifest.json"]["elements"]
                .as_array_mut()
                .unwrap()
                .push(element.clone());
        });
        let (model, report) = decode(&bytes);
        assert_eq!(model.ir.geometry.bodies.len(), 1, "{element}");
        assert_eq!(model.ir.model.occurrences.len(), 2, "{element}");
        assert_eq!(
            count(
                &report,
                "onshape/assembly.record-repeated",
                "element id repeats at position ",
                Charge::Note
            ),
            1,
            "{element}"
        );
    }
}
#[test]
fn a_repeated_record_charges_only_when_its_content_differs() {
    let code = "onshape/assembly.record-repeated";
    let mut definition = nested();
    let mut sub = definition["subAssemblies"][0].clone();
    let mut row = definition["parts"][0].clone();
    sub["documentMicroversion"] = json!("microversion");
    sub["configuration"] = json!("");
    row["documentMicroversion"] = json!("microversion");
    row["configuration"] = json!("");
    for record in [sub.clone(), definition["subAssemblies"][0].clone()] {
        definition["subAssemblies"]
            .as_array_mut()
            .unwrap()
            .push(record);
    }
    for record in [row.clone(), definition["parts"][0].clone()] {
        definition["parts"].as_array_mut().unwrap().push(record);
    }
    let (_, report) = read(definition);
    assert_eq!(count(&report, code, "", Charge::Note), 0);
    assert_eq!(
        count(
            &report,
            "onshape/assembly.reference-unresolved",
            "",
            Charge::Any
        ),
        0
    );
    let mut definition = nested();
    sub["instances"] = json!([part("first")]);
    row["name"] = json!("other name");
    definition["subAssemblies"]
        .as_array_mut()
        .unwrap()
        .push(sub);
    definition["parts"].as_array_mut().unwrap().push(row);
    let (_, report) = read(definition);
    assert_eq!(
        count(
            &report,
            code,
            "subassembly definition repeats",
            Charge::Note
        ),
        1
    );
    assert_eq!(
        count(&report, code, "part identity repeats", Charge::Note),
        1
    );
}
#[test]
fn repeated_records_with_other_content_keep_the_first_under_a_pinned_decode() {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    let mut definition = nested();
    let mut sub = definition["subAssemblies"][0].clone();
    sub["instances"] = json!([part("first")]);
    let mut row = definition["parts"][0].clone();
    row["name"] = json!("other name");
    definition["subAssemblies"]
        .as_array_mut()
        .unwrap()
        .push(sub);
    definition["parts"].as_array_mut().unwrap().push(row);
    let bytes = edited(definition, |members| {
        members["manifest.json"]["elements"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"studio","type":"ASSEMBLY"}));
    });
    let mut options = DecodeOptions::default();
    options.strictness.pinned = true;
    let result = crate::test_support::codec()
        .decode(&mut std::io::Cursor::new(bytes), &options)
        .expect("a pinned decode admits repeated records that the specification reads");
    let (first, _) = read(nested());
    assert_eq!(result.ir().model.occurrences, first.ir.model.occurrences);
    assert_eq!(
        result.ir().model.product_definitions,
        first.ir.model.product_definitions
    );
    let losses = &result.report().losses;
    assert!(!losses
        .iter()
        .any(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code)));
    let repeated: Vec<_> = losses
        .iter()
        .filter(|loss| loss.code.to_string() == "onshape/assembly.record-repeated")
        .collect();
    assert_eq!(repeated.len(), 3, "{repeated:?}");
    assert!(repeated.iter().all(
        |loss| loss.severity == cadmpeg_ir::report::Severity::Warning
            && loss.message.contains("with different content")
    ));
}
#[test]
fn a_subassembly_without_instances_charges_its_own_code() {
    let mut definition = nested();
    definition["subAssemblies"][0]
        .as_object_mut()
        .unwrap()
        .remove("instances");
    let (_, report) = read(definition);
    assert_eq!(
        count(
            &report,
            "onshape/assembly.instances-missing",
            "no instances field",
            Charge::Note
        ),
        1
    );
    assert_eq!(
        count(
            &report,
            "onshape/assembly.record-unsupported",
            "no instances field",
            Charge::Any
        ),
        0
    );
}
#[test]
fn an_omitted_or_empty_document_and_microversion_bind_like_the_pinned_ones() {
    for (field, value) in [
        ("documentId", None),
        ("documentId", Some("")),
        ("documentMicroversion", Some("")),
    ] {
        let mut definition = definition();
        let instance = definition["rootAssembly"]["instances"][1]
            .as_object_mut()
            .unwrap();
        match value {
            Some(value) => instance.insert(field.into(), json!(value)),
            None => instance.remove(field),
        };
        let (model, report) = read(definition);
        assert_eq!(parts(&model), 1, "{field} {value:?}");
        assert_eq!(
            count(
                &report,
                "onshape/assembly.reference-unresolved",
                "",
                Charge::Any
            ),
            0,
            "{field} {value:?}"
        );
        let bound = model
            .ir
            .model
            .product_definitions
            .iter()
            .filter(|product| product.id.as_str().contains("part:") && !product.bodies.is_empty())
            .count();
        assert_eq!(bound, 1, "{field} {value:?}");
    }
}
#[test]
fn several_part_studios_keep_each_source_on_its_definition() {
    let (model, _) = decode(&bundle_with_studios(definition(), true));
    let sources = model
        .ir
        .model
        .product_definitions
        .iter()
        .filter_map(|product| match &product.storage {
            cadmpeg_ir::products::Storage::File {
                document,
                source: Some(_),
            } => document.path.as_ref().map(|path| path.as_str().to_owned()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(sources.len(), 2, "{sources:?}");
    assert!(sources
        .iter()
        .any(|path| path == "partstudios/studio/export.step"));
    assert!(sources
        .iter()
        .any(|path| path == "partstudios/other/export.step"));
}
#[test]
fn an_off_switch_governs_only_the_limit_it_names() {
    for (parameters, expected, absent) in [
        (
            json!([{"parameterId":"minimumLimitEnabled","value":false},{"parameterId":"maximumLimit","value":1.0}]),
            Some("maximumLimit"),
            vec!["minimumLimit"],
        ),
        (
            json!([{"parameterId":"limitsEnabled","value":false},{"parameterId":"maximumLimit","value":1.0},{"parameterId":"offsetEnabled","value":true}]),
            None,
            vec!["maximumLimit", "offsetEnabled"],
        ),
        (
            json!([{"parameterId":"offsetEnabled","value":false},{"parameterId":"limitMaximum","value":1.0}]),
            Some("limitMaximum"),
            vec!["offsetEnabled"],
        ),
        (
            json!([{"parameterId":"enableMinimumLimitValue","value":false},{"parameterId":"minimumLimit","value":1.0},{"parameterId":"maximumLimit","value":2.0}]),
            Some("maximumLimit"),
            vec!["minimumLimit", "enableMinimumLimitValue"],
        ),
        (
            json!([{"parameterId":"minimumLimitEnabled","value":false},{"parameterId":"minimumLimitValue","value":1.0},{"parameterId":"maximumLimitValue","value":2.0}]),
            Some("maximumLimitValue"),
            vec!["minimumLimitValue"],
        ),
        (
            json!([{"parameterId":"limitsEnabled","value":false},{"parameterId":"offsetDistance","value":1.0}]),
            Some("offsetDistance"),
            vec!["limitsEnabled"],
        ),
        (
            json!([{"parameterId":"limitsEnabled","value":true},{"parameterId":"minimumLimitEnabled","value":true}]),
            None,
            vec!["limitsEnabled", "minimumLimitEnabled"],
        ),
    ] {
        let mut definition = definition();
        definition["rootAssembly"]["features"] = json!([mate("nativeMate", "REVOLUTE")]);
        let bytes = edited(definition, |members| {
            members["assemblies/assembly/features.json"]["features"] =
                json!([{"featureId":"nativeMate","parameters":parameters}]);
        });
        let (_, report) = decode(&bytes);
        let code = "onshape/assembly.mate-limits-unresolved";
        assert_eq!(
            count(&report, code, "", Charge::Note),
            usize::from(expected.is_some()),
            "{parameters}"
        );
        if let Some(id) = expected {
            assert_eq!(count(&report, code, id, Charge::Note), 1, "{parameters}");
        }
        for id in absent {
            assert_eq!(
                count(&report, code, id, Charge::Note),
                0,
                "{id} {parameters}"
            );
        }
    }
}
#[test]
fn frame_assumption_is_charged_below_a_direct_child_only() {
    let code = "onshape/assembly.mate-frame-assumed";
    let (_, report) = read(nested());
    assert_eq!(count(&report, code, "", Charge::Note), 0);
    let mut definition = nested();
    let mut deep = mate("deepMate", "FASTENED");
    for entity in deep["featureData"]["matedEntities"].as_array_mut().unwrap() {
        entity["matedOccurrence"] = json!(["sub", "first"]);
    }
    definition["rootAssembly"]["features"] = json!([deep]);
    let (_, report) = read(definition);
    assert_eq!(count(&report, code, "", Charge::Note), 1);
}
#[test]
fn transform_bottom_row_must_be_the_affine_row() {
    for row in [[0., 0., 0., 2.], [0., 0., 1., 1.], [1., 0., 0., 1.]] {
        let mut definition = definition();
        let mut transform = placement(0.03, 0.04);
        for (slot, value) in row.iter().enumerate() {
            transform[12 + slot] = json!(value);
        }
        definition["rootAssembly"]["occurrences"][1]["transform"] = transform;
        let (model, report) = read(definition);
        let second = model
            .ir
            .model
            .occurrences
            .iter()
            .find(|o| o.name.as_deref() == Some("second"))
            .unwrap();
        assert!(second.transform.is_none(), "{row:?}");
        assert_eq!(
            count(
                &report,
                "onshape/assembly.record-unsupported",
                "transform bottom row is invalid",
                Charge::Note
            ),
            1,
            "{row:?}"
        );
    }
}
#[test]
fn mated_frames_must_be_proper_rigid() {
    for (axis, value) in [
        ("xAxis", json!([2., 0., 0.])),
        ("zAxis", json!([0., 0., -1.])),
        ("yAxis", json!([1., 0., 0.])),
    ] {
        let mut definition = definition();
        let mut feature = mate("badMate", "REVOLUTE");
        feature["featureData"]["matedEntities"][0]["matedCS"][axis] = value;
        definition["rootAssembly"]["features"] = json!([feature]);
        let (model, report) = read(definition);
        assert!(joint_features(&model.ir).is_empty(), "{axis}");
        assert_eq!(grounded_ids(&model.ir).len(), 1, "{axis}");
        assert_eq!(
            count(
                &report,
                "onshape/assembly.mate-unsupported",
                "proper rigid frame",
                Charge::Note
            ),
            1,
            "{axis}"
        );
    }
}
#[test]
fn the_root_definition_states_the_bundle_document() {
    let (model, _) = read(definition());
    let root = model
        .ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .unwrap();
    assert_eq!(
        root.storage,
        cadmpeg_ir::products::Storage::File {
            document: cadmpeg_ir::ExternalDocument {
                version: cadmpeg_core::text::NonBlankString::new("microversion"),
                ..cadmpeg_ir::ExternalDocument::document_id("document").with_object("assembly")
            },
            source: None,
        }
    );
}
#[test]
fn a_part_of_another_microversion_names_it_as_an_unread_external_target() {
    let mut definition = definition();
    definition["rootAssembly"]["instances"][0]["documentMicroversion"] = json!("earlier");
    let (model, _) = read(definition);
    let external = model
        .ir
        .model
        .product_definitions
        .iter()
        .find(|definition| {
            matches!(
                definition.storage,
                cadmpeg_ir::products::Storage::External(_)
            )
        })
        .unwrap();
    assert_eq!(
        external.storage,
        cadmpeg_ir::products::Storage::External(cadmpeg_ir::ExternalDocument {
            version: cadmpeg_core::text::NonBlankString::new("earlier"),
            ..cadmpeg_ir::ExternalDocument::document_id("document").with_object("studio")
        })
    );
    assert_eq!(
        external.unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
}

#[test]
fn stored_mate_limits_keep_bounds_and_source_parameters() {
    use cadmpeg_ir::design::ops::shared::JointKind;
    for (kind, enabled, names, expected, unresolved) in [
        (
            "REVOLUTE",
            true,
            vec![("limitAxialZMin", false), ("limitAxialZMax", false)],
            2,
            false,
        ),
        (
            "SLIDER",
            true,
            vec![("limitZMin", true), ("limitZMax", false)],
            1,
            false,
        ),
        (
            "CYLINDRICAL",
            true,
            vec![("limitZMin", false), ("limitAxialZMax", false)],
            2,
            false,
        ),
        (
            "PLANAR",
            true,
            vec![
                ("limitXMin", false),
                ("limitYMax", false),
                ("limitAxialZMax", false),
            ],
            3,
            false,
        ),
        (
            "PIN_SLOT",
            true,
            vec![("limitXMin", false), ("limitAxialZMax", false)],
            2,
            false,
        ),
        ("REVOLUTE", false, vec![("limitAxialZMin", false)], 0, false),
        (
            "REVOLUTE",
            true,
            vec![("limitXMin", false), ("limitYMax", false)],
            0,
            false,
        ),
        (
            "BALL",
            true,
            vec![("limitEulerConeAngleMax", false)],
            0,
            true,
        ),
    ] {
        let mut parameters = vec![
            json!({"btType":"BTMParameterBoolean-144", "parameterId":"limitsEnabled", "value":enabled}),
        ];
        for (name, is_null) in names {
            let angle = name.contains("Axial") || name.contains("Angle");
            let value = if name == "limitXMin" { 0.0 } else { 0.5 };
            parameters.push(json!({"btType":"BTMParameterNullableQuantity-807", "parameterId":name,
                "isNull":is_null, "nullValue": if name.ends_with("Min") {"No minimum"} else {"No maximum"},
                "expression":format!("{value}*{}", if angle {"rad"} else {"mm"}), "value":value, "units":""}));
        }
        let mut source = definition();
        source["rootAssembly"]["features"] = json!([mate("limited", kind)]);
        let bytes = edited(source, |members| {
            members["assemblies/assembly/features.json"]["features"] =
                json!([{"featureId":"limited","parameters":parameters}]);
        });
        let (model, report) = decode(&bytes);
        assert_eq!(
            count(
                &report,
                "onshape/assembly.mate-limits-unresolved",
                "",
                Charge::Any
            ),
            usize::from(unresolved),
            "{kind}"
        );
        assert_eq!(
            count(
                &report,
                "onshape/assembly.mate-limits-assumed",
                "",
                Charge::Any
            ),
            usize::from(expected != 0),
            "{kind}"
        );
        let joints = joint_features(&model.ir);
        let JointKind::Motion { limits, .. } = &joint_of(joints[0]).kind else {
            panic!()
        };
        assert_eq!(model.ir.design.parameters.len(), expected, "{kind}");
        assert_eq!(limits.is_empty(), expected == 0, "{kind}");
    }
}

#[test]
fn enabled_unknown_switch_and_unrelated_parameter_report_unresolved_limits() {
    for (parameters, expected) in [
        (
            json!([{"parameterId":"enableAngularOffset","value":true}]),
            "enableAngularOffset",
        ),
        (
            json!([{"parameterId":"limitsEnabled","value":false},{"parameterId":"customLimitStiffness","value":5.0}]),
            "customLimitStiffness",
        ),
    ] {
        let mut def = definition();
        def["rootAssembly"]["features"] = json!([mate("nativeMate", "REVOLUTE")]);
        let bytes = edited(def, |members| {
            members["assemblies/assembly/features.json"]["features"] =
                json!([{"featureId":"nativeMate","parameters":parameters}]);
        });
        let (_, report) = decode(&bytes);
        assert_eq!(
            count(
                &report,
                "onshape/assembly.mate-limits-unresolved",
                expected,
                Charge::Note
            ),
            1,
            "{parameters}: {:?}",
            report.losses()
        );
    }
}

#[test]
fn a_component_that_states_only_triangles_counts_as_transferred_geometry() {
    let tetrahedron = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('tessellated part'),'2;1');
FILE_NAME('part','2026-11-16T00:00:00',('cadmpeg'),('cadmpeg'),'cadmpeg-step','','');
FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));
ENDSEC;
DATA;
#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#2=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)) REPRESENTATION_CONTEXT('model','3D'));
#11=COORDINATES_LIST('corners',4,((0.,0.,0.),(10.,0.,0.),(0.,10.,0.),(0.,0.,10.)));
#12=TRIANGULATED_SURFACE_SET('tetrahedron',#11,4,(),(),((1,3,2),(1,2,4),(2,3,4),(3,1,4)));
#13=TESSELLATED_SHAPE_REPRESENTATION('mesh',(#12),#2);
#20=APPLICATION_CONTEXT('managed model based 3d engineering');
#21=PRODUCT_CONTEXT('',#20,'mechanical');
#22=PRODUCT('tetrahedron','tetrahedron','',(#21));
#23=PRODUCT_DEFINITION_FORMATION('','',#22);
#24=PRODUCT_DEFINITION_CONTEXT('part definition',#20,'design');
#25=PRODUCT_DEFINITION('design','',#23,#24);
#26=PRODUCT_DEFINITION_SHAPE('','',#25);
#27=SHAPE_DEFINITION_REPRESENTATION(#26,#13);
ENDSEC;
END-ISO-10303-21;
";
    let members = json!({
        "manifest.json":{"schema":"dutchman.onshape-bundle/1","document":{"id":"document","microversion":"microversion"},"root_element":"assembly","elements":[{"id":"assembly","type":"ASSEMBLY"},{"id":"studio","type":"PARTSTUDIO"}]},
        "assemblies/assembly/definition.json":{"rootAssembly":{"instances":[],"occurrences":[],"features":[]},"subAssemblies":[],"parts":[]},
        "assemblies/assembly/features.json":{"features":[]},
        "partstudios/studio/features.json":{"features":[]},
        "partstudios/studio/bodydetails/index.json":[]
    });
    let (model, _) = decode(&pack_studio(&members, tetrahedron.as_bytes(), None));
    assert!(model.ir.geometry.bodies.is_empty());
    assert!(!model.ir.model.tessellations.is_empty());
    assert!(model.body.transfer.geometry_transferred());
}

#[test]
fn duplicate_mate_and_occurrence_name_first_position_and_code() {
    let mut def = definition();
    let occ = json!({"path":["occ1"],"transform":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]});
    def["rootAssembly"]["occurrences"] = json!([occ.clone(), occ]);
    let m = mate("dupMate", "REVOLUTE");
    def["rootAssembly"]["features"] = json!([m.clone(), m]);
    let bytes = edited(def, |_| {});
    let (_, report) = decode(&bytes);
    let losses = report.losses();
    assert!(
        losses.iter().any(|l| {
            l.code.as_deref() == Some("onshape/assembly.record-repeated")
                && l.detail.contains("mate identity repeats")
                && l.detail.contains("first declared at")
                && l.detail.contains("/features/0")
        }),
        "{losses:?}"
    );
    assert!(
        losses.iter().any(|l| {
            l.code.as_deref() == Some("onshape/assembly.record-repeated")
                && l.detail.contains("occurrence path repeats")
                && l.detail.contains("first declared at")
                && l.detail.contains("/occurrences/0")
        }),
        "{losses:?}"
    );
}
