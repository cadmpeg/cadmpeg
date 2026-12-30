// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::serde_erase::json;
use cadmpeg_test_support::ids::mint;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::report::check::Check;
use cadmpeg_test_support::EditableDecodeResult;

use super::*;
use crate::decode::section::test_support::section;

fn feature_id(key: u32) -> FeatureId {
    FeatureId::mint(format!("creo:model:feature#{key}")).expect("feature id")
}

fn record(key: u32, operation: Operation) -> FeatureRecord {
    FeatureRecord {
        name: Some(format!("Feature {key}")),
        native_ref: Some(format!("creo:featdefs:feature_definition#{key}")),
        ..FeatureRecord::new(feature_id(key), operation)
    }
}

fn unread() -> Operation {
    Operation::Native {
        kind: "Future Feature".to_owned(),
    }
}

fn body(key: &str) -> cadmpeg_ir::topology::Body {
    json::from_value(cadmpeg_core::json!({
        "id": format!("creo:visibgeom:body#{key}"),
        "kind": "solid",
    }))
    .expect("body")
}

fn part(bodies: &[&str]) -> (CadIr, ProductDefinitionId) {
    let mut ir = CadIr::empty();
    ir.geometry.bodies = bodies.iter().map(|key| body(key)).collect();
    let definition = crate::decode::with_service_context(|ctx| {
        crate::decode::root_definition(ctx, &mut ir).map(|root| root.id.clone())
    })
    .expect("root definition");
    (ir, definition)
}

fn feature_carriers(records: Vec<FeatureRecord>) -> SourceUnitCarriers {
    let mut carriers = SourceUnitCarriers::default();
    for record in records {
        carriers.admit_feature(record);
    }
    carriers
}

fn project_model(
    records: Vec<FeatureRecord>,
    sections: Vec<crate::decode::section::Section>,
) -> (CadIr, Vec<LossNote>) {
    let carriers = &mut feature_carriers(records);
    let (mut ir, definition) = part(&["1"]);
    for section in sections {
        carriers.admit_section(section);
    }
    let mut losses = Vec::new();
    crate::decode::with_service_context(|ctx| {
        project(
            ctx,
            &crate::test_support::empty_container_scan(),
            carriers,
            &mut ir,
            &definition,
            &mut losses,
        )
    })
    .expect("projection");
    let findings = cadmpeg_check::validate::validate_neutral(&ir)
        .expect("validation")
        .findings
        .into_iter()
        .filter(|finding| finding.check == Check::Design)
        .filter(|finding| finding.rule.as_str() != "design.native-ref-does-not-resolve")
        .map(|finding| finding.message)
        .collect::<Vec<_>>();
    assert!(findings.is_empty(), "{findings:?}");
    (ir, losses)
}

fn stated(ir: &CadIr, key: u32) -> &Feature {
    ir.design
        .features
        .iter()
        .find(|feature| feature.id == feature_id(key))
        .expect("projected feature")
}

#[test]
fn the_timeline_lists_the_records_in_their_order() {
    let (ir, _) = project_model(vec![record(40, unread()), record(1, unread())], Vec::new());
    let scope = &ir.design.scopes[0];
    assert_eq!(scope.roots.len(), 1);
    let [Container::Ordered {
        kind: OrderedKind::Timeline,
        members,
        rollback,
        ..
    }] = ir.design.containers.as_slice()
    else {
        panic!("no timeline: {:?}", ir.design.containers);
    };
    assert_eq!(
        *members,
        [40, 1].map(|key| Member::Feature(feature_id(key)))
    );
    assert_eq!(*rollback, None, "the decoder reads no insert position");
    assert_eq!(scope.current.len(), 1);
    assert_eq!(
        scope.current[0].at,
        Position::After(Member::Container(scope.roots[0].clone()))
    );
    assert_eq!(scope.current[0].bodies, [ir.geometry.bodies[0].id.clone()]);
    let feature = stated(&ir, 40);
    assert_eq!(feature.name.as_deref(), Some("Feature 40"));
    assert_eq!(
        feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some("creo:featdefs:feature_definition#40")
    );
    assert_eq!(
        feature.suppressed, None,
        "the decoder does not read Creo suppression"
    );
}

#[test]
fn the_one_feature_that_consumes_a_section_owns_it() {
    use crate::decode::operation::{Effect, Extrude, Profile, Travel};
    let sketch = mint::<SketchId>("creo:model:sketch#917");
    let unlisted = mint::<FeatureId>("creo:model:sketch_feature#917");
    let extrude = Operation::Extrude(Extrude {
        measured_from_section: false,
        profile: Profile::Sketch(sketch.clone()),
        travel: Travel::Unread,
        extent: None,
        effect: Effect::Unread,
        solid: None,
    });
    let records = |count: u32| {
        (40..40 + count)
            .map(|key| record(key, extrude.clone()))
            .collect()
    };
    let sections = || vec![section(&sketch, Vec::new(), Vec::new())];
    let (ir, _) = project_model(records(1), sections());
    assert_eq!(ir.design.sketches[0].owner, feature_id(40));
    assert_eq!(ir.design.features.len(), 1);
    let (ir, _) = project_model(records(2), sections());
    assert_eq!(ir.design.sketches[0].owner, unlisted);
    let FeatureOperation::Extrude(extrude) = &stated(&ir, 40).definition.operation else {
        panic!("extrude");
    };
    assert!(matches!(extrude.profile.picks, Picks::Unread));
    assert!(extrude.profile.native.is_some());
}

#[test]
fn fixture_decodes_state_a_scope_that_passes_the_design_checks() {
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/fixtures");
    let mut paths = std::fs::read_dir(&fixtures)
        .expect("fixture directory")
        .map(|entry| entry.expect("fixture entry").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "prt"))
        .collect::<Vec<_>>();
    paths.sort();
    assert!(!paths.is_empty());
    for path in paths {
        let bytes = std::fs::read(&path).expect("fixture bytes");
        let result = crate::CreoCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("fixture decode");
        let result = EditableDecodeResult::from(result);
        let ir = result.ir();
        if ir.design == CadIr::empty().design {
            continue;
        }
        assert_eq!(ir.design.scopes.len(), 1, "{}", path.display());
        assert_eq!(
            ir.design.scopes[0].definition.as_str(),
            "creo:model:product_definition#root"
        );
        for sketch in &ir.design.sketches {
            assert!(
                ir.design
                    .features
                    .iter()
                    .any(|feature| feature.id == sketch.owner),
                "{}: {} has no owner",
                path.display(),
                sketch.id
            );
        }
        let findings = cadmpeg_check::validate::validate_neutral(ir)
            .expect("validation")
            .findings
            .into_iter()
            .filter(|finding| finding.check == Check::Design)
            .map(|finding| finding.message)
            .collect::<Vec<_>>();
        assert!(findings.is_empty(), "{}: {findings:?}", path.display());
        for face in &ir.geometry.faces {
            if crate::identity::numbered_identity(face.id.as_str(), names::FACE).is_some() {
                let entity = cadmpeg_ir::design::refs::EntityRef::Face(face.id.clone());
                assert!(
                    ir.design.names.entries().contains_key(&entity),
                    "{}: {} has no name entry",
                    path.display(),
                    face.id
                );
            }
        }
    }
}

#[test]
fn the_boolean_the_decoder_infers_and_the_order_it_infers_are_marked() {
    use crate::decode::operation::{Effect, Extrude, Profile, Revolve, Travel};
    let extrude = |effect| {
        Operation::Extrude(Extrude {
            measured_from_section: false,
            profile: Profile::Unread,
            travel: Travel::Unread,
            extent: None,
            effect,
            solid: None,
        })
    };
    let revolve = Operation::Revolve(Revolve {
        profile: Profile::Unread,
        axis: None,
        angle: None,
        effect: Effect::Join,
        solid: None,
    });
    let records = vec![
        record(1, extrude(Effect::NewBody)),
        record(2, revolve),
        record(3, extrude(Effect::Cut)),
        record(4, extrude(Effect::Unread)),
    ];
    let carriers = feature_carriers(records.clone());
    let (ir, _) = project_model(records, Vec::new());
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.operations = (1..=4)
        .map(|feature_id| crate::feature::operations::FeatureOperation {
            feature_id,
            kind: crate::feature::operations::OperationKind::Native,
            name: crate::feature::operations::OperationName::Derived,
            recipe: crate::feature::operations::RecipeResolution::None,
            display_state_conflict: false,
            depdb: None,
            offset: 0,
        })
        .collect();
    let marks = |scan: &ContainerScan| {
        let mut annotations = AnnotationBuilder::new();
        mark_inferred(scan, &carriers, &ir, &mut annotations).expect("marks");
        let annotations = annotations.build();
        let unresolved =
            cadmpeg_check::validate::validate_neutral_with_annotations(&ir, &annotations)
                .expect("validation")
                .findings
                .into_iter()
                .filter(|finding| finding.check == Check::Annotations)
                .map(|finding| finding.message)
                .collect::<Vec<_>>();
        assert!(unresolved.is_empty(), "{unresolved:?}");
        annotations
            .exactness()
            .iter()
            .flat_map(|(key, note)| {
                note.fields()
                    .iter()
                    .map(|(field, mark)| (key.to_string(), field.as_str().to_owned(), *mark))
            })
            .collect::<Vec<_>>()
    };
    let boolean = |key: u32| {
        (
            feature_id(key).to_string(),
            "definition.operation.value.output.boolean".to_owned(),
            Exactness::Inferred,
        )
    };
    assert_eq!(marks(&scan), [boolean(1), boolean(2)]);
    scan.features.operations.pop();
    assert_eq!(
        marks(&scan),
        [
            boolean(1),
            boolean(2),
            (
                "creo:model:timeline#root".to_owned(),
                "value.members".to_owned(),
                Exactness::Inferred,
            ),
        ]
    );
}

#[test]
fn finished_body_proves_only_unique_surface_producers_active() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces.rows = crate::surface::rows(&[7, 0x22, 4, 1, 0, 0, 0xe3, 9, 0x22, 6, 1, 0, 0]);
    scan.surfaces.nonvisible_rows = crate::surface::rows(&[8, 0x22, 5, 1, 0, 0]);
    let records = [
        record(4, unread()),
        record(5, unread()),
        record(6, unread()),
    ];
    let timeline = records.iter().collect::<Vec<_>>();
    let names = names::Names::new(&scan, records.iter().map(|r| &r.id));
    let (mut ir, definition) = part(&["1"]);
    ir.geometry.regions.push(cadmpeg_ir::topology::Region::new(
        "creo:visibgeom:region#1".try_into().expect("region"),
        ir.geometry.bodies.first().expect("body").id.clone(),
        vec!["creo:visibgeom:shell#1".try_into().expect("shell")],
    ));
    ir.geometry.shells.push(cadmpeg_ir::topology::Shell::new(
        "creo:visibgeom:shell#1".try_into().expect("shell"),
        "creo:visibgeom:region#1".try_into().expect("region"),
    ));
    ir.geometry.faces = [7, 8]
        .into_iter()
        .map(|id| {
            json::from_value(cadmpeg_core::json!({
                "id": format!("creo:visibgeom:face#{id}"),
                "shell": "creo:visibgeom:shell#1",
                "surface": format!("creo:visibgeom:surface#{id}"),
                "sense": "forward",
                "loops": {"kind": "unspecified", "loops": []}
            }))
            .expect("face")
        })
        .collect();
    let bodies = ir
        .geometry
        .bodies
        .iter()
        .map(|b| b.id.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        active_features(&ir, &bodies, &timeline, &names),
        BTreeSet::from([feature_id(4)])
    );
    assert!(active_features(&ir, &[], &timeline, &names).is_empty());
    let shell = ir.geometry.shells.pop().expect("shell");
    assert!(active_features(&ir, &bodies, &timeline, &names).is_empty());
    ir.geometry.shells.push(shell);
    let region = ir.geometry.regions.pop().expect("region");
    assert!(active_features(&ir, &bodies, &timeline, &names).is_empty());
    ir.geometry.regions.push(region);
    let body = ir.geometry.bodies.pop().expect("body");
    assert!(active_features(&ir, &bodies, &timeline, &names).is_empty());
    ir.geometry.bodies.push(body);
    let carriers = feature_carriers(records.to_vec());
    crate::decode::with_service_context(|ctx| {
        project(ctx, &scan, &carriers, &mut ir, &definition, &mut Vec::new())
    })
    .expect("projection");
    assert_eq!(
        ir.design
            .features
            .iter()
            .map(|f| f.suppressed.clone())
            .collect::<Vec<_>>(),
        [
            Some(cadmpeg_ir::design::dimension::Dimension::Literal(false)),
            None,
            None
        ]
    );
    let repeated = [&records[0], &records[0]];
    assert!(active_features(&ir, &bodies, &repeated, &names).is_empty());
    ir.geometry.faces.clear();
    assert!(active_features(&ir, &bodies, &timeline, &names).is_empty());
}

#[test]
fn parameter_only_model_without_unit_reports_assumed_length_unit() {
    let mut scan = crate::container::scan_bytes_ok(crate::test_support::build_prt("params", &[]));
    scan.framing.principal_unit = None;
    let mut carriers = SourceUnitCarriers::default();
    carriers.admit_parameter(crate::decode::parameter::test_support::dimension(
        1,
        crate::feature::definitions::DimensionValue::Resolved(10.0),
    ));
    let (mut ir, definition) = part(&[]);
    let mut losses = Vec::new();
    crate::decode::with_service_context(|ctx| {
        project(ctx, &scan, &carriers, &mut ir, &definition, &mut losses)
    })
    .expect("project");
    assert!(
        losses.iter().any(|loss| {
            loss.code == crate::loss::CreoLossCode::GeometryLengthUnitAssumed.kind()
        }),
        "expected GeometryLengthUnitAssumed for parameter-only model without unit: {losses:?}"
    );
}

#[test]
fn legacy_length_scale_keeps_mm_value_without_assumed_unit_note() {
    let mut scan = crate::container::scan_bytes_ok(crate::test_support::build_prt("legacy", &[]));
    let scale = cadmpeg_ir::scalar::PositiveReal::new(25.4).expect("scale");
    scan.framing.principal_unit = Some(PrincipalUnitSystem::LegacyLengthScale(scale));
    let mut carriers = SourceUnitCarriers::new(Some(scale));
    carriers.admit_parameter(crate::decode::parameter::test_support::dimension(
        1,
        crate::feature::definitions::DimensionValue::Resolved(1.0),
    ));
    let (mut ir, definition) = part(&[]);
    let mut losses = Vec::new();
    crate::decode::with_service_context(|ctx| {
        project(ctx, &scan, &carriers, &mut ir, &definition, &mut losses)
    })
    .expect("project");
    let param = &ir.design.parameters[0];
    let serialized = json::to_string(&param.definition).expect("json");
    assert!(
        serialized.contains("25.4[mm]"),
        "LegacyLengthScale(25.4) must keep scaled mm value: {serialized}"
    );
    assert!(
        !losses.iter().any(|loss| {
            loss.code == crate::loss::CreoLossCode::GeometryLengthUnitAssumed.kind()
        }),
        "conflict-free LegacyLengthScale must not emit GeometryLengthUnitAssumed: {losses:?}"
    );
}

#[test]
fn only_an_assumed_hole_sense_charges_the_direction_note() {
    use crate::decode::operation::{Hole, HoleForm, HolePlacement};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::{FinitePoint3, NonzeroVector3};
    let hole = |assumed| {
        Operation::Hole(Hole {
            entry: None,
            placements: vec![HolePlacement::Directed {
                position: FinitePoint3::new(Point3::new(0., 0., 0.)).unwrap(),
                direction: NonzeroVector3::new(Vector3::new(0., 0., 1.)).unwrap(),
            }],
            direction_from_axis: assumed,
            form: HoleForm::Simple,
            diameter: None,
            depth: None,
            flat_bottom: false,
            extent: crate::decode::operation::HoleExtent::Stored,
        })
    };
    for assumed in [false, true] {
        let (_, losses) = project_model(vec![record(42, hole(assumed))], vec![]);
        assert_eq!(
            losses
                .iter()
                .any(|loss| loss.code
                    == crate::loss::CreoLossCode::FeatureHoleDirectionAssumed.kind()),
            assumed
        );
    }
}

#[test]
fn hole_depth_and_section_losses_follow_only_the_operands_used() {
    use crate::decode::operation::{Hole, HoleExtent, HoleForm};
    use crate::loss::CreoLossCode;
    use cadmpeg_ir::scalar::NonZeroLength;
    for (extent, expected) in [
        (HoleExtent::Stored, None),
        (HoleExtent::ThroughAll, None),
        (
            HoleExtent::Measured,
            Some(CreoLossCode::FeatureHoleDepthComputed),
        ),
        (
            HoleExtent::SectionLength,
            Some(CreoLossCode::FeatureHoleLengthInferred),
        ),
    ] {
        for depth in [None, NonZeroLength::new(12.0)] {
            let hole = Hole {
                entry: None,
                placements: Vec::new(),
                direction_from_axis: false,
                form: HoleForm::Simple,
                diameter: None,
                depth,
                flat_bottom: false,
                extent,
            };
            let (_, losses) = project_model(vec![record(42, Operation::Hole(hole))], vec![]);
            for code in [
                CreoLossCode::FeatureHoleDepthComputed,
                CreoLossCode::FeatureHoleLengthInferred,
            ] {
                assert_eq!(
                    losses.iter().any(|loss| loss.code == code.kind()),
                    depth.is_some() && expected == Some(code)
                );
            }
        }
    }
    for form in [
        HoleForm::Simple,
        HoleForm::Counterbore {
            diameter: None,
            depth: None,
        },
    ] {
        let unresolved = matches!(form, HoleForm::Counterbore { .. });
        let hole = Hole {
            entry: None,
            placements: Vec::new(),
            direction_from_axis: false,
            form,
            diameter: None,
            depth: None,
            flat_bottom: false,
            extent: HoleExtent::Stored,
        };
        let (_, losses) = project_model(vec![record(42, Operation::Hole(hole))], vec![]);
        assert_eq!(
            losses
                .iter()
                .any(|loss| loss.code == CreoLossCode::FeatureHoleSectionUnresolved.kind()),
            unresolved
        );
    }
}
