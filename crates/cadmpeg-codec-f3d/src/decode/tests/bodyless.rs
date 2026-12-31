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
use crate::xref::DocumentKind;

fn untransferred_brep() -> Vec<cadmpeg_ir::report::loss::LossNote> {
    vec![
        F3dLossCode::GeometryNotTransferred.note("no B-rep stream"),
        F3dLossCode::TopologyNotTransferred.note("no B-rep stream"),
        F3dLossCode::MissingGeometryStream.note("no B-rep stream"),
    ]
}

#[test]
fn sketch_only_design_is_not_a_geometry_loss() {
    let report = classify(&bodyless_carriers(0, 0, 0, 13, 0), DocumentKind::Model);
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

#[test]
fn presentation_only_design_is_not_a_geometry_loss() {
    let report = classify(&bodyless_carriers(0, 0, 0, 0, 1), DocumentKind::Model);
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

#[track_caller]
fn assert_keeps_geometry_losses(carriers: &crate::decode::DesignCarriers) {
    let report = classify(carriers, DocumentKind::Model);
    assert!(!report.transfer.geometry_transferred());
    assert_eq!(report.losses.len(), 3);
}

#[test]
fn a_declared_body_without_a_brep_stream_keeps_its_geometry_losses() {
    assert_keeps_geometry_losses(&bodyless_carriers(0, 0, 1, 13, 0));
}

/// A design that names no body map has no body to wait for when it stores no
/// BREP entry and declares no body. An entry whose payload does not open is a
/// stored entry.
#[test]
fn a_design_without_a_body_source_has_a_final_empty_body_set() {
    use crate::test_support::zip_fixture::{f3d_with_smbh, manifest_archive, with_scan};
    let path = super::super::FinalizePath::Bodyless(super::super::DeferredBodylessInputs {
        untransferred_brep: Vec::new(),
        model_body_maps_empty: false,
        model_body_maps_explicitly_empty: false,
        has_appearance: false,
        decoded_appearances: 0,
        material_losses: Vec::new(),
        mesh_projection: super::super::MeshProjection {
            count: 0,
            unjoined: 0,
        },
    });
    let without_entry = manifest_archive(&[]);
    let smbh = crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh();
    let opened = f3d_with_smbh(&smbh);
    let mut unopened = opened.clone();
    let payload = unopened
        .windows(smbh.len())
        .position(|window| window == smbh)
        .unwrap();
    unopened[payload] ^= 1;
    for (archive, entries, opens) in [(without_entry, 0, 0), (opened, 1, 1), (unopened, 1, 0)] {
        with_scan(&archive, |scan| {
            assert_eq!(crate::container::brep_entries(scan).count(), entries);
            assert_eq!(crate::container::design_breps(scan).count(), opens);
            assert_eq!(
                path.component_bodies(&[], false, scan),
                (entries == 0).then(std::collections::BTreeSet::new),
                "{entries} entries, {opens} open"
            );
            assert!(path.component_bodies(&[], true, scan).is_none());
        });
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
    .map(|(id, kind)| Body::new(BodyId::mint(id).unwrap(), kind))
    .collect::<Vec<_>>();
    let path = super::super::FinalizePath::Geometry(super::super::GeometryIndex {
        primary_model_brep_name: "BREP.source.smbh".to_owned(),
        annotation_records: Vec::new(),
    });
    let archive = crate::test_support::zip_fixture::f3d_with_smbh(
        &crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh(),
    );
    let required = crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        path.component_bodies(&bodies, true, scan)
    })
    .unwrap();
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

fn classify_after(
    charged: Vec<cadmpeg_ir::report::loss::LossNote>,
    carriers: &crate::decode::DesignCarriers,
    kind: DocumentKind,
) -> cadmpeg_ir::codec::DecodeBody {
    let mut report =
        cadmpeg_ir::codec::DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
            cadmpeg_core::decode::DecodeDepth::Design,
            false,
        ));
    report.losses = charged;
    crate::decode::apply_carrier_classification(&mut report, untransferred_brep(), carriers, kind);
    report
}

fn classify(
    carriers: &crate::decode::DesignCarriers,
    kind: DocumentKind,
) -> cadmpeg_ir::codec::DecodeBody {
    classify_after(Vec::new(), carriers, kind)
}

#[test]
fn an_undecoded_mesh_only_design_with_a_sketch_names_its_mesh_containers() {
    let carriers = crate::decode::DesignCarriers {
        sketch_entities: 25,
        ..mesh_only_carriers()
    };
    let report = classify_after(
        vec![F3dLossCode::MeshContainerUndecoded.note("charged by the mesh decode")],
        &carriers,
        DocumentKind::Model,
    );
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

/// The kind of a document decides whether a missing B-rep is a loss. It
/// withdraws no loss that a reader charged for a record it could not read.
#[test]
fn a_document_that_needs_no_brep_keeps_the_losses_of_its_own_records() {
    let charged = || {
        vec![
            F3dLossCode::SketchCurveUndecoded.note("charged by the sketch decode"),
            F3dLossCode::BrepBlobUndecoded.note("charged by the body decode"),
        ]
    };
    for (carriers, kind) in [
        (bodyless_carriers(0, 0, 0, 13, 0), DocumentKind::Model),
        (bodyless_carriers(0, 0, 0, 0, 0), DocumentKind::Assembly),
        (
            crate::decode::DesignCarriers {
                decoded_meshes: 1,
                ..mesh_only_carriers()
            },
            DocumentKind::Model,
        ),
    ] {
        let report = classify_after(charged(), &carriers, kind);
        assert!(has_code(&report, F3dLossCode::SketchCurveUndecoded));
        assert!(has_code(&report, F3dLossCode::BrepBlobUndecoded));
        assert!(!has_code(&report, F3dLossCode::GeometryNotTransferred));
    }
}

/// A document whose type does not read can be an assembly or a model, so its
/// sketches do not show that it needs no B-rep geometry.
#[test]
fn an_assumed_assembly_with_sketches_keeps_its_geometry_losses() {
    let report = classify(
        &bodyless_carriers(0, 0, 0, 13, 0),
        DocumentKind::AssumedAssembly,
    );
    assert!(!report.transfer.geometry_transferred());
    assert!(!has_code(&report, F3dLossCode::BodylessDesignCarrier));
    for code in [
        F3dLossCode::GeometryNotTransferred,
        F3dLossCode::TopologyNotTransferred,
        F3dLossCode::MissingGeometryStream,
    ] {
        assert!(has_code(&report, code), "{code:?}");
    }
}

#[test]
fn unjoined_mesh_containers_keep_the_sketch_only_classification() {
    let report = classify(
        &crate::decode::DesignCarriers {
            unjoined_mesh_containers: 1,
            sketch_entities: 25,
            ..mesh_only_carriers()
        },
        DocumentKind::Model,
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
        DocumentKind::Model,
    );
    assert!(mesh_only_loss_names(
        &report,
        "1 of its mesh geometry container(s)"
    ));
}

#[test]
fn a_decoded_mesh_only_design_transfers_its_geometry() {
    let report = classify(
        &crate::decode::DesignCarriers {
            decoded_meshes: 1,
            ..mesh_only_carriers()
        },
        DocumentKind::Model,
    );
    assert!(report.transfer.geometry_transferred());
    assert_eq!(report.losses.len(), 1);
    assert!(has_code(&report, F3dLossCode::MeshVertexPrecisionReduced));
}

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
    let report = classify(&empty_design_carriers(), DocumentKind::Model);
    assert!(report.transfer.geometry_transferred());
    assert!(has_code(&report, F3dLossCode::EmptyDesign));
    assert!(!has_code(&report, F3dLossCode::GeometryNotTransferred));
    assert!(!has_code(&report, F3dLossCode::TopologyNotTransferred));
    assert!(!has_code(&report, F3dLossCode::BodylessDesignCarrier));
}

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
        let mut native = cadmpeg_f3d_native::native::F3dNative::default();
        let mut ir = cadmpeg_ir::document::CadIr::empty();
        let mut losses = Vec::new();
        crate::decode::store_bodyless_design(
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

fn blank_design_carriers() -> crate::decode::DesignCarriers {
    crate::decode::DesignCarriers {
        paramesh_entries: 0,
        model_body_maps_explicitly_empty: true,
        ..mesh_only_carriers()
    }
}

#[test]
fn design_records_without_a_geometry_carrier_name_the_unread_records() {
    let report = classify(
        &crate::decode::DesignCarriers {
            design_records: 3,
            ..blank_design_carriers()
        },
        DocumentKind::Model,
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
fn an_unparsed_xref_table_does_not_make_an_empty_design() {
    for carriers in [blank_design_carriers(), empty_design_carriers()] {
        let report = classify(
            &crate::decode::DesignCarriers {
                xref_unparsed: true,
                ..carriers
            },
            DocumentKind::Model,
        );
        assert!(!report.transfer.geometry_transferred());
        assert!(!has_code(&report, F3dLossCode::EmptyDesign));
        assert!(has_code(&report, F3dLossCode::GeometryNotTransferred));
    }
}

#[test]
fn only_a_pair_or_a_member_of_the_current_model_leaves_the_body_set_open() {
    use cadmpeg_f3d_native::records::bodies::{DesignBodyMember, DesignBodyMemberWire};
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
    let stream = cadmpeg_f3d_native::ids::native_stream(past.id())
        .unwrap()
        .to_owned();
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

#[test]
fn bodyless_material_losses_survive_appearance_reconciliation() {
    use crate::loss::F3dLossCode;
    use cadmpeg_ir::appearance::Appearance;
    use cadmpeg_ir::codec::DecodeBody;
    use cadmpeg_ir::ids::AppearanceId;
    use cadmpeg_ir::report::decode::DecodeTransfer;

    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.appearances.push(Appearance::new(
        AppearanceId::mint("f3d:appearance:test#1").unwrap(),
    ));
    let mut report = DecodeBody::new(DecodeTransfer::at(
        cadmpeg_core::decode::DecodeDepth::Design,
        false,
    ));
    let note = F3dLossCode::MaterialNotTransferred.note("bodyless material loss");
    let mut inputs = super::super::DeferredBodylessInputs {
        untransferred_brep: Vec::new(),
        model_body_maps_empty: false,
        model_body_maps_explicitly_empty: false,
        has_appearance: false,
        decoded_appearances: 0,
        material_losses: vec![note],
        mesh_projection: super::super::MeshProjection {
            count: 0,
            unjoined: 0,
        },
    };
    super::super::apply_bodyless_material_losses(&mut report, &ir, &mut inputs);
    assert!(
        report
            .losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::MaterialNotTransferred.kind()),
        "bodyless material loss must survive reconcile_appearance_loss, got {:?}",
        report.losses
    );
}

#[test]
fn release_projection_inputs_prunes_annotations_of_dropped_records() {
    use cadmpeg_core::decode::{
        DecodeArena, DecodeContext, DecodeDemand, DecodeDepth, DecodePolicy, NativeDemand,
    };
    use cadmpeg_core::text::NonBlankString;
    use cadmpeg_ir::annotations::AnnotationKey;
    use cadmpeg_ir::assets::{Asset, AssetContent};
    use cadmpeg_ir::ids::Identity;
    use cadmpeg_ir::native::NativeRecord;
    use cadmpeg_ir::Exactness;

    let demand = DecodeDemand::at(DecodeDepth::Design)
        .with_native(NativeDemand::None)
        .without(cadmpeg_core::decode::Product::ModelingHistory);
    let policy = DecodePolicy::default();
    let arena = DecodeArena::new();
    let ctx = DecodeContext::for_loaded_input_with_demand(&arena, &policy, 0, demand).unwrap();
    assert!(!ctx.wants_native("f3d"));
    assert!(!ctx.wants(cadmpeg_core::decode::Product::ModelingHistory));

    let token = cadmpeg_ir::Codec::native_token(&crate::F3dCodec);
    let mut ir = cadmpeg_ir::CadIr::empty();
    let make_rec = |id: &str| {
        let fields = cadmpeg_core::json!({"id": id});
        NativeRecord::new(
            Identity::new(id).unwrap(),
            fields.as_object().unwrap().clone(),
        )
        .unwrap()
    };
    let delta_id = "f3d:native:delta#1";
    let other_id = "f3d:native:other#2";
    let linked_id = "f3d:native:linked#3";
    let unknown_id = "f3d:native:unknown#4";
    {
        let ns = ir.native.own_mut(token);
        ns.arenas_mut().insert(
            NonBlankString::new(super::super::DELTA_STATES).unwrap(),
            vec![make_rec(delta_id)],
        );
        ns.arenas_mut().insert(
            NonBlankString::new("other_arena").unwrap(),
            vec![make_rec(other_id)],
        );
        ns.arenas_mut().insert(
            NonBlankString::new("linked_arena").unwrap(),
            vec![make_rec(linked_id)],
        );
        ns.arenas_mut().insert(
            NonBlankString::new("unknowns").unwrap(),
            vec![make_rec(unknown_id)],
        );
    }
    let asset = Asset::try_new(
        cadmpeg_f3d_native::ids::neutral_asset_id("a"),
        None,
        None,
        AssetContent::External {
            uri: NonBlankString::new("external:a").unwrap(),
        },
        Some(Identity::new(linked_id).unwrap()),
    )
    .unwrap();
    ir.model.assets.push(asset);

    let mut builder = cadmpeg_ir::annotations::AnnotationBuilder::new();
    for id in [delta_id, other_id, linked_id, unknown_id] {
        builder.exactness(
            AnnotationKey::from(Identity::new(id).unwrap()),
            Exactness::Derived,
        );
    }
    let mut annotations = builder.build();
    super::super::release_projection_inputs(&ctx, token, &mut ir, &mut annotations);
    for dropped in [delta_id, other_id] {
        let key = AnnotationKey::from(Identity::new(dropped).unwrap());
        assert!(!annotations.exactness().contains_key(&key), "{dropped}");
    }
    for kept in [linked_id, unknown_id] {
        let key = AnnotationKey::from(Identity::new(kept).unwrap());
        assert!(annotations.exactness().contains_key(&key), "{kept}");
    }
}
