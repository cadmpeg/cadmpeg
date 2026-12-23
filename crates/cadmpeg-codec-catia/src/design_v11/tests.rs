// SPDX-License-Identifier: Apache-2.0
//! The v11 design layer of decoded CATIA parts.

use std::io::Cursor;

use cadmpeg_ir::codec::write::{CadirEncoder, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::construction::{InputReference, Relation, Subject};
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback, UnorderedKind};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::ops::shared::ToolDisposition;
use cadmpeg_ir::design::ops::sketch::{SketchPlane, SketchRelation};
use cadmpeg_ir::design::ops::swept::Extrude;
use cadmpeg_ir::design::options::{Boolean, BooleanOp};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::selection::{Anchor, MemberOrder, PickTarget, Picks, PrincipalEntity};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::check::Check;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::{CadIr, ReadOptions};
use cadmpeg_test_support::EditableDecodeResult;

use super::selections;
use crate::loss::CatiaLossCode;
use crate::operation::{Operation, Record};
use crate::test_support::test_container::outer_container_catpart;
use crate::test_support::test_feature_tree::{
    compact, escaped, part, stream, stream_with_catalog, stream_with_sketches, CATALOG, FTR_LIST,
    GSM_PLANE, HYBRID_BODY, PAD, SKETCH,
};
use crate::test_support::test_formula::standard_catpart_with_formula_relation;
use crate::test_support::test_object_graph::{
    catalog_stream, entity_backed_object_graph, entity_table_record_with_definition_and_value,
    object_graph_record, paired_object_graph, SeparatorField,
};
use crate::test_support::test_sketch_bindings::placed_sketch_catpart;
use crate::CatiaCodec;

fn decode(bytes: Vec<u8>, options: &DecodeOptions) -> EditableDecodeResult {
    EditableDecodeResult::from(CatiaCodec.decode(&mut Cursor::new(bytes), options).unwrap())
}

fn principal_plane_part(name: &str) -> Vec<u8> {
    let plane = SeparatorField::new(0x14, 0xa4, 2, 4, None)
        .named(5)
        .with_payload(&[0xfe]);
    let records = [plane.clone(), plane];
    let mut stream = entity_backed_object_graph(&records, &[2, 3]);
    stream.extend(catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "GSMPlane",
        name,
    ]));
    outer_container_catpart(&stream).0
}

fn design_findings(result: &EditableDecodeResult) -> Vec<String> {
    cadmpeg_ir::validate_neutral(result.ir())
        .unwrap()
        .findings
        .iter()
        .filter(|finding| finding.check == Check::Design)
        .map(|finding| format!("{finding:?}"))
        .collect()
}

/// The one root definition of an unscoped part owns every body (§8.1).
fn assert_root_owns_every_body(ir: &cadmpeg_ir::CadIr) {
    let [root] = ir.model.product_definitions.as_slice() else {
        panic!("one root definition");
    };
    assert!(root.is_root());
    assert_eq!(root.id.as_str(), "catia:model:product-definition#root");
    assert_eq!(
        root.bodies,
        ir.geometry
            .bodies
            .iter()
            .map(|body| body.id.clone())
            .collect::<Vec<_>>()
    );
}

#[test]
fn a_part_with_parameters_states_one_scope_over_its_root_definition() {
    let result = decode(
        standard_catpart_with_formula_relation(4, false),
        &DecodeOptions::default(),
    );
    let ir = result.ir();
    assert_eq!(ir.design.parameters.len(), 2);
    let [root] = ir.model.product_definitions.as_slice() else {
        panic!("one root definition");
    };
    assert!(root.is_root());
    assert_eq!(root.id.as_str(), "catia:model:product-definition#root");
    assert!(!ir.geometry.bodies.is_empty());
    assert_root_owns_every_body(ir);
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one design scope");
    };
    assert_eq!(scope.definition, root.id);
    assert!(scope.roots.is_empty());
    assert!(scope.current.is_empty());
    // The decoder reads no member that produces a body: every body of the
    // root is unproduced, and a loss names the unread history (§5.5).
    assert_eq!(
        scope.unproduced.iter().collect::<Vec<_>>(),
        root.bodies.iter().collect::<Vec<_>>()
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == CatiaLossCode::HistoryFeaturesUnread.note("").code));
    assert!(ir
        .design
        .parameters
        .iter()
        .all(|parameter| parameter.scope == root.id));
    assert!(ir.design.features.is_empty());
    assert!(ir.design.containers.is_empty());
    assert_eq!(design_findings(&result), Vec::<String>::new());
}

/// The entity identity that keys a tree record's design identity.
fn entity(id: &str) -> u32 {
    id.rsplit('-').next().unwrap().parse().unwrap()
}

/// A member as its record kind and entity identity.
fn member(member: &Member) -> (&'static str, u32) {
    match member {
        Member::Feature(id) => ("feature", entity(id.as_str())),
        Member::Container(id) => ("container", entity(id.as_str())),
    }
}

fn container<'ir>(ir: &'ir CadIr, prefix: &str, entity_id: u32) -> &'ir Container {
    ir.design
        .containers
        .iter()
        .find(|container| {
            container.id().as_str().starts_with(prefix)
                && entity(container.id().as_str()) == entity_id
        })
        .unwrap()
}

/// A feature's operation by its native kind, its unresolved family, or the
/// family it is typed as.
fn operation(operation: &FeatureOperation) -> String {
    match operation {
        FeatureOperation::Native { kind, .. } => kind.as_str().to_owned(),
        FeatureOperation::Unresolved { family, .. } => format!("unresolved {family:?}"),
        FeatureOperation::Datum(_) => "Datum".to_owned(),
        FeatureOperation::Extrude(extrude) => match &extrude.output.boolean {
            Some(Boolean::NewBody) => "Extrude NewBody".to_owned(),
            Some(Boolean::Apply { op, targets: None }) => format!("Extrude {op:?}"),
            other => panic!("an extrude of a body: {other:?}"),
        },
        other => panic!("an unexpected operation: {other:?}"),
    }
}

/// The principal entity and the anchor of an origin datum's one
/// `Coincident` input (§6.2, Origin features).
fn origin_plane(operation: &FeatureOperation) -> (PrincipalEntity, Anchor) {
    let FeatureOperation::Datum(datum) = operation else {
        panic!("an origin feature is a datum: {operation:?}");
    };
    let DatumElement::Plane(plane) = &datum.element else {
        panic!("a plane datum");
    };
    assert!(plane.after.is_empty());
    let [input] = plane.inputs.as_slice() else {
        panic!("one input");
    };
    let role = input.role.as_ref().unwrap();
    assert_eq!(
        (&role.subject, &role.relation),
        (&Subject::Whole, &Relation::Coincident)
    );
    let Some(InputReference::Picks(selection)) = &input.reference else {
        panic!("the input picks");
    };
    let Picks::Named(members) = &selection.picks else {
        panic!("a named pick");
    };
    let [picked] = members.as_slice() else {
        panic!("one pick");
    };
    let PickTarget::Principal {
        entity,
        container: None,
    } = &picked.target
    else {
        panic!("a principal pick");
    };
    (*entity, selection.at.clone())
}

/// Write the document as CADIR and read it back: the read document and the
/// write's losses that name a design record.
fn cadir_round_trip(ir: &CadIr) -> (CadIr, Vec<String>) {
    let plan = CadirEncoder.plan(EncodeInput::new(ir, None)).unwrap();
    let design_ids = ir
        .design
        .features
        .iter()
        .map(|feature| feature.id.as_str().to_owned())
        .chain(
            ir.design
                .containers
                .iter()
                .map(|container| container.id().as_str().to_owned()),
        )
        .chain(
            ir.design
                .sketches
                .iter()
                .map(|sketch| sketch.id.as_str().to_owned()),
        )
        .chain(
            ir.design
                .sketch_constraints
                .iter()
                .map(|constraint| constraint.id.as_str().to_owned()),
        )
        .collect::<Vec<_>>();
    let omitted = plan
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "arena.omitted")
        .filter(|loss| {
            design_ids
                .iter()
                .any(|id| loss.message.contains(id.as_str()))
        })
        .map(|loss| loss.message.clone())
        .collect();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let (read, _, _) = CadIr::read(&bytes, &ReadOptions::default())
        .unwrap()
        .without_sidecar();
    (read, omitted)
}

/// The design records read back from CADIR unchanged; the write's losses
/// that name a design record.
fn design_read_back(ir: &CadIr) -> Vec<String> {
    let (read, omitted) = cadir_round_trip(ir);
    assert_eq!(read.design.scopes, ir.design.scopes);
    assert_eq!(read.design.containers, ir.design.containers);
    assert_eq!(read.design.features, ir.design.features);
    assert_eq!(read.design.sketches, ir.design.sketches);
    assert_eq!(read.design.sketch_constraints, ir.design.sketch_constraints);
    omitted
}

fn assert_design_survives_cadir(ir: &CadIr) {
    assert_eq!(design_read_back(ir), Vec::<String>::new());
}

/// The part root lists a plane, the body `MainTool` selects, and an empty
/// `MechanicalTool`; the main body lists two pads (§5.2).
#[test]
fn a_part_root_states_its_group_and_its_bodies_in_list_order() {
    let result = decode(
        outer_container_catpart(&stream(&part())).0,
        &DecodeOptions::default(),
    );
    let ir = result.ir();
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one design scope");
    };
    assert_eq!(
        scope
            .roots
            .iter()
            .map(|id| (id.as_str().split('#').next().unwrap(), entity(id.as_str())))
            .collect::<Vec<_>>(),
        [
            ("catia:outer:feature-group", 2),
            ("catia:outer:container", 3),
            ("catia:outer:container", 7),
        ]
    );
    let Container::Unordered { kind, members, .. } = container(ir, "catia:outer:feature-group", 2)
    else {
        panic!("the part's group is unordered");
    };
    assert_eq!(*kind, UnorderedKind::Group);
    assert_eq!(
        members.iter().map(member).collect::<Vec<_>>(),
        [("feature", 4)]
    );
    for (entity_id, listed) in [(3, vec![("feature", 5), ("feature", 6)]), (7, vec![])] {
        let Container::Ordered { kind, members, .. } =
            container(ir, "catia:outer:container", entity_id)
        else {
            panic!("a body is ordered");
        };
        assert_eq!(*kind, OrderedKind::Body);
        assert_eq!(members.iter().map(member).collect::<Vec<_>>(), listed);
    }
    assert_eq!(
        ir.design
            .features
            .iter()
            .map(|feature| {
                (
                    feature.id.as_str().split('#').next().unwrap(),
                    entity(feature.id.as_str()),
                    operation(&feature.definition.operation),
                    feature.native_ref.is_some(),
                )
            })
            .collect::<Vec<_>>(),
        [
            ("catia:outer:feature", 4, "Datum".to_owned(), true),
            ("catia:outer:feature", 5, "Extrude NewBody".to_owned(), true),
            ("catia:outer:feature", 6, "Extrude Join".to_owned(), true),
        ]
    );
    assert_eq!(design_findings(&result), Vec::<String>::new());
    assert_design_survives_cadir(ir);
}

/// The decode of a part whose main body lists one member of each class of
/// `classes`, as the entities 8 and up.
fn part_listing(classes: &[&'static str]) -> EditableDecodeResult {
    let mut catalog = CATALOG.to_vec();
    let mut records = part();
    records[0].2[19] = 0x88;
    let count = u8::try_from(classes.len()).unwrap();
    let mut list = vec![FTR_LIST, 0x81 + count, 0x81];
    for (entity_id, class) in (8..).zip(classes) {
        let tag = 0x34 + u8::try_from(catalog.len()).unwrap();
        catalog.push(class);
        list.push(0x81 + entity_id);
        list.extend(escaped(0x2000 + u32::from(entity_id)));
        records.push((u32::from(entity_id), compact(0x08, tag), vec![0xfe]));
    }
    list.push(0xfe);
    records[1].2 = list;
    let result = decode(
        outer_container_catpart(&stream_with_catalog(&records, &catalog)).0,
        &DecodeOptions::default(),
    );
    assert_eq!(design_findings(&result), Vec::<String>::new());
    result
}

/// A body's first feature that adds material makes the body, and a loft
/// before it is material: the class does not tell a solid from a surface.
#[test]
fn a_pad_joins_the_material_a_loft_leaves() {
    let pad = |classes: &[&'static str]| {
        let result = part_listing(classes);
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .max_by_key(|feature| entity(feature.id.as_str()))
            .unwrap();
        operation(&feature.definition.operation)
    };
    assert_eq!(pad(&["PRTSketch", "GSMPlane", "Pad"]), "Extrude NewBody");
    assert_eq!(
        pad(&["PRTSketch", "GSMPlane", "GSMLoft", "Pad"]),
        "Extrude Join"
    );
}

/// The `NewBody` of a body's first solid feature is inferred. A class that
/// makes a sheet states its own, and a `Join` or `Cut` is not marked.
#[test]
fn the_new_body_of_a_first_solid_feature_is_inferred() {
    const OUTPUT: &str = "definition.operation.value.output.boolean";
    const RIB: &str = "definition.operation.value.boolean";
    for (class, expected) in [
        ("Pad", vec![(8, OUTPUT)]),
        ("Shaft", vec![(8, OUTPUT)]),
        ("Rib", vec![(8, OUTPUT)]),
        ("Stiffener", vec![(8, RIB)]),
        ("Pocket", vec![]),
        ("GSMExtrude", vec![(9, OUTPUT)]),
        ("GSMOffset", vec![(9, OUTPUT)]),
        ("GSMAssemble", vec![(9, OUTPUT)]),
    ] {
        let result = part_listing(&[class, "Pad"]);
        let annotations = &result.source_fidelity().annotations;
        let unresolved =
            cadmpeg_ir::validate::validate_neutral_with_annotations(result.ir(), annotations)
                .unwrap()
                .findings
                .into_iter()
                .filter(|finding| finding.check == Check::Annotations)
                .map(|finding| finding.message)
                .collect::<Vec<_>>();
        assert_eq!(unresolved, Vec::<String>::new(), "{class}");
        let marks = result
            .ir()
            .design
            .features
            .iter()
            .filter_map(|feature| {
                let note = annotations.exactness().get(feature.id.as_str())?;
                Some((entity(feature.id.as_str()), note.fields()))
            })
            .flat_map(|(entity, fields)| {
                fields
                    .iter()
                    .map(move |(field, mark)| (entity, field.as_str(), *mark))
            })
            .filter(|(_, field, _)| field.ends_with("boolean"))
            .collect::<Vec<_>>();
        assert_eq!(
            marks,
            expected
                .into_iter()
                .map(|(entity, field)| (entity, field, cadmpeg_ir::Exactness::Inferred))
                .collect::<Vec<_>>(),
            "{class}"
        );
    }
}

/// The rollback of each body of a part whose `CurrentFeature` selects the
/// entity `current`, by the body's entity.
fn rollbacks(current: u8) -> Vec<(u32, Option<Rollback>)> {
    let mut records = part();
    assert_eq!(records[0].2[19], 0x86, "the in-work token");
    records[0].2[19] = current;
    let result = decode(
        outer_container_catpart(&stream(&records)).0,
        &DecodeOptions::default(),
    );
    assert_eq!(design_findings(&result), Vec::<String>::new());
    assert_design_survives_cadir(result.ir());
    result
        .ir()
        .design
        .containers
        .iter()
        .filter_map(|container| match container {
            Container::Ordered { id, rollback, .. } => {
                Some((entity(id.as_str()), rollback.clone()))
            }
            Container::Unordered { .. } | Container::Unstated { .. } => None,
        })
        .collect()
}

/// The in-work object is the rollback of the body that lists it: before the
/// member after it, or the body's end where it is the last member or the
/// body itself (§5.2). Every other body's rollback is unread.
#[test]
fn the_in_work_object_is_the_rollback_of_the_body_that_lists_it() {
    let feature = |entity_id: u32| {
        let Some(Container::Ordered { members, .. }) = decode(
            outer_container_catpart(&stream(&part())).0,
            &DecodeOptions::default(),
        )
        .ir()
        .design
        .containers
        .iter()
        .find(|container| entity(container.id().as_str()) == 3)
        .cloned() else {
            panic!("the main body is ordered");
        };
        members
            .into_iter()
            .find(|member| self::member(member) == ("feature", entity_id))
            .unwrap()
    };
    assert_eq!(
        rollbacks(0x86),
        [(3, Some(Rollback::Before(feature(6)))), (7, None)]
    );
    assert_eq!(rollbacks(0x87), [(3, Some(Rollback::End)), (7, None)]);
    assert_eq!(rollbacks(0x88), [(3, None), (7, Some(Rollback::End))]);
    assert_eq!(rollbacks(0x85), [(3, None), (7, None)]);
}

#[test]
fn an_in_work_body_keeps_its_end_rollback_when_a_wide_field_follows_its_list() {
    let mut records = part();
    assert_eq!(records[0].2[19], 0x86);
    records[0].2[19] = 0x84;
    let body = &mut records[1].2;
    assert_eq!(body.pop(), Some(0xfe));
    body.push(0x32);
    body.extend(9_u32.to_le_bytes());
    body.extend([0x81, 0xfe]);
    let result = decode(
        outer_container_catpart(&stream(&records)).0,
        &DecodeOptions::default(),
    );
    let Container::Ordered {
        members, rollback, ..
    } = container(result.ir(), "catia:outer:container", 3)
    else {
        panic!("the in-work body is ordered");
    };
    assert_eq!(
        members.iter().map(member).collect::<Vec<_>>(),
        [("feature", 5), ("feature", 6)]
    );
    assert_eq!(*rollback, Some(Rollback::End));
    assert!(!has_loss(&result, CatiaLossCode::DesignRollbackUnread, ""));
}

fn has_loss(result: &EditableDecodeResult, code: CatiaLossCode, text: &str) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == code.note("").code && loss.message.contains(text))
}

/// A `HybridBody` that `MainTool` does not select and that lists no solid
/// feature is a set whose kind is unread: an unordered geometrical set of
/// its typed members, and a loss names it.
#[test]
fn a_set_whose_kind_is_unread_is_an_unordered_geometrical_set() {
    let mut records = part();
    assert_eq!(records[0].2[21], 0x84, "the main-body token");
    records[0].2[21] = 0x88;
    records[3].1 = compact(0x0c, GSM_PLANE);
    records[4].1 = compact(0x0c, GSM_PLANE);
    let result = decode(
        outer_container_catpart(&stream(&records)).0,
        &DecodeOptions::default(),
    );
    let ir = result.ir();
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one design scope");
    };
    assert_eq!(
        scope
            .roots
            .iter()
            .map(|id| (id.as_str().split('#').next().unwrap(), entity(id.as_str())))
            .collect::<Vec<_>>(),
        [
            ("catia:outer:feature-group", 2),
            ("catia:outer:container", 3),
            ("catia:outer:container", 7),
        ]
    );
    let Container::Unordered { kind, members, .. } = container(ir, "catia:outer:container", 3)
    else {
        panic!("the set is unordered");
    };
    assert_eq!(*kind, UnorderedKind::GeometricalSet);
    assert_eq!(
        members.iter().map(member).collect::<Vec<_>>(),
        [("feature", 5), ("feature", 6)]
    );
    assert_eq!(
        ir.design
            .features
            .iter()
            .map(|feature| (
                entity(feature.id.as_str()),
                operation(&feature.definition.operation)
            ))
            .collect::<Vec<_>>(),
        [
            (4, "Datum".to_owned()),
            (5, "Datum".to_owned()),
            (6, "Datum".to_owned()),
        ]
    );
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignSetKindUnread,
        "(HybridBody)"
    ));
    assert_eq!(design_findings(&result), Vec::<String>::new());
    assert_design_survives_cadir(ir);
}

/// A `HybridBody` that `MainTool` does not select and that lists a solid
/// feature is a body: ordered, with the in-work object as its rollback, and
/// no loss charges its kind (`catia.md` §7.3.2).
#[test]
fn a_hybrid_body_that_lists_a_solid_feature_is_a_body() {
    let mut records = part();
    assert_eq!(records[0].2[21], 0x84, "the main-body token");
    records[0].2[21] = 0x88;
    let result = decode(
        outer_container_catpart(&stream(&records)).0,
        &DecodeOptions::default(),
    );
    let ir = result.ir();
    let Container::Ordered {
        kind,
        members,
        rollback,
        ..
    } = container(ir, "catia:outer:container", 3)
    else {
        panic!("the body is ordered");
    };
    assert_eq!(*kind, OrderedKind::Body);
    assert_eq!(
        members.iter().map(member).collect::<Vec<_>>(),
        [("feature", 5), ("feature", 6)]
    );
    let Some(Rollback::Before(next)) = rollback else {
        panic!("a rollback before the member after the in-work object");
    };
    assert_eq!(member(next), ("feature", 6));
    assert!(!has_loss(&result, CatiaLossCode::DesignSetKindUnread, ""));
    assert_eq!(design_findings(&result), Vec::<String>::new());
    assert_design_survives_cadir(ir);
}

/// A set that no read list holds is a root of the part's scope after its
/// listed sets, with its members, and a loss names it.
#[test]
fn a_set_no_list_holds_is_a_root_after_the_listed_sets() {
    let mut records = part();
    let mut unlisted = vec![FTR_LIST, 0x82, 0x81, 0x8a];
    unlisted.extend(escaped(0x3000));
    unlisted.push(0xfe);
    records.push((8, compact(0x08, HYBRID_BODY), unlisted));
    records.push((9, compact(0x08, PAD), vec![0xfe]));
    let result = decode(
        outer_container_catpart(&stream(&records)).0,
        &DecodeOptions::default(),
    );
    let ir = result.ir();
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one design scope");
    };
    assert_eq!(
        scope
            .roots
            .iter()
            .map(|id| entity(id.as_str()))
            .collect::<Vec<_>>(),
        [2, 3, 7, 8]
    );
    let Container::Ordered { kind, members, .. } = container(ir, "catia:outer:container", 8) else {
        panic!("a set that lists a pad is a body");
    };
    assert_eq!(*kind, OrderedKind::Body);
    assert_eq!(
        members.iter().map(member).collect::<Vec<_>>(),
        [("feature", 9)]
    );
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignSetsUnlisted,
        "(HybridBody)"
    ));
    assert!(!has_loss(
        &result,
        CatiaLossCode::DesignTreeRecordsUnstated,
        "no set lists it"
    ));
    assert_eq!(design_findings(&result), Vec::<String>::new());
    assert_design_survives_cadir(ir);
}

/// A member whose compact class selects a blank catalog entry keeps its
/// place as a native placeholder, and the loss names it (§3.3).
#[test]
fn a_member_whose_class_is_blank_keeps_its_place() {
    let mut records = part();
    records[3].1 = compact(0x08, 0x37);
    let result = decode(
        outer_container_catpart(&stream(&records)).0,
        &DecodeOptions::default(),
    );
    let ir = result.ir();
    let Container::Ordered { members, .. } = container(ir, "catia:outer:container", 3) else {
        panic!("the main body is ordered");
    };
    assert_eq!(
        members.iter().map(member).collect::<Vec<_>>(),
        [("feature", 5), ("feature", 6)]
    );
    let placeholder = ir
        .design
        .features
        .iter()
        .find(|feature| entity(feature.id.as_str()) == 5)
        .unwrap();
    assert_eq!(
        operation(&placeholder.definition.operation),
        "catia:feature"
    );
    assert_eq!(placeholder.unstated, Some(Unstated::Members));
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignMembersUnread,
        "selects a blank catalog entry"
    ));
    assert_eq!(design_findings(&result), Vec::<String>::new());
    assert_design_survives_cadir(ir);
}

/// A rollback before a member whose record is unread is stated, and a loss
/// names it.
#[test]
fn a_rollback_before_an_unread_member_is_charged() {
    let mut records = part();
    records[4].1 = compact(0x08, 0x37);
    let result = decode(
        outer_container_catpart(&stream(&records)).0,
        &DecodeOptions::default(),
    );
    let Container::Ordered { rollback, .. } = container(result.ir(), "catia:outer:container", 3)
    else {
        panic!("the main body is ordered");
    };
    let Some(Rollback::Before(next)) = rollback else {
        panic!("a rollback before the next member");
    };
    assert_eq!(member(next), ("feature", 6));
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignRollbackUnread,
        "before entity 6"
    ));
    assert_eq!(design_findings(&result), Vec::<String>::new());
}

/// An in-work object that no body lists states no rollback, and a loss
/// names it.
#[test]
fn an_in_work_object_outside_every_body_is_charged() {
    let mut records = part();
    records[0].2[19] = 0x85;
    let result = decode(
        outer_container_catpart(&stream(&records)).0,
        &DecodeOptions::default(),
    );
    assert!(result
        .ir()
        .design
        .containers
        .iter()
        .all(|container| !matches!(
            container,
            Container::Ordered {
                rollback: Some(_),
                ..
            }
        )));
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignRollbackUnread,
        "entity 4"
    ));
}

/// A record the part root lists whose class has no operation family is a
/// native feature of the part's group, as in a set.
#[test]
fn a_root_record_of_a_class_with_no_family_is_a_native_feature() {
    for class in ["RelationSet", "String"] {
        let mut catalog = crate::test_support::test_feature_tree::CATALOG.to_vec();
        catalog.push(class);
        let mut records = part();
        records[2].1 = compact(0x0c, 0x43);
        let result = decode(
            outer_container_catpart(&stream_with_catalog(&records, &catalog)).0,
            &DecodeOptions::default(),
        );
        let ir = result.ir();
        let Container::Unordered { members, .. } = container(ir, "catia:outer:feature-group", 2)
        else {
            panic!("the part's group is unordered");
        };
        assert_eq!(
            members.iter().map(member).collect::<Vec<_>>(),
            [("feature", 4)]
        );
        let feature = ir
            .design
            .features
            .iter()
            .find(|feature| entity(feature.id.as_str()) == 4)
            .unwrap();
        assert_eq!(
            operation(&feature.definition.operation),
            format!("catia:{class}")
        );
        assert!(feature.unstated.is_none());
        assert_eq!(design_findings(&result), Vec::<String>::new());
        assert_design_survives_cadir(ir);
    }
}

/// A Boolean feature with a stored tool combines it into the body that lists it: the set is a root body, and
/// the Boolean picks its result at its rollback position and absorbs it
/// (§6, `Combine`; `catia.md` §7.3.2).
#[test]
fn a_boolean_absorbs_the_body_its_fields_select() {
    let mut catalog = crate::test_support::test_feature_tree::CATALOG.to_vec();
    catalog.extend(["Add", "Solid", "ToolList", "GSMTool"]);
    let add = 0x43;
    let solid = 0x44;
    let tool_list = 0x45;
    let mut records = part();
    let mut body = vec![FTR_LIST, 0x84, 0x81, 0x86];
    body.extend(escaped(0x2000));
    body.push(0x87);
    body.extend(escaped(0x2001));
    body.push(0x89);
    body.extend(escaped(0x2002));
    body.push(0xfe);
    records[1].2 = body;
    let boolean = vec![
        FTR_LIST, 0x82, 0x81, 0x8c, 0x81, tool_list, 0x82, 0x81, 0x8a, 0x81, 0xfe,
    ];
    let mut tool = vec![FTR_LIST, 0x82, 0x81, 0x8b];
    tool.extend(escaped(0x3001));
    tool.push(0xfe);
    records.push((8, compact(0x08, add), boolean));
    records.push((9, compact(0x08, HYBRID_BODY), tool));
    records.push((10, compact(0x08, PAD), vec![0xfe]));
    records.push((11, compact(0x08, solid), vec![0xfe]));
    let result = decode(
        outer_container_catpart(&stream_with_catalog(&records, &catalog)).0,
        &DecodeOptions::default(),
    );
    let ir = result.ir();
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one design scope");
    };
    assert_eq!(
        scope
            .roots
            .iter()
            .map(|id| entity(id.as_str()))
            .collect::<Vec<_>>(),
        [2, 3, 7, 9]
    );
    let tool = container(ir, "catia:outer:container", 9);
    let Container::Ordered { kind, members, .. } = tool else {
        panic!("the tool is a body");
    };
    assert_eq!(*kind, OrderedKind::Body);
    assert_eq!(
        members.iter().map(member).collect::<Vec<_>>(),
        [("feature", 10)]
    );
    let Container::Ordered { members, .. } = container(ir, "catia:outer:container", 3) else {
        panic!("the main body is ordered");
    };
    assert_eq!(
        members.iter().map(member).collect::<Vec<_>>(),
        [("feature", 5), ("feature", 6), ("feature", 8)]
    );
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| entity(feature.id.as_str()) == 8)
        .unwrap();
    let FeatureOperation::Combine(combine) = &feature.definition.operation else {
        panic!("the Boolean is a combine");
    };
    assert!(feature.unstated.is_none());
    assert_eq!(combine.op, Some(BooleanOp::Join));
    assert_eq!(combine.tools_after, Some(ToolDisposition::Absorbed));
    let target = combine.target.as_ref().expect("the Boolean's own body");
    assert_eq!(target.at, Anchor::Input);
    assert_eq!(body_results(&target.picks), [3]);
    assert_eq!(
        combine.tools.at,
        Anchor::Pinned(Position::After(Member::Container(tool.id().clone())))
    );
    assert_eq!(body_results(&combine.tools.picks), [9]);
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignSetsUnlisted,
        "(HybridBody, the tool of "
    ));
    assert_eq!(design_findings(&result), Vec::<String>::new());
    assert_design_survives_cadir(ir);

    let decode_records = |records: &[_]| {
        decode(
            outer_container_catpart(&stream_with_catalog(records, &catalog)).0,
            &DecodeOptions::default(),
        )
    };
    for fallback in [
        vec![tool_list, 0x82, 0x81, 0x8a, 0x81, 0xfe],
        vec![FTR_LIST, 0x83, 0x81, 0x8c, 0x81, 0x8a, 0x81, 0xfe],
        vec![
            FTR_LIST, 0x83, 0x81, 0x8c, 0x81, 0x8a, 0x81, tool_list, 0x82, 0x81, 0x8a, 0x81, 0xfe,
        ],
        vec![
            FTR_LIST, 0x83, 0x81, 0x8a, 0x81, 0x8c, 0x81, tool_list, 0x82, 0x81, 0x8a, 0x81, 0xfe,
        ],
    ] {
        records[6].2 = fallback;
        let result = decode_records(&records);
        let FeatureOperation::Combine(combine) = boolean_operation(&result) else {
            panic!("the Boolean is a combine");
        };
        assert_eq!(
            combine.tools.at,
            Anchor::Pinned(Position::After(Member::Container(tool.id().clone())))
        );
    }
    records[6].2 = vec![
        FTR_LIST, 0x83, 0x81, 0x8c, 0x81, 0x8a, 0x81, tool_list, 0x82, 0x81, 0x88, 0x81, 0xfe,
    ];
    let conflict = decode_records(&records);
    assert_unread_tool(&conflict);
    assert!(has_loss(
        &conflict,
        CatiaLossCode::DesignBooleanToolUnread,
        "select different bodies"
    ));
    assert!(!has_loss(
        &conflict,
        CatiaLossCode::DesignSetsUnlisted,
        "the tool of"
    ));

    records[6].2 = vec![FTR_LIST, 0x83, 0x81, 0x8a, 0x81, 0x8c, 0x81, 0xfe];
    let reversed = decode_records(&records);
    assert_unread_tool(&reversed);
    assert!(!has_loss(
        &reversed,
        CatiaLossCode::DesignSetsUnlisted,
        "the tool of"
    ));

    records[7].1 = compact(0x08, 0x46);
    records[6].2 = vec![FTR_LIST, 0x83, 0x81, 0x8c, 0x81, 0x8a, 0x81, 0xfe];
    let geometrical_set = decode_records(&records);
    assert_unread_tool(&geometrical_set);
    assert!(!has_loss(
        &geometrical_set,
        CatiaLossCode::DesignSetsUnlisted,
        "the tool of"
    ));
}

/// The bodies whose results `picks` names.
fn body_results<O: MemberOrder>(picks: &Picks<O>) -> Vec<u32> {
    let Picks::Named(picks) = picks else {
        panic!("named bodies");
    };
    picks
        .as_slice()
        .iter()
        .map(|pick| match &pick.target {
            PickTarget::ContainerResult(id) => entity(id.as_str()),
            other => panic!("a body's result: {other:?}"),
        })
        .collect()
}

fn assert_unread_tool(result: &EditableDecodeResult) {
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| entity(feature.id.as_str()) == 8)
        .unwrap();
    let FeatureOperation::Combine(combine) = &feature.definition.operation else {
        panic!("the Boolean is a combine");
    };
    assert_eq!(combine.op, Some(BooleanOp::Join));
    assert_eq!(
        (&combine.tools.at, &combine.tools.picks),
        (&Anchor::Input, &Picks::Unread)
    );
    assert_eq!(feature.unstated, Some(Unstated::Members));
    assert_eq!(design_findings(result), Vec::<String>::new());
}

fn boolean_operation(result: &EditableDecodeResult) -> &FeatureOperation {
    &result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| entity(feature.id.as_str()) == 8)
        .unwrap()
        .definition
        .operation
}

#[test]
fn a_body_with_only_imports_keeps_its_end_rollback() {
    let mut catalog = crate::test_support::test_feature_tree::CATALOG.to_vec();
    catalog.extend(["ListOfImports", "Solid"]);
    let mut records = part();
    records[0].2[19] = 0x88;
    records[5].2 = vec![0x32, 16, 0, 0, 0, 0x82, 0x81, 0x89, 0x81, 0xfe];
    records.push((8, compact(0x08, 0x44), vec![0xfe]));
    let result = decode(
        outer_container_catpart(&stream_with_catalog(&records, &catalog)).0,
        &DecodeOptions::default(),
    );
    assert!(matches!(
        container(result.ir(), "catia:outer:container", 7),
        Container::Ordered { rollback: Some(Rollback::End), members, .. } if members.is_empty()
    ));
    assert!(!has_loss(&result, CatiaLossCode::DesignMembersUnread, ""));
    assert!(!has_loss(
        &result,
        CatiaLossCode::DesignMemberListUnread,
        ""
    ));
    assert!(!has_loss(&result, CatiaLossCode::DesignRollbackUnread, ""));
    assert_eq!(design_findings(&result), Vec::<String>::new());

    records[5].2 = vec![FTR_LIST, 0x81, 0xfe];
    let unread_list = decode(
        outer_container_catpart(&stream_with_catalog(&records, &catalog)).0,
        &DecodeOptions::default(),
    );
    assert!(matches!(
        container(unread_list.ir(), "catia:outer:container", 7),
        Container::Ordered { rollback: Some(Rollback::End), members, .. } if members.is_empty()
    ));
    assert!(has_loss(
        &unread_list,
        CatiaLossCode::DesignMemberListUnread,
        ""
    ));
    assert!(!has_loss(
        &unread_list,
        CatiaLossCode::DesignRollbackUnread,
        ""
    ));
}

#[test]
fn duplicate_membership_identifies_the_omitted_position() {
    let mut records = part();
    records[0].2[1] = 0x85;
    records[0]
        .2
        .splice(18..18, [0x84].into_iter().chain(escaped(0x1001)));
    let result = decode(
        outer_container_catpart(&stream(&records)).0,
        &DecodeOptions::default(),
    );
    let Container::Ordered { members, .. } = container(result.ir(), "catia:outer:container", 3)
    else {
        panic!("the first body placement survives");
    };
    assert_eq!(
        members.iter().map(member).collect::<Vec<_>>(),
        [("feature", 5), ("feature", 6)]
    );
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignTreeRecordsUnstated,
        "membership at position 4 for entity 3"
    ));
    assert!(!has_loss(
        &result,
        CatiaLossCode::DesignTreeRecordsUnstated,
        "members they list"
    ));
    assert_eq!(design_findings(&result), Vec::<String>::new());
}

#[test]
fn a_disconnected_membership_cycle_is_reported_as_unreachable() {
    let mut records = part();
    records.extend([
        (
            8,
            compact(0x08, HYBRID_BODY),
            vec![FTR_LIST, 0x82, 0x81, 0x8a, 0x81, 0xfe],
        ),
        (
            9,
            compact(0x08, HYBRID_BODY),
            vec![FTR_LIST, 0x82, 0x81, 0x89, 0x81, 0xfe],
        ),
    ]);
    let result = decode(
        outer_container_catpart(&stream(&records)).0,
        &DecodeOptions::default(),
    );
    let scope = &result.ir().design.scopes[0];
    assert_eq!(
        scope
            .roots
            .iter()
            .map(|id| entity(id.as_str()))
            .collect::<Vec<_>>(),
        [2, 3, 7]
    );
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignTreeRecordsUnstated,
        "unreachable from every stated root"
    ));
    assert!(!has_loss(
        &result,
        CatiaLossCode::DesignTreeRecordsUnstated,
        "no set lists it"
    ));
}

#[test]
fn solid_kind_survives_a_conflicting_earlier_membership() {
    let mut records = part();
    records[5].1 = compact(0x08, HYBRID_BODY);
    records[5].2 = vec![FTR_LIST, 0x82, 0x81, 0x86, 0x81, 0xfe];
    let result = decode(
        outer_container_catpart(&stream(&records)).0,
        &DecodeOptions::default(),
    );
    assert!(matches!(
        container(result.ir(), "catia:outer:container", 7),
        Container::Ordered { kind: OrderedKind::Body, members, .. } if members.is_empty()
    ));
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignTreeRecordsUnstated,
        "membership at position 1 for entity 5"
    ));
    assert!(!has_loss(&result, CatiaLossCode::DesignSetKindUnread, ""));
    assert_eq!(design_findings(&result), Vec::<String>::new());
}

#[test]
fn a_conflicting_current_feature_charges_the_unread_rollback() {
    use crate::test_support::test_feature_tree::CURRENT_FEATURE;

    let mut records = part();
    records[0].2.splice(20..20, [CURRENT_FEATURE, 0x87]);
    let result = decode(
        outer_container_catpart(&stream(&records)).0,
        &DecodeOptions::default(),
    );
    assert!(matches!(
        container(result.ir(), "catia:outer:container", 3),
        Container::Ordered { rollback: None, .. }
    ));
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignRollbackUnread,
        "unread CurrentFeature"
    ));

    records[0].2.drain(18..22);
    let absent = decode(
        outer_container_catpart(&stream(&records)).0,
        &DecodeOptions::default(),
    );
    assert!(!has_loss(&absent, CatiaLossCode::DesignRollbackUnread, ""));
}

/// Feature-tree records with no part root leave the tree unread, and a loss
/// says so.
#[test]
fn a_tree_without_a_part_root_is_charged() {
    let records = part().split_off(1);
    let result = decode(
        outer_container_catpart(&stream(&records)).0,
        &DecodeOptions::default(),
    );
    assert!(result.ir().design.containers.is_empty());
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignTreeRecordsUnstated,
        "feature tree is not read"
    ));
}

/// A part that stores no part root keeps each feature the decoder types as a
/// member of the part's group, and a loss names it.
#[test]
fn a_feature_no_read_set_lists_is_a_member_of_the_part_group() {
    let result = decode(principal_plane_part("xy-plane"), &DecodeOptions::default());
    let ir = result.ir();
    assert_root_owns_every_body(ir);
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one design scope");
    };
    assert_eq!(
        scope
            .roots
            .iter()
            .map(cadmpeg_ir::design::ids::ContainerId::as_str)
            .collect::<Vec<_>>(),
        ["catia:outer:feature-group#root"]
    );
    let [Container::Unordered { kind, members, .. }] = ir.design.containers.as_slice() else {
        panic!("one unordered group");
    };
    assert_eq!(*kind, UnorderedKind::Group);
    let [feature] = ir.design.features.as_slice() else {
        panic!("one design feature");
    };
    assert_eq!(
        members.iter().collect::<Vec<_>>(),
        [&Member::Feature(feature.id.clone())]
    );
    assert_eq!(
        origin_plane(&feature.definition.operation),
        (PrincipalEntity::XyPlane, Anchor::Current)
    );
    assert!(feature.unstated.is_none());
    assert!(result.report().losses.iter().any(|loss| loss.code
        == CatiaLossCode::DesignFeaturesUngrouped.note("").code
        && loss.message.contains(feature.id.as_str())));
    assert_eq!(design_findings(&result), Vec::<String>::new());
    assert_design_survives_cadir(ir);
}

/// The part's xy, yz, and zx planes are origin features on the matching
/// principal planes, members of the part's group (§6.2).
#[test]
fn the_part_planes_are_origin_datums_on_the_principal_planes() {
    for (class, entity) in [
        ("xy-plane", PrincipalEntity::XyPlane),
        ("yz-plane", PrincipalEntity::YzPlane),
        ("zx-plane", PrincipalEntity::XzPlane),
    ] {
        let result = decode(principal_plane_part(class), &DecodeOptions::default());
        let ir = result.ir();
        let [feature] = ir.design.features.as_slice() else {
            panic!("one design feature");
        };
        assert_eq!(
            origin_plane(&feature.definition.operation),
            (entity, Anchor::Current)
        );
        assert!(feature.unstated.is_none());
        assert_eq!(design_findings(&result), Vec::<String>::new());
        assert_design_survives_cadir(ir);
    }
}

/// The plane construction of a design sketch: its inputs and its resolved
/// frame.
fn sketch_plane(
    sketch: &cadmpeg_ir::design::ops::sketch::Sketch,
) -> &cadmpeg_ir::design::construction::Construction<cadmpeg_ir::design::construction::kinds::Frame>
{
    let SketchPlane::Placed(plane) = &sketch.plane else {
        panic!("a sketch on a plane");
    };
    assert!(plane.after.is_empty());
    plane
}

/// A sketch record of the part's tree that the decoder reads no sketch for
/// is an unresolved sketch feature (§3.3, §6.1).
#[test]
fn a_tree_sketch_with_no_decoded_sketch_is_an_unresolved_sketch() {
    let mut records = part();
    records[2].1 = compact(0x0c, SKETCH);
    records[3].1 = compact(0x08, SKETCH);
    let result = decode(
        outer_container_catpart(&stream_with_sketches(&records)).0,
        &DecodeOptions::default(),
    );
    let ir = result.ir();
    assert_eq!(
        ir.design
            .features
            .iter()
            .map(|feature| (
                entity(feature.id.as_str()),
                operation(&feature.definition.operation)
            ))
            .collect::<Vec<_>>(),
        [
            (4, "unresolved Sketch".to_owned()),
            (5, "unresolved Sketch".to_owned()),
            (6, "Extrude NewBody".to_owned()),
        ]
    );
    assert!(ir
        .design
        .features
        .iter()
        .filter(|feature| matches!(entity(feature.id.as_str()), 4..=6))
        .all(|feature| feature.unstated == Some(Unstated::Members)));
    assert!(ir.design.sketches.is_empty());
    assert_eq!(design_findings(&result), Vec::<String>::new());
    assert_design_survives_cadir(ir);
}

/// A sketch whose placement the decoder resolves keeps its frame: the
/// origin, the u axis as x, the normal as z, and z × x as y (§6.1).
#[test]
fn a_decoded_sketch_keeps_its_resolved_frame() {
    let result = decode(placed_sketch_catpart(), &DecodeOptions::default());
    let ir = result.ir();
    let [feature] = ir.design.features.as_slice() else {
        panic!("one design feature");
    };
    let [sketch] = ir.design.sketches.as_slice() else {
        panic!("one design sketch");
    };
    assert_eq!(
        feature.definition.operation,
        FeatureOperation::Sketch(sketch.id.clone())
    );
    assert_eq!(feature.unstated, Some(Unstated::Members));
    assert_eq!(sketch.owner, feature.id);
    assert_eq!(sketch.native_ref, feature.native_ref);
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignSketchEntitiesUnread,
        sketch.id.as_str()
    ));
    let plane = sketch_plane(sketch);
    assert!(plane.inputs.is_empty());
    let frame = plane.resolved.as_ref().unwrap();
    assert_eq!(*frame.origin.as_raw(), Point3::new(0.0, 0.0, 0.0));
    assert_eq!(
        [frame.x_axis, frame.y_axis, frame.z_axis].map(|axis| *axis.as_raw()),
        [
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        ]
    );
    assert_eq!(design_findings(&result), Vec::<String>::new());
    assert_design_survives_cadir(ir);
}

/// A stored constraint is a `Native` relation `catia:<kind>` with one model
/// operand. The operand's record is the pick's name. Each stored property
/// is its own text option, and the operand's class and index are options
/// beside that name (§6.1).
#[test]
fn a_native_sketch_constraint_is_a_native_relation_of_its_sketch() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
    use cadmpeg_ir::design::ops::sketch::Operand;
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::design::selection::Picked;

    use crate::sketch::record::{ConstraintOperand, ConstraintRecord, SketchFrame, SketchRecord};

    let mut ir = decode(placed_sketch_catpart(), &DecodeOptions::default())
        .ir()
        .clone();
    let sketch = ir.design.sketches[0].id.clone();
    let feature = ir.design.sketches[0].owner.clone();
    let record = ConstraintRecord {
        id: cadmpeg_ir::design::ids::SketchConstraintId::mint(
            "catia:outer:sketch-constraint#0000000000-0000000009".to_owned(),
        )
        .unwrap(),
        sketch: sketch.clone(),
        kind: cadmpeg_core::nonblank_literal!("Distance"),
        properties: std::collections::BTreeMap::from([(
            "catia_framing".to_owned(),
            "range".to_owned(),
        )]),
        operand: ConstraintOperand {
            native_kind: cadmpeg_core::nonblank_literal!("Length"),
            field: None,
            role: None,
            object_index: Some(3),
            native_ref: Some("catia:outer:entity-record#source".to_owned()),
        },
        native_ref: Some("catia:outer:entity-record#range".to_owned()),
    };
    let native_ref = ir.design.sketches[0]
        .native_ref
        .clone()
        .unwrap()
        .as_str()
        .to_owned();
    let operations = [Record {
        id: feature.clone(),
        native_ref: native_ref.clone(),
        ordinal: 0,
        operation: Operation::Sketch(Box::new(SketchRecord {
            id: sketch.clone(),
            feature,
            native_ref,
            frame: Some(SketchFrame {
                origin: Point3::new(0.0, 0.0, 0.0),
                normal: Vector3::new(1.0, 0.0, 0.0),
                u_axis: Vector3::new(0.0, 1.0, 0.0),
            }),
        })),
        parents: Vec::new(),
    }];
    ir.design = cadmpeg_ir::document::Design::default();
    let mut losses = Vec::new();
    crate::test_support::with_service_context(|ctx| {
        crate::design_v11::project(
            ctx,
            &mut ir,
            &crate::native::CatiaNative::default(),
            &crate::decode::ModelingGraphScope::Unscoped,
            &crate::design_v11::Records {
                parameters: &[],
                constraints: std::slice::from_ref(&record),
                operations: &operations,
            },
            &mut losses,
        )
    })
    .unwrap();
    let [constraint] = ir.design.sketch_constraints.as_slice() else {
        panic!("one design constraint");
    };
    assert_eq!(constraint.id, record.id);
    assert_eq!(constraint.sketch, sketch);
    assert!(constraint.active.is_none());
    assert_eq!(
        constraint
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some("catia:outer:entity-record#range")
    );
    let SketchRelation::Native {
        kind,
        operands,
        values,
    } = &constraint.relation
    else {
        panic!("a native relation");
    };
    assert_eq!(kind.as_str(), "catia:Distance");
    assert!(values.is_empty());
    let [Operand::Model(selection)] = operands.as_slice() else {
        panic!("one model operand");
    };
    assert_eq!(selection.at, Anchor::Current);
    let Picks::Named(picks) = &selection.picks else {
        panic!("a named pick");
    };
    assert_eq!(
        picks.as_slice(),
        &[Picked {
            target: PickTarget::Native { within: None },
            context: None,
            native: Some(NativeName {
                codec: cadmpeg_ir::codec_id!("catia"),
                value: NativeNameValue::Text(cadmpeg_core::nonblank_literal!(
                    "catia:outer:entity-record#source"
                )),
            }),
            domain: None,
            witness: None,
            resolved: None,
            resolution: None,
        }]
    );
    let text = |key: &str| {
        let Some(NativeOption::Text(Dimension::Literal(text))) = constraint.native_options.get(
            &cadmpeg_ir::design::names::CodecName::new(&cadmpeg_ir::codec_id!("catia"), key)
                .unwrap(),
        ) else {
            panic!("a text option {key}");
        };
        text.as_str().to_owned()
    };
    assert_eq!(text("framing"), "range");
    assert_eq!(text("operand.kind"), "Length");
    let Some(NativeOption::Integer(Dimension::Literal(index))) = constraint.native_options.get(
        &cadmpeg_ir::design::names::CodecName::new(
            &cadmpeg_ir::codec_id!("catia"),
            "operand.index",
        )
        .unwrap(),
    ) else {
        panic!("an index option");
    };
    assert_eq!(*index, 3);
    assert_design_survives_cadir(&ir);
}

/// An operand with neither a record nor an index is unread. Its class stays
/// the `operand.kind` option, so two operands of one class are not one pick.
#[test]
fn an_operand_with_neither_record_nor_index_is_unread() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ids::SketchConstraintId;
    use cadmpeg_ir::design::ops::sketch::Operand;
    use cadmpeg_ir::design::options::NativeOption;

    use crate::sketch::record::{ConstraintOperand, ConstraintRecord};

    let record = ConstraintRecord {
        id: SketchConstraintId::mint(
            "catia:outer:sketch-constraint#0000000000-0000000009".to_owned(),
        )
        .unwrap(),
        sketch: cadmpeg_ir::design::ids::SketchId::mint(
            "catia:outer:sketch#0000000000-0000000001".to_owned(),
        )
        .unwrap(),
        kind: cadmpeg_core::nonblank_literal!("Distance"),
        properties: std::collections::BTreeMap::new(),
        operand: ConstraintOperand {
            native_kind: cadmpeg_core::nonblank_literal!("Length"),
            field: Some(cadmpeg_core::nonblank_literal!("value")),
            role: None,
            object_index: None,
            native_ref: None,
        },
        native_ref: None,
    };
    let constraint = super::sketches::constraint(&record, Anchor::Current).unwrap();
    let SketchRelation::Native { operands, .. } = &constraint.relation else {
        panic!("a native relation");
    };
    let [Operand::Model(selection)] = operands.as_slice() else {
        panic!("one model operand");
    };
    assert_eq!(selection.picks, Picks::Unread);
    let option = |key: &str| {
        constraint.native_options.get(
            &cadmpeg_ir::design::names::CodecName::new(&cadmpeg_ir::codec_id!("catia"), key)
                .unwrap(),
        )
    };
    assert_eq!(
        option("operand.kind"),
        Some(&NativeOption::Text(Dimension::Literal(
            cadmpeg_core::nonblank_literal!("Length")
        )))
    );
    assert_eq!(
        option("operand.field"),
        Some(&NativeOption::Text(Dimension::Literal(
            cadmpeg_core::nonblank_literal!("value")
        )))
    );
    assert!(option("operand.index").is_none());
}

#[test]
fn a_part_with_no_history_states_no_design_record() {
    let result = decode(
        crate::test_support::test_container::standard_catpart(),
        &DecodeOptions::default(),
    );
    let ir = result.ir();
    assert!(ir.design.scopes.is_empty());
    assert!(ir.design.features.is_empty());
    assert!(ir.design.parameters.is_empty());
    assert_root_owns_every_body(ir);
}

#[test]
fn a_geometry_decode_states_no_design_record() {
    let options = DecodeOptions {
        demand: cadmpeg_core::decode::DecodeDepth::Geometry.into(),
        ..DecodeOptions::default()
    };
    let result = decode(standard_catpart_with_formula_relation(4, false), &options);
    let ir = result.ir();
    assert!(ir.design.scopes.is_empty());
    assert!(ir.design.parameters.is_empty());
    assert_root_owns_every_body(ir);
}

/// Zero-based ordinals of the classes a profile part appends to [`CATALOG`].
const SKETCH_CLASS: u32 = 15;
const PROFILE_CLASS: u32 = 16;
const PROFILE_LIST_NAME: u32 = 17;
const PAD_CLASS: u32 = 12;
const POCKET_TAG: u8 = 0x34 + 18;

/// A record of the part, with the definition of its entity.
struct ProfileRecord {
    entity: u32,
    definition: Vec<u8>,
    object: Vec<u8>,
}

/// A record of `class` that entity `owner` owns.
fn owned(entity: u32, owner: u32, class: u32, payload: &[u8]) -> ProfileRecord {
    let field = SeparatorField::new(0x14, 0xa4, owner, class, None);
    ProfileRecord {
        entity,
        definition: field.entity_record(entity, &[]),
        object: field.object_record(payload),
    }
}

/// A feature record of compact class tag `class`.
fn feature(entity: u32, class: u8, payload: &[u8]) -> ProfileRecord {
    ProfileRecord {
        entity,
        definition: entity_table_record_with_definition_and_value(
            entity,
            &compact(0x08, class),
            &[],
        ),
        object: object_graph_record(&[0x12, 0x82, 0x84], payload),
    }
}

/// The field key that selects catalog entry `name`.
fn field_key(name: u32) -> Vec<u8> {
    let mut key = vec![0x32];
    key.extend((name + 1).to_le_bytes());
    key
}

/// A payload of one `Profile` key for each of `profiles`.
fn profile_keys(profiles: &[u8]) -> Vec<u8> {
    let mut payload = Vec::new();
    for profile in profiles {
        payload.extend(field_key(PROFILE_CLASS));
        payload.push(0x81 + profile);
    }
    payload.push(0xfe);
    payload
}

/// A `ProfileList` key and the reference list of `members`.
fn profile_list(members: &[u8]) -> Vec<u8> {
    let mut payload = field_key(PROFILE_LIST_NAME);
    payload.extend([0x81 + u8::try_from(members.len()).unwrap(), 0x81]);
    for member in members {
        payload.extend([0x81 + member, 0x82]);
    }
    payload.push(0xfe);
    payload
}

/// An object list of `members`.
fn object_list(members: &[u8]) -> Vec<u8> {
    let count = u8::try_from(members.len()).unwrap();
    let mut list = vec![0x3b, 0x81 + count];
    if count != 0 {
        list.push(0x81);
        for member in members {
            list.extend([0x81 + member, 0x81]);
        }
    }
    list.push(0xfe);
    list
}

/// A part whose main body lists `members`, among them entity 5 of compact
/// class tag `solid`; entity 9 is a decoded sketch with `roster` as the
/// payload of its owner record. `records` are added to the graph.
fn profile_part(
    members: &[u8],
    solid: u8,
    roster: &[u8],
    records: Vec<ProfileRecord>,
) -> EditableDecodeResult {
    let mut tree = part();
    tree.remove(4);
    let mut body = vec![FTR_LIST, 0x81 + u8::try_from(members.len()).unwrap(), 0x81];
    for member in members {
        body.push(0x81 + member);
        body.extend(escaped(0x2000 + u32::from(*member)));
    }
    body.push(0xfe);
    tree[1].2 = body;
    tree[3].1 = compact(0x08, solid);

    let mut all = tree
        .into_iter()
        .map(|(entity, prefix, payload)| ProfileRecord {
            entity,
            definition: entity_table_record_with_definition_and_value(entity, &prefix, &[]),
            object: object_graph_record(&[0x12, 0x82, 0x84], &payload),
        })
        .collect::<Vec<_>>();
    all.push(owned(9, 3, SKETCH_CLASS, roster));
    all.push(owned(10, 9, SKETCH_CLASS, &[0xfe]));
    for record in records {
        all.retain(|held| held.entity != record.entity);
        all.push(record);
    }
    all.sort_by_key(|record| record.entity);
    let (entities, objects): (Vec<_>, Vec<_>) = all
        .into_iter()
        .map(|record| (record.definition, record.object))
        .unzip();
    let mut bytes = paired_object_graph(entities, &objects);
    let mut catalog = CATALOG.to_vec();
    catalog.extend(["PRTSketch", "Profile", "ProfileList", "Pocket"]);
    bytes.extend(catalog_stream(&catalog));
    let result = decode(outer_container_catpart(&bytes).0, &DecodeOptions::default());
    assert_eq!(result.ir().design.sketches.len(), 1);
    assert_eq!(design_findings(&result), Vec::<String>::new());
    result
}

/// Entity 5 selects entity 11, its `Profile`, which states `members`.
fn profile_of_five(solid: u8, members: &[u8]) -> Vec<ProfileRecord> {
    vec![
        feature(5, solid, &profile_keys(&[11])),
        owned(11, 5, PROFILE_CLASS, &profile_list(members)),
    ]
}

fn extrudes(result: &EditableDecodeResult) -> Vec<&Extrude> {
    result
        .ir()
        .design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Extrude(extrude) => Some(&**extrude),
            _ => None,
        })
        .collect()
}

fn assert_takes_whole_sketch(result: &EditableDecodeResult) {
    let sketch = result.ir().design.sketches[0].id.clone();
    assert_eq!(
        extrudes(result)[0].profile,
        selections::named(
            Anchor::Input,
            vec![selections::picked(PickTarget::Sketch(sketch))]
        )
        .unwrap()
    );
    assert!(has_loss(
        result,
        CatiaLossCode::DesignProfileContoursAssumed,
        "entity 5"
    ));
    assert_design_survives_cadir(result.ir());
}

fn assert_profiles_unread(result: &EditableDecodeResult, case: &str) {
    for extrude in extrudes(result) {
        assert_eq!(extrude.profile, selections::unread(Anchor::Input), "{case}");
    }
    assert!(
        !has_loss(result, CatiaLossCode::DesignProfileContoursAssumed, ""),
        "{case}"
    );
}

/// A Pad and a Pocket whose own record holds a `Profile` key to a leaf
/// record take the sketch that the record states.
#[test]
fn a_pad_and_a_pocket_take_the_sketch_of_their_profile() {
    for (solid, boolean) in [(PAD, "Extrude NewBody"), (POCKET_TAG, "Extrude Cut")] {
        let result = profile_part(&[9, 5], solid, &[0xfe], profile_of_five(solid, &[9]));
        assert_takes_whole_sketch(&result);
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| entity(feature.id.as_str()) == 5)
            .unwrap();
        assert_eq!(operation(&feature.definition.operation), boolean);
        assert_eq!(feature.unstated, Some(Unstated::Members));
    }
}

/// The contour a feature uses is not read: a sketch of several members is
/// taken whole, and the loss names that reading.
#[test]
fn a_sketch_of_several_members_is_taken_whole() {
    let result = profile_part(
        &[9, 5],
        PAD,
        &object_list(&[20, 21]),
        profile_of_five(PAD, &[9]),
    );
    assert_takes_whole_sketch(&result);
}

/// A sketch the body lists after the feature is named by its design object.
#[test]
fn a_profile_sketch_listed_after_the_feature_is_a_native_pick() {
    let result = profile_part(&[5, 9], PAD, &[0xfe], profile_of_five(PAD, &[9]));
    let sketch = &result.ir().design.sketches[0];
    let object = sketch.native_ref.as_ref().unwrap().as_str();
    let pick = selections::picked_record(PickTarget::Native { within: None }, object).unwrap();
    assert_eq!(
        extrudes(&result)[0].profile,
        selections::named(Anchor::Input, vec![pick]).unwrap()
    );
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignProfileContoursAssumed,
        "entity 5"
    ));
}

#[test]
fn a_sketch_that_two_features_select_gives_neither_a_profile() {
    let mut records = profile_of_five(PAD, &[9]);
    records.push(feature(13, PAD, &profile_keys(&[14])));
    records.push(owned(14, 13, PROFILE_CLASS, &profile_list(&[9])));
    let result = profile_part(&[9, 5, 13], PAD, &[0xfe], records);
    assert_eq!(extrudes(&result).len(), 2);
    assert_profiles_unread(&result, "reuse");
}

#[test]
fn a_profile_that_selects_a_part_of_its_sources_is_unread() {
    let mut followed = profile_list(&[9]);
    followed.truncate(followed.len() - 1);
    followed.extend([0x85, 0x85, 0xfe]);
    let mut bare = field_key(PROFILE_LIST_NAME);
    bare.extend([0x8a, 0xfe]);
    let mut reference = profile_list(&[9]);
    reference.truncate(reference.len() - 2);
    reference.extend([0x81, 0x85, 0xfe]);
    for (case, payload) in [
        ("two members", profile_list(&[9, 4])),
        ("a selector after the list", followed),
        ("a reference that is no list", bare),
        ("a reference in place of the identity", reference),
    ] {
        let records = vec![
            feature(5, PAD, &profile_keys(&[11])),
            owned(11, 5, PROFILE_CLASS, &payload),
        ];
        let result = profile_part(&[9, 5], PAD, &[0xfe], records);
        assert_profiles_unread(&result, case);
    }
}

#[test]
fn a_sketch_that_the_body_of_the_feature_does_not_list_is_no_profile() {
    let result = profile_part(&[5], PAD, &[0xfe], profile_of_five(PAD, &[9]));
    assert_profiles_unread(&result, "no body membership");
}

#[test]
fn an_earlier_sketch_that_no_profile_selects_leaves_the_profile_unread() {
    let orphan = || owned(13, 3, SKETCH_CLASS, &[0xfe]);
    let mut records = profile_of_five(PAD, &[9]);
    records.push(orphan());
    let result = profile_part(&[13, 9, 5], PAD, &[0xfe], records);
    assert_profiles_unread(&result, "orphaned predecessor");

    let mut records = profile_of_five(PAD, &[9]);
    records.push(orphan());
    let result = profile_part(&[9, 5, 13], PAD, &[0xfe], records);
    assert_takes_whole_sketch(&result);
}

/// An unread earlier member can be the replaced sketch, also where a profile
/// selects it.
#[test]
fn an_earlier_unread_member_leaves_the_profile_unread() {
    let mut records = profile_of_five(PAD, &[9]);
    // Tag 0x37 selects a blank catalog entry.
    records.push(feature(13, 0x37, &[0xfe]));
    records.push(feature(15, PAD, &profile_keys(&[16])));
    records.push(owned(16, 15, PROFILE_CLASS, &profile_list(&[13])));
    let result = profile_part(&[13, 9, 5, 15], PAD, &[0xfe], records);
    assert_eq!(extrudes(&result).len(), 2);
    assert_profiles_unread(&result, "unread predecessor");
}

#[test]
fn a_profile_that_is_not_one_owned_record_with_one_sketch_is_unread() {
    let pad = |profiles: &[u8]| feature(5, PAD, &profile_keys(profiles));
    let profile = |entity, owner| owned(entity, owner, PROFILE_CLASS, &profile_list(&[9]));
    let cases = [
        ("no Profile key", vec![profile(11, 5)]),
        (
            "two Profile keys",
            vec![pad(&[11, 13]), profile(11, 5), profile(13, 5)],
        ),
        (
            "a record of another class",
            vec![pad(&[11]), owned(11, 5, SKETCH_CLASS, &profile_list(&[9]))],
        ),
        (
            "a Profile another entity owns",
            vec![pad(&[11]), profile(11, 3)],
        ),
        (
            "no ProfileList key",
            vec![pad(&[11]), owned(11, 5, PROFILE_CLASS, &[0xfe])],
        ),
        ("a member that is no sketch", profile_of_five(PAD, &[4])),
        (
            "an ownership cycle",
            vec![
                owned(5, 11, PAD_CLASS, &profile_keys(&[11])),
                profile(11, 5),
            ],
        ),
    ];
    for (case, records) in cases {
        let result = profile_part(&[9, 5], PAD, &[0xfe], records);
        assert_profiles_unread(&result, case);
    }
}
