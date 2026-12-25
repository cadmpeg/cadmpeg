// SPDX-License-Identifier: Apache-2.0
#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::if_not_else,
    clippy::needless_pass_by_value,
    clippy::range_plus_one,
    clippy::semicolon_if_nothing_returned,
    clippy::trivially_copy_pass_by_ref
)]

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::report::Severity;

use crate::loss::F3dLossCode;

/// A report carrying the BREP-less geometry losses that `build_container_report`
/// states before the design segment is classified.
fn brep_less_geometry_report() -> cadmpeg_ir::codec::DecodeBody {
    {
        let mut body =
            cadmpeg_ir::codec::DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
                cadmpeg_core::decode::DecodeDepth::Design,
                false,
            ));
        body.losses = vec![
            F3dLossCode::GeometryNotTransferred.note("stated before classification"),
            F3dLossCode::TopologyNotTransferred.note("stated before classification"),
            F3dLossCode::MissingGeometryStream.note("stated before classification"),
        ];
        body
    }
}

/// A design whose content is sketch curves declares no body, so it has no
/// B-rep to lose: the sketch entities are its complete geometry.
#[test]
fn sketch_only_design_is_not_a_geometry_loss() {
    let mut report = brep_less_geometry_report();
    crate::decode::apply_bodyless_design_classification(
        &mut report,
        &bodyless_carriers(0, 0, 0, 13, 0),
        false,
    );
    assert!(report.transfer.geometry_transferred());
    assert!(
        report
            .losses
            .iter()
            .all(|loss| loss.severity < Severity::Error),
        "sketch-only design must not keep blocking losses: {:?}",
        report.losses
    );
    assert!(report
        .losses
        .iter()
        .any(|loss| loss.message.contains("13 sketch entity(s)")));
}

/// A reference-image timeline object is presentation content. A bodyless
/// document that contains one does not require a BREP geometry carrier.
#[test]
fn presentation_only_design_is_not_a_geometry_loss() {
    let mut report = brep_less_geometry_report();
    crate::decode::apply_bodyless_design_classification(
        &mut report,
        &bodyless_carriers(0, 0, 0, 0, 1),
        false,
    );
    assert!(report.transfer.geometry_transferred());
    assert!(
        report
            .losses
            .iter()
            .all(|loss| loss.severity < Severity::Error),
        "presentation-only design must not keep blocking losses: {:?}",
        report.losses
    );
    assert!(report.losses.iter().any(|loss| loss
        .message
        .contains("1 reference-image timeline object(s)")));
}

/// Assert that `carriers` leave the three geometry losses of the BREP-less
/// report in place.
#[track_caller]
fn assert_keeps_geometry_losses(carriers: &crate::decode::DesignCarriers) {
    let mut report = brep_less_geometry_report();
    crate::decode::apply_bodyless_design_classification(&mut report, carriers, false);
    assert!(!report.transfer.geometry_transferred());
    assert_eq!(report.losses.len(), 3);
}

/// A declared body whose BREP stream is absent is a real missing carrier. Its
/// sketches do not stand in for the solid the document says it has.
#[test]
fn a_declared_body_without_a_brep_stream_keeps_its_geometry_losses() {
    assert_keeps_geometry_losses(&bodyless_carriers(0, 0, 1, 13, 0));
}

/// A document with no sketch entities transferred nothing, so nothing settles
/// the loss. An imported drawing whose only entity the importer did not author
/// produces exactly this: a document with no body and no sketch.
#[test]
fn a_document_without_sketch_entities_keeps_its_geometry_losses() {
    assert_keeps_geometry_losses(&bodyless_carriers(0, 0, 0, 0, 0));
}

/// A present BREP stream that produced no geometry is a decode failure, not a
/// sketch-only design, however many sketches the document also carries.
#[test]
fn a_present_brep_stream_is_never_reclassified_as_sketch_only() {
    assert_keeps_geometry_losses(&bodyless_carriers(1, 0, 0, 13, 0));
}

/// A text-encoded B-rep carrier is not sketch-only, regardless of sketch count.
#[test]
fn a_text_brep_carrier_is_never_reclassified_as_sketch_only() {
    assert_keeps_geometry_losses(&bodyless_carriers(0, 2, 0, 13, 0));
}

#[test]
fn empty_model_body_ownership_is_final_without_sketch_wire_ownership() {
    let wire = crate::test_support::smbh_geometry_fixture::synthetic_wire_body_smbh();
    let archive = crate::test_support::zip_fixture::f3d_with_smbh(&wire);
    let decoded = cadmpeg_ir::codec::Codec::decode(
        &crate::F3dCodec,
        &mut std::io::Cursor::new(archive),
        &cadmpeg_ir::codec::DecodeOptions::default(),
    )
    .unwrap();
    assert!(!decoded.ir().geometry.bodies.is_empty());
    for model_body_maps_empty in [true, false] {
        let path = super::super::FinalizePath::Bodyless(super::super::DeferredBodylessInputs {
            model_body_maps_empty,
            model_body_maps_explicitly_empty: model_body_maps_empty,
            has_appearance: false,
            mesh_projection: super::super::MeshProjection {
                count: 0,
                unjoined: 0,
            },
            occurrence_losses: Vec::new(),
        });
        let bodies = path.component_bodies(&decoded.ir().geometry.bodies, false);
        if model_body_maps_empty {
            assert!(bodies.unwrap().is_empty());
        } else {
            assert!(bodies.is_none());
        }
        assert!(path
            .component_bodies(&decoded.ir().geometry.bodies, true)
            .is_none());
    }
}

#[test]
fn component_body_coverage_uses_saved_edge_origin_and_keeps_ordinary_bodies() {
    use cadmpeg_ir::ids::BodyId;
    use cadmpeg_ir::topology::{Body, BodyKind};
    let bodies = [
        ("f3d:brep:entity#1", BodyKind::Solid),
        ("f3d:brep:entity#2", BodyKind::Sheet),
        ("f3d:brep:entity#3", BodyKind::Wire),
        ("f3d:brep:saved-edge-body#4", BodyKind::Wire),
        ("f3d:brep/part.smbh/brep:saved-edge-body#5", BodyKind::Wire),
    ]
    .into_iter()
    .map(|(id, kind)| Body {
        id: BodyId::mint(id).unwrap(),
        kind,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    })
    .collect::<Vec<_>>();
    let path = super::super::FinalizePath::Geometry(super::super::GeometryIndex {
        primary_model_brep_name: "BREP.source.smbh".to_owned(),
        annotation_records: Vec::new(),
    });
    let required = path.component_bodies(&bodies, true).unwrap();
    let expected = bodies[..3]
        .iter()
        .map(|body| body.id.clone())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(required, expected);
    assert_eq!(bodies.len(), 5);
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry.bodies.extend(bodies);
    let loss = super::super::saved_free_edge_bodies_loss(&ir).unwrap();
    assert!(loss.message.starts_with("2 saved free-edge bodies"));
    let definition: cadmpeg_ir::products::ProductDefinition =
        json::from_value(cadmpeg_core::json!({
            "id": "f3d:design:product-definition#1", "kind": "part", "bodies": [], "bom_properties": {}, "storage": {"kind": "embedded"}, "occurrences": [], "instance_bodies": []
        }))
        .unwrap();
    ir.model.product_definitions.push(definition);
    let loss = super::super::saved_free_edge_bodies_loss(&ir).unwrap();
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::SavedFreeEdgeBodyUnowned.kind()
    );
    assert!(loss.message.starts_with("2 saved free-edge bodies"));
    ir.model.product_definitions[0].bodies = ir.geometry.bodies[3..]
        .iter()
        .map(|body| body.id.clone())
        .collect();
    assert!(super::super::saved_free_edge_bodies_loss(&ir).is_none());
}

fn bodyless_carriers(
    selected_brep_streams: usize,
    text_brep_streams: usize,
    declared_bodies: usize,
    sketch_entities: usize,
    reference_images: usize,
) -> crate::decode::DesignCarriers {
    crate::decode::DesignCarriers {
        paramesh_entries: 0,
        selected_brep_streams,
        text_brep_streams,
        declared_bodies,
        sketch_entities,
        reference_images,
        ..mesh_only_carriers()
    }
}

/// Carriers of a Design asset with one `.paramesh` entry and nothing else.
fn mesh_only_carriers() -> crate::decode::DesignCarriers {
    crate::decode::DesignCarriers {
        decoded_meshes: 0,
        unjoined_mesh_containers: 0,
        paramesh_entries: 1,
        brep_entries: 0,
        current_brep_streams: 0,
        selected_brep_streams: 0,
        model_body_maps_explicitly_empty: false,
        text_brep_streams: 0,
        declared_bodies: 0,
        sketch_entities: 0,
        reference_images: 0,
        rolled_back_scopes: 0,
        design_records: 0,
        design_decoded: true,
        xref_unparsed: false,
    }
}

fn has_code(report: &cadmpeg_ir::codec::DecodeBody, code: F3dLossCode) -> bool {
    report.losses.iter().any(|loss| loss.code == code.kind())
}

fn mesh_only_loss_names(report: &cadmpeg_ir::codec::DecodeBody, containers: &str) -> bool {
    report.losses.iter().any(|loss| {
        loss.code == F3dLossCode::MeshOnlyDesignUntransferred.kind()
            && loss.severity == Severity::Error
            && loss.message.contains(containers)
    })
}

fn classify(
    carriers: &crate::decode::DesignCarriers,
    assembly: bool,
) -> cadmpeg_ir::codec::DecodeBody {
    let mut report = brep_less_geometry_report();
    crate::decode::apply_carrier_classification(&mut report, carriers, assembly);
    report
}

/// A mesh-only design whose mesh does not decode keeps its geometry losses and
/// names its mesh containers, whatever sketches it also carries.
#[test]
fn an_undecoded_mesh_only_design_with_a_sketch_names_its_mesh_containers() {
    let mut report = brep_less_geometry_report();
    report
        .losses
        .push(F3dLossCode::MeshContainerUndecoded.note("charged by the mesh decode"));
    let carriers = crate::decode::DesignCarriers {
        sketch_entities: 25,
        ..mesh_only_carriers()
    };
    crate::decode::apply_carrier_classification(&mut report, &carriers, false);
    assert!(!report.transfer.geometry_transferred());
    assert!(!has_code(&report, F3dLossCode::BodylessDesignCarrier));
    assert!(has_code(&report, F3dLossCode::MeshContainerUndecoded));
    assert!(has_code(&report, F3dLossCode::GeometryNotTransferred));
    assert!(mesh_only_loss_names(
        &report,
        "1 of its mesh geometry container(s)"
    ));
    assert_eq!(report.losses.len(), 5);
}

#[test]
fn an_undecoded_mesh_only_design_reports_every_mesh_container() {
    let report = classify(
        &crate::decode::DesignCarriers {
            paramesh_entries: 2,
            ..mesh_only_carriers()
        },
        false,
    );
    assert!(!report.transfer.geometry_transferred());
    assert_eq!(report.losses.len(), 4);
    assert!(mesh_only_loss_names(
        &report,
        "2 of its mesh geometry container(s)"
    ));
}

/// A decoded container that no Design mesh body joins holds no current mesh
/// body, so it does not count toward a mesh-only design.
#[test]
fn unjoined_mesh_containers_keep_the_sketch_only_classification() {
    let report = classify(
        &crate::decode::DesignCarriers {
            unjoined_mesh_containers: 1,
            sketch_entities: 25,
            ..mesh_only_carriers()
        },
        false,
    );
    assert!(report.transfer.geometry_transferred());
    assert!(has_code(&report, F3dLossCode::BodylessDesignCarrier));
    assert!(!has_code(&report, F3dLossCode::MeshOnlyDesignUntransferred));
    let report = classify(
        &crate::decode::DesignCarriers {
            paramesh_entries: 2,
            unjoined_mesh_containers: 1,
            ..mesh_only_carriers()
        },
        false,
    );
    assert!(mesh_only_loss_names(
        &report,
        "1 of its mesh geometry container(s)"
    ));
}

#[test]
fn a_design_without_mesh_containers_keeps_its_sketch_only_classification() {
    let report = classify(
        &crate::decode::DesignCarriers {
            paramesh_entries: 0,
            sketch_entities: 25,
            ..mesh_only_carriers()
        },
        false,
    );
    assert!(report.transfer.geometry_transferred());
    assert!(has_code(&report, F3dLossCode::BodylessDesignCarrier));
    assert!(!has_code(&report, F3dLossCode::MeshOnlyDesignUntransferred));
}

#[test]
fn a_mesh_container_beside_a_brep_stream_keeps_the_brep_classification() {
    let report = classify(
        &crate::decode::DesignCarriers {
            brep_entries: 1,
            current_brep_streams: 1,
            selected_brep_streams: 1,
            sketch_entities: 25,
            ..mesh_only_carriers()
        },
        false,
    );
    assert!(!report.transfer.geometry_transferred());
    assert_eq!(report.losses.len(), 3);
}

#[test]
fn a_mesh_container_beside_a_text_brep_stream_keeps_the_brep_classification() {
    let report = classify(
        &crate::decode::DesignCarriers {
            brep_entries: 1,
            text_brep_streams: 1,
            sketch_entities: 25,
            ..mesh_only_carriers()
        },
        false,
    );
    assert!(!report.transfer.geometry_transferred());
    assert_eq!(report.losses.len(), 3);
}

/// A BREP entry whose payload did not open is still a stored BREP entry.
#[test]
fn a_mesh_container_beside_an_unopened_brep_entry_keeps_the_bodyless_classification() {
    let report = classify(
        &crate::decode::DesignCarriers {
            brep_entries: 1,
            sketch_entities: 25,
            ..mesh_only_carriers()
        },
        false,
    );
    assert!(has_code(&report, F3dLossCode::BodylessDesignCarrier));
    assert!(!has_code(&report, F3dLossCode::MeshOnlyDesignUntransferred));
}

/// An assembly's geometry is its external references; its classification
/// owns the report.
#[test]
fn an_assembly_with_a_mesh_container_keeps_its_report() {
    let report = classify(&mesh_only_carriers(), true);
    assert_eq!(report.losses.len(), 3);
    assert!(!has_code(&report, F3dLossCode::MeshOnlyDesignUntransferred));
}

/// A mesh-only design whose mesh decodes transfers its geometry as
/// tessellation.
#[test]
fn a_decoded_mesh_only_design_transfers_its_geometry() {
    let report = classify(
        &crate::decode::DesignCarriers {
            decoded_meshes: 1,
            ..mesh_only_carriers()
        },
        false,
    );
    assert!(report.transfer.geometry_transferred());
    assert_eq!(report.losses.len(), 1);
    assert!(has_code(&report, F3dLossCode::MeshVertexPrecisionReduced));
}

/// Carriers of a part whose modern model-body maps are explicitly empty and
/// whose snapshot BREP stream holds no model body.
fn empty_design_carriers() -> crate::decode::DesignCarriers {
    crate::decode::DesignCarriers {
        paramesh_entries: 0,
        brep_entries: 1,
        current_brep_streams: 1,
        model_body_maps_explicitly_empty: true,
        ..mesh_only_carriers()
    }
}

#[test]
fn explicitly_empty_model_maps_without_carriers_make_an_empty_design() {
    let report = classify(&empty_design_carriers(), false);
    assert!(report.transfer.geometry_transferred());
    assert!(has_code(&report, F3dLossCode::EmptyDesign));
    assert!(!has_code(&report, F3dLossCode::GeometryNotTransferred));
    assert!(!has_code(&report, F3dLossCode::TopologyNotTransferred));
    assert!(!has_code(&report, F3dLossCode::BodylessDesignCarrier));
}

#[test]
fn a_sketch_under_empty_model_maps_keeps_the_bodyless_classification() {
    let report = classify(
        &crate::decode::DesignCarriers {
            sketch_entities: 4,
            ..empty_design_carriers()
        },
        false,
    );
    assert!(has_code(&report, F3dLossCode::BodylessDesignCarrier));
    assert!(!has_code(&report, F3dLossCode::EmptyDesign));
}

#[test]
fn an_unselected_model_without_explicit_empty_maps_keeps_its_geometry_losses() {
    for carriers in [
        crate::decode::DesignCarriers {
            model_body_maps_explicitly_empty: false,
            ..empty_design_carriers()
        },
        crate::decode::DesignCarriers {
            selected_brep_streams: 1,
            ..empty_design_carriers()
        },
        crate::decode::DesignCarriers {
            declared_bodies: 1,
            ..empty_design_carriers()
        },
    ] {
        let report = classify(&carriers, false);
        assert!(!report.transfer.geometry_transferred());
        assert!(has_code(&report, F3dLossCode::GeometryNotTransferred));
        assert!(!has_code(&report, F3dLossCode::EmptyDesign));
    }
}

#[test]
fn an_assembly_with_empty_model_maps_is_not_an_empty_design() {
    let report = classify(&empty_design_carriers(), true);
    assert!(!has_code(&report, F3dLossCode::EmptyDesign));
}

#[test]
fn empty_model_maps_beside_an_undecoded_mesh_container_keep_the_geometry_losses() {
    let report = classify(
        &crate::decode::DesignCarriers {
            brep_entries: 1,
            current_brep_streams: 1,
            model_body_maps_explicitly_empty: true,
            ..mesh_only_carriers()
        },
        false,
    );
    assert!(!report.transfer.geometry_transferred());
    assert!(has_code(&report, F3dLossCode::GeometryNotTransferred));
    assert!(!has_code(&report, F3dLossCode::EmptyDesign));
}

/// A bodyless design reports the body history tails collected for it: a
/// feature output body that no decoded history holds gets the unread loss.
#[test]
fn a_bodyless_design_reports_its_body_history_tails() {
    let body = cadmpeg_ir::ids::BodyId::mint("f3d:brep/panel.smbh/brep:entity#1").unwrap();
    let feature = cadmpeg_ir::design::ids::FeatureId::mint("test:model:feature#1").unwrap();
    let mut design = crate::decode::design_intent::DesignNative::default();
    design.body_history_tails.unread = vec![(body.clone(), feature.clone())];
    let bytes =
        crate::test_support::assembly_fixture::f3d_without_brep("assembly", "root.f3d", &[]);
    crate::test_support::with_decode_context(|ctx| {
        let scan =
            crate::container::scan(ctx, cadmpeg_core::decode::View::over_retained(&bytes)).unwrap();
        let mut native = crate::native::F3dNative::default();
        let mut ir = cadmpeg_ir::document::CadIr::empty();
        let mut losses = Vec::new();
        crate::decode::store_bodyless_design(
            ctx,
            &scan,
            design,
            &mut native,
            &crate::design::sketches::Sketches::default(),
            &mut ir,
            &mut losses,
        )
        .unwrap();
        let loss = losses
            .iter()
            .find(|loss| loss.code == F3dLossCode::FeatureBodyHistoryUnread.kind())
            .expect("unread body history loss");
        assert!(loss.message.contains(&body.to_string()));
        assert!(loss.message.contains(&feature.to_string()));
    });
}

/// The bodyless finalization arm reports the body history tails collected for
/// the design.
#[test]
fn bodyless_finalization_reports_the_body_history_tails() {
    use crate::decode::{
        BesidePrereqs, DecodeSessionState, DeferredBodylessInputs, DesignState, F3dDecodeSession,
        FinalizePath, ModelBrepOutcome, SessionPath,
    };
    let (tails, body) = crate::history::body_history_tail::tests::one_tail();
    let mut design = crate::decode::design_intent::DesignNative::default();
    design.body_history_tails = tails;
    let bytes =
        crate::test_support::assembly_fixture::f3d_without_brep("assembly", "root.f3d", &[]);
    crate::test_support::with_decode_context(|ctx| {
        let scan =
            crate::container::scan(ctx, cadmpeg_core::decode::View::over_retained(&bytes)).unwrap();
        let (mut session, path) = F3dDecodeSession::from_metadata(
            ctx,
            &scan,
            DecodeSessionState {
                token: cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
                admitted_entities: 0,
                report_scope: crate::report::ReportScope::Standalone,
                model_body_count: None,
                model_selection_losses: Vec::new(),
                given_up: Vec::new(),
                native_compact: crate::decode::NativeCompact::Off,
            },
            &ModelBrepOutcome::NoPhysicalModel,
        )
        .unwrap();
        let BesidePrereqs { prereqs, .. } = session.decode_product_prereqs(&path, None).unwrap();
        let SessionPath::Bodyless {
            mesh_projection,
            model_body_maps_empty,
            model_body_maps_explicitly_empty,
        } = path
        else {
            panic!("a metadata session is bodyless");
        };
        let decoded = session
            .finalize(
                FinalizePath::Bodyless(DeferredBodylessInputs {
                    model_body_maps_empty,
                    model_body_maps_explicitly_empty,
                    has_appearance: false,
                    mesh_projection,
                    occurrence_losses: Vec::new(),
                }),
                prereqs,
                DesignState::Projected(Box::new(design)),
            )
            .unwrap();
        let loss = decoded
            .body
            .losses
            .iter()
            .find(|loss| loss.code == F3dLossCode::FeatureBodyHistoryIncomplete.kind())
            .expect("incomplete body history loss");
        assert!(loss.message.contains(&body.to_string()));
    });
}

/// Carriers of a decoded Design whose model-body maps are explicitly empty and
/// that stores no BREP, mesh, body, sketch, reference image, or Design record.
fn blank_design_carriers() -> crate::decode::DesignCarriers {
    crate::decode::DesignCarriers {
        paramesh_entries: 0,
        model_body_maps_explicitly_empty: true,
        ..mesh_only_carriers()
    }
}

#[test]
fn a_decoded_design_that_declares_nothing_is_an_empty_design() {
    let report = classify(&blank_design_carriers(), false);
    assert!(report.transfer.geometry_transferred());
    assert!(has_code(&report, F3dLossCode::EmptyDesign));
    assert!(!has_code(&report, F3dLossCode::GeometryNotTransferred));
    assert!(!has_code(&report, F3dLossCode::TopologyNotTransferred));
    assert!(!has_code(&report, F3dLossCode::MissingGeometryStream));
    assert!(!has_code(&report, F3dLossCode::DesignRecordsUntransferred));
    assert_eq!(report.losses.len(), 1);
}

#[test]
fn design_records_without_a_geometry_carrier_name_the_unread_records() {
    let report = classify(
        &crate::decode::DesignCarriers {
            design_records: 3,
            ..blank_design_carriers()
        },
        false,
    );
    assert!(!report.transfer.geometry_transferred());
    assert!(has_code(&report, F3dLossCode::GeometryNotTransferred));
    assert!(!has_code(&report, F3dLossCode::EmptyDesign));
    let loss = report
        .losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::DesignRecordsUntransferred.kind())
        .unwrap();
    assert!(loss.message.contains("3 carrier(s)"));
    assert_eq!(loss.severity, Severity::Error);
}

#[test]
fn an_undecoded_design_is_not_claimed_empty() {
    let report = classify(
        &crate::decode::DesignCarriers {
            design_decoded: false,
            ..blank_design_carriers()
        },
        false,
    );
    assert!(!report.transfer.geometry_transferred());
    assert!(has_code(&report, F3dLossCode::GeometryNotTransferred));
    assert!(!has_code(&report, F3dLossCode::EmptyDesign));
}

#[test]
fn a_design_without_explicit_empty_maps_is_not_claimed_empty() {
    for brep_entries in [0, 1] {
        let report = classify(
            &crate::decode::DesignCarriers {
                brep_entries,
                model_body_maps_explicitly_empty: false,
                ..blank_design_carriers()
            },
            false,
        );
        assert!(!report.transfer.geometry_transferred());
        assert!(!has_code(&report, F3dLossCode::EmptyDesign));
        assert!(!has_code(&report, F3dLossCode::DesignRecordsUntransferred));
    }
}

#[test]
fn design_records_under_empty_model_maps_are_reported_unread_not_empty() {
    let report = classify(
        &crate::decode::DesignCarriers {
            design_records: 2,
            ..empty_design_carriers()
        },
        false,
    );
    assert!(!report.transfer.geometry_transferred());
    assert!(!has_code(&report, F3dLossCode::EmptyDesign));
    assert!(has_code(&report, F3dLossCode::DesignRecordsUntransferred));
}

#[test]
fn an_unparsed_xref_table_does_not_make_an_empty_design() {
    for carriers in [blank_design_carriers(), empty_design_carriers()] {
        let report = classify(
            &crate::decode::DesignCarriers {
                xref_unparsed: true,
                ..carriers
            },
            false,
        );
        assert!(!report.transfer.geometry_transferred());
        assert!(!has_code(&report, F3dLossCode::EmptyDesign));
        assert!(has_code(&report, F3dLossCode::GeometryNotTransferred));
    }
}

/// A decoded mesh body is classified before any Design record counts: the mesh
/// is the geometry carrier and the records loss does not apply.
#[test]
fn a_decoded_mesh_body_precedes_the_records_loss() {
    let report = classify(
        &crate::decode::DesignCarriers {
            decoded_meshes: 1,
            design_records: 4,
            ..blank_design_carriers()
        },
        false,
    );
    assert!(report.transfer.geometry_transferred());
    assert!(has_code(&report, F3dLossCode::MeshVertexPrecisionReduced));
    assert!(!has_code(&report, F3dLossCode::DesignRecordsUntransferred));
    assert!(!has_code(&report, F3dLossCode::EmptyDesign));
}

/// The mesh-only rule needs a Design asset with no BREP entry; an unselected
/// BREP entry sends the untransferred mesh container to the records rule.
#[test]
fn an_unselected_brep_entry_leaves_the_mesh_only_rule_for_the_records_rule() {
    let report = classify(
        &crate::decode::DesignCarriers {
            paramesh_entries: 1,
            brep_entries: 1,
            design_records: 2,
            ..blank_design_carriers()
        },
        false,
    );
    assert!(!report.transfer.geometry_transferred());
    assert!(!has_code(&report, F3dLossCode::MeshOnlyDesignUntransferred));
    assert!(!has_code(&report, F3dLossCode::EmptyDesign));
    assert!(has_code(&report, F3dLossCode::DesignRecordsUntransferred));
}

/// The bodies of a design are settled where history-only pairs name every
/// `BodiesRoot` member, so its components can be placed.
#[test]
fn a_member_that_only_a_history_only_pair_names_is_no_current_body() {
    let pair = |entity: u64, history_only: bool| {
        let offset = 100 * entity;
        let mut wire = cadmpeg_core::json!({
            "id": format!("f3d:Design/BulkStream.dat:design-body-binding#{offset}"),
            "stream": "Design/BulkStream.dat",
            "pair_count": 1,
            "pair_ordinal": 0,
            "asm_body_key": entity,
            "asm_body_key_offset": offset,
            "entity_suffix": entity,
            "entity_suffix_offset": offset + 8,
            "blob_name": "BREP.x",
            "blob_name_offset": offset + 32,
        });
        if history_only {
            wire["history_only"] = cadmpeg_core::json!(true);
        }
        json::from_value::<crate::records::bodies::DesignBodyBinding>(wire)
            .expect("a wire-valid pair")
    };
    let member = |entity: u64| {
        crate::records::bodies::DesignBodyMember::try_from(
            crate::records::bodies::DesignBodyMemberWire {
                id: format!("f3d:Design/BulkStream.dat:design-body-member#{entity}"),
                byte_offset: entity,
                entity_suffix: entity,
                flags: 0,
            },
        )
        .expect("a BodiesRoot member")
    };
    let current = crate::decode::declares_current_body;
    assert!(!current(&[], &[]));
    assert!(!current(&[pair(7, true)], &[member(7)]));
    assert!(current(&[pair(7, true)], &[member(7), member(8)]));
    assert!(current(&[pair(7, true), pair(8, false)], &[member(7)]));
}

fn bodyless_message(carriers: &crate::decode::DesignCarriers) -> String {
    let report = classify(carriers, false);
    let mut notes = report
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::BodylessDesignCarrier.kind());
    let note = notes.next().expect("the bodyless note");
    assert!(notes.next().is_none());
    note.message.clone()
}

/// The results of the rolled-back scopes are outside the current model, so the
/// note counts those scopes.
#[test]
fn a_bodyless_note_counts_the_rolled_back_scopes() {
    let sketch = crate::decode::DesignCarriers {
        sketch_entities: 4,
        ..empty_design_carriers()
    };
    let current = bodyless_message(&sketch);
    assert!(current.ends_with("its 4 sketch entity(s) are its complete geometry"));
    let rolled_back = crate::decode::DesignCarriers {
        rolled_back_scopes: 3,
        ..sketch
    };
    let message = bodyless_message(&rolled_back);
    assert!(!message.contains("complete geometry"));
    assert!(message.contains("3 parameter scope(s) store the rolled-back flag"));
}

#[test]
fn only_a_pair_or_a_member_of_the_current_model_leaves_the_body_set_open() {
    use crate::records::bodies::{DesignBodyMember, DesignBodyMemberWire};
    let binding = |entity: u64, history_only: bool| {
        let mut binding = crate::test_support::body_map_fixture::resolved_body_binding(
            "Design/BulkStream.dat",
            1000 + entity * 16,
            entity,
            "BREP.body.smbh",
            "f3d:brep/body.smbh/brep:entity#1",
        );
        if history_only {
            binding.body = None;
        }
        binding.history_only = history_only;
        binding
    };
    let member = |stream: &str, entity: u64| {
        DesignBodyMember::try_from(DesignBodyMemberWire {
            id: format!("{stream}:design-body-member#{entity}"),
            byte_offset: entity,
            entity_suffix: entity,
            flags: 0,
        })
        .unwrap()
    };
    let past = binding(338, true);
    let current = binding(340, false);
    let stream = crate::ids::native_stream(past.id()).unwrap().to_owned();
    let of_past = member(&stream, 338);
    let unpaired = member(&stream, 339);
    let elsewhere = member("f3d:Other/BulkStream.dat", 338);
    for (bindings, members, open) in [
        (vec![], vec![], false),
        (vec![past.clone()], vec![of_past.clone()], false),
        (vec![past.clone()], vec![of_past, unpaired.clone()], true),
        (vec![past.clone()], vec![elsewhere], true),
        (vec![past, current], vec![], true),
        (vec![], vec![unpaired], true),
    ] {
        assert_eq!(
            super::super::declares_current_body(&bindings, &members),
            open
        );
    }
}
