// SPDX-License-Identifier: Apache-2.0
//! Source-scoped inline geometric tolerances and datum systems.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::num::NonZeroU32;

use cadmpeg_core::decode::{index_from_u32, u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::AnnotationStorage;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::PmiId;
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::pmi::modifiers::{DatumModifier, ToleranceModifier};
use cadmpeg_ir::pmi::zones::ToleranceZone;
use cadmpeg_ir::pmi::{
    DatumReference, GeometricToleranceKind, PmiAnnotation, PmiDefinition, PmiMagnitude,
    PmiQuantity, PmiTarget, PmiValue, Presentation, PresentationForm,
};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::topology::Unstated;

use super::source::{entry, same_entity_frame};
use crate::native::entity_record::{CatiaEntityRecord, CatiaEntityRecordBody};
use crate::native::named_records::NamedRecords;
use crate::native::paired_records::pair_in_graph;
use crate::native::{CatiaCatalog, CatiaNative, CatiaObjectGraph, CatiaObjectRecord};
use crate::object_graph::ModelingGraphScope;
use crate::wire::source_frame::{compact, framed, identity};
use crate::wire::tokens::read_catalog_entry;
use cadmpeg_ir::{AnnotationBuilder, Exactness};

pub(crate) mod aspect;
mod control_frame;
mod lengths;

use aspect::{SelectedTargets, Targets};
use control_frame::{Conditions, ControlFrame, ControlFrames, Row, Statement};

const OPERATION: &str = "transfer inline CATIA geometric tolerances";
// resource-cap: MAX_INLINE_VALUES = 4
const MAX_INLINE_VALUES: usize = 79;
const PROVENANCE_STREAM: &str = "catia:outer-pmi";
const PROVENANCE_TAG: &str = "source-closed-inline-PMI";
const TOLERANCE_ROLE: &str = "geometric-tolerance";
/// The most annotations of one source tolerance beside its datums: two
/// tolerances, two datum systems, and the texts above and below the frame.
const TOLERANCE_ANNOTATIONS: usize = 6;

fn add_to(dst: &mut usize, delta: usize, label: &'static str) -> Result<(), CodecError> {
    *dst = dst
        .checked_add(delta)
        .ok_or_else(|| CodecError::malformed(label))?;
    Ok(())
}

fn sub_from(dst: &mut usize, delta: usize, label: &'static str) -> Result<(), CodecError> {
    *dst = dst
        .checked_sub(delta)
        .ok_or_else(|| CodecError::malformed(label))?;
    Ok(())
}

#[derive(Default, Clone, Copy)]
pub(crate) struct Transfer {
    pub(crate) annotations: usize,
    pub(crate) main_tolerances: usize,
    pub(crate) secondary_tolerances: usize,
    pub(crate) unresolved_bindings: usize,
    pub(crate) unresolved_target_bindings: usize,
    pub(crate) unresolved_datum_systems: usize,
    pub(crate) unresolved_composite_links: usize,
    pub(crate) unresolved_semantics: usize,
    pub(crate) unresolved_field_keys: usize,
    pub(crate) unresolved_identity_collisions: usize,
    pub(crate) unresolved_candidates: usize,
    pub(crate) unresolved_secondaries: usize,
    pub(crate) unresolved_magnitudes: usize,
}

#[derive(Clone, Copy)]
enum ReferenceSlot<'a> {
    Null,
    Opaque(&'a [u8]),
    Entity(u32),
}

impl ReferenceSlot<'_> {
    fn entity(self) -> Option<u32> {
        match self {
            Self::Null | Self::Opaque(_) => None,
            Self::Entity(id) => Some(id),
        }
    }
}

enum Admission {
    New,
    Existing,
    Collision,
}

fn inline(entity: &CatiaEntityRecord) -> Option<View<'_>> {
    match &entity.body {
        CatiaEntityRecordBody::Inline(bytes) => Some(View::over_retained(bytes)),
        CatiaEntityRecordBody::Nested { .. } => None,
    }
}

fn inline_type<'a>(entity: &CatiaEntityRecord, catalog: &'a CatiaCatalog) -> Option<&'a str> {
    let mut view = inline(entity)?;
    if view.u8()? != 3 {
        return None;
    }
    entry(catalog, read_catalog_entry(&mut view)?)?;
    let name = entry(catalog, read_catalog_entry(&mut view)?)?;
    (view.u8()? == 0xea && view.u32_le()? == entity.entity_id).then_some(name)
}

#[derive(Clone, Copy)]
struct Group<'a> {
    view: View<'a>,
    count: usize,
}

fn group<'a>(view: &mut View<'a>) -> Option<Group<'a>> {
    let count = u32::from(view.u8()?.checked_sub(0x81)?);
    if index_from_u32(count) > MAX_INLINE_VALUES {
        return None;
    }
    let count = view.counted(u64::from(count), 1)?.get();
    let start = view.position();
    for _ in 0..count {
        match view.unread().first()? {
            0xfe => view.skip(1)?,
            0xe5 => {
                view.skip(1)?;
                let length = index_from_u32(view.u32_le()?);
                view.skip(length)?;
                if view.u8()? != 0x81 {
                    return None;
                }
            }
            _ => {
                identity(view)?;
            }
        }
    }
    Some(Group {
        view: view.child(start, view.position())?,
        count,
    })
}

impl<'a> Group<'a> {
    fn reference(self, index: usize) -> Option<ReferenceSlot<'a>> {
        if index >= self.count {
            return None;
        }
        let mut view = self.view;
        for at in 0..=index {
            let value = if view.unread().first()? == &0xfe {
                view.skip(1)?;
                ReferenceSlot::Null
            } else if view.unread().first()? == &0xe5 {
                view.skip(1)?;
                let size = index_from_u32(view.u32_le()?);
                let payload = view.take(size)?;
                if view.u8()? != 0x81 {
                    return None;
                }
                ReferenceSlot::Opaque(payload)
            } else {
                ReferenceSlot::Entity(identity(&mut view)?)
            };
            if at == index {
                return Some(value);
            }
        }
        None
    }

    fn single(self) -> Option<u32> {
        if self.count != 1 {
            return None;
        }
        self.reference(0)?.entity()
    }
}

#[derive(Clone, Copy)]
struct Field<'a> {
    schema: [u32; 2],
    schemas: [[u32; 2]; MAX_INLINE_VALUES],
    schema_count: usize,
    schema_position: usize,
    references: Group<'a>,
    parameters: Group<'a>,
}

fn field<'a>(body: &'a [u8], catalog: &CatiaCatalog, names: [&str; 2]) -> Option<Field<'a>> {
    let mut view = View::over_retained(body);
    match view.u8()? {
        0 => {}
        0x10 => {
            identity(&mut view)?;
        }
        _ => return None,
    }
    let expected_fields = identity(&mut view)?;
    if index_from_u32(expected_fields) > MAX_INLINE_VALUES {
        return None;
    }
    let mut schemas = [[0; 2]; MAX_INLINE_VALUES];
    let mut selected = None;
    let mut fields_read = 0_u32;
    while !view.is_empty() {
        let schema = [
            read_catalog_entry(&mut view)?,
            read_catalog_entry(&mut view)?,
        ];
        *schemas.get_mut(index_from_u32(fields_read))? = schema;
        let fields = [entry(catalog, schema[0])?, entry(catalog, schema[1])?];
        let references = group(&mut view)?;
        let parameters = group(&mut view)?;
        let roles = view.u8()?;
        fields_read = fields_read.checked_add(1)?;
        let populated = if references.count > 0 { 2_u8 } else { 0_u8 }
            | if parameters.count > 0 { 4_u8 } else { 0_u8 };
        if !matches!(roles, 0 | 2 | 4 | 6) || populated & roles != populated {
            return None;
        }
        if fields == names
            && selected
                .replace((
                    schema,
                    references,
                    parameters,
                    index_from_u32(fields_read.checked_sub(1)?),
                ))
                .is_some()
        {
            return None;
        }
    }
    if fields_read != expected_fields {
        return None;
    }
    let (schema, references, parameters, schema_position) = selected?;
    Some(Field {
        schema,
        schemas,
        schema_count: index_from_u32(fields_read),
        schema_position,
        references,
        parameters,
    })
}

#[derive(Clone, Copy)]
struct Scalars {
    values: [u32; MAX_INLINE_VALUES],
    count: usize,
    key: Option<u32>,
}

fn scalar_declaration(entity: &CatiaEntityRecord, selected: &Field<'_>) -> Option<Scalars> {
    let body = inline(entity)?;
    let mut header = body;
    if header.u8()? != 3 {
        return None;
    }
    read_catalog_entry(&mut header)?;
    read_catalog_entry(&mut header)?;
    if header.u8()? != 0xea || header.u32_le()? != entity.entity_id {
        return None;
    }
    let mut at = header.position();
    let mut result = None;
    while at < body.end() {
        let mut opaque = body.child(at, body.end())?;
        if opaque.u8()? == 0x8e && matches!(opaque.u8(), Some(0xe8..=0xef)) {
            let code = *body
                .child(at.checked_add(1)?, body.end())?
                .unread()
                .first()?;
            if opaque.u8()? == 0x84 {
                at = at
                    .checked_add(3)?
                    .checked_add(usize::from(code.checked_sub(0xe7)?))?;
                if at > body.end() {
                    return None;
                }
                continue;
            }
        }
        let mut candidate = body.child(at, body.end())?;
        let found = (|| {
            if [
                read_catalog_entry(&mut candidate)?,
                read_catalog_entry(&mut candidate)?,
            ] != selected.schema
            {
                return None;
            }
            let count = usize::from(candidate.u8()?.checked_sub(0x81)?);
            if count > MAX_INLINE_VALUES {
                return None;
            }
            candidate.counted(u64_from_index(count), 1)?;
            let mut values = [0; MAX_INLINE_VALUES];
            for value in values.iter_mut().take(count) {
                *value = identity(&mut candidate)?;
            }
            if candidate.array::<2>()? != [0x81, 0x81] {
                return None;
            }
            let attributes = usize::from(candidate.u8()?.checked_sub(0x81)?);
            if attributes > MAX_INLINE_VALUES {
                return None;
            }
            candidate.counted(u64_from_index(attributes), 1)?;
            for _ in 0..attributes {
                identity(&mut candidate)?;
            }
            if candidate.array::<2>()? != [0x81, 0x81]
                || !matches!(candidate.u8()?, 2 | 0x12)
                || candidate.array::<4>()? != [0xd5, 0, 0x82, 0x82]
            {
                return None;
            }
            let key = match candidate.u8()? {
                0x81 => None,
                0x80 => Some(candidate.u32_le()?),
                _ => return None,
            };
            let next_schema = selected.schema_position.checked_add(1)?;
            if next_schema < selected.schema_count {
                if [
                    read_catalog_entry(&mut candidate)?,
                    read_catalog_entry(&mut candidate)?,
                ] != *selected.schemas.get(next_schema)?
                {
                    return None;
                }
            } else if !candidate.is_empty() {
                return None;
            }
            Some(Scalars { values, count, key })
        })();
        if let Some(found) = found {
            if result.replace(found).is_some() {
                return None;
            }
        }
        let mut token = body.child(at, body.end())?;
        let mut pair = token;
        let known_pair = (|| {
            let pair_indices = [
                read_catalog_entry(&mut pair)?,
                read_catalog_entry(&mut pair)?,
            ];
            selected.schemas[..selected.schema_count]
                .contains(&pair_indices)
                .then_some(pair.position().checked_sub(at)?)
        })();
        let width = if let Some(width) = known_pair {
            width
        } else {
            match token.u8()? {
                0x32 | 0x80 => 5,
                0xe6 => 9,
                0xe5 => index_from_u32(token.u32_le()?).checked_add(5)?,
                0xfe if token.unread().first() == Some(&0xf6) => 18,
                0xd1..=0xe4 => 2,
                _ => 1,
            }
        };
        at = at.checked_add(width)?;
        if at > body.end() {
            return None;
        }
    }
    result
}

struct Graph<'a, 's> {
    root: &'a CatiaObjectGraph,
    catalog: &'a CatiaCatalog,
    entities: Vec<&'a CatiaEntityRecord>,
    source: View<'s>,
    targets: &'a SelectedTargets,
}

impl<'a> Graph<'a, '_> {
    fn record(&self, id: u32) -> Option<(&'a CatiaEntityRecord, &'a CatiaObjectRecord)> {
        let (entity, object) = pair_in_graph(self.root, &self.entities, id)?;
        same_entity_frame(self.source, entity)?;
        let frame = framed(self.source, object.byte_offset, object.byte_len, 9)?;
        if let Some(body) = &object.inline_body {
            if frame.unread() != body {
                return None;
            }
        }
        Some((entity, object))
    }

    fn selected(&self, id: u32, names: [&str; 2]) -> Option<Field<'a>> {
        let (_, object) = self.record(id)?;
        field(object.inline_body.as_deref()?, self.catalog, names)
    }

    /// The targets of the shape aspects of `entity`, and the number of the
    /// members of its roster that select no shape aspect.
    fn targets(
        &self,
        ctx: &DecodeContext<'_>,
        entity: &CatiaEntityRecord,
    ) -> Result<(Targets, usize), CodecError> {
        let mut targets = Targets::default();
        let Some(field) = self
            .selected(entity.entity_id, ["TTRSBloc", "CATTPSTTRSData"])
            .filter(|field| field.parameters.count == 0 && field.references.count > 0)
        else {
            return Ok((targets, 1));
        };
        let mut unresolved = 0_usize;
        for at in 0..field.references.count {
            let aspect = field
                .references
                .reference(at)
                .and_then(ReferenceSlot::entity);
            match aspect
                .and_then(|id| self.record(id))
                .filter(|(target, _)| inline_type(target, self.catalog) == Some(aspect::ASPECT))
            {
                Some((target, _)) => self.aspect(ctx, target, &mut targets)?,
                None => add_to(
                    &mut unresolved,
                    1,
                    "PMI unresolved target roster count overflow",
                )?,
            }
        }
        Ok((targets, unresolved))
    }

    fn parameter(&self, id: u32, owner: u32, role: &str) -> Option<&'a CatiaEntityRecord> {
        let (entity, object) = self.record(id)?;
        let CatiaEntityRecordBody::Nested {
            definition_prefix,
            definition_suffix,
            ..
        } = &entity.body
        else {
            return None;
        };
        if entity.lead != 2 {
            return None;
        }
        let mut definition = View::over_retained(definition_prefix);
        if !matches!(
            definition.array::<2>()?,
            [0x00 | 0x10, 0x00 | 0x04 | 0x08 | 0x0c] | [1, 4] | [8, 8]
        ) {
            return None;
        }
        let kind = entry(self.catalog, read_catalog_entry(&mut definition)?)?;
        let expected = if role == "Label" || role.ends_with("TabValue") {
            "String"
        } else {
            "LENGTH"
        };
        if kind != expected
            || entry(self.catalog, read_catalog_entry(&mut definition)?)? != role
            || !definition.is_empty()
        {
            return None;
        }
        let mut frame = framed(self.source, object.byte_offset, object.byte_len, 9)?;
        if frame.array::<2>()? != [0x14, 1] {
            return None;
        }
        let class = compact(&mut frame)?;
        if identity(&mut frame)? != owner
            || frame.array::<2>()? != [0x7c, 0x0a]
            || frame.u32_le()? != 7
            || frame.u8()? != 0xfe
            || !frame.is_empty()
        {
            return None;
        }
        let suffix = View::over_retained(definition_suffix);
        let mut classes = 0_usize;
        for offset in suffix.end().checked_sub(6)?..suffix.end() {
            let mut tail = suffix.child(offset, suffix.end())?;
            if tail.u8()? == 3 && compact(&mut tail) == Some(class) && tail.is_empty() {
                classes = classes.checked_add(1)?;
            }
        }
        (classes == 1).then_some(entity)
    }

    fn magnitude(
        &self,
        id: u32,
        owner: u32,
        role: &str,
    ) -> Option<(Option<PmiMagnitude>, Exactness)> {
        let entity = self.parameter(id, owner, role)?;
        let CatiaEntityRecordBody::Nested {
            definition_prefix,
            record_suffix,
            ..
        } = &entity.body
        else {
            return None;
        };
        let mut definition = View::over_retained(definition_prefix);
        definition.skip(2)?;
        let kind = read_catalog_entry(&mut definition)?;
        if entry(self.catalog, kind)? != "LENGTH" {
            return None;
        }
        let mut suffix = View::over_retained(record_suffix);
        for _ in 0..3 {
            compact(&mut suffix)?;
        }
        if read_catalog_entry(&mut suffix)? != kind {
            return None;
        }
        let value = (|| {
            let (value, exactness) = match suffix.u8()? {
                0xe6 => (suffix.f64_le()?, Exactness::ByteExact),
                0xe7 => (1.0, Exactness::Derived),
                0xe8 => (0.0, Exactness::Derived),
                _ => return None,
            };
            if !matches!(suffix.unread(), [0x81, 0x92 | 0x93 | 0x9a | 0x9b | 0xdb]) {
                return None;
            }
            let magnitude = PmiMagnitude::new(PmiValue::new(value, PmiQuantity::Length)?)?;
            Some((magnitude, exactness))
        })();
        Some(
            value.map_or((None, Exactness::Derived), |(magnitude, exactness)| {
                (Some(magnitude), exactness)
            }),
        )
    }

    fn tabulation(&self, id: u32, owner: u32, role: &str) -> Option<()> {
        let entity = self.parameter(id, owner, role)?;
        let CatiaEntityRecordBody::Nested {
            definition_prefix,
            value_payload,
            record_suffix,
            ..
        } = &entity.body
        else {
            return None;
        };
        if value_payload != &[0xfe] {
            return None;
        }
        let mut definition = View::over_retained(definition_prefix);
        definition.skip(2)?;
        let kind = read_catalog_entry(&mut definition)?;
        let mut suffix = View::over_retained(record_suffix);
        for _ in 0..3 {
            compact(&mut suffix)?;
        }
        if read_catalog_entry(&mut suffix)? != kind {
            return None;
        }
        match suffix.unread().first()? {
            0x37 => suffix.skip(1)?,
            0x32 => {
                entry(self.catalog, read_catalog_entry(&mut suffix)?)?;
            }
            _ => return None,
        }
        matches!(suffix.unread(), [0x81, 0x92 | 0x93 | 0x9a | 0x9b | 0xdb]).then_some(())
    }

    fn parameter_key(&self, id: u32, expected: Option<u32>) -> Option<()> {
        let Some(expected) = expected else {
            return Some(());
        };
        let (entity, _) = self.record(id)?;
        let (_, key) = entity.definition_class_and_key()?;
        (key == expected).then_some(())
    }

    fn members_key(&self, groups: &[Group<'_>], expected: Option<u32>) -> bool {
        let Some(expected) = expected else {
            return true;
        };
        let mut carriers = [None; 2];
        for group in groups {
            for at in 0..group.count {
                let Some(id) = group.reference(at).and_then(ReferenceSlot::entity) else {
                    continue;
                };
                let Some((entity, _)) = self.record(id) else {
                    return false;
                };
                let matches = match &entity.body {
                    CatiaEntityRecordBody::Inline(_) => (|| {
                        let mut body = inline(entity)?;
                        if body.u8()? != 3 {
                            return None;
                        }
                        entry(self.catalog, read_catalog_entry(&mut body)?)?;
                        entry(self.catalog, read_catalog_entry(&mut body)?)?;
                        (body.u8()? == 0xea
                            && body.u32_le()? == id
                            && body.array::<2>()? == [0x81, 0x80]
                            && body.u32_le()? == expected)
                            .then_some(())
                    })(),
                    CatiaEntityRecordBody::Nested { .. } => self.parameter_key(id, Some(expected)),
                };
                if matches.is_some() && carriers[0] != Some(id) {
                    if carriers[0].is_none() {
                        carriers[0] = Some(id);
                    } else {
                        carriers[1] = Some(id);
                    }
                }
            }
        }
        matches!(carriers, [Some(_), None])
    }

    fn label(&self, id: u32, owner: u32) -> Option<&'a str> {
        let entity = self.parameter(id, owner, "Label")?;
        let CatiaEntityRecordBody::Nested {
            definition_prefix,
            record_suffix,
            ..
        } = &entity.body
        else {
            return None;
        };
        let mut definition = View::over_retained(definition_prefix);
        definition.skip(2)?;
        let kind = read_catalog_entry(&mut definition)?;
        if entry(self.catalog, kind)? != "String" {
            return None;
        }
        let mut suffix = View::over_retained(record_suffix);
        if suffix.array::<3>()? != [0x84, 0x93, 0x82] || read_catalog_entry(&mut suffix)? != kind {
            return None;
        }
        let label = entry(self.catalog, read_catalog_entry(&mut suffix)?)?;
        (!label.trim().is_empty()
            && matches!(suffix.unread(), [0x81, 0x92 | 0x93 | 0x9a | 0x9b | 0xdb]))
        .then_some(label)
    }
}

fn characteristic(kind: &str, value: u32) -> Option<GeometricToleranceKind> {
    use GeometricToleranceKind::{
        Angularity, CircularRunout, Concentricity, Cylindricity, Flatness, LineProfile,
        Parallelism, Perpendicularity, Position, Roundness, Straightness, SurfaceProfile,
        TotalRunout,
    };
    match (kind, value) {
        ("CATTPSToleranceWithDRF", 0) => Some(Angularity),
        ("CATTPSToleranceWithDRF", 3 | 5 | 27) => Some(Perpendicularity),
        ("CATTPSToleranceWithDRF", 6) => Some(Parallelism),
        ("CATTPSToleranceWithDRF", 9 | 11 | 12 | 13 | 29) => Some(Position),
        ("CATTPSToleranceWithDRF", 14) => Some(Concentricity),
        ("CATTPSToleranceWithDRF", 19) => Some(LineProfile),
        ("CATTPSToleranceWithDRF", 21 | 22) => Some(SurfaceProfile),
        ("CATTPSToleranceWithDRF", 23) => Some(CircularRunout),
        ("CATTPSToleranceWithDRF", 25) => Some(TotalRunout),
        ("CATTPSToleranceWithoutDRF", 0) => Some(Straightness),
        ("CATTPSToleranceWithoutDRF", 6) => Some(Flatness),
        ("CATTPSToleranceWithoutDRF", 9) => Some(Roundness),
        ("CATTPSToleranceWithoutDRF", 11) => Some(Cylindricity),
        ("CATTPSToleranceWithoutDRF", 16) => Some(SurfaceProfile),
        _ => None,
    }
}

#[derive(Clone, Copy)]
struct Datum<'a> {
    entity: &'a CatiaEntityRecord,
    label: &'a str,
}

#[derive(Clone, Copy)]
struct Frame<'a> {
    entity: &'a CatiaEntityRecord,
    datums: [Option<Datum<'a>>; MAX_INLINE_VALUES],
    transitions: [u32; MAX_INLINE_VALUES],
    count: usize,
}

impl Frame<'_> {
    fn admitted_prefix(&self, count: usize) -> Option<(&Self, usize)> {
        let transitions = count.checked_sub(1)?;
        if count > self.count
            || self.datums.get(..count)?.iter().any(Option::is_none)
            || self
                .transitions
                .get(..transitions)?
                .iter()
                .any(|v| !matches!(v, 1 | 2))
            || (count < self.count && self.transitions.get(transitions).copied() != Some(1))
        {
            return None;
        }
        Some((self, count))
    }
}

/// The labels of the first datums of `frame`, grouped by precedence.
fn labels<'a>(frame: Option<(&Frame<'a>, usize)>) -> Vec<Vec<&'a str>> {
    let mut labels = Vec::<Vec<_>>::new();
    let Some((frame, count)) = frame else {
        return labels;
    };
    for (at, datum) in frame.datums[..count].iter().flatten().enumerate() {
        match labels.last_mut() {
            Some(common)
                if at
                    .checked_sub(1)
                    .and_then(|prev| frame.transitions.get(prev))
                    .copied()
                    != Some(1) =>
            {
                common.push(datum.label);
            }
            _ => labels.push(vec![datum.label]),
        }
    }
    labels
}

impl<'a> Graph<'a, '_> {
    fn datum_frame(&self, id: u32) -> Option<Frame<'a>> {
        let (entity, _) = self.record(id)?;
        if inline_type(entity, self.catalog)? != "CATTPSReferenceFrame" {
            return None;
        }
        let field = self.selected(id, ["FrameBloc", "CATTPSFrameData"])?;
        let declaration = scalar_declaration(entity, &field)?;
        if field.parameters.count != 0
            || field.references.count == 0
            || declaration.count.checked_add(1)? != field.references.count
        {
            return None;
        }
        let mut datums = [None; MAX_INLINE_VALUES];
        for at in 0..field.references.count {
            datums[at] = (|| {
                let (datum, _) = self.record(field.references.reference(at)?.entity()?)?;
                if inline_type(datum, self.catalog)? != "CATTPSDatum"
                    || datums[..at]
                        .iter()
                        .flatten()
                        .any(|stored: &Datum<'_>| stored.entity.entity_id == datum.entity_id)
                {
                    return None;
                }
                let label = self.selected(datum.entity_id, ["LabelBloc", "CATTPSCkeData"])?;
                if label.references.count != 0 {
                    return None;
                }
                Some(Datum {
                    entity: datum,
                    label: self.label(label.parameters.single()?, datum.entity_id)?,
                })
            })();
        }
        Some(Frame {
            entity,
            datums,
            transitions: declaration.values,
            count: field.references.count,
        })
    }
}

pub(super) fn identifier(offset: u64, role: &str, count: usize) -> Result<PmiId, CodecError> {
    PmiId::mint(format!("catia:model:pmi#{role}-{offset:010}-{count}"))
        .map_err(CodecError::malformed)
}

#[derive(Clone)]
struct Staged {
    annotation: PmiAnnotation,
    offset: u64,
    magnitude_exactness: Exactness,
}

struct Prepared<'a> {
    index: ModelIndex<'a>,
    records: Vec<Option<Staged>>,
    used: usize,
    limit: usize,
}

impl Prepared<'_> {
    fn rollback(&mut self, length: usize) {
        for slot in &mut self.records[length..self.used] {
            *slot = None;
        }
        self.used = length;
    }

    fn append(
        &mut self,
        ctx: &DecodeContext<'_>,
        annotation: PmiAnnotation,
        offset: u64,
        magnitude_exactness: Exactness,
        stats: &mut Transfer,
    ) -> Result<Option<bool>, CodecError> {
        let staged = self.records[..self.used]
            .iter()
            .flatten()
            .find(|record| record.annotation.id == annotation.id)
            .map(|record| &record.annotation);
        let existing = staged.or_else(|| {
            self.index
                .ir()
                .model
                .pmi
                .iter()
                .find(|p| p.id == annotation.id)
        });
        if let Some(existing) = existing {
            return Ok((existing == &annotation).then_some(false));
        }
        if self.index.contains(annotation.id.as_str(), StandardIndex) {
            return Ok(None);
        }
        if self.used == self.records.len() {
            let next = self
                .records
                .len()
                .checked_mul(2)
                .and_then(|n| n.checked_add(usize::from(n == 0)))
                .map(|n| n.min(self.limit))
                .filter(|n| *n > self.used)
                .ok_or_else(|| CodecError::malformed("PMI staging exceeds its source bound"))?;
            let mut records = ctx.alloc_filled(next, None, OPERATION)?;
            for (new, old) in records.iter_mut().zip(&mut self.records) {
                *new = old.take();
            }
            self.records = records;
        }
        self.records[self.used] = Some(Staged {
            annotation,
            offset,
            magnitude_exactness,
        });
        add_to(&mut self.used, 1, "PMI staged record count overflow")?;
        add_to(&mut stats.annotations, 1, "PMI annotation count overflow")?;
        Ok(Some(true))
    }
}

fn instances(targets: Targets) -> Vec<InstanceTarget<PmiTarget>> {
    targets.found.into_iter().map(InstanceTarget::new).collect()
}

fn emit_frame(
    ctx: &DecodeContext<'_>,
    prepared: &mut Prepared<'_>,
    graph: &Graph<'_, '_>,
    (frame, count): (&Frame<'_>, usize),
    tolerance: (&CatiaEntityRecord, &[Vec<DatumModifier>]),
    stats: &mut Transfer,
) -> Result<Option<PmiId>, CodecError> {
    let (tolerance, modifiers) = tolerance;
    let first =
        frame.datums[0].ok_or_else(|| CodecError::malformed("admitted datum disappeared"))?;
    let first_id = identifier(first.entity.byte_offset, "datum", 0)?;
    let mut references = ctx.alloc_filled(
        count,
        DatumReference::new(first_id, NonZeroU32::MIN),
        OPERATION,
    )?;
    let mut precedence = 1_u32;
    for (at, reference) in references.iter_mut().enumerate() {
        if at
            .checked_sub(1)
            .is_some_and(|prev| frame.transitions[prev] == 1)
        {
            precedence = precedence
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("datum precedence exceeds its lane"))?;
        }
        let datum =
            frame.datums[at].ok_or_else(|| CodecError::malformed("admitted datum disappeared"))?;
        let id = identifier(datum.entity.byte_offset, "datum", 0)?;
        let (targets, unresolved_targets) = graph.targets(ctx, datum.entity)?;
        let unbound = targets.unresolved;
        let admitted = prepared.append(
            ctx,
            PmiAnnotation::new(
                id.clone(),
                instances(targets),
                PmiDefinition::Datum {
                    identification: cadmpeg_core::text::NonBlankString::new(datum.label.to_owned()),
                },
            ),
            datum.entity.byte_offset,
            Exactness::ByteExact,
            stats,
        )?;
        let Some(admitted) = admitted else {
            return Ok(None);
        };
        if admitted {
            add_to(
                &mut stats.unresolved_bindings,
                unbound,
                "PMI unresolved binding count overflow",
            )?;
            add_to(
                &mut stats.unresolved_target_bindings,
                unresolved_targets,
                "PMI unresolved target binding count overflow",
            )?;
        }
        *reference = DatumReference {
            modifiers: modifiers.get(at).cloned().unwrap_or_default(),
            ..DatumReference::new(
                id,
                NonZeroU32::new(precedence)
                    .ok_or_else(|| CodecError::malformed("zero datum precedence"))?,
            )
        };
    }
    // The reference frame states no modifiers. Tolerances that share it can
    // modify its datums differently.
    let source = if modifiers.iter().all(Vec::is_empty) {
        frame.entity
    } else {
        tolerance
    };
    let id = identifier(source.byte_offset, "datum-system", count)?;
    if prepared
        .append(
            ctx,
            PmiAnnotation::new(
                id.clone(),
                Vec::new(),
                PmiDefinition::DatumSystem { references },
            ),
            source.byte_offset,
            Exactness::ByteExact,
            stats,
        )?
        .is_none()
    {
        return Ok(None);
    }
    Ok(Some(id))
}

struct Tolerance<'a> {
    entity: &'a CatiaEntityRecord,
    target_owner: &'a CatiaEntityRecord,
    kind: GeometricToleranceKind,
    magnitude: (Option<PmiMagnitude>, Exactness),
    frame: Option<(&'a Frame<'a>, usize)>,
    datum_system_unresolved: bool,
    composite_of: Option<PmiId>,
    statement: Option<Statement>,
    /// A part of the display beside the rows has no reading.
    display_unread: bool,
}

fn emit_tolerance(
    ctx: &DecodeContext<'_>,
    prepared: &mut Prepared<'_>,
    graph: &Graph<'_, '_>,
    tolerance: Tolerance<'_>,
    stats: &mut Transfer,
) -> Result<Admission, CodecError> {
    let id = identifier(tolerance.entity.byte_offset, TOLERANCE_ROLE, 0)?;
    let saved_length = prepared.used;
    let saved_stats = *stats;
    let mut unresolved_datum_system = tolerance.datum_system_unresolved;
    let semantics_unresolved = tolerance.statement.is_none() || tolerance.display_unread;
    let statement = tolerance.statement.unwrap_or_default();
    let datum_system = if let Some(frame) = tolerance.frame {
        let modified = (tolerance.entity, statement.datums.as_slice());
        match emit_frame(ctx, prepared, graph, frame, modified, stats)? {
            Some(system) => Some(system),
            None => {
                prepared.rollback(saved_length);
                *stats = saved_stats;
                add_to(
                    &mut stats.unresolved_identity_collisions,
                    1,
                    "PMI identity collision count overflow",
                )?;
                unresolved_datum_system = true;
                None
            }
        }
    } else {
        None
    };
    let (targets, unresolved_targets) = graph.targets(ctx, tolerance.target_owner)?;
    let unbound = targets.unresolved;
    let unresolved_magnitude = tolerance.magnitude.0.is_none();
    let (defined_unit, defined_area_unit, defined_area_second_unit) =
        statement.unit.map_or((None, None, None), |unit| {
            (Some(unit.size), unit.area, unit.second)
        });
    let mut annotation = PmiAnnotation::new(
        id,
        instances(targets),
        PmiDefinition::GeometricTolerance {
            tolerance: tolerance.kind,
            magnitude: tolerance.magnitude.0,
            defined_unit,
            defined_area_unit,
            defined_area_second_unit,
            datum_system,
            modifiers: statement.modifiers,
            displacement: statement.displacement,
            maximum_upper: None,
            composite_of: tolerance.composite_of,
            zones: statement.zones,
        },
    );
    annotation.unstated = unresolved_datum_system.then_some(Unstated::Members);
    let emitted = prepared.append(
        ctx,
        annotation,
        tolerance.entity.byte_offset,
        tolerance.magnitude.1,
        stats,
    )?;
    let Some(emitted) = emitted else {
        prepared.rollback(saved_length);
        *stats = saved_stats;
        add_to(
            &mut stats.unresolved_identity_collisions,
            1,
            "PMI identity collision count overflow",
        )?;
        return Ok(Admission::Collision);
    };
    if emitted {
        add_to(
            &mut stats.unresolved_bindings,
            unbound,
            "PMI unresolved binding count overflow",
        )?;
        add_to(
            &mut stats.unresolved_target_bindings,
            unresolved_targets,
            "PMI unresolved target binding count overflow",
        )?;
        add_to(
            &mut stats.unresolved_datum_systems,
            usize::from(unresolved_datum_system),
            "PMI unresolved datum system count overflow",
        )?;
        add_to(
            &mut stats.unresolved_magnitudes,
            usize::from(unresolved_magnitude),
            "PMI unresolved magnitude count overflow",
        )?;
        add_to(
            &mut stats.unresolved_semantics,
            usize::from(semantics_unresolved),
            "PMI unresolved semantics count overflow",
        )?;
        Ok(Admission::New)
    } else {
        Ok(Admission::Existing)
    }
}

/// Adds the texts above and below `drawn` as notes on `tolerances`.
fn emit_notes(
    ctx: &DecodeContext<'_>,
    prepared: &mut Prepared<'_>,
    drawn: &ControlFrame<'_>,
    offset: u64,
    tolerances: &[PmiId],
    stats: &mut Transfer,
) -> Result<(), CodecError> {
    for (at, text) in drawn.notes.iter().enumerate() {
        let mut note = Presentation::new(Some(text.clone()), None, tolerances.to_vec());
        note.form = Some(PresentationForm::Note);
        let note = PmiAnnotation::new(
            identifier(offset, "tolerance-note", at)?,
            Vec::new(),
            PmiDefinition::Presentation(note),
        );
        let added = prepared.append(ctx, note, offset, Exactness::Derived, stats)?;
        add_to(
            &mut stats.unresolved_identity_collisions,
            usize::from(added.is_none()),
            "PMI identity collision count overflow",
        )?;
    }
    Ok(())
}

fn retained_size(annotation: &PmiAnnotation) -> Result<usize, CodecError> {
    let mut bytes = std::mem::size_of::<PmiAnnotation>();
    let mut add = |value: usize| -> Result<(), CodecError> {
        bytes = bytes
            .checked_add(value)
            .ok_or_else(|| CodecError::malformed("PMI retention exceeds its size lane"))?;
        Ok(())
    };
    add(annotation.id.as_str().len())?;
    for target in &annotation.targets {
        add(std::mem::size_of::<InstanceTarget<PmiTarget>>())?;
        if let Some(source_id) = aspect::identity(&target.entity) {
            add(source_id.len())?;
        }
    }
    match &annotation.definition {
        PmiDefinition::Datum { identification } => add(identification
            .as_ref()
            .map_or(0, |value| value.as_str().len()))?,
        PmiDefinition::DatumSystem { references } => {
            for reference in references.as_slice() {
                add(std::mem::size_of::<DatumReference>())?;
                add(reference.datum.as_str().len())?;
                add(size_of_val(reference.modifiers.as_slice()))?;
            }
        }
        PmiDefinition::GeometricTolerance {
            datum_system,
            composite_of,
            modifiers,
            zones,
            ..
        } => {
            for id in [datum_system, composite_of].into_iter().flatten() {
                add(id.as_str().len())?;
            }
            add(size_of_val::<[ToleranceModifier]>(modifiers))?;
            add(size_of_val::<[ToleranceZone]>(zones))?;
        }
        PmiDefinition::Presentation(note) => {
            add(note.text.as_ref().map_or(0, String::len))?;
            for id in &note.semantics {
                add(std::mem::size_of::<PmiId>())?;
                add(id.as_str().len())?;
            }
        }
        _ => {}
    }
    add(std::mem::size_of::<(
        String,
        cadmpeg_ir::AnnotationProvenance,
    )>())?;
    add(annotation.id.as_str().len())?;
    add(std::mem::size_of::<cadmpeg_ir::StreamName>())?;
    add(std::mem::size_of::<usize>()
        .checked_mul(2)
        .ok_or_else(|| CodecError::malformed("PMI retention exceeds its size lane"))?)?;
    add(PROVENANCE_STREAM.len())?;
    add(PROVENANCE_TAG.len())?;
    add(std::mem::size_of::<(
        String,
        cadmpeg_ir::annotations::ExactnessNote,
    )>())?;
    add(annotation.id.as_str().len())?;
    for (field, _) in exact_fields(annotation) {
        add(std::mem::size_of::<(
            cadmpeg_ir::annotations::FieldName,
            Exactness,
        )>())?;
        add(field.len())?;
    }
    Ok(bytes)
}

fn exact_fields(annotation: &PmiAnnotation) -> &'static [(&'static str, Exactness)] {
    match &annotation.definition {
        PmiDefinition::Datum { .. } => &[
            ("definition.identification", Exactness::ByteExact),
            ("targets", Exactness::Derived),
        ],
        PmiDefinition::DatumSystem { .. } => &[("definition.references", Exactness::Derived)],
        PmiDefinition::GeometricTolerance {
            magnitude,
            datum_system,
            ..
        } => {
            const FIELDS: [(&str, Exactness); 4] = [
                ("definition.magnitude", Exactness::ByteExact),
                ("definition.tolerance", Exactness::Derived),
                ("targets", Exactness::Derived),
                ("definition.datum_system", Exactness::Derived),
            ];
            let end = if datum_system.is_some() { 4 } else { 3 };
            &FIELDS[usize::from(magnitude.is_none())..end]
        }
        _ => &[],
    }
}

fn commit(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl AnnotationStorage>,
    records: Vec<Option<Staged>>,
    used: usize,
) -> Result<(), CodecError> {
    ctx.charge_entities(u64_from_index(used), OPERATION)?;
    for slot in &records[..used] {
        let record = slot
            .as_ref()
            .ok_or_else(|| CodecError::malformed("PMI staging slot is empty"))?;
        ctx.retain_bytes(
            u64_from_index(retained_size(&record.annotation)?),
            OPERATION,
        )?;
    }
    for record in records.into_iter().take(used).flatten() {
        let annotation = record.annotation;
        crate::assemble::annotate(
            annotations,
            &annotation.id,
            "outer-pmi",
            record.offset,
            PROVENANCE_TAG,
            Exactness::Derived,
        )?;
        for (field, exactness) in exact_fields(&annotation) {
            let exactness = if *field == "definition.magnitude" {
                record.magnitude_exactness
            } else {
                *exactness
            };
            annotations.field_exactness(&annotation.id, *field, exactness)?;
        }
        ir.model.pmi.push(annotation);
    }
    Ok(())
}

/// The records of a part that state its geometric tolerances.
pub(crate) struct Source<'a> {
    pub(crate) native: &'a CatiaNative,
    pub(crate) named: &'a NamedRecords<'a>,
    pub(crate) scope: &'a ModelingGraphScope,
    pub(crate) targets: &'a SelectedTargets,
}

pub(crate) fn transfer(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl AnnotationStorage>,
    &Source {
        native,
        named,
        scope,
        targets,
    }: &Source<'_>,
) -> Result<Transfer, CodecError> {
    let mut stats = Transfer::default();
    let mut candidate_count = 0_usize;
    let mut by_graph = std::collections::BTreeMap::new();
    for entity in &native.entity_records {
        by_graph
            .entry(entity.object_graph.as_str())
            .or_insert_with(Vec::new)
            .push(entity);
    }
    let records = |id: &str| by_graph.get(id).into_iter().flatten().copied();
    let catalogs = native
        .catalogs
        .iter()
        .rev()
        .map(|c| (&c.id, c))
        .collect::<std::collections::BTreeMap<_, _>>();
    for root in native
        .object_graphs
        .iter()
        .filter(|g| scope.contains(g.id.as_str()))
    {
        let Some(catalog) = root
            .catalog
            .as_ref()
            .and_then(|id| catalogs.get(id).copied())
        else {
            continue;
        };
        let count = records(&root.id)
            .filter(|e| {
                matches!(
                    inline_type(e, catalog),
                    Some("CATTPSToleranceWithDRF" | "CATTPSToleranceWithoutDRF")
                )
            })
            .count();
        candidate_count = candidate_count
            .checked_add(count)
            .ok_or_else(|| CodecError::malformed("PMI candidate count exceeds its lane"))?;
    }
    if candidate_count == 0 {
        return Ok(stats);
    }
    let limit = MAX_INLINE_VALUES
        .checked_add(TOLERANCE_ANNOTATIONS)
        .and_then(|per_candidate| candidate_count.checked_mul(per_candidate))
        .ok_or_else(|| CodecError::malformed("PMI output bound exceeds its lane"))?;
    let control_frames = ControlFrames::new(named);
    let (records, used) = {
        let mut prepared = Prepared {
            index: ModelIndex::new_model_only(ir),
            records: Vec::new(),
            used: 0,
            limit,
        };
        for root in native
            .object_graphs
            .iter()
            .filter(|g| scope.contains(g.id.as_str()))
        {
            let Some(catalog) = root
                .catalog
                .as_ref()
                .and_then(|id| catalogs.get(id).copied())
            else {
                continue;
            };
            let candidates = records(&root.id)
                .filter(|entity| {
                    matches!(
                        inline_type(entity, catalog),
                        Some("CATTPSToleranceWithDRF" | "CATTPSToleranceWithoutDRF")
                    )
                })
                .count();
            if candidates == 0 {
                continue;
            }
            let count = records(&root.id).count();
            let mut entities = ctx.alloc_filled(count, &native.entity_records[0], OPERATION)?;
            for (slot, entity) in entities.iter_mut().zip(records(&root.id)) {
                *slot = entity;
            }
            entities.sort_unstable_by_key(|entity| entity.entity_id);
            let graph = Graph {
                root,
                catalog,
                entities,
                source,
                targets,
            };
            for entity in &graph.entities {
                let Some(kind_name) = inline_type(entity, catalog) else {
                    continue;
                };
                if !matches!(
                    kind_name,
                    "CATTPSToleranceWithDRF" | "CATTPSToleranceWithoutDRF"
                ) {
                    continue;
                }
                add_to(
                    &mut stats.unresolved_candidates,
                    1,
                    "PMI unresolved candidate count overflow",
                )?;
                let Some(field) =
                    graph.selected(entity.entity_id, ["TolBloc", "CATTPSToleranceData"])
                else {
                    continue;
                };
                let Some(declaration) = scalar_declaration(entity, &field).filter(|d| d.count == 5)
                else {
                    continue;
                };
                let Some(kind) = characteristic(kind_name, declaration.values[0]) else {
                    continue;
                };
                let main = (|| {
                    if field.parameters.count != 2 {
                        return None;
                    }
                    let number = field.parameters.reference(0)?.entity()?;
                    let tabulation = field.parameters.reference(1)?.entity()?;
                    graph.tabulation(tabulation, entity.entity_id, "TolTabValue")?;
                    let keyed = graph.parameter_key(number, declaration.key).is_some()
                        || graph.members_key(&[field.references], declaration.key);
                    if !keyed {
                        return None;
                    }
                    graph.magnitude(number, entity.entity_id, "TolNumValue")
                })();
                let with_drf =
                    graph.selected(entity.entity_id, ["TolWiDRF", "CATTPSToleranceWiDRFData"]);
                let frame = if kind_name == "CATTPSToleranceWithDRF" {
                    with_drf
                        .and_then(|f| f.references.single())
                        .and_then(|id| graph.datum_frame(id))
                } else {
                    None
                };
                let main_frame = frame.as_ref().and_then(|f| f.admitted_prefix(f.count));
                let secondary = with_drf
                    .and_then(|field| scalar_declaration(entity, &field))
                    .filter(|declaration| declaration.count == 4);
                let segments = match (with_drf, &secondary) {
                    (_, Some(secondary)) => Some(if secondary.values[1] > 0 { 2 } else { 1 }),
                    (None, None) => Some(1),
                    (Some(_), None) => None,
                };
                let link = graph
                    .selected(entity.entity_id, ["AnnotBloc", "CATTPSAnnotDataUpgrade01"])
                    .filter(|field| field.references.count == 1)
                    .and_then(|field| field.references.reference(0));
                let drawn = match link {
                    Some(ReferenceSlot::Opaque(payload)) => control_frames.linked(ctx, payload)?,
                    _ => None,
                };
                let drawn = drawn.filter(|drawn| Some(drawn.rows()) == segments);
                let lengths = graph.lengths(named, entity);
                let lower_lengths = lengths.lower();
                let mut upper_segment = None;
                let mut displayed = Vec::new();
                if let Some(magnitude) = main {
                    let conditions = Conditions::new(
                        declaration.values[2],
                        declaration.values[3],
                        secondary.as_ref().map(|secondary| secondary.values[3]),
                    );
                    let statement = conditions.and_then(|conditions| {
                        let stated = Row {
                            magnitude: magnitude.0?,
                            datums: labels(main_frame),
                            conditions: Some(conditions),
                            lengths,
                        };
                        drawn.as_ref()?.statement(0, &stated)
                    });
                    let admission = emit_tolerance(
                        ctx,
                        &mut prepared,
                        &graph,
                        Tolerance {
                            entity,
                            target_owner: entity,
                            kind: kind.clone(),
                            magnitude,
                            frame: main_frame,
                            datum_system_unresolved: kind_name == "CATTPSToleranceWithDRF"
                                && main_frame.is_none(),
                            composite_of: None,
                            statement,
                            display_unread: drawn.as_ref().is_some_and(|drawn| drawn.unread),
                        },
                        &mut stats,
                    )?;
                    if !matches!(admission, Admission::Collision) {
                        sub_from(
                            &mut stats.unresolved_candidates,
                            1,
                            "PMI unresolved candidate count underflow",
                        )?;
                        add_to(
                            &mut stats.main_tolerances,
                            usize::from(matches!(admission, Admission::New)),
                            "PMI main tolerance count overflow",
                        )?;
                        let id = identifier(entity.byte_offset, TOLERANCE_ROLE, 0)?;
                        displayed.push(id.clone());
                        upper_segment = Some(id);
                    }
                }
                'secondary: {
                    if kind_name != "CATTPSToleranceWithDRF" {
                        break 'secondary;
                    }
                    let (Some(with_drf), Some(secondary)) = (with_drf, secondary) else {
                        add_to(
                            &mut stats.unresolved_secondaries,
                            1,
                            "PMI unresolved secondary count overflow",
                        )?;
                        break 'secondary;
                    };
                    let datum_count = index_from_u32(secondary.values[1]);
                    if datum_count == 0 {
                        break 'secondary;
                    }
                    let secondary_frame =
                        frame.as_ref().and_then(|f| f.admitted_prefix(datum_count));
                    let staged = (|| {
                        let number = with_drf.parameters.reference(0)?.entity()?;
                        let tabulation = with_drf.parameters.reference(1)?.entity()?;
                        graph.tabulation(tabulation, entity.entity_id, "RefTolTabValue")?;
                        let magnitude =
                            graph.magnitude(number, entity.entity_id, "RefTolNumValue")?;
                        let (number, _) = graph.record(number)?;
                        Some((number, magnitude))
                    })();
                    let Some((number, magnitude)) = staged else {
                        add_to(
                            &mut stats.unresolved_secondaries,
                            1,
                            "PMI unresolved secondary count overflow",
                        )?;
                        break 'secondary;
                    };
                    let members = [with_drf.references, with_drf.parameters];
                    let field_key_resolved = graph.members_key(&members, secondary.key);
                    let composite = upper_segment.is_some();
                    let statement = magnitude.0.and_then(|magnitude| {
                        let stated = Row {
                            magnitude,
                            datums: labels(secondary_frame),
                            conditions: None,
                            lengths: lower_lengths,
                        };
                        drawn.as_ref()?.statement(1, &stated)
                    });
                    let admission = emit_tolerance(
                        ctx,
                        &mut prepared,
                        &graph,
                        Tolerance {
                            entity: number,
                            target_owner: entity,
                            kind,
                            magnitude,
                            frame: secondary_frame,
                            datum_system_unresolved: secondary_frame.is_none(),
                            composite_of: upper_segment,
                            statement,
                            display_unread: false,
                        },
                        &mut stats,
                    )?;
                    if matches!(admission, Admission::New) {
                        add_to(
                            &mut stats.secondary_tolerances,
                            1,
                            "PMI secondary tolerance count overflow",
                        )?;
                        add_to(
                            &mut stats.unresolved_composite_links,
                            usize::from(!composite),
                            "PMI unresolved composite link count overflow",
                        )?;
                        add_to(
                            &mut stats.unresolved_field_keys,
                            usize::from(!field_key_resolved),
                            "PMI unresolved field key count overflow",
                        )?;
                    }
                    if !matches!(admission, Admission::Collision) {
                        displayed.push(identifier(number.byte_offset, TOLERANCE_ROLE, 0)?);
                    }
                }
                if let Some(drawn) = drawn.filter(|_| !displayed.is_empty()) {
                    let offset = entity.byte_offset;
                    emit_notes(ctx, &mut prepared, &drawn, offset, &displayed, &mut stats)?;
                }
            }
        }
        (prepared.records, prepared.used)
    };
    commit(ctx, ir, annotations, records, used)?;
    Ok(stats)
}

#[cfg(test)]
mod tests;
