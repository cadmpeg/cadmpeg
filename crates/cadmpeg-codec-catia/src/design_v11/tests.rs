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
use cadmpeg_ir::design::options::{Boolean, BooleanOp};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::selection::{Anchor, MemberOrder, PickTarget, Picks, PrincipalEntity};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::check::Check;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::{CadIr, ReadOptions};
use cadmpeg_test_support::EditableDecodeResult;

use crate::loss::CatiaLossCode;
use crate::operation::{Operation, Record};
use crate::test_support::test_container::outer_container_catpart;
use crate::test_support::test_feature_tree::{
    compact, escaped, part, stream, stream_with_catalog, stream_with_sketches, CATALOG, FTR_LIST,
    GSM_PLANE, HYBRID_BODY, PAD, SKETCH,
};
use crate::test_support::test_formula::standard_catpart_with_formula_relation;
use crate::test_support::test_object_graph::{
    catalog_stream, entity_backed_object_graph, object_graph_record,
};
use crate::test_support::test_sketch_bindings::placed_sketch_catpart;
use crate::CatiaCodec;

fn decode(bytes: Vec<u8>, options: &DecodeOptions) -> EditableDecodeResult {
    EditableDecodeResult::from(CatiaCodec.decode(&mut Cursor::new(bytes), options).unwrap())
}

fn principal_plane_part(class: &str) -> Vec<u8> {
    let records = [
        object_graph_record(&[0x12, 0x82, 0x84], &[0xfe]),
        object_graph_record(&[0x12, 0x82, 0x84], &[0xfe]),
    ];
    let mut stream = entity_backed_object_graph(&records, &[2, 3]);
    stream.extend(catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        class,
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

/// A catalog that opens with `catalogManager` stores the part name as the
/// root's class. The root is the record whose payload has `_FtrList`,
/// `MainTool`, and `_ReferencePlanes`. Its body lists the pad.
#[test]
fn a_part_name_root_lists_the_body_and_its_pad() {
    let catalog = [
        "catalogManager",
        "catalogLinks",
        "",
        "Part1",
        "_FtrList",
        "CurrentFeature",
        "MainTool",
        "HybridBody",
        "Pad",
        "xy-plane",
        "_ReferencePlanes",
    ];
    let ftr = 0x38;
    let current = 0x39;
    let main = 0x3a;
    let hybrid = 0x3b;
    let pad = 0x3c;
    let plane = 0x3d;
    let planes = 0x3e;
    let mut root = vec![ftr, 0x83, 0x81, 0x85];
    root.extend(escaped(0x1000));
    root.push(0x84);
    root.extend(escaped(0x1001));
    root.extend([current, 0x86, main, 0x84, planes, 0x82, 0x81, 0x85]);
    root.extend(escaped(0x1002));
    root.push(0xfe);
    let mut body = vec![ftr, 0x82, 0x81, 0x86];
    body.extend(escaped(0x2000));
    body.push(0xfe);
    let records = vec![
        (2, vec![0x37], root),
        (3, vec![hybrid, 0x80, 0, 0, 0, 0], body),
        (4, vec![plane], vec![0xfe]),
        (5, vec![pad, 0x80, 0, 0, 0, 0], vec![0xfe]),
    ];
    let result = decode(
        outer_container_catpart(&stream_with_catalog(&records, &catalog)).0,
        &DecodeOptions::default(),
    );
    assert_eq!(design_findings(&result), Vec::<String>::new());
    let ir = result.ir();
    let Container::Ordered { kind, members, .. } = container(ir, "catia:outer:container", 3) else {
        panic!("the main body is ordered");
    };
    assert_eq!(*kind, OrderedKind::Body);
    assert_eq!(
        members.iter().map(member).collect::<Vec<_>>(),
        [("feature", 5)]
    );
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| entity(feature.id.as_str()) == 5)
        .expect("the pad");
    assert_eq!(operation(&feature.definition.operation), "Extrude NewBody");
    let plane_feature = ir
        .design
        .features
        .iter()
        .find(|feature| entity(feature.id.as_str()) == 4)
        .expect("the plane");
    assert_eq!(
        origin_plane(&plane_feature.definition.operation),
        (PrincipalEntity::XyPlane, Anchor::Current)
    );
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

/// A compact entity that selects `PRTSketch` and then `Sketch` is a sketch.
/// Its object-record references are the roster. A support chart on that
/// roster does not place the sketch. Point and line packets transfer in
/// sketch coordinates, and the sketch reports the entity loss (§7.3).
#[test]
fn a_compact_sketch_transfers_point_and_line_curves_in_sketch_coordinates() {
    use crate::test_support::test_feature_tree::{
        stream_with_catalog_values, ValuedEntity, CATALOG,
    };

    let mut catalog = CATALOG.to_vec();
    catalog.extend(["PRTSketch", "Sketch", "SketchSupport", "2DPoint", "2DLine"]);
    let mut records = part()
        .into_iter()
        .map(|(entity_id, prefix, payload)| ValuedEntity {
            entity_id,
            prefix,
            payload,
            value: Vec::new(),
        })
        .collect::<Vec<_>>();
    records[3].prefix = vec![0x00, 0x08, SKETCH, SKETCH + 1];
    // `81` plus the compact entity atom: entities 8, 9, and 10.
    records[3].payload = vec![0x81, 0x88, 0x81, 0x89, 0x81, 0x8a, 0xfe];
    records.push(ValuedEntity {
        entity_id: 8,
        prefix: vec![0x00, 0x08, 0x45, 0x45],
        payload: vec![0xfe],
        value: field_packet(support_chart()),
    });
    records.push(ValuedEntity {
        entity_id: 9,
        prefix: vec![0x00, 0x08, 0x46, 0x46],
        payload: vec![0xfe],
        value: field_packet(point_packet(1.0, 2.0)),
    });
    records.push(ValuedEntity {
        entity_id: 10,
        prefix: vec![0x00, 0x08, 0x47, 0x47],
        payload: vec![0xfe],
        value: field_packet(line_packet()),
    });
    // A second sketch names the same point record. Each sketch keeps the
    // shared curve under its own entity identity.
    records.push(ValuedEntity {
        entity_id: 11,
        prefix: vec![0x00, 0x08, SKETCH, SKETCH + 1],
        payload: vec![0x81, 0x89, 0xfe],
        value: Vec::new(),
    });
    let result = decode(
        outer_container_catpart(&stream_with_catalog_values(&records, &catalog)).0,
        &DecodeOptions::default(),
    );
    let ir = result.ir();
    let sketch = ir
        .design
        .sketches
        .iter()
        .find(|sketch| entity(sketch.id.as_str()) == 5)
        .expect("the compact sketch");
    // The fixture holds no design object for the sketch entity, so the
    // paired object record is the native record.
    assert!(sketch
        .native_ref
        .as_ref()
        .is_some_and(|record| record.as_str().contains("object-record")));
    let plane = sketch_plane(sketch);
    assert!(plane.resolved.is_none());
    assert_eq!(plane.inputs.len(), 1);
    let curves = ir
        .design
        .sketch_entities
        .iter()
        .filter(|entity| entity.sketch == sketch.id)
        .map(|entity| match &entity.definition {
            cadmpeg_ir::design::ops::sketch::EntityDefinition::Free(curve) => curve.clone(),
            cadmpeg_ir::design::ops::sketch::EntityDefinition::Defined { .. } => {
                panic!("free curve")
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(curves.len(), 2);
    assert!(
        curves.contains(&cadmpeg_ir::design::ops::sketch::PlanarCurve::Point(
            cadmpeg_ir::units::FinitePoint2::new(cadmpeg_ir::math::Point2::new(1.0, 2.0)).unwrap()
        ))
    );
    assert!(
        curves.contains(&cadmpeg_ir::design::ops::sketch::PlanarCurve::Line {
            start: cadmpeg_ir::units::FinitePoint2::new(cadmpeg_ir::math::Point2::new(0.0, 0.0))
                .unwrap(),
            end: cadmpeg_ir::units::FinitePoint2::new(cadmpeg_ir::math::Point2::new(1.0, 0.0))
                .unwrap(),
        })
    );
    let other = ir
        .design
        .sketches
        .iter()
        .find(|other| entity(other.id.as_str()) == 11)
        .expect("the second compact sketch");
    assert_eq!(
        ir.design
            .sketch_entities
            .iter()
            .filter(|entity| entity.sketch == other.id)
            .count(),
        1
    );
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignSketchEntitiesUnread,
        sketch.id.as_str()
    ));
    assert_eq!(design_findings(&result), Vec::<String>::new());
    assert_design_survives_cadir(ir);
}

fn compact_ref(entity_id: u8) -> [u8; 2] {
    [0x81, 0x80 + entity_id]
}

fn constraint_payload(refs: &[u8], kind: u32) -> Vec<u8> {
    let mut payload = vec![0x97];
    // Payload byte `81` is a reference tag, so a count of one uses the
    // escaped atom.
    if refs.len() == 1 {
        payload.push(0x80);
        payload.extend(1u32.to_le_bytes());
    } else {
        payload.push(0x80 + u8::try_from(refs.len()).expect("fixture operand count"));
    }
    for entity_id in refs {
        payload.extend(compact_ref(*entity_id));
    }
    let mut blob = vec![0; 46];
    blob[22..25].copy_from_slice(&[0x05, 0x00, 0x09]);
    blob[25..29].copy_from_slice(&kind.to_le_bytes());
    payload.push(0xe5);
    payload.extend(46u32.to_le_bytes());
    payload.extend(blob);
    payload.push(0xfe);
    payload
}

fn line_packet_dir(du: u8, dv: u8) -> Vec<u8> {
    vec![
        0xe8, 0xe4, 0x07, 0x37, 0x88, 0x81, 0xe8, 0xe8, du, dv, 0xe8, 0xe7, 0xe7, 0xfe,
    ]
}

fn line_packet_at(u: u8, v: u8, du: u8, dv: u8) -> Vec<u8> {
    vec![
        0xe8, 0xe4, 0x07, 0x37, 0x88, 0x81, u, v, du, dv, 0xe8, 0xe7, 0xe7, 0xfe,
    ]
}

fn valued(
    entity_id: u32,
    tag: u8,
    payload: Vec<u8>,
    value: Vec<u8>,
) -> crate::test_support::test_feature_tree::ValuedEntity {
    crate::test_support::test_feature_tree::ValuedEntity {
        entity_id,
        prefix: vec![0x00, 0x08, tag, tag],
        payload,
        value,
    }
}

fn decode_compact_constraints(
    extra_catalog: &[&str],
    extra: Vec<crate::test_support::test_feature_tree::ValuedEntity>,
    roster: &[u8],
) -> EditableDecodeResult {
    use crate::test_support::test_feature_tree::{
        stream_with_catalog_values, ValuedEntity, CATALOG, SKETCH,
    };

    let mut catalog = CATALOG.to_vec();
    catalog.extend(["PRTSketch", "Sketch"]);
    catalog.extend(extra_catalog);
    let mut records = part()
        .into_iter()
        .map(|(entity_id, prefix, payload)| ValuedEntity {
            entity_id,
            prefix,
            payload,
            value: Vec::new(),
        })
        .collect::<Vec<_>>();
    let mut payload = Vec::new();
    for entity_id in roster {
        payload.extend(compact_ref(*entity_id));
    }
    payload.push(0xfe);
    records[3].prefix = vec![0x00, 0x08, SKETCH, SKETCH + 1];
    records[3].payload = payload;
    records.extend(extra);
    decode(
        outer_container_catpart(&stream_with_catalog_values(&records, &catalog)).0,
        &DecodeOptions::default(),
    )
}

/// Type 49 with a transferred line and the vertical axis transfers one
/// vertical constraint of that line (§7.3).
#[test]
fn a_compact_vertical_constraint_transfers_with_its_line() {
    let result = decode_compact_constraints(
        &["2DLine", "2DAxis_VDirection", "ConstraintDYS"],
        vec![
            valued(
                9,
                0x45,
                vec![0xfe],
                field_packet(line_packet_dir(0xe8, 0xe7)),
            ),
            valued(10, 0x46, vec![0xfe], Vec::new()),
            valued(11, 0x47, constraint_payload(&[9, 10], 49), Vec::new()),
        ],
        &[9, 10, 11],
    );
    let ir = result.ir();
    let [constraint] = ir.design.sketch_constraints.as_slice() else {
        panic!("one design constraint");
    };
    let SketchRelation::Vertical { a, b } = &constraint.relation else {
        panic!("a vertical relation");
    };
    assert!(b.is_none());
    let cadmpeg_ir::design::ops::sketch::Operand::Entity(line) = a else {
        panic!("the transferred line");
    };
    assert!(ir
        .design
        .sketch_entities
        .iter()
        .any(|entity| entity.id == *line));
    let sketch = ir
        .design
        .sketches
        .iter()
        .find(|sketch| entity(sketch.id.as_str()) == 5)
        .expect("the compact sketch");
    assert!(!has_loss(
        &result,
        CatiaLossCode::DesignSketchConstraintsUnstated,
        sketch.id.as_str()
    ));
    assert_eq!(design_findings(&result), Vec::<String>::new());
}

/// Type 50 with one transferred line transfers one horizontal constraint
/// of that line (§7.3).
#[test]
fn a_compact_horizontal_constraint_transfers_with_its_line() {
    let result = decode_compact_constraints(
        &["2DLine", "ConstraintDYS"],
        vec![
            valued(9, 0x45, vec![0xfe], field_packet(line_packet())),
            valued(10, 0x46, constraint_payload(&[9], 50), Vec::new()),
        ],
        &[9, 10],
    );
    let ir = result.ir();
    let [constraint] = ir.design.sketch_constraints.as_slice() else {
        panic!("one design constraint");
    };
    assert!(matches!(
        constraint.relation,
        SketchRelation::Horizontal { b: None, .. }
    ));
    assert_eq!(design_findings(&result), Vec::<String>::new());
}

/// Type 46 with two transferred lines transfers one parallel constraint
/// of those lines (§7.3).
#[test]
fn a_compact_parallel_constraint_transfers_with_its_lines() {
    let result = decode_compact_constraints(
        &["2DLine", "ConstraintDYS"],
        vec![
            valued(9, 0x45, vec![0xfe], field_packet(line_packet())),
            valued(
                10,
                0x45,
                vec![0xfe],
                field_packet(line_packet_at(0xe8, 0xe7, 0xe7, 0xe8)),
            ),
            valued(11, 0x46, constraint_payload(&[9, 10], 46), Vec::new()),
        ],
        &[9, 10, 11],
    );
    let ir = result.ir();
    let [constraint] = ir.design.sketch_constraints.as_slice() else {
        panic!("one design constraint");
    };
    assert!(matches!(
        constraint.relation,
        SketchRelation::Parallel { .. }
    ));
    assert_eq!(design_findings(&result), Vec::<String>::new());
}

/// A compact constraint whose operands do not close stays native, and the
/// sketch reports the unstated-constraint loss (§7.3).
#[test]
fn a_compact_constraint_without_a_closed_operand_stays_unstated() {
    let result = decode_compact_constraints(
        &["2DPoint", "ConstraintDYS"],
        vec![
            valued(9, 0x45, vec![0xfe], field_packet(point_packet(1.0, 2.0))),
            valued(10, 0x46, constraint_payload(&[9], 50), Vec::new()),
        ],
        &[9, 10],
    );
    let ir = result.ir();
    assert!(ir.design.sketch_constraints.is_empty());
    let sketch = ir
        .design
        .sketches
        .iter()
        .find(|sketch| entity(sketch.id.as_str()) == 5)
        .expect("the compact sketch");
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignSketchConstraintsUnstated,
        sketch.id.as_str()
    ));
}

/// A schema selector, a paged counter, the packet, and a trailing atom.
fn field_packet(packet: Vec<u8>) -> Vec<u8> {
    let mut bytes = vec![0x7f, 0xd5, 0x3f];
    bytes.extend(packet);
    bytes.push(0x80);
    bytes
}

fn point_packet(u: f64, v: f64) -> Vec<u8> {
    let mut bytes = vec![0xe8, 0xe4, 0x07, 0x37, 0x83, 0x81, 0xe6];
    bytes.extend_from_slice(&u.to_le_bytes());
    bytes.push(0xe6);
    bytes.extend_from_slice(&v.to_le_bytes());
    bytes.push(0xfe);
    bytes
}

fn line_packet() -> Vec<u8> {
    vec![
        0xe8, 0xe4, 0x07, 0x37, 0x88, 0x81, 0xe8, 0xe8, 0xe7, 0xe8, 0xe8, 0xe7, 0xe7, 0xfe,
    ]
}

fn support_chart() -> Vec<u8> {
    vec![
        0xe8, 0xe0, 0x07, 0x37, 0x8a, 0x81, 0xe8, 0xe7, 0xe8, 0xe8, 0xe8, 0xe7, 0xe8, 0xe8, 0xe8,
        0xfe,
    ]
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
        typed: None,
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
            curves: Vec::new(),
            unstated_constraints: false,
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
        typed: None,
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
