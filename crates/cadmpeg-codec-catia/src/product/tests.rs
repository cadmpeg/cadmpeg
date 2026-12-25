// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::shared::{Alignment, Joint, JointConnector, JointKind};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{
    OccurrencePath, PickContext, PickTarget, Picked, Picks, StepRef,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition, ProductDefinitionKind, Storage};

use super::structure::Structure;
use super::{application_data_loss, apply, record_losses, ProductAdmission};
use crate::container::{ExternalReference, V5DocumentKind};
use crate::loss::CatiaLossCode;
use crate::native::display::BlockDisplay;
use crate::native::named_records::NamedRecords;
use crate::native::object_layer::ObjectLayer;
use crate::native::{CatiaNative, CatiaOuterContainerBinding};
use crate::test_support::test_constraint::{
    self, Carrier, Family, Stored, NESTED_LINK, NESTED_PIN,
};
use crate::test_support::test_legacy_product::legacy_frame;
use crate::test_support::test_product::{
    definition, displayed_stream, embedded, external, frame, instance, nested_frame,
    part_representation, representation, stream, with_list, with_number, with_text, ProductRecord,
    IDENTITY,
};
use crate::test_support::with_service_context;

fn admission(kind: V5DocumentKind, data: &[u8]) -> ProductAdmission {
    with_service_context(|ctx| super::admission(ctx, kind, data, None)).expect("read the product")
}

/// The structure of the object graphs of `data`.
pub(super) fn graph_structure(data: &[u8]) -> Option<Structure> {
    with_service_context(|ctx| {
        let layer = ObjectLayer::unplaced(ctx, data)?;
        let named = NamedRecords::of(
            data,
            &layer.catalogs,
            &layer.object_graphs,
            &layer.entity_records,
        );
        super::graph::read(ctx, data, &named, &[])
    })
    .expect("read the product")
}

fn transfer(records: Vec<ProductRecord>, own_name: Option<&str>, targets: &[&str]) -> CadIr {
    transfer_data(&stream(records), own_name, targets)
}

fn transfer_data(data: &[u8], own_name: Option<&str>, targets: &[&str]) -> CadIr {
    transfer_admitted(data, own_name, targets).0
}

fn transfer_admitted(
    data: &[u8],
    own_name: Option<&str>,
    targets: &[&str],
) -> (CadIr, ProductAdmission) {
    let mut ir = CadIr::empty();
    ir.model.product_definitions.push(ProductDefinition::new(
        "catia:model:product-definition#root"
            .try_into()
            .expect("root identity"),
        Storage::File {
            document: ExternalDocument::default(),
            source: None,
        },
    ));
    let references = targets
        .iter()
        .enumerate()
        .map(|(offset, target)| ExternalReference {
            offset,
            target: (*target).to_owned(),
        })
        .collect::<Vec<_>>();
    let native = CatiaNative::decode(data);
    let streams = crate::legacy_entity::RunStreams::of(data);
    let runs = streams.runs();
    let admission = with_service_context(|ctx| {
        let design = crate::legacy_entity::restatement::DesignSource::new(ctx, data, &runs, None)?;
        let layer = ObjectLayer::for_design(ctx, &design)?;
        let named = NamedRecords::of(
            design.bytes(),
            &layer.catalogs,
            &layer.object_graphs,
            &layer.entity_records,
        );
        let structure = super::read(
            ctx,
            V5DocumentKind::CatProduct,
            design.bytes(),
            &named,
            &BlockDisplay::all(&native),
        )?;
        apply(ctx, &mut ir, structure.as_ref(), own_name, &references)
    })
    .expect("transfer the product");
    (ir, admission)
}

fn loss_codes(records: Vec<ProductRecord>) -> Vec<CatiaLossCode> {
    loss_codes_of(&stream(records))
}

fn loss_codes_of(data: &[u8]) -> Vec<CatiaLossCode> {
    let kind = V5DocumentKind::CatProduct;
    let mut losses = Vec::new();
    record_losses(&mut losses, admission(kind, data), kind);
    [
        CatiaLossCode::AssemblyPlacementsNotTransferred,
        CatiaLossCode::AssemblyInstancePlacementAssumed,
        CatiaLossCode::AssemblyNestedPlacementAssumed,
        CatiaLossCode::AssemblyNestedStateNotTransferred,
        CatiaLossCode::AssemblyActivationAssumed,
        CatiaLossCode::AssemblyInstancesNotTransferred,
        CatiaLossCode::AssemblyComponentLinkUnread,
        CatiaLossCode::AssemblyInstancePartNumberAssumed,
        CatiaLossCode::SourceNonPartDocumentKind,
    ]
    .into_iter()
    .filter(|code| losses.iter().any(|loss| loss.code == code.kind()))
    .collect()
}

/// Name of each occurrence of `definition`, with the part number and the
/// storage of its prototype.
fn placed<'a>(
    ir: &'a CadIr,
    definition: &ProductDefinition,
) -> Vec<(Option<&'a str>, Option<&'a str>, &'a Storage)> {
    definition
        .occurrences
        .iter()
        .map(|id| {
            let occurrence = ir
                .model
                .occurrences
                .iter()
                .find(|occurrence| occurrence.id == *id)
                .expect("occurrence");
            let prototype = ir
                .model
                .product_definitions
                .iter()
                .find(|definition| definition.id == occurrence.prototype)
                .expect("prototype");
            (
                occurrence.name.as_deref(),
                prototype.part_number.as_deref(),
                &prototype.storage,
            )
        })
        .collect()
}

fn document(time: &str) -> Storage {
    Storage::External(
        ExternalDocument::document_id(format!("00112233445566778899aabbccddeeff-{time}"))
            .with_object("2"),
    )
}

#[test]
fn a_product_transfers_its_components_and_its_sub_assembly() {
    let ir = transfer(frame(), None, &[]);
    let definitions = &ir.model.product_definitions;
    assert_eq!(definitions.len(), 4);
    let root = &definitions[0];
    assert_eq!(root.kind, Some(ProductDefinitionKind::Assembly));
    assert_eq!(root.source_name.as_deref(), Some("Frame"));
    assert_eq!(root.part_number.as_deref(), Some("Frame"));
    assert_eq!(
        placed(&ir, root),
        [
            (Some("Bolt.1"), Some("Bolt"), &document("00000009")),
            (Some("Bolt.2"), Some("Bolt"), &document("00000009")),
            (Some("Hinge.1"), Some("Hinge"), &Storage::Embedded),
        ]
    );
    let hinge = definitions
        .iter()
        .find(|definition| definition.storage == Storage::Embedded)
        .expect("sub-assembly");
    assert_eq!(hinge.kind, Some(ProductDefinitionKind::Assembly));
    assert_eq!(
        placed(&ir, hinge),
        [(Some("Pin.1"), Some("Pin"), &document("0000000c"))]
    );
    let heights = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| occurrence.transform.map(|transform| transform.rows()[2][3]))
        .collect::<Vec<_>>();
    assert_eq!(heights, [Some(0.0), Some(5.0), Some(0.0), Some(0.0)]);
}

#[test]
fn an_instance_without_a_representation_and_a_recorded_part_number_state_losses() {
    let recorded = CatiaLossCode::AssemblyInstancePartNumberAssumed;
    assert_eq!(loss_codes(frame()), [recorded]);
    let mut records = frame();
    records.pop();
    assert_eq!(
        loss_codes(records),
        [CatiaLossCode::AssemblyPlacementsNotTransferred, recorded]
    );
}

#[test]
fn a_component_stored_in_the_document_states_its_part_number() {
    let records = || {
        vec![
            definition(2, "Frame", &[3]),
            instance(3, "Pin.1", "Bolt", embedded(5, 2)),
            representation(4, Some(&IDENTITY)),
            definition(5, "Hinge", &[]),
        ]
    };
    assert!(loss_codes(records()).is_empty());
    let ir = transfer(records(), None, &[]);
    assert_eq!(
        placed(&ir, &ir.model.product_definitions[0]),
        [(Some("Pin.1"), Some("Hinge"), &Storage::Embedded)]
    );
}

#[test]
fn an_unread_instance_states_a_loss() {
    assert_eq!(
        loss_codes(vec![definition(2, "Frame", &[3])]),
        [CatiaLossCode::AssemblyInstancesNotTransferred]
    );
}

/// Entity 7 is the representation of the third instance and no definition.
#[test]
fn an_unread_component_link_states_a_loss_and_one_component_for_each_link() {
    let other_form = |time: u32| {
        let mut head = external(time, 2);
        let length = head.len();
        head[length - 12] = 0x05;
        head
    };
    let records = || {
        vec![
            definition(2, "Frame", &[3, 4, 5, 6]),
            instance(3, "Bolt.1", "Bolt", other_form(9)),
            instance(4, "Bolt.2", "Bolt", other_form(10)),
            instance(5, "Pin.1", "Bolt", embedded(7, 2)),
            instance(6, "Pin.2", "Bolt", embedded(7, 2)),
            representation(7, Some(&IDENTITY)),
        ]
    };
    assert_eq!(
        loss_codes(records()),
        [
            CatiaLossCode::AssemblyComponentLinkUnread,
            CatiaLossCode::AssemblyInstancePartNumberAssumed,
        ]
    );
    let ir = transfer(records(), None, &[]);
    assert_eq!(ir.model.occurrences.len(), 4);
    assert_eq!(ir.model.product_definitions.len(), 4);
}

/// The component has no part number that the decode can take.
#[test]
fn an_instance_without_a_part_number_states_no_assumed_part_number() {
    let mut bolt = instance(3, "Bolt.1", "Bolt", external(9, 2));
    bolt.0.prefix = vec![0x01];
    let records = vec![
        definition(2, "Frame", &[3]),
        bolt,
        representation(4, Some(&IDENTITY)),
    ];
    assert!(loss_codes(records).is_empty());
}

fn bolts(first: (&str, u32), second: (&str, u32)) -> Vec<ProductRecord> {
    vec![
        definition(2, "Frame", &[5, 3]),
        instance(3, "Bolt.1", first.0, external(first.1, 2)),
        representation(4, Some(&IDENTITY)),
        instance(5, "Bolt.2", second.0, external(second.1, 2)),
        representation(6, Some(&IDENTITY)),
    ]
}

#[test]
fn the_last_inserted_instance_gives_the_part_number_of_a_shared_component() {
    let ir = transfer(bolts(("Pin", 9), ("Bolt", 9)), None, &[]);
    assert_eq!(ir.model.product_definitions.len(), 2);
    assert_eq!(
        placed(&ir, &ir.model.product_definitions[0]),
        [
            (Some("Bolt.2"), Some("Bolt"), &document("00000009")),
            (Some("Bolt.1"), Some("Bolt"), &document("00000009")),
        ]
    );
}

/// A copy of a document keeps the document identity and stores another time.
#[test]
fn two_times_of_one_document_identity_are_two_components() {
    let ir = transfer(bolts(("Bolt", 9), ("Bolt", 10)), None, &["Bolt.CATPart"]);
    assert_eq!(
        placed(&ir, &ir.model.product_definitions[0]),
        [
            (Some("Bolt.2"), Some("Bolt"), &document("0000000a")),
            (Some("Bolt.1"), Some("Bolt"), &document("00000009")),
        ]
    );
}

#[test]
fn a_stored_filename_with_the_part_number_stem_is_the_path() {
    let path = |own_name| {
        let records = vec![
            definition(2, "Frame", &[3]),
            instance(3, "Bolt.1", "Bolt", external(9, 2)),
            representation(4, Some(&IDENTITY)),
        ];
        let ir = transfer(records, own_name, &["Frame.CATProduct", "Bolt.CATPart"]);
        let Storage::External(document) = &ir.model.product_definitions[1].storage else {
            panic!("external component");
        };
        document.path.as_ref().map(|path| path.as_str().to_owned())
    };
    assert_eq!(
        path(Some("Frame.CATProduct")).as_deref(),
        Some("Bolt.CATPart")
    );
    assert_eq!(path(Some("Bolt.CATPart")), None);
}

/// The component of a part never takes the path of a product.
#[test]
fn of_two_filenames_with_one_stem_the_stated_kind_selects_the_path() {
    let component = |representation| {
        let records = vec![
            definition(2, "Frame", &[3]),
            instance(3, "Bolt.1", "Bolt", external(9, 2)),
            representation,
        ];
        let ir = transfer(records, None, &["Bolt.CATProduct", "Bolt.CATPart"]);
        let component = &ir.model.product_definitions[1];
        let Storage::External(document) = &component.storage else {
            panic!("external component");
        };
        (
            document.path.as_ref().map(|path| path.as_str().to_owned()),
            component.kind,
        )
    };
    assert_eq!(
        component(part_representation(4, 7)),
        (
            Some("Bolt.CATPart".to_owned()),
            Some(ProductDefinitionKind::Part)
        )
    );
    assert_eq!(
        component(representation(4, Some(&IDENTITY))),
        (
            Some("Bolt.CATProduct".to_owned()),
            Some(ProductDefinitionKind::Assembly)
        )
    );
}

/// Without a stated kind, a model file precedes a file of its shapes, and the
/// first of two model files is an assumption.
#[test]
fn a_component_without_a_kind_takes_a_model_file_and_charges_a_tie() {
    let component = |targets: &[&str]| {
        let records = stream(vec![
            definition(2, "Frame", &[3]),
            instance(3, "Bolt.1", "Bolt", vec![0x12, 0x85, 0x83]),
            representation(4, Some(&IDENTITY)),
        ]);
        let (ir, admission) = transfer_admitted(&records, None, targets);
        let mut losses = Vec::new();
        record_losses(&mut losses, admission, V5DocumentKind::CatProduct);
        let assumed = CatiaLossCode::AssemblyComponentPathAssumed.kind();
        let component = &ir.model.product_definitions[1];
        let Storage::External(document) = &component.storage else {
            panic!("external component");
        };
        (
            document.path.as_ref().map(|path| path.as_str().to_owned()),
            component.kind,
            losses.iter().any(|loss| loss.code == assumed),
        )
    };
    for (targets, path, kind, assumed) in [
        (
            &["Bolt.cgr", "Bolt.CATPart"][..],
            "Bolt.CATPart",
            Some(ProductDefinitionKind::Part),
            false,
        ),
        (
            &["Bolt.CATProduct", "Bolt.CATPart"],
            "Bolt.CATProduct",
            Some(ProductDefinitionKind::Assembly),
            true,
        ),
        (&["Bolt.cgr", "Bolt.CATShape"], "Bolt.cgr", None, true),
        (&["Bolt.cgr", "BOLT.CGR"], "Bolt.cgr", None, false),
    ] {
        assert_eq!(
            component(targets),
            (Some(path.to_owned()), kind, assumed),
            "{targets:?}"
        );
    }
}

/// Only the representation of a part names shapes.
#[test]
fn the_representation_gives_the_kind_of_an_external_component() {
    let ir = transfer(
        vec![
            definition(2, "Frame", &[3, 5]),
            instance(3, "Bolt.1", "Bolt", external(9, 2)),
            part_representation(4, 7),
            instance(5, "Hinge.1", "Hinge", external(10, 2)),
            representation(6, Some(&IDENTITY)),
        ],
        None,
        &[],
    );
    let kinds = ir.model.product_definitions[1..]
        .iter()
        .map(|definition| (definition.part_number.as_deref(), definition.kind))
        .collect::<Vec<_>>();
    assert_eq!(
        kinds,
        [
            (Some("Bolt"), Some(ProductDefinitionKind::Part)),
            (Some("Hinge"), Some(ProductDefinitionKind::Assembly)),
        ]
    );
}

/// A component without a document link has only its filename.
#[test]
fn a_filename_gives_the_kind_of_an_unlinked_component() {
    let ir = transfer(
        vec![
            definition(2, "Frame", &[3]),
            instance(3, "Bolt.1", "Bolt", vec![0x12, 0x85, 0x83]),
            representation(4, Some(&IDENTITY)),
        ],
        None,
        &["Bolt.CATPart"],
    );
    let component = &ir.model.product_definitions[1];
    assert_eq!(component.kind, Some(ProductDefinitionKind::Part));
    assert_eq!(
        component.storage,
        Storage::External(ExternalDocument::path("Bolt.CATPart"))
    );
}

/// The document kind decides whether a document transfers a structure.
#[test]
fn a_part_document_transfers_no_product_structure() {
    let data = stream(frame());
    assert_eq!(
        admission(V5DocumentKind::CatPart, &data),
        ProductAdmission::NotTransferred
    );
}

/// The two stores of a structure transfer the same definitions, occurrences,
/// and prototypes.
#[test]
fn a_legacy_run_transfers_the_structure_of_an_object_graph() {
    let legacy = transfer_data(&legacy_frame(19), None, &[]);
    let graph = transfer(frame(), None, &[]);
    let structure = |ir: &CadIr| {
        ir.model
            .product_definitions
            .iter()
            .map(|definition| {
                let children = placed(ir, definition)
                    .into_iter()
                    .map(|(name, number, storage)| {
                        (
                            name.map(str::to_owned),
                            number.map(str::to_owned),
                            storage.clone(),
                        )
                    })
                    .collect::<Vec<_>>();
                (definition.source_name.clone(), children)
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(structure(&legacy), structure(&graph));
    let heights = legacy
        .model
        .occurrences
        .iter()
        .map(|occurrence| occurrence.transform.map(|transform| transform.rows()[2][3]))
        .collect::<Vec<_>>();
    assert_eq!(heights, [Some(0.0), Some(5.0), Some(0.0), Some(0.0)]);
}

/// A legacy instance without a position takes the frame of its assembly.
#[test]
fn a_legacy_instance_without_a_position_states_the_assumed_placement() {
    assert_eq!(
        loss_codes_of(&legacy_frame(19)),
        [
            CatiaLossCode::AssemblyInstancePlacementAssumed,
            CatiaLossCode::AssemblyInstancePartNumberAssumed,
        ]
    );
}

/// Without its object records, a run is a list of names and values.
#[test]
fn a_legacy_product_whose_object_records_do_not_close_states_its_document_kind() {
    let mut data = legacy_frame(19);
    data.pop();
    assert_eq!(
        loss_codes_of(&data),
        [CatiaLossCode::SourceNonPartDocumentKind]
    );
}

/// A catalog without its object graph is a list of names.
#[test]
fn a_product_without_an_object_graph_states_its_document_kind() {
    let data = crate::test_support::test_object_graph::catalog_stream(
        &crate::test_support::test_product::CATALOG,
    );
    let kind = V5DocumentKind::CatProduct;
    let found = admission(kind, &data);
    assert_eq!(found, ProductAdmission::NotTransferred);
    let mut losses = Vec::new();
    record_losses(&mut losses, found, kind);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        CatiaLossCode::SourceNonPartDocumentKind.kind()
    );
}

fn plane(instance: u32, name: &'static str, side: i32) -> Family {
    let origin = [0.0, 0.0, 1.0];
    (name, vec![instance], Carrier::Plane { origin, side })
}

fn line(instance: u32, name: &'static str) -> Family {
    let carrier = Carrier::Line {
        origin: [1.0, 0.0, 0.0],
        direction: [0.0, 0.0, 1.0],
    };
    (name, vec![instance], carrier)
}

fn only_joint(ir: &CadIr) -> (&Feature, &Joint) {
    let [feature] = ir.design.features.as_slice() else {
        panic!("one feature");
    };
    let FeatureOperation::Joint(joint) = &feature.definition.operation else {
        panic!("joint");
    };
    (feature, joint)
}

/// The one pick of a connector.
fn only_pick(connector: &JointConnector) -> &Picked {
    let inputs = match connector {
        JointConnector::Plane(plane) => &plane.inputs,
        JointConnector::Axis(axis) => &axis.inputs,
        other => panic!("unexpected connector {other:?}"),
    };
    let Some(cadmpeg_ir::design::construction::InputReference::Picks(selection)) =
        &inputs[0].reference
    else {
        panic!("picks");
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("named picks");
    };
    &picks.as_slice()[0]
}

/// The steps and the element name of the pick of a connector.
fn picked(connector: &JointConnector) -> (Vec<String>, Option<&NativeNameValue>) {
    let pick = only_pick(connector);
    let Some(PickContext::Occurrence(path)) = &pick.context else {
        panic!("occurrence path");
    };
    assert!(pick.witness.is_some());
    (steps(path), pick.native.as_ref().map(|name| &name.value))
}

#[test]
fn an_offset_between_planes_is_a_joint_of_the_root_scope() {
    let mut stored = Stored::of_type(2, &[("CstAttr_Orientation", 2)]);
    stored.value = Some(-4.0);
    let families = [
        plane(3, "_Reference", 1),
        plane(NESTED_LINK, "_Related", -1),
    ];
    let ir = transfer_data(&test_constraint::product(2, &stored, &families), None, &[]);
    let (feature, joint) = only_joint(&ir);
    assert_eq!(feature.name.as_deref(), Some("Constraint.1"));
    assert_eq!(feature.suppressed, None);
    let root = &ir.model.product_definitions[0].id;
    assert_eq!(feature.component.as_ref(), Some(root));
    let JointKind::Coincident {
        offset: Some(Dimension::Literal(offset)),
    } = &joint.kind
    else {
        panic!("offset: {:?}", joint.kind);
    };
    assert_eq!(offset.get(), -4.0);
    assert_eq!(joint.alignment, Some(Alignment::Opposed));
    let normals = joint
        .connectors
        .each_ref()
        .map(|connector| match connector {
            JointConnector::Plane(plane) => {
                plane.resolved.as_ref().expect("resolved").normal.as_raw().z
            }
            other => panic!("unexpected connector {other:?}"),
        });
    assert_eq!(normals, [1.0, -1.0]);
    let [first, second] = joint.connectors.each_ref().map(picked);
    assert_eq!(first.0, ["catia:product:occurrence#3"]);
    assert_eq!(second.0, ["catia:product:occurrence#3", "Integers([2])"]);
    assert_eq!(
        first.1,
        Some(&NativeNameValue::Text(
            cadmpeg_core::text::NonBlankString::new("(F1)").expect("label")
        ))
    );
    for connector in &joint.connectors {
        let witness = only_pick(connector).witness.as_ref().expect("witness");
        let point = witness.point.expect("point").get();
        assert_eq!([point.x, point.y, point.z], test_constraint::PICKED_POINT);
    }
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one scope");
    };
    assert_eq!(scope.definition, *root);
    assert_eq!(scope.roots.len(), 1);
    assert_eq!(ir.design.containers.len(), 1);
}

#[test]
fn an_offset_from_a_line_to_a_plane_has_the_plane_first() {
    let mut stored = Stored::of_type(2, &[]);
    stored.value = Some(6.0);
    let families = [line(3, "_Reference"), plane(5, "_Related", 1)];
    let ir = transfer_data(&test_constraint::product(2, &stored, &families), None, &[]);
    let (_, joint) = only_joint(&ir);
    assert!(matches!(
        joint.connectors,
        [JointConnector::Plane(_), JointConnector::Axis(_)]
    ));
    assert_eq!(joint.alignment, None);
}

#[test]
fn an_inactive_coincidence_of_lines_is_a_suppressed_concentric_joint() {
    let stored = Stored::of_type(4, &[("CstAttr_Orientation", 3), ("Activity", 0)]);
    let families = [line(3, "_Reference"), line(5, "_Related")];
    let ir = transfer_data(&test_constraint::product(2, &stored, &families), None, &[]);
    let (feature, joint) = only_joint(&ir);
    assert_eq!(feature.suppressed, Some(Dimension::Literal(true)));
    assert_eq!(joint.kind, JointKind::Concentric);
    assert_eq!(joint.alignment, Some(Alignment::Nearest));
}

#[test]
fn an_angle_transfers_in_radians_without_an_alignment() {
    let mut stored = Stored::of_type(11, &[("CstAttr_Orientation", 1)]);
    stored.value = Some(180.0);
    let families = [plane(3, "_Reference", 1), plane(5, "_Related", -1)];
    let ir = transfer_data(&test_constraint::product(2, &stored, &families), None, &[]);
    let (_, joint) = only_joint(&ir);
    let JointKind::Angle {
        angle: Some(Dimension::Literal(angle)),
        ..
    } = &joint.kind
    else {
        panic!("angle: {:?}", joint.kind);
    };
    assert!((angle.get() - std::f64::consts::PI).abs() < 1e-12);
    assert_eq!(joint.alignment, None);
}

#[test]
fn a_fix_grounds_its_occurrence_and_states_no_feature() {
    let stored = Stored::of_type(16, &[("CstAttr_Reference", 0)]);
    let families = [plane(5, "_Reference", 1)];
    let ir = transfer_data(&test_constraint::product(2, &stored, &families), None, &[]);
    assert!(ir.design.features.is_empty());
    assert!(ir.design.containers.is_empty());
    let grounded = ir.design.scopes[0]
        .occurrences
        .iter()
        .map(|(id, design)| (id.as_str(), design.grounded))
        .collect::<Vec<_>>();
    assert_eq!(grounded, [("catia:product:occurrence#5", Some(true))]);
}

#[test]
fn a_fix_together_is_a_rigid_group() {
    let mut stored = Stored::of_type(0, &[]);
    stored.class = "AsmBloc";
    let families = [("_Children", vec![3, 5], Carrier::Missing)];
    let ir = transfer_data(&test_constraint::product(2, &stored, &families), None, &[]);
    let [feature] = ir.design.features.as_slice() else {
        panic!("one feature");
    };
    let FeatureOperation::RigidGroup(group) = &feature.definition.operation else {
        panic!("rigid group");
    };
    assert_eq!(group.members.len(), 2);
}

/// The `Activity` field selects a record that the graph does not store.
#[test]
fn an_unread_attribute_keeps_the_joint_and_states_a_counted_loss() {
    let families = [plane(3, "_Reference", 1), plane(5, "_Related", 1)];
    let mut stored = Stored::of_type(4, &[]);
    stored.missing = vec!["Activity", "CstAttr_Orientation"];
    let data = test_constraint::product(2, &stored, &families);
    let kind = V5DocumentKind::CatProduct;
    let mut losses = Vec::new();
    record_losses(&mut losses, admission(kind, &data), kind);
    let count = |code: CatiaLossCode| {
        losses
            .iter()
            .find(|loss| loss.code == code.kind())
            .and_then(|loss| loss.count)
    };
    assert_eq!(
        count(CatiaLossCode::AssemblyConstraintAttributeUnread),
        Some(1)
    );
    assert_eq!(
        count(CatiaLossCode::AssemblyConstraintsNotTransferred),
        None
    );
    let ir = transfer_data(&data, None, &[]);
    let (feature, joint) = only_joint(&ir);
    assert_eq!(feature.suppressed, None);
    assert_eq!(joint.alignment, None);
}

/// The tail of the element identity follows the name whose length it stores.
#[test]
fn the_stored_length_bounds_an_element_label() {
    let mut identity = test_constraint::element_identity();
    let label =
        NativeNameValue::Text(cadmpeg_core::text::NonBlankString::new("(F1)").expect("label"));
    assert_eq!(super::joints::element_name(&identity), label);
    identity.extend([0, 0x0c]);
    identity.extend([0; 10]);
    identity.extend([0x04, 9, 0, 0, 0]);
    assert_eq!(super::joints::element_name(&identity), label);
}

#[test]
fn an_untransferred_connection_states_a_counted_loss() {
    let families = [plane(3, "_Reference", 1), plane(5, "_Related", 1)];
    for (number, stated) in [(4, false), (14, true)] {
        let data = test_constraint::product(2, &Stored::of_type(number, &[]), &families);
        let kind = V5DocumentKind::CatProduct;
        let mut losses = Vec::new();
        record_losses(&mut losses, admission(kind, &data), kind);
        let code = CatiaLossCode::AssemblyConstraintsNotTransferred.kind();
        let counted = losses.iter().find(|loss| loss.code == code);
        assert_eq!(counted.is_some(), stated);
        assert!(counted.is_none_or(|loss| loss.count == Some(1)));
    }
}

/// A container with a root and one empty list has no data.
#[test]
fn the_data_of_another_application_is_counted_by_container_class() {
    let data = stream(frame());
    let binding = |class_name: &str| {
        Some(CatiaOuterContainerBinding {
            data_offset: 0,
            ordinal: 1,
            class_name: class_name.to_owned(),
            base_class: "CATFeatCont".to_owned(),
            stream_name: class_name.to_owned(),
        })
    };
    let graph = |class_name: &str, records: usize| {
        let mut graph = with_service_context(|ctx| ObjectLayer::unplaced(ctx, &data))
            .expect("object graphs")
            .object_graphs
            .swap_remove(0);
        graph.records.truncate(records);
        graph.outer_container = binding(class_name);
        graph
    };
    let run = |class_name: &str| {
        let mut run = CatiaNative::decode(&legacy_frame(19))
            .legacy_entity_runs
            .swap_remove(0);
        assert!(run.identities.len() > 2);
        run.outer_container = binding(class_name);
        run
    };
    let mut native = CatiaNative {
        object_graphs: vec![
            graph("CATProdCont", 5),
            graph("CATMechProdCont", 5),
            graph("CATDrwCont", 2),
        ],
        legacy_entity_runs: vec![run("CATProdCont")],
        ..CatiaNative::default()
    };
    assert!(application_data_loss(&native).is_none());
    native
        .object_graphs
        .extend([graph("CATDrwCont", 3), graph("CATDrwCont", 4)]);
    let loss = application_data_loss(&native).expect("a loss");
    assert_eq!(
        loss.code,
        CatiaLossCode::AssemblyApplicationDataNotTransferred.kind()
    );
    assert_eq!(loss.count, Some(1));
}

/// A constraint that a flexible component repeats, with the elements in the
/// document of the component.
#[test]
fn a_repeated_constraint_marks_its_occurrence_flexible() {
    let stored = Stored::of_type(7, &[("CstAttr_Orientation", 2)]);
    let families = [
        ("_Reference", vec![NESTED_LINK], Carrier::Unlinked),
        ("_Related", vec![NESTED_LINK], Carrier::Unlinked),
    ];
    let ir = transfer_data(&test_constraint::product(3, &stored, &families), None, &[]);
    let (_, joint) = only_joint(&ir);
    assert_eq!(joint.kind, JointKind::Coincident { offset: None });
    assert_eq!(joint.alignment, Some(Alignment::Opposed));
    for connector in &joint.connectors {
        let pick = entity_pick(connector).expect("a pick");
        let Some(PickContext::Occurrence(path)) = &pick.context else {
            panic!("occurrence path");
        };
        assert_eq!(steps(path), ["catia:product:occurrence#3", "Integers([2])"]);
        assert_eq!(pick.witness, None);
    }
    let flexible = ir.design.scopes[0]
        .occurrences
        .iter()
        .map(|(id, design)| (id.as_str(), design.flexible))
        .collect::<Vec<_>>();
    assert_eq!(flexible, [("catia:product:occurrence#3", Some(true))]);
}

/// The document has no occurrence for the place of a component inside another
/// one. The constraints transfer, and the state is a counted loss.
#[test]
fn a_flexible_component_inside_another_one_states_a_counted_loss() {
    let families = [
        ("_Reference", vec![NESTED_PIN], Carrier::Unlinked),
        ("_Related", vec![NESTED_PIN], Carrier::Unlinked),
    ];
    let kind = V5DocumentKind::CatProduct;
    let code = CatiaLossCode::AssemblyNestedStateNotTransferred.kind();
    for (owner, instance, count) in [(NESTED_PIN, NESTED_PIN, Some(1)), (3, NESTED_LINK, None)] {
        let families = families
            .clone()
            .map(|(name, _, carrier)| (name, vec![instance], carrier));
        let data = test_constraint::product(owner, &Stored::of_type(7, &[]), &families);
        let mut losses = Vec::new();
        record_losses(&mut losses, admission(kind, &data), kind);
        let counted = losses.iter().find(|loss| loss.code == code);
        assert_eq!(counted.and_then(|loss| loss.count), count);
        let ir = transfer_data(&data, None, &[]);
        only_joint(&ir);
        let occurrences = &ir.design.scopes[0].occurrences;
        assert_eq!(occurrences.is_empty(), count.is_some());
    }
}

/// The one pick of an entity connector. `None` for a selection of nothing.
fn entity_pick(connector: &JointConnector) -> Option<&Picked> {
    let JointConnector::Entity(selection) = connector else {
        panic!("unexpected connector {connector:?}");
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("named picks");
    };
    picks.as_slice().first()
}

#[test]
fn a_tangency_keeps_its_plane_and_picks_the_curved_face() {
    let families = [
        plane(3, "_Reference", 1),
        ("_Related", vec![5], Carrier::Missing),
    ];
    let data = test_constraint::product(2, &Stored::of_type(17, &[]), &families);
    let ir = transfer_data(&data, None, &[]);
    let (_, joint) = only_joint(&ir);
    assert_eq!(joint.kind, JointKind::Tangent { contact: None });
    assert!(matches!(joint.connectors[0], JointConnector::Plane(_)));
    let pick = entity_pick(&joint.connectors[1]).expect("a pick");
    assert!(pick
        .witness
        .as_ref()
        .is_some_and(|witness| witness.point.is_some()));
    let option = joint
        .native_options
        .get(&cadmpeg_ir::codec_name!("catia:constraint-type"));
    assert_eq!(option, Some(&NativeOption::Integer(Dimension::Literal(17))));
    let kind = V5DocumentKind::CatProduct;
    let mut losses = Vec::new();
    record_losses(&mut losses, admission(kind, &data), kind);
    for code in [
        CatiaLossCode::AssemblyConstraintKindAssumed,
        CatiaLossCode::AssemblyConnectorGeometryUnread,
    ] {
        assert!(losses
            .iter()
            .any(|loss| loss.code == code.kind() && loss.count == Some(1)));
    }
}

#[test]
fn a_lost_element_is_a_selection_of_nothing() {
    let families = [
        plane(3, "_Reference", 1),
        ("_Related", vec![], Carrier::Unlinked),
    ];
    let data = test_constraint::product(2, &Stored::of_type(4, &[]), &families);
    let ir = transfer_data(&data, None, &[]);
    let (_, joint) = only_joint(&ir);
    assert_eq!(entity_pick(&joint.connectors[1]), None);
}

/// The sense of a face without a side is unknown, so the orientation states no
/// relation of the normals.
#[test]
fn a_face_without_a_side_has_a_native_alignment() {
    let origin = [0.0, 0.0, 1.0];
    let families = [
        plane(3, "_Reference", 1),
        ("_Related", vec![5], Carrier::Row { origin }),
    ];
    let stored = Stored::of_type(4, &[("CstAttr_Orientation", 2)]);
    let ir = transfer_data(&test_constraint::product(2, &stored, &families), None, &[]);
    let (_, joint) = only_joint(&ir);
    assert!(matches!(joint.connectors[1], JointConnector::Plane(_)));
    let stated = cadmpeg_core::text::NonBlankString::new("2").expect("a number");
    assert_eq!(joint.alignment, Some(Alignment::Native(stated)));
}

#[test]
fn an_offset_from_a_face_without_a_side_is_a_distance() {
    let origin = [0.0, 0.0, 1.0];
    let families = [
        ("_Reference", vec![3], Carrier::Row { origin }),
        plane(5, "_Related", 1),
    ];
    let mut stored = Stored::of_type(2, &[]);
    stored.value = Some(-7.5);
    let ir = transfer_data(&test_constraint::product(2, &stored, &families), None, &[]);
    let (_, joint) = only_joint(&ir);
    let JointKind::Distance {
        distance: Some(Dimension::Literal(distance)),
        limits: None,
    } = &joint.kind
    else {
        panic!("distance: {:?}", joint.kind);
    };
    assert_eq!(distance.get(), 7.5);
}

/// An element whose document stores no name for it has the number of its
/// connector.
#[test]
fn an_unlinked_element_has_the_name_of_its_connector() {
    let families = [
        plane(3, "_Reference", 1),
        ("_Related", vec![5], Carrier::Unlinked),
    ];
    let stored = Stored::of_type(4, &[]);
    let ir = transfer_data(&test_constraint::product(2, &stored, &families), None, &[]);
    let (_, joint) = only_joint(&ir);
    let pick = entity_pick(&joint.connectors[1]).expect("a pick");
    let name = pick.native.as_ref().map(|name| &name.value);
    let NativeNameValue::Text(name) = name.expect("a name") else {
        panic!("a text");
    };
    assert_eq!(name.as_str(), "connector#31");
}

#[test]
fn an_inactive_fix_is_a_suppressed_rigid_joint_to_the_assembly_frame() {
    let stored = Stored::of_type(16, &[("Activity", 0)]);
    let families = [("_Reference", vec![5], Carrier::Unlinked)];
    let ir = transfer_data(&test_constraint::product(2, &stored, &families), None, &[]);
    let (feature, joint) = only_joint(&ir);
    assert_eq!(feature.suppressed, Some(Dimension::Literal(true)));
    assert!(matches!(joint.connectors[0], JointConnector::Frame(_)));
    let pick = entity_pick(&joint.connectors[1]).expect("a pick");
    assert_eq!(pick.target, PickTarget::Component);
    assert!(ir.design.scopes[0].occurrences.is_empty());
}

/// The steps of `path` below an occurrence.
fn steps(path: &OccurrencePath) -> Vec<String> {
    path.0
        .iter()
        .map(|step| match &step.occurrence {
            StepRef::Occurrence(id) => id.as_str().to_owned(),
            StepRef::Native(name) => format!("{:?}", name.value),
        })
        .collect()
}

#[test]
fn a_show_state_and_an_inner_position_transfer_to_the_occurrence() {
    let data = displayed_stream(
        nested_frame(),
        &[
            (3, "VPGlobal", &[0x09, 0]),
            (5, "VPGlobal", &[0x01, 0]),
            (12, "VPGlobal", &[0x09, 0]),
            (14, "VPGlobal", &[0x01, 0]),
        ],
    );
    let ir = transfer_data(&data, None, &[]);
    let shown = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| occurrence.visible)
        .collect::<Vec<_>>();
    assert_eq!(shown, [Some(false), Some(true), None, None]);
    let overrides = ir
        .model
        .occurrences
        .iter()
        .flat_map(|occurrence| {
            occurrence.overrides.iter().map(|inner| {
                (
                    occurrence.id.as_str(),
                    steps(&inner.path),
                    inner.transform.map(|transform| transform.rows()[2][3]),
                    inner.visible,
                )
            })
        })
        .collect::<Vec<_>>();
    assert_eq!(
        overrides,
        [
            (
                "catia:product:occurrence#3",
                vec!["Integers([2])".to_owned()],
                None,
                Some(true)
            ),
            (
                "catia:product:occurrence#7",
                vec!["catia:product:occurrence#10".to_owned()],
                Some(1.0),
                Some(false)
            ),
        ]
    );
    assert_eq!(
        loss_codes_of(&data),
        [
            CatiaLossCode::AssemblyNestedPlacementAssumed,
            CatiaLossCode::AssemblyInstancePartNumberAssumed,
        ]
    );
}

#[test]
fn a_definition_and_an_instance_transfer_their_descriptive_texts() {
    let records = vec![
        with_text(
            with_text(definition(2, "Frame", &[3]), "_DescriptionRef", "Hinge"),
            "_Revision",
            "Bolt",
        ),
        with_text(
            instance(3, "Bolt.1", "Bolt", external(9, 2)),
            "_DescriptionInst",
            "Pin",
        ),
        representation(4, Some(&IDENTITY)),
    ];
    let ir = transfer(records, None, &[]);
    let root = &ir.model.product_definitions[0];
    assert_eq!(root.description.as_deref(), Some("Hinge"));
    let properties = root
        .bom_properties
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(properties, [("_Revision", "Bolt")]);
    let [attribute] = ir.model.attributes.as_slice() else {
        panic!("one attribute");
    };
    assert_eq!(
        attribute.target,
        AttributeTarget::Occurrence(ir.model.occurrences[0].id.clone()).into()
    );
    assert_eq!(attribute.name, "_DescriptionInst");
    assert_eq!(
        attribute.values,
        [Some(AttributeValue::String("Pin".to_owned()))]
    );
}

#[test]
fn an_activation_state_of_zero_leaves_an_instance_out() {
    let bolts = |component, bill_of_materials| {
        let bolt = instance(3, "Bolt.1", "Bolt", external(9, 2));
        let bolt = with_number(bolt, "_ActivateBOM", 0x1c, bill_of_materials);
        vec![
            definition(2, "Frame", &[3, 5]),
            with_number(bolt, "_ComponentActivationState", 0x08, component),
            representation(4, Some(&IDENTITY)),
            instance(5, "Bolt.2", "Bolt", external(9, 2)),
            representation(6, Some(&IDENTITY)),
        ]
    };
    for (component, bill_of_materials, assumed) in [(0, 1, true), (1, 0, true), (1, 1, false)] {
        let records = || bolts(component, bill_of_materials);
        let ir = transfer(records(), None, &[]);
        let states = ir
            .model
            .occurrences
            .iter()
            .map(|occurrence| (occurrence.suppressed, occurrence.excluded_from_bom))
            .collect::<Vec<_>>();
        assert_eq!(
            states,
            [
                (Some(component == 0), Some(bill_of_materials == 0)),
                (None, None)
            ]
        );
        let code = CatiaLossCode::AssemblyActivationAssumed;
        assert_eq!(loss_codes(records()).contains(&code), assumed);
    }
}

/// The frame whose hinge 7 lists `listed` for the inside of its component.
/// Instances 12 and 16 stand for the pin 10 and hold `states`.
fn inner_pins(listed: &[u32], states: [&[(&str, u32)]; 2]) -> Vec<ProductRecord> {
    let mut records = frame()
        .into_iter()
        .map(|record| match record.0.entity_id {
            7 => with_list(record, "_Component", listed),
            _ => record,
        })
        .collect::<Vec<_>>();
    for (entity_id, states) in [12, 16].into_iter().zip(states) {
        let pin = instance(entity_id, "Pin.1", "Pin", embedded(10, 7));
        records.push(states.iter().fold(pin, |pin, (name, value)| {
            let kind = if *name == "_ActivateBOM" { 0x1c } else { 0x08 };
            with_number(pin, name, kind, *value)
        }));
        records.push(representation(entity_id + 1, None));
    }
    records
}

#[test]
fn an_inner_activation_state_transfers_to_the_occurrence() {
    for (state, assumed) in [(0, true), (1, false)] {
        let records = || inner_pins(&[12], [&[("_ComponentActivationState", state)], &[]]);
        let ir = transfer(records(), None, &[]);
        let suppressed = ir
            .model
            .occurrences
            .iter()
            .flat_map(|occurrence| &occurrence.overrides)
            .map(|inner| (steps(&inner.path), inner.suppressed))
            .collect::<Vec<_>>();
        assert_eq!(
            suppressed,
            [(
                vec!["catia:product:occurrence#10".to_owned()],
                Some(state == 0)
            )]
        );
        let codes = loss_codes(records());
        assert_eq!(
            codes.contains(&CatiaLossCode::AssemblyActivationAssumed),
            assumed
        );
        assert!(!codes.contains(&CatiaLossCode::AssemblyNestedStateNotTransferred));
    }
}

/// The states that no override holds: that of the bill of materials, a second
/// one for one way, and one of an instance that two records list.
#[test]
fn an_inner_state_that_does_not_transfer_is_counted() {
    const COMPONENT: &str = "_ComponentActivationState";
    let out: &[(&str, u32)] = &[(COMPONENT, 0)];
    let shared = |states| {
        let mut records = inner_pins(&[12], states);
        let bolt = records.remove(1);
        records.insert(1, with_list(bolt, "_Component", &[12]));
        records
    };
    for (case, records, lost) in [
        (
            "bill of materials",
            inner_pins(&[12], [&[("_ActivateBOM", 0)], &[]]),
            true,
        ),
        (
            "another state",
            inner_pins(&[12, 16], [out, &[(COMPONENT, 1)]]),
            true,
        ),
        ("equal states", inner_pins(&[12, 16], [out, out]), false),
        ("two owners", shared([out, &[]]), true),
        ("two owners without a state", shared([&[], &[]]), false),
    ] {
        let codes = loss_codes(records);
        assert_eq!(
            codes.contains(&CatiaLossCode::AssemblyNestedStateNotTransferred),
            lost,
            "{case}"
        );
    }
}

#[test]
fn a_missing_child_definition_charges_unread_instances_and_keeps_the_root() {
    use super::structure::{Activation, Component, Placement, Store, StoredDefinition, Texts};
    use cadmpeg_core::CodecError;

    struct MissingChild(bool);
    impl Store for MissingChild {
        fn root(&self) -> Option<u32> {
            Some(1)
        }
        fn definition(&self, entity_id: u32) -> Result<Option<StoredDefinition>, CodecError> {
            if self.0 && entity_id == 1 {
                return Ok(None);
            }
            Ok(match entity_id {
                1 => Some(StoredDefinition {
                    name: Some("Root".to_owned()),
                    part_number: None,
                    texts: Texts::default(),
                    user_values: Vec::new(),
                    components: vec![Some(2), Some(4)],
                }),
                3 => Some(StoredDefinition {
                    name: Some("Child".to_owned()),
                    part_number: None,
                    texts: Texts::default(),
                    user_values: Vec::new(),
                    components: Vec::new(),
                }),
                _ => None,
            })
        }
        fn instance(
            &self,
            entity_id: u32,
        ) -> Result<Option<super::structure::Instance>, CodecError> {
            let component = match entity_id {
                2 => Component::Embedded(3),
                4 => Component::Embedded(5),
                _ => return Ok(None),
            };
            Ok(Some(super::structure::Instance {
                entity_id,
                name: None,
                component,
                recorded_part_number: None,
                document_kind: None,
                placement: Placement::AssemblyFrame,
                visible: None,
                activation: Activation::default(),
                attributes: Vec::new(),
                external_values: 0,
            }))
        }
    }

    assert_eq!(
        Structure::of(&MissingChild(true)).expect("missing root"),
        None
    );
    let structure = Structure::of(&MissingChild(false))
        .expect("missing child")
        .expect("root survives");
    assert!(structure.unread_instances);
    assert_eq!(
        structure
            .definitions
            .iter()
            .map(|definition| definition.entity_id)
            .collect::<Vec<_>>(),
        [1, 3]
    );
    assert_eq!(
        structure.definitions[0]
            .instances
            .iter()
            .map(|instance| instance.entity_id)
            .collect::<Vec<_>>(),
        [2]
    );
    let mut losses = Vec::new();
    record_losses(
        &mut losses,
        super::admitted(&structure),
        V5DocumentKind::CatProduct,
    );
    assert!(losses
        .iter()
        .any(|loss| loss.code == CatiaLossCode::AssemblyInstancesNotTransferred.kind()));
}
