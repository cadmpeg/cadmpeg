// SPDX-License-Identifier: Apache-2.0
//! The old design arenas, copied from the records.
//!
//! [`fill`] writes the arenas after the records are read and before the design
//! is stated. The codec reads them back only in [`restate`], which accounts
//! for them. Deleting this module, with [`Extras`] and the call sites, leaves
//! the design unchanged.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::decode::unique_index;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::{nonblank_literal, CodecError};
use cadmpeg_ir::features::evaluation::{
    FeatureEvaluation, FeatureInputTopology, FeatureResultMembers, FeatureResultTopology,
    HistoricalEdgeGeometry,
};
use cadmpeg_ir::features::selections::DistinctMembers;
use cadmpeg_ir::features::{
    Feature, FeatureContent, FeatureDefinition, FeatureId, FeatureOperation, NativeFeatureKind,
    SketchFeatureBinding,
};
use cadmpeg_ir::ids::{BodyId, FeatureInputTopologyId, FeatureResultTopologyId, HistoricalFaceId};
use cadmpeg_ir::sketches::{SketchEntityUse, SketchId};
use cadmpeg_ir::CadIr;

use crate::design::{scope, ReadParameter};
use crate::feature::node::{Node, NodeKind, Nodes};
use crate::feature::operation::operands::{ChamferSize, EdgeRead, FaceRead, InputEdge};
use crate::feature::operation::{Operation, Operations};
use crate::feature::result::FeatureResult;
use crate::feature::{
    body_selection, stitch, work_plane, FeatureInventory, PmDcFeature, PmDcFeatureEnumFamily,
    PmDcFeatureProperty, PmDcFeaturePropertyKind, PmDcWorkPlane,
};
use crate::sketch::read::{self, ReadSketch};
use crate::sketch::SketchProjection;

pub(crate) mod topologies;

pub(crate) use topologies::restate;

/// What only the arena copy of a feature holds.
#[derive(Debug, Default)]
pub(crate) struct Extra {
    pub(crate) dependencies: DistinctMembers<FeatureId>,
    pub(crate) properties: BTreeMap<NonBlankString, String>,
    /// The parameters of a native definition.
    pub(crate) parameters: BTreeMap<NonBlankString, String>,
}

/// The [`Extra`] of each feature, by its record.
#[derive(Debug, Default)]
pub(crate) struct Extras(BTreeMap<String, Extra>);

impl Extras {
    pub(crate) fn of(&mut self, record: &str) -> &mut Extra {
        self.0.entry(record.to_owned()).or_default()
    }

    /// Makes each feature depend on the datum planes of its operation.
    pub(crate) fn name_planes(&mut self, operations: &Operations) {
        for (record, operation) in operations {
            for plane in operation.plane_dependencies() {
                self.of(record).dependencies.insert(plane);
            }
        }
    }

    /// Makes each feature depend on the features whose generated edges its
    /// operation selects.
    pub(crate) fn name_producers(&mut self, operations: &Operations) {
        for (record, operation) in operations {
            for operand in operation.edges() {
                if let EdgeRead::Generated { edges, .. } = operand {
                    for edge in edges {
                        self.of(record).dependencies.insert(edge.feature.clone());
                    }
                }
            }
        }
    }
}

/// The records that the copies of the history nodes read.
#[derive(Default)]
pub(crate) struct Sources<'a> {
    pub(crate) features: HashMap<String, Option<&'a PmDcFeature>>,
    pub(crate) properties: HashMap<(&'a str, u32), Option<&'a PmDcFeatureProperty>>,
    pub(crate) planes: HashMap<String, Option<&'a PmDcWorkPlane>>,
    /// The sketch read from each sketch record.
    pub(crate) sketches: HashMap<&'a str, &'a SketchId>,
}

impl<'a> Sources<'a> {
    pub(crate) fn new(inventory: &'a FeatureInventory, sketches: &'a [ReadSketch]) -> Self {
        Self {
            features: unique_index(
                inventory
                    .features
                    .iter()
                    .map(|record| (record.id(), record)),
            ),
            properties: unique_index(inventory.properties.iter().map(|record| {
                (
                    (
                        record.identity.segment_token.as_str(),
                        record.identity.record_ordinal,
                    ),
                    record,
                )
            })),
            planes: unique_index(
                inventory
                    .work_planes
                    .iter()
                    .map(|record| (record.id(), record)),
            ),
            sketches: sketches
                .iter()
                .filter_map(|sketch| Some((sketch.native_ref.as_deref()?, &sketch.id)))
                .collect(),
        }
    }

    fn property(&self, source: &PmDcFeature, slot: usize) -> Option<&PmDcFeaturePropertyKind> {
        let ordinal = source.properties.references().get(slot)?.record_ordinal()?;
        self.properties
            .get(&(source.identity.segment_token.as_str(), ordinal))?
            .map(|property| &property.kind)
    }
}

/// The records of one document that the arenas copy.
pub(crate) struct Records<'a> {
    pub(crate) parameters: &'a [ReadParameter],
    pub(crate) sketches: &'a SketchProjection,
    /// Loops that resolved profiles append to the sketches, by sketch id.
    pub(crate) added_profiles: &'a HashMap<String, Vec<Vec<SketchEntityUse>>>,
    pub(crate) inventory: &'a FeatureInventory,
    pub(crate) nodes: Nodes<'a>,
    pub(crate) results: &'a [FeatureResult],
    pub(crate) extras: &'a Extras,
    /// The current body of each result wrapper.
    pub(crate) bodies: &'a HashMap<String, BodyId>,
}

/// Writes the parameter, sketch, feature and topology arenas of `ir`.
pub(crate) fn fill(ir: &mut CadIr, records: &Records<'_>) -> Result<(), CodecError> {
    let model = &mut ir.model;
    model.parameters = records
        .parameters
        .iter()
        .map(crate::design::arena_parameter)
        .collect();
    let reads = &records.sketches.reads;
    model.sketches = reads
        .sketches
        .iter()
        .map(|sketch| {
            let added = records
                .added_profiles
                .get(sketch.id.as_str())
                .map_or(&[][..], Vec::as_slice);
            read::arena_sketch(sketch, added)
        })
        .collect::<Result<_, _>>()?;
    model.sketch_entities = reads
        .entities
        .iter()
        .filter_map(read::arena_entity)
        .collect();
    model.sketch_constraints = records
        .sketches
        .relations
        .iter()
        .filter_map(read::arena_constraint)
        .collect();
    let sources = Sources::new(records.inventory, &reads.sketches);
    model.features = features(records.nodes, &sources, records.extras)?;
    for feature in &mut model.features {
        if let Some(outputs) = body_selection::outputs(&feature.id, records.results, records.bodies)
        {
            feature.evaluation.set_outputs(outputs);
        }
    }
    model.feature_result_topologies = records
        .results
        .iter()
        .map(result_topology)
        .collect::<Result<_, _>>()?;
    model.feature_input_topologies = input_topologies(records.nodes)?;
    Ok(())
}

/// The copies of the history nodes, in their order.
pub(crate) fn features(
    nodes: Nodes<'_>,
    sources: &Sources<'_>,
    extras: &Extras,
) -> Result<Vec<Feature>, CodecError> {
    nodes
        .nodes
        .iter()
        .map(|node| {
            feature(
                node,
                node.operation(nodes.operations),
                sources,
                extras.0.get(&node.record),
            )
        })
        .collect()
}

/// The copy of one history node.
pub(crate) fn feature(
    node: &Node,
    operation: Option<&Operation>,
    sources: &Sources<'_>,
    extra: Option<&Extra>,
) -> Result<Feature, CodecError> {
    let source = sources.features.get(&node.record).copied().flatten();
    let mut source_properties = match (operation, source) {
        (Some(operation), Some(source)) => control_properties(operation, source, sources),
        _ => BTreeMap::new(),
    };
    if let Some(extra) = extra {
        source_properties.extend(extra.properties.clone());
    }
    let suppressed = node.suppressed == Some(true);
    if node.placed {
        for (held, key, value) in [
            (suppressed, nonblank_literal!("suppressed"), "true"),
            (node.below_end, nonblank_literal!("end_of_part"), "below"),
            (
                node.flat_pattern,
                nonblank_literal!("history"),
                "flat_pattern",
            ),
        ] {
            if held {
                source_properties.insert(key, value.to_owned());
            }
        }
    }
    let (tag, definition) = match operation {
        Some(operation) => (operation.tag(node), operation.definition()?),
        None => unstated(node, sources, extra),
    };
    Ok(Feature {
        product_definition: None,
        id: node.id.clone(),
        ordinal: node.ordinal,
        name: node.name.clone(),
        suppressed: node.placed.then_some(suppressed || node.below_end),
        dependencies: extra
            .map(|extra| extra.dependencies.clone())
            .unwrap_or_default(),
        source_properties,
        source_tag: Some(tag.to_owned()),
        source_text: None,
        source_content: FeatureContent::default(),
        evaluation: FeatureEvaluation::from_definition(definition),
        native_ref: Some(node.record.clone()),
    })
}

/// The tag and the definition of a node whose record states no operation.
fn unstated(
    node: &Node,
    sources: &Sources<'_>,
    extra: Option<&Extra>,
) -> (&'static str, FeatureDefinition) {
    let native = |kind| FeatureOperation::Native {
        kind,
        parameters: extra
            .map(|extra| extra.parameters.clone())
            .unwrap_or_default(),
    };
    let plane = || {
        sources
            .planes
            .get(&node.record)
            .copied()
            .flatten()
            .and_then(work_plane::frame)
    };
    let (tag, operation) = match &node.kind {
        NodeKind::Feature(family) => (
            "native",
            native(match family.as_str() {
                "Extrude" => NativeFeatureKind::Extrude,
                "Fillet" => NativeFeatureKind::Fillet,
                "Chamfer" => NativeFeatureKind::Chamfer,
                family => NativeFeatureKind::Other(family.to_owned()),
            }),
        ),
        NodeKind::Sketch => (
            "sketch",
            FeatureOperation::Sketch {
                sketch: SketchFeatureBinding::Planar(
                    sources
                        .sketches
                        .get(node.record.as_str())
                        .map(|id| (*id).clone()),
                ),
            },
        ),
        NodeKind::WorkPlane(_) => match plane() {
            Some(frame) => ("work_plane", FeatureOperation::DatumPlane { frame }),
            None => (
                "native",
                native(NativeFeatureKind::Other(work_plane::NATIVE_KIND.into())),
            ),
        },
        NodeKind::FlatPattern => (
            scope::FLAT_PATTERN_TAG,
            native(NativeFeatureKind::Other(scope::FLAT_PATTERN_KIND.into())),
        ),
    };
    (tag, FeatureDefinition::Operation(operation))
}

/// The control values that the copy of a feature retains as properties.
fn control_properties(
    operation: &Operation,
    source: &PmDcFeature,
    sources: &Sources<'_>,
) -> BTreeMap<NonBlankString, String> {
    let slots: &[usize] = match operation {
        Operation::Extrude { .. } => &[20, 22],
        Operation::Thread { .. } => &[1, 2, 6],
        Operation::Fillet { .. } => &[2, 3, 4, 5, 8],
        Operation::Chamfer { .. } => &[6, 9],
        Operation::Thicken { .. } | Operation::OffsetFaces { .. } => &[2, 3, 4, 7, 10, 16, 17],
        Operation::Trim { .. }
        | Operation::TrimAtPlane { .. }
        | Operation::SplitBody { .. }
        | Operation::SplitFace { .. } => &[6],
        Operation::Stitch { .. } => &stitch::CONTROL_SLOTS,
        Operation::Sweep { .. } | Operation::Loft { .. } => &[2, 9],
        Operation::MoveBody { .. } | Operation::MoveFaces { .. } => &[11],
        _ => &[],
    };
    let mut properties = BTreeMap::new();
    for slot in slots {
        if let Some(PmDcFeaturePropertyKind::Boolean { value, .. }) =
            sources.property(source, *slot)
        {
            properties.insert(
                nonblank_literal!("property_{slot}_boolean"),
                value.to_string(),
            );
        }
    }
    if let (
        Operation::Hole(_),
        Some(PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::Hole,
            value: 3,
            ..
        }),
    ) = (operation, sources.property(source, 0))
    {
        properties.insert(nonblank_literal!("inventor.hole_form"), "spotface".into());
    }
    properties
}

pub(crate) fn result_topology(read: &FeatureResult) -> Result<FeatureResultTopology, CodecError> {
    let members = FeatureResultMembers::new(
        read.bodies.clone(),
        Vec::new(),
        read.edges.clone(),
        Vec::new(),
    )
    .map_err(CodecError::malformed)?;
    Ok(FeatureResultTopology::new(
        FeatureResultTopologyId::compose(
            &cadmpeg_ir::identity_namespace!("inventor", "design", "feature-result"),
            read.key.clone(),
        ),
        read.output_of.clone(),
        members,
        Some(read.native_ref.clone()),
    ))
}

/// The input states that the edge and face operands of the operations join.
pub(crate) fn input_topologies(nodes: Nodes<'_>) -> Result<Vec<FeatureInputTopology>, CodecError> {
    let mut states = Vec::new();
    for (plate, operation) in nodes.stated() {
        if !matches!(operation, Operation::AttachedPlate { .. }) {
            continue;
        }
        for (node, operation) in nodes.stated() {
            let attaches = node.id == plate.id
                || matches!(operation, Operation::Bend(bend) if bend.plate == plate.id);
            if !attaches {
                continue;
            }
            for attachment in operation.edges() {
                if let EdgeRead::Historical {
                    state,
                    edges,
                    native,
                } = attachment
                {
                    states.push(edge_state(state, node, &[], native, edges.iter())?);
                }
            }
        }
    }
    for (node, operation) in nodes.stated() {
        if !matches!(
            operation,
            Operation::Fillet { .. } | Operation::Chamfer { .. }
        ) || support(operation).is_some()
        {
            continue;
        }
        let mut state = None;
        let mut edges = Vec::<&InputEdge>::new();
        for operand in operation.edges() {
            if let EdgeRead::Historical {
                state: of,
                edges: joined,
                ..
            } = operand
            {
                state = Some(of);
                for edge in joined {
                    if !edges.iter().any(|held| held.id == edge.id) {
                        edges.push(edge);
                    }
                }
            }
        }
        if let Some(state) = state {
            states.push(edge_state(
                state,
                node,
                &[],
                &node.record,
                edges.into_iter(),
            )?);
        }
    }
    for (node, operation) in nodes.stated() {
        if let Some(FaceRead::Historical { state, faces, .. }) = operation.faces() {
            let mut copy = input_state(state, node, &node.record);
            copy.faces = faces
                .iter()
                .map(|face| face.id.clone())
                .collect::<Vec<_>>()
                .try_into()
                .map_err(CodecError::malformed)?;
            states.push(copy);
        }
    }
    for (node, operation) in nodes.stated() {
        let Some(face) = support(operation) else {
            continue;
        };
        for operand in operation.edges() {
            if let EdgeRead::Historical { state, edges, .. } = operand {
                states.push(edge_state(
                    state,
                    node,
                    std::slice::from_ref(face),
                    &node.record,
                    edges.iter(),
                )?);
            }
        }
    }
    Ok(states)
}

/// The joined support face of an oriented chamfer.
fn support(operation: &Operation) -> Option<&HistoricalFaceId> {
    match operation {
        Operation::Chamfer {
            size: ChamferSize::TwoDistances { support, .. },
            ..
        } => Some(&support.id),
        _ => None,
    }
}

fn input_state(state: &FeatureInputTopologyId, node: &Node, native: &str) -> FeatureInputTopology {
    FeatureInputTopology {
        face_owners: Vec::new(),
        face_geometry: Vec::new(),
        body_writers: Vec::new(),
        id: state.clone(),
        input_of: node.id.clone(),
        bodies: DistinctMembers::default(),
        faces: DistinctMembers::default(),
        edges: DistinctMembers::default(),
        vertices: DistinctMembers::default(),
        edge_geometry: Vec::new(),
        native_ref: Some(native.to_owned()),
    }
}

fn edge_state<'a>(
    state: &FeatureInputTopologyId,
    node: &Node,
    faces: &[HistoricalFaceId],
    native: &str,
    edges: impl Iterator<Item = &'a InputEdge> + Clone,
) -> Result<FeatureInputTopology, CodecError> {
    let faces: DistinctMembers<_> = faces.to_vec().try_into().map_err(CodecError::malformed)?;
    let mut copy = input_state(state, node, native);
    copy.edges = edges
        .clone()
        .map(|edge| edge.id.clone())
        .collect::<Vec<_>>()
        .try_into()
        .map_err(CodecError::malformed)?;
    copy.edge_geometry = edges
        .map(|edge| HistoricalEdgeGeometry {
            edge: edge.id.clone(),
            start: Some(edge.sample.start),
            end: Some(edge.sample.end),
            interior: edge.sample.interior,
            tangent: Some(edge.sample.tangent),
            faces: faces.clone(),
            carrier: None,
            supports: Vec::new(),
        })
        .collect();
    copy.faces = faces;
    Ok(copy)
}
