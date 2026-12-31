// SPDX-License-Identifier: Apache-2.0
//! Face operands in the stored input revision namespace.
//!
//! A face item names native face selectors by `source_index`. A selector
//! stores its generator features and a key. The pair of the selector source
//! index and the key joins the selector to a matching attribute that the
//! construction-history archive attaches to one face revision.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{HashMap, HashSet};

use cadmpeg_asm::kernel_header::KernelFamily;
use cadmpeg_asm::sab::{Record, Token};
use cadmpeg_core::{
    decode::{unique_entries, unique_index, DecodeContext, View},
    CodecError,
};
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::{InlineSurface, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::HistoricalFaceId;

use super::edge_selection::source_names;
use super::naming_attribute::{owner, NamingAttribute};
use super::node::Node;
use super::operation::operands::{FaceRead, InputFace};
use super::operation::{Operation, Operations};
use super::{PmDcFeatureProperty, PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily};
use crate::pmdc::{state_content_header, u32_list, PmDcReference};
use crate::reader::Cursor;
use crate::records::RseRecordTable;
use crate::units::MM_PER_CM;

pub(super) const SELECTOR_TYPE: [u8; 16] = [
    0x2c, 0x81, 0xaa, 0x03, 0xd2, 0x11, 0xff, 0x26, 0x00, 0x08, 0x1f, 0xbb, 0x32, 0xa3, 0xdc, 0x09,
];

pub(super) const DIRECT_SELECTOR_TYPE: [u8; 16] = crate::pmdc::inventor_id(0x9087_4d55);

const DIRECT_GENERATOR_LIMIT: usize = 4;

pub(super) const BODY_TYPE: [u8; 16] = crate::pmdc::inventor_id(0x9087_4d47);

pub(super) const CONTEXT_TYPE: [u8; 16] = [
    0x42, 0x20, 0xe9, 0xcc, 0xd1, 0x11, 0xc5, 0x71, 0, 8, 0xa7, 0xba, 0x32, 0xa3, 0xdc, 9,
];

const FACE_QUALIFIER: i64 = 1;

pub(crate) const NAMING_STATE_MODIFIED: i32 = 2;

#[derive(Debug)]
pub(crate) struct FaceSelector {
    pub(super) source: u32,
    state: i32,
    generators: Vec<u32>,
    key: u32,
    entities: Vec<u32>,
    body_source: u32,
    body: PmDcReference,
    item: PmDcReference,
    context: PmDcReference,
    direct: bool,
}

impl FaceSelector {
    pub(crate) const fn source_index(&self) -> u32 {
        self.source
    }

    pub(crate) const fn key(&self) -> u32 {
        self.key
    }

    pub(crate) fn entities(&self) -> &[u32] {
        &self.entities
    }

    pub(crate) const fn topology(&self) -> u32 {
        self.body_source
    }

    pub(crate) const fn body(&self) -> PmDcReference {
        self.body
    }

    pub(crate) const fn item(&self) -> PmDcReference {
        self.item
    }

    pub(crate) const fn context(&self) -> PmDcReference {
        self.context
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::feature) enum SelectorForm {
    Naming,
    Direct,
}

#[derive(Debug)]
pub(in crate::feature) struct SelectedFace {
    pub(super) schema: u32,
    pub(super) owner: i64,
    pub(super) owners: Vec<i64>,
    pub(super) generators: usize,
    pub(super) item: u32,
    pub(super) repeated_attribute: bool,
    pub(super) qualifier_assumed: bool,
    pub(super) unshared_family: bool,
    pub(super) form: SelectorForm,
    pub(super) surface: Surface,
    pub(super) sample: Option<InlineSurface>,
    pub(super) state: i32,
    pub(super) feature_sources: Vec<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::feature) enum Surface {
    Other,
    Plane,
    /// A cone with unit axis ratio within `EPS_CONE_RATIO`, or a non-finite
    /// ratio that `assumption_losses` names. `sine` is the sine
    /// of the half-angle, and within `EPS_CYLINDER_SINE` of zero for a cylinder;
    /// `radius` is the length of the stored major axis, in the length unit of
    /// the archive.
    Cone {
        ratio: f64,
        sine: f64,
        radius: f64,
    },
}

use crate::units::{EPS_COARSE, EPS_EXACT};

pub(super) fn parse(
    ctx: &DecodeContext<'_>,
    payload: View<'_>,
    version: u8,
) -> Result<Option<FaceSelector>, CodecError> {
    parse_with_states(ctx, payload, version, &[0, NAMING_STATE_MODIFIED])
}

pub(crate) fn parse_with_states(
    ctx: &DecodeContext<'_>,
    payload: View<'_>,
    version: u8,
    states: &[i32],
) -> Result<Option<FaceSelector>, CodecError> {
    let mut cursor = Cursor::new(payload);
    let header = state_content_header(&mut cursor, version)?;
    let state = cursor.i32("face selector state")?;
    if !states.contains(&state)
        || cursor.u8("face selector enabled")? != 1
        || cursor.u8("face selector form")? != 5
    {
        return Ok(None);
    }
    let body = cursor.reference("face selector body")?;
    let body_source = cursor.u32("face selector topology")?;
    if (super::edge_selection::selector_has_qualifier(version)
        && cursor.u32("face selector qualifier")? != 0)
        || cursor.u32("face selector naming form")? != body_source
    {
        return Ok(None);
    }
    let generators = u32_list(&mut cursor, 8, "face selector generators")?;
    let secondary = u32_list(&mut cursor, 8, "face selector secondary names")?;
    if generators.values().is_empty()
        || generators.values().contains(&0)
        || secondary.values().contains(&0)
        || cursor.u8("face selector suffix form")? != 0
    {
        return Ok(None);
    }
    let context = cursor.reference("face selector context")?;
    let key = cursor.u32("face selector key")?;
    let count = cursor.u32("face selector entity count")?;
    let entity_bytes = cursor.remaining().checked_sub(4);
    let count = usize::try_from(count)
        .ok()
        .filter(|count| count.checked_mul(8) == entity_bytes);
    let Some(count) = count.filter(|_| key != 0) else {
        return Ok(None);
    };
    let mut entities = ctx.alloc_filled(count, 0, "retain Inventor face selector entities")?;
    for entity in &mut entities {
        let entity_context = cursor.reference("face selector entity context")?;
        *entity = cursor.u32("face selector entity")?;
        if entity_context != context || *entity == 0 {
            return Ok(None);
        }
    }
    let item = cursor.reference("face selector item")?;
    cursor.finish("face selector")?;
    let names = generators.retained_values(ctx, "retain Inventor face selector generators")?;
    Ok(Some(FaceSelector {
        source: header.source_index,
        state,
        generators: names,
        key,
        entities,
        body_source,
        body,
        item,
        context,
        direct: false,
    }))
}

pub(super) fn parse_direct(
    ctx: &DecodeContext<'_>,
    payload: View<'_>,
    version: u8,
) -> Result<Option<FaceSelector>, CodecError> {
    let stored = super::edge_selection::historical::parse_direct(
        ctx,
        payload,
        version,
        DIRECT_GENERATOR_LIMIT,
    )?;
    Ok(stored.map(|stored| FaceSelector {
        source: stored.source,
        state: -1,
        generators: stored.generators,
        key: stored.key,
        entities: Vec::new(),
        body_source: stored.body_source,
        body: stored.body,
        item: stored.item,
        context: stored.context,
        direct: true,
    }))
}

/// The records of one segment that the links of its selectors can name.
pub(super) struct SelectorTargets {
    types: HashMap<u32, Option<[u8; 16]>>,
    body_sources: HashMap<u32, Option<u32>>,
}

impl SelectorTargets {
    pub(super) fn of(table: &RseRecordTable<'_>, version: u8) -> Self {
        let records = || table.records.iter();
        Self {
            types: unique_index(records().map(|record| (record.ordinal, record.type_id))),
            body_sources: unique_index(
                records()
                    .filter(|record| record.type_id == BODY_TYPE)
                    .filter_map(|record| {
                        let source = crate::pmdc::state_source_index(record.payload, version);
                        Some((record.ordinal, source.ok()?))
                    }),
            ),
        }
    }

    pub(super) fn type_at(&self, ordinal: u32) -> Option<[u8; 16]> {
        self.types.get(&ordinal).copied().flatten()
    }

    pub(super) fn body_source_at(&self, ordinal: u32) -> Option<u32> {
        self.body_sources.get(&ordinal).copied().flatten()
    }
}

pub(super) fn selector_links(
    [body, item, context]: [PmDcReference; 3],
    body_source: u32,
    item_type: [u8; 16],
    type_at: impl Fn(u32) -> Option<[u8; 16]>,
    body_source_at: impl Fn(u32) -> Option<u32>,
) -> bool {
    let target = |reference: PmDcReference, expected| {
        reference.qualified() && reference.record_ordinal().and_then(&type_at) == Some(expected)
    };
    target(body, BODY_TYPE)
        && body.record_ordinal().and_then(&body_source_at) == Some(body_source)
        && target(item, item_type)
        && target(context, CONTEXT_TYPE)
}

fn is_surface(record: &Record, kind: &str) -> bool {
    super::naming_attribute::record_head(record) == kind
}

fn surface_record<'a>(face: &Record, by_index: &HashMap<i64, &'a Record>) -> Option<&'a Record> {
    let Some(Token::Ref(index)) = face.chunk(7) else {
        return None;
    };
    by_index.get(index).copied()
}

fn classify_surface(face: &Record, by_index: &HashMap<i64, &Record>) -> Surface {
    let Some(surface) = surface_record(face, by_index) else {
        return Surface::Other;
    };
    if is_surface(surface, "plane") {
        return Surface::Plane;
    }
    if !is_surface(surface, "cone") {
        return Surface::Other;
    }
    let (Some(Token::Vector3(major)), Some(Token::Double(ratio)), Some(Token::Double(sine))) =
        (surface.chunk(5), surface.chunk(6), surface.chunk(9))
    else {
        return Surface::Other;
    };
    if ratio.is_finite() && (ratio - 1.0).abs() > EPS_EXACT {
        return Surface::Other;
    }
    let radius = major.iter().map(|axis| axis * axis).sum::<f64>().sqrt();
    if radius.is_finite() && radius > 0.0 && sine.is_finite() {
        Surface::Cone {
            ratio: *ratio,
            sine: *sine,
            radius,
        }
    } else {
        Surface::Other
    }
}

fn sample(face: &Record, by_index: &HashMap<i64, &Record>) -> Option<InlineSurface> {
    match classify_surface(face, by_index) {
        Surface::Plane => (),
        Surface::Cone { sine, .. } if sine.abs() <= EPS_EXACT => (),
        _ => return None,
    }
    let mut surface = surface_record(face, by_index)?.clone();
    if KernelFamily::of_history_section_end(&surface.name).is_some() {
        surface.name = super::naming_attribute::record_name(&surface).to_owned();
    }
    let reversed = match face.chunk(8)? {
        Token::True => true,
        Token::False => false,
        _ => return None,
    };
    let (geometry, inward) = cadmpeg_asm::brep::geometry::decode_surface(&surface)?;
    match geometry {
        SolvedSurfaceGeometry::Plane(plane) => {
            let sign = if reversed ^ inward { -1.0 } else { 1.0 };
            PlaneSurface::try_new(
                *plane.origin().as_raw(),
                plane.frame().axis().as_raw().scale(sign),
                *plane.frame().reference().as_raw(),
            )
            .ok()
            .map(InlineSurface::Plane)
        }
        SolvedSurfaceGeometry::Cylinder(cylinder) => Some(InlineSurface::Cylinder(cylinder)),
        _ => None,
    }
}

const SURFACE_KINDS: [&str; 5] = ["plane", "cone", "sphere", "torus", "spline"];

fn surface_signature<'a>(
    face: &'a Record,
    by_index: &HashMap<i64, &'a Record>,
) -> Option<(&'static str, Vec<&'a Token>)> {
    let surface = surface_record(face, by_index)?;
    let kind = SURFACE_KINDS
        .iter()
        .copied()
        .find(|kind| is_surface(surface, kind))?;
    let sense = face
        .chunk(8)
        .filter(|token| matches!(token, Token::True | Token::False))?;
    let fields = surface
        .chunks()
        .skip(3)
        .chain(std::iter::once(sense))
        .collect::<Vec<_>>();
    (fields.len() > 3).then_some((kind, fields))
}

fn is_face(record: &Record) -> bool {
    super::naming_attribute::record_head(record) == "face"
}

pub(super) fn selected(
    records: &[Record],
    by_index: &HashMap<i64, &Record>,
    selectors: &[FaceSelector],
    schema: u32,
) -> HashMap<u32, SelectedFace> {
    if !super::edge_selection::historical::supported_schema(schema) {
        return HashMap::new();
    }
    let matches =
        super::edge_selection::MatchedOwners::of(records, schema, FACE_QUALIFIER, |_| true);
    let mut generated = HashMap::<i64, HashMap<&str, HashSet<u32>>>::new();
    let mut tagged = HashMap::<i64, HashSet<u32>>::new();
    for record in records {
        if let Some((owner, sources)) = feature_tag_sources(record, schema) {
            tagged.entry(owner).or_default().extend(sources);
        }
        if let Some((owner, family, sources)) = source_names(record, schema) {
            if !face_name_family(family) {
                continue;
            }
            generated
                .entry(owner)
                .or_default()
                .entry(family)
                .or_default()
                .extend(sources);
        }
    }
    let by_source = unique_index(selectors.iter().map(|selector| (selector.source, selector)));
    let mut faces = Vec::new();
    for selector in by_source.values().flatten() {
        let Some(owners) = matches.get(selector.source, selector.key) else {
            continue;
        };
        let mut ids = Vec::new();
        let mut repeated_attribute = false;
        let mut qualifier_assumed = false;
        for (owner, matched) in owners {
            ids.push(*owner);
            repeated_attribute |= matched.attributes > 1;
            qualifier_assumed |= matched.qualifier_assumed;
        }
        ids.sort_unstable();
        let mut revisions = Vec::new();
        for owner in &ids {
            match by_index.get(owner).copied() {
                Some(revision) if is_face(revision) => revisions.push(revision),
                _ => break,
            }
        }
        let Some(&first) = revisions.first() else {
            continue;
        };
        if revisions.len() != ids.len() {
            continue;
        }
        let identical_owners = revisions.len() > 1;
        if identical_owners {
            let signature = surface_signature(first, by_index);
            if signature.is_none()
                || revisions
                    .iter()
                    .any(|revision| surface_signature(revision, by_index) != signature)
            {
                continue;
            }
        }
        let mut unshared_family = false;
        let mut named = true;
        for owner in &ids {
            let families = generated.get(owner);
            let shared = families.map_or(0, |families| {
                families
                    .values()
                    .filter(|sources| {
                        selector
                            .generators
                            .iter()
                            .any(|generator| sources.contains(generator))
                    })
                    .count()
            });
            let family_count = families.map_or(0, HashMap::len);
            if family_count > 0 && shared == 0 {
                named = false;
                break;
            }
            unshared_family |= shared < family_count;
        }
        if !named {
            continue;
        }
        let Some(item) = selector.item.record_ordinal() else {
            continue;
        };
        faces.push((
            selector.source,
            SelectedFace {
                schema,
                owner: ids[0],
                owners: ids.clone(),
                generators: selector.generators.len(),
                item,
                repeated_attribute,
                qualifier_assumed,
                unshared_family,
                form: if selector.direct {
                    SelectorForm::Direct
                } else {
                    SelectorForm::Naming
                },
                surface: classify_surface(first, by_index),
                sample: sample(first, by_index),
                state: selector.state,
                feature_sources: tagged
                    .get(&ids[0])
                    .map(|sources| {
                        let mut sources = sources.iter().copied().collect::<Vec<_>>();
                        sources.sort_unstable();
                        sources
                    })
                    .unwrap_or_default(),
            },
        ));
    }
    unique_entries(faces)
}

fn face_name_family(family: &str) -> bool {
    family != "INV_NMX_FEATURE_TAG" && !super::edge_selection::SPLIT_NAME_FAMILIES.contains(&family)
}

fn feature_tag_sources(record: &Record, schema: u32) -> Option<(i64, Vec<u32>)> {
    if !super::edge_selection::class_chain_matched_schema(schema) {
        return None;
    }
    let naming = NamingAttribute::of_record(record)?;
    if !matches!(
        naming.family,
        "NMx_Brep_Feature_tag" | "NMx_tweak_reblend_tag"
    ) || naming.schema != i64::from(schema)
    {
        return None;
    }
    Some((owner(record)?, naming.sources()?))
}

pub(in crate::feature) fn face_id(
    token: &str,
    source: u32,
) -> Result<HistoricalFaceId, CodecError> {
    HistoricalFaceId::mint(format!("inventor:input-face#{token}-{source}"))
        .map_err(CodecError::malformed)
}

fn face_collections<'a>(
    collection: &'a PmDcFeatureProperty,
    property: &impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
) -> Option<Vec<&'a PmDcFeatureProperty>> {
    match &collection.kind {
        PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::FaceCollection,
            ..
        } => Some(vec![collection]),
        PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::SelectionList,
            items,
        } => {
            let mut collections = Vec::new();
            for reference in items.references() {
                let PmDcFeaturePropertyKind::ThickenSelection { faces, .. } =
                    &property(*reference)?.kind
                else {
                    return None;
                };
                collections.push(property(*faces)?);
            }
            (!collections.is_empty()).then_some(collections)
        }
        _ => None,
    }
}

pub(crate) fn selection_sources<'a>(
    collection: &'a PmDcFeatureProperty,
    property: impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
) -> Option<Vec<(u32, u32)>> {
    let mut sources = Vec::new();
    for collection in face_collections(collection, &property)? {
        let PmDcFeaturePropertyKind::References { items, .. } = &collection.kind else {
            return None;
        };
        if items.references().is_empty() {
            return None;
        }
        for reference in items.references() {
            let item = property(*reference)?;
            let PmDcFeaturePropertyKind::FaceItem {
                index_references, ..
            } = &item.kind
            else {
                return None;
            };
            for source in index_references.values() {
                if sources.iter().any(|(_, previous)| previous == source) {
                    return None;
                }
                sources.push((item.identity.record_ordinal, *source));
            }
        }
    }
    (!sources.is_empty()).then_some(sources)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    MoveFace,
    DeleteFace,
    Extrusion,
    Shell,
    Draft,
    Thread,
    Thicken,
    ThickenOffset,
}

impl Kind {
    fn of(operation: &Operation) -> Option<Self> {
        match operation {
            Operation::MoveFaces { .. } => Some(Self::MoveFace),
            Operation::DeleteFaces { .. } => Some(Self::DeleteFace),
            Operation::Shell { .. } => Some(Self::Shell),
            Operation::Draft { .. } => Some(Self::Draft),
            Operation::Thread { .. } => Some(Self::Thread),
            Operation::Thicken { .. } => Some(Self::Thicken),
            Operation::OffsetFaces { .. } => Some(Self::ThickenOffset),
            _ => None,
        }
    }
}

fn thread_diameter(operation: &Operation) -> Option<f64> {
    match operation {
        Operation::Thread { diameter, .. } => diameter.map(cadmpeg_ir::scalar::PositiveLength::get),
        _ => None,
    }
}

fn thread_surface_admitted(surface: Surface, diameter: Option<f64>) -> bool {
    match surface {
        Surface::Cone { sine, radius, .. } if sine.abs() > EPS_EXACT && radius > 0.0 => true,
        Surface::Cone { radius, .. } => diameter
            .is_none_or(|diameter| (2.0 * radius * MM_PER_CM - diameter).abs() <= EPS_COARSE),
        Surface::Plane | Surface::Other => false,
    }
}

fn thread_tolerance_used(surface: Surface, diameter: Option<f64>) -> bool {
    let Surface::Cone {
        ratio,
        sine,
        radius,
    } = surface
    else {
        return false;
    };
    let cylinder = sine.abs() <= EPS_EXACT;
    (ratio.is_finite() && ratio != 1.0)
        || (cylinder && sine != 0.0)
        || (cylinder && diameter.is_some_and(|diameter| 2.0 * radius * MM_PER_CM != diameter))
}

fn thread_ratio_nonfinite(surface: Surface) -> bool {
    matches!(surface, Surface::Cone { ratio, .. } if !ratio.is_finite())
}

pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    nodes: &[Node],
    operations: &mut Operations,
    inventory: &crate::feature::FeatureInventory,
) -> Result<(), CodecError> {
    if inventory.edge_inputs.faces.is_empty() {
        return Ok(());
    }
    let lookup = super::edge_selection::InventoryLookup::new(inventory);
    let (sources, properties, by_ordinal) =
        (&lookup.sources, &lookup.properties, &lookup.by_ordinal);
    for node in nodes {
        let (Some(Some(source)), Some(operation)) = (
            sources.get(&node.record).copied(),
            operations.get_mut(&node.record),
        ) else {
            continue;
        };
        if let Operation::Extrude { extent, .. } = operation {
            let sides = match extent.as_mut() {
                super::operation::Extent::One(side) | super::operation::Extent::Symmetric(side) => {
                    vec![side]
                }
                super::operation::Extent::Two { first, second } => vec![first, second],
            };
            for side in sides {
                let super::operation::Termination::ToFace {
                    native,
                    source: super::operation::FaceSelection::Item,
                } = &side.termination
                else {
                    continue;
                };
                let Some(Some(item)) = properties.get(native.as_str()) else {
                    continue;
                };
                let PmDcFeaturePropertyKind::FaceItem { index_references } = &item.kind else {
                    continue;
                };
                let [selector] = index_references.values() else {
                    continue;
                };
                let token = source.identity.segment_token.as_str();
                let Some(face) = inventory
                    .edge_inputs
                    .faces
                    .get(&(token.to_owned(), *selector))
                    .filter(|face| extrusion_face_admitted(face, item.identity.record_ordinal))
                else {
                    continue;
                };
                ctx.charge_entities(2, "project Inventor extrusion target face")?;
                side.termination =
                    super::operation::Termination::JoinedFace(FaceRead::Historical {
                        faces: vec![InputFace {
                            id: face_id(token, *selector)?,
                            selector: *selector,
                            sample: face.sample.clone(),
                        }],
                        unresolved: Vec::new(),
                        native: native.clone(),
                    });
            }
        }
        let Some(kind) = Kind::of(operation) else {
            continue;
        };
        let diameter = thread_diameter(operation);
        for operand in operation.faces_mut() {
            let FaceRead::Native(native) = &*operand else {
                continue;
            };
            let native = native.clone();
            let token = source.identity.segment_token.as_str();
            let Some(Some(collection)) = properties.get(native.as_str()) else {
                continue;
            };
            let property = |reference: PmDcReference| {
                by_ordinal
                    .get(&(token, reference.record_ordinal()?))?
                    .as_ref()
                    .copied()
            };
            let Some(operands) = selection_sources(collection, property) else {
                continue;
            };
            let mut faces = Vec::new();
            let mut unresolved = Vec::new();
            let mut owners = HashSet::new();
            let mut conflict = false;
            let admitted_count = match kind {
                Kind::Thread => operands.len() == 1,
                _ => true,
            };
            for (item, selector) in operands {
                let selected = inventory
                    .edge_inputs
                    .faces
                    .get(&(token.to_owned(), selector))
                    .filter(|face| face.item == item && face.form == SelectorForm::Naming)
                    .filter(|face| state_admitted(kind, face, source.header.source_index));
                match selected {
                    Some(face) => {
                        conflict |= !owners.insert(face.owner);
                        conflict |= kind == Kind::Thread
                            && !thread_surface_admitted(face.surface, diameter);
                        faces.push(InputFace {
                            sample: face.sample.clone().filter(|_| kind == Kind::Shell),
                            id: face_id(token, selector)?,
                            selector,
                        });
                    }
                    None => {
                        if let Some(Some(item)) = by_ordinal.get(&(token, item)) {
                            let id = item.id();
                            if !unresolved.contains(&id) {
                                unresolved.push(id);
                            }
                        }
                    }
                }
            }
            if conflict
                || faces.is_empty()
                || !admitted_count
                || (kind != Kind::MoveFace && !unresolved.is_empty())
            {
                continue;
            }
            let charge = 1_u64
                .checked_add(cadmpeg_core::decode::u64_from_index(faces.len()))
                .ok_or_else(|| {
                    CodecError::malformed("Inventor historical face entity charge overflow")
                })?;
            ctx.charge_entities(charge, "project Inventor historical faces")?;
            *operand = FaceRead::Historical {
                faces,
                unresolved,
                native,
            };
        }
    }
    Ok(())
}

fn extrusion_face_admitted(face: &SelectedFace, item: u32) -> bool {
    face.item == item
        && face.form == SelectorForm::Naming
        && face.sample.is_some()
        && state_admitted(Kind::Extrusion, face, 0)
}

fn state_admitted(kind: Kind, face: &SelectedFace, own_source: u32) -> bool {
    match face.state {
        0 => true,
        NAMING_STATE_MODIFIED if matches!(kind, Kind::Shell | Kind::Extrusion) => {
            face.owners.len() == 1
        }
        NAMING_STATE_MODIFIED => {
            (matches!(kind, Kind::Thicken | Kind::ThickenOffset)
                || (kind == Kind::MoveFace && face.schema == 42))
                && face.owners.len() == 1
                && !face.repeated_attribute
                && face.feature_sources.contains(&own_source)
        }
        _ => false,
    }
}

pub(crate) fn has_native_face(faces: &FaceRead) -> bool {
    match faces {
        FaceRead::Native(_) => true,
        FaceRead::Historical { unresolved, .. } => !unresolved.is_empty(),
        FaceRead::Empty => false,
    }
}

pub(crate) fn native_losses(operations: &Operations) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let move_count = operations
        .values()
        .filter(|operation| {
            matches!(operation, Operation::MoveFaces { faces, .. } if has_native_face(faces))
        })
        .count();
    let shell_count = operations
        .values()
        .filter(|operation| {
            matches!(operation, Operation::Shell { .. })
                && operation.all_faces().into_iter().any(has_native_face)
        })
        .count();
    let thread_count = operations
        .values()
        .filter(|operation| {
            matches!(operation, Operation::Thread { face: faces, .. } if has_native_face(faces))
        })
        .count();
    let delete_count = operations
        .values()
        .filter(|operation| {
            matches!(operation, Operation::DeleteFaces { faces } if has_native_face(faces))
        })
        .count();
    let mut notes = Vec::new();
    notes.extend(crate::loss::InventorLossCode::FeatureMoveFaceSelectionNative.counted(move_count, |count| format!("Retained {count} Move Face feature(s) with face operands that do not join exactly one stored face revision.")));
    notes.extend(crate::loss::InventorLossCode::FeatureShellOperandsNative.counted(shell_count, |count| format!("Retained native face selections on {count} Shell feature(s) whose removed or override faces do not join stored face revisions.")));
    notes.extend(crate::loss::InventorLossCode::FeatureThreadDefinitionPartial.counted(thread_count, |count| format!("Retained native face selections on {count} Thread feature(s) whose faces do not join stored face revisions.")));
    notes.extend(crate::loss::InventorLossCode::FeatureDeleteFaceOperandsNative.counted(delete_count, |count| format!("Retained native face selections on {count} Delete Face feature(s) whose faces do not join stored face revisions.")));
    for operation in operations.values() {
        for end in super::extrusion::terminations(operation) {
            if matches!(
                end,
                super::operation::Termination::ToFace {
                    source: super::operation::FaceSelection::Item,
                    ..
                }
            ) {
                notes.push(crate::loss::InventorLossCode::FeatureExtrusionTargetFaceNative.note(
                    "Extrusion target retains its face item as a native face selection; the stored selector does not identify the body face."));
            }
        }
    }
    notes
}

pub(crate) fn assumption_losses(
    operations: &Operations,
    inventory: &crate::feature::FeatureInventory,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let ids = |flag: fn(&SelectedFace) -> bool| {
        inventory
            .edge_inputs
            .faces
            .iter()
            .filter(|(_, face)| flag(face))
            .filter_map(|((token, source), _)| face_id(token, *source).ok())
            .collect::<Vec<_>>()
    };
    let joined = operations
        .values()
        .filter_map(|operation| {
            let faces = operation
                .all_faces()
                .into_iter()
                .flat_map(|operand| match operand {
                    FaceRead::Historical { faces, .. } => faces.iter(),
                    FaceRead::Empty | FaceRead::Native(_) => [].iter(),
                })
                .collect::<Vec<_>>();
            (!faces.is_empty()).then_some((operation, faces))
        })
        .collect::<Vec<_>>();
    let count = |ids: &[HistoricalFaceId]| {
        joined
            .iter()
            .filter(|(_, faces)| faces.iter().any(|face| ids.contains(&face.id)))
            .count()
    };
    let repeated = count(&ids(|face| face.repeated_attribute));
    let unshared = count(&ids(|face| face.unshared_family));
    let selecting = joined.len();
    let identical = count(&ids(|face| face.owners.len() > 1));
    let qualifier = count(&ids(|face| face.qualifier_assumed));
    let modified_ids = ids(|face| face.state == NAMING_STATE_MODIFIED);
    let modified = joined
        .iter()
        .filter(|(operation, faces)| {
            matches!(
                operation,
                Operation::Shell { .. } | Operation::Extrude { .. }
            ) && faces.iter().any(|face| modified_ids.contains(&face.id))
        })
        .count();
    let thread_count = |flag: &dyn Fn(Surface, Option<f64>) -> bool| {
        joined
            .iter()
            .filter(|(operation, faces)| {
                matches!(operation, Operation::Thread { .. })
                    && inventory
                        .edge_inputs
                        .faces
                        .iter()
                        .any(|((token, source), face)| {
                            flag(face.surface, thread_diameter(operation))
                                && face_id(token, *source)
                                    .is_ok_and(|id| faces.iter().any(|face| face.id == id))
                        })
            })
            .count()
    };
    let tolerated = thread_count(&thread_tolerance_used);
    let nonfinite = thread_count(&|surface, _| thread_ratio_nonfinite(surface));
    let mut notes = Vec::new();
    notes.extend(crate::loss::InventorLossCode::FeatureFaceJoinInputRevisionAssumed.counted(selecting, |selecting| format!("{selecting} face-selecting feature(s) keep historical face selections; the join does not establish the stored body state of a matched revision, so the selection assumes that the revision represents the input face of the feature.")));
    notes.extend(crate::loss::InventorLossCode::FeatureFaceJoinRepeatedAttribute.counted(repeated, |repeated| format!("{repeated} face-selecting feature(s) select a face through a matching attribute that repeats on its owner; the selection assumes that the copies state one selection.")));
    notes.extend(crate::loss::InventorLossCode::FeatureFaceJoinStateAssumed.counted(modified, |modified| format!("{modified} face-selecting feature(s) select a face through a selector with state 2; the selection assumes that the state does not change the matched face.")));
    notes.extend(crate::loss::InventorLossCode::FeatureFaceJoinUnsharedFamily.counted(unshared, |unshared| format!("{unshared} face-selecting feature(s) select a face with a generated-name family that shares no feature with the selector; the selection assumes that another family of the face identifies it.")));
    notes.extend(crate::loss::InventorLossCode::FeatureFaceJoinThreadRatioNonfinite.counted(nonfinite, |nonfinite| format!("{nonfinite} Thread feature(s) select a cone face whose stored axis ratio is not a finite number; the selection assumes that the face is a circular cone.")));
    notes.extend(crate::loss::InventorLossCode::FeatureFaceJoinThreadToleranceAssumed.counted(tolerated, |tolerated| format!("{tolerated} Thread feature(s) select a face within the tolerances of the cone axis ratio, the cylinder sine, or the stated diameter; the selection assumes that the difference is rounding.")));
    notes.extend(crate::loss::InventorLossCode::FeatureFaceJoinIdenticalOwners.counted(identical, |identical| format!("{identical} face-selecting feature(s) select a face through a selector pair with several matched owners of identical surface geometry; the selection takes the owner with the lowest entity index.")));
    notes.extend(crate::loss::InventorLossCode::FeatureFaceMatchQualifierAssumed.counted(qualifier, |qualifier| format!("{qualifier} face-selecting feature(s) select a face through a matching attribute whose last integer is not one; the selection assumes that the qualifier does not change the matched face.")));
    notes
}

#[cfg(test)]
mod tests;
