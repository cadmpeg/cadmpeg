// SPDX-License-Identifier: Apache-2.0
use crate::report::{
    loss::{
        subjects, withdraw, withdraw_all, LossKind, LossNamespace, LossNote, LossTaxonomy,
        NamespacedLossKind,
    },
    Severity,
};
use cadmpeg_core::serde_erase::json;
use std::collections::BTreeSet;

#[test]
fn owned_namespaced_loss_kind_keeps_taxonomy_and_rejects_reserved_namespace() {
    let taxonomy = LossTaxonomy::TopologyNotTransferred;
    let owned = NamespacedLossKind::new_owned(
        "catia".to_owned(),
        "topology.unresolved".to_owned(),
        taxonomy,
    )
    .expect("codec namespace is admitted");
    let borrowed = NamespacedLossKind::new(
        LossNamespace::new("catia").expect("codec namespace"),
        "topology.unresolved",
        taxonomy,
    );
    assert_eq!(owned, borrowed);
    assert!(NamespacedLossKind::new_owned(
        "shared".to_owned(),
        "topology.unresolved".to_owned(),
        taxonomy,
    )
    .is_err());
}

#[test]
fn a_shared_loss_kind_carries_no_code_and_no_strict_floor() {
    let shared = LossKind::shared(LossTaxonomy::TopologyNotTransferred);
    let wire = json::to_value(&shared).expect("serializes");
    assert_eq!(
        wire,
        cadmpeg_core::json!({"kind": "shared", "value": {"kind": "topology_not_transferred"}})
    );
    assert_eq!(
        json::from_value::<LossKind>(wire).expect("round trip"),
        shared
    );

    let error = json::from_value::<LossKind>(cadmpeg_core::json!({"kind": "shared", "value": {
        "kind": "topology_not_transferred",
        "code": "geometry_not_transferred"
    }}))
    .unwrap_err()
    .to_string();
    assert!(error.contains("code"), "{error}");

    let error = json::from_value::<LossKind>(cadmpeg_core::json!({"kind": "shared", "value": {
        "kind": "topology_not_transferred",
        "strict_floor": "error"
    }}))
    .unwrap_err()
    .to_string();
    assert!(error.contains("strict_floor"), "{error}");

    let namespaced = LossKind::namespaced(
        const {
            match LossNamespace::new("rhino") {
                Ok(namespace) => namespace,
                Err(_) => panic!("reserved codec namespace"),
            }
        },
        "brep.trim-pcurve-dropped",
        LossTaxonomy::TopologyNotTransferred,
    );
    let wire = json::to_value(&namespaced).expect("serializes");
    assert_eq!(
        wire,
        cadmpeg_core::json!({"kind": "namespaced", "value": {
            "namespace": "rhino",
            "code": "brep.trim-pcurve-dropped",
            "kind": "topology_not_transferred"
        }})
    );
    assert_eq!(
        json::from_value::<LossKind>(wire).expect("round trip"),
        namespaced
    );

    let error = json::from_value::<LossKind>(cadmpeg_core::json!({"kind": "namespaced", "value": {
        "namespace": "shared",
        "code": "topology_not_transferred",
        "kind": "topology_not_transferred"
    }}))
    .unwrap_err()
    .to_string();
    assert!(error.contains("shared"), "{error}");
}

#[test]
fn loss_taxonomy_static_names_match_the_serde_wire_names() {
    for taxonomy in [
        LossTaxonomy::MissingGeometryStream,
        LossTaxonomy::TopologyNotTransferred,
        LossTaxonomy::SourceTopologyInvalid,
        LossTaxonomy::GeometryNotTransferred,
        LossTaxonomy::ReferenceGraphNotClosed,
        LossTaxonomy::TopologyGaugeSubstituted,
        LossTaxonomy::CarrierAxisInferred,
        LossTaxonomy::CarrierSummary,
        LossTaxonomy::MaterialNotTransferred,
        LossTaxonomy::MetadataNotTransferred,
        LossTaxonomy::AttributesNotTransferred,
        LossTaxonomy::FeatureHistoryRetained,
        LossTaxonomy::AssemblyComponentsExternal,
        LossTaxonomy::AssemblyPlacementsNotTransferred,
        LossTaxonomy::RecordNotTyped,
        LossTaxonomy::DecodeDiagnostic,
        LossTaxonomy::IntegrityFailure,
        LossTaxonomy::NoncanonicalSourceSyntax,
        LossTaxonomy::SourceDialectUnverified,
        LossTaxonomy::SourceDialectDisplaced,
        LossTaxonomy::MeshVertexPrecision,
        LossTaxonomy::ObjectRecordsUntransferred,
        LossTaxonomy::UnsupportedObjectFamily,
        LossTaxonomy::AssetNotTransferred,
        LossTaxonomy::NoExportableSolids,
        LossTaxonomy::HiddenBodyOmitted,
        LossTaxonomy::BodyTransformNotApplied,
        LossTaxonomy::AnalyticSurfaceNormalized,
        LossTaxonomy::EllipticalConeReduced,
        LossTaxonomy::CurvelessEdgeOmitted,
        LossTaxonomy::UnknownSurfaceFaceOmitted,
        LossTaxonomy::PcurveOmitted,
        LossTaxonomy::SubdOmitted,
        LossTaxonomy::TessellationOmitted,
        LossTaxonomy::PointCloudOmitted,
        LossTaxonomy::PmiOmitted,
        LossTaxonomy::SourceAssociationOmitted,
        LossTaxonomy::PassthroughRecordOmitted,
        LossTaxonomy::ProceduralReduced,
        LossTaxonomy::ParametricRecordOmitted,
        LossTaxonomy::AppearanceReduced,
        LossTaxonomy::PreservedSourceUnavailable,
        LossTaxonomy::ProcessRecordOmitted,
    ] {
        assert_eq!(
            json::to_value(taxonomy).unwrap(),
            serde_json::Value::String(taxonomy.as_str().to_owned())
        );
    }
}

/// §3.2 states no strict floor for a shared taxonomy code.
#[test]
fn a_shared_taxonomy_code_pins_no_strict_floor() {
    for taxonomy in [
        LossTaxonomy::TopologyNotTransferred,
        LossTaxonomy::NoncanonicalSourceSyntax,
        LossTaxonomy::IntegrityFailure,
        LossTaxonomy::PassthroughRecordOmitted,
    ] {
        assert_eq!(
            LossKind::shared(taxonomy).strict_floor(),
            None,
            "{taxonomy}"
        );
    }
}

/// §3.2 states no strict floor for `target.source-dialect-displaced` or
/// `target.request-displaced`, whichever codec charges them.
#[test]
fn a_displaced_target_dialect_pins_no_strict_floor() {
    for code in [
        "target.source-dialect-displaced",
        "target.request-displaced",
    ] {
        let kind = NamespacedLossKind::new(
            LossNamespace::new("rhino").unwrap(),
            code,
            LossTaxonomy::SourceDialectDisplaced,
        );
        assert_eq!(LossKind::from(kind).strict_floor(), None, "{code}");
    }
}

/// A bare shared code takes the floor §3.2 states for it, whichever codec
/// charges it. Any other code pins the floor its owner states.
#[test]
fn a_bare_shared_code_takes_the_floor_section_3_2_states() {
    let kind = |code: &str| {
        LossKind::namespaced(
            LossNamespace::new("nx").unwrap(),
            code,
            LossTaxonomy::TopologyNotTransferred,
        )
    };
    assert_eq!(kind("topology.face-boundary-unstated").strict_floor(), None);
    assert_eq!(
        kind("record.unreadable").strict_floor(),
        Some(Severity::Error)
    );
    assert_eq!(kind("record.undecoded").strict_floor(), None);
    assert_eq!(kind("topology.face-omitted").strict_floor(), None);
}

#[test]
fn namespaced_local_code_pins_strict_floor_independently_of_taxonomy() {
    let kind: LossKind = NamespacedLossKind::new(
        LossNamespace::new("sldprt").unwrap(),
        "geometry.pcurve-ambiguous",
        LossTaxonomy::PcurveOmitted,
    )
    .with_strict_floor(None)
    .into();
    let roundtrip: LossKind = json::from_value(json::to_value(&kind).unwrap()).unwrap();
    assert_eq!(roundtrip.namespace(), "sldprt");
    assert_eq!(roundtrip.local_code(), "geometry.pcurve-ambiguous");
    assert_eq!(roundtrip.taxonomy(), LossTaxonomy::PcurveOmitted);
    assert_eq!(roundtrip.strict_floor(), None);
}

#[test]
fn a_loss_writes_its_entity_only_when_it_names_one() {
    let unnamed = LossNote::new(LossTaxonomy::TopologyNotTransferred, "a solid was reduced");
    assert!(json::to_value(&unnamed).unwrap().get("entity").is_none());

    let named = unnamed.with_entity("test:model:region#0001");
    let wire = json::to_value(&named).unwrap();
    assert_eq!(wire["entity"], "test:model:region#0001");
    assert_eq!(json::from_value::<LossNote>(wire).unwrap(), named);
}

#[test]
fn withdraw_takes_back_the_notes_of_one_kind_and_one_subject() {
    let missing = |subject: u32| {
        LossNote::new(LossTaxonomy::GeometryNotTransferred, "curve 1 is missing").about(subject)
    };
    let mut losses = vec![
        missing(1),
        missing(12),
        missing(1),
        LossNote::new(LossTaxonomy::TopologyNotTransferred, "a solid was reduced").about(1),
        LossNote::new(LossTaxonomy::GeometryNotTransferred, "curve 1 is missing"),
    ];
    withdraw(&mut losses, &LossTaxonomy::GeometryNotTransferred.into(), 1);
    assert_eq!(losses.len(), 3);
    assert_eq!(losses[0], missing(12));
    let written = json::to_value(&losses[0]).unwrap();
    assert!(written.get("subjects").is_none());
}

#[test]
fn withdraw_all_takes_back_what_withdraw_takes_back_for_each_subject() {
    let missing = |subject: u32| {
        LossNote::new(LossTaxonomy::GeometryNotTransferred, "a curve is missing").about(subject)
    };
    let losses = vec![
        missing(1),
        missing(12),
        missing(1),
        missing(3),
        LossNote::new(LossTaxonomy::TopologyNotTransferred, "a solid was reduced").about(1),
        LossNote::new(LossTaxonomy::GeometryNotTransferred, "a curve is missing"),
    ];
    let code: LossKind = LossTaxonomy::GeometryNotTransferred.into();
    let named = |subjects: &[&str]| -> BTreeSet<String> {
        subjects
            .iter()
            .map(|subject| (*subject).to_owned())
            .collect()
    };
    assert_eq!(subjects(&losses, &code), named(&["1", "12", "3"]));

    for settled in [named(&[]), named(&["7"]), named(&["1", "3"])] {
        let mut at_once = losses.clone();
        withdraw_all(&mut at_once, &code, &settled);
        let mut one_by_one = losses.clone();
        for subject in &settled {
            withdraw(&mut one_by_one, &code, subject);
        }
        assert_eq!(at_once, one_by_one, "{settled:?}");
    }
    let mut left = losses.clone();
    withdraw_all(&mut left, &code, &named(&["1", "3"]));
    assert_eq!(left, [&losses[1], &losses[4], &losses[5]].map(Clone::clone));
}

#[test]
fn a_note_about_two_things_is_withdrawn_for_either() {
    let code: LossKind = LossTaxonomy::GeometryNotTransferred.into();
    let losses = vec![LossNote::new(code.clone(), "a curve is missing")
        .about(1)
        .about(2)];
    assert!(losses[0].is_about(1) && losses[0].is_about(2) && !losses[0].is_about(12));
    for settled in [1, 2] {
        let mut left = losses.clone();
        withdraw(&mut left, &code, settled);
        assert_eq!(left, []);
    }
}

#[test]
fn the_wire_form_of_a_note_leaves_out_its_tally() {
    let mut note = LossNote::new(LossTaxonomy::GeometryNotTransferred, "3 curves are missing");
    let written = json::to_value(&note).unwrap();
    note = note.with_tally(3);
    assert_eq!(note.tally(), Some(3));
    assert_eq!(json::to_value(&note).unwrap(), written);
}

#[test]
fn the_entity_of_a_note_is_one_of_its_subjects() {
    let feature = "test:design:feature#1";
    let code = LossTaxonomy::GeometryNotTransferred;
    let mut note = LossNote::new(code, "a value is assumed")
        .with_entity(feature)
        .about(7);
    assert!(note.subjects().eq([feature, "7"]));

    note.map_subjects(|subject| format!("{subject}/moved"));
    assert_eq!(note.entity.as_deref(), Some("test:design:feature#1/moved"));
    assert!(note.is_about("7/moved") && !note.is_about(feature));

    let mut losses = vec![note];
    withdraw(&mut losses, &code.into(), feature);
    assert_eq!(losses.len(), 1);
    withdraw(&mut losses, &code.into(), "test:design:feature#1/moved");
    assert!(losses.is_empty());
}
