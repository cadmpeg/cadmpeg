// SPDX-License-Identifier: Apache-2.0
//! The records that datum features take as their inputs, the points that limit
//! an Extrude, and the targets of a Decal, and what each names.

use super::entity_selections::parse_work_point_sketch_point_frame;
use super::face_sources::{indexed_operand_headers, OperandHeaderIndex};
use super::limit_places::LimitPlaces;
use super::recipe_operands::{parse_recipe_operand, ParsedRecipeOperand, RecipeOperandTerminator};
use super::work_constructions::{recipe_envelope_end, resolve_sketch_point_selection};
use crate::container::ContainerScan;
use crate::design::decode::meta::StreamTypesIndex;
use crate::design::decode::record::{recover, DesignRecord};
use crate::design::decode::scopes::point_data::exact_point_data_construction;
use crate::design::decode::scopes::point_direction::indexed_single_input_carrier;
use crate::design::extrude_travel::LimitGroups;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::decal::{DesignDecalImage, DesignRecordHeader};
use cadmpeg_f3d_native::records::dimensions::DesignRecipeReference;
use cadmpeg_f3d_native::records::feature::path_features::pipe::RECIPE_GUID;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::feature::work_axes::{
    DesignWorkAxisCandidate, DesignWorkAxisSource,
};
use cadmpeg_f3d_native::records::feature::work_geometry::joint_origin::DirectJointOriginCarrier;
use cadmpeg_f3d_native::records::feature::work_geometry::POINT_DATA_TYPE_GUID;
use cadmpeg_f3d_native::records::feature::work_geometry::{
    DesignWorkPointInputCarrier, POINT_DIRECTION_TYPE_GUID,
};
use cadmpeg_f3d_native::records::recipes::{ConstructionRecipe, ConstructionRecipeKind};
use cadmpeg_f3d_native::records::sketch_geometry::SketchPoint;
use cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::unknown::part::Cause;
use std::collections::HashMap;

use crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE as MM_PER_CM;

const POINT_ON_VERTEX: [u32; 2] = [1, 10];

mod axis_rule {
    pub(super) const AXIS_OF_REVOLUTION: u32 = 6;
    pub(super) const STRAIGHT_EDGE: u32 = 8;
    pub(super) const TWO_PLANES: u32 = 16;
    pub(super) const NORMAL_AT_POINT: u32 = 18;
    pub(super) const PERPENDICULAR_AT_POINT: u32 = 19;
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum DatumLocus {
    Point(Point3),
    Line(Point3, Vector3),
    Normal(Point3, Vector3),
    Axis(Point3, Vector3),
    /// A face at the point whose outward normal there is the unit vector.
    Facing {
        point: Point3,
        normal: UnitVector3,
        /// No other input can hold the point.
        sole: bool,
    },
    /// The feature stores no geometry of the input.
    Unplaced,
}

/// The persistent Design references of a whole body whose face takes a Decal.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DatumBody {
    pub(crate) design_references: Vec<i64>,
    pub(crate) locus: DatumLocus,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DatumRecipe {
    pub(crate) kind: ConstructionRecipeKind,
    pub(crate) references: Vec<DesignRecipeReference>,
    pub(crate) locus: DatumLocus,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DatumInputName {
    Unread,
    SketchPoint(String),
    Recipe(DatumRecipe),
    Body(DatumBody),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DatumInputPick {
    pub(crate) scope: usize,
    pub(crate) record_index: u32,
    pub(crate) name: DatumInputName,
}

#[derive(Clone, Copy)]
pub(crate) struct DatumInputRecords<'a> {
    pub(crate) headers: &'a [DesignRecordHeader],
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) recipes: &'a [ConstructionRecipe],
    pub(crate) sketch_points: &'a [SketchPoint],
    pub(crate) types: &'a [cadmpeg_f3d_native::records::entity_header::SegmentType],
    pub(crate) decals: &'a [DesignDecalImage],
    pub(crate) bodies: &'a [DesignBodyRecipeOperand],
}

/// The records of Decal targets by the stream and the scope that hold them.
struct DecalRecords<'a> {
    images: HashMap<(&'a str, u32), Vec<&'a DesignDecalImage>>,
    bodies: HashMap<(&'a str, u32, u32), &'a DesignBodyRecipeOperand>,
}

impl<'a> DecalRecords<'a> {
    fn new(inputs: DatumInputRecords<'a>) -> Self {
        let mut images = HashMap::<_, Vec<_>>::new();
        for image in inputs.decals {
            if let Some(stream) = native_stream(&image.id) {
                images
                    .entry((stream, image.scope_record_index()))
                    .or_default()
                    .push(image);
            }
        }
        let mut bodies = HashMap::new();
        for body in inputs.bodies {
            if let Some(stream) = native_stream(&body.id) {
                bodies
                    .entry((stream, body.scope_record_index, body.record_index()))
                    .or_insert(body);
            }
        }
        Self { images, bodies }
    }
}

impl<'a> DatumInputRecords<'a> {
    fn reader<'c>(
        self,
        ctx: &'a DecodeContext<'c>,
        (stream, entry): (&'a str, &'a str),
        (bytes, records): (&'a [u8], &'a IndexedRecordOffsets),
        headers: &'a OperandHeaderIndex<'a>,
        types_index: &StreamTypesIndex<'a>,
    ) -> Reader<'a, 'c> {
        Reader {
            ctx,
            bytes,
            records,
            stream,
            types: types_index.by_entity(entry),
            headers,
            inputs: self,
            entry_name: entry,
            losses: std::cell::RefCell::default(),
        }
    }
}

pub(crate) fn read(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    scopes: &[DesignParameterScope],
    inputs: DatumInputRecords<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<DatumInputPick>, CodecError> {
    let headers = indexed_operand_headers(inputs.headers);
    let stream_types = std::cell::OnceCell::new();
    let mut groups = HashMap::<_, Vec<_>>::new();
    for group in inputs.groups {
        if let Some(stream) = native_stream(&group.id) {
            groups
                .entry((stream, group.scope_record_index))
                .or_default()
                .push(group);
        }
    }
    let decals = DecalRecords::new(inputs);
    let mut picks = Vec::new();
    for (position, scope) in scopes.iter().enumerate() {
        if !matches!(
            scope.kind(),
            DesignFeatureKind::WorkAxis
                | DesignFeatureKind::WorkPoint
                | DesignFeatureKind::JointOrigin
                | DesignFeatureKind::CoordinateSystem
                | DesignFeatureKind::Decal
        ) && scope.extrude_prologue().is_none()
        {
            continue;
        }
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let groups = groups
            .get(&(stream, scope.record_index))
            .map_or(&[][..], Vec::as_slice);
        let limits = limit_records(scope, groups);
        if scope.extrude_prologue().is_some() && limits.is_empty() {
            continue;
        }
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let records = scan.design_record_offsets(&entry.name)?;
        let bytes = scan.entry_bytes(&entry.name)?;
        let reader = inputs.reader(
            ctx,
            (stream, &entry.name),
            (bytes, &records),
            &headers,
            stream_types.get_or_init(|| StreamTypesIndex::new(inputs.types)),
        );
        let names = if scope.extrude_prologue().is_some() {
            reader.limits(&limits)?
        } else if matches!(scope.kind(), DesignFeatureKind::Decal) {
            reader.decal(scope, groups, &decals)?
        } else {
            reader.scope(scope)?
        };
        losses.append(&mut reader.losses.take());
        for (record_index, name) in names {
            picks.push(DatumInputPick {
                scope: position,
                record_index,
                name,
            });
        }
    }
    Ok(picks)
}

/// The names of the vertex recipe that the member of each group of `limits`
/// holds, by group.
pub(crate) fn limit_vertices(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    limits: &HashMap<String, LimitPlaces>,
    inputs: DatumInputRecords<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<HashMap<String, Vec<DesignRecipeReference>>, CodecError> {
    let headers = indexed_operand_headers(inputs.headers);
    let stream_types = std::cell::OnceCell::new();
    let mut vertices = HashMap::new();
    for group in inputs.groups {
        let (Some(stream), [member], true) = (
            native_stream(&group.id),
            group.members(),
            limits.contains_key(&group.id),
        ) else {
            continue;
        };
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let records = scan.design_record_offsets(&entry.name)?;
        let bytes = scan.entry_bytes(&entry.name)?;
        let reader = inputs.reader(
            ctx,
            (stream, &entry.name),
            (bytes, &records),
            &headers,
            stream_types.get_or_init(|| StreamTypesIndex::new(inputs.types)),
        );
        if !reader.registered(member.value, RECIPE_GUID) {
            continue;
        }
        let recipe = reader.vertex_recipe(member.value)?;
        losses.append(&mut reader.losses.take());
        if let Some(recipe) = recipe {
            vertices.insert(group.id.clone(), recipe.references);
        }
    }
    Ok(vertices)
}

/// The members of the start and termination groups of `scope` that select in the
/// occurrence of the Extrude: a group with two locators can select in another.
fn limit_records(
    scope: &DesignParameterScope,
    groups: &[&DesignConstructionOperandGroup],
) -> Vec<u32> {
    let Some(prologue) = scope.extrude_prologue() else {
        return Vec::new();
    };
    let limits = LimitGroups::read(scope, prologue, groups.iter().copied());
    limits
        .start
        .iter()
        .chain(&limits.ends)
        .filter(|group| group.frame.auxiliary_records.len() != 2)
        .filter_map(|group| match group.members() {
            [member] => Some(member.value),
            _ => None,
        })
        .collect()
}

struct Reader<'a, 'c> {
    ctx: &'a DecodeContext<'c>,
    bytes: &'a [u8],
    records: &'a IndexedRecordOffsets,
    stream: &'a str,
    types: crate::design::decode::meta::StreamTypes<'a>,
    headers: &'a OperandHeaderIndex<'a>,
    inputs: DatumInputRecords<'a>,
    entry_name: &'a str,
    losses: std::cell::RefCell<Vec<LossNote>>,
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

    fn decal(
        &self,
        scope: &DesignParameterScope,
        groups: &[&DesignConstructionOperandGroup],
        decals: &DecalRecords<'_>,
    ) -> Result<Vec<(u32, DatumInputName)>, CodecError> {
        let images = decals.images.get(&(self.stream, scope.record_index));
        let Some([image]) = images.map(Vec::as_slice) else {
            return Ok(Vec::new());
        };
        let Some((placement, normal)) = image.placement.as_ref().and_then(|placement| {
            let normal = UnitVector3::normalized(Vector3::from(placement.normal))?;
            Some((placement, normal))
        }) else {
            return Ok(Vec::new());
        };
        let Some(group) = groups
            .iter()
            .find(|group| group.record_index == image.target_group_record_index)
        else {
            return Ok(Vec::new());
        };
        let [x, y, z] = placement.origin.map(|value| value * MM_PER_CM);
        let locus = DatumLocus::Facing {
            point: Point3::new(x, y, z),
            normal,
            sole: group.members().len() == 1,
        };
        group
            .members()
            .iter()
            .map(|member| {
                let key = (self.stream, scope.record_index, member.value);
                let body = decals.bodies.get(&key).copied();
                Ok((member.value, self.decal_target(body, member.value, locus)?))
            })
            .collect()
    }

    fn decal_target(
        &self,
        body: Option<&DesignBodyRecipeOperand>,
        record: u32,
        locus: DatumLocus,
    ) -> Result<DatumInputName, CodecError> {
        if let Some(body) = body {
            return Ok(DatumInputName::Body(DatumBody {
                design_references: body
                    .references()
                    .iter()
                    .filter_map(|reference| i64::try_from(reference.design_reference).ok())
                    .collect(),
                locus,
            }));
        }
        let Some(header) = self
            .headers
            .get(&(self.stream, record))
            .filter(|_| self.registered(record, RECIPE_GUID))
        else {
            return Ok(DatumInputName::Unread);
        };
        Ok(self
            .recipe(header, locus)?
            .map_or(DatumInputName::Unread, DatumInputName::Recipe))
    }

    fn limits(&self, records: &[u32]) -> Result<Vec<(u32, DatumInputName)>, CodecError> {
        let mut names = Vec::new();
        for &record in records {
            let name = if self.registered(record, RECIPE_GUID) {
                self.vertex_recipe(record)?
                    .map_or(DatumInputName::Unread, DatumInputName::Recipe)
            } else {
                self.selection(record, DatumLocus::Unplaced)?
            };
            if name != DatumInputName::Unread {
                names.push((record, name));
            }
        }
        Ok(names)
    }

    fn vertex_recipe(&self, record: u32) -> Result<Option<DatumRecipe>, CodecError> {
        let Some(header) = self.headers.get(&(self.stream, record)) else {
            return Ok(None);
        };
        let Some(limit) = recipe_envelope_end(self.bytes, self.records, header) else {
            return Ok(None);
        };
        let kind = ConstructionRecipeKind::Vertex;
        let parsed = parse_recipe_operand(
            self.bytes,
            self.records,
            self.stream,
            header,
            self.inputs.recipes,
            (
                kind,
                RecipeOperandTerminator::NextIndexedAfterRecipe { limit },
            ),
        );
        Ok(self.kept(header, parsed)?.map(|parsed| DatumRecipe {
            kind,
            references: parsed.recipe_references,
            locus: DatumLocus::Unplaced,
        }))
    }

    /// The recipe that was read, with a loss for one that was refused.
    fn kept(
        &self,
        header: &DesignRecordHeader,
        parsed: Option<Result<ParsedRecipeOperand, CodecError>>,
    ) -> Result<Option<ParsedRecipeOperand>, CodecError> {
        let Some(parsed) = parsed else {
            return Ok(None);
        };
        let record = DesignRecord::entity(self.entry_name, header.record_index);
        recover(
            parsed,
            &mut self.losses.borrow_mut(),
            Cause::Unreadable,
            usize::try_from(header.byte_offset)
                .ok()
                .map_or(record, |offset| record.at(offset)),
            format_args!(
                "Datum input record {} in {}",
                header.record_index, self.entry_name
            ),
        )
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
        let Some((carrier, _, target)) = indexed_single_input_carrier(
            self.ctx,
            self.bytes,
            self.records,
            &self.types,
            record,
            |guid, _| guid.eq_ignore_ascii_case(POINT_DIRECTION_TYPE_GUID),
        )?
        else {
            return Ok(DatumInputName::Unread);
        };
        match (target, carrier.position, carrier.direction) {
            (target, Some(position), Some(direction)) if target != 0 => {
                self.selection(target, DatumLocus::Axis(point(position), vector(direction)))
            }
            _ => Ok(DatumInputName::Unread),
        }
    }

    fn selection(&self, record: u32, locus: DatumLocus) -> Result<DatumInputName, CodecError> {
        let Some(header) = self.headers.get(&(self.stream, record)) else {
            return Ok(DatumInputName::Unread);
        };
        if self.registered(record, RECIPE_GUID) {
            return Ok(self
                .recipe(header, locus)?
                .map_or(DatumInputName::Unread, DatumInputName::Recipe));
        }
        let Some(frame) =
            parse_work_point_sketch_point_frame(self.bytes, record, header.byte_offset)
        else {
            return Ok(DatumInputName::Unread);
        };
        Ok(resolve_sketch_point_selection(
            frame,
            header,
            record,
            self.stream,
            self.inputs.sketch_points,
        )?
        .map_or(DatumInputName::Unread, |selection| {
            DatumInputName::SketchPoint(selection.point_native_id.clone())
        }))
    }

    fn recipe(
        &self,
        header: &DesignRecordHeader,
        locus: DatumLocus,
    ) -> Result<Option<DatumRecipe>, CodecError> {
        let Some(limit) = recipe_envelope_end(self.bytes, self.records, header) else {
            return Ok(None);
        };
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
                self.inputs.recipes,
                (
                    kind,
                    RecipeOperandTerminator::NextIndexedAfterRecipe { limit },
                ),
            )
            .map(|parsed| (kind, parsed))
        });
        let Some((kind, parsed)) = read.next() else {
            return Ok(None);
        };
        if read.next().is_some() {
            return Ok(None);
        }
        Ok(self.kept(header, Some(parsed))?.map(|parsed| DatumRecipe {
            kind,
            references: parsed.recipe_references,
            locus,
        }))
    }

    fn registered(&self, record: u32, type_guid: &str) -> bool {
        self.types
            .get(u64::from(record))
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
