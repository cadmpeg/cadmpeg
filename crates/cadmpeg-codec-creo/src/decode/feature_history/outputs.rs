// SPDX-License-Identifier: Apache-2.0
//! Feature output bodies, sweep kind, and native parameter maps.

use super::super::uniqueness::exactly_one;
use super::draft::feature_is_sheet_extrusion;
use super::selections::{agreed_feature_geometry_ids, feature_edge_selection};
use crate::container::ContainerScan;
use crate::decode::feature_record::{FeatureRecord, GeneratedEntity, RowParameter, RowValue};
use crate::decode::operation::Edges;
use crate::decode::sketch_transfer::recipe::{
    current_feature_operation, unique_feature_revolution_extent,
};
use crate::feature::schema::SchemaClass;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, EdgeId, ShellId};
use cadmpeg_ir::topology::{Body, BodyKind, Coedge, Face, Loop, Region, Shell};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

pub(in super::super) fn copy_body_id(body: &BodyId) -> Result<BodyId, CodecError> {
    BodyId::mint(body.as_str().to_owned()).map_err(CodecError::malformed)
}

/// The output bodies of features over one state of the scan and the IR, with
/// the lookups that each feature repeats indexed once.
///
/// The part of a feature's outputs that the scan and the IR alone decide is
/// computed once per feature and reused by every later query, so a caller that
/// queries again after admitting more features pays only for the producer
/// joins. The IR must not change while the index is alive.
pub(in super::super) struct FeatureOutputIndex<'a, 's> {
    scan: &'a ContainerScan<'s>,
    ir: &'a CadIr,
    surface_rows: BTreeMap<u32, Vec<u32>>,
    entity_tables: BTreeMap<u32, Vec<&'a crate::feature::entity::FeatureEntityTable>>,
    /// The body of each face whose shell and region are unique, by the face's
    /// surface and in face order.
    surface_bodies: BTreeMap<&'a str, Vec<&'a BodyId>>,
    owners: TopologyOwners<'a>,
    own: RefCell<BTreeMap<u32, Rc<OwnOutputs>>>,
}

/// The outputs of one feature that do not depend on which features are
/// admitted.
struct OwnOutputs {
    /// Evaluated sweep bodies, then the bodies of generated surfaces.
    bodies: Vec<BodyId>,
    edges: EdgeOutputs,
}

enum EdgeOutputs {
    None,
    /// Bodies holding the current edges the feature selects.
    Current(Vec<BodyId>),
    /// The features that generate the edges the feature selects.
    Generated(Vec<u32>),
}

/// The admitted features by identity; `None` marks an identity that two or
/// more features carry.
struct AdmittedFeatures<'f> {
    features: &'f [FeatureRecord],
    positions: &'f BTreeMap<String, Option<usize>>,
}

impl<'a, 's> FeatureOutputIndex<'a, 's> {
    pub(in super::super) fn new(scan: &'a ContainerScan<'s>, ir: &'a CadIr) -> Self {
        let mut surface_rows = BTreeMap::<u32, Vec<u32>>::new();
        for row in &scan.surfaces.rows {
            surface_rows.entry(row.feature_id).or_default().push(row.id);
        }
        let mut entity_tables = BTreeMap::<u32, Vec<_>>::new();
        for table in &scan.features.entity_tables {
            entity_tables
                .entry(table.feature_id)
                .or_default()
                .push(table);
        }
        let owners = TopologyOwners::new(ir);
        let mut surface_bodies = BTreeMap::<&str, Vec<&BodyId>>::new();
        for face in &ir.geometry.faces {
            let Some(region) = owners.region_of_shell(&face.shell) else {
                continue;
            };
            surface_bodies
                .entry(face.surface.as_str())
                .or_default()
                .push(&region.body);
        }
        Self {
            scan,
            ir,
            surface_rows,
            entity_tables,
            surface_bodies,
            owners,
            own: RefCell::new(BTreeMap::new()),
        }
    }

    /// The output bodies of `feature_id` when `features` are admitted.
    #[cfg(test)]
    pub(in super::super) fn output_bodies(
        &self,
        ctx: &DecodeContext<'_>,
        features: &[FeatureRecord],
        feature_id: u32,
    ) -> Result<Vec<BodyId>, CodecError> {
        let mut positions = BTreeMap::new();
        Self::index_features(&mut positions, features, 0);
        let admitted = AdmittedFeatures {
            features,
            positions: &positions,
        };
        HistoryOutputs::new(self, admitted).output_bodies(ctx, feature_id)
    }

    /// Extend the identity index after an append. Duplicates invalidate earlier lookups.
    pub(in super::super) fn index_features(
        positions: &mut BTreeMap<String, Option<usize>>,
        features: &[FeatureRecord],
        start: usize,
    ) -> bool {
        let mut duplicate = false;
        for (at, feature) in features.iter().enumerate().skip(start) {
            positions
                .entry(feature.id.as_str().to_owned())
                .and_modify(|slot| {
                    *slot = None;
                    duplicate = true;
                })
                .or_insert(Some(at));
        }
        duplicate
    }

    /// Recompute only the suffix, resolving producers against the entire history.
    pub(in super::super) fn outputs_of_each_from(
        &self,
        ctx: &DecodeContext<'_>,
        features: &[FeatureRecord],
        positions: &BTreeMap<String, Option<usize>>,
        start: usize,
    ) -> Result<Vec<Option<Vec<BodyId>>>, CodecError> {
        let mut history = HistoryOutputs::new(
            self,
            AdmittedFeatures {
                features,
                positions,
            },
        );
        features[start..]
            .iter()
            .map(|feature| {
                crate::identity::numbered_identity(feature.id.as_str(), "creo:model:feature#")
                    .map(|feature_id| history.output_bodies(ctx, feature_id))
                    .transpose()
            })
            .collect()
    }

    fn own_outputs(&self, feature_id: u32) -> Result<Rc<OwnOutputs>, CodecError> {
        if let Some(own) = self.own.borrow().get(&feature_id) {
            return Ok(Rc::clone(own));
        }
        let (scan, ir) = (self.scan, self.ir);
        let mut bodies = evaluated_sweep_output_bodies(ir, feature_id)?;
        let edges = match feature_edge_selection(scan, ir, feature_id)? {
            Some(Edges::Current { entities, .. }) => {
                EdgeOutputs::Current(self.owners.bodies_containing_edges(&entities)?)
            }
            Some(Edges::Generated { entities, .. }) => EdgeOutputs::Generated(
                entities
                    .iter()
                    .filter_map(|(feature, _)| {
                        feature
                            .as_str()
                            .strip_prefix("creo:model:feature#")
                            .and_then(|value| value.parse::<u32>().ok())
                    })
                    .collect(),
            ),
            _ => EdgeOutputs::None,
        };
        let affected_geometry = agreed_feature_geometry_ids(
            &scan.features.affected_ids,
            &scan.features.replay_affected_ids,
            feature_id,
        );
        let generated_surfaces = self
            .surface_rows
            .get(&feature_id)
            .into_iter()
            .flatten()
            .copied()
            .chain(
                self.entity_tables
                    .get(&feature_id)
                    .into_iter()
                    .flatten()
                    .copied()
                    .flat_map(crate::feature::entity::FeatureEntityTable::surface_ids_iter),
            )
            .chain(affected_geometry.into_iter().flatten().copied());
        for surface_id in generated_surfaces {
            let surface = format!("creo:visibgeom:surface#{surface_id}");
            for body in self
                .surface_bodies
                .get(surface.as_str())
                .into_iter()
                .flatten()
                .copied()
            {
                if !bodies.contains(body) {
                    bodies.push(copy_body_id(body)?);
                }
            }
        }
        let own = Rc::new(OwnOutputs { bodies, edges });
        self.own.borrow_mut().insert(feature_id, Rc::clone(&own));
        Ok(own)
    }
}

fn unique_by_identity<'a, T>(
    items: impl IntoIterator<Item = &'a T>,
    identity: impl Fn(&'a T) -> &'a str,
) -> BTreeMap<&'a str, Option<&'a T>> {
    let mut indexed = BTreeMap::new();
    for item in items {
        match indexed.entry(identity(item)) {
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                entry.insert(None);
            }
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(Some(item));
            }
        }
    }
    indexed
}

/// The features that `feature_id` consumes through its operands.
fn consumed_features(admitted: &AdmittedFeatures<'_>, feature_id: u32) -> Vec<u32> {
    let feature_id_text = format!("creo:model:feature#{feature_id}");
    let Some(&Some(at)) = admitted.positions.get(feature_id_text.as_str()) else {
        return Vec::new();
    };
    admitted.features[at]
        .operation
        .producers()
        .into_iter()
        .filter_map(|producer| {
            producer
                .as_str()
                .strip_prefix("creo:model:feature#")
                .and_then(|value| value.parse::<u32>().ok())
        })
        .collect()
}

/// Output bodies over one set of admitted features. A feature states its own
/// bodies, then the bodies of its producers in producer order, without repeats.
struct HistoryOutputs<'q, 'a, 's> {
    index: &'q FeatureOutputIndex<'a, 's>,
    admitted: AdmittedFeatures<'q>,
    /// Outputs of the queried features that do not reach themselves.
    acyclic: BTreeMap<u32, Vec<BodyId>>,
}

/// The walk from one queried feature. Each feature contributes once: a repeat
/// visit can only repeat bodies that the walk already holds, or closes a cycle.
struct OutputWalk {
    root: u32,
    root_is_cyclic: bool,
    visited: BTreeSet<u32>,
    emitted: BTreeSet<BodyId>,
    outputs: Vec<BodyId>,
}

impl OutputWalk {
    fn emit(&mut self, bodies: &[BodyId]) {
        for body in bodies {
            if self.emitted.insert(body.clone()) {
                self.outputs.push(body.clone());
            }
        }
    }
}

impl<'q, 'a, 's> HistoryOutputs<'q, 'a, 's> {
    fn new(index: &'q FeatureOutputIndex<'a, 's>, admitted: AdmittedFeatures<'q>) -> Self {
        Self {
            index,
            admitted,
            acyclic: BTreeMap::new(),
        }
    }

    fn output_bodies(
        &mut self,
        ctx: &DecodeContext<'_>,
        feature_id: u32,
    ) -> Result<Vec<BodyId>, CodecError> {
        let mut walk = OutputWalk {
            root: feature_id,
            root_is_cyclic: false,
            visited: BTreeSet::new(),
            emitted: BTreeSet::new(),
            outputs: Vec::new(),
        };
        self.visit(ctx, feature_id, &mut walk)?;
        if !walk.root_is_cyclic {
            self.acyclic.insert(feature_id, walk.outputs.clone());
        }
        Ok(walk.outputs)
    }

    fn visit(
        &self,
        ctx: &DecodeContext<'_>,
        feature_id: u32,
        walk: &mut OutputWalk,
    ) -> Result<(), CodecError> {
        let _depth = ctx.enter_nested("creo feature output history")?;
        if !walk.visited.insert(feature_id) {
            walk.root_is_cyclic |= feature_id == walk.root;
            return Ok(());
        }
        if let Some(outputs) = self.acyclic.get(&feature_id) {
            walk.emit(outputs);
            return Ok(());
        }
        let own = self.index.own_outputs(feature_id)?;
        walk.emit(&own.bodies);
        match &own.edges {
            EdgeOutputs::Current(bodies) => walk.emit(bodies),
            EdgeOutputs::Generated(producers) => {
                for &producer in producers {
                    self.visit(ctx, producer, walk)?;
                }
            }
            EdgeOutputs::None => {}
        }
        for producer in consumed_features(&self.admitted, feature_id) {
            self.visit(ctx, producer, walk)?;
        }
        Ok(())
    }
}

/// The topology owners that joins from edges to bodies look up. `None` marks an
/// identity that two or more entities carry.
struct TopologyOwners<'a> {
    coedges_by_edge: BTreeMap<&'a str, Vec<&'a Coedge>>,
    wire_shells_by_edge: BTreeMap<&'a str, Vec<&'a ShellId>>,
    loops: BTreeMap<&'a str, Option<&'a Loop>>,
    faces: BTreeMap<&'a str, Option<&'a Face>>,
    shells: BTreeMap<&'a str, Option<&'a Shell>>,
    regions: BTreeMap<&'a str, Option<&'a Region>>,
    bodies: BTreeMap<&'a str, Option<&'a Body>>,
}

impl<'a> TopologyOwners<'a> {
    fn new(ir: &'a CadIr) -> Self {
        let geometry = &ir.geometry;
        let mut coedges_by_edge = BTreeMap::<_, Vec<_>>::new();
        for coedge in &geometry.coedges {
            coedges_by_edge
                .entry(coedge.edge.as_str())
                .or_default()
                .push(coedge);
        }
        let mut wire_shells_by_edge = BTreeMap::<_, Vec<_>>::new();
        for shell in &geometry.shells {
            for edge in shell.wire_edges() {
                wire_shells_by_edge
                    .entry(edge.as_str())
                    .or_default()
                    .push(&shell.id);
            }
        }
        Self {
            coedges_by_edge,
            wire_shells_by_edge,
            loops: unique_by_identity(&geometry.loops, |lp| lp.id.as_str()),
            faces: unique_by_identity(&geometry.faces, |face| face.id.as_str()),
            shells: unique_by_identity(&geometry.shells, |shell| shell.id.as_str()),
            regions: unique_by_identity(&geometry.regions, |region| region.id.as_str()),
            bodies: unique_by_identity(&geometry.bodies, |body| body.id.as_str()),
        }
    }

    /// The region of `shell` when both identities are unique.
    fn region_of_shell(&self, shell: &ShellId) -> Option<&'a Region> {
        let shell = self.shells.get(shell.as_str()).copied().flatten()?;
        self.regions.get(shell.region.as_str()).copied().flatten()
    }

    fn bodies_containing_edges(&self, edges: &[EdgeId]) -> Result<Vec<BodyId>, CodecError> {
        let mut shell_ids = BTreeSet::new();
        for edge in edges {
            for coedge in self
                .coedges_by_edge
                .get(edge.as_str())
                .into_iter()
                .flatten()
            {
                let face = self
                    .loops
                    .get(coedge.owner_loop.as_str())
                    .copied()
                    .flatten()
                    .and_then(|lp| self.faces.get(lp.face.as_str()).copied().flatten());
                if let Some(face) = face {
                    shell_ids.insert(&face.shell);
                }
            }
            shell_ids.extend(
                self.wire_shells_by_edge
                    .get(edge.as_str())
                    .into_iter()
                    .flatten()
                    .copied(),
            );
        }
        let mut emitted = BTreeSet::new();
        let mut bodies = Vec::new();
        for shell_id in shell_ids {
            let Some(region) = self.region_of_shell(shell_id).filter(|region| {
                self.bodies
                    .get(region.body.as_str())
                    .is_some_and(Option::is_some)
            }) else {
                continue;
            };
            if emitted.insert(&region.body) {
                bodies.push(copy_body_id(&region.body)?);
            }
        }
        Ok(bodies)
    }
}

pub(in super::super) fn evaluated_sweep_output_bodies(
    ir: &CadIr,
    feature_id: u32,
) -> Result<Vec<BodyId>, CodecError> {
    let mut outputs = Vec::new();
    for namespace in [
        &crate::identity::FEATURE_EXTRUSION,
        &crate::identity::FEATURE_REVOLUTION,
    ] {
        let candidate = format!(
            "{}:{}:{}#{feature_id}:body",
            namespace.format(),
            namespace.scope(),
            namespace.kind(),
        );
        if exactly_one(
            ir.geometry
                .bodies
                .iter()
                .filter(|body| body.id.as_str() == candidate),
        )
        .is_some()
        {
            let body = BodyId::mint(candidate).map_err(CodecError::malformed)?;
            outputs.push(body);
        }
    }
    Ok(outputs)
}

pub(in super::super) fn evaluated_sweep_body_kind(
    ir: &CadIr,
    family: &str,
    feature_id: u32,
) -> Option<BodyKind> {
    let prefix = match family {
        "extrusion" => "creo:feature:extrusion#",
        "revolution" => "creo:feature:revolution#",
        _ => return None,
    };
    exactly_one(ir.geometry.bodies.iter().filter(|body| {
        body.id
            .as_str()
            .strip_suffix(":body")
            .is_some_and(|candidate| {
                crate::identity::matches_numbered_identity(candidate, prefix, feature_id)
            })
    }))
    .map(|body| body.kind)
}

pub(in super::super) fn new_sheet_output_surface_id(
    feature_id: u32,
    tables: &[crate::feature::entity::FeatureEntityTable],
    surface_rows: &[crate::surface::SurfaceRow],
) -> Option<u32> {
    let unique_table = |class_id| {
        let mut matches = tables
            .iter()
            .filter(|table| table.feature_id == feature_id && table.table_class_id == class_id);
        let table = matches.next()?;
        matches.next().is_none().then_some(table)
    };
    let [owner] = unique_table(67)?.entries.as_slice() else {
        return None;
    };
    let [output] = unique_table(100)?.entries.as_slice() else {
        return None;
    };
    let generated = unique_table(29)?;
    (owner.source_entity_id() == Some(feature_id)
        && output.entity_id == owner.entity_id
        && generated.contains_surface_id(output.class_id())
        && generated
            .entries
            .iter()
            .any(|entry| entry.entity_id == output.class_id() && entry.class_id() == 200))
    .then_some(())?;
    let mut surfaces = surface_rows
        .iter()
        .filter(|row| row.id == output.class_id() && row.feature_id == feature_id);
    let surface = surfaces.next()?;
    surfaces.next().is_none().then_some(surface.id)
}

pub(in super::super) fn sweep_output_kind(
    scan: &ContainerScan,
    ir: &CadIr,
    family: &str,
    feature_id: u32,
) -> Option<BodyKind> {
    evaluated_sweep_body_kind(ir, family, feature_id).or_else(|| {
        feature_is_sheet_extrusion(scan, feature_id).then_some(())?;
        new_sheet_output_surface_id(
            feature_id,
            &scan.features.entity_tables,
            &scan.surfaces.rows,
        )
        .map(|_| BodyKind::Sheet)
        .or_else(|| {
            current_feature_operation(&scan.features.operations, feature_id)
                .filter(|operation| operation.kind.as_str() == "Surface")
                .map(|_| BodyKind::Sheet)
        })
    })
}

pub(super) fn sweep_solid(output_kind: Option<BodyKind>) -> Option<bool> {
    output_kind.map(|kind| kind == BodyKind::Solid)
}

pub(super) struct CommaList<'a, T>(pub(super) &'a [T]);

impl<T: std::fmt::Display> std::fmt::Display for CommaList<'_, T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (index, value) in self.0.iter().enumerate() {
            if index > 0 {
                formatter.write_str(",")?;
            }
            write!(formatter, "{value}")?;
        }
        Ok(())
    }
}

fn row_value(value: &crate::feature::rows::FeatureFieldValue) -> Option<RowValue> {
    match value {
        crate::feature::rows::FeatureFieldValue::Empty => Some(RowValue::Blank),
        crate::feature::rows::FeatureFieldValue::CompactInt(value) => {
            Some(RowValue::Integer(*value))
        }
        crate::feature::rows::FeatureFieldValue::CompactIntArray(values) => {
            Some(RowValue::Integers(values.clone()))
        }
        crate::feature::rows::FeatureFieldValue::EntityReference {
            entity_id,
            terminated,
        } => Some(RowValue::Entity {
            id: *entity_id,
            terminated: *terminated,
        }),
        crate::feature::rows::FeatureFieldValue::ScalarArray {
            decoded_values: Some(values),
            ..
        } => Some(RowValue::Reals(values.clone())),
        crate::feature::rows::FeatureFieldValue::ScalarArray {
            decoded_values: None,
            ..
        }
        | crate::feature::rows::FeatureFieldValue::Raw(_) => None,
    }
}

fn extent_source(extent: crate::feature::rows::ReplayExtentSource) -> RowValue {
    RowValue::Text(
        match extent {
            crate::feature::rows::ReplayExtentSource::Explicit => "explicit",
            crate::feature::rows::ReplayExtentSource::Inherited => "inherited",
        }
        .to_owned(),
    )
}

/// The values of the rows that name the feature.
pub(in super::super) fn feature_parameters(
    scan: &ContainerScan,
    feature_id: u32,
) -> Vec<RowParameter> {
    let mut parameters = Vec::new();
    let mut add = |name: String, value: RowValue| parameters.push(RowParameter { name, value });
    for field in scan
        .features
        .choice_fields
        .iter()
        .filter(|field| field.feature_id == feature_id)
    {
        let Some(value) = row_value(&field.value) else {
            continue;
        };
        add(
            format!("choice.{}.{}", field.choice_label, field.name),
            value,
        );
    }
    for affected in scan
        .features
        .affected_ids
        .iter()
        .filter(|record| record.feature_id == feature_id)
    {
        let name = match affected.kind {
            crate::feature::rows::AffectedIdKind::Geometry => "affected_geometry_ids",
            crate::feature::rows::AffectedIdKind::Edges => "affected_edge_ids",
            crate::feature::rows::AffectedIdKind::StrongParents => "strong_parent_feature_ids",
            crate::feature::rows::AffectedIdKind::Parents => "parent_feature_ids",
            crate::feature::rows::AffectedIdKind::Contours => "contour_ids",
            crate::feature::rows::AffectedIdKind::Quilts => "affected_quilt_ids",
        };
        add(name.to_owned(), RowValue::Integers(affected.ids.clone()));
    }
    for affected in scan
        .features
        .replay_affected_ids
        .iter()
        .filter(|record| record.feature_id == feature_id)
    {
        add(
            "replay_affected_geometry_ids".to_owned(),
            RowValue::Integers(affected.geometry_ids.clone()),
        );
        add(
            "replay_affected_edge_ids".to_owned(),
            RowValue::Integers(affected.edge_ids.clone()),
        );
        add(
            "replay_geometry_extent".to_owned(),
            extent_source(affected.geometry_extent),
        );
        add(
            "replay_edge_extent".to_owned(),
            extent_source(affected.edge_extent),
        );
    }
    for affected in scan
        .features
        .surface_merge_replay_affected_ids
        .iter()
        .filter(|record| record.feature_id == feature_id)
    {
        for (name, ids) in [
            (
                "surface_merge_replay_affected_geometry_ids",
                &affected.geometry_ids,
            ),
            ("surface_merge_replay_affected_edge_ids", &affected.edge_ids),
            (
                "surface_merge_replay_affected_quilt_ids",
                &affected.quilt_ids,
            ),
        ] {
            add(name.to_owned(), RowValue::Integers(ids.clone()));
        }
        for (name, extent) in [
            (
                "surface_merge_replay_geometry_extent",
                affected.geometry_extent,
            ),
            ("surface_merge_replay_edge_extent", affected.edge_extent),
            ("surface_merge_replay_quilt_extent", affected.quilt_extent),
        ] {
            add(name.to_owned(), extent_source(extent));
        }
    }
    for direction in scan
        .features
        .loop_restore_directions
        .iter()
        .filter(|record| record.feature_id == feature_id)
    {
        let name = match direction.lane {
            crate::feature::rows::LoopRestoreDirectionLane::Primary => "direction",
            crate::feature::rows::LoopRestoreDirectionLane::Secondary => "direction2",
        };
        add(
            format!("loop_restore.{name}"),
            RowValue::Integer(direction.value),
        );
    }
    if unique_feature_revolution_extent(&scan.features.revolution_extents, feature_id).is_some() {
        add("revolution_extent".to_owned(), RowValue::FullTurn);
    }
    for table in scan
        .features
        .entity_tables
        .iter()
        .filter(|table| table.feature_id == feature_id)
    {
        let generated = table
            .entries
            .iter()
            .filter_map(|entry| {
                Some(GeneratedEntity {
                    entity: entry.entity_id,
                    source: entry.source_entity_id()?,
                    class: entry.class_id(),
                })
            })
            .collect::<Vec<_>>();
        if !generated.is_empty() {
            add(
                "generated_entities".to_owned(),
                RowValue::Generated(generated),
            );
        }
    }
    parameters
}

pub(in super::super) fn schema_operation_kind(schema_class: SchemaClass) -> Option<&'static str> {
    match schema_class {
        SchemaClass::Hole => Some("Hole"),
        SchemaClass::Round => Some("Round"),
        SchemaClass::Chamfer => Some("Chamfer"),
        SchemaClass::Cut => Some("Cut"),
        SchemaClass::Protrusion => Some("Protrusion"),
        SchemaClass::DatumPlane => Some("Datum Plane"),
        SchemaClass::Section => Some("Section"),
        SchemaClass::Draft => Some("Draft"),
        SchemaClass::Shell => Some("Shell"),
        SchemaClass::SurfaceMerge => Some("Surface Merge"),
        _ => None,
    }
}

pub(in super::super) fn feature_reference_name<'a>(
    scan: &'a ContainerScan<'_>,
    feature_id: u32,
) -> Option<&'a [u8]> {
    let mut records = scan
        .features
        .reference_names
        .iter()
        .filter(|record| record.feature_id == feature_id);
    let record = records.next()?;
    records
        .all(|candidate| candidate.name_bytes.as_slice() == record.name_bytes.as_slice())
        .then_some(record.name_bytes.as_slice())
}

/// Whether the file stores states of the feature and they agree on no
/// operation.
pub(in super::super) fn has_rejected_state(scan: &ContainerScan, feature_id: u32) -> bool {
    let features = &scan.features;
    features
        .operation_states
        .iter()
        .any(|state| state.feature_id == feature_id)
        && !features
            .operations
            .iter()
            .any(|operation| operation.feature_id == feature_id)
}

pub(in super::super) fn owned_section_feature_id(
    scan: &ContainerScan,
    definition_id: u32,
) -> Option<u32> {
    let definition = exactly_one(
        scan.features
            .definitions
            .iter()
            .filter(|definition| definition.identity.id() == definition_id),
    )?;
    let row = exactly_one(scan.features.rows.iter().filter(|row| {
        row.root_schema_class == Some(SchemaClass::Section)
            && definition.offset >= row.body_offset
            && row
                .body_offset
                .checked_add(row.body.len())
                .is_some_and(|end| definition.offset < end)
    }))?;
    Some(row.feature_id)
}

pub(super) fn section_definition_for_history_feature<'a>(
    scan: &'a ContainerScan<'_>,
    feature_id: u32,
) -> Option<&'a crate::feature::definitions::FeatureDefinition> {
    let row = exactly_one(scan.features.rows.iter().filter(|row| {
        row.feature_id == feature_id && row.root_schema_class == Some(SchemaClass::Section)
    }))?;
    let definition = exactly_one(scan.features.definitions.iter().filter(|definition| {
        definition.offset >= row.body_offset
            && row
                .body_offset
                .checked_add(row.body.len())
                .is_some_and(|end| definition.offset < end)
    }))?;
    Some(definition)
}

#[cfg(test)]
mod tests;
