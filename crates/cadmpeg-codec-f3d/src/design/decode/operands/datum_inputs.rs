// SPDX-License-Identifier: Apache-2.0
//! The records that datum features take as their inputs, and what each names.

use super::entity_selections::parse_work_point_sketch_point_frame;
use super::recipe_operands::{parse_recipe_operand, RecipeOperandTerminator};
use super::work_constructions::{recipe_envelope_end, resolve_sketch_point_selection};
use crate::container::ContainerScan;
use crate::design::decode::meta::stream_types_by_entity;
use crate::design::decode::scopes::point_data::{
    exact_point_data_construction, POINT_DATA_TYPE_GUID,
};
use crate::design::decode::scopes::point_direction::{
    point_direction_carrier_at, PointDirectionBoundary,
};
use crate::ids::native_stream;
use crate::metastream::IndexedRecordOffsets;
use crate::records::decal::DesignRecordHeader;
use crate::records::dimensions::DesignRecipeReference;
use crate::records::feature::path_features::pipe::RECIPE_GUID;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::feature::work_axes::{DesignWorkAxisCandidate, DesignWorkAxisSource};
use crate::records::feature::work_geometry::joint_origin::DirectJointOriginCarrier;
use crate::records::feature::work_geometry::{
    DesignWorkPointInputCarrier, POINT_DIRECTION_TYPE_GUID,
};
use crate::records::recipes::{ConstructionRecipe, ConstructionRecipeKind};
use crate::records::sketch_geometry::SketchPoint;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use std::collections::HashMap;

const MM_PER_CM: f64 = 10.0;

/// The `refType` values of a point-data record whose one input is a vertex or
/// a sketch point.
const POINT_ON_VERTEX: [u32; 2] = [1, 10];

/// The `refType` values of a `WorkAxis` carrier.
mod axis_rule {
    pub(super) const AXIS_OF_REVOLUTION: u32 = 6;
    pub(super) const STRAIGHT_EDGE: u32 = 8;
    pub(super) const TWO_PLANES: u32 = 16;
    pub(super) const NORMAL_AT_POINT: u32 = 18;
    pub(super) const PERPENDICULAR_AT_POINT: u32 = 19;
}

/// Where the stored geometry of a datum puts an entity that an input selects.
/// Points are in model millimetres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum DatumLocus {
    /// A vertex at the point, a circle about it, or a straight edge or a plane
    /// face that holds it.
    Point(Point3),
    /// A straight edge on the line, a plane face that holds it, or a face of
    /// revolution about it.
    Line(Point3, Vector3),
    /// A plane face through the point and normal to the direction.
    Normal(Point3, Vector3),
    /// What agrees with a line or with a normal.
    Axis(Point3, Vector3),
}

/// The topology recipe of one datum input.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DatumRecipe {
    pub(crate) kind: ConstructionRecipeKind,
    pub(crate) references: Vec<DesignRecipeReference>,
    pub(crate) locus: DatumLocus,
}

/// What the stored records of one datum input name.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DatumInputName {
    Unread,
    /// The native id of a sketch point.
    SketchPoint(String),
    Recipe(DatumRecipe),
}

/// One record that the datum scope at `scope` takes as its input.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DatumInputPick {
    pub(crate) scope: usize,
    pub(crate) record_index: u32,
    pub(crate) name: DatumInputName,
}

/// The decoded records that the inputs of a datum name.
#[derive(Clone, Copy)]
pub(crate) struct DatumInputRecords<'a> {
    pub(crate) headers: &'a [DesignRecordHeader],
    pub(crate) recipes: &'a [ConstructionRecipe],
    pub(crate) sketch_points: &'a [SketchPoint],
    pub(crate) types: &'a [crate::records::entity_header::SegmentType],
}

/// What each input of the `WorkAxis`, `WorkPoint`, `JointOrigin` and
/// `CoordinateSystem` scopes names.
pub(crate) fn read(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    scopes: &[DesignParameterScope],
    inputs: DatumInputRecords<'_>,
) -> Result<Vec<DatumInputPick>, CodecError> {
    let mut headers = HashMap::new();
    for header in inputs.headers {
        if let Some(stream) = native_stream(&header.id) {
            headers.insert((stream, header.record_index), header);
        }
    }
    let mut picks = Vec::new();
    for (position, scope) in scopes.iter().enumerate() {
        if !matches!(
            scope.kind(),
            DesignFeatureKind::WorkAxis
                | DesignFeatureKind::WorkPoint
                | DesignFeatureKind::JointOrigin
                | DesignFeatureKind::CoordinateSystem
        ) {
            continue;
        }
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let records = scan.design_record_offsets(&entry.name)?;
        let reader = Reader {
            ctx,
            bytes: scan.entry_bytes(&entry.name)?,
            records: &records,
            stream,
            types: stream_types_by_entity(inputs.types, &entry.name),
            headers: &headers,
            recipes: inputs.recipes,
            sketch_points: inputs.sketch_points,
        };
        for (record_index, name) in reader.scope(scope)? {
            picks.push(DatumInputPick {
                scope: position,
                record_index,
                name,
            });
        }
    }
    Ok(picks)
}

struct Reader<'a, 'c> {
    ctx: &'a DecodeContext<'c>,
    bytes: &'a [u8],
    records: &'a IndexedRecordOffsets,
    stream: &'a str,
    types: crate::design::decode::meta::StreamTypes<'a>,
    headers: &'a HashMap<(&'a str, u32), &'a DesignRecordHeader>,
    recipes: &'a [ConstructionRecipe],
    sketch_points: &'a [SketchPoint],
}

impl Reader<'_, '_> {
    fn scope(
        &self,
        scope: &DesignParameterScope,
    ) -> Result<Vec<(u32, DatumInputName)>, CodecError> {
        match scope.kind() {
            DesignFeatureKind::WorkAxis => match scope.work_axis_construction() {
                Some(construction) => match construction.candidates.as_slice() {
                    [candidate] => self.axis(candidate),
                    _ => Ok(Vec::new()),
                },
                None => Ok(Vec::new()),
            },
            DesignFeatureKind::WorkPoint => {
                let Some(construction) = scope.work_point_construction() else {
                    return Ok(Vec::new());
                };
                let locus = DatumLocus::Point(point(construction.position));
                construction
                    .rule
                    .inputs()
                    .iter()
                    .filter(|input| {
                        matches!(
                            input.carrier(),
                            None | Some(DesignWorkPointInputCarrier::EdgeRecipe { .. })
                        )
                    })
                    .map(|input| {
                        let record = input.record_index();
                        Ok((record, self.selection(record, locus)?))
                    })
                    .collect()
            }
            _ => DirectJointOriginCarrier::input_records(scope, self.bytes)
                .unwrap_or_default()
                .into_iter()
                .map(|record| Ok((record, self.frame_input(record)?)))
                .collect(),
        }
    }

    fn axis(
        &self,
        candidate: &DesignWorkAxisCandidate,
    ) -> Result<Vec<(u32, DatumInputName)>, CodecError> {
        let (reference_type, run) = match &candidate.source {
            Some(DesignWorkAxisSource::PointDirection {
                reference_type,
                inputs,
                ..
            }) => (reference_type.value().copied(), inputs),
            Some(DesignWorkAxisSource::TwoPoint { inputs, .. }) => (None, inputs),
            _ => return Ok(Vec::new()),
        };
        let line = || {
            let origin = {
                let [x, y, z] = candidate
                    .origin
                    .each_ref()
                    .map(|field| field.value().copied());
                point([x?, y?, z?])
            };
            let direction = {
                let [x, y, z] = candidate
                    .displacement
                    .each_ref()
                    .map(|field| field.value().copied());
                vector([x?, y?, z?])
            };
            Some((origin, direction))
        };
        let mut names = Vec::new();
        for (ordinal, reference) in run.references.iter().enumerate() {
            let Some(record) = reference
                .local()
                .and_then(|(target, _)| u32::try_from(target).ok())
            else {
                continue;
            };
            let name = if self.registered(record, POINT_DATA_TYPE_GUID) {
                self.vertex_point(record)?
            } else {
                let locus = line().and_then(|(origin, direction)| match reference_type? {
                    axis_rule::AXIS_OF_REVOLUTION
                    | axis_rule::STRAIGHT_EDGE
                    | axis_rule::TWO_PLANES => Some(DatumLocus::Line(origin, direction)),
                    axis_rule::NORMAL_AT_POINT if ordinal > 0 => Some(DatumLocus::Point(origin)),
                    axis_rule::NORMAL_AT_POINT | axis_rule::PERPENDICULAR_AT_POINT => {
                        Some(DatumLocus::Normal(origin, direction))
                    }
                    _ => None,
                });
                match locus {
                    Some(locus) => self.selection(record, locus)?,
                    None => DatumInputName::Unread,
                }
            };
            names.push((record, name));
        }
        Ok(names)
    }

    /// What the point-data record `record` names, where its rule puts it on
    /// one vertex or sketch point.
    fn vertex_point(&self, record: u32) -> Result<DatumInputName, CodecError> {
        let Some(construction) = exact_point_data_construction(
            self.bytes,
            self.records,
            std::iter::once(&record),
            &self.types,
        )
        .filter(|construction| POINT_ON_VERTEX.contains(&construction.rule.reference_type())) else {
            return Ok(DatumInputName::Unread);
        };
        match construction.rule.inputs() {
            [input] => self.selection(
                input.record_index(),
                DatumLocus::Point(point(construction.position)),
            ),
            _ => Ok(DatumInputName::Unread),
        }
    }

    /// What an input of a coordinate frame names: the one input of a
    /// point-data record or of a point-and-direction carrier.
    fn frame_input(&self, record: u32) -> Result<DatumInputName, CodecError> {
        if self.registered(record, POINT_DATA_TYPE_GUID) {
            let construction = exact_point_data_construction(
                self.bytes,
                self.records,
                std::iter::once(&record),
                &self.types,
            );
            return match construction
                .as_ref()
                .map(|construction| (construction.rule.inputs(), construction.position))
            {
                Some(([input], position)) => {
                    self.selection(input.record_index(), DatumLocus::Point(point(position)))
                }
                _ => Ok(DatumInputName::Unread),
            };
        }
        let version = self
            .types
            .get(&u64::from(record))
            .filter(|(guid, _)| guid.eq_ignore_ascii_case(POINT_DIRECTION_TYPE_GUID))
            .map(|(_, version)| *version);
        let mut frames = self.records.frames(record);
        let (Some(version), Some((start, end)), None) = (version, frames.next(), frames.next())
        else {
            return Ok(DatumInputName::Unread);
        };
        let Some(carrier) = point_direction_carrier_at(
            self.ctx,
            self.bytes,
            start,
            PointDirectionBoundary::Indexed(end),
            record,
            version,
        )?
        .filter(|carrier| carrier.inputs_complete) else {
            return Ok(DatumInputName::Unread);
        };
        let inputs = carrier.local_inputs().collect::<Vec<_>>();
        match (inputs.as_slice(), carrier.position, carrier.direction) {
            ([input], Some(position), Some(direction)) => self.selection(
                input.value,
                DatumLocus::Axis(point(position), vector(direction)),
            ),
            _ => Ok(DatumInputName::Unread),
        }
    }

    /// What the selection record `record` names: the sketch point of a direct
    /// selection or the topology recipe of a recipe selection.
    fn selection(&self, record: u32, locus: DatumLocus) -> Result<DatumInputName, CodecError> {
        let Some(header) = self.headers.get(&(self.stream, record)) else {
            return Ok(DatumInputName::Unread);
        };
        if self.registered(record, RECIPE_GUID) {
            return Ok(self
                .recipe(header, locus)
                .map_or(DatumInputName::Unread, DatumInputName::Recipe));
        }
        let Some(frame) =
            parse_work_point_sketch_point_frame(self.bytes, record, header.byte_offset)
        else {
            return Ok(DatumInputName::Unread);
        };
        Ok(
            resolve_sketch_point_selection(frame, header, record, self.stream, self.sketch_points)?
                .map_or(DatumInputName::Unread, |selection| {
                    DatumInputName::SketchPoint(selection.point_native_id.clone())
                }),
        )
    }

    fn recipe(&self, header: &DesignRecordHeader, locus: DatumLocus) -> Option<DatumRecipe> {
        let limit = recipe_envelope_end(self.bytes, self.records, header)?;
        let mut read = [
            ConstructionRecipeKind::Face,
            ConstructionRecipeKind::BoundedFace,
            ConstructionRecipeKind::Edge,
            ConstructionRecipeKind::Vertex,
        ]
        .into_iter()
        .filter_map(|kind| {
            parse_recipe_operand(
                self.bytes,
                self.records,
                self.stream,
                header,
                self.recipes,
                (
                    kind,
                    RecipeOperandTerminator::NextIndexedAfterRecipe { limit },
                ),
            )
            .map(|parsed| DatumRecipe {
                kind,
                references: parsed.recipe_references,
                locus,
            })
        });
        let recipe = read.next()?;
        read.next().is_none().then_some(recipe)
    }

    fn registered(&self, record: u32, type_guid: &str) -> bool {
        self.types
            .get(&u64::from(record))
            .is_some_and(|(guid, _)| guid.eq_ignore_ascii_case(type_guid))
    }
}

fn point(centimetres: [FiniteReal; 3]) -> Point3 {
    let [x, y, z] = centimetres.map(|value| value.get() * MM_PER_CM);
    Point3::new(x, y, z)
}

fn vector(components: [FiniteReal; 3]) -> Vector3 {
    let [x, y, z] = components.map(FiniteReal::get);
    Vector3::new(x, y, z)
}

#[cfg(test)]
mod tests;
