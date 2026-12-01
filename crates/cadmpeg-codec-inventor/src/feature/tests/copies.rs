// SPDX-License-Identifier: Apache-2.0
//! Feature reads beside the arena copies of them.

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::features::evaluation::{FeatureInputTopology, FeatureResultTopology};
use cadmpeg_ir::features::parameters::DesignParameter;
use cadmpeg_ir::features::{Feature, FeatureId};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::report::loss::LossNote;

use crate::arenas::{self, Extras, Sources};
use crate::feature::node::{Node, Nodes};
use crate::feature::operation::{Operation, Operations};
use crate::feature::result::FeatureResult;
use crate::feature::{
    FeatureInventory, FeatureProjection, PmDcFeature, PmDcFeatureLabel, PmDcPatternFeature,
    ProjectedSketches, ProjectionIndex,
};
use crate::record_identity::RecordIdentity;
use crate::test_support::records;

pub(crate) type Copied = (Feature, FeatureResultTopology);

/// The copy of a feature record that no family reads.
pub(crate) fn native_feature(
    _: &DecodeContext<'_>,
    identity: &RecordIdentity,
    label: Option<&PmDcFeatureLabel>,
    record: String,
) -> Result<Feature, CodecError> {
    let node = Node::feature(identity, record, 0, label)?;
    arenas::feature(&node, None, &Sources::default(), None)
}

fn copy_operation(
    identity: &RecordIdentity,
    record: String,
    label: Option<&PmDcFeatureLabel>,
    operation: Option<&Operation>,
    sources: &Sources<'_>,
) -> Result<Feature, CodecError> {
    let node = Node::feature(identity, record, 0, label)?;
    let mut extras = Extras::default();
    if let Some(operation) = operation {
        extras.name_planes(&BTreeMap::from([(node.record.clone(), operation.clone())]));
    }
    let extra = extras.of(&node.record);
    arenas::feature(&node, operation, sources, Some(extra))
}

/// The copies of one read of the feature record `source`.
fn copy(
    index: &ProjectionIndex<'_>,
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    read: Option<Result<FeatureResult, CodecError>>,
) -> Option<Result<Copied, CodecError>> {
    read.map(|read| {
        let read = read?;
        Ok((
            copy_feature(index, source, label)?,
            arenas::result_topology(&read)?,
        ))
    })
}

fn copy_feature(
    index: &ProjectionIndex<'_>,
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
) -> Result<Feature, CodecError> {
    let mut sources = Sources {
        properties: index.properties.clone(),
        ..Sources::default()
    };
    sources.features.insert(source.id(), Some(source));
    copy_operation(
        &source.identity,
        source.id(),
        Some(label),
        index.operations.borrow().get(&source.id()),
        &sources,
    )
}

macro_rules! families {
    ($($name:ident = $read:path, ($($extra:ident: $kind:ty),*), $label:tt;)*) => {$(
        pub(crate) fn $name(
            ctx: &DecodeContext<'_>,
            source: &PmDcFeature,
            label: &PmDcFeatureLabel,
            index: &ProjectionIndex<'_>,
            $($extra: $kind,)*
        ) -> Option<Result<Copied, CodecError>> {
            let read = families!(@read $read, $label, ctx, source, label, index $(, $extra)*);
            copy(index, source, label, read)
        }
    )*};
    (@read $read:path, (label), $ctx:ident, $source:ident, $label:ident, $index:ident $(, $extra:ident)*) => {
        $read($ctx, $source, $label, $index $(, $extra)*)
    };
    (@read $read:path, (), $ctx:ident, $source:ident, $label:ident, $index:ident $(, $extra:ident)*) => {
        $read($ctx, $source, $index $(, $extra)*)
    };
}

families! {
    project_fillet = crate::feature::project_fillet, (), (label);
    project_chamfer = crate::feature::project_chamfer, (), ();
    project_shell = crate::feature::project_shell, (), ();
    project_hole = crate::feature::project_hole, (), (label);
    project_thicken = crate::feature::project_thicken, (inventory: &FeatureInventory), ();
    project_revolve = crate::feature::project_revolve, (losses: &mut Vec<LossNote>), (label);
    project_extrusion = crate::feature::project_extrusion, (), (label);
    extrusion = crate::feature::extrusion::project, (losses: &mut Vec<LossNote>), (label);
    surface_extrusion = crate::feature::extrusion::project_surface, (losses: &mut Vec<LossNote>), (label);
    combine = crate::feature::combine::project, (), ();
    stitch = crate::feature::stitch::project, (), ();
    motion = crate::feature::motion::project, (), (label);
    split = crate::feature::split::project, (history: &crate::feature::history::History, losses: &mut Vec<LossNote>), ();
}

pub(crate) fn project_thread(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
) -> Option<Result<Feature, CodecError>> {
    crate::feature::project_thread(ctx, source, label, index).map(|read| {
        read?;
        copy_feature(index, source, label)
    })
}

pub(crate) fn pattern(
    ctx: &DecodeContext<'_>,
    source: &PmDcPatternFeature,
    label: Option<&PmDcFeatureLabel>,
    index: &ProjectionIndex<'_>,
    operands: &crate::feature::pattern::Operands,
    history: &crate::feature::history::History,
) -> Option<Result<Copied, CodecError>> {
    crate::feature::pattern::project(ctx, source, index, operands, history).map(|read| {
        let read = read?;
        Ok((
            copy_operation(
                &source.identity,
                source.id(),
                label,
                index.operations.borrow().get(&source.id()),
                &Sources::default(),
            )?,
            arenas::result_topology(&read)?,
        ))
    })
}

pub(crate) fn mirror(
    index: &crate::feature::mirror::MirrorIndex<'_>,
    ctx: &DecodeContext<'_>,
    source: &PmDcPatternFeature,
    label: &PmDcFeatureLabel,
    seed: impl FnMut(u32) -> Option<FeatureId>,
    refused: impl FnMut(crate::feature::mirror::Refusal),
) -> Option<Result<Copied, CodecError>> {
    let mut stated = None;
    let read = index.project(ctx, source, label, seed, refused, |operation| {
        stated = Some(operation);
    })?;
    Some(read.and_then(|read| {
        Ok((
            copy_operation(
                &source.identity,
                source.id(),
                Some(label),
                stated.as_ref(),
                &Sources::default(),
            )?,
            arenas::result_topology(&read)?,
        ))
    }))
}

/// A feature read beside its arena copies.
pub(crate) struct Projected {
    pub(crate) read: FeatureProjection,
    pub(crate) features: Vec<Feature>,
    pub(crate) result_topologies: Vec<FeatureResultTopology>,
    pub(crate) input_topologies: Vec<FeatureInputTopology>,
}

impl std::ops::Deref for Projected {
    type Target = FeatureProjection;

    fn deref(&self) -> &FeatureProjection {
        &self.read
    }
}

pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    inventory: &FeatureInventory,
    design: &crate::design::DesignInventory,
    sketch: &crate::sketch::SketchInventory,
    parameters: &[DesignParameter],
    sketches: &ProjectedSketches<'_>,
) -> Result<Projected, CodecError> {
    let parameters = records::read_parameters(parameters);
    let read = crate::feature::project(ctx, inventory, design, sketch, &parameters, sketches)?;
    let nodes = Nodes {
        nodes: &read.nodes,
        operations: &read.operations,
    };
    let features = arenas::features(
        nodes,
        &Sources::new(inventory, sketches.sketches),
        &read.extras,
    )?;
    let input_topologies = arenas::input_topologies(nodes)?;
    let result_topologies = read
        .results
        .iter()
        .map(arenas::result_topology)
        .collect::<Result<_, _>>()?;
    Ok(Projected {
        read,
        features,
        result_topologies,
        input_topologies,
    })
}

fn key_of(id: &str) -> cadmpeg_ir::ids::IdentityKey {
    let (_, key) = id.split_once('#').expect("key");
    cadmpeg_ir::ids::IdentityKey::try_new(key).expect("key")
}

/// The reads that the result topologies copy.
pub(crate) fn results(copies: &[FeatureResultTopology]) -> Vec<FeatureResult> {
    copies
        .iter()
        .map(|copy| FeatureResult {
            key: key_of(copy.id.as_str()),
            output_of: copy.output_of.clone(),
            bodies: copy.bodies().to_vec(),
            edges: copy.edges().to_vec(),
            native_ref: copy.native_ref.clone().unwrap_or_default(),
        })
        .collect()
}

/// Copies the operations that differ from `before` to their features.
pub(crate) fn copy_changed(
    features: &mut [Feature],
    before: &Operations,
    operations: &Operations,
) -> Result<(), CodecError> {
    for feature in features {
        let record = feature
            .native_ref
            .clone()
            .unwrap_or_else(|| feature.id.to_string());
        let old = before.get(&record).map(Operation::definition).transpose()?;
        let new = operations
            .get(&record)
            .map(Operation::definition)
            .transpose()?;
        if let Some(new) = new.filter(|new| old.as_ref() != Some(new)) {
            feature.evaluation.set_definition(new);
        }
    }
    Ok(())
}

/// Runs `join` on the records of `features`, and copies what it joins.
pub(crate) fn join_inputs(
    features: &mut [Feature],
    operations: &mut Operations,
    join: impl FnOnce(&[Node], &mut Operations) -> Result<(), CodecError>,
) -> Result<Vec<FeatureInputTopology>, CodecError> {
    let before = operations.clone();
    let nodes = records::nodes(features);
    join(&nodes, operations)?;
    copy_changed(features, &before, operations)?;
    arenas::input_topologies(Nodes {
        nodes: &nodes,
        operations,
    })
}

/// Runs `body_selection::project` on the records of `ir`, and copies what it
/// resolves.
pub(crate) fn resolve_bodies(
    ir: &mut CadIr,
    bodies: &std::collections::HashMap<String, BodyId>,
    inventory: &FeatureInventory,
    operations: &mut Operations,
) {
    let nodes = records::nodes(&ir.model.features);
    let results = results(&ir.model.feature_result_topologies);
    crate::feature::body_selection::project(
        &mut ir.geometry,
        &nodes,
        &results,
        bodies,
        inventory,
        operations,
    );
    copy_changed(&mut ir.model.features, &BTreeMap::new(), operations).expect("definitions");
    for feature in &mut ir.model.features {
        if let Some(outputs) =
            crate::feature::body_selection::outputs(&feature.id, &results, bodies)
        {
            feature.evaluation.set_outputs(outputs);
        }
    }
}

/// Copies the operations, results and extras that a read adds to `ir`.
pub(crate) fn copy_added(
    ir: &mut CadIr,
    operations: &Operations,
    results: &[FeatureResult],
    mut extras: Extras,
) {
    let nodes = records::nodes(&ir.model.features);
    for (feature, node) in ir.model.features.iter_mut().zip(&nodes) {
        let Some(operation) = operations.get(&node.record) else {
            continue;
        };
        let extra = extras.of(&node.record);
        let copy = arenas::feature(node, Some(operation), &Sources::default(), Some(extra))
            .expect("feature copy");
        feature.source_tag = copy.source_tag;
        feature.source_properties.extend(extra.properties.clone());
        feature
            .evaluation
            .set_definition(copy.evaluation.definition().clone());
    }
    ir.model.feature_result_topologies.extend(
        results
            .iter()
            .map(|result| arenas::result_topology(result).expect("result copy")),
    );
}

/// Runs `base::project` on the records of `ir`, and copies what it reads.
pub(crate) fn project_base(
    ctx: &DecodeContext<'_>,
    inputs: &crate::feature::base::Inputs<'_>,
    operations: &mut Operations,
    ir: &mut CadIr,
) -> Result<crate::feature::base::Projection, CodecError> {
    let nodes = records::nodes(&ir.model.features);
    let mut extras = Extras::default();
    let inputs = crate::feature::base::Inputs {
        bodies: &ir.geometry.bodies,
        nodes: &nodes,
        ..*inputs
    };
    let projection = crate::feature::base::project(ctx, &inputs, operations, &mut extras)?;
    copy_added(ir, operations, &projection.results, extras);
    Ok(projection)
}
