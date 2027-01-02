// SPDX-License-Identifier: Apache-2.0
//! The output bodies, the history evidence and the owner that a decode states
//! on the native scopes of CC0 Fusion saves, in the saves as they are and with
//! edited body maps.

use cadmpeg_core::decode::{DecodeDemand, Product};
use cadmpeg_f3d_native::native::F3dNative;
use cadmpeg_f3d_native::records::feature::owner::DesignScopeOwner;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::selection::{Picked, Picks};
use cadmpeg_ir::DecodeOptions;

use super::configuration_wire::replaced;
use super::fusion_feature_owners::{edited, reference};
use crate::loss::F3dLossCode;
use crate::test_support::assembly_fixture::{f3d_without_brep, f3z_archive, XREF_ROLE};
use crate::test_support::configuration_table::{
    bool_cell, object_target, root_record, table_document, with_root_segment_in, ROOT_RECORD,
};
use crate::test_support::native_fixture::{decode_full, decode_full_with_options, f3d_native};
use crate::test_support::zip_fixture::with_member;

const DESIGN: &str = "FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat";

/// A save whose Base Feature `PASTE` copies three bodies and names the copies.
const COPY_PASTE: &[u8] = include_bytes!("../../../../corpus/f3d/copy_paste_three_bodies.f3d");
const PASTE: u32 = 614;

const REVERSE_NORMAL: &[u8] =
    include_bytes!("../../../../corpus/f3d/reverse_normal_two_plus_one.f3d");
/// A scope of `REVERSE_NORMAL` that changes two bodies, and a sketch.
const REVERSED: u32 = 554;
const SKETCH: u32 = 346;

fn scope(native: &F3dNative, record: u32) -> &DesignParameterScope {
    let mut scopes = native
        .design_parameter_scopes
        .iter()
        .filter(|scope| scope.record_index == record);
    let scope = scopes.next().expect("the scope");
    assert!(scopes.next().is_none());
    scope
}

fn pair(selector: u64, entity: u64) -> Vec<u8> {
    [selector.to_le_bytes(), entity.to_le_bytes()].concat()
}

/// `REVERSE_NORMAL` with one body of each component bound in the body map of
/// the other, so that the two bodies of `REVERSED` lie in two components.
fn bodies_in_two_components() -> Vec<u8> {
    with_member(REVERSE_NORMAL, DESIGN, |design| {
        let design = edited(design, &pair(3, 411), &pair(3, 548));
        edited(&design, &pair(1, 548), &pair(1, 411))
    })
}

/// Gives the rolled-back flag of the scope before the record `paired` a value
/// that no flag has, so that the scope tail states no suppression.
fn without_stated_suppression(design: &[u8], paired: u64) -> Vec<u8> {
    let tail = |flag| [vec![1, 0, flag], reference(paired)].concat();
    edited(design, &tail(0), &tail(2))
}

#[test]
fn an_output_outside_the_component_of_its_feature_leaves_the_native_scope() {
    let whole = f3d_native(decode_full(REVERSE_NORMAL).ir());
    assert_eq!(scope(&whole, REVERSED).output_bodies.len(), 2);

    let result = decode_full(&bodies_in_two_components());
    let native = f3d_native(result.ir());
    let scope = scope(&native, REVERSED);
    let Some(DesignScopeOwner::Component(owner)) = &scope.product_owner else {
        panic!("a component: {:?}", scope.product_owner)
    };
    let owner = result
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.id == *owner)
        .expect("the owner");
    let [kept] = scope.output_bodies.as_slice() else {
        panic!("one body: {:?}", scope.output_bodies)
    };
    assert!(owner.bodies.contains(kept));
    assert!(scope.unbound_outputs.is_empty());
    let feature = crate::record_ids::neutral_feature_id(scope);
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == F3dLossCode::ScopeOutputOwnerMismatch.kind()
            && loss.message.contains(feature.as_str())
    }));
}

/// The row supplies the state of the sketch, which makes no body.
#[test]
fn a_feature_with_an_output_outside_its_component_keeps_its_state_under_a_suppressing_row() {
    let archive = with_member(&bodies_in_two_components(), DESIGN, |design| {
        let design = without_stated_suppression(design, u64::from(REVERSED) + 1);
        without_stated_suppression(&design, u64::from(SKETCH) + 1)
    });
    let documents = f3d_native(decode_full(&archive).ir()).design_configurations;
    let [table] = documents
        .iter()
        .filter(|document| document.entry_name().ends_with(".dsgcfg"))
        .collect::<Vec<_>>()[..]
    else {
        panic!("one table document")
    };
    let feature = |record: u32| object_target(&record.to_string(), "DcFeature");
    let rows = table_document(
        "1",
        &[("R", feature(REVERSED)), ("S", feature(SKETCH))],
        &[(
            "a",
            "A",
            vec![("R", bool_cell(false)), ("S", bool_cell(false))],
        )],
        &["a"],
    );
    let configured = with_root_segment_in(
        replaced(&archive, table.entry_name(), rows.to_string().as_bytes()),
        "FusionDesignSegmentType2",
        root_record(*b"256", ROOT_RECORD, "1", "a"),
    );
    let native = f3d_native(decode_full(&configured).ir());
    assert_eq!(scope(&native, SKETCH).configured_suppression, Some(true));
    let reversed = scope(&native, REVERSED);
    assert_eq!(reversed.stated_suppression(), None);
    assert_eq!(reversed.configured_suppression, None);
    assert_eq!(reversed.output_bodies.len(), 1);
}

#[test]
fn a_base_feature_that_names_its_bodies_has_its_owner_without_the_modeling_history() {
    let slice = decode_full_with_options(
        COPY_PASTE,
        &DecodeOptions {
            demand: DecodeDemand::everything().without(Product::ModelingHistory),
            ..DecodeOptions::default()
        },
    )
    .unwrap();
    let native = f3d_native(slice.ir());
    let paste = scope(&native, PASTE);
    let named = paste.base_feature_construction().expect("a paste");
    assert_eq!(named.body_entity_suffixes().count(), 3);
    assert!(paste.output_bodies.is_empty());
    assert!(paste.unbound_outputs.is_empty());
    assert!(!paste.history_inferred);
    assert!(matches!(
        paste.product_owner,
        Some(DesignScopeOwner::Component(_))
    ));
    let full = f3d_native(decode_full(COPY_PASTE).ir());
    assert_eq!(paste.product_owner, scope(&full, PASTE).product_owner);
}

/// The edited save names a body of another component as the second copy, and
/// its scope refers to a record that is no owner collection. No component then
/// holds all the named bodies, and the feature has no owner. Its source bodies
/// then have no component that they could be seen from.
#[test]
fn a_named_copy_in_another_component_leaves_the_sources_of_its_feature_without_a_component() {
    let edited = with_member(COPY_PASTE, DESIGN, |design| {
        let second = |body: u64| {
            let (body, third) = (body.to_le_bytes(), 710_u64.to_le_bytes());
            [&[1][..], &body, &[0; 6], &[1], &third].concat()
        };
        let owner = |record: u64| [&PASTE.to_le_bytes()[..], &[0; 8], &reference(record)].concat();
        let design = edited(design, &second(705), &second(451));
        edited(&design, &owner(573), &owner(574))
    });
    let (whole, result) = (decode_full(COPY_PASTE), decode_full(&edited));
    let native = f3d_native(result.ir());
    let paste = scope(&native, PASTE);
    let named = paste.base_feature_construction().expect("a paste");
    assert!(named.body_entity_suffixes().any(|suffix| suffix == 451));
    assert!(paste.output_bodies.is_empty());
    let id = crate::record_ids::neutral_feature_id(paste);
    let losses = &result.report().losses;
    assert!(losses.iter().any(|loss| {
        loss.code == F3dLossCode::ScopeOutputOwnerMismatch.kind()
            && loss.message.contains(id.as_str())
    }));
    assert!(losses.iter().any(|loss| {
        loss.code == F3dLossCode::ScopeOwnerUnresolved.kind() && loss.message.contains(&paste.id)
    }));
    let unplaced = |result: &cadmpeg_ir::codec::DecodeResult| {
        result.report().losses.iter().any(|loss| {
            loss.code == F3dLossCode::FeatureOccurrencePathUnresolved.kind()
                && loss.message.contains(id.as_str())
        })
    };
    assert!(unplaced(&result));
    assert!(!unplaced(&whole));
    let feature = |ir: &cadmpeg_ir::CadIr| {
        let mut features = ir.design.features.iter();
        features
            .find(|feature| feature.id == id)
            .cloned()
            .expect("the feature")
    };
    let (whole, pasted) = (feature(whole.ir()), feature(result.ir()));
    let mut expected = whole.definition;
    let FeatureOperation::Extract(extract) = &mut expected.operation else {
        panic!("an Extract")
    };
    let Picks::Named(sources) = &extract.source.picks else {
        panic!("a list of bodies")
    };
    let sources = sources.as_slice();
    assert!(sources.iter().all(|source| source.context.is_some()));
    let bare = sources.iter().cloned().map(|source| Picked {
        context: None,
        ..source
    });
    let bare = bare.collect::<Vec<_>>().try_into().expect("the bodies");
    extract.source.picks = Picks::Named(bare);
    assert_eq!(pasted.definition, expected);
    assert!(whole.component.is_some());
    assert_eq!(pasted.component, None);
}

/// The edited part of the archive names neither a persistent identity of the
/// derived base nor the BREP blob of its result body. Three scopes of the part
/// share one pair of history states, and the other two take their histories
/// from stored data.
#[test]
fn an_archive_states_an_inferred_history_on_the_scope_of_its_own_part() {
    const DERIVED: u32 = 560;
    const IDENTITY: u64 = 0x138;
    const OTHER_ROLE: &str = "11112222-3333-4444-5555-666677778888";
    let part = include_bytes!("../../../../corpus/f3d/mirror_component_origin_plane.f3d");
    let inferred = with_member(part, DESIGN, |design| {
        let derived = u64::from(DERIVED);
        let absent = IDENTITY + (1 << 32);
        let row = |identity: u64| {
            [
                &derived.to_le_bytes()[..],
                &1_u32.to_le_bytes(),
                &identity.to_le_bytes(),
            ]
            .concat()
        };
        let design = edited(design, &row(IDENTITY), &row(absent));
        let design = edited(&design, &pair(IDENTITY, derived), &pair(absent, derived));
        edited(&design, &pair(26, 590), &pair(26, 5900))
    });
    let root = f3d_without_brep(
        "assembly-design",
        "root.f3d",
        &[("inferred.f3d", XREF_ROLE), ("stored.f3d", OTHER_ROLE)],
    );
    let result = decode_full(&f3z_archive(
        "root.f3d",
        &[
            ("root.f3d", &root),
            ("inferred.f3d", &inferred),
            ("stored.f3d", part),
        ],
    ));
    let native = f3d_native(result.ir());
    let derived = native
        .design_parameter_scopes
        .iter()
        .filter(|scope| scope.record_index == DERIVED);
    assert_eq!(derived.count(), 2);
    let marked = native
        .design_parameter_scopes
        .iter()
        .filter(|scope| scope.history_inferred)
        .collect::<Vec<_>>();
    let [marked] = marked.as_slice() else {
        panic!("one inferred history: {}", marked.len())
    };
    assert_eq!(marked.record_index, DERIVED);
    assert!(marked.id.contains("inferred.f3d"), "{}", marked.id);
}
