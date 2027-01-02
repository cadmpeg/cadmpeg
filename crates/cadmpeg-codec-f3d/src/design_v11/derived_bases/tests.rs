// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeSet;

use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDemand, DecodeDepth, DecodePolicy, Product,
};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_f3d_native::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::identity::ReferenceRun;
use cadmpeg_ir::design::construction::Construction;
use cadmpeg_ir::design::container::{OrderedKind, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureDefinition, OperationFamily, StoredOrigin};
use cadmpeg_ir::design::ops::assembly::{MirrorComponents, MirrorResult, Place, PlaceSet};
use cadmpeg_ir::design::ops::body::{Combine, NewComponent};
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Selection};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};

use super::*;
use crate::design_v11::body::tests::{occurrence, scope_at, STREAM};
use crate::design_v11::read::named;
use crate::design_v11::timeline::container_id;
use crate::record_ids::neutral_feature_id;

const OTHER_STREAM: &str = "f3d:Other/BulkStream.dat";
/// The timeline item that the scopes of a test name.
const OWNER: u32 = 40;
const DERIVE: &str = "8ACBA2E5-5A4C-4438-8351-276DE96E6982";

fn derived(record: u32) -> DesignParameterScope {
    let mut scope = scope_at(DesignFeatureKind::native("Derived Base Feature"), record);
    scope
        .try_edit(|draft| {
            draft.previous_history_state_id = Some(1);
            draft.history_state_id = Some(2);
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

/// A scope in the run form with the result bodies `results`.
fn run(record: u32, owner: u32, results: &[u32]) -> DesignParameterScope {
    let located = |value: &u32| json!({ "value": value, "offset": 0 });
    let mut scope = derived(record);
    scope.derived_base_run = json::from_value(json!({
        "owner": located(&owner),
        "results": results.iter().map(located).collect::<Vec<_>>()
    }))
    .unwrap();
    scope
}

/// A scope that repeats its owner and names no result body.
fn repeating(record: u32, owner: u32) -> DesignParameterScope {
    let mut scope = derived(record);
    scope.derived_base_owner = json::from_value(json!({
        "record_index": { "value": owner, "offset": 0 }, "repeat_offset": 0
    }))
    .unwrap();
    scope
}

fn in_stream(mut scope: DesignParameterScope, stream: &str) -> DesignParameterScope {
    scope.id = scope.id.replace(STREAM, stream);
    scope
}

fn body(key: &str) -> BodyId {
    BodyId::mint(format!("f3d:brep:entity#{key}")).unwrap()
}

/// The stored rows `(stream, suffix, body)` of the Design body map.
fn records(
    scopes: Vec<DesignParameterScope>,
    rows: &[(&str, u32, Option<&str>)],
    types: &[(&str, u32, &str)],
) -> Records {
    let bindings = rows
        .iter()
        .enumerate()
        .map(|(ordinal, (stream, suffix, held))| {
            let mut row = json!({
                "id": format!("{stream}:design-body-binding#{ordinal}"),
                "stream": stream.trim_start_matches("f3d:"), "pair_count": rows.len(),
                "pair_ordinal": ordinal, "asm_body_key": ordinal, "asm_body_key_offset": ordinal,
                "entity_suffix": suffix, "entity_suffix_offset": ordinal + 8,
                "blob_name": "BREP.one.smb", "blob_name_offset": ordinal + 32
            });
            if let Some(held) = held {
                row["body"] = json!(body(held));
            }
            json::from_value(row).unwrap()
        });
    let types = types
        .iter()
        .enumerate()
        .map(|(ordinal, (stream, record, guid))| {
            let meta = stream.replace("BulkStream", "MetaStream");
            SegmentType::try_new(
                format!("{meta}:design-type#{ordinal}"),
                SegmentTypeData {
                    byte_offset: u64::try_from(ordinal).unwrap(),
                    type_guid: (*guid).to_owned().try_into().unwrap(),
                    type_guid_offset: 0,
                    base_type_guid: BaseTypeGuid::Absent,
                    version: 0,
                    version_offset: 0,
                    module: "Fusion".into(),
                    entities: ReferenceRun::unlocated(vec![u64::from(*record)]),
                },
            )
            .unwrap()
        });
    Records {
        design_body_bindings: bindings.collect(),
        design_types: types.collect(),
        design_parameter_scopes: scopes,
        ..Records::default()
    }
}

fn stored(bodies: &[&str]) -> FeatureOperation {
    FeatureOperation::Stored {
        bodies: Some(bodies.iter().map(|key| body(key)).collect()),
        tessellations: Vec::new(),
        origin: StoredOrigin::Base {},
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
    }
}

fn mirror(result: &str) -> FeatureOperation {
    FeatureOperation::MirrorComponents(Box::new(MirrorComponents {
        results: vec![MirrorResult::new(occurrence(result))],
        ..MirrorComponents::new(
            Selection::one(Anchor::Input, named(PickTarget::Native { within: None }, 1)),
            Construction::new(Vec::new(), None),
        )
    }))
}

fn place(placed: &str, item_kind: &str) -> FeatureOperation {
    let mut place = Place::new(occurrence(placed));
    place.source_settings.insert(
        cadmpeg_ir::codec_name!("f3d:item_kind"),
        NativeOption::Text(Dimension::Literal(NonBlankString::new(item_kind).unwrap())),
    );
    FeatureOperation::Place(Box::new(place))
}

fn native() -> FeatureOperation {
    FeatureOperation::unresolved(OperationFamily::MirrorComponents)
}

/// The feature at the item `owner` of [`STREAM`].
fn at_item(owner: u32, operation: FeatureOperation) -> Feature {
    Feature::new(
        item_feature_id(STREAM, u64::from(owner)),
        FeatureDefinition::new(operation),
    )
}

fn of_scope(scope: &DesignParameterScope, operation: FeatureOperation) -> Feature {
    Feature {
        native_ref: native_record_id(scope.id.clone()),
        ..Feature::new(neutral_feature_id(scope), FeatureDefinition::new(operation))
    }
}

/// A document with the component `part` that holds the component `inner`.
/// `parts` gives the bodies of the two.
fn document(features: Vec<Feature>, parts: [&[&str]; 2]) -> CadIr {
    let mut ir = CadIr::empty();
    for (key, bodies, held) in [("part", parts[0], Some("inner")), ("inner", parts[1], None)] {
        let id = ProductDefinitionId::mint(format!("f3d:test:definition#{key}")).unwrap();
        ir.model
            .occurrences
            .push(Occurrence::new(occurrence(key), id.clone(), None));
        let mut definition = ProductDefinition::new(id, Storage::Embedded);
        definition.bodies = bodies.iter().map(|key| body(key)).collect();
        definition.occurrences = held.map(occurrence).into_iter().collect();
        ir.model.product_definitions.push(definition);
    }
    ir.design.features = features;
    ir
}

/// The answer for the one scope of `records`.
fn answer<'m>(records: &Records, features: &Features<'m>) -> Answer<'m> {
    let bases = DerivedBases::new(records);
    let [base] = bases.0.as_slice() else {
        panic!("one derived base scope: {bases:?}")
    };
    base.answer(features)
}

fn missing(suffixes: &[u64]) -> Answer<'static> {
    Answer::NotStated(Missing::Bodies(suffixes.to_vec()))
}

fn charged(records: &Records, ir: &CadIr) -> Vec<LossNote> {
    let mut losses = Vec::new();
    DerivedBases::new(records).charge(ir, &mut losses);
    let code = F3dLossCode::FeatureDerivedBaseResultUnstated.kind();
    assert!(losses.iter().all(|loss| loss.code == code), "{losses:#?}");
    losses
}

#[test]
fn a_feature_states_the_bodies_that_it_stores_makes_or_places() {
    let records = records(
        vec![run(10, OWNER, &[7, 8])],
        &[(STREAM, 7, Some("a")), (STREAM, 8, Some("b"))],
        &[],
    );
    let set = FeatureOperation::PlaceSet(Box::new(PlaceSet {
        occurrences: vec![occurrence("part")],
        ..PlaceSet::new()
    }));
    for (operation, parts, unstated) in [
        (stored(&["a", "b"]), [&[][..], &[][..]], &[][..]),
        (mirror("part"), [&["a", "b"], &[]], &[]),
        (mirror("part"), [&["a"], &["b"]], &[]),
        (place("part", "DerivedInstance"), [&["a"], &["b"]], &[]),
        (set, [&["a"], &["b"]], &[]),
        // One of the two bodies is stated.
        (stored(&["b"]), [&[], &[]], &[7]),
        (mirror("part"), [&["a"], &[]], &[8]),
        // The result is inside the component with the body, not around it.
        (mirror("inner"), [&["a"], &["b"]], &[7]),
        (native(), [&["a"], &["b"]], &[7, 8]),
    ] {
        let feature = at_item(OWNER + 1, operation);
        let id = feature.id.clone();
        let ir = document(vec![feature], parts);
        let expected = if unstated.is_empty() {
            Answer::Stated(BTreeSet::from([&id]))
        } else {
            missing(unstated)
        };
        assert_eq!(
            answer(&records, &Features::new(&ir)),
            expected,
            "{:?}",
            ir.design.features
        );
    }
}

/// A combine puts bodies that exist into a new component, a cut-and-paste moves
/// a component that exists, and a new-component group makes an empty one.
#[test]
fn a_feature_that_does_not_make_the_bodies_does_not_state_them() {
    let records = records(vec![run(10, OWNER, &[7])], &[(STREAM, 7, Some("a"))], &[]);
    let pick = || Selection::one(Anchor::Input, named(PickTarget::Native { within: None }, 7));
    let combine = FeatureOperation::Combine(Box::new(Combine {
        new_component: Some(NewComponent {
            occurrence: occurrence("part"),
        }),
        ..Combine::new(pick())
    }));
    for operation in [
        combine,
        place("part", "CutPaste"),
        place("part", "NewComponent"),
    ] {
        let ir = document(vec![at_item(OWNER + 1, operation)], [&["a"], &[]]);
        assert_eq!(answer(&records, &Features::new(&ir)), missing(&[7]));
    }
}

#[test]
fn a_body_that_the_body_map_does_not_give_is_not_stated() {
    // Two rows give the suffix 7 to two bodies, and the row of 8 has no body.
    let records = records(
        vec![run(10, OWNER, &[6, 7, 8])],
        &[
            (STREAM, 6, Some("a")),
            (STREAM, 7, Some("a")),
            (STREAM, 7, Some("b")),
            (STREAM, 8, None),
        ],
        &[],
    );
    let ir = document(vec![at_item(OWNER, stored(&["a", "b"]))], [&[], &[]]);
    assert_eq!(answer(&records, &Features::new(&ir)), missing(&[7, 8]));
}

#[test]
fn only_a_read_frame_states_that_there_is_no_result_body() {
    let mut bodiless = derived(10);
    bodiless
        .try_edit(|draft| draft.history_state_id = draft.previous_history_state_id)
        .unwrap();
    bodiless.derived_base_without_bodies = true;
    let unread = derived(10);
    for (scope, expected) in [
        (bodiless, Answer::NoResultBody),
        (unread, Answer::NotStated(Missing::Unread)),
    ] {
        // The feature of the scope does not change the answer.
        let ir = document(vec![of_scope(&scope, stored(&["a"]))], [&[], &[]]);
        let records = records(vec![scope], &[], &[]);
        assert_eq!(answer(&records, &Features::new(&ir)), expected);
    }
}

/// The frame names no body, and the decoder gives the feature of the scope the
/// bodies that the scope makes.
#[test]
fn the_feature_of_a_scope_states_the_bodies_that_its_frame_does_not_name() {
    let scope = repeating(10, OWNER);
    let feature = |operation| of_scope(&scope, operation);
    let records = records(vec![scope.clone()], &[], &[]);
    let id = neutral_feature_id(&scope);
    for (features, stated) in [
        (vec![feature(stored(&["a"]))], true),
        (vec![feature(stored(&[]))], false),
        (vec![feature(native())], false),
        (vec![at_item(OWNER + 1, stored(&["a"]))], false),
        (Vec::new(), false),
    ] {
        let ir = document(features, [&[], &[]]);
        let expected = if stated {
            Answer::Stated(BTreeSet::from([&id]))
        } else {
            Answer::NotStated(Missing::Unread)
        };
        assert_eq!(answer(&records, &Features::new(&ir)), expected);
    }
}

#[test]
fn an_item_that_is_off_accounts_only_for_bodies_that_the_file_does_not_store() {
    #[derive(Clone, Copy, PartialEq)]
    enum State {
        Built,
        Suppressed,
        RolledBack,
    }
    let owner = scope_at(DesignFeatureKind::DerivedInstance, OWNER);
    let absent: &[(&str, u32, Option<&str>)] = &[];
    let in_another_stream = &[(OTHER_STREAM, 7, Some("a"))][..];
    let held = &[(STREAM, 7, Some("a"))][..];
    let unread = &[(STREAM, 7, None)][..];
    let two_bodies = &[(STREAM, 7, Some("a")), (STREAM, 7, Some("b"))][..];
    for (state, rows, at_scope, off) in [
        (State::Suppressed, absent, false, true),
        (State::Suppressed, absent, true, true),
        (State::Suppressed, in_another_stream, false, true),
        (State::RolledBack, absent, false, true),
        (State::Built, absent, false, false),
        (State::Suppressed, held, false, false),
        (State::RolledBack, held, false, false),
        (State::Suppressed, unread, false, false),
        (State::Suppressed, two_bodies, false, false),
    ] {
        let mut feature = if at_scope {
            of_scope(&owner, native())
        } else {
            at_item(OWNER, native())
        };
        if state == State::Suppressed {
            feature.suppressed = Some(Dimension::Literal(true));
        }
        let id = feature.id.clone();
        let before = at_item(OWNER - 1, native());
        let mut ir = document(vec![before, feature], [&[], &[]]);
        let marker = Member::Feature(id.clone());
        ir.design.containers.push(Container::Ordered {
            name: None,
            id: container_id(STREAM),
            kind: OrderedKind::Timeline,
            members: ir
                .design
                .features
                .iter()
                .map(|feature| Member::Feature(feature.id.clone()))
                .collect(),
            folders: Vec::new(),
            rollback: Some(if state == State::RolledBack {
                Rollback::Before(marker)
            } else {
                Rollback::End
            }),
            placement: None,
        });
        let records = records(vec![run(10, OWNER, &[7]), owner.clone()], rows, &[]);
        let expected = if off {
            Answer::SwitchedOff(&id)
        } else {
            missing(&[7])
        };
        assert_eq!(answer(&records, &Features::new(&ir)), expected, "{rows:?}");
    }
}

/// A suppressed feature beside the owner does not switch off the scope.
#[test]
fn another_item_that_is_off_does_not_account_for_a_scope() {
    let mut other = at_item(OWNER + 1, native());
    other.suppressed = Some(Dimension::Literal(true));
    let ir = document(vec![at_item(OWNER, native()), other], [&[], &[]]);
    let records = records(vec![run(10, OWNER, &[7])], &[], &[]);
    assert_eq!(answer(&records, &Features::new(&ir)), missing(&[7]));
}

#[test]
fn each_owner_of_each_stream_gets_one_note_with_its_scopes() {
    const MANY: u32 = 11;
    let mut scopes = (0..MANY)
        .map(|at| run(100 + at, OWNER, &[200 + at]))
        .collect::<Vec<_>>();
    scopes.extend(vec![
        run(10, OWNER + 1, &[7]),
        // The same records and body suffix in another stream, where a feature
        // states the body.
        in_stream(run(10, OWNER + 1, &[7]), OTHER_STREAM),
        in_stream(run(11, OWNER + 1, &[8]), OTHER_STREAM),
        derived(20),
        in_stream(derived(21), OTHER_STREAM),
    ]);
    let id = |at: usize| scopes[at].id.as_str().to_owned();
    let many = usize::try_from(MANY).unwrap();
    let expected = [
        (0..many).map(id).collect::<Vec<_>>(),
        vec![id(many)],
        vec![id(many + 2)],
        vec![id(many + 3), id(many + 4)],
    ];
    let records = records(
        scopes.clone(),
        &[
            (STREAM, 7, Some("a")),
            (OTHER_STREAM, 7, Some("b")),
            (OTHER_STREAM, 8, Some("c")),
        ],
        &[
            (STREAM, OWNER, MIRROR_COMPONENT),
            (STREAM, OWNER + 1, DERIVE),
        ],
    );
    let ir = document(vec![at_item(OWNER, stored(&["b"]))], [&[], &[]]);
    let losses = charged(&records, &ir);
    let mut found = losses
        .iter()
        .map(|loss| loss.subjects().map(str::to_owned).collect::<Vec<_>>())
        .collect::<Vec<_>>();
    found.sort_by_key(|subjects| {
        scopes
            .iter()
            .position(|scope| scope.id.as_str() == subjects[0])
    });
    assert_eq!(found, expected);
    for loss in &losses {
        let total = loss.subjects().count();
        assert!(
            loss.message.starts_with(&format!("{total} ")),
            "{}",
            loss.message
        );
    }
    let kind_of = |record| {
        DerivedBases::new(&records)
            .0
            .into_iter()
            .filter_map(|base| base.owner)
            .find(|owner| owner.stream == STREAM && owner.record == record)
            .map(|owner| owner.kind)
    };
    assert_eq!(kind_of(OWNER), Some(OwnerKind::ComponentMirror));
    assert_eq!(
        kind_of(OWNER + 1),
        Some(OwnerKind::Typed(DERIVE.to_owned()))
    );
}

#[test]
fn a_document_whose_features_state_each_body_gets_no_note() {
    let records = records(
        vec![run(10, OWNER, &[7]), run(11, OWNER, &[8])],
        &[(STREAM, 7, Some("a")), (STREAM, 8, Some("b"))],
        &[(STREAM, OWNER, MIRROR_COMPONENT)],
    );
    let ir = document(vec![at_item(OWNER, mirror("part"))], [&["a"], &["b"]]);
    assert!(charged(&records, &ir).is_empty());
    assert!(charged(&Records::default(), &ir).is_empty());
}

/// A document without a timeline item and a Sketch, and then with a parameter
/// too, has no feature. A decode without modeling history reports nothing.
#[test]
fn a_document_without_modeling_features_reports_its_scopes() {
    let everything = DecodeDemand::everything();
    let parameter = json!({
        "id": format!("{STREAM}:design-parameter#0"),
        "byte_offset": 0, "class_tag": "326", "record_index": 200, "source_ordinal": 0,
        "evaluated_value": 0.1, "evaluated_value_offset": 137,
        "expression": "1 mm", "expression_offset": 44,
        "family_discriminator": 6, "family_discriminator_offset": 26,
        "kind": "user", "name": "width", "name_offset": 133,
        "source_kind": "User Parameter", "source_kind_offset": 67,
        "unit": "mm", "unit_offset": 121
    });
    for (parameters, history) in [
        (Vec::new(), true),
        (vec![parameter.clone()], true),
        (Vec::new(), false),
        (vec![parameter], false),
    ] {
        let demand = if history {
            everything
        } else {
            everything.without(Product::ModelingHistory)
        };
        let mut ir = CadIr::empty();
        cadmpeg_ir::examples::add_document_root(&mut ir);
        let mut losses = Vec::new();
        let arena = DecodeArena::new();
        let ctx = &DecodeContext::for_loaded_input_with_demand(
            &arena,
            &DecodePolicy::service(),
            0,
            demand,
        )
        .unwrap();
        let parameters = parameters
            .into_iter()
            .map(|record| json::from_value(record).unwrap())
            .collect::<Vec<cadmpeg_f3d_native::records::parameters::DesignParameter>>();
        let native = ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d"));
        native
            .set_arena(ctx, "design_parameter_scopes", &[derived(10)])
            .unwrap();
        native
            .set_arena(ctx, "design_parameters", &parameters)
            .unwrap();
        let projected = crate::design_v11::project(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &mut ir,
            DecodeDepth::Design,
            &HashMap::new(),
            crate::design_v11::Reads::default(),
            &mut Vec::new(),
        )
        .unwrap();
        projected.derived_bases.charge(&ir, &mut losses);
        assert!(ir.design.features.is_empty());
        let code = F3dLossCode::FeatureDerivedBaseResultUnstated.kind();
        let codes = losses.iter().map(|loss| &loss.code).collect::<Vec<_>>();
        assert_eq!(
            codes,
            history.then_some(&code).into_iter().collect::<Vec<_>>()
        );
    }
}
