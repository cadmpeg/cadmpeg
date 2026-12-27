// SPDX-License-Identifier: Apache-2.0
//! The v11 design layer of decoded CATIA parts.

use std::io::Cursor;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::codec::write::{CadirEncoder, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::construction::{InputReference, Relation, Subject};
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback, UnorderedKind};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::ops::shared::ToolDisposition;
use cadmpeg_ir::design::ops::sketch::SketchPlane;
use cadmpeg_ir::design::options::{Boolean, BooleanOp};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterOwner};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::selection::{Anchor, MemberOrder, PickTarget, Picks, PrincipalEntity};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::check::Check;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::{CadIr, ReadOptions};
use cadmpeg_test_support::EditableDecodeResult;

use super::selections;
use crate::loss::CatiaLossCode;
use crate::test_support::test_container::outer_container_catpart;
use crate::test_support::test_feature_tree::{
    compact, escaped, named_stream, part, stream, stream_with_catalog, stream_with_sketches,
    NamedEntity, CATALOG, FTR_LIST, GSM_PLANE, HYBRID_BODY, PAD, SKETCH,
};
use crate::test_support::test_formula::standard_catpart_with_formula_relation;
use crate::test_support::test_object_graph::{
    catalog_stream, entity_table_record_with_definition_and_value, object_graph_from_records,
    object_graph_record,
};
use crate::test_support::test_parameters::{name as parameter_name, text};
use crate::test_support::test_sketch_bindings::placed_sketch_catpart;
use crate::CatiaCodec;

pub(super) fn decode(bytes: Vec<u8>, options: &DecodeOptions) -> EditableDecodeResult {
    EditableDecodeResult::from(CatiaCodec.decode(&mut Cursor::new(bytes), options).unwrap())
}

fn principal_plane_part(plane: &str) -> Vec<u8> {
    let stream = stream_with_catalog(
        &[(2, vec![0x00, 0x08, 0x38, 0x39], vec![0xfe])],
        &[
            "CATCatalogManager",
            "catalogManager",
            "catalogLinks",
            "",
            "GSMPlane",
            plane,
        ],
    );
    outer_container_catpart(&stream).0
}

pub(super) fn design_findings(result: &EditableDecodeResult) -> Vec<String> {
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

type OwnedRecord = (u8, [u8; 4], u8, Option<f64>);

const CONSTRAINT: [u8; 4] = [0, 0, 0x44, 0x44];
const DEPTH: [u8; 4] = [0, 0, 0x43, 0x45];

fn part_with_values(records: &[OwnedRecord]) -> Vec<u8> {
    let listed = part()
        .into_iter()
        .map(|(entity_id, prefix, payload)| (entity_id, prefix, payload, 2, None));
    let nested = records.iter().map(|(entity_id, prefix, owner, value)| {
        let prefix = prefix.to_vec();
        (u32::from(*entity_id), prefix, vec![0xfe], *owner, *value)
    });
    let mut graph = Vec::new();
    let mut objects = Vec::new();
    for (entity_id, prefix, payload, owner, value) in listed.chain(nested) {
        let mut entity = entity_table_record_with_definition_and_value(entity_id, &prefix, &[0xfe]);
        if let Some(value) = value {
            entity[6] = 0x02;
            entity.extend([0x84, 0x96, 0x82, prefix[2], 0xe6]);
            entity.extend(value.to_le_bytes());
            entity.extend([0x81, 0xdb]);
        }
        let entity_len = u32::try_from(entity.len()).unwrap();
        entity[2..6].copy_from_slice(&entity_len.to_le_bytes());
        graph.extend(entity);
        objects.push(object_graph_record(&[0x12, 0x85, 0x81 + owner], &payload));
    }
    graph.push(0xde);
    graph.extend(object_graph_from_records(&objects));
    let mut catalog = CATALOG.to_vec();
    catalog.extend(["LENGTH", "ConstraintDYS", "Depth", "PRTSketch", "Sketch"]);
    graph.extend(catalog_stream(&catalog));
    outer_container_catpart(&graph).0
}

fn depth_owner(result: &EditableDecodeResult) -> u32 {
    let [parameter] = result.ir().design.parameters.as_slice() else {
        panic!("one feature parameter: {:?}", result.ir().design.parameters);
    };
    assert_eq!(parameter_name(parameter), "Depth");
    assert_eq!(text(parameter), "12.5[mm]");
    let Some(ParameterOwner::Feature(owner)) = &parameter.owner else {
        panic!("a feature owner: {:?}", parameter.owner);
    };
    assert_eq!(design_findings(result), Vec::<String>::new());
    entity(owner.as_str())
}

#[test]
fn a_value_of_a_nested_object_is_a_parameter_of_the_first_feature_that_owns_it() {
    let bytes = part_with_values(&[
        (8, CONSTRAINT, 5, None),
        (9, DEPTH, 8, Some(12.5)),
        (10, DEPTH, 2, Some(7.0)),
    ]);
    assert_eq!(depth_owner(&decode(bytes, &DecodeOptions::default())), 5);
}

#[test]
fn a_value_of_a_sketch_that_a_feature_owns_is_a_parameter_of_the_sketch() {
    let bytes = part_with_values(&[
        (8, [0, 0x08, 0x46, 0x47], 5, None),
        (9, CONSTRAINT, 8, None),
        (10, DEPTH, 9, Some(12.5)),
    ]);
    assert_eq!(depth_owner(&decode(bytes, &DecodeOptions::default())), 8);
}

#[test]
fn a_parameter_of_a_formula_and_of_a_feature_keeps_the_formula_and_the_owner() {
    let result = decode(
        standard_catpart_with_formula_relation(4, false),
        &DecodeOptions::default(),
    );
    let mut parameters = result.ir().design.parameters.clone();
    parameters.sort_by_key(|parameter| parameter.position);
    let last = u32::try_from(parameters.len() - 1).unwrap();
    assert!(last > 0);
    let shared = parameters[0].clone();
    let owner = |id: &str| Some(ParameterOwner::Feature(FeatureId::mint(id).unwrap()));
    let owned = |id: &str, position| DesignParameter {
        owner: owner(id),
        position: Some(position),
        name: NonBlankString::new("Depth"),
        definition: parameters[1].definition.clone(),
        ..shared.clone()
    };
    let facts = [
        owned("catia:outer:feature#1-1", 4),
        owned("catia:outer:feature#1-2", 5),
    ];

    super::state_owned(
        &mut parameters,
        &std::collections::BTreeSet::new(),
        facts.into_iter(),
        std::collections::BTreeMap::new(),
    );

    let (placed, unowned): (Vec<_>, Vec<_>) = parameters
        .iter()
        .partition(|parameter| parameter.owner.is_some());
    let [placed] = placed.as_slice() else {
        panic!("one owned parameter: {placed:?}");
    };
    assert_eq!(placed.id, shared.id);
    assert_eq!(placed.definition, shared.definition);
    assert_eq!(placed.value, shared.value);
    assert_eq!(placed.owner, owner("catia:outer:feature#1-1"));
    assert_eq!(placed.position, Some(4));
    assert_eq!(parameter_name(placed), "Depth");
    let mut positions = unowned
        .iter()
        .map(|parameter| parameter.position)
        .collect::<Vec<_>>();
    positions.sort_unstable();
    assert_eq!(positions, (0..last).map(Some).collect::<Vec<_>>());
}

#[test]
fn a_set_keeps_its_parameter_and_an_owner_chain_places_a_value() {
    let result = decode(
        standard_catpart_with_formula_relation(4, false),
        &DecodeOptions::default(),
    );
    let mut parameters = result.ir().design.parameters.clone();
    let [user, chained] = parameters.as_slice() else {
        panic!("two parameters");
    };
    let (user, chained) = (user.clone(), chained.id.clone());
    let feature = FeatureId::mint("catia:outer:feature#1-1").unwrap();
    let owner = Some(ParameterOwner::Feature(feature.clone()));
    let listed = DesignParameter {
        owner: owner.clone(),
        ..user.clone()
    };

    super::state_owned(
        &mut parameters,
        &std::iter::once(&user.id).collect(),
        std::iter::once(listed),
        std::iter::once((chained.clone(), feature)).collect(),
    );

    assert_eq!(parameters.len(), 2);
    for parameter in &parameters {
        let expected = if parameter.id == chained {
            &owner
        } else {
            &None
        };
        assert_eq!(&parameter.owner, expected);
    }
}

pub(super) fn entity(id: &str) -> u32 {
    id.rsplit('-').next().unwrap().parse().unwrap()
}

pub(super) fn member(member: &Member) -> (&'static str, u32) {
    match member {
        Member::Feature(id) => ("feature", entity(id.as_str())),
        Member::Container(id) => ("container", entity(id.as_str())),
    }
}

pub(super) fn container<'ir>(ir: &'ir CadIr, prefix: &str, entity_id: u32) -> &'ir Container {
    ir.design
        .containers
        .iter()
        .find(|container| {
            container.id().as_str().starts_with(prefix)
                && entity(container.id().as_str()) == entity_id
        })
        .unwrap()
}

pub(super) fn operation(operation: &FeatureOperation) -> String {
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

fn design_read_back(ir: &CadIr) -> Vec<String> {
    let (read, omitted) = cadir_round_trip(ir);
    assert_eq!(read.design.scopes, ir.design.scopes);
    assert_eq!(read.design.containers, ir.design.containers);
    assert_eq!(read.design.features, ir.design.features);
    assert_eq!(read.design.sketches, ir.design.sketches);
    assert_eq!(read.design.sketch_constraints, ir.design.sketch_constraints);
    omitted
}

pub(super) fn assert_design_survives_cadir(ir: &CadIr) {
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
    assert!(ir.geometry.bodies.is_empty());
    assert!(ir.design.scopes[0].current.is_empty());
}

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

pub(super) fn has_loss(result: &EditableDecodeResult, code: CatiaLossCode, text: &str) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == code.note("").code && loss.message.contains(text))
}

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

/// A set in work has no position that a rollback states. A member of an
/// unread set can have one (§5.2).
#[test]
fn an_in_work_set_has_no_unread_rollback() {
    let rollback_unread = |in_work: u8| {
        let mut records = part();
        records[0].2[21] = 0x88;
        records[0].2[19] = in_work;
        records[3].1 = compact(0x0c, GSM_PLANE);
        records[4].1 = compact(0x0c, GSM_PLANE);
        let result = decode(
            outer_container_catpart(&stream(&records)).0,
            &DecodeOptions::default(),
        );
        assert!(matches!(
            container(result.ir(), "catia:outer:container", 3),
            Container::Unordered { .. }
        ));
        assert!(has_loss(&result, CatiaLossCode::DesignSetKindUnread, ""));
        has_loss(&result, CatiaLossCode::DesignRollbackUnread, "")
    };
    assert!(!rollback_unread(0x84), "the set");
    assert!(rollback_unread(0x86), "a member of the set");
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

#[test]
fn a_set_that_lists_one_feature_of_a_solid_is_a_body() {
    for (class, body) in [
        ("RectPattern", true),
        ("MultiPad", true),
        ("CATSmd_Wall", true),
        ("Mirror", true),
        ("GSMLoft", false),
        ("GSMPlane", false),
    ] {
        let result = decode(
            outer_container_catpart(&named_stream(&[
                NamedEntity::new(2, "MechanicalPart")
                    .named("Part1")
                    .list("_FtrList", &[4, 3, 6])
                    .one("CurrentFeature", 3)
                    .one("MainTool", 3)
                    .list("_ReferencePlanes", &[4]),
                NamedEntity::new(3, "HybridBody")
                    .flags(0x08)
                    .list("_FtrList", &[5]),
                NamedEntity::new(4, "GSMPlane").named("zx-plane"),
                NamedEntity::new(5, "Pad").flags(0x08),
                NamedEntity::new(6, "HybridBody")
                    .flags(0x08)
                    .list("_FtrList", &[7]),
                NamedEntity::new(7, class).flags(0x08),
            ]))
            .0,
            &DecodeOptions::default(),
        );
        assert_eq!(
            matches!(
                container(result.ir(), "catia:outer:container", 6),
                Container::Ordered { .. }
            ),
            body,
            "{class}"
        );
        assert_eq!(
            has_loss(&result, CatiaLossCode::DesignSetKindUnread, ""),
            !body,
            "{class}"
        );
        assert_eq!(design_findings(&result), Vec::<String>::new());
    }
}

#[test]
fn an_ordered_set_in_a_body_keeps_its_place_between_the_features() {
    let result = decode(
        outer_container_catpart(&named_stream(&[
            NamedEntity::new(2, "MechanicalPart")
                .named("Part1")
                .list("_FtrList", &[4, 3])
                .one("CurrentFeature", 3)
                .one("MainTool", 3)
                .list("_ReferencePlanes", &[4]),
            NamedEntity::new(3, "HybridBody")
                .flags(0x08)
                .list("_FtrList", &[5, 6, 8]),
            NamedEntity::new(4, "GSMPlane").named("zx-plane"),
            NamedEntity::new(5, "Pad").flags(0x08),
            NamedEntity::new(6, "HybridBody")
                .flags(0x08)
                .list("_FtrList", &[7]),
            NamedEntity::new(7, "GSMPlane").flags(0x08),
            NamedEntity::new(8, "Pad").flags(0x08),
        ]))
        .0,
        &DecodeOptions::default(),
    );
    let ir = result.ir();
    let Container::Ordered { members, .. } = container(ir, "catia:outer:container", 3) else {
        panic!("the body is ordered");
    };
    assert_eq!(
        members.iter().map(member).collect::<Vec<_>>(),
        [("feature", 5), ("container", 6), ("feature", 8)]
    );
    assert_eq!(design_findings(&result), Vec::<String>::new());
    assert_design_survives_cadir(ir);
}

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
    catalog.extend([
        "Add",
        "Solid",
        "ToolList",
        "GSMTool",
        "SecondOperand",
        "ResultOUT",
    ]);
    let add = 0x43;
    let solid = 0x44;
    let tool_list = 0x45;
    let second_operand = 0x47;
    let result_out = 0x48;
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
    crate::test_support::with_service_context(|ctx| {
        let dependencies = ir.design_dependencies().expect("dependencies");
        let pinned = super::names::pinned_positions(ctx, ir).expect("pinned states");
        let after = Position::After(Member::Feature(feature.id.clone()));
        let held = super::names::held(&dependencies, &pinned, [&after]);
        assert!(held.iter().any(|id| entity(id.as_str()) == 10));
    });
    assert!(!has_loss(&result, CatiaLossCode::DesignSetsUnlisted, ""));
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
        vec![second_operand, 0xfd, 0x8a, result_out, 0xfe],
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
    assert!(has_loss(&conflict, CatiaLossCode::DesignSetsUnlisted, ""));

    records[6].2 = vec![FTR_LIST, 0x83, 0x81, 0x8a, 0x81, 0x8c, 0x81, 0xfe];
    let reversed = decode_records(&records);
    assert_unread_tool(&reversed);
    assert!(has_loss(&reversed, CatiaLossCode::DesignSetsUnlisted, ""));

    records[7].1 = compact(0x08, 0x46);
    records[6].2 = vec![FTR_LIST, 0x83, 0x81, 0x8c, 0x81, 0x8a, 0x81, 0xfe];
    let geometrical_set = decode_records(&records);
    assert_unread_tool(&geometrical_set);
    assert!(has_loss(
        &geometrical_set,
        CatiaLossCode::DesignSetsUnlisted,
        ""
    ));
}

#[test]
fn a_boolean_absorbs_a_stored_solid_or_the_solid_of_a_feature() {
    let part = |tool: u8, operands: Vec<NamedEntity>| {
        let mut records = vec![
            NamedEntity::new(2, "MechanicalPart")
                .named("Part1")
                .list("_FtrList", &[4, 3, 21])
                .one("CurrentFeature", 3)
                .one("MainTool", 3)
                .list("_ReferencePlanes", &[4]),
            NamedEntity::new(3, "HybridBody").list("_FtrList", &[5, 8]),
            NamedEntity::new(4, "GSMPlane"),
            NamedEntity::new(5, "Solid"),
            NamedEntity::new(8, "Remove").list("ToolList", &[tool]),
        ];
        records.extend(operands);
        let result = decode(
            outer_container_catpart(&named_stream(&records)).0,
            &DecodeOptions::default(),
        );
        assert_eq!(design_findings(&result), Vec::<String>::new());
        result
    };
    let picked = |result: &EditableDecodeResult| {
        let FeatureOperation::Combine(combine) = boolean_operation(result) else {
            panic!("the Boolean is a combine");
        };
        assert!(!has_loss(
            result,
            CatiaLossCode::DesignBooleanToolUnread,
            ""
        ));
        let Picks::Named(picks) = &combine.tools.picks else {
            panic!("a named tool");
        };
        picks.as_slice()[0].target.clone()
    };
    for members in [&[22][..], &[]] {
        let result = part(
            21,
            vec![
                NamedEntity::new(21, "HybridBody").list("_FtrList", members),
                NamedEntity::new(22, "Solid"),
            ],
        );
        assert!(
            matches!(picked(&result), PickTarget::ContainerResult(id) if entity(id.as_str()) == 21)
        );
    }
    let result = part(
        22,
        vec![
            NamedEntity::new(21, "HybridBody").list("_FtrList", &[22]),
            NamedEntity::new(22, "ThickSurface"),
        ],
    );
    assert!(matches!(picked(&result), PickTarget::FeatureResult(id) if entity(id.as_str()) == 22));
}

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
/// Its `_FtrList` list is the roster. A support chart
/// on that roster does not place the sketch. Point and line packets transfer
/// in sketch coordinates, and the sketch reports the entity loss (§7.3).
#[test]
fn a_compact_sketch_transfers_point_and_line_curves_in_sketch_coordinates() {
    use crate::test_support::test_feature_tree::{
        stream_with_catalog_values, ValuedEntity, CATALOG,
    };

    let mut catalog = CATALOG.to_vec();
    catalog.extend([
        "PRTSketch",
        "Sketch",
        "SketchSupport",
        "2DPoint",
        "2DLine",
        "SolveManager",
    ]);
    let catalog = with_data_bloc(catalog);
    let mut records = part()
        .into_iter()
        .map(|(entity_id, prefix, payload)| ValuedEntity {
            entity_id,
            prefix,
            payload,
            value: Vec::new(),
            suffix: Vec::new(),
        })
        .collect::<Vec<_>>();
    records[3].prefix = vec![0x00, 0x08, SKETCH, SKETCH + 1];
    records[3].payload = roster_field(&[8, 9, 10]);
    records[4] = solver(0x48);
    records.push(ValuedEntity {
        entity_id: 8,
        prefix: vec![0x00, 0x08, 0x45, 0x45],
        payload: vec![0xfe],
        value: field_packet(support_chart()),
        suffix: Vec::new(),
    });
    records.push(ValuedEntity {
        entity_id: 9,
        prefix: vec![0x00, 0x08, 0x46, 0x46],
        payload: vec![0xfe],
        value: field_packet(point_packet(1.0, 2.0)),
        suffix: Vec::new(),
    });
    records.push(ValuedEntity {
        entity_id: 10,
        prefix: vec![0x00, 0x08, 0x47, 0x47],
        payload: vec![0xfe],
        value: field_packet(line_packet()),
        suffix: Vec::new(),
    });
    records.push(ValuedEntity {
        entity_id: 11,
        prefix: vec![0x00, 0x08, SKETCH, SKETCH + 1],
        payload: roster_field(&[9]),
        value: Vec::new(),
        suffix: Vec::new(),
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
    assert!(!has_loss(
        &result,
        CatiaLossCode::DesignSketchEntitiesUnread,
        sketch.id.as_str()
    ));
    assert_eq!(design_findings(&result), Vec::<String>::new());
    assert_design_survives_cadir(ir);
}

fn solver(class_tag: u8) -> crate::test_support::test_feature_tree::ValuedEntity {
    crate::test_support::test_feature_tree::ValuedEntity {
        entity_id: u32::from(SOLVER),
        prefix: crate::test_support::test_feature_tree::compact(0x08, class_tag),
        payload: vec![0xfe],
        value: Vec::new(),
        suffix: Vec::new(),
    }
}

const SOLVER: u8 = 6;

fn roster_field(entities: &[u8]) -> Vec<u8> {
    let mut members = vec![SOLVER];
    members.extend_from_slice(entities);
    member_field(&members)
}

fn member_field(entities: &[u8]) -> Vec<u8> {
    let count = u8::try_from(entities.len()).expect("compact member count");
    let mut payload = vec![FTR_LIST, 0x81 + count, 0x81];
    for entity in entities {
        payload.extend([0x81 + entity, 0x81]);
    }
    payload.push(0xfe);
    payload
}

const DATA_BLOC: u8 = 0x7f;

fn with_data_bloc(mut catalog: Vec<&str>) -> Vec<&str> {
    let ordinal = usize::from(DATA_BLOC - 0x34);
    assert!(catalog.len() <= ordinal, "the entries reach the tag");
    catalog.resize(ordinal, "Unused");
    catalog.push("DataBloc");
    catalog
}

fn field_packet(packet: Vec<u8>) -> Vec<u8> {
    let mut bytes = vec![DATA_BLOC, 0xd5, 0x3f];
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
    assert!(ir.native.is_empty(), "{:?}", ir.native);
    assert_root_owns_every_body(ir);
}

#[test]
fn an_entity_table_without_one_reading_is_charged() {
    let mut records = part();
    records[0].1 = vec![0x11, 0xea, 1, 0, 0, 0];
    let result = decode(
        outer_container_catpart(&stream(&records)).0,
        &DecodeOptions::default(),
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("entity table")));
}

mod constraint_tests;
mod ownership_tests;
mod profile_tests;
mod roster_curve_tests;
mod stale;

fn nested_sets(count: u32) -> Vec<u8> {
    let list = |member: u32| {
        let mut payload = vec![FTR_LIST, 0x82, 0x81];
        payload.extend(escaped(member));
        payload.extend(escaped(0x10_0000 + member));
        payload
    };
    let first = 3;
    let last = first + count - 1;
    let mut root = list(first);
    root.push(0xfe);
    let mut records = vec![(2, vec![0x00, 0x00, 0x38, 0x39], root)];
    records.extend((first..=last).map(|entity| {
        let mut payload = if entity < last {
            list(entity + 1)
        } else {
            Vec::new()
        };
        payload.push(0xfe);
        (entity, compact(0x08, HYBRID_BODY), payload)
    }));
    outer_container_catpart(&stream(&records)).0
}

#[test]
fn a_set_below_the_deepest_stated_set_is_an_unread_member() {
    let most = super::tree::MAX_SET_DEPTH;
    let deepest = u32::try_from(most).expect("a small depth");
    for (count, unread) in [(deepest, 0), (deepest + 1, 1), (3000, 1)] {
        let result = decode(nested_sets(count), &DecodeOptions::default());
        let design = &result.ir().design;
        assert_eq!(design.containers.len(), most);
        assert_eq!(design.features.len(), unread);
        assert_eq!(
            has_loss(&result, CatiaLossCode::DesignMembersUnread, "deepest"),
            unread != 0
        );
        assert_eq!(design_findings(&result), Vec::<String>::new());
    }
}

#[test]
fn an_absent_udf_component_is_charged_as_unstated() {
    let records = [
        NamedEntity::new(2, "MechanicalPart")
            .named("Part1")
            .list("_FtrList", &[3])
            .one("MainTool", 3),
        NamedEntity::new(3, "MechanicalTool").list("_FtrList", &[4]),
        NamedEntity::new(4, "UdfFeature").list("UdfComponents", &[9]),
    ];
    let result = decode(
        outer_container_catpart(&named_stream(&records)).0,
        &DecodeOptions::default(),
    );
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignTreeRecordsUnstated,
        "UdfComponents member of entity 4 is absent"
    ));
    assert_eq!(design_findings(&result), Vec::<String>::new());
}

#[test]
fn a_udf_expanded_assemble_in_a_body_holds_its_unlisted_tool_body() {
    let build = |udf_in_body: bool, tool_is_same_body: bool| {
        let tool_id = if tool_is_same_body { 3 } else { 9 };
        let mut records = vec![
            NamedEntity::new(2, "MechanicalPart")
                .named("Part1")
                .list("_FtrList", if udf_in_body { &[3] } else { &[3, 12] })
                .one("MainTool", 3),
            NamedEntity::new(3, "MechanicalTool")
                .list("_FtrList", if udf_in_body { &[5, 6] } else { &[5] }),
            NamedEntity::new(5, "Pad"),
            NamedEntity::new(6, "UdfFeature").list("UdfComponents", &[8]),
            NamedEntity::new(8, "Assemble")
                .list("_FtrList", &[11, tool_id])
                .list("ToolList", &[tool_id]),
            NamedEntity::new(9, "HybridBody").list("_FtrList", &[10]),
            NamedEntity::new(10, "Pad"),
            NamedEntity::new(11, "Solid"),
        ];
        if !udf_in_body {
            records.push(NamedEntity::new(12, "GSMTool").list("_FtrList", &[6]));
        }
        decode(
            outer_container_catpart(&named_stream(&records)).0,
            &DecodeOptions::default(),
        )
    };

    let held = build(true, false);
    assert!(!has_loss(&held, CatiaLossCode::DesignSetsUnlisted, ""));
    assert!(!has_loss(&held, CatiaLossCode::DesignBooleanToolUnread, ""));
    assert_eq!(design_findings(&held), Vec::<String>::new());

    let in_unordered_set = build(false, false);
    assert!(has_loss(
        &in_unordered_set,
        CatiaLossCode::DesignSetsUnlisted,
        ""
    ));

    let self_tool = build(true, true);
    assert!(has_loss(
        &self_tool,
        CatiaLossCode::DesignBooleanToolUnread,
        ""
    ));
}
