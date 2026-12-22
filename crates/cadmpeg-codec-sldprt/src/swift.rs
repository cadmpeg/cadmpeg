// SPDX-License-Identifier: Apache-2.0
//! Semantic PMI stored in the SWIFT GDT-analysis object graph.
#![warn(clippy::indexing_slicing, clippy::arithmetic_side_effects)]

use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use std::cell::Cell;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::num::NonZeroU32;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View, WorkBudget};
use cadmpeg_core::{nonblank_literal, CodecError};
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::codec_id;
use cadmpeg_ir::codec_name;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::parameter::{Deviations, Tolerance};
use cadmpeg_ir::ids::{EdgeId, FaceId, PmiId, VertexId};
use cadmpeg_ir::pmi::modifiers::{DatumModifier, DefinedAreaUnit, ToleranceModifier};
use cadmpeg_ir::pmi::zones::{ToleranceZone, ToleranceZoneForm};
use cadmpeg_ir::pmi::{
    DatumReference, GeometricToleranceKind, PmiAnnotation, PmiDefinition, PmiDimension,
    PmiDimensionKind as DimensionKind, PmiQuantity, PmiTarget, PmiValue,
};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, Length, NonNegativeReal, PositiveLength, PositiveReal};
use cadmpeg_ir::topology::{Body, Edge, Face, Vertex};
use cadmpeg_ir::units::FiniteVector;

use crate::container::ContainerScan;
use crate::records::FeatureHistory;

const EPS_SWIFT_RENDERED_NOMINAL_E7: f64 = 1.0e-7;
const EPS_SWIFT_RENDERED_NOMINAL_E6: f64 = 1.0e-6;
const EPS_SWIFT_APPROXIMATELY_EQUAL_E9: f64 = 1.0e-9;
const SWIFT_RENDERED_LENGTH_SCALES_MM: &[f64] = &[
    EPS_SWIFT_RENDERED_NOMINAL_E7,
    EPS_SWIFT_RENDERED_NOMINAL_E6,
    1.0e-3,
    0.0254,
    1.0,
    10.0,
    25.4,
    304.8,
    1000.0,
];

const ROOT_CLASS: &str = "PrizMetrik.GdtAnalysisSupport.GdtPart";
const ENTITY_TOKEN: &[u8] = b"\x06Entity";
// resource-cap: MAX_DEPTH = 2
const MAX_DEPTH: usize = 32;
/// Floor of the feature visits one projection may spend across all of its
/// feature walks.
const SWIFT_FEATURE_WALK_WORK: usize = 1 << 24;
/// Feature visits a projection may spend per feature and annotation of its
/// root, above [`SWIFT_FEATURE_WALK_WORK`].
const SWIFT_FEATURE_WALK_WORK_PER_ROW: usize = 1024;

/// The walk work of a projection over `rows` features and annotations, where
/// `None` means past `usize`.
fn swift_feature_walk_work_limit(rows: Option<usize>) -> usize {
    rows.and_then(|rows| rows.checked_mul(SWIFT_FEATURE_WALK_WORK_PER_ROW))
        .map_or(SWIFT_FEATURE_WALK_WORK, |work| {
            work.max(SWIFT_FEATURE_WALK_WORK)
        })
}
const DIAMETER_EQUIVALENCE_MM: f64 = 1.0e-5;

#[derive(Debug, Clone, PartialEq)]
struct Reference {
    id: String,
    class: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
struct ObjectSection {
    references: Vec<Reference>,
    entities: Vec<Entity>,
}

impl ObjectSection {
    /// Admits distinct references and their matching embedded entity prefix.
    fn new(references: Vec<Reference>, entities: Vec<Entity>) -> Result<Option<Self>, CodecError> {
        let mut ids = std::collections::HashSet::new();
        for reference in &references {
            if !ids.insert(reference.id.as_str()) {
                let message = format!("duplicate SWIFT object reference ID {}", reference.id);
                return Err(CodecError::Malformed(message));
            }
        }
        if entities.len() > references.len() {
            return Ok(None);
        }
        for (reference, entity) in references.iter().zip(&entities) {
            if !reference_matches_entity(reference, entity) {
                return Ok(None);
            }
        }
        Ok(Some(Self {
            references,
            entities,
        }))
    }
}

#[derive(Debug, Clone, PartialEq)]
struct RelatedObject {
    name: String,
    class: String,
    entity: Entity,
}

#[derive(Debug, Clone, PartialEq, Default)]
struct Entity {
    offset: usize,
    class: String,
    strings: BTreeMap<String, String>,
    integers: BTreeMap<String, i32>,
    doubles: BTreeMap<String, f64>,
    features: ObjectSection,
    annotations: ObjectSection,
    related: Vec<RelatedObject>,
}

/// Exact primary topology identities addressable by a SWIFT `CadIdentifier`.
///
/// Sequence suffixes use the active source's bridge, edge-use, and vertex-use
/// sequence fields before any emitted-arena suffix lookup. Supporting geometry
/// and boundary records are intentionally not indexed: a `CadRef` to one of
/// those records remains a source `ShapeAspect` until a primary identity is
/// available.
#[derive(Debug, Default, Clone)]
pub(crate) struct TopologyIdentityIndex {
    entries: BTreeMap<u64, Vec<PmiTarget>>,
    /// `Some(target)` is an unambiguous sequence-to-primary-topology binding.
    /// `None` records a known sequence with no emitted or unique target, so it
    /// cannot fall through to an unrelated primary arena suffix.
    sequence_targets: BTreeMap<u64, Option<PmiTarget>>,
}

#[derive(Clone, Copy)]
pub(crate) struct PrimaryTopology<'a> {
    pub bodies: &'a [Body],
    pub faces: &'a [Face],
    pub edges: &'a [Edge],
    pub vertices: &'a [Vertex],
}

impl TopologyIdentityIndex {
    /// Build an index from the emitted primary topology arenas.
    pub(crate) fn from_model(
        topology: PrimaryTopology<'_>,
        face_bridge_sequences: &[(u32, u32)],
        edge_use_sequences: &[(u32, u32)],
        vertex_use_sequences: &[(u32, u32)],
    ) -> Self {
        let PrimaryTopology {
            bodies,
            faces,
            edges,
            vertices,
        } = topology;
        let mut index = Self::default();
        for body in bodies {
            index.insert_primary_id(
                body.id.as_str(),
                PmiTarget::Body {
                    body: body.id.clone(),
                },
            );
        }
        for edge in edges {
            index.insert_primary_id(
                edge.id.as_str(),
                PmiTarget::Edge {
                    edge: edge.id.clone(),
                },
            );
        }
        for vertex in vertices {
            index.insert_primary_id(
                vertex.id.as_str(),
                PmiTarget::Vertex {
                    vertex: vertex.id.clone(),
                },
            );
        }
        let faces = AttributeIds::new(
            faces.iter().map(|face| &face.id),
            "sldprt:brep:face#",
            FaceId::as_str,
        );
        for &(sequence, attr) in face_bridge_sequences {
            let target = faces
                .get(attr)
                .cloned()
                .map(|face| PmiTarget::Face { face });
            index.insert_sequence_target(sequence, target);
        }
        let edges = AttributeIds::new(
            edges.iter().map(|edge| &edge.id),
            "sldprt:brep:edge#",
            EdgeId::as_str,
        );
        for &(sequence, attr) in edge_use_sequences {
            let target = edges
                .get(attr)
                .cloned()
                .map(|edge| PmiTarget::Edge { edge });
            index.insert_sequence_target(sequence, target);
        }
        let vertices = AttributeIds::new(
            vertices.iter().map(|vertex| &vertex.id),
            "sldprt:brep:vertex#",
            VertexId::as_str,
        );
        for &(sequence, attr) in vertex_use_sequences {
            let target = vertices
                .get(attr)
                .cloned()
                .map(|vertex| PmiTarget::Vertex { vertex });
            index.insert_sequence_target(sequence, target);
        }
        index
    }

    fn insert_sequence_target(&mut self, sequence: u32, target: Option<PmiTarget>) {
        if let Some(existing) = self.sequence_targets.get_mut(&u64::from(sequence)) {
            if existing.as_ref() != target.as_ref() {
                *existing = None;
            }
        } else {
            self.sequence_targets.insert(u64::from(sequence), target);
        }
    }

    fn insert_primary_id(&mut self, id: &str, target: PmiTarget) {
        let Some(suffix) = id.rsplit_once('#').map(|(_, suffix)| suffix) else {
            return;
        };
        let Ok(suffix) = suffix.parse::<u64>() else {
            return;
        };
        let entries = self.entries.entry(suffix).or_default();
        if !entries.contains(&target) {
            entries.push(target);
        }
    }

    fn resolve(&self, identifier: &str) -> Option<&PmiTarget> {
        let (lane, suffix) = identifier.rsplit_once(':')?;
        if lane.is_empty() || suffix.is_empty() {
            return None;
        }
        let suffix = suffix.parse::<u64>().ok()?;
        if let Some(target) = self.sequence_targets.get(&suffix) {
            return target.as_ref();
        }
        let targets = self.entries.get(&suffix)?;
        (targets.len() == 1).then(|| targets.first()).flatten()
    }
}

/// The ids of one arena by the attribute their key names: `<prefix><attr>`
/// exactly, or one `<prefix><attr>@<site>` where no exact id exists or every
/// site-qualified id is the same.
struct AttributeIds<'a, T> {
    by_attr: HashMap<u32, AttributeMatch<'a, T>>,
}

struct AttributeMatch<'a, T> {
    exact: Option<&'a T>,
    alternate: Option<(&'a str, &'a T)>,
    ambiguous: bool,
}

impl<'a, T> AttributeIds<'a, T> {
    fn new(
        ids: impl IntoIterator<Item = &'a T>,
        prefix: &str,
        as_str: impl Fn(&'a T) -> &'a str,
    ) -> Self {
        let mut by_attr = HashMap::<u32, AttributeMatch<'a, T>>::new();
        for id in ids {
            let name = as_str(id);
            let Some(key) = name.strip_prefix(prefix) else {
                continue;
            };
            let (digits, site) = key
                .split_once('@')
                .map_or((key, false), |(digits, _)| (digits, true));
            if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                continue;
            }
            let Ok(attr) = digits.parse::<u32>() else {
                continue;
            };
            if attr.to_string() != digits {
                continue;
            }
            let entry = by_attr.entry(attr).or_insert(AttributeMatch {
                exact: None,
                alternate: None,
                ambiguous: false,
            });
            if site {
                match entry.alternate {
                    Some((first, _)) if first != name => entry.ambiguous = true,
                    Some(_) => {}
                    None => entry.alternate = Some((name, id)),
                }
            } else {
                entry.exact = Some(id);
            }
        }
        Self { by_attr }
    }

    fn get(&self, attr: u32) -> Option<&'a T> {
        let entry = self.by_attr.get(&attr)?;
        if entry.ambiguous {
            entry.exact
        } else {
            entry.exact.or_else(|| entry.alternate.map(|(_, id)| id))
        }
    }
}

/// The features of one projection and the walk work they share.
struct FeatureIndex<'a> {
    entities: BTreeMap<&'a str, &'a Entity>,
    cyclic: BTreeSet<&'a str>,
    work: WorkBudget,
    work_limit: usize,
    depth_capped: Cell<usize>,
    work_capped: Cell<usize>,
}

impl<'a> FeatureIndex<'a> {
    #[cfg(test)]
    fn new(entities: BTreeMap<&'a str, &'a Entity>) -> Self {
        Self::with_work_limit(entities, SWIFT_FEATURE_WALK_WORK)
    }

    fn with_work_limit(entities: BTreeMap<&'a str, &'a Entity>, limit: usize) -> Self {
        Self {
            cyclic: cyclic_features(&entities),
            entities,
            work: WorkBudget::new(limit),
            work_limit: limit,
            depth_capped: Cell::new(0),
            work_capped: Cell::new(0),
        }
    }

    fn get(&self, id: &str) -> Option<&&'a Entity> {
        self.entities.get(id)
    }

    fn entry(&self, id: &str) -> Option<(&'a str, &'a Entity)> {
        self.entities
            .get_key_value(id)
            .map(|(id, feature)| (*id, *feature))
    }

    /// Counts a walk that stopped at a bound. Its result is unknown.
    fn record_cap(&self) {
        let counter = if self.work.exhausted() {
            &self.work_capped
        } else {
            &self.depth_capped
        };
        if let Some(count) = counter.get().checked_add(1) {
            counter.set(count);
        }
    }

    fn capped<T>(&self) -> Walk<T> {
        self.record_cap();
        Walk::Capped
    }

    fn caps(&self) -> WalkCaps {
        WalkCaps {
            depth: self.depth_capped.get(),
            work: self.work_capped.get(),
        }
    }
}

/// A feature-walk result, or `Capped` when the walk stopped at `MAX_DEPTH` or
/// at the projection's walk work and its result is unknown.
#[derive(Debug, Clone, PartialEq)]
enum Walk<T> {
    Done(T),
    Capped,
}

/// Feature walks of one projection that stopped at a bound, by bound.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct WalkCaps {
    depth: usize,
    work: usize,
}

impl WalkCaps {
    fn losses(self, work_limit: usize) -> Vec<LossNote> {
        let mut losses = Vec::new();
        if self.depth > 0 {
            losses.push(
                crate::loss::SldprtLossCode::PmiSwiftFeatureWalkCapped.note(format!(
                    "{} SWIFT feature walk(s) reached a feature only past MAX_DEPTH \
                     ({MAX_DEPTH}); the targets or nominal values they feed were left \
                     unresolved.",
                    self.depth
                )),
            );
        }
        if self.work > 0 {
            losses.push(
                crate::loss::SldprtLossCode::PmiSwiftFeatureWalkCapped.note(format!(
                    "{} SWIFT feature walk(s) stopped at the local work cap \
                     SWIFT_FEATURE_WALK_WORK ({work_limit}); the targets or \
                     nominal values they feed were left unresolved.",
                    self.work
                )),
            );
        }
        losses
    }
}

/// The depth each feature of one walk was expanded from. A feature is
/// expanded again only from a shallower depth: a deeper re-entry has less
/// room and reaches nothing the earlier expansion did not. A feature on the
/// current path is always shallower, so this also stops cycles.
#[derive(Default)]
struct WalkDepths<'a> {
    expanded: BTreeMap<&'a str, usize>,
    /// Whether the walk met an expanded feature again.
    shared: bool,
    /// Features met at `MAX_DEPTH`, where expansion stops.
    cut: Vec<&'a str>,
}

impl<'a> WalkDepths<'a> {
    /// The child depth when `id` should be expanded from `depth`.
    fn enter(&mut self, id: &'a str, depth: usize) -> Option<usize> {
        if self
            .expanded
            .get(id)
            .is_some_and(|expanded| *expanded <= depth)
        {
            self.shared = true;
            return None;
        }
        let Some(child_depth) = swift_child_depth(depth) else {
            self.cut.push(id);
            return None;
        };
        self.expanded.insert(id, depth);
        Some(child_depth)
    }

    /// Whether a feature met at `MAX_DEPTH` was never expanded, so the walk
    /// missed it.
    fn truncated(&self) -> bool {
        self.cut.iter().any(|id| !self.expanded.contains_key(id))
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct CycleNode {
    order: Option<usize>,
    low: usize,
    on_stack: bool,
}

fn lower_cycle_link(nodes: &mut [CycleNode], node: usize, low: usize) {
    if let Some(state) = nodes.get_mut(node) {
        state.low = state.low.min(low);
    }
}

/// Features on a reference cycle, a self-reference included, found by an
/// iterative Tarjan walk over child references.
fn cyclic_features<'a>(entities: &BTreeMap<&'a str, &'a Entity>) -> BTreeSet<&'a str> {
    let keys = entities.keys().copied().collect::<Vec<_>>();
    let positions = keys
        .iter()
        .enumerate()
        .map(|(position, key)| (*key, position))
        .collect::<BTreeMap<_, _>>();
    let children = entities
        .values()
        .map(|feature| {
            child_feature_ids(feature)
                .filter_map(|child| positions.get(child).copied())
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let no_children: &[usize] = &[];
    let mut nodes = vec![CycleNode::default(); keys.len()];
    let mut discovered = 0_usize;
    let mut stack = Vec::new();
    let mut cyclic = BTreeSet::new();
    for root in 0..keys.len() {
        if nodes.get(root).is_none_or(|node| node.order.is_some()) {
            continue;
        }
        let mut frames = Vec::new();
        let mut next = Some(root);
        loop {
            if let Some(node) = next.take() {
                let Some(state) = nodes.get_mut(node) else {
                    break;
                };
                *state = CycleNode {
                    order: Some(discovered),
                    low: discovered,
                    on_stack: true,
                };
                let Some(after) = discovered.checked_add(1) else {
                    break;
                };
                discovered = after;
                stack.push(node);
                let edges = children.get(node).map_or(no_children, Vec::as_slice);
                frames.push((node, edges.iter()));
            }
            let Some((node, edges)) = frames.last_mut() else {
                break;
            };
            let node = *node;
            if let Some(child) = edges.next().copied() {
                match nodes.get(child).copied() {
                    Some(CycleNode { order: None, .. }) => next = Some(child),
                    Some(CycleNode {
                        order: Some(order),
                        on_stack: true,
                        ..
                    }) => lower_cycle_link(&mut nodes, node, order),
                    _ => {}
                }
                continue;
            }
            frames.pop();
            let Some(state) = nodes.get(node).copied() else {
                break;
            };
            if let Some((parent, _)) = frames.last() {
                lower_cycle_link(&mut nodes, *parent, state.low);
            }
            if state.order != Some(state.low) {
                continue;
            }
            let mut members = Vec::new();
            while let Some(member) = stack.pop() {
                if let Some(member_state) = nodes.get_mut(member) {
                    member_state.on_stack = false;
                }
                members.push(member);
                if member == node {
                    break;
                }
            }
            let self_reference = children
                .get(node)
                .is_some_and(|edges| edges.contains(&node));
            if members.len() > 1 || self_reference {
                cyclic.extend(
                    members
                        .into_iter()
                        .filter_map(|member| keys.get(member).copied()),
                );
            }
        }
    }
    cyclic
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct RenderedDimension {
    kind: RenderedDimensionKind,
    value: PositiveReal,
    decimal_places: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct SphericalDiameterDisplay {
    multiplicity: Option<u32>,
    value: Option<PositiveReal>,
    decimal_places: Option<u32>,
}

struct SphericalDiameterTargetPair {
    owner_targets: Vec<PmiTarget>,
    peer_targets: Vec<PmiTarget>,
}

struct ScannedRoot {
    stream: cadmpeg_ir::StreamName,
    root: Entity,
    rendered_dimensions: Vec<RenderedDimension>,
    spherical_diameter_displays: Vec<SphericalDiameterDisplay>,
    presentation: presentation::Archive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RenderedDimensionKind {
    Diameter,
    Depth,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ImplicitNominal {
    Exact(PositiveReal),
    Rendered {
        kind: RenderedDimensionKind,
        geometry: PositiveReal,
    },
    RenderedOrExact {
        kind: RenderedDimensionKind,
        geometry: PositiveReal,
        exact: PositiveReal,
    },
}

/// Decode the unique GDT-analysis root carried by a SWIFT schema stream.
pub(crate) fn annotations(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    annotations: &mut Annotations,
    topology: Option<&TopologyIdentityIndex>,
    face_identities: &[(FaceId, crate::brep::PersistentFaceIdentity)],
    histories: &[FeatureHistory],
    losses: &mut Vec<LossNote>,
) -> Result<Vec<PmiAnnotation>, CodecError> {
    let Some(ScannedRoot {
        stream,
        root,
        rendered_dimensions,
        spherical_diameter_displays,
        presentation,
    }) = scan_root(ctx, scan)?
    else {
        return Ok(Vec::new());
    };
    let projection = project_with_spherical_diameter_displays(
        ctx,
        &root,
        topology,
        &rendered_dimensions,
        &spherical_diameter_displays,
        histories,
    )?;
    projection.append_losses(losses);
    let mut projected = projection.annotations;
    let (presentations, unresolved_displays) = presentation::annotations(
        &presentation,
        &root,
        &mut projected,
        face_identities,
        crate::container::declared_sw_version(scan)
            .and_then(|version| version.trim().parse::<u32>().ok()),
        losses,
    )?;
    if presentation.is_unframed() {
        losses.push(crate::loss::SldprtLossCode::PmiSwiftPresentationUnframed.note(
            "SWIFT geometric-tolerance displays are declared but their display list is not framed",
        ));
    }
    if unresolved_displays > 0 {
        losses.push(crate::loss::SldprtLossCode::PmiSwiftPresentationUnresolved.note(format!(
            "{unresolved_displays} SWIFT geometric-tolerance display(s) retain no established semantic annotation"
        )));
    }
    projected.extend(presentations);
    let positions_by_prefix =
        positions_by_id_prefix(projected.iter().map(|annotation| annotation.id.as_str()));
    for (reference, entity) in root
        .annotations
        .references
        .iter()
        .zip(&root.annotations.entities)
    {
        let Some(prefix) = pmi_id(&reference.id).map(|id| id.as_str().to_owned()) else {
            continue;
        };
        for annotation in positions_by_prefix
            .get(prefix.as_str())
            .into_iter()
            .flatten()
            .filter_map(|&position| projected.get(position))
        {
            crate::annotations::note(
                annotations,
                &annotation.id,
                &stream,
                u64_from_index(entity.offset),
                "swift_gdt_analysis",
                cadmpeg_ir::Exactness::ByteExact,
            )?;
        }
    }
    Ok(projected)
}

/// Positions of the ids that equal each key or continue it with `:`, in id
/// order.
fn positions_by_id_prefix<'a>(ids: impl Iterator<Item = &'a str>) -> HashMap<&'a str, Vec<usize>> {
    let mut positions = HashMap::<_, Vec<_>>::new();
    for (position, id) in ids.enumerate() {
        positions.entry(id).or_default().push(position);
        for (end, _) in id.match_indices(':') {
            if let Some(prefix) = id.get(..end) {
                positions.entry(prefix).or_default().push(position);
            }
        }
    }
    positions
}

pub(crate) fn unsupported_annotation_classes(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
) -> Result<BTreeMap<String, usize>, CodecError> {
    let Some(ScannedRoot {
        root,
        rendered_dimensions,
        ..
    }) = scan_root(ctx, scan)?
    else {
        let mut classes = BTreeMap::new();
        if has_root_marker(scan) {
            classes.insert("GdtAnalysisGraphUnresolved".to_owned(), 1);
        }
        return Ok(classes);
    };
    let mut classes = BTreeMap::new();
    if root.annotations.references.len() != root.annotations.entities.len() {
        classes.insert(
            "GdtAnalysisIncompleteAnnotationRoster".to_owned(),
            root.annotations
                .references
                .len()
                .abs_diff(root.annotations.entities.len()),
        );
        return Ok(classes);
    }
    Ok(project_with_topology(ctx, &root, None, &rendered_dimensions)?.unsupported)
}

fn has_root_marker(scan: &ContainerScan<'_>) -> bool {
    scan.sections().any(|section| {
        section
            .name()
            .is_some_and(|name| name.starts_with("SWIFT/") && name.contains("Schema"))
            && section
                .payload()
                .windows(ROOT_CLASS.len())
                .any(|window| window == ROOT_CLASS.as_bytes())
    })
}

fn scan_root(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
) -> Result<Option<ScannedRoot>, CodecError> {
    let mut root = None;
    for section in scan.sections().filter(|section| {
        section
            .name()
            .is_some_and(|name| name.starts_with("SWIFT/") && name.contains("Schema"))
    }) {
        let Some(entity) = parse_unique_root(ctx, section.payload())? else {
            continue;
        };
        let source_name = section.source_stream().as_str().to_owned();
        let source_name = cadmpeg_ir::StreamName::try_from(source_name)
            .map_err(|_| CodecError::malformed("invalid SWIFT source stream name"))?;
        let (rendered_dimensions, spherical_diameter_displays) =
            rendered_projections(section.payload());
        let presentation =
            presentation::parse(section.payload().get(..entity.offset).unwrap_or_default());
        let scanned = ScannedRoot {
            stream: source_name,
            root: entity,
            rendered_dimensions,
            spherical_diameter_displays,
            presentation,
        };
        if root.replace(scanned).is_some() {
            return Ok(None);
        }
    }
    Ok(root)
}

fn parse_unique_root(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
) -> Result<Option<Entity>, CodecError> {
    let mut parsed = None;
    for offset in memchr::memmem::find_iter(payload, ENTITY_TOKEN) {
        let Some(mut cursor) = View::over_retained(payload).child(offset, payload.len()) else {
            continue;
        };
        let Some(entity) = parse_entity(ctx, &mut cursor, 0)? else {
            continue;
        };
        if entity.class != ROOT_CLASS {
            continue;
        }
        if parsed.replace(entity).is_some() {
            return Ok(None);
        }
    }
    Ok(parsed)
}

/// The depth of the children of a SWIFT traversal at `depth`, or `None` when
/// `depth` is at the SWIFT nesting cap. The cap bounds one optional parse or
/// feature walk; the caller skips that item.
fn swift_child_depth(depth: usize) -> Option<usize> {
    depth.checked_add(1).filter(|child| *child <= MAX_DEPTH)
}

fn parse_entity(
    ctx: &DecodeContext<'_>,
    cursor: &mut View<'_>,
    depth: usize,
) -> Result<Option<Entity>, CodecError> {
    let offset = cursor.position();
    if pstr(cursor) != Some("Entity") {
        return Ok(None);
    }
    let Some(child_depth) = swift_child_depth(depth) else {
        return Ok(None);
    };
    let _depth_guard = ctx.enter_nested("parse SWIFT entity")?;
    let Some(class) = pstr(cursor) else {
        return Ok(None);
    };
    let class = class.to_owned();
    if pstr(cursor).is_none() || cursor.u32_le().is_none() {
        return Ok(None);
    }
    let mut entity = Entity {
        offset,
        class,
        ..Entity::default()
    };
    let mut seen_strings = false;
    let mut seen_integers = false;
    let mut seen_doubles = false;
    let mut seen_features = false;
    let mut seen_annotations = false;
    let mut seen_related = false;
    loop {
        let Some(section) = pstr(cursor) else {
            return Ok(None);
        };
        match section {
            "Strings" if !seen_strings => {
                seen_strings = true;
                let Some(values) = read_strings(cursor) else {
                    return Ok(None);
                };
                entity.strings = values;
            }
            "Integers" if !seen_integers => {
                seen_integers = true;
                let Some(values) = read_integers(cursor) else {
                    return Ok(None);
                };
                entity.integers = values;
            }
            "Doubles" if !seen_doubles => {
                seen_doubles = true;
                let Some(values) = read_doubles(cursor) else {
                    return Ok(None);
                };
                entity.doubles = values;
            }
            "Features" if !seen_features => {
                seen_features = true;
                let Some(values) = read_objects(ctx, cursor, "EndFeatures", child_depth)? else {
                    return Ok(None);
                };
                entity.features = values;
            }
            "Annotations" if !seen_annotations => {
                seen_annotations = true;
                let Some(values) = read_objects(ctx, cursor, "EndAnnotations", child_depth)? else {
                    return Ok(None);
                };
                entity.annotations = values;
            }
            "RelatedObjects" if !seen_related => {
                seen_related = true;
                let Some(values) = read_related(ctx, cursor, child_depth)? else {
                    return Ok(None);
                };
                entity.related = values;
            }
            "EndEntity" => return Ok(Some(entity)),
            _ => return Ok(None),
        }
    }
}

fn read_strings(cursor: &mut View<'_>) -> Option<BTreeMap<String, String>> {
    let count = cursor.u32_le()?;
    let count = cursor.counted(u64::from(count), 2)?.get();
    let mut values = BTreeMap::new();
    for _ in 0..count {
        let (Some(name), Some(value)) = (pstr(cursor), pstr(cursor)) else {
            return None;
        };
        if values.contains_key(name) {
            return None;
        }
        values.insert(name.to_owned(), value.to_owned());
    }
    (pstr(cursor) == Some("EndStrings")).then_some(values)
}

fn read_integers(cursor: &mut View<'_>) -> Option<BTreeMap<String, i32>> {
    let count = cursor.u32_le()?;
    let count = cursor.counted(u64::from(count), 5)?.get();
    let mut values = BTreeMap::new();
    for _ in 0..count {
        let (Some(name), Some(value)) = (pstr(cursor), cursor.i32_le()) else {
            return None;
        };
        if values.contains_key(name) {
            return None;
        }
        values.insert(name.to_owned(), value);
    }
    (pstr(cursor) == Some("EndIntegers")).then_some(values)
}

fn read_doubles(cursor: &mut View<'_>) -> Option<BTreeMap<String, f64>> {
    let count = cursor.u32_le()?;
    let count = cursor.counted(u64::from(count), 9)?.get();
    let mut values = BTreeMap::new();
    for _ in 0..count {
        let (Some(name), Some(value)) = (pstr(cursor), cursor.f64_le()) else {
            return None;
        };
        if values.contains_key(name) {
            return None;
        }
        values.insert(name.to_owned(), value);
    }
    (pstr(cursor) == Some("EndDoubles")).then_some(values)
}

fn read_objects(
    ctx: &DecodeContext<'_>,
    cursor: &mut View<'_>,
    end: &str,
    child_depth: usize,
) -> Result<Option<ObjectSection>, CodecError> {
    let Some(count) = cursor.u32_le() else {
        return Ok(None);
    };
    let Some(count) = cursor
        .counted(u64::from(count), 2)
        .map(cadmpeg_core::decode::BoundedCount::get)
    else {
        return Ok(None);
    };
    let mut references = Vec::new();
    for _ in 0..count {
        let (Some(id), Some(class)) = (pstr(cursor), pstr(cursor)) else {
            return Ok(None);
        };
        references.push(Reference {
            id: id.to_owned(),
            class: class.to_owned(),
        });
    }
    let mut entities = Vec::new();
    loop {
        let Some(next) = peek_pstr(cursor) else {
            return Ok(None);
        };
        if next != "Entity" {
            break;
        }
        if entities.len() >= references.len() {
            return Ok(None);
        }
        let Some(entity) = parse_entity(ctx, cursor, child_depth)? else {
            return Ok(None);
        };
        entities.push(entity);
    }
    if pstr(cursor) != Some(end) {
        return Ok(None);
    }
    ObjectSection::new(references, entities)
}

fn read_related(
    ctx: &DecodeContext<'_>,
    cursor: &mut View<'_>,
    child_depth: usize,
) -> Result<Option<Vec<RelatedObject>>, CodecError> {
    let Some(count) = cursor.u32_le() else {
        return Ok(None);
    };
    let Some(count) = cursor
        .counted(u64::from(count), 2)
        .map(cadmpeg_core::decode::BoundedCount::get)
    else {
        return Ok(None);
    };
    let mut descriptors = Vec::new();
    for _ in 0..count {
        let (Some(name), Some(class)) = (pstr(cursor), pstr(cursor)) else {
            return Ok(None);
        };
        descriptors.push((name.to_owned(), class.to_owned()));
    }
    let mut related = Vec::new();
    for (name, class) in descriptors {
        let Some(entity) = parse_entity(ctx, cursor, child_depth)? else {
            return Ok(None);
        };
        if class
            .split_once(',')
            .map_or(class.as_str(), |(name, _)| name)
            != entity.class
        {
            return Ok(None);
        }
        related.push(RelatedObject {
            name,
            class,
            entity,
        });
    }
    if pstr(cursor) != Some("EndRelatedObjects") {
        return Ok(None);
    }
    Ok(Some(related))
}

fn reference_matches_entity(reference: &Reference, entity: &Entity) -> bool {
    reference
        .class
        .split_once(',')
        .map_or(reference.class.as_str(), |(class, _)| class)
        == entity.class
}

fn pstr<'a>(cursor: &mut View<'a>) -> Option<&'a str> {
    let len = usize::from(cursor.u8()?);
    std::str::from_utf8(cursor.take(len)?).ok()
}

fn peek_pstr<'a>(cursor: &View<'a>) -> Option<&'a str> {
    let mut probe = *cursor;
    pstr(&mut probe)
}

#[cfg(test)]
fn project(root: &Entity) -> Vec<PmiAnnotation> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &cadmpeg_core::decode::DecodePolicy::service())
            .expect("empty root fits test policy");
    project_with_topology(&ctx, root, None, &[])
        .expect("test projection fits policy")
        .annotations
}

#[cfg(test)]
fn enrich_implicit_nominals(
    root: &Entity,
    rendered: &[RenderedDimension],
    annotations: &mut Vec<PmiAnnotation>,
) {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &cadmpeg_core::decode::DecodePolicy::service())
            .expect("empty root fits test policy");
    *annotations = project_with_topology(&ctx, root, None, rendered)
        .expect("test projection fits policy")
        .annotations;
}

#[derive(Default)]
struct AnnotationProjection {
    annotations: Vec<PmiAnnotation>,
    unsupported: BTreeMap<String, usize>,
    walk_caps: WalkCaps,
    walk_work_limit: usize,
    unresolved_implicit_nominals: usize,
    unresolved_position_targets: usize,
    inferred_spherical_diameter_targets: usize,
    unresolved_spherical_diameter_targets: usize,
}

impl AnnotationProjection {
    fn append_losses(&self, losses: &mut Vec<LossNote>) {
        losses.extend(self.walk_caps.losses(self.walk_work_limit));
        if self.unresolved_implicit_nominals > 0 {
            losses.push(
                crate::loss::SldprtLossCode::PmiSwiftImplicitNominalUnresolved.note(format!(
                    "{} SWIFT diameter dimensions have unresolved implicit nominal values.",
                    self.unresolved_implicit_nominals
                )),
            );
        }
        let unread_magnitudes = self
            .annotations
            .iter()
            .filter(|annotation| {
                matches!(
                    annotation.definition,
                    PmiDefinition::GeometricTolerance {
                        magnitude: None,
                        ..
                    }
                )
            })
            .count();
        if unread_magnitudes > 0 {
            losses.push(
                crate::loss::SldprtLossCode::PmiSwiftToleranceMagnitudeUnread.note(format!(
                    "{unread_magnitudes} SWIFT geometric tolerance(s) have no magnitude of at least 0; they were transferred without it."
                )),
            );
        }
        if self.unresolved_position_targets > 0 {
            losses.push(
                crate::loss::SldprtLossCode::PmiSwiftPositionTargetUnresolved.note(format!(
                    "Target ownership is unresolved for {} SWIFT position \
                     annotation(s); source ShapeAspect targets were retained.",
                    self.unresolved_position_targets
                )),
            );
        }
        if self.inferred_spherical_diameter_targets > 0 {
            losses.push(
                crate::loss::SldprtLossCode::PmiSwiftSphericalDiameterTargetCountTextEqualRadiusAssumed.note(
                    format!(
                        "Added a second sphere target to {} SWIFT annotation(s) under the unique count-text and equal-radius assumption.",
                        self.inferred_spherical_diameter_targets
                    ),
                ),
            );
        }
        if self.unresolved_spherical_diameter_targets > 0 {
            losses.push(
                crate::loss::SldprtLossCode::PmiSwiftSphericalDiameterTargetUnresolved.note(
                    format!(
                    "{} counted SWIFT spherical-diameter display(s) have unresolved target sets.",
                    self.unresolved_spherical_diameter_targets
                ),
                ),
            );
        }
    }
}

#[derive(Clone, Copy)]
enum AnnotationDisposition {
    Projected,
    Suppressed,
    Unsupported,
}

fn record_projection(
    unsupported: &mut BTreeMap<String, usize>,
    entity: &Entity,
    disposition: AnnotationDisposition,
) -> Result<(), CodecError> {
    match disposition {
        AnnotationDisposition::Projected | AnnotationDisposition::Suppressed => Ok(()),
        AnnotationDisposition::Unsupported => {
            let class = short_class(&entity.class);
            if let Some(count) = unsupported.get_mut(class) {
                *count = count.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("SWIFT unsupported annotation class count overflows")
                })?;
            } else {
                unsupported.insert(class.to_owned(), 1);
            }
            Ok(())
        }
    }
}

fn project_with_topology(
    ctx: &DecodeContext<'_>,
    root: &Entity,
    topology: Option<&TopologyIdentityIndex>,
    rendered: &[RenderedDimension],
) -> Result<AnnotationProjection, CodecError> {
    project_with_spherical_diameter_displays(ctx, root, topology, rendered, &[], &[])
}

fn project_with_spherical_diameter_displays(
    ctx: &DecodeContext<'_>,
    root: &Entity,
    topology: Option<&TopologyIdentityIndex>,
    rendered: &[RenderedDimension],
    spherical_diameter_displays: &[SphericalDiameterDisplay],
    histories: &[FeatureHistory],
) -> Result<AnnotationProjection, CodecError> {
    let feature_index = feature_index(root);
    project_with_feature_index_and_displays(
        ctx,
        root,
        topology,
        rendered,
        &feature_index,
        spherical_diameter_displays,
        histories,
    )
}

fn project_with_feature_index_and_displays(
    ctx: &DecodeContext<'_>,
    root: &Entity,
    topology: Option<&TopologyIdentityIndex>,
    rendered: &[RenderedDimension],
    feature_index: &FeatureIndex<'_>,
    spherical_diameter_displays: &[SphericalDiameterDisplay],
    histories: &[FeatureHistory],
) -> Result<AnnotationProjection, CodecError> {
    let (inferred_spherical_targets, mut unresolved_spherical_diameter_targets) =
        infer_spherical_diameter_targets(
            ctx,
            root,
            feature_index,
            topology,
            spherical_diameter_displays,
            histories,
        )?;
    if root.annotations.references.len() != root.annotations.entities.len() {
        return Ok(AnnotationProjection {
            unresolved_spherical_diameter_targets,
            ..AnnotationProjection::default()
        });
    }
    let mut datum_ids = BTreeMap::new();
    for (reference, entity) in root
        .annotations
        .references
        .iter()
        .zip(&root.annotations.entities)
    {
        if short_class(&entity.class) != "GdtDatum" || suppressed(entity) {
            continue;
        }
        let Some(id) = pmi_id(&reference.id) else {
            continue;
        };
        datum_ids.insert(reference.id.as_str(), id);
    }
    let mut projected = Vec::new();
    let mut unsupported = BTreeMap::new();
    let mut unresolved_implicit_nominals = 0usize;
    let mut unresolved_position_targets = 0usize;
    let mut inferred_spherical_diameter_targets = 0usize;
    for (reference, entity) in root
        .annotations
        .references
        .iter()
        .zip(&root.annotations.entities)
    {
        if short_class(&entity.class) != "GdtDatum" {
            continue;
        }
        let disposition = if suppressed(entity) {
            AnnotationDisposition::Suppressed
        } else if pmi_id(&reference.id).is_none() {
            AnnotationDisposition::Unsupported
        } else if let Some(annotation) =
            project_datum(ctx, reference, entity, feature_index, topology)?
        {
            projected.push(annotation);
            AnnotationDisposition::Projected
        } else {
            AnnotationDisposition::Unsupported
        };
        record_projection(&mut unsupported, entity, disposition)?;
    }
    let counterbores = Counterbores::new(root, feature_index);
    let mut datum_systems = BTreeMap::<_, PmiId>::new();
    for (reference, entity) in root
        .annotations
        .references
        .iter()
        .zip(&root.annotations.entities)
    {
        if short_class(&entity.class) == "GdtDatum" {
            continue;
        }
        if suppressed(entity) {
            record_projection(&mut unsupported, entity, AnnotationDisposition::Suppressed)?;
            continue;
        }
        let Some(id) = pmi_id(&reference.id) else {
            record_projection(&mut unsupported, entity, AnnotationDisposition::Unsupported)?;
            continue;
        };
        let mut unresolved_position_target = false;
        let disposition = if let Some(tolerance) = project_tolerance(entity, &datum_ids)? {
            let target_selection = if short_class(&entity.class) == "GdtPosition" {
                position_targets(ctx, entity, feature_index, topology)?
                    .map(|selection| (selection.targets, selection.unresolved))
            } else {
                targets(ctx, entity, feature_index, topology)?.map(|targets| (targets, false))
            };
            let Some((targets, unresolved)) = target_selection else {
                record_projection(&mut unsupported, entity, AnnotationDisposition::Unsupported)?;
                continue;
            };
            unresolved_position_target = unresolved;
            let datum_system = if tolerance.references.is_empty() {
                None
            } else {
                match datum_systems.entry(datum_system_key(&tolerance.references)) {
                    Entry::Occupied(existing) => Some(existing.get().clone()),
                    Entry::Vacant(entry) => {
                        let system_id = format!("{}:datum-system", id.as_str());
                        let system_id = PmiId::mint(system_id)
                            .map_err(|_| CodecError::malformed("invalid SWIFT datum-system ID"))?;
                        entry.insert(system_id.clone());
                        let datum_system = system_id.clone();
                        projected.push(PmiAnnotation {
                            unstated: None,
                            id: system_id,
                            name: None,
                            visible: None,
                            targets: Vec::new(),
                            definition: PmiDefinition::DatumSystem {
                                references: tolerance.references,
                            },
                            native_ref: None,
                            native_options: NativeOptions::new(),
                            source_settings: NativeOptions::new(),
                        });
                        Some(datum_system)
                    }
                }
            };
            let mut native_options = NativeOptions::new();
            let (defined_unit, defined_area_unit, defined_area_second_unit) =
                defined_area(entity, &mut native_options);
            let maximum_upper = maximum_tolerance(entity, tolerance.magnitude);
            let modifiers =
                tolerance_modifiers(entity, maximum_upper.is_some(), &mut native_options);
            projected.push(PmiAnnotation {
                unstated: None,
                id,
                name: object_name(entity),
                visible: None,
                targets: targets.into_iter().map(InstanceTarget::new).collect(),
                definition: PmiDefinition::GeometricTolerance {
                    tolerance: tolerance.kind,
                    magnitude: tolerance.magnitude,
                    defined_unit,
                    defined_area_unit,
                    defined_area_second_unit,
                    datum_system,
                    modifiers,
                    displacement: None,
                    maximum_upper,
                    composite_of: None,
                    zones: tolerance_zones(short_class(&entity.class), entity),
                },
                native_ref: None,
                native_options,
                source_settings: NativeOptions::new(),
            });
            if short_class(&entity.class) == "GdtCompositeSurfaceProfile" {
                if let Some(lower_tier) =
                    project_lower_profile_tier(ctx, reference, entity, feature_index, topology)?
                {
                    projected.push(lower_tier);
                }
            }
            AnnotationDisposition::Projected
        } else if let Some((annotation, inferred_spherical_target)) = project_dimension(
            ctx,
            DimensionSource {
                counterbores: &counterbores,
                reference,
                entity,
            },
            feature_index,
            topology,
            rendered,
            inferred_spherical_targets.get(reference.id.as_str()),
        )? {
            if inferred_spherical_target {
                inferred_spherical_diameter_targets = inferred_spherical_diameter_targets
                    .checked_add(1)
                    .ok_or_else(|| {
                        CodecError::malformed("SWIFT inferred sphere target count overflows")
                    })?;
                unresolved_spherical_diameter_targets = unresolved_spherical_diameter_targets
                    .checked_sub(1)
                    .ok_or_else(|| {
                        CodecError::malformed("SWIFT unresolved sphere target count underflows")
                    })?;
            }
            if unresolved_implicit_diameter(entity, &annotation) {
                unresolved_implicit_nominals =
                    unresolved_implicit_nominals.checked_add(1).ok_or_else(|| {
                        CodecError::malformed("SWIFT unresolved nominal count overflows")
                    })?;
            }
            projected.push(annotation);
            AnnotationDisposition::Projected
        } else {
            AnnotationDisposition::Unsupported
        };
        record_projection(&mut unsupported, entity, disposition)?;
        if unresolved_position_target && matches!(disposition, AnnotationDisposition::Projected) {
            record_unresolved_position_target(&mut unresolved_position_targets)?;
        }
    }
    Ok(AnnotationProjection {
        annotations: projected,
        unsupported,
        walk_caps: feature_index.caps(),
        walk_work_limit: feature_index.work_limit,
        unresolved_implicit_nominals,
        unresolved_position_targets,
        inferred_spherical_diameter_targets,
        unresolved_spherical_diameter_targets,
    })
}

fn record_unresolved_position_target(count: &mut usize) -> Result<(), CodecError> {
    *count = count.checked_add(1).ok_or_else(|| {
        CodecError::malformed("SWIFT unresolved compound-hole target count overflows")
    })?;
    Ok(())
}

fn unresolved_implicit_diameter(entity: &Entity, annotation: &PmiAnnotation) -> bool {
    short_class(&entity.class) == "GdtDiameter"
        && matches!(
            &annotation.definition,
            PmiDefinition::Dimension(dimension)
                if (dimension.dimension == DimensionKind::Diameter
                    || dimension.dimension == DimensionKind::SphericalDiameter)
                    && dimension.nominal.is_none()
        )
}

/// The equality of `references`, as an ordered key. The written form stands
/// for a modifier, which holds a length and has no order.
fn datum_system_key(references: &[DatumReference]) -> Vec<(PmiId, NonZeroU32, String)> {
    references
        .iter()
        .map(|reference| {
            let DatumReference {
                datum,
                precedence,
                modifiers,
            } = reference;
            (datum.clone(), *precedence, format!("{modifiers:?}"))
        })
        .collect()
}

/// A root's unsuppressed counterbores in source order, keyed by the features
/// each one applies to other than its cylinder.
struct Counterbores<'a>(BTreeMap<BTreeSet<&'a str>, Vec<&'a Entity>>);

impl<'a> Counterbores<'a> {
    fn new(root: &'a Entity, feature_index: &FeatureIndex<'_>) -> Self {
        let mut by_context = BTreeMap::<_, Vec<_>>::new();
        for candidate in &root.annotations.entities {
            if suppressed(candidate) || short_class(&candidate.class) != "GdtCounterBore" {
                continue;
            }
            if let Some(context) = direct_feature_context(candidate, feature_index, "GdtCylinder") {
                by_context.entry(context).or_default().push(candidate);
            }
        }
        Self(by_context)
    }

    fn applied_to(&self, context: &BTreeSet<&'a str>) -> &[&'a Entity] {
        self.0.get(context).map_or(&[], Vec::as_slice)
    }
}

fn project_datum(
    ctx: &DecodeContext<'_>,
    reference: &Reference,
    entity: &Entity,
    feature_index: &FeatureIndex<'_>,
    topology: Option<&TopologyIdentityIndex>,
) -> Result<Option<PmiAnnotation>, CodecError> {
    let identification = entity
        .strings
        .get("DatumIdentifier")
        .and_then(|value| cadmpeg_core::text::NonBlankString::new(value.clone()));
    let Some(targets) = targets(ctx, entity, feature_index, topology)? else {
        return Ok(None);
    };
    let Some(id) = pmi_id(&reference.id) else {
        return Ok(None);
    };
    let name = object_name(entity);
    Ok(
        (short_class(&entity.class) == "GdtDatum").then_some(PmiAnnotation {
            unstated: None,
            id,
            name,
            visible: None,
            targets: targets.into_iter().map(InstanceTarget::new).collect(),
            definition: PmiDefinition::Datum { identification },
            native_ref: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        }),
    )
}

struct ProjectedTolerance {
    kind: GeometricToleranceKind,
    magnitude: Option<cadmpeg_ir::pmi::PmiMagnitude>,
    references: Vec<DatumReference>,
}

/// The tolerance zones a tolerance record states: a `GdtPosition` whose
/// `ZoneType` is 2 has a spherical zone.
fn tolerance_zones(class: &str, entity: &Entity) -> Vec<ToleranceZone> {
    if class != "GdtPosition" || entity.integers.get("ZoneType") != Some(&2) {
        return Vec::new();
    }
    vec![ToleranceZone {
        form: ToleranceZoneForm::Spherical,
        projections: Vec::new(),
    }]
}

fn project_tolerance(
    entity: &Entity,
    datum_ids: &BTreeMap<&str, PmiId>,
) -> Result<Option<ProjectedTolerance>, CodecError> {
    let Some(kind) = tolerance_kind(short_class(&entity.class)) else {
        return Ok(None);
    };
    let magnitude = entity
        .doubles
        .get("Tolerance")
        .copied()
        .and_then(length_magnitude);
    let Some(references) = datum_references(entity, datum_ids)? else {
        return Ok(None);
    };
    Ok(Some(ProjectedTolerance {
        kind,
        magnitude,
        references,
    }))
}

fn length_magnitude(value: f64) -> Option<cadmpeg_ir::pmi::PmiMagnitude> {
    NonNegativeReal::new(value)
        .map(|value| cadmpeg_ir::pmi::PmiMagnitude::from_parts(value, PmiQuantity::Length))
}

fn project_lower_profile_tier(
    ctx: &DecodeContext<'_>,
    reference: &Reference,
    entity: &Entity,
    feature_index: &FeatureIndex<'_>,
    topology: Option<&TopologyIdentityIndex>,
) -> Result<Option<PmiAnnotation>, CodecError> {
    let Some(magnitude) = entity.doubles.get("ToleranceLowerTier") else {
        return Ok(None);
    };
    let Some(id) = pmi_id(&reference.id) else {
        return Ok(None);
    };
    let Some(targets) = targets(ctx, entity, feature_index, topology)? else {
        return Ok(None);
    };
    let upper = id.clone();
    let id = format!("{}:lower-tier", id.as_str());
    let id = PmiId::mint(id).map_err(|_| CodecError::malformed("invalid SWIFT lower-tier ID"))?;
    Ok(Some(PmiAnnotation {
        unstated: None,
        id,
        name: None,
        visible: None,
        targets: targets.into_iter().map(InstanceTarget::new).collect(),
        definition: PmiDefinition::GeometricTolerance {
            tolerance: GeometricToleranceKind::SurfaceProfile,
            magnitude: length_magnitude(*magnitude),
            defined_unit: None,
            defined_area_unit: None,
            defined_area_second_unit: None,
            datum_system: None,
            modifiers: Vec::new(),
            displacement: None,
            maximum_upper: None,
            composite_of: Some(upper),
            zones: Vec::new(),
        },
        native_ref: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

#[derive(Clone, Copy)]
struct DimensionSource<'a> {
    counterbores: &'a Counterbores<'a>,
    reference: &'a Reference,
    entity: &'a Entity,
}

fn infer_spherical_diameter_targets(
    ctx: &DecodeContext<'_>,
    root: &Entity,
    feature_index: &FeatureIndex<'_>,
    topology: Option<&TopologyIdentityIndex>,
    displays: &[SphericalDiameterDisplay],
    histories: &[FeatureHistory],
) -> Result<(BTreeMap<String, SphericalDiameterTargetPair>, usize), CodecError> {
    let unresolved_display_count = displays
        .iter()
        .filter(|display| display.multiplicity.is_some_and(|count| count > 1))
        .count();
    let mut inferred = BTreeMap::new();
    let [raw_display] = displays else {
        return Ok((inferred, unresolved_display_count));
    };
    if unresolved_display_count == 0 || raw_display.multiplicity != Some(2) {
        return Ok((inferred, unresolved_display_count));
    }
    let history_displays = history_spherical_diameter_displays(histories);
    let [display] = history_displays.as_slice() else {
        return Ok((inferred, unresolved_display_count));
    };
    if display.multiplicity != Some(2) {
        return Ok((inferred, unresolved_display_count));
    }
    let Some(display_value) = display.value else {
        return Ok((inferred, unresolved_display_count));
    };
    let Some(decimal_places) = display.decimal_places else {
        return Ok((inferred, unresolved_display_count));
    };
    match (raw_display.value, raw_display.decimal_places) {
        (None, None) => {}
        (Some(raw_value), Some(raw_places))
            if raw_places == decimal_places
                && approximately_equal(raw_value.get(), display_value.get()) => {}
        _ => return Ok((inferred, unresolved_display_count)),
    }
    let Some(topology) = topology else {
        return Ok((inferred, unresolved_display_count));
    };
    if root.features.references.len() != root.features.entities.len()
        || root.annotations.references.len() != root.annotations.entities.len()
        || has_duplicate_reference_ids(&root.features.references)
        || has_duplicate_reference_ids(&root.annotations.references)
    {
        return Ok((inferred, unresolved_display_count));
    }

    let mut direct_dimensions = Vec::new();
    let mut ambiguous_sphere_dimensions = false;
    for (annotation_reference, annotation) in root
        .annotations
        .references
        .iter()
        .zip(&root.annotations.entities)
    {
        if !reference_matches_entity(annotation_reference, annotation)
            || short_class(&annotation.class) != "GdtDiameter"
            || suppressed(annotation)
        {
            continue;
        }
        let declared_sphere_owner = annotation
            .features
            .references
            .iter()
            .any(|owner_reference| {
                let class = owner_reference
                    .class
                    .split_once(',')
                    .map_or(owner_reference.class.as_str(), |(class, _)| class);
                short_class(class) == "GdtSphere"
            });
        let mut sphere_owners =
            annotation
                .features
                .references
                .iter()
                .filter_map(|owner_reference| {
                    let owner = feature_index.get(&owner_reference.id).copied()?;
                    (short_class(&owner.class) == "GdtSphere").then_some((owner_reference, owner))
                });
        let Some((owner_reference, owner)) = sphere_owners.next() else {
            if declared_sphere_owner {
                ambiguous_sphere_dimensions = true;
            }
            continue;
        };
        if sphere_owners.next().is_some() {
            ambiguous_sphere_dimensions = true;
            continue;
        }
        if annotation.features.references.len() != 1
            || !reference_matches_entity(owner_reference, owner)
            || suppressed(owner)
        {
            ambiguous_sphere_dimensions = true;
            continue;
        }
        direct_dimensions.push((annotation_reference, annotation, owner_reference, owner));
    }
    if ambiguous_sphere_dimensions {
        return Ok((inferred, unresolved_display_count));
    }
    let [(annotation_reference, annotation, owner_reference, owner)] = direct_dimensions.as_slice()
    else {
        return Ok((inferred, unresolved_display_count));
    };
    let Some(owner_radius) = nominal_radius(owner, "NomSphere") else {
        return Ok((inferred, unresolved_display_count));
    };
    let Some(sphere_diameter) = PositiveReal::new(owner_radius.get() * 2.0) else {
        return Ok((inferred, unresolved_display_count));
    };
    let Some(source_nominal) = annotation
        .doubles
        .get("Nominal")
        .copied()
        .and_then(FiniteReal::new)
    else {
        return Ok((inferred, unresolved_display_count));
    };
    let has_explicit_nominal = source_nominal.get() != 0.0
        || annotation
            .integers
            .get("Dimension")
            .is_some_and(|dimension| *dimension != 0);
    let semantic_diameter = if has_explicit_nominal {
        PositiveReal::new(source_nominal.get())
    } else {
        let counterbores = Counterbores::new(root, feature_index);
        implicit_dimension_nominal(ctx, &counterbores, annotation, feature_index, &[])?
            .and_then(|nominal| PositiveReal::new(nominal.get()))
    };
    let Some(semantic_diameter) = semantic_diameter else {
        return Ok((inferred, unresolved_display_count));
    };
    if !approximately_equal(semantic_diameter.get(), sphere_diameter.get())
        || !display_value_normalizes_to(display_value, decimal_places, semantic_diameter)
    {
        return Ok((inferred, unresolved_display_count));
    }

    let matching_spheres = root
        .features
        .references
        .iter()
        .zip(&root.features.entities)
        .filter(|(reference, feature)| {
            short_class(&feature.class) == "GdtSphere"
                && reference_matches_entity(reference, feature)
                && !suppressed(feature)
                && nominal_radius(feature, "NomSphere")
                    .is_some_and(|radius| approximately_equal(radius.get(), owner_radius.get()))
        })
        .collect::<Vec<_>>();
    if matching_spheres.len() != 2 {
        return Ok((inferred, unresolved_display_count));
    }
    let matching_ids = matching_spheres
        .iter()
        .map(|(reference, _)| reference.id.as_str())
        .collect::<BTreeSet<_>>();
    if matching_ids.len() != 2 || !matching_ids.contains(owner_reference.id.as_str()) {
        return Ok((inferred, unresolved_display_count));
    }
    let Some((peer_reference, peer)) = matching_spheres
        .iter()
        .find(|(reference, _)| reference.id != owner_reference.id)
    else {
        return Ok((inferred, unresolved_display_count));
    };
    let Some(owner_targets) = resolved_sphere_face_targets(
        ctx,
        owner_reference,
        feature_index.get(&owner_reference.id).copied(),
        feature_index,
        topology,
    )?
    else {
        return Ok((inferred, unresolved_display_count));
    };
    let Some(peer_targets) =
        resolved_sphere_face_targets(ctx, peer_reference, Some(peer), feature_index, topology)?
    else {
        return Ok((inferred, unresolved_display_count));
    };
    let Some(owner_target_keys) = concrete_face_target_keys(&owner_targets) else {
        return Ok((inferred, unresolved_display_count));
    };
    let Some(peer_target_keys) = concrete_face_target_keys(&peer_targets) else {
        return Ok((inferred, unresolved_display_count));
    };
    if !owner_target_keys.is_disjoint(&peer_target_keys) {
        return Ok((inferred, unresolved_display_count));
    }
    inferred.insert(
        annotation_reference.id.clone(),
        SphericalDiameterTargetPair {
            owner_targets,
            peer_targets,
        },
    );
    Ok((inferred, unresolved_display_count))
}

fn has_duplicate_reference_ids(references: &[Reference]) -> bool {
    let mut ids = BTreeSet::new();
    references
        .iter()
        .any(|reference| !ids.insert(reference.id.as_str()))
}

fn resolved_sphere_face_targets(
    ctx: &DecodeContext<'_>,
    reference: &Reference,
    feature: Option<&Entity>,
    feature_index: &FeatureIndex<'_>,
    topology: &TopologyIdentityIndex,
) -> Result<Option<Vec<PmiTarget>>, CodecError> {
    let Some(feature) = feature else {
        return Ok(None);
    };
    if !reference_matches_entity(reference, feature)
        || short_class(&feature.class) != "GdtSphere"
        || suppressed(feature)
    {
        return Ok(None);
    }
    let mut entity = Entity::default();
    entity.features.references.push(reference.clone());
    let Some(targets) = targets(ctx, &entity, feature_index, Some(topology))? else {
        return Ok(None);
    };
    if concrete_face_target_keys(&targets).is_some() {
        Ok(Some(targets))
    } else {
        Ok(None)
    }
}

fn project_dimension(
    ctx: &DecodeContext<'_>,
    source: DimensionSource<'_>,
    feature_index: &FeatureIndex<'_>,
    topology: Option<&TopologyIdentityIndex>,
    rendered: &[RenderedDimension],
    inferred_spherical_target_pair: Option<&SphericalDiameterTargetPair>,
) -> Result<Option<(PmiAnnotation, bool)>, CodecError> {
    let DimensionSource {
        counterbores,
        reference,
        entity,
    } = source;
    let Some(dimension) = dimension_kind(short_class(&entity.class), entity, feature_index) else {
        return Ok(None);
    };
    let quantity = dimension_quantity(&dimension);
    let Some(source_nominal) = entity
        .doubles
        .get("Nominal")
        .copied()
        .and_then(FiniteReal::new)
    else {
        return Ok(None);
    };
    let explicit_nominal = Some(source_nominal).filter(|value| {
        value.get() != 0.0
            || entity
                .integers
                .get("Dimension")
                .is_some_and(|dimension| *dimension != 0)
    });
    let implicit_nominal = if explicit_nominal.is_none() {
        implicit_dimension_nominal(ctx, counterbores, entity, feature_index, rendered)?
    } else {
        None
    };
    let nominal = explicit_nominal.or(implicit_nominal);
    let deviations = match (
        deviation(entity, nominal, "LowerLimit", "MinusTolerance"),
        deviation(entity, nominal, "UpperLimit", "PlusTolerance"),
    ) {
        (Some(lower), Some(upper)) => Some(Deviations { lower, upper }),
        _ => None,
    };
    let equal_deviations = deviations
        .as_ref()
        .filter(|deviations| deviations.lower.get() == deviations.upper.get())
        .cloned();
    let tolerance = deviations
        .filter(|_| equal_deviations.is_none())
        .map(Tolerance::Deviations);
    let Some(id) = pmi_id(&reference.id) else {
        return Ok(None);
    };
    let Some(PositionTargetSelection {
        mut targets,
        first_side,
        unresolved: _,
    }) = target_walk(ctx, entity, feature_index, topology, false)?
    else {
        return Ok(None);
    };
    let inferred_spherical_target = (dimension == DimensionKind::SphericalDiameter)
        .then_some(inferred_spherical_target_pair)
        .flatten()
        .is_some_and(|pair| append_inferred_spherical_targets(&mut targets, pair));
    let mut dimension = PmiDimension::new(dimension);
    dimension.nominal =
        nominal.map(|value| Dimension::Literal(PmiValue::from_parts(value, quantity)));
    dimension.tolerance = tolerance;
    dimension.first_side = first_side
        .filter(|_| {
            matches!(
                short_class(&entity.class),
                "GdtDistanceBetween" | "GdtAngleBetween"
            )
        })
        .and_then(|first| u32::try_from(first).ok())
        .and_then(NonZeroU32::new);
    let places = entity.integers.get("BlockToleranceDecimalPlaces").copied();
    dimension.decimals = places.and_then(|places| u8::try_from(places).ok());
    let mut annotation = PmiAnnotation::new(
        id,
        targets.into_iter().map(InstanceTarget::new).collect(),
        PmiDefinition::Dimension(dimension),
    );
    annotation.name = object_name(entity);
    if let Some(Deviations { lower, upper }) = equal_deviations {
        for (key, value) in [
            (cadmpeg_ir::codec_name!("sldprt:lower_deviation"), lower),
            (cadmpeg_ir::codec_name!("sldprt:upper_deviation"), upper),
        ] {
            annotation
                .native_options
                .insert(key, measure_option(PmiValue::from_parts(value, quantity)));
        }
    }
    Ok(Some((annotation, inferred_spherical_target)))
}

fn append_inferred_spherical_targets(
    targets: &mut Vec<PmiTarget>,
    pair: &SphericalDiameterTargetPair,
) -> bool {
    let Some(actual_owner_targets) = concrete_face_target_keys(targets) else {
        return false;
    };
    let Some(expected_owner_targets) = concrete_face_target_keys(&pair.owner_targets) else {
        return false;
    };
    let Some(peer_targets) = concrete_face_target_keys(&pair.peer_targets) else {
        return false;
    };
    if actual_owner_targets != expected_owner_targets
        || !actual_owner_targets.is_disjoint(&peer_targets)
    {
        return false;
    }
    let mut seen = targets
        .iter()
        .map(PmiTargetKey::from_target)
        .collect::<BTreeSet<_>>();
    let old_len = targets.len();
    for target in &pair.peer_targets {
        push_target_once(targets, &mut seen, target.clone());
    }
    targets.len() > old_len
}

fn concrete_face_target_keys(targets: &[PmiTarget]) -> Option<BTreeSet<PmiTargetKey>> {
    if targets.is_empty() {
        return None;
    }
    let mut keys = BTreeSet::new();
    for target in targets {
        if !matches!(target, PmiTarget::Face { .. })
            || !keys.insert(PmiTargetKey::from_target(target))
        {
            return None;
        }
    }
    Some(keys)
}

fn implicit_dimension_nominal(
    ctx: &DecodeContext<'_>,
    counterbores: &Counterbores<'_>,
    entity: &Entity,
    feature_index: &FeatureIndex<'_>,
    rendered: &[RenderedDimension],
) -> Result<Option<FiniteReal>, CodecError> {
    let source =
        match short_class(&entity.class) {
            "GdtDiameter" => diameter_nominal(ctx, counterbores, entity, feature_index)?,
            "GdtDepth" => depth_nominal(ctx, counterbores, entity, feature_index)?,
            "GdtWidth" => {
                width_from_applied_geometry(ctx, entity, feature_index)?.map(ImplicitNominal::Exact)
            }
            "GdtRadius" => radius_from_applied_geometry(ctx, entity, feature_index)?
                .map(ImplicitNominal::Exact),
            "GdtLength" => length_from_applied_geometry(ctx, entity, feature_index)?
                .map(ImplicitNominal::Exact),
            "GdtDistanceBetween" => {
                directional_distance(ctx, entity, feature_index)?.map(ImplicitNominal::Exact)
            }
            "GdtCounterBore" => {
                counterbore_from_direct_geometry(entity, feature_index).map(ImplicitNominal::Exact)
            }
            "GdtCounterSinkDiameter" => {
                countersink_diameter_from_direct_geometry(entity, feature_index)
                    .map(ImplicitNominal::Exact)
            }
            "GdtCounterSinkAngle" => countersink_angle_from_direct_geometry(entity, feature_index)
                .map(ImplicitNominal::Exact),
            _ => None,
        };
    let Some(source) = source else {
        return Ok(None);
    };
    Ok(match source {
        ImplicitNominal::Exact(value) => Some(FiniteReal::from(value)),
        ImplicitNominal::Rendered { kind, geometry } => entity
            .integers
            .get("BlockToleranceDecimalPlaces")
            .copied()
            .and_then(|value| u32::try_from(value).ok())
            .filter(|value| *value <= 9)
            .and_then(|decimal_places| rendered_nominal(geometry, decimal_places, kind, rendered)),
        ImplicitNominal::RenderedOrExact {
            kind,
            geometry,
            exact,
        } => entity
            .integers
            .get("BlockToleranceDecimalPlaces")
            .copied()
            .and_then(|value| u32::try_from(value).ok())
            .filter(|value| *value <= 9)
            .and_then(|decimal_places| rendered_nominal(geometry, decimal_places, kind, rendered))
            .or(Some(FiniteReal::from(exact))),
    })
}

fn measure_option(value: PmiValue) -> NativeOption {
    match value.quantity {
        PmiQuantity::Length => NativeOption::Length(Dimension::Literal(
            cadmpeg_ir::scalar::Length::from_assigned_real(value.value),
        )),
        PmiQuantity::Angle => NativeOption::Angle(Dimension::Literal(
            cadmpeg_ir::scalar::Angle::from_assigned_real(value.value),
        )),
        PmiQuantity::Ratio | PmiQuantity::Area => {
            NativeOption::Real(Dimension::Literal(value.value))
        }
    }
}

fn dimension_quantity(dimension: &DimensionKind) -> PmiQuantity {
    dimension.quantity().unwrap_or(PmiQuantity::Length)
}

fn diameter_from_applied_geometry(
    ctx: &DecodeContext<'_>,
    annotation: &Entity,
    feature_index: &FeatureIndex<'_>,
) -> Result<Option<PositiveReal>, CodecError> {
    let Walk::Done(contributors) = diameter_contributors(ctx, annotation, feature_index)? else {
        return Ok(None);
    };
    Ok(unique_diameter(contributors.into_iter()))
}

fn directional_distance(
    ctx: &DecodeContext<'_>,
    annotation: &Entity,
    feature_index: &FeatureIndex<'_>,
) -> Result<Option<PositiveReal>, CodecError> {
    if annotation.integers.get("ComputeAnswerBy") != Some(&0)
        || annotation.integers.get("Direction") != Some(&4)
        || annotation.integers.get("NormalTo") != Some(&1)
    {
        return Ok(None);
    }
    let Some(transform) = unique_related(annotation, "NominalTransform") else {
        return Ok(None);
    };
    if !identity_transform(&transform.entity) {
        return Ok(None);
    }
    let Some(direction_entity) = unique_related(annotation, "DirectionVector") else {
        return Ok(None);
    };
    let Some(direction) = vector(&direction_entity.entity, ["I", "J", "K"]) else {
        return Ok(None);
    };
    let [direction_i, direction_j, direction_k] = direction.get();
    if !approximately_equal(direction_i.hypot(direction_j).hypot(direction_k), 1.0) {
        return Ok(None);
    }
    if let Some(length) =
        closed_slot_feature_size_distance(ctx, annotation, feature_index, direction.get())?
    {
        return Ok(Some(length));
    }
    let [first, second] = annotation.features.references.as_slice() else {
        return Ok(None);
    };
    let Some(first) = location_projection(ctx, &first.id, feature_index, direction.get())? else {
        return Ok(None);
    };
    let Some(second) = location_projection(ctx, &second.id, feature_index, direction.get())? else {
        return Ok(None);
    };
    Ok(PositiveReal::new((second.get() - first.get()).abs()))
}

fn closed_slot_feature_size_distance(
    ctx: &DecodeContext<'_>,
    annotation: &Entity,
    feature_index: &FeatureIndex<'_>,
    direction: [f64; 3],
) -> Result<Option<PositiveReal>, CodecError> {
    if annotation.integers.get("FeatureFosUsage") != Some(&2)
        || annotation.integers.get("OriginFeatureFosUsage") != Some(&2)
    {
        return Ok(None);
    }
    let Some((cylinder_id, cylinder, slot_id, slot)) = (|| {
        let [first_reference, second_reference] = annotation.features.references.as_slice() else {
            return None;
        };
        let first = feature_index.get(first_reference.id.as_str())?;
        let second = feature_index.get(second_reference.id.as_str())?;
        Some(
            match (short_class(&first.class), short_class(&second.class)) {
                ("GdtCylinder", "GdtCompoundClosedSlot3D") => (
                    first_reference.id.as_str(),
                    *first,
                    second_reference.id.as_str(),
                    *second,
                ),
                ("GdtCompoundClosedSlot3D", "GdtCylinder") => (
                    second_reference.id.as_str(),
                    *second,
                    first_reference.id.as_str(),
                    *first,
                ),
                _ => return None,
            },
        )
    })() else {
        return Ok(None);
    };
    if feature_reaches(ctx, slot_id, cylinder_id, feature_index)? != Walk::Done(true) {
        return Ok(None);
    }
    Ok((|| {
        let slot_geometry = &unique_related(slot, "NomClosedSlot")?.entity;
        let cylinder_geometry = &unique_related(cylinder, "NomCylinder")?.entity;
        let length = PositiveReal::new(slot_geometry.doubles.get("Length").copied()?)?;
        let width = PositiveReal::new(slot_geometry.doubles.get("Width").copied()?)?;
        let radius = PositiveReal::new(cylinder_geometry.doubles.get("R").copied()?)?;
        if length <= width || !diameters_equivalent(radius.get() * 2.0, width.get()) {
            return None;
        }
        let [slot_normal_i, slot_normal_j, slot_normal_k] =
            vector(slot_geometry, ["I", "J", "K"])?.get();
        let [longitude_i, longitude_j, longitude_k] =
            vector(slot_geometry, ["LongitudeI", "LongitudeJ", "LongitudeK"])?.get();
        let [slot_x, slot_y, slot_z] = vector(slot_geometry, ["X", "Y", "Z"])?.get();
        let [axis_i, axis_j, axis_k] = vector(cylinder_geometry, ["I", "J", "K"])?.get();
        let [cylinder_x, cylinder_y, cylinder_z] =
            vector(cylinder_geometry, ["X", "Y", "Z"])?.get();
        let [direction_i, direction_j, direction_k] = direction;
        if !approximately_equal(slot_normal_i.hypot(slot_normal_j).hypot(slot_normal_k), 1.0)
            || !approximately_equal(longitude_i.hypot(longitude_j).hypot(longitude_k), 1.0)
            || !approximately_equal(axis_i.hypot(axis_j).hypot(axis_k), 1.0)
            || !approximately_equal(
                (slot_normal_i * axis_i + slot_normal_j * axis_j + slot_normal_k * axis_k).abs(),
                1.0,
            )
            || !approximately_equal(
                slot_normal_i * longitude_i
                    + slot_normal_j * longitude_j
                    + slot_normal_k * longitude_k,
                0.0,
            )
            || !approximately_equal(
                (longitude_i * direction_i + longitude_j * direction_j + longitude_k * direction_k)
                    .abs(),
                1.0,
            )
        {
            return None;
        }
        let displacement_x = cylinder_x - slot_x;
        let displacement_y = cylinder_y - slot_y;
        let displacement_z = cylinder_z - slot_z;
        let displacement_norm = displacement_x.hypot(displacement_y).hypot(displacement_z);
        let longitudinal = displacement_x * longitude_i
            + displacement_y * longitude_j
            + displacement_z * longitude_k;
        (approximately_equal(displacement_norm, longitudinal.abs())
            && approximately_equal(longitudinal.abs(), (length.get() - width.get()) / 2.0))
        .then_some(length)
    })())
}

/// Whether `target` is a child reference within `MAX_DEPTH` below `id`.
fn feature_reaches(
    ctx: &DecodeContext<'_>,
    id: &str,
    target: &str,
    feature_index: &FeatureIndex<'_>,
) -> Result<Walk<bool>, CodecError> {
    let mut depths = WalkDepths::default();
    Ok(
        match reach_feature(ctx, id, target, feature_index, &mut depths, 0)? {
            Some(true) => Walk::Done(true),
            Some(false) if !depths.truncated() => Walk::Done(false),
            Some(false) | None => feature_index.capped(),
        },
    )
}

/// `None` when the walk work ran out before `target` was found.
fn reach_feature<'a>(
    ctx: &DecodeContext<'_>,
    id: &str,
    target: &str,
    feature_index: &FeatureIndex<'a>,
    depths: &mut WalkDepths<'a>,
    depth: usize,
) -> Result<Option<bool>, CodecError> {
    if !feature_index.work.charge() {
        return Ok(None);
    }
    let Some((id, feature)) = feature_index.entry(id) else {
        return Ok(Some(false));
    };
    let Some(child_depth) = depths.enter(id, depth) else {
        return Ok(Some(false));
    };
    let _depth = ctx.enter_nested("traverse SWIFT feature reachability")?;
    for child in child_feature_ids(feature) {
        if child == target {
            return Ok(Some(true));
        }
        match reach_feature(ctx, child, target, feature_index, depths, child_depth)? {
            Some(false) => {}
            reached => return Ok(reached),
        }
    }
    Ok(Some(false))
}

fn identity_transform(transform: &Entity) -> bool {
    [
        ("R1C1", 1.0),
        ("R1C2", 0.0),
        ("R1C3", 0.0),
        ("R2C1", 0.0),
        ("R2C2", 1.0),
        ("R2C3", 0.0),
        ("R3C1", 0.0),
        ("R3C2", 0.0),
        ("R3C3", 1.0),
        ("X", 0.0),
        ("Y", 0.0),
        ("Z", 0.0),
    ]
    .into_iter()
    .all(|(name, expected)| {
        transform
            .doubles
            .get(name)
            .is_some_and(|value| *value == expected)
    })
}

fn location_projection(
    ctx: &DecodeContext<'_>,
    id: &str,
    feature_index: &FeatureIndex<'_>,
    direction: [f64; 3],
) -> Result<Option<FiniteReal>, CodecError> {
    let Some(feature) = feature_index.get(id) else {
        return Ok(None);
    };
    Ok(match short_class(&feature.class) {
        "GdtPlane" | "GdtIntersectPlane" | "GdtBestfitPlane" => {
            plane_projection(feature, direction)
        }
        "GdtCylinder" => axis_projection(feature, "NomCylinder", direction),
        "GdtCone" => axis_projection(feature, "NomCone", direction),
        "GdtCompoundHole" => {
            let Walk::Done(projections) =
                collect_rotational_projections(ctx, id, feature_index, direction)?
            else {
                return Ok(None);
            };
            unique_measurement(projections.into_iter())
        }
        _ => None,
    })
}

fn plane_projection(feature: &Entity, direction: [f64; 3]) -> Option<FiniteReal> {
    let plane = &unique_related(feature, "NomPlane")?.entity;
    let [normal_i, normal_j, normal_k] = vector(plane, ["I", "J", "K"])?.get();
    let [point_x, point_y, point_z] = vector(plane, ["X", "Y", "Z"])?.get();
    let [direction_i, direction_j, direction_k] = direction;
    if !approximately_equal(normal_i.hypot(normal_j).hypot(normal_k), 1.0)
        || !approximately_equal(
            (normal_i * direction_i + normal_j * direction_j + normal_k * direction_k).abs(),
            1.0,
        )
    {
        return None;
    }
    FiniteReal::new(point_x * direction_i + point_y * direction_j + point_z * direction_k)
}

fn axis_projection(feature: &Entity, geometry: &str, direction: [f64; 3]) -> Option<FiniteReal> {
    let axis = &unique_related(feature, geometry)?.entity;
    let [axis_i, axis_j, axis_k] = vector(axis, ["I", "J", "K"])?.get();
    let [point_x, point_y, point_z] = vector(axis, ["X", "Y", "Z"])?.get();
    let [direction_i, direction_j, direction_k] = direction;
    if !approximately_equal(axis_i.hypot(axis_j).hypot(axis_k), 1.0)
        || !approximately_equal(
            axis_i * direction_i + axis_j * direction_j + axis_k * direction_k,
            0.0,
        )
    {
        return None;
    }
    FiniteReal::new(point_x * direction_i + point_y * direction_j + point_z * direction_k)
}

fn collect_rotational_projections(
    ctx: &DecodeContext<'_>,
    id: &str,
    feature_index: &FeatureIndex<'_>,
    direction: [f64; 3],
) -> Result<Walk<Vec<FiniteReal>>, CodecError> {
    collect_leaves(
        ctx,
        id,
        feature_index,
        "scan SWIFT rotational features",
        |feature| match short_class(&feature.class) {
            "GdtCylinder" => axis_projection(feature, "NomCylinder", direction),
            "GdtCone" => axis_projection(feature, "NomCone", direction),
            _ => None,
        },
    )
}

/// Values of the first features below `id` that `leaf` measures, in
/// first-visit order. A feature `leaf` does not measure is expanded.
fn collect_leaves<T>(
    ctx: &DecodeContext<'_>,
    id: &str,
    feature_index: &FeatureIndex<'_>,
    operation: &'static str,
    leaf: impl Fn(&Entity) -> Option<T>,
) -> Result<Walk<Vec<T>>, CodecError> {
    let mut collector = LeafCollector {
        feature_index,
        depths: WalkDepths::default(),
        operation,
        leaf,
        values: Vec::new(),
    };
    if !collector.collect(ctx, id, 0)? || collector.depths.truncated() {
        return Ok(feature_index.capped());
    }
    Ok(Walk::Done(collector.values))
}

struct LeafCollector<'w, 'a, T, F> {
    feature_index: &'w FeatureIndex<'a>,
    depths: WalkDepths<'a>,
    operation: &'static str,
    leaf: F,
    values: Vec<T>,
}

impl<T, F: Fn(&Entity) -> Option<T>> LeafCollector<'_, '_, T, F> {
    /// False when the walk work ran out.
    fn collect(
        &mut self,
        ctx: &DecodeContext<'_>,
        id: &str,
        depth: usize,
    ) -> Result<bool, CodecError> {
        if !self.feature_index.work.charge() {
            return Ok(false);
        }
        let Some((id, feature)) = self.feature_index.entry(id) else {
            return Ok(true);
        };
        let Some(child_depth) = self.depths.enter(id, depth) else {
            return Ok(true);
        };
        let _depth = ctx.enter_nested(self.operation)?;
        if let Some(value) = (self.leaf)(feature) {
            self.values.push(value);
            return Ok(true);
        }
        for child in child_feature_ids(feature) {
            if !self.collect(ctx, child, child_depth)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

fn diameter_nominal(
    ctx: &DecodeContext<'_>,
    counterbores: &Counterbores<'_>,
    annotation: &Entity,
    feature_index: &FeatureIndex<'_>,
) -> Result<Option<ImplicitNominal>, CodecError> {
    let direct = diameter_from_applied_geometry(ctx, annotation, feature_index)?;
    let geometry = if direct.is_some() {
        direct
    } else {
        hole_diameter_excluding_counterbore(ctx, counterbores, annotation, feature_index)?
    };
    if let Some(geometry) = geometry {
        return Ok(Some(ImplicitNominal::RenderedOrExact {
            kind: RenderedDimensionKind::Diameter,
            geometry,
            exact: geometry,
        }));
    }
    Ok(None)
}

fn hole_diameter_excluding_counterbore(
    ctx: &DecodeContext<'_>,
    counterbores: &Counterbores<'_>,
    annotation: &Entity,
    feature_index: &FeatureIndex<'_>,
) -> Result<Option<PositiveReal>, CodecError> {
    let mut context = BTreeSet::new();
    for reference in &annotation.features.references {
        context.insert(reference.id.as_str());
    }
    if context.is_empty() {
        return Ok(None);
    }
    let mut counterbore_diameter: Option<PositiveReal> = None;
    for candidate in counterbores.applied_to(&context) {
        let Some(value) = counterbore_from_direct_geometry(candidate, feature_index) else {
            continue;
        };
        if let Some(first) = counterbore_diameter {
            if !approximately_equal(value.get(), first.get()) {
                return Ok(None);
            }
        } else {
            counterbore_diameter = Some(value);
        }
    }
    let Some(counterbore_diameter) = counterbore_diameter else {
        return Ok(None);
    };
    let Walk::Done(contributors) = diameter_contributors(ctx, annotation, feature_index)? else {
        return Ok(None);
    };
    let mut removed_counterbore = false;
    let remaining = contributors.into_iter().filter(|value| {
        if diameters_equivalent(value.get(), counterbore_diameter.get()) {
            removed_counterbore = true;
            false
        } else {
            true
        }
    });
    let remaining_diameter = unique_diameter(remaining);
    Ok(removed_counterbore.then_some(remaining_diameter).flatten())
}

fn diameter_contributors(
    ctx: &DecodeContext<'_>,
    annotation: &Entity,
    feature_index: &FeatureIndex<'_>,
) -> Result<Walk<Vec<PositiveReal>>, CodecError> {
    let mut values = Vec::new();
    for reference in &annotation.features.references {
        let Walk::Done(found) = collect_diameter_contributors(ctx, &reference.id, feature_index)?
        else {
            return Ok(Walk::Capped);
        };
        values.extend(found);
    }
    Ok(Walk::Done(values))
}

fn collect_diameter_contributors(
    ctx: &DecodeContext<'_>,
    id: &str,
    feature_index: &FeatureIndex<'_>,
) -> Result<Walk<Vec<PositiveReal>>, CodecError> {
    collect_leaves(
        ctx,
        id,
        feature_index,
        "scan SWIFT diameter features",
        |feature| {
            let radius = match short_class(&feature.class) {
                "GdtCylinder" => nominal_radius(feature, "NomCylinder"),
                "GdtSphere" => nominal_radius(feature, "NomSphere"),
                _ => None,
            };
            radius.and_then(|radius| PositiveReal::new(radius.get() * 2.0))
        },
    )
}

fn depth_from_applied_geometry(
    ctx: &DecodeContext<'_>,
    annotation: &Entity,
    feature_index: &FeatureIndex<'_>,
) -> Result<Option<PositiveReal>, CodecError> {
    measurement_from_applied_geometry(annotation, |id| depth_for_feature(ctx, id, feature_index))
}

fn depth_nominal(
    ctx: &DecodeContext<'_>,
    counterbores: &Counterbores<'_>,
    annotation: &Entity,
    feature_index: &FeatureIndex<'_>,
) -> Result<Option<ImplicitNominal>, CodecError> {
    if annotation
        .integers
        .get("IsThreadDepth")
        .is_some_and(|value| *value != 0)
    {
        return Ok(thread_depth_from_direct_geometry(annotation, feature_index)
            .map(ImplicitNominal::Exact));
    }
    if let Some(exact) = direct_cylinder_depth(annotation, feature_index) {
        return Ok(Some(ImplicitNominal::RenderedOrExact {
            kind: RenderedDimensionKind::Depth,
            geometry: exact,
            exact,
        }));
    }
    if let Some(exact) = counterbore_depth_from_sibling(counterbores, annotation, feature_index) {
        return Ok(Some(ImplicitNominal::RenderedOrExact {
            kind: RenderedDimensionKind::Depth,
            geometry: exact,
            exact,
        }));
    }
    Ok(
        depth_from_applied_geometry(ctx, annotation, feature_index)?.map(|geometry| {
            ImplicitNominal::Rendered {
                kind: RenderedDimensionKind::Depth,
                geometry,
            }
        }),
    )
}

fn counterbore_depth_from_sibling(
    counterbores: &Counterbores<'_>,
    annotation: &Entity,
    feature_index: &FeatureIndex<'_>,
) -> Option<PositiveReal> {
    let plane = unique_direct_feature(annotation, feature_index, "GdtPlane")?;
    let context = direct_feature_context(annotation, feature_index, "GdtPlane")?;
    let mut first: Option<PositiveReal> = None;
    for candidate in counterbores.applied_to(&context) {
        let Some(cylinder) = unique_direct_feature(candidate, feature_index, "GdtCylinder") else {
            continue;
        };
        if !plane_terminates_cylinder(plane, cylinder) {
            continue;
        }
        let Some(value) = nominal_cylinder_depth(cylinder) else {
            continue;
        };
        if let Some(prior) = first {
            if !approximately_equal(value.get(), prior.get()) {
                return None;
            }
        } else {
            first = Some(value);
        }
    }
    first
}

fn unique_direct_feature<'a>(
    annotation: &Entity,
    feature_index: &FeatureIndex<'a>,
    class: &str,
) -> Option<&'a Entity> {
    let mut candidates = annotation
        .features
        .references
        .iter()
        .filter_map(|reference| feature_index.get(reference.id.as_str()).copied())
        .filter(|feature| short_class(&feature.class) == class);
    let feature = candidates.next()?;
    candidates.next().is_none().then_some(feature)
}

fn direct_feature_context<'a>(
    annotation: &'a Entity,
    feature_index: &FeatureIndex<'_>,
    operation_class: &str,
) -> Option<BTreeSet<&'a str>> {
    let mut context = BTreeSet::new();
    for reference in &annotation.features.references {
        if feature_index
            .get(reference.id.as_str())
            .is_some_and(|feature| short_class(&feature.class) == operation_class)
        {
            continue;
        }
        context.insert(reference.id.as_str());
    }
    (!context.is_empty()).then_some(context)
}

fn plane_terminates_cylinder(plane_feature: &Entity, cylinder_feature: &Entity) -> bool {
    let Some(plane) = unique_related(plane_feature, "NomPlane").map(|object| &object.entity) else {
        return false;
    };
    let Some(origin) = unique_related(plane_feature, "NomOrigin").map(|object| &object.entity)
    else {
        return false;
    };
    let Some(cylinder) =
        unique_related(cylinder_feature, "NomCylinder").map(|object| &object.entity)
    else {
        return false;
    };
    let Some(bottom) = unique_related(cylinder_feature, "NomBottom").map(|object| &object.entity)
    else {
        return false;
    };
    let Some([plane_i, plane_j, plane_k]) = vector(plane, ["I", "J", "K"]).map(FiniteVector::get)
    else {
        return false;
    };
    let Some([plane_x, plane_y, plane_z]) = vector(plane, ["X", "Y", "Z"]).map(FiniteVector::get)
    else {
        return false;
    };
    let Some([origin_x, origin_y, origin_z]) =
        vector(origin, ["X", "Y", "Z"]).map(FiniteVector::get)
    else {
        return false;
    };
    let Some([axis_x, axis_y, axis_z]) = vector(cylinder, ["I", "J", "K"]).map(FiniteVector::get)
    else {
        return false;
    };
    let Some([bottom_x, bottom_y, bottom_z]) =
        vector(bottom, ["X", "Y", "Z"]).map(FiniteVector::get)
    else {
        return false;
    };
    approximately_equal(plane_i.hypot(plane_j).hypot(plane_k), 1.0)
        && approximately_equal(axis_x.hypot(axis_y).hypot(axis_z), 1.0)
        && approximately_equal(
            (plane_i * axis_x + plane_j * axis_y + plane_k * axis_z).abs(),
            1.0,
        )
        && approximately_equal(
            (origin_x - plane_x) * plane_i
                + (origin_y - plane_y) * plane_j
                + (origin_z - plane_z) * plane_k,
            0.0,
        )
        && approximately_equal(origin_x, bottom_x)
        && approximately_equal(origin_y, bottom_y)
        && approximately_equal(origin_z, bottom_z)
}

fn direct_cylinder_depth(
    annotation: &Entity,
    feature_index: &FeatureIndex<'_>,
) -> Option<PositiveReal> {
    measurement_from_direct_features(
        annotation,
        feature_index,
        "GdtCylinder",
        nominal_cylinder_depth,
    )
}

fn thread_depth_from_direct_geometry(
    annotation: &Entity,
    feature_index: &FeatureIndex<'_>,
) -> Option<PositiveReal> {
    measurement_from_direct_features(annotation, feature_index, "GdtCylinder", |feature| {
        feature
            .integers
            .get("IsThreaded")
            .is_some_and(|value| *value != 0)
            .then(|| {
                feature
                    .doubles
                    .get("ThreadDepth")
                    .copied()
                    .and_then(PositiveReal::new)
            })
            .flatten()
    })
}

fn width_from_applied_geometry(
    ctx: &DecodeContext<'_>,
    annotation: &Entity,
    feature_index: &FeatureIndex<'_>,
) -> Result<Option<PositiveReal>, CodecError> {
    measurement_from_applied_geometry(annotation, |id| width_for_feature(ctx, id, feature_index))
}

fn radius_from_applied_geometry(
    ctx: &DecodeContext<'_>,
    annotation: &Entity,
    feature_index: &FeatureIndex<'_>,
) -> Result<Option<PositiveReal>, CodecError> {
    measurement_from_applied_geometry(annotation, |id| radius_for_feature(ctx, id, feature_index))
}

fn length_from_applied_geometry(
    ctx: &DecodeContext<'_>,
    annotation: &Entity,
    feature_index: &FeatureIndex<'_>,
) -> Result<Option<PositiveReal>, CodecError> {
    measurement_from_applied_geometry(annotation, |id| length_for_feature(ctx, id, feature_index))
}

fn counterbore_from_direct_geometry(
    annotation: &Entity,
    feature_index: &FeatureIndex<'_>,
) -> Option<PositiveReal> {
    measurement_from_direct_features(annotation, feature_index, "GdtCylinder", |feature| {
        PositiveReal::new(nominal_radius(feature, "NomCylinder")?.get() * 2.0)
    })
}

fn countersink_diameter_from_direct_geometry(
    annotation: &Entity,
    feature_index: &FeatureIndex<'_>,
) -> Option<PositiveReal> {
    measurement_from_direct_features(
        annotation,
        feature_index,
        "GdtCone",
        nominal_cone_top_diameter,
    )
}

fn countersink_angle_from_direct_geometry(
    annotation: &Entity,
    feature_index: &FeatureIndex<'_>,
) -> Option<PositiveReal> {
    measurement_from_direct_features(annotation, feature_index, "GdtCone", nominal_cone_angle)
}

fn measurement_from_applied_geometry(
    annotation: &Entity,
    mut measurement: impl FnMut(&str) -> Result<Walk<Option<PositiveReal>>, CodecError>,
) -> Result<Option<PositiveReal>, CodecError> {
    let mut first: Option<PositiveReal> = None;
    for reference in &annotation.features.references {
        let Walk::Done(value) = measurement(&reference.id)? else {
            return Ok(None);
        };
        let Some(value) = value else {
            continue;
        };
        if let Some(prior) = first {
            if !approximately_equal(value.get(), prior.get()) {
                return Ok(None);
            }
        } else {
            first = Some(value);
        }
    }
    Ok(first)
}

fn measurement_from_direct_features(
    annotation: &Entity,
    feature_index: &FeatureIndex<'_>,
    class: &str,
    measurement: impl Fn(&Entity) -> Option<PositiveReal>,
) -> Option<PositiveReal> {
    let candidates = annotation
        .features
        .references
        .iter()
        .filter_map(|reference| feature_index.get(reference.id.as_str()).copied())
        .filter(|feature| short_class(&feature.class) == class)
        .filter_map(measurement);
    unique_measurement(candidates)
}

fn rendered_nominal(
    raw_mm: PositiveReal,
    decimal_places: u32,
    kind: RenderedDimensionKind,
    rendered_dimensions: &[RenderedDimension],
) -> Option<FiniteReal> {
    let exponent = i32::try_from(decimal_places).ok()?;
    let precision = 10.0_f64.powi(exponent);
    let mut candidate: Option<FiniteReal> = None;
    let mut ambiguous = false;
    for scale in SWIFT_RENDERED_LENGTH_SCALES_MM {
        let rendered = (raw_mm.get() / scale * precision).round() / precision;
        for value in rendered_dimensions
            .iter()
            .filter(|value| value.kind == kind && value.decimal_places == decimal_places)
        {
            if approximately_equal(value.value.get(), rendered) {
                let measured = FiniteReal::new(value.value.get() * scale)?;
                if let Some(first) = candidate {
                    ambiguous |= !approximately_equal(measured.get(), first.get());
                } else {
                    candidate = Some(measured);
                }
            }
        }
    }
    if ambiguous {
        None
    } else {
        candidate
    }
}

fn rendered_projections(payload: &[u8]) -> (Vec<RenderedDimension>, Vec<SphericalDiameterDisplay>) {
    const STRING_MARKER: &[u8] = &[0xff, 0xfe, 0xff];
    let mut dimensions = Vec::new();
    let mut spherical_diameters = Vec::new();
    for (offset, bytes) in payload.windows(STRING_MARKER.len()).enumerate() {
        if bytes != STRING_MARKER {
            continue;
        }
        let Some(length_offset) = offset.checked_add(STRING_MARKER.len()) else {
            continue;
        };
        let Some(units) = payload.get(length_offset).map(|count| usize::from(*count)) else {
            continue;
        };
        if !(1..=128).contains(&units) {
            continue;
        }
        let Some(start) = length_offset.checked_add(1) else {
            continue;
        };
        let mut text = String::new();
        if decode_rendered_utf16(payload, start, units, &mut text).is_none() {
            continue;
        }
        dimensions.extend(rendered_dimension_literals(&text));
        spherical_diameters.extend(spherical_diameter_display_literals(&text));
    }
    (dimensions, spherical_diameters)
}

fn history_spherical_diameter_displays(
    histories: &[FeatureHistory],
) -> Vec<SphericalDiameterDisplay> {
    histories
        .iter()
        .flat_map(|history| {
            history
                .features
                .iter()
                .filter(|feature| !feature.suppressed)
        })
        .flat_map(|feature| feature.parameters.values())
        .flat_map(|text| spherical_diameter_display_literals(text))
        .collect()
}

fn spherical_diameter_display_literals(text: &str) -> Vec<SphericalDiameterDisplay> {
    const TOKENS: &[&str] = &["<MOD-SPHDIA>", "&lt;MOD-SPHDIA&gt;"];
    let mut displays = Vec::new();
    for token in TOKENS {
        let mut start = 0;
        while let Some(relative) = text.get(start..).and_then(|tail| tail.find(token)) {
            let Some(token_start) = start.checked_add(relative) else {
                break;
            };
            let Some(token_end) = token_start.checked_add(token.len()) else {
                break;
            };
            let Some(tail) = text.get(token_end..) else {
                break;
            };
            let literal = tail.trim_start();
            let literal_end = literal
                .bytes()
                .position(|byte| !byte.is_ascii_digit() && byte != b'.')
                .unwrap_or(literal.len());
            let value_text = literal.get(..literal_end).unwrap_or_default();
            let parsed = parse_spherical_diameter_nominal(value_text);
            let (value, decimal_places) =
                parsed.map_or((None, None), |(value, places)| (Some(value), Some(places)));
            let multiplicity = text.get(..token_start).and_then(rendered_multiplicity);
            displays.push(SphericalDiameterDisplay {
                multiplicity,
                value,
                decimal_places,
            });
            start = token_end;
        }
    }
    displays
}

fn parse_spherical_diameter_nominal(text: &str) -> Option<(PositiveReal, u32)> {
    let (whole, fractional) = text.split_once('.')?;
    if whole.is_empty()
        || fractional.is_empty()
        || !whole.bytes().all(|byte| byte.is_ascii_digit())
        || !fractional.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    Some((
        PositiveReal::new(text.parse::<f64>().ok()?)?,
        u32::try_from(fractional.len()).ok()?,
    ))
}

fn rendered_multiplicity(prefix: &str) -> Option<u32> {
    let token = prefix.split_whitespace().last()?.strip_suffix('X')?;
    let count = token.parse::<u32>().ok()?;
    (count > 0).then_some(count)
}

fn display_value_normalizes_to(
    value: PositiveReal,
    decimal_places: u32,
    semantic_value_mm: PositiveReal,
) -> bool {
    let Ok(decimal_places) = i32::try_from(decimal_places) else {
        return false;
    };
    let precision = 10.0_f64.powi(decimal_places);
    if !precision.is_finite()
        || !approximately_equal(value.get() * precision, (value.get() * precision).round())
    {
        return false;
    }
    let matches = SWIFT_RENDERED_LENGTH_SCALES_MM
        .iter()
        .filter(|scale| approximately_equal(value.get() * **scale, semantic_value_mm.get()))
        .count();
    matches == 1
}

fn decode_rendered_utf16(
    payload: &[u8],
    start: usize,
    units: usize,
    text: &mut String,
) -> Option<()> {
    let mut view = View::over_retained(payload);
    view.seek(start)?;
    let mut remaining = units;
    while remaining > 0 {
        let unit = view.u16_le()?;
        remaining = remaining.checked_sub(1)?;
        let codepoint = if (0xd800..=0xdbff).contains(&unit) {
            if remaining == 0 {
                return None;
            }
            let low = view.u16_le()?;
            remaining = remaining.checked_sub(1)?;
            if !(0xdc00..=0xdfff).contains(&low) {
                return None;
            }
            let upper = u32::from(unit & 0x03ff).checked_shl(10)?;
            0x10000u32
                .checked_add(upper)?
                .checked_add(u32::from(low & 0x03ff))?
        } else if (0xdc00..=0xdfff).contains(&unit) {
            return None;
        } else {
            u32::from(unit)
        };
        text.push(char::from_u32(codepoint)?);
    }
    Some(())
}

fn rendered_dimension_literals(text: &str) -> Vec<RenderedDimension> {
    const TOKENS: &[(&str, RenderedDimensionKind)] = &[
        ("<MOD-DIAM>", RenderedDimensionKind::Diameter),
        ("&lt;MOD-DIAM&gt;", RenderedDimensionKind::Diameter),
        ("<HOLE-DEPTH>", RenderedDimensionKind::Depth),
        ("&lt;HOLE-DEPTH&gt;", RenderedDimensionKind::Depth),
    ];
    let mut values = Vec::new();
    for (token, kind) in TOKENS {
        let mut remainder = text;
        while let Some((_, tail)) = remainder.split_once(token) {
            let literal = tail.trim_start();
            let end = literal
                .bytes()
                .position(|byte| !byte.is_ascii_digit() && !matches!(byte, b'.' | b'+' | b'-'))
                .unwrap_or(literal.len());
            let literal = literal.get(..end).unwrap_or_default();
            if let Some((_, fractional)) = literal.split_once('.') {
                let parsed = literal.parse::<f64>().ok();
                let places = u32::try_from(fractional.len()).ok();
                if !fractional.is_empty() && fractional.bytes().all(|byte| byte.is_ascii_digit()) {
                    if let (Some(value), Some(decimal_places)) = (parsed, places) {
                        if let Some(value) = PositiveReal::new(value) {
                            values.push(RenderedDimension {
                                kind: *kind,
                                value,
                                decimal_places,
                            });
                        }
                    }
                }
            }
            remainder = tail;
        }
    }
    values
}

fn depth_for_feature(
    ctx: &DecodeContext<'_>,
    id: &str,
    feature_index: &FeatureIndex<'_>,
) -> Result<Walk<Option<PositiveReal>>, CodecError> {
    measurement_for_feature(ctx, id, feature_index, |feature| {
        (short_class(&feature.class) == "GdtCylinder")
            .then(|| nominal_cylinder_depth(feature))
            .flatten()
    })
}

fn width_for_feature(
    ctx: &DecodeContext<'_>,
    id: &str,
    feature_index: &FeatureIndex<'_>,
) -> Result<Walk<Option<PositiveReal>>, CodecError> {
    measurement_for_feature(ctx, id, feature_index, |feature| {
        match short_class(&feature.class) {
            "GdtCompoundWidth" => nominal_measurement(feature, "NomCompoundWidth", "Width"),
            "GdtCompoundClosedSlot3D" => nominal_measurement(feature, "NomClosedSlot", "Width"),
            _ => None,
        }
    })
}

fn radius_for_feature(
    ctx: &DecodeContext<'_>,
    id: &str,
    feature_index: &FeatureIndex<'_>,
) -> Result<Walk<Option<PositiveReal>>, CodecError> {
    measurement_for_feature(ctx, id, feature_index, |feature| {
        match short_class(&feature.class) {
            "GdtFillet" => feature
                .doubles
                .get("Radius")
                .copied()
                .and_then(PositiveReal::new),
            "GdtCylinder" => nominal_radius(feature, "NomCylinder"),
            "GdtSphere" => nominal_radius(feature, "NomSphere"),
            _ => None,
        }
    })
}

fn length_for_feature(
    ctx: &DecodeContext<'_>,
    id: &str,
    feature_index: &FeatureIndex<'_>,
) -> Result<Walk<Option<PositiveReal>>, CodecError> {
    measurement_for_feature(ctx, id, feature_index, |feature| {
        match short_class(&feature.class) {
            "GdtCompoundClosedSlot3D" => nominal_measurement(feature, "NomClosedSlot", "Length"),
            _ => None,
        }
    })
}

fn measurement_for_feature(
    ctx: &DecodeContext<'_>,
    id: &str,
    feature_index: &FeatureIndex<'_>,
    direct_measurement: impl Copy + Fn(&Entity) -> Option<PositiveReal>,
) -> Result<Walk<Option<PositiveReal>>, CodecError> {
    let mut walk = MeasureWalk::default();
    let measured = measure_feature(ctx, id, feature_index, &mut walk, 0, direct_measurement)?;
    if measured == Walk::Capped {
        return Ok(feature_index.capped());
    }
    Ok(measured)
}

/// One measurement walk: the features on the current path, and values known
/// for a feature at a depth. A feature on no cycle reaches no feature above
/// it on any path, so its value depends only on its depth.
#[derive(Default)]
struct MeasureWalk<'a> {
    path: BTreeSet<&'a str>,
    known: BTreeMap<(&'a str, usize), Option<PositiveReal>>,
}

fn measure_feature<'a>(
    ctx: &DecodeContext<'_>,
    id: &str,
    feature_index: &FeatureIndex<'a>,
    walk: &mut MeasureWalk<'a>,
    depth: usize,
    direct_measurement: impl Copy + Fn(&Entity) -> Option<PositiveReal>,
) -> Result<Walk<Option<PositiveReal>>, CodecError> {
    if !feature_index.work.charge() {
        return Ok(Walk::Capped);
    }
    let Some((id, feature)) = feature_index.entry(id) else {
        return Ok(Walk::Done(None));
    };
    if walk.path.contains(id) {
        return Ok(Walk::Done(None));
    }
    let Some(child_depth) = swift_child_depth(depth) else {
        return Ok(Walk::Capped);
    };
    if let Some(known) = walk.known.get(&(id, depth)) {
        return Ok(Walk::Done(*known));
    }
    let _depth = ctx.enter_nested("measure SWIFT feature geometry")?;
    if let Some(measurement) = direct_measurement(feature) {
        return Ok(Walk::Done(Some(measurement)));
    }
    walk.path.insert(id);
    let measured = measure_children(
        ctx,
        feature,
        feature_index,
        walk,
        child_depth,
        direct_measurement,
    );
    walk.path.remove(id);
    let measured = measured?;
    if let Walk::Done(value) = measured {
        if !feature_index.cyclic.contains(id) {
            walk.known.insert((id, depth), value);
        }
    }
    Ok(measured)
}

fn measure_children<'a>(
    ctx: &DecodeContext<'_>,
    feature: &'a Entity,
    feature_index: &FeatureIndex<'a>,
    walk: &mut MeasureWalk<'a>,
    child_depth: usize,
    direct_measurement: impl Copy + Fn(&Entity) -> Option<PositiveReal>,
) -> Result<Walk<Option<PositiveReal>>, CodecError> {
    let mut first: Option<PositiveReal> = None;
    for child in child_feature_ids(feature) {
        let Walk::Done(value) = measure_feature(
            ctx,
            child,
            feature_index,
            walk,
            child_depth,
            direct_measurement,
        )?
        else {
            return Ok(Walk::Capped);
        };
        let Some(value) = value else {
            continue;
        };
        if let Some(prior) = first {
            if !approximately_equal(value.get(), prior.get()) {
                return Ok(Walk::Done(None));
            }
        } else {
            first = Some(value);
        }
    }
    Ok(Walk::Done(first))
}

fn child_feature_ids(feature: &Entity) -> impl Iterator<Item = &str> {
    feature
        .features
        .references
        .iter()
        .map(|reference| reference.id.as_str())
        .chain(
            direct_subfeature_references(feature)
                .into_iter()
                .flatten()
                .map(|reference| reference.id.as_str()),
        )
}

fn nominal_radius(feature: &Entity, name: &str) -> Option<PositiveReal> {
    nominal_measurement(feature, name, "R")
}

fn nominal_measurement(feature: &Entity, object: &str, field: &str) -> Option<PositiveReal> {
    PositiveReal::new(
        unique_related(feature, object)?
            .entity
            .doubles
            .get(field)
            .copied()?,
    )
}

fn nominal_cylinder_depth(feature: &Entity) -> Option<PositiveReal> {
    let cylinder = &unique_related(feature, "NomCylinder")?.entity;
    let top = &unique_related(feature, "NomTop")?.entity;
    let bottom = &unique_related(feature, "NomBottom")?.entity;
    let [i, j, k] = vector(cylinder, ["I", "J", "K"])?.get();
    let [top_x, top_y, top_z] = vector(top, ["X", "Y", "Z"])?.get();
    let [bottom_x, bottom_y, bottom_z] = vector(bottom, ["X", "Y", "Z"])?.get();
    let axis_norm = i.hypot(j).hypot(k);
    if !approximately_equal(axis_norm, 1.0) {
        return None;
    }
    let dx = top_x - bottom_x;
    let dy = top_y - bottom_y;
    let dz = top_z - bottom_z;
    let displacement = dx.hypot(dy).hypot(dz);
    let axial = (dx * i + dy * j + dz * k).abs();
    approximately_equal(displacement, axial)
        .then_some(axial)
        .and_then(PositiveReal::new)
}

fn nominal_cone_angle(feature: &Entity) -> Option<PositiveReal> {
    let angle = unique_related(feature, "NomCone")?
        .entity
        .doubles
        .get("FullAngle")
        .copied()
        .and_then(PositiveReal::new)?;
    (angle.get() < std::f64::consts::PI).then_some(angle)
}

fn nominal_cone_top_diameter(feature: &Entity) -> Option<PositiveReal> {
    let cone = &unique_related(feature, "NomCone")?.entity;
    let top = &unique_related(feature, "NomTop")?.entity;
    let angle = nominal_cone_angle(feature)?.get();
    let [axis_x, axis_y, axis_z] = vector(cone, ["I", "J", "K"])?.get();
    let [apex_x, apex_y, apex_z] = vector(cone, ["X", "Y", "Z"])?.get();
    let [top_i, top_j, top_k] = vector(top, ["I", "J", "K"])?.get();
    let [top_x, top_y, top_z] = vector(top, ["X", "Y", "Z"])?.get();
    if !approximately_equal(axis_x.hypot(axis_y).hypot(axis_z), 1.0)
        || !approximately_equal(top_i.hypot(top_j).hypot(top_k), 1.0)
        || !approximately_equal(
            (axis_x * top_i + axis_y * top_j + axis_z * top_k).abs(),
            1.0,
        )
    {
        return None;
    }
    let dx = top_x - apex_x;
    let dy = top_y - apex_y;
    let dz = top_z - apex_z;
    let displacement = dx.hypot(dy).hypot(dz);
    let axial = (dx * axis_x + dy * axis_y + dz * axis_z).abs();
    if !approximately_equal(displacement, axial) {
        return None;
    }
    PositiveReal::new(axial * (angle / 2.0).tan() * 2.0)
}

fn vector<const N: usize>(entity: &Entity, names: [&str; N]) -> Option<FiniteVector<N>> {
    let values = names.map(|name| entity.doubles.get(name).copied());
    let mut components = [0.0; N];
    for (component, value) in components.iter_mut().zip(values) {
        *component = value?;
    }
    FiniteVector::new(components)
}

fn unique_measurement<T: Copy + Into<f64>>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values
        .all(|value| approximately_equal(value.into(), first.into()))
        .then_some(first)
}

fn unique_diameter<T: Copy + Into<f64>>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values
        .all(|value| diameters_equivalent(value.into(), first.into()))
        .then_some(first)
}

fn diameters_equivalent(left: f64, right: f64) -> bool {
    approximately_equal(left, right) || (left - right).abs() <= DIAMETER_EQUIVALENCE_MM
}

fn approximately_equal(left: f64, right: f64) -> bool {
    if !left.is_finite() || !right.is_finite() {
        return false;
    }
    let scale = left.abs().max(right.abs()).max(1.0);
    (left - right).abs() <= scale * EPS_SWIFT_APPROXIMATELY_EQUAL_E9
}

fn deviation(
    entity: &Entity,
    nominal: Option<FiniteReal>,
    limit_key: &str,
    tolerance_key: &str,
) -> Option<FiniteReal> {
    let tolerance = FiniteReal::new(entity.doubles.get(tolerance_key).copied()?);
    if tolerance.map(FiniteReal::get) != Some(0.0) {
        return tolerance;
    }
    if let (Some(nominal), Some(limit)) = (
        nominal,
        entity
            .doubles
            .get(limit_key)
            .copied()
            .and_then(FiniteReal::new)
            .filter(|limit| limit.get() != 0.0),
    ) {
        return FiniteReal::new(limit.get() - nominal.get());
    }
    tolerance
}

const PRIMARY_DATUM_PRECEDENCE: NonZeroU32 = NonZeroU32::MIN;
const SECONDARY_DATUM_PRECEDENCE: Option<NonZeroU32> = NonZeroU32::new(2);
const TERTIARY_DATUM_PRECEDENCE: Option<NonZeroU32> = NonZeroU32::new(3);

/// The datum references of `entity`, or `None` where a member of a common datum
/// is not read.
fn datum_references(
    entity: &Entity,
    datum_ids: &BTreeMap<&str, PmiId>,
) -> Result<Option<Vec<DatumReference>>, CodecError> {
    let mut result = Vec::new();
    for (name, precedence) in [
        ("PrimaryDatums", Some(PRIMARY_DATUM_PRECEDENCE)),
        ("SecondaryDatums", SECONDARY_DATUM_PRECEDENCE),
        ("TertiaryDatums", TERTIARY_DATUM_PRECEDENCE),
    ] {
        let precedence = precedence.ok_or_else(|| {
            CodecError::InvalidInput("SWIFT datum precedence must be nonzero".into())
        })?;
        let Some(collection) = unique_related(entity, name) else {
            continue;
        };
        let applied_count = collection
            .entity
            .related
            .iter()
            .filter(|object| object.class.ends_with(".GdtAppliedDatum"))
            .count();
        for datum in collection
            .entity
            .related
            .iter()
            .filter(|object| object.class.ends_with(".GdtAppliedDatum"))
        {
            let id = match datum.entity.annotations.references.as_slice() {
                [reference] => datum_ids.get(reference.id.as_str()),
                _ => None,
            };
            let Some(id) = id else {
                if applied_count > 1 {
                    return Ok(None);
                }
                continue;
            };
            result.push(DatumReference {
                datum: id.clone(),
                precedence,
                modifiers: integer_word(datum.entity.integers.get("Modifier").copied(), |word| {
                    match word {
                        MaterialWord::Maximum => DatumModifier::MaximumMaterialRequirement,
                        MaterialWord::Least => DatumModifier::LeastMaterialRequirement,
                        MaterialWord::Native(name) => DatumModifier::Native(name),
                    }
                }),
            });
        }
    }
    Ok(Some(result))
}

fn unique_related<'a>(entity: &'a Entity, name: &str) -> Option<&'a RelatedObject> {
    let mut matches = entity.related.iter().filter(|object| object.name == name);
    let object = matches.next()?;
    matches.next().is_none().then_some(object)
}

fn feature_index(root: &Entity) -> FeatureIndex<'_> {
    let mut index = BTreeMap::new();
    if root.features.references.len() == root.features.entities.len() {
        for (reference, entity) in root.features.references.iter().zip(&root.features.entities) {
            index.insert(reference.id.as_str(), entity);
        }
    }
    let rows = index.len().checked_add(root.annotations.entities.len());
    FeatureIndex::with_work_limit(index, swift_feature_walk_work_limit(rows))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CompoundHoleChildKind {
    Cylinder,
    Cone,
    Plane,
}

impl CompoundHoleChildKind {
    fn from_entity(entity: &Entity) -> Option<Self> {
        match short_class(&entity.class) {
            "GdtCylinder" => Some(Self::Cylinder),
            "GdtCone" => Some(Self::Cone),
            "GdtPlane" => Some(Self::Plane),
            _ => None,
        }
    }
}

struct CompoundHoleChild {
    identity: String,
    kind: CompoundHoleChildKind,
    identifiers: Vec<String>,
}

#[derive(Default)]
struct CompoundHoleChildren {
    ordered: Vec<CompoundHoleChild>,
    by_identity: BTreeMap<String, usize>,
}

impl CompoundHoleChildren {
    fn index(&self, identity: &str) -> Option<usize> {
        self.by_identity.get(identity).copied()
    }

    fn insert(
        &mut self,
        identity: &str,
        kind: CompoundHoleChildKind,
        identifiers: Vec<String>,
    ) -> Option<usize> {
        if let Some(index) = self.index(identity) {
            return (self.ordered.get(index)?.kind == kind).then_some(index);
        }
        let index = self.ordered.len();
        self.ordered.push(CompoundHoleChild {
            identity: identity.to_owned(),
            kind,
            identifiers,
        });
        self.by_identity.insert(identity.to_owned(), index);
        Some(index)
    }

    fn get(&self, index: usize) -> Option<&CompoundHoleChild> {
        self.ordered.get(index)
    }

    fn iter(&self) -> impl Iterator<Item = (usize, &CompoundHoleChild)> {
        self.ordered.iter().enumerate()
    }
}

struct PositionTargetSelection {
    targets: Vec<PmiTarget>,
    unresolved: bool,
    /// How many of `targets` the first of exactly two references names, where
    /// each reference names targets and no feature is in both.
    first_side: Option<usize>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum PmiTargetKey {
    Body(String),
    Face(String),
    Edge(String),
    Vertex(String),
    Point(String),
    Curve(String),
    Product(String),
    Occurrence(String),
    Surface(String),
    Subd(String),
    Tessellation(String),
    Annotation(String),
    Feature(String),
    ViewElement(String, String),
    External(String, String),
    Unresolved(String),
}

impl PmiTargetKey {
    fn from_target(target: &PmiTarget) -> Self {
        match target {
            PmiTarget::Body { body } => Self::Body(body.as_str().to_owned()),
            PmiTarget::Face { face } => Self::Face(face.as_str().to_owned()),
            PmiTarget::Edge { edge } => Self::Edge(edge.as_str().to_owned()),
            PmiTarget::Vertex { vertex } => Self::Vertex(vertex.as_str().to_owned()),
            PmiTarget::Point { point } => Self::Point(point.as_str().to_owned()),
            PmiTarget::Curve { curve } => Self::Curve(curve.as_str().to_owned()),
            PmiTarget::Product { product } => Self::Product(product.as_str().to_owned()),
            PmiTarget::Occurrence { occurrence } => {
                Self::Occurrence(occurrence.as_str().to_owned())
            }
            PmiTarget::Surface { surface } => Self::Surface(surface.as_str().to_owned()),
            PmiTarget::Subd { subd } => Self::Subd(subd.as_str().to_owned()),
            PmiTarget::Tessellation { tessellation } => {
                Self::Tessellation(tessellation.as_str().to_owned())
            }
            PmiTarget::Annotation { annotation } => {
                Self::Annotation(annotation.as_str().to_owned())
            }
            PmiTarget::Feature { feature } => Self::Feature(feature.as_str().to_owned()),
            PmiTarget::ViewElement { view, element } => Self::ViewElement(
                view.as_str().to_owned(),
                match element {
                    None => String::new(),
                    Some(cadmpeg_ir::pmi::ViewElementRef::Curve(index)) => format!("curve:{index}"),
                    Some(cadmpeg_ir::pmi::ViewElementRef::Native(name)) => {
                        format!(
                            "native:{}:{}",
                            name.codec.as_str(),
                            native_value_key(&name.value)
                        )
                    }
                },
            ),
            PmiTarget::External { document, object } => {
                Self::External(document.as_str().to_owned(), object.as_str().to_owned())
            }
            PmiTarget::Unresolved { native } => Self::Unresolved(format!(
                "{}:{}",
                native.codec.as_str(),
                native_value_key(&native.value)
            )),
        }
    }
}

fn native_value_key(value: &cadmpeg_ir::design::names::NativeNameValue) -> String {
    match value {
        cadmpeg_ir::design::names::NativeNameValue::Text(text) => text.as_str().to_owned(),
        cadmpeg_ir::design::names::NativeNameValue::Integers(values) => values
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(","),
        cadmpeg_ir::design::names::NativeNameValue::Bytes(bytes) => {
            cadmpeg_core::text::lower_hex(&bytes.0)
        }
    }
}

fn targets(
    ctx: &DecodeContext<'_>,
    entity: &Entity,
    feature_index: &FeatureIndex<'_>,
    topology: Option<&TopologyIdentityIndex>,
) -> Result<Option<Vec<PmiTarget>>, CodecError> {
    Ok(
        target_walk(ctx, entity, feature_index, topology, false)?
            .map(|selection| selection.targets),
    )
}

fn position_targets(
    ctx: &DecodeContext<'_>,
    entity: &Entity,
    feature_index: &FeatureIndex<'_>,
    topology: Option<&TopologyIdentityIndex>,
) -> Result<Option<PositionTargetSelection>, CodecError> {
    target_walk(ctx, entity, feature_index, topology, true)
}

fn target_walk(
    ctx: &DecodeContext<'_>,
    entity: &Entity,
    feature_index: &FeatureIndex<'_>,
    topology: Option<&TopologyIdentityIndex>,
    position_mode: bool,
) -> Result<Option<PositionTargetSelection>, CodecError> {
    let mut seen = SeenFeatures::default();
    let mut depths = WalkDepths::default();
    let mut targets = Vec::new();
    let mut unresolved = false;
    let mut side_ends = [0; 2];
    for (side, reference) in entity.features.references.iter().enumerate() {
        seen.side = side;
        let work_caps_at_start = feature_index.work_capped.get();
        let valid = visit_expanded_feature_ids(
            ctx,
            reference,
            feature_index,
            &mut depths,
            0,
            position_mode,
            &mut |reference, unresolved_reference| {
                let source_id = reference.id.as_str();
                if !source_id
                    .chars()
                    .any(|character| !character.is_whitespace())
                {
                    return Ok(false);
                }
                if unresolved_reference {
                    if !seen.insert(source_id) {
                        return Ok(true);
                    }
                    unresolved = true;
                    targets.push(shape_aspect_target(source_id)?);
                    return Ok(true);
                }
                let Some(feature) = feature_index.get(source_id) else {
                    if !seen.insert(source_id) {
                        return Ok(true);
                    }
                    targets.push(shape_aspect_target(source_id)?);
                    return Ok(true);
                };
                if position_mode && !reference_matches_entity(reference, feature) {
                    if !seen.insert(source_id) {
                        return Ok(true);
                    }
                    unresolved = true;
                    targets.push(shape_aspect_target(source_id)?);
                    return Ok(true);
                }
                if !seen.insert(source_id) {
                    return Ok(true);
                }
                if position_mode
                    && short_class(&entity.class) == "GdtPosition"
                    && short_class(&feature.class) == "GdtCompoundHole"
                {
                    let Some(selection) =
                        compound_hole_position_targets(ctx, feature, feature_index, topology)?
                    else {
                        unresolved = true;
                        targets.push(shape_aspect_target(source_id)?);
                        return Ok(true);
                    };
                    unresolved |= selection.unresolved;
                    targets.extend(selection.targets);
                    return Ok(true);
                }
                let first_target = targets.len();
                let mut had_identifier = false;
                let mut unresolved_identifier = false;
                let mut feature_target_keys = BTreeSet::new();
                visit_cad_identifiers(ctx, feature, &mut |identifier| {
                    had_identifier = true;
                    let Some(topology) = topology else {
                        unresolved_identifier = true;
                        return Ok(());
                    };
                    if let Some(target) = topology.resolve(identifier) {
                        if feature_target_keys.insert(PmiTargetKey::from_target(target)) {
                            targets.push(target.clone());
                        }
                    } else {
                        unresolved_identifier = true;
                    }
                    Ok(())
                })?;
                if !had_identifier || unresolved_identifier || targets.len() == first_target {
                    targets.push(shape_aspect_target(source_id)?);
                }
                Ok(true)
            },
        )?;
        match valid {
            Some(true) => {}
            Some(false) => return Ok(None),
            None => {
                if feature_index.work_capped.get() == work_caps_at_start {
                    feature_index.record_cap();
                }
                return Ok(None);
            }
        }
        if let Some(end) = side_ends.get_mut(side) {
            *end = targets.len();
        }
    }
    if depths.truncated() {
        feature_index.record_cap();
        return Ok(None);
    }
    let sides = entity.features.references.len() == 2 && !seen.shared && !depths.shared;
    let [first, all] = side_ends;
    Ok(Some(PositionTargetSelection {
        targets,
        unresolved,
        first_side: (sides && 0 < first && first < all).then_some(first),
    }))
}

/// The features the references of an annotation reach.
#[derive(Default)]
struct SeenFeatures<'a> {
    sides: BTreeMap<&'a str, usize>,
    /// The reference being walked.
    side: usize,
    /// Whether two references reach one feature.
    shared: bool,
}

impl<'a> SeenFeatures<'a> {
    /// Whether no reference reached `id` before.
    fn insert(&mut self, id: &'a str) -> bool {
        match self.sides.get(id) {
            Some(side) => {
                self.shared |= *side != self.side;
                false
            }
            None => {
                self.sides.insert(id, self.side);
                true
            }
        }
    }
}

fn push_target_once(
    targets: &mut Vec<PmiTarget>,
    keys: &mut BTreeSet<PmiTargetKey>,
    target: PmiTarget,
) {
    if keys.insert(PmiTargetKey::from_target(&target)) {
        targets.push(target);
    }
}

fn unique_related_bounded<'a>(
    entity: &'a Entity,
    name: &str,
    feature_index: &FeatureIndex<'_>,
) -> Option<&'a RelatedObject> {
    let mut found = None;
    for related in &entity.related {
        if !feature_index.work.charge() {
            return None;
        }
        if related.name == name {
            if found.is_some() {
                return None;
            }
            found = Some(related);
        }
    }
    found
}

fn compound_hole_position_targets(
    ctx: &DecodeContext<'_>,
    compound: &Entity,
    feature_index: &FeatureIndex<'_>,
    topology: Option<&TopologyIdentityIndex>,
) -> Result<Option<PositionTargetSelection>, CodecError> {
    let Some(subfeatures) = unique_related_bounded(compound, "SubFeatures", feature_index) else {
        if feature_index.work.exhausted() {
            feature_index.record_cap();
        }
        return Ok(None);
    };
    if !related_class_matches(subfeatures, "GdtAppliedFeatureCollection")
        || subfeatures.entity.related.is_empty()
    {
        return Ok(None);
    }
    let Some(aggregate_identifiers) = cad_identifiers(ctx, compound, feature_index)? else {
        return Ok(None);
    };

    let mut children = CompoundHoleChildren::default();
    let mut cylinder_child_indices = Vec::new();
    let mut seen_cylinders = BTreeSet::new();

    for reference in &compound.features.references {
        if !feature_index.work.charge() {
            feature_index.record_cap();
            return Ok(None);
        }
        let Some(child) = feature_index.get(&reference.id) else {
            return Ok(None);
        };
        if !reference_matches_entity(reference, child) {
            return Ok(None);
        }
        let Some(kind) = CompoundHoleChildKind::from_entity(child) else {
            return Ok(None);
        };
        if kind == CompoundHoleChildKind::Cylinder {
            return Ok(None);
        }
        if let Some(index) = children.index(&reference.id) {
            if children
                .get(index)
                .is_none_or(|existing| existing.kind != kind)
            {
                return Ok(None);
            }
        } else {
            let Some(identifiers) = cad_identifiers(ctx, child, feature_index)? else {
                return Ok(None);
            };
            if children.insert(&reference.id, kind, identifiers).is_none() {
                return Ok(None);
            }
        }
    }

    let mut applied_names = BTreeSet::new();
    for applied in &subfeatures.entity.related {
        if !feature_index.work.charge() {
            feature_index.record_cap();
            return Ok(None);
        }
        if !related_class_matches(applied, "GdtAppliedFeature")
            || !applied_names.insert(applied.name.as_str())
        {
            return Ok(None);
        }
        let [reference] = applied.entity.features.references.as_slice() else {
            return Ok(None);
        };
        let Some(child) = feature_index.get(&reference.id) else {
            return Ok(None);
        };
        if !reference_matches_entity(reference, child) {
            return Ok(None);
        }
        let Some(kind) = CompoundHoleChildKind::from_entity(child) else {
            return Ok(None);
        };
        let child_index = if let Some(index) = children.index(&reference.id) {
            if children
                .get(index)
                .is_none_or(|existing| existing.kind != kind)
            {
                return Ok(None);
            }
            index
        } else {
            let Some(identifiers) = cad_identifiers(ctx, child, feature_index)? else {
                return Ok(None);
            };
            let Some(index) = children.insert(&reference.id, kind, identifiers) else {
                return Ok(None);
            };
            index
        };
        if kind == CompoundHoleChildKind::Cylinder && seen_cylinders.insert(child_index) {
            cylinder_child_indices.push(child_index);
        }
    }
    if cylinder_child_indices.is_empty() {
        return Ok(None);
    }

    let mut owners = BTreeMap::<String, BTreeSet<usize>>::new();
    for (child_index, child) in children.iter() {
        for identifier in &child.identifiers {
            if !feature_index.work.charge() {
                feature_index.record_cap();
                return Ok(None);
            }
            owners
                .entry(identifier.clone())
                .or_default()
                .insert(child_index);
        }
    }

    let mut targets = Vec::new();
    let mut position_target_keys = BTreeSet::new();
    let mut unresolved = false;
    for child_index in cylinder_child_indices {
        let Some(child) = children.get(child_index) else {
            return Ok(None);
        };
        if child.identifiers.is_empty() {
            push_target_once(
                &mut targets,
                &mut position_target_keys,
                shape_aspect_target(&child.identity)?,
            );
            unresolved = true;
            continue;
        }
        for identifier in &child.identifiers {
            if !feature_index.work.charge() {
                feature_index.record_cap();
                return Ok(None);
            }
            match topology.and_then(|topology| topology.resolve(identifier)) {
                Some(target) if matches!(target, PmiTarget::Face { .. }) => {
                    push_target_once(&mut targets, &mut position_target_keys, target.clone());
                }
                _ => {
                    push_target_once(
                        &mut targets,
                        &mut position_target_keys,
                        shape_aspect_target(identifier)?,
                    );
                    unresolved = true;
                }
            }
            if owners
                .get(identifier)
                .is_some_and(|child_indices| child_indices.len() > 1)
            {
                push_target_once(
                    &mut targets,
                    &mut position_target_keys,
                    shape_aspect_target(identifier)?,
                );
                unresolved = true;
            }
        }
    }

    for identifier in aggregate_identifiers {
        if !feature_index.work.charge() {
            feature_index.record_cap();
            return Ok(None);
        }
        if !owners.contains_key(&identifier) {
            push_target_once(
                &mut targets,
                &mut position_target_keys,
                shape_aspect_target(&identifier)?,
            );
            unresolved = true;
        }
    }
    Ok(Some(PositionTargetSelection {
        targets,
        unresolved,
        first_side: None,
    }))
}

fn cad_identifiers(
    ctx: &DecodeContext<'_>,
    feature: &Entity,
    feature_index: &FeatureIndex<'_>,
) -> Result<Option<Vec<String>>, CodecError> {
    let mut collection = None;
    for related in &feature.related {
        if !feature_index.work.charge() {
            feature_index.record_cap();
            return Ok(None);
        }
        if related.name == "CadReferences" {
            if collection.is_some() {
                return Ok(None);
            }
            collection = Some(related);
        }
    }
    let Some(collection) = collection else {
        return Ok(Some(Vec::new()));
    };
    if !related_class_matches(collection, "CadRefCollection") {
        return Ok(None);
    }

    let mut identifiers = Vec::new();
    let mut names = BTreeSet::new();
    for cad_ref in &collection.entity.related {
        if !feature_index.work.charge() {
            feature_index.record_cap();
            return Ok(None);
        }
        let _depth = ctx.enter_nested("read SWIFT child CAD identifiers")?;
        if !related_class_matches(cad_ref, "CadRef") || !names.insert(cad_ref.name.as_str()) {
            return Ok(None);
        }
        if let Some(identifier) = cad_ref
            .entity
            .strings
            .get("CadIdentifier")
            .filter(|identifier| !identifier.trim().is_empty())
        {
            identifiers.push(identifier.clone());
        }
    }
    Ok(Some(identifiers))
}

fn related_class_matches(related: &RelatedObject, expected: &str) -> bool {
    let declared_class = related
        .class
        .split_once(',')
        .map_or(related.class.as_str(), |(class, _)| class);
    declared_class == related.entity.class && short_class(declared_class) == expected
}

fn shape_aspect_target(source_id: &str) -> Result<PmiTarget, CodecError> {
    let source_id = cadmpeg_core::text::NonBlankString::new(source_id.to_owned())
        .ok_or_else(|| CodecError::malformed("invalid SWIFT shape-aspect ID"))?;
    Ok(PmiTarget::unresolved(
        cadmpeg_ir::codec_id!("sldprt"),
        source_id,
    ))
}

fn visit_cad_identifiers(
    ctx: &DecodeContext<'_>,
    entity: &Entity,
    visit: &mut impl FnMut(&str) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    let _depth = ctx.enter_nested("scan SWIFT CAD identifiers")?;
    if short_class(&entity.class) == "CadRef" {
        if let Some(identifier) = entity.strings.get("CadIdentifier") {
            visit(identifier)?;
        }
    }
    for child in &entity.features.entities {
        visit_cad_identifiers(ctx, child, visit)?;
    }
    for child in &entity.annotations.entities {
        visit_cad_identifiers(ctx, child, visit)?;
    }
    for related in &entity.related {
        visit_cad_identifiers(ctx, &related.entity, visit)?;
    }
    Ok(())
}

/// Visits the leaves of `id`'s pattern expansion in first-visit order and
/// stops at the first leaf `visit` rejects. `visit` must accept a repeated
/// leaf: a pattern re-entered from a shallower depth visits its leaves again.
/// `None` when the walk work ran out.
fn visit_expanded_feature_ids<'a>(
    ctx: &DecodeContext<'_>,
    reference: &'a Reference,
    feature_index: &FeatureIndex<'a>,
    depths: &mut WalkDepths<'a>,
    depth: usize,
    position_mode: bool,
    visit: &mut impl FnMut(&'a Reference, bool) -> Result<bool, CodecError>,
) -> Result<Option<bool>, CodecError> {
    if !feature_index.work.charge() {
        return Ok(None);
    }
    let _depth = ctx.enter_nested("expand SWIFT target features")?;
    let id = reference.id.as_str();
    let Some(feature) = feature_index.get(id).copied() else {
        let class = reference
            .class
            .split_once(',')
            .map_or(reference.class.as_str(), |(class, _)| class);
        let unresolved_compound = position_mode && short_class(class) == "GdtCompoundHole";
        return visit(reference, unresolved_compound).map(Some);
    };
    if position_mode && !reference_matches_entity(reference, feature) {
        return visit(reference, true).map(Some);
    }
    if short_class(&feature.class) != "GdtPattern" {
        return visit(reference, false).map(Some);
    }
    let subfeatures = if position_mode {
        direct_subfeature_references_bounded(feature, feature_index)
    } else {
        direct_subfeature_references(feature).map(Iterator::collect::<Vec<_>>)
    };
    let Some(subfeatures) = subfeatures else {
        if position_mode && feature_index.work.exhausted() {
            return Ok(None);
        }
        return visit(reference, position_mode).map(Some);
    };
    let Some(child_depth) = depths.enter(id, depth) else {
        return Ok(Some(true));
    };
    for subfeature in subfeatures {
        match visit_expanded_feature_ids(
            ctx,
            subfeature,
            feature_index,
            depths,
            child_depth,
            position_mode,
            visit,
        )? {
            Some(true) => {}
            stopped => return Ok(stopped),
        }
    }
    Ok(Some(true))
}

fn direct_subfeature_references_bounded<'a>(
    feature: &'a Entity,
    feature_index: &FeatureIndex<'a>,
) -> Option<Vec<&'a Reference>> {
    let collection = unique_related_bounded(feature, "SubFeatures", feature_index)?;
    if !related_class_matches(collection, "GdtAppliedFeatureCollection") {
        return None;
    }
    if collection.entity.related.is_empty() {
        return None;
    }
    let mut ids = Vec::new();
    let mut names = BTreeSet::new();
    for applied in &collection.entity.related {
        if !feature_index.work.charge() {
            return None;
        }
        if !related_class_matches(applied, "GdtAppliedFeature")
            || !names.insert(applied.name.as_str())
        {
            return None;
        }
        let [reference] = applied.entity.features.references.as_slice() else {
            return None;
        };
        let child = feature_index.get(&reference.id)?;
        if !reference_matches_entity(reference, child) {
            return None;
        }
        ids.push(reference);
    }
    Some(ids)
}

fn direct_subfeature_references(feature: &Entity) -> Option<impl Iterator<Item = &Reference>> {
    let collection = unique_related(feature, "SubFeatures")?;
    if collection.entity.related.is_empty() {
        return None;
    }
    for applied in &collection.entity.related {
        if !applied.class.ends_with(".GdtAppliedFeature") {
            return None;
        }
        let [_] = applied.entity.features.references.as_slice() else {
            return None;
        };
    }
    Some(
        collection
            .entity
            .related
            .iter()
            .filter_map(|applied| applied.entity.features.references.first()),
    )
}

/// The modifiers of a tolerance. A value that its modifier has no member for
/// goes to `options`.
fn tolerance_modifiers(
    entity: &Entity,
    maximum_stated: bool,
    options: &mut NativeOptions,
) -> Vec<ToleranceModifier> {
    let flag = |key: &str| entity.integers.get(key).is_some_and(|value| *value != 0);
    let named = |name| ToleranceModifier::Native(NativeName::text(codec_id!("sldprt"), name));
    let length = |key: &str| entity.doubles.get(key).copied().and_then(Length::new);
    let mut modifiers = integer_word(
        entity.integers.get("Modifier").copied(),
        |word| match word {
            MaterialWord::Maximum => ToleranceModifier::MaximumMaterialRequirement,
            MaterialWord::Least => ToleranceModifier::LeastMaterialRequirement,
            MaterialWord::Native(name) => ToleranceModifier::Native(name),
        },
    );
    for (key, modifier) in [
        ("IsFreeState", ToleranceModifier::FreeState),
        ("IsStatistical", ToleranceModifier::StatisticalTolerance),
        (
            "IsToBeInspected",
            named(nonblank_literal!("IsToBeInspected")),
        ),
        ("IsTangentPlane", ToleranceModifier::TangentPlane),
    ] {
        if flag(key) {
            modifiers.push(modifier);
        }
    }
    if flag("ProjectedZoneEnabled") {
        let stored = length("ProjectedZoneValue");
        let projected = stored.and_then(|length| PositiveLength::new(length.get()));
        if let (Some(stored), None) = (stored, projected) {
            options.insert(
                codec_name!("sldprt:ProjectedZoneValue"),
                length_option(stored),
            );
        }
        modifiers.push(ToleranceModifier::ProjectedZone { length: projected });
    }
    if flag("IsMaxTolerance") && !maximum_stated {
        if let Some(stored) = length("MaxTolerance") {
            options.insert(codec_name!("sldprt:MaxTolerance"), length_option(stored));
        }
        modifiers.push(named(nonblank_literal!("IsMaxTolerance")));
    }
    modifiers
}

fn length_option(value: Length) -> NativeOption {
    NativeOption::Length(Dimension::Literal(value))
}

fn maximum_tolerance(
    entity: &Entity,
    magnitude: Option<cadmpeg_ir::pmi::PmiMagnitude>,
) -> Option<PositiveLength> {
    if entity.integers.get("IsMaxTolerance").copied()? == 0
        || !matches!(entity.integers.get("Modifier"), Some(1 | 2))
        || magnitude.is_some_and(|magnitude| magnitude.get().quantity != PmiQuantity::Length)
    {
        return None;
    }
    entity
        .doubles
        .get("MaxTolerance")
        .copied()
        .and_then(PositiveLength::new)
        .filter(|maximum| {
            magnitude.is_none_or(|magnitude| maximum.get() > magnitude.get().value.get())
        })
}

/// A `Modifier` that is not 0.
enum MaterialWord {
    Maximum,
    Least,
    Native(NativeName),
}

fn integer_word<T>(value: Option<i32>, arm: impl Fn(MaterialWord) -> T) -> Vec<T> {
    let word = match value {
        None | Some(0) => return Vec::new(),
        Some(1) => MaterialWord::Maximum,
        Some(2) => MaterialWord::Least,
        Some(value) => MaterialWord::Native(integer_name(value)),
    };
    vec![arm(word)]
}

fn integer_name(value: i32) -> NativeName {
    NativeName {
        codec: codec_id!("sldprt"),
        value: NativeNameValue::Integers(vec![i64::from(value)]),
    }
}

/// The unit area of a tolerance. A flag without a type states none and goes to
/// `options`.
fn defined_area(
    entity: &Entity,
    options: &mut NativeOptions,
) -> (Option<PmiValue>, Option<DefinedAreaUnit>, Option<PmiValue>) {
    let Some(flag) = entity
        .integers
        .get("PerUnitArea")
        .filter(|value| **value != 0)
    else {
        return (None, None, None);
    };
    let size = |key: &str| {
        let value = entity.doubles.get(key).copied();
        let value = value.and_then(PositiveReal::new)?;
        Some(PmiValue::from_parts(value.into(), PmiQuantity::Length))
    };
    match entity.integers.get("PerUnitAreaType").copied() {
        Some(0) => (
            size("PerUnitAreaLength"),
            Some(DefinedAreaUnit::Rectangular),
            size("PerUnitAreaWidth"),
        ),
        Some(1) => (
            size("PerUnitAreaDiameter"),
            Some(DefinedAreaUnit::Circular),
            None,
        ),
        Some(kind) => (
            None,
            Some(DefinedAreaUnit::Native(integer_name(kind))),
            None,
        ),
        None => {
            options.insert(
                codec_name!("sldprt:PerUnitArea"),
                NativeOption::Integer(Dimension::Literal(i64::from(*flag))),
            );
            (None, None, None)
        }
    }
}

fn tolerance_kind(class: &str) -> Option<GeometricToleranceKind> {
    use GeometricToleranceKind as Kind;
    Some(match class {
        "GdtStraightness" => Kind::Straightness,
        "GdtFlatness" => Kind::Flatness,
        "GdtRoundness" | "GdtCircularity" => Kind::Roundness,
        "GdtCylindricity" => Kind::Cylindricity,
        "GdtCoaxiality" => Kind::Coaxiality,
        "GdtLineProfile" => Kind::LineProfile,
        "GdtSurfaceProfile" => Kind::SurfaceProfile,
        "GdtCompositeSurfaceProfile" => Kind::SurfaceProfile,
        "GdtAngularity" => Kind::Angularity,
        "GdtPerpendicularity" => Kind::Perpendicularity,
        "GdtParallelism" => Kind::Parallelism,
        "GdtPosition" => Kind::Position,
        "GdtConcentricity" => Kind::Concentricity,
        "GdtSymmetry" => Kind::Symmetry,
        "GdtCircularRunout" => Kind::CircularRunout,
        "GdtTotalRunout" => Kind::TotalRunout,
        _ => return None,
    })
}

fn dimension_kind(
    class: &str,
    entity: &Entity,
    feature_index: &FeatureIndex<'_>,
) -> Option<DimensionKind> {
    Some(match class {
        "GdtDiameter" if has_direct_sphere_owner(entity, feature_index) => {
            DimensionKind::SphericalDiameter
        }
        "GdtDiameter" | "GdtCounterBore" | "GdtCounterSinkDiameter" => DimensionKind::Diameter,
        "GdtRadius" if has_direct_sphere_owner(entity, feature_index) => {
            DimensionKind::SphericalRadius
        }
        "GdtRadius" => DimensionKind::Radius,
        "GdtAngle" | "GdtAngleBetween" | "GdtCounterSinkAngle" => DimensionKind::Angular,
        "GdtDistanceBetween" => DimensionKind::Location,
        "GdtWidth" | "GdtLength" | "GdtDepth" => DimensionKind::Size,
        _ => return None,
    })
}

fn has_direct_sphere_owner(entity: &Entity, feature_index: &FeatureIndex<'_>) -> bool {
    let [reference] = entity.features.references.as_slice() else {
        return false;
    };
    let Some(feature) = feature_index.get(&reference.id) else {
        return false;
    };
    reference_matches_entity(reference, feature) && short_class(&feature.class) == "GdtSphere"
}

fn short_class(class: &str) -> &str {
    class.rsplit('.').next().unwrap_or(class)
}

fn object_name(entity: &Entity) -> Option<String> {
    entity
        .strings
        .get("ObjectName")
        .filter(|name| !name.is_empty())
        .cloned()
}

/// The id of each annotation of a SWIFT block starts with this.
const PMI_ID_PREFIX: &str = "sldprt:model:pmi#";

/// Whether a SWIFT block supplies `pmi`.
pub(crate) fn supplies(pmi: &PmiAnnotation) -> bool {
    pmi.id.as_str().starts_with(PMI_ID_PREFIX)
}

fn pmi_id(source_id: &str) -> Option<PmiId> {
    PmiId::mint(format!("{PMI_ID_PREFIX}{source_id}")).ok()
}

fn suppressed(entity: &Entity) -> bool {
    entity
        .integers
        .get("IsSuppressed")
        .is_some_and(|value| *value != 0)
}

mod presentation;

#[cfg(test)]
mod tests;
