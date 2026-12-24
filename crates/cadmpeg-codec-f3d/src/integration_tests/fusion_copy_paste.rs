// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves that paste copies of 10 x 10 mm boxes into a new
//! component with one Copy/Paste Bodies.

use std::collections::HashMap;

use crate::loss::F3dLossCode;
use crate::records::entity_header::DesignFeatureTimeline;
use crate::records::feature::base_feature::DesignBaseFeatureConstruction;
use crate::records::feature::scope::DesignParameterScope;
use crate::test_support::design_facts::{operation, pick_records, resolved_bodies, rows, wire};

/// The decode of a corpus file, after checking that the neutral model
/// validates and that the paste resolves its sources and inserts its copies
/// with a construction.
fn decoded(bytes: &[u8]) -> cadmpeg_ir::DecodeResult {
    let result = crate::test_support::native_fixture::decode_full(bytes);
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    for code in [
        F3dLossCode::FeaturePasteSourcesUnresolved,
        F3dLossCode::FeatureScopePayloadUninterpreted,
    ] {
        assert!(!charges(&result, code), "{code:?}");
    }
    result
}

fn charges(result: &cadmpeg_ir::DecodeResult, code: F3dLossCode) -> bool {
    let kind = code.kind();
    result.report().losses.iter().any(|loss| loss.code == kind)
}

/// `archive` with the marker of the table of `copies` source GUID pairs
/// cleared, so that the pairs do not read.
fn without_source_pairs(archive: &[u8], copies: u8) -> Vec<u8> {
    // Byte 1, four zero bytes, the u32 pair count, and the code-unit count of
    // the first GUID.
    let table = [1, 0, 0, 0, 0, copies, 0, 0, 0, 36, 0, 0, 0];
    crate::test_support::zip_fixture::with_member(
        archive,
        "FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat",
        |payload| {
            let mut tables = payload
                .windows(table.len())
                .enumerate()
                .filter(|(_, bytes)| *bytes == table)
                .map(|(at, _)| at);
            let at = tables.next().expect("a pair table");
            assert!(tables.next().is_none());
            let mut edited = payload.to_vec();
            edited[at] = 0;
            edited
        },
    )
}

/// The one paste-owned scope of a decode.
fn paste_scope(native: &crate::native::F3dNative) -> &DesignParameterScope {
    let mut scopes = native.design_parameter_scopes.iter().filter(|scope| {
        scope
            .base_feature_construction()
            .is_some_and(|construction| construction.copy_source_suffixes().next().is_some())
    });
    let scope = scopes.next().expect("a paste-owned scope");
    assert!(scopes.next().is_none());
    scope
}

/// Checks that the tail of the one paste object of a decode links the scope
/// that takes the position of the object.
fn assert_the_paste_links(native: &crate::native::F3dNative, scope: &DesignParameterScope) {
    let pastes = native
        .design_feature_timelines
        .iter()
        .flat_map(DesignFeatureTimeline::pastes)
        .collect::<Vec<_>>();
    let [paste] = pastes.as_slice() else {
        panic!("one paste object")
    };
    let owner = scope
        .base_feature_construction()
        .and_then(DesignBaseFeatureConstruction::timeline_owner);
    assert_eq!(owner.map(u64::from), Some(paste.record_index));
    assert_eq!(paste.scope_record_index, u64::from(scope.record_index));
}

/// Relative allowance on a volume, beyond the two measurements' numeric
/// errors.
const VOLUME_RELATIVE_TOLERANCE: f64 = 1e-9;

/// The measured volume of each body that has one, by body id.
fn volumes(ir: &cadmpeg_ir::document::CadIr) -> HashMap<String, (f64, f64)> {
    let report = cadmpeg_measure::test_support::round_trip::measured("copy paste", ir)
        .expect("measure the bodies");
    report
        .bodies()
        .iter()
        .filter_map(|row| {
            let volume = row.volume().as_ref()?.measured()?;
            Some((
                row.body().to_owned(),
                (volume.value().value.get(), volume.numeric_error().get()),
            ))
        })
        .collect()
}

fn same_volume((a, a_error): (f64, f64), (b, b_error): (f64, f64)) -> bool {
    (a - b).abs() <= a_error + b_error + VOLUME_RELATIVE_TOLERANCE * a.abs().max(b.abs())
}

/// The current body that the one Design body binding of `suffix` in the
/// stream of `scope` names.
fn bound_body(
    native: &crate::native::F3dNative,
    scope: &DesignParameterScope,
    suffix: u64,
) -> String {
    let stream = crate::ids::native_stream(&scope.id);
    let mut bodies = native.design_body_bindings.iter().filter(|binding| {
        binding.entity_suffix == suffix && crate::ids::native_stream(binding.id()) == stream
    });
    let binding = bodies.next().expect("a binding of the suffix");
    assert!(bodies.next().is_none(), "suffix {suffix} binds twice");
    binding
        .body
        .clone()
        .expect("a current body")
        .as_str()
        .to_owned()
}

/// Each pasted copy has the volume of the source that the paste pairs it
/// with, and no two sources have one volume, so no other pairing holds.
fn assert_each_copy_has_its_source_volume(
    ir: &cadmpeg_ir::document::CadIr,
    native: &crate::native::F3dNative,
    pasted: usize,
) {
    let scope = paste_scope(native);
    let construction = scope.base_feature_construction().expect("a paste");
    let body = |suffix: u64| bound_body(native, scope, suffix);
    let volumes = volumes(ir);
    let volume = |suffix: u64| volumes[&body(suffix)];
    let copies = construction.body_entity_suffixes().collect::<Vec<_>>();
    let sources = construction.copy_source_suffixes().collect::<Vec<_>>();
    assert_eq!((copies.len(), sources.len()), (pasted, pasted));
    for (copy, source) in copies.iter().zip(&sources) {
        assert!(
            same_volume(volume(*copy), volume(*source)),
            "copy {copy} and source {source}"
        );
    }
    for (index, a) in sources.iter().enumerate() {
        for b in &sources[index + 1..] {
            assert!(!same_volume(volume(*a), volume(*b)), "sources {a} and {b}");
        }
    }
}

/// The paste's one feature extracts a copy of each of its sources and inserts
/// the bodies of its copies, and none of its sources. Each pick of a source
/// resolves to the body of that source in the state before the paste.
fn assert_paste_inserts_its_copies(
    ir: &cadmpeg_ir::document::CadIr,
    native: &crate::native::F3dNative,
    copies: usize,
) {
    let scope = paste_scope(native);
    let construction = scope.base_feature_construction().expect("a paste");
    let wire = wire(ir);
    let mut features = rows(&wire["design"]["features"])
        .iter()
        .filter(|feature| feature["native_ref"] == scope.id.as_str());
    let paste = features.next().expect("the paste's feature");
    assert!(features.next().is_none());
    assert_eq!(paste["name"], "CopyPasteBodies1");
    let source = &operation(paste, "extract")["source"];
    assert_eq!(
        pick_records(source),
        construction
            .copy_source_suffixes()
            .map(|suffix| vec![suffix])
            .collect::<Vec<_>>()
    );

    let outputs = construction
        .body_entity_suffixes()
        .map(|suffix| bound_body(native, scope, suffix))
        .collect::<Vec<_>>();
    let sources = construction
        .copy_source_suffixes()
        .map(|suffix| bound_body(native, scope, suffix))
        .collect::<Vec<_>>();
    assert_eq!(resolved_bodies(source), sources);
    assert_eq!(outputs.len(), copies);
    assert!(outputs.iter().all(|output| !sources.contains(output)));
}

/// Each corpus file decodes once for both checks.
#[test]
fn a_paste_inserts_its_copies_and_each_copy_names_its_source() {
    // The three-body and two-component scopes store their GUID pairs in the
    // reverse of body order. The one-body paste has no second source to
    // tell apart by volume.
    for (bytes, copies, volumes_pair_sources) in [
        (
            &include_bytes!("../../../../corpus/f3d/copy_paste_one_body.f3d")[..],
            1,
            false,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/copy_paste_two_components.f3d")[..],
            2,
            true,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/copy_paste_two_bodies.f3d")[..],
            2,
            true,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/copy_paste_three_bodies.f3d")[..],
            3,
            true,
        ),
    ] {
        let result = decoded(bytes);
        let native = crate::test_support::native_fixture::f3d_native(result.ir());
        assert_the_paste_links(&native, paste_scope(&native));
        assert_paste_inserts_its_copies(result.ir(), &native, copies);
        if volumes_pair_sources {
            assert_each_copy_has_its_source_volume(result.ir(), &native, copies);
        }
    }
}

/// The body groups of a paste object select the sources that the GUID pairs
/// name, in the order of the pasted bodies.
#[test]
fn a_paste_without_source_pairs_names_the_same_sources() {
    let sources = |result: &cadmpeg_ir::DecodeResult| {
        let native = crate::test_support::native_fixture::f3d_native(result.ir());
        paste_scope(&native)
            .base_feature_construction()
            .expect("a paste")
            .copy_source_suffixes()
            .collect::<Vec<_>>()
    };
    for (bytes, copies) in [
        (
            &include_bytes!("../../../../corpus/f3d/copy_paste_one_body.f3d")[..],
            1,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/copy_paste_two_bodies.f3d")[..],
            2,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/copy_paste_two_components.f3d")[..],
            2,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/copy_paste_three_bodies.f3d")[..],
            3,
        ),
    ] {
        let paired = decoded(bytes);
        let unpaired = decoded(&without_source_pairs(bytes, copies));
        assert_eq!(sources(&unpaired), sources(&paired));
        let native = crate::test_support::native_fixture::f3d_native(unpaired.ir());
        assert_paste_inserts_its_copies(unpaired.ir(), &native, usize::from(copies));
        let assumed = F3dLossCode::FeatureOwnedBodyPairingAssumed;
        assert!(!charges(&paired, assumed));
        assert_eq!(charges(&unpaired, assumed), copies > 1);
    }
}

/// A Cut/Paste Bodies that moves the box P2 of the root into the component K,
/// whose occurrence stands 40 mm along y.
#[test]
fn a_cut_and_paste_links_the_moved_body_to_its_source() {
    let result = decoded(include_bytes!(
        "../../../../corpus/f3d/cut_paste_body_into_component.f3d"
    ));
    let native = crate::test_support::native_fixture::f3d_native(result.ir());
    let mut scopes = native.design_parameter_scopes.iter().filter(|scope| {
        scope
            .base_feature_construction()
            .is_some_and(|construction| !construction.moved_bodies().is_empty())
    });
    let scope = scopes.next().expect("a scope of moved bodies");
    assert!(scopes.next().is_none());
    assert_the_paste_links(&native, scope);
    let construction = scope.base_feature_construction().expect("a paste");
    let [moved] = construction.moved_bodies() else {
        panic!("one moved body")
    };
    let wire = wire(result.ir());
    let paste = rows(&wire["design"]["features"])
        .iter()
        .find(|feature| feature["native_ref"] == scope.id.as_str())
        .expect("the paste's feature");
    let stored = operation(paste, "stored");
    let outputs = construction
        .body_entity_suffixes()
        .map(|suffix| bound_body(&native, scope, suffix))
        .collect::<Vec<_>>();
    assert_eq!(stored["bodies"], cadmpeg_core::json!(outputs));
    let origin = &stored["origin"];
    assert_eq!(origin["kind"], "linked");
    assert_eq!(pick_records(&origin["source"]), [vec![moved.source.value]]);
    let after = &wire["design"]["scopes"][0]["current"][0]["at"];
    assert_eq!(after["value"]["value"], paste["id"]);
    let state = rows(&wire["design"]["evaluations"])
        .iter()
        .find(|evaluation| evaluation["of"]["value"] == *after)
        .expect("the state after the paste");
    assert_eq!(state["content"]["base"]["kind"], "current");
    assert_eq!(state["content"]["base"]["value"], *after);
    let link = result
        .ir()
        .design
        .features
        .iter()
        .find_map(|feature| match &feature.definition.operation {
            cadmpeg_ir::design::feature::FeatureOperation::Stored {
                origin: cadmpeg_ir::design::feature::StoredOrigin::Linked(link),
                ..
            } => Some(link),
            _ => None,
        })
        .expect("a link");
    let rows = link.transform.expect("a transform").rows();
    for (value, expected) in [rows[0][3], rows[1][3], rows[2][3]]
        .into_iter()
        .zip([0.0, -40.0, 0.0])
    {
        assert!((value - expected).abs() < 1e-9, "{value} {expected}");
    }
}
