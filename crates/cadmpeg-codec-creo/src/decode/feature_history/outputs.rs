// SPDX-License-Identifier: Apache-2.0
//! Feature output bodies, sweep kind, and native parameter maps.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::dependencies::agreed_feature_record_ids;
use super::draft::feature_is_sheet_extrusion;
use super::selections::{affected_geometry, feature_edge_selection};
use crate::container::ContainerScan;
use crate::decode::feature_record::{FeatureRecord, GeneratedEntity, RowParameter, RowValue};
use crate::decode::operation::Edges;
use crate::decode::sketch_transfer::recipe::{
    current_feature_operation, unique_feature_revolution_extent,
};
use crate::feature::schema::SchemaClass;
use crate::uniqueness::all_equal;
use cadmpeg_core::decode::exactly_one;
use cadmpeg_core::text::write_separated;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, EdgeId};
use cadmpeg_ir::topology::owners::EntityOwners;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

pub(in super::super) struct FeatureOutputIndex<'a, 's> {
    scan: &'a ContainerScan<'s>,
    ir: &'a CadIr,
    surface_rows: BTreeMap<u32, Vec<u32>>,
    entity_tables: BTreeMap<u32, Vec<&'a crate::feature::entity::FeatureEntityTable>>,
    surface_bodies: BTreeMap<&'a str, Vec<&'a str>>,
    owners: EntityOwners<'a>,
    own: RefCell<BTreeMap<u32, Rc<OwnOutputs>>>,
}

struct OwnOutputs {
    bodies: Vec<BodyId>,
    edges: EdgeOutputs,
}

enum EdgeOutputs {
    None,
    Current(Vec<BodyId>),
    Generated(Vec<u32>),
}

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
        let owners = EntityOwners::strict(&ir.geometry);
        let mut surface_bodies = BTreeMap::<&str, Vec<&str>>::new();
        for face in &ir.geometry.faces {
            surface_bodies
                .entry(face.surface.as_str())
                .or_default()
                .extend(owners.of_face(face.id.as_str()));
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

    #[cfg(test)]
    pub(in super::super) fn output_bodies(
        &self,
        features: &[FeatureRecord],
        feature_id: u32,
    ) -> Result<Vec<BodyId>, CodecError> {
        let mut positions = BTreeMap::new();
        Self::index_features(&mut positions, features, 0);
        let admitted = AdmittedFeatures {
            features,
            positions: &positions,
        };
        HistoryOutputs::new(self, admitted).output_bodies(feature_id)
    }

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

    pub(in super::super) fn outputs_of_each_from(
        &self,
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
                    .map(|feature_id| history.output_bodies(feature_id))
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
        let edges = match feature_edge_selection(
            scan,
            ir,
            feature_id,
            crate::decode::sketch_transfer::recipe::FeatureSchemaClasses::new(scan).get(feature_id),
        )? {
            Some(Edges::Current { entities, .. }) => {
                EdgeOutputs::Current(bodies_containing_edges(&self.owners, &entities)?)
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
        let affected_geometry = affected_geometry(
            &scan.features.affected_ids,
            &scan.features.replay_affected_ids,
            feature_id,
        )
        .map(|(ids, _)| ids);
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
                if !bodies.iter().any(|held| held.as_str() == body) {
                    bodies.push(BodyId::mint(body.to_owned()).map_err(CodecError::malformed)?);
                }
            }
        }
        let own = Rc::new(OwnOutputs { bodies, edges });
        self.own.borrow_mut().insert(feature_id, Rc::clone(&own));
        Ok(own)
    }
}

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

struct HistoryOutputs<'q, 'a, 's> {
    index: &'q FeatureOutputIndex<'a, 's>,
    admitted: AdmittedFeatures<'q>,
    acyclic: BTreeMap<u32, Vec<BodyId>>,
}

#[derive(Default)]
struct DistinctBodies {
    stated: BTreeSet<BodyId>,
    bodies: Vec<BodyId>,
}

impl DistinctBodies {
    fn extend(&mut self, bodies: &[BodyId]) {
        for body in bodies {
            if self.stated.insert(body.clone()) {
                self.bodies.push(body.clone());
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

    fn output_bodies(&mut self, feature_id: u32) -> Result<Vec<BodyId>, CodecError> {
        let mut outputs = DistinctBodies::default();
        let mut reaches_itself = false;
        let mut visited = BTreeSet::new();
        let mut pending = vec![feature_id];
        while let Some(id) = pending.pop() {
            if !visited.insert(id) {
                reaches_itself |= id == feature_id;
                continue;
            }
            if let Some(bodies) = self.acyclic.get(&id) {
                outputs.extend(bodies);
                continue;
            }
            let own = self.index.own_outputs(id)?;
            outputs.extend(&own.bodies);
            let mut producers = Vec::new();
            match &own.edges {
                EdgeOutputs::Current(bodies) => outputs.extend(bodies),
                EdgeOutputs::Generated(generators) => producers.extend(generators),
                EdgeOutputs::None => {}
            }
            producers.extend(consumed_features(&self.admitted, id));
            pending.extend(producers.into_iter().rev());
        }
        if !reaches_itself {
            self.acyclic.insert(feature_id, outputs.bodies.clone());
        }
        Ok(outputs.bodies)
    }
}

fn bodies_containing_edges(
    owners: &EntityOwners<'_>,
    edges: &[EdgeId],
) -> Result<Vec<BodyId>, CodecError> {
    let bodies: BTreeSet<_> = (edges.iter())
        .flat_map(|edge| owners.of_edge(edge.as_str()))
        .collect();
    let mint = |body: &str| BodyId::mint(body.to_owned()).map_err(CodecError::malformed);
    bodies.into_iter().map(mint).collect()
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
) -> Option<cadmpeg_ir::design::options::BodyForm> {
    let prefix = match family {
        "extrusion" => "creo:feature:extrusion#",
        "revolution" => "creo:feature:revolution#",
        _ => return None,
    };
    cadmpeg_ir::design::options::BodyForm::of_kinds(
        ir.geometry
            .bodies
            .iter()
            .filter(|body| {
                body.id
                    .as_str()
                    .strip_suffix(":body")
                    .is_some_and(|candidate| {
                        crate::identity::matches_numbered_identity(candidate, prefix, feature_id)
                    })
            })
            .map(|body| body.kind),
    )
}

pub(in super::super) fn new_sheet_output_surface_id(
    feature_id: u32,
    tables: &[crate::feature::entity::FeatureEntityTable],
    surface_rows: &[crate::surface::SurfaceRow],
) -> Option<u32> {
    let unique_table = |class_id| {
        let matches = tables
            .iter()
            .filter(|table| table.feature_id == feature_id && table.table_class_id == class_id);
        cadmpeg_core::decode::exactly_one(matches)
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
    let surfaces = surface_rows
        .iter()
        .filter(|row| row.id == output.class_id() && row.feature_id == feature_id);
    cadmpeg_core::decode::exactly_one(surfaces).map(|surface| surface.id)
}

pub(in super::super) fn sweep_output_kind(
    scan: &ContainerScan,
    ir: &CadIr,
    family: &str,
    feature_id: u32,
) -> Option<cadmpeg_ir::design::options::BodyForm> {
    evaluated_sweep_body_kind(ir, family, feature_id).or_else(|| {
        feature_is_sheet_extrusion(scan, feature_id).then_some(())?;
        new_sheet_output_surface_id(
            feature_id,
            &scan.features.entity_tables,
            &scan.surfaces.rows,
        )
        .map(|_| cadmpeg_ir::design::options::BodyForm::Sheet)
        .or_else(|| {
            current_feature_operation(&scan.features.operations, feature_id)
                .filter(|operation| operation.kind.as_str() == "Surface")
                .map(|_| cadmpeg_ir::design::options::BodyForm::Sheet)
        })
    })
}

#[cfg(test)]
mod evaluated_kind_tests {
    use super::evaluated_sweep_body_kind;
    use cadmpeg_ir::design::options::BodyForm;
    use cadmpeg_ir::ids::BodyId;
    use cadmpeg_ir::topology::{Body, BodyKind};
    use cadmpeg_ir::CadIr;

    fn body(id: &str, kind: BodyKind) -> Body {
        Body::new(BodyId::mint(id).unwrap(), kind)
    }

    #[test]
    fn evaluated_sweep_body_kind_accepts_multiple_solids_and_rejects_mixed() {
        let mut ir = CadIr::empty();
        ir.geometry
            .bodies
            .push(body("creo:feature:extrusion#7:body", BodyKind::Solid));
        ir.geometry
            .bodies
            .push(body("creo:feature:extrusion#7:body", BodyKind::Solid));
        assert_eq!(
            evaluated_sweep_body_kind(&ir, "extrusion", 7),
            Some(BodyForm::Solid)
        );
        ir.geometry.bodies[1].kind = BodyKind::Sheet;
        assert_eq!(evaluated_sweep_body_kind(&ir, "extrusion", 7), None);
        ir.geometry.bodies.truncate(1);
        ir.geometry.bodies[0].kind = BodyKind::Wire;
        assert_eq!(evaluated_sweep_body_kind(&ir, "extrusion", 7), None);
    }
}

pub(super) struct CommaList<'a, T>(pub(super) &'a [T]);

impl<T: std::fmt::Display> std::fmt::Display for CommaList<'_, T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write_separated(formatter, self.0, ",", |formatter, value| {
            write!(formatter, "{value}")
        })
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

fn feature_reference_name<'a>(scan: &'a ContainerScan<'_>, feature_id: u32) -> Option<&'a [u8]> {
    agreed_feature_record_ids(
        &scan.features.reference_names,
        feature_id,
        |record| record.feature_id,
        |record| record.name_bytes.as_slice(),
    )
}

/// The name that labels the step of a feature.
pub(in super::super) fn feature_display_name(
    scan: &ContainerScan,
    feature_id: u32,
) -> Option<String> {
    feature_reference_name(scan, feature_id).map(|name| String::from_utf8_lossy(name).into_owned())
}

/// The reference name that can choose the operation of a feature.
pub(in super::super) fn operation_reference_name<'a>(
    scan: &'a ContainerScan<'_>,
    feature_id: u32,
) -> Option<&'a [u8]> {
    all_equal(
        scan.features
            .reference_names
            .iter()
            .filter(|record| record.feature_id == feature_id && record.selects_operation())
            .map(|record| record.name_bytes.as_slice()),
    )
}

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
