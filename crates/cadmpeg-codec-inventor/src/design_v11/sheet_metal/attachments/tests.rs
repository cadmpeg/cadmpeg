// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::feature::history_states::StateRef;
use crate::feature::sheet_metal::contour::{AttachmentEdge, AttachmentEdges};
use crate::feature::sheet_metal::flange;
use crate::feature::{PmDcFeatureEnumFamily, PmDcFeatureReferenceFamily};
use crate::record_identity::{Located, RecordTypeId};
use crate::test_support::sheet_metal::{feature, list, property, reference};
use crate::test_support::test_fixtures::{content_at, parse};
use cadmpeg_ir::ids::IdentityKey;

fn fixture() -> (Flange, PmDcFeature, Vec<PmDcFeatureProperty>) {
    let mut bytes = content_at(13, 29, &[]);
    bytes.extend_from_slice(&(-1_i32).to_le_bytes());
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    bytes.extend_from_slice(&0x3000_u16.to_le_bytes());
    for value in [3_u32, 3, 16, 101, 201, 301, 0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    let mut payload = parse(&bytes, |ctx, view| flange::parse(ctx, view, 29)).expect("flange");
    payload.attachment_edges = Some(AttachmentEdges {
        selection: reference(121),
        state: Some(StateRef {
            ordinal: 2,
            state_id: 77,
        }),
        edges: [903, 901]
            .into_iter()
            .map(|source| AttachmentEdge {
                item: reference(124),
                selector_source: source,
                entity_index: i64::from(source - 860),
                revision: Some(5),
            })
            .collect(),
    });
    let parent = Located::new(
        payload,
        RecordTypeId::from_bytes(flange::CONTOUR_TYPE),
        IdentityKey::try_new("fixture").expect("token"),
        12,
    );
    let source = feature(100, &[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 121, 0, 0, 0, 14]);
    let properties = vec![
        property(
            1,
            &PmDcFeaturePropertyKind::ProfileSelection {
                entity_link: reference(0),
                value: 0,
            },
        ),
        property(
            14,
            &PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::PartOperation,
                type_value: 5,
                value: 1,
            },
        ),
        property(
            121,
            &PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::SheetMetalAttachmentSelections,
                items: list(&[122]),
            },
        ),
    ];
    (parent, source, properties)
}

fn read(
    parent: &Flange,
    source: &PmDcFeature,
    properties: &[PmDcFeatureProperty],
) -> Option<FeatureOperation> {
    definition(
        parent,
        source,
        |reference| {
            properties.iter().find(|property| {
                reference.record_ordinal() == Some(property.identity.record_ordinal)
            })
        },
        |_| None,
    )
    .expect("definition")
}

#[test]
fn attached_contour_keeps_edge_order_state_and_revisions() {
    let (parent, source, properties) = fixture();
    let FeatureOperation::SheetMetal(operation) =
        read(&parent, &source, &properties).expect("attached")
    else {
        panic!("sheet metal")
    };
    let SheetMetalKind::ContourFlange {
        edges: Some(edges),
        width,
        extent,
        thickness,
        ..
    } = operation.kind
    else {
        panic!("attached contour")
    };
    assert_eq!(width, None);
    assert_eq!(extent, None);
    assert_eq!(thickness, None);
    let Picks::Named(picks) = edges.picks else {
        panic!("named edges")
    };
    let names = picks
        .into_vec()
        .into_iter()
        .map(|pick| pick.native.expect("native").value)
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        vec![
            NativeNameValue::Integers(vec![2, 77, 124, 903, 43, 5]),
            NativeNameValue::Integers(vec![2, 77, 124, 901, 41, 5])
        ]
    );
}

#[test]
fn attached_contour_requires_state_revision_and_operation_form() {
    let (parent, source, properties) = fixture();
    let mut missing = parent.clone();
    missing.edit(|payload| payload.attachment_edges.as_mut().expect("attachment").state = None);
    assert!(read(&missing, &source, &properties).is_none());
    missing = parent.clone();
    missing.edit(|payload| {
        payload.attachment_edges.as_mut().expect("attachment").edges[0].revision = None;
    });
    assert!(read(&missing, &source, &properties).is_none());
    let mut invalid = properties.clone();
    invalid[1].edit(|payload| {
        let PmDcFeaturePropertyKind::Enumeration { value, .. } = &mut payload.kind else {
            panic!("enumeration")
        };
        *value = 3;
    });
    assert!(read(&parent, &source, &invalid).is_none());
    invalid = properties;
    invalid[2].edit(|payload| {
        payload.kind = PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::EdgeCollection,
            items: list(&[122]),
        };
    });
    assert!(read(&parent, &source, &invalid).is_none());
}

const CONTOUR: &str = "inventor:design:feature#contour";
const STATE: &str = "inventor:design:feature-input#contour";

fn input_edge(source: u32) -> cadmpeg_ir::ids::HistoricalEdgeId {
    cadmpeg_ir::ids::HistoricalEdgeId::mint(format!("inventor:input-edge#fixture-{source}"))
        .expect("edge")
}

/// The stored sample of the input edge with selector source `source`.
fn sample(source: u32) -> cadmpeg_ir::features::evaluation::HistoricalEdgeGeometry {
    use cadmpeg_core::serde_erase::json;
    let offset = f64::from(source - 900);
    let point = |values| json::from_value(cadmpeg_core::json!(values)).expect("point");
    cadmpeg_ir::features::evaluation::HistoricalEdgeGeometry {
        edge: input_edge(source),
        interior: point([1., offset, 0.]),
        tangent: Some(cadmpeg_ir::units::UnitVector3::X_AXIS),
        start: Some(point([0., offset, 0.])),
        end: Some(point([2., offset, 0.])),
        faces: cadmpeg_ir::features::selections::DistinctMembers::default(),
        carrier: None,
        supports: Vec::new(),
    }
}

fn edge_geometry(source: u32) -> crate::feature::edge_selection::geometry::EdgeGeometry {
    let sample = sample(source);
    crate::feature::edge_selection::geometry::EdgeGeometry {
        start: sample.start.expect("start"),
        end: sample.end.expect("end"),
        interior: sample.interior,
        tangent: sample.tangent.expect("tangent"),
    }
}

/// A part whose contour plate attaches to the edges with selector sources
/// 903 and 901 of its input state, which stores a sample of each, under
/// the flange `parent`.
fn attached_plate(parent: Flange) -> CadIr {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::features::evaluation::{FeatureEvaluation, FeatureInputTopology};
    use cadmpeg_ir::features::selections::DistinctMembers;
    use cadmpeg_ir::features::{Feature, FeatureContent, FeatureId};
    let (_, source, properties) = fixture();
    let operation = Operation::AttachedPlate {
        profile: crate::feature::maps::ProfileRead::Native(
            "inventor:pmdc:profile#contour".to_owned(),
        ),
        thickness: cadmpeg_ir::scalar::PositiveLength::new(1.0).expect("thickness"),
        side: crate::feature::operation::operands::PlateSide::Forward,
        attachment: EdgeRead::Historical {
            state: cadmpeg_ir::ids::FeatureInputTopologyId::mint(STATE).expect("state"),
            edges: [903, 901]
                .into_iter()
                .map(|selector| crate::feature::operation::operands::InputEdge {
                    id: input_edge(selector),
                    selector,
                    sample: edge_geometry(selector),
                })
                .collect(),
            native: "inventor:pmdc:selection#contour".to_owned(),
        },
    };
    let mut ir = crate::test_support::root_part_ir();
    ir.model.features.push(Feature {
        product_definition: None,
        id: FeatureId::mint(CONTOUR).expect("id"),
        ordinal: 0,
        name: None,
        suppressed: None,
        dependencies: DistinctMembers::default(),
        source_properties: BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: FeatureContent::default(),
        evaluation: FeatureEvaluation::from_definition(operation.definition().expect("copy")),
        native_ref: Some(source.id()),
    });
    ir.model
        .feature_input_topologies
        .push(FeatureInputTopology {
            id: cadmpeg_ir::ids::FeatureInputTopologyId::mint(STATE).expect("state"),
            input_of: FeatureId::mint(CONTOUR).expect("feature"),
            bodies: DistinctMembers::default(),
            faces: DistinctMembers::default(),
            edges: [903, 901].into_iter().map(input_edge).collect(),
            vertices: DistinctMembers::default(),
            face_owners: Vec::new(),
            face_geometry: Vec::new(),
            body_writers: Vec::new(),
            edge_geometry: vec![sample(903), sample(901)],
            native_ref: None,
        });
    let operations = Operations::from([(source.id(), operation)]);
    let mut inventory = FeatureInventory::default();
    inventory.features.push(source);
    inventory.properties = properties;
    inventory.sheet_metal_flanges.push(parent);
    let sketches = crate::sketch::SketchInventory {
        sketches: Vec::new(),
        entities: Vec::new(),
        transforms: Vec::new(),
        directions: Vec::new(),
        constraints: Vec::new(),
        text_members: Vec::new(),
        issues: Vec::new(),
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    crate::design_v11::project(
        &ctx,
        &mut ir,
        &inventory,
        &sketches,
        crate::design_v11::ParameterRecords::default(),
        crate::design_v11::Reads {
            operations: &operations,
            ..crate::design_v11::Reads::EMPTY
        },
        &mut Vec::new(),
    )
    .expect("projection");
    ir
}

/// The witnesses of the attachment picks of the contour flange of `ir`.
fn witnesses(ir: &CadIr) -> Vec<Option<cadmpeg_ir::design::selection::Witness>> {
    let FeatureOperation::SheetMetal(operation) = &ir.design.features[0].definition.operation
    else {
        panic!("sheet metal");
    };
    let SheetMetalKind::ContourFlange {
        edges: Some(edges), ..
    } = &operation.kind
    else {
        panic!("contour flange");
    };
    let Picks::Named(picks) = &edges.picks else {
        panic!("named edges");
    };
    picks
        .as_slice()
        .iter()
        .map(|pick| pick.witness.clone())
        .collect()
}

/// The wire keys of the input state that its restatement leaves out.
fn input_cut(ir: &CadIr) -> Vec<&'static str> {
    ir.model
        .restated()
        .get(STATE)
        .expect("restated")
        .cut_by(|_| true)
        .expect("restater")
        .iter()
        .copied()
        .collect()
}

/// Each attachment pick holds the interior point, tangent and end points of
/// its edge in the plate's input state, so the contour flange restates the
/// input state in full.
#[test]
fn attachment_picks_witness_their_input_edges() {
    let (parent, _, _) = fixture();
    let ir = attached_plate(parent);
    // The plate's extent, thickness, and bend stay in its controls record.
    assert_eq!(
        ir.design.features[0].unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    let witness = crate::design_v11::topologies::edge_witness;
    assert_eq!(
        witnesses(&ir),
        [Some(witness(&sample(903))), Some(witness(&sample(901)))]
    );
    assert!(input_cut(&ir).is_empty(), "{:?}", input_cut(&ir));
}

/// An attachment edge whose input state stores no sample has no witness, and
/// the input edge 901 that the plate's input state holds is named by no pick,
/// so the restatement cuts the edges and the samples.
#[test]
fn an_input_sample_that_no_pick_witnesses_is_stated_in_part() {
    let (mut parent, _, _) = fixture();
    parent.edit(|payload| {
        payload.attachment_edges.as_mut().expect("attachment").edges[1].selector_source = 905;
    });
    let ir = attached_plate(parent);
    assert_eq!(
        witnesses(&ir),
        [
            Some(crate::design_v11::topologies::edge_witness(&sample(903))),
            None
        ]
    );
    assert_eq!(input_cut(&ir), ["edge_geometry", "edges"]);
}
