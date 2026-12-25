// SPDX-License-Identifier: Apache-2.0
//! Select dependencies and qualify identities in the typed BREP graph.

use super::Brep;
use crate::container::ContainerScan;
use crate::history_records::fast_map::{FastMap, FastSet};
use crate::ids::ID_FORMAT;
use crate::records::sketch_links::PersistentSubentityTag;
use cadmpeg_asm::brep::AsmBrep;
use cadmpeg_asm::ids::IdFormat;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::AttributeTarget;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use cadmpeg_ir::unknown::part::{DecodeParts, GivenUpPart};
use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};

pub(super) mod ordered;

use ordered::{link_mask, retain_masked, row_mask};

/// The ids of a BREP graph, each held once, and the ids each one depends
/// on. An id that a row of the graph holds is borrowed from it.
#[derive(Default)]
struct BrepAdjacency<'a> {
    nodes: HashMap<Cow<'a, str>, usize, cadmpeg_ir::index::FastBuildHasher>,
    edges: Vec<Vec<usize>>,
}

impl<'a> BrepAdjacency<'a> {
    fn add(&mut self, id: Cow<'a, str>) -> usize {
        let node = self.edges.len();
        self.nodes.insert(id, node);
        self.edges.push(Vec::new());
        node
    }

    /// The node of `id`, which a row of the graph holds.
    fn held(&mut self, id: &'a str) -> usize {
        match self.nodes.get(id) {
            Some(&node) => node,
            None => self.add(Cow::Borrowed(id)),
        }
    }

    /// The node of `id`.
    fn node(&mut self, id: &str) -> usize {
        match self.nodes.get(id) {
            Some(&node) => node,
            None => self.add(Cow::Owned(id.to_owned())),
        }
    }

    /// Records that `source` depends on `target`.
    fn insert(&mut self, source: &'a str, target: &'a str) {
        let source = self.held(source);
        let target = self.held(target);
        self.edges[source].push(target);
    }

    /// Whether each node is one of `seeds` or one they reach.
    fn reach<'s>(&self, seeds: impl IntoIterator<Item = &'s str>) -> Vec<bool> {
        let mut visited = vec![false; self.edges.len()];
        let mut pending = Vec::new();
        for seed in seeds {
            if let Some(&node) = self.nodes.get(seed) {
                if !visited[node] {
                    visited[node] = true;
                    pending.push(node);
                }
            }
        }
        while let Some(node) = pending.pop() {
            for &adjacent in &self.edges[node] {
                if !visited[adjacent] {
                    visited[adjacent] = true;
                    pending.push(adjacent);
                }
            }
        }
        visited
    }
}

/// Records that the node `source`, whose id is `owner`, depends on each id
/// that `row` refers to other than `owner`.
fn add_dependencies<T: RewriteIdentities>(
    ctx: &DecodeContext<'_>,
    adjacency: &mut BrepAdjacency<'_>,
    source: usize,
    owner: &str,
    row: &T,
) -> Result<(), CodecError> {
    row.visit_identity_references(ctx, &mut |target| {
        if owner != target {
            let target = adjacency.node(target);
            adjacency.edges[source].push(target);
        }
        Ok(())
    })
}

impl Brep {
    /// Retain the dependencies rooted at the selected native body selectors,
    /// read as body ordinals when `ordinals`.
    pub(crate) fn retain_body_keys(
        &mut self,
        ctx: &DecodeContext<'_>,
        selected_keys: &HashSet<u64>,
        ordinals: bool,
    ) -> Result<(), CodecError> {
        let selected: Vec<_> = self
            .body_selectors_for(selected_keys, ordinals)?
            .into_keys()
            .collect();
        self.retain_bodies(ctx, &selected)
    }

    /// [`Self::retain_body_keys`] for the selectors `live`. Returns the tag
    /// groups that leave with the other bodies of `all`, the selectors of
    /// every body map of the blob, marked as past.
    pub(crate) fn retain_current_bodies(
        &mut self,
        ctx: &DecodeContext<'_>,
        live: &HashSet<u64>,
        all: &BTreeSet<u64>,
        ordinals: bool,
    ) -> Result<Vec<PersistentSubentityTag>, CodecError> {
        let mut past_tags = {
            let past = all
                .iter()
                .filter(|selector| !live.contains(selector))
                .filter_map(|selector| {
                    let keys = self.asm.body_native_keys.iter();
                    super::resolve_map_selector(keys, *selector, ordinals)
                        .ok()
                        .flatten()
                        .cloned()
                })
                .collect::<Vec<_>>();
            if past.is_empty() || self.persistent_subentity_tags.is_empty() {
                Vec::new()
            } else {
                let reached = self.reached(ctx, &past)?;
                self.persistent_subentity_tags
                    .iter()
                    .zip(link_mask(
                        &self.persistent_subentity_tags,
                        &reached,
                        |tag| &tag.target,
                    ))
                    .filter(|(_, keep)| *keep)
                    .map(|(tag, _)| tag.clone())
                    .collect::<Vec<_>>()
            }
        };
        self.retain_body_keys(ctx, live, ordinals)?;
        let kept = self
            .persistent_subentity_tags
            .iter()
            .map(|tag| tag.id.as_str())
            .collect::<HashSet<_>>();
        past_tags.retain(|tag| !kept.contains(tag.id.as_str()));
        for tag in &mut past_tags {
            tag.set_past();
        }
        Ok(past_tags)
    }

    /// Adds each tag group of `past` with those of its Design references whose
    /// names no face or edge of the current bodies carries. A name is a token
    /// with its integer, a discriminator and a Design reference. Each face
    /// group that loses a reference stays whole in `replaced_subentity_tags`.
    pub(crate) fn add_past_tags(&mut self, mut past: Vec<PersistentSubentityTag>) {
        let held = self
            .persistent_subentity_tags
            .iter()
            .flat_map(|tag| {
                let references = tag.design_references.iter();
                references.map(move |reference| tag_name(tag, *reference))
            })
            .collect::<HashSet<_>>();
        let is_held =
            |tag: &PersistentSubentityTag, reference| held.contains(&tag_name(tag, reference));
        let replaced = past
            .iter()
            .filter(|tag| {
                matches!(tag.target, AttributeTarget::Face(_))
                    && tag
                        .design_references
                        .iter()
                        .any(|reference| is_held(tag, *reference))
            })
            .cloned()
            .collect::<Vec<_>>();
        past.retain_mut(|tag| {
            let mut references = std::mem::take(&mut tag.design_references);
            references.retain(|reference| !is_held(tag, *reference));
            tag.design_references = references;
            !tag.design_references.is_empty()
        });
        drop(held);
        self.persistent_subentity_tags.append(&mut past);
        self.replaced_subentity_tags.extend(replaced);
    }

    /// Remove the sketch-region bodies of a blob that stores no body key, when
    /// the blob's body map holds one selector per remaining body, and number
    /// the remaining bodies by their selector position. Returns the removed
    /// bodies.
    pub(crate) fn omit_sketch_region_bodies(
        &mut self,
        ctx: &DecodeContext<'_>,
        selector_count: usize,
    ) -> Result<Vec<BodyId>, CodecError> {
        if self
            .asm
            .body_native_keys
            .iter()
            .any(|key| key.asm_body_key.is_some())
        {
            return Ok(Vec::new());
        }
        let regions = if ctx.wants_native("f3d") {
            self.sketch_region_bodies()
        } else {
            let edges = self
                .asm
                .attributes
                .iter()
                .filter_map(|attribute| {
                    let AttributeTarget::Edge(edge) = &attribute.target.entity else {
                        return None;
                    };
                    super::stores_sketch_curve_link(attribute).then_some(edge.as_str())
                })
                .collect();
            region_bodies(&self.asm, &edges)
        };
        if regions.is_empty() {
            return Ok(Vec::new());
        }
        let selected = self
            .asm
            .body_native_keys
            .iter()
            .map(|key| key.body.clone())
            .filter(|body| !regions.contains(body))
            .collect::<Vec<_>>();
        if selected.len() != selector_count {
            return Ok(Vec::new());
        }
        self.retain_bodies(ctx, &selected)?;
        self.asm
            .body_native_keys
            .sort_by_key(|key| key.body_ordinal);
        for (ordinal, key) in self.asm.body_native_keys.iter_mut().enumerate() {
            key.body_ordinal = u32::try_from(ordinal)
                .map_err(|_| CodecError::malformed("F3D BREP body ordinal exceeds u32"))?;
        }
        let mut regions = regions.into_iter().collect::<Vec<_>>();
        regions.sort();
        Ok(regions)
    }

    /// Bodies with at least one edge, whose every edge stores a sketch-curve
    /// link, and whose faces store no attribute.
    pub(crate) fn sketch_region_bodies(&self) -> HashSet<BodyId> {
        let mut linked_edges = HashSet::new();
        for link in &self.sketch_curve_links {
            if let AttributeTarget::Edge(edge) = &link.target {
                linked_edges.insert(edge.as_str());
            }
        }
        region_bodies(&self.asm, &linked_edges)
    }

    pub(crate) fn retain_bodies(
        &mut self,
        ctx: &DecodeContext<'_>,
        selected: &[BodyId],
    ) -> Result<(), CodecError> {
        macro_rules! select {
            (rows {$($rows:expr => |$row:ident| $owner:expr;)*}
             links {$($links:expr => |$link:ident| $target:expr;)*}) => {{
                let (rows, links) = {
                    let keep = self.reached(ctx, selected)?;
                    (
                        [$(row_mask(&$rows, |$row| keep($owner)),)*],
                        [$(link_mask(&$links, &keep, |$link| $target),)*],
                    )
                };
                let [$($row,)*] = rows;
                $(retain_masked(&mut $rows, $row);)*
                let [$($link,)*] = links;
                $(retain_masked(&mut $links, $link);)*
            }};
        }
        select!(
            rows {
            self.asm.bodies => |bodies| bodies.id.as_str();
            self.asm.regions => |regions| regions.id.as_str();
            self.asm.shells => |shells| shells.id.as_str();
            self.asm.faces => |faces| faces.id.as_str();
            self.asm.loops => |loops| loops.id.as_str();
            self.asm.coedges => |coedges| coedges.id.as_str();
            self.asm.edges => |edges| edges.id.as_str();
            self.asm.vertices => |vertices| vertices.id.as_str();
            self.asm.points => |points| points.id.as_str();
            self.asm.surfaces => |surfaces| surfaces.id.as_str();
            self.asm.curves => |curves| curves.id.as_str();
            self.asm.pcurves => |pcurves| pcurves.id.as_str();
            self.asm.edge_continuities => |continuities| continuities.edge.as_str();
            self.asm.edge_ownerships => |edge_ownerships| edge_ownerships.edge.as_str();
            self.asm.vertex_ownerships => |vertex_ownerships| vertex_ownerships.vertex.as_str();
            self.asm.face_sidedness => |sidedness| sidedness.face.as_str();
            self.asm.face_native_keys => |face_keys| face_keys.face.as_str();
            self.asm.tolerant_coedge_parameters => |tolerant_coedges| tolerant_coedges.coedge.as_str();
            self.asm.tolerant_edge_tails => |edge_tails| edge_tails.edge.as_str();
            self.asm.tolerant_vertex_tails => |vertex_tails| vertex_tails.vertex.as_str();
            self.asm.mesh_surface_sentinels => |sentinels| sentinels.surface.as_str();
            self.asm.transform_hints => |hints| hints.body.as_str();
            self.asm.body_native_keys => |body_keys| body_keys.body.as_str();
            self.asm.wire_topologies => |wires| wires.shell.as_str();
            self.asm.unbounded_faces => |unbounded| unbounded.face.as_str();
            self.asm.undecoded_procedural_curve_edges => |undecoded_edge| undecoded_edge.edge.as_str();
            self.asm.approximated_procedural_curve_edges => |approximated_edge| approximated_edge.edge.as_str();
            self.asm.unknowns => |unknowns| unknowns.id().as_str();
            self.asm.procedural_surfaces => |procedural_surfaces| procedural_surfaces.0.as_str();
            self.asm.procedural_curves => |procedural_curves| procedural_curves.0.as_str();
            self.asm.annotation_records => |annotations| annotations.id.as_str();
            }
            links {
            self.asm.attributes => |attributes| &attributes.target.entity;
            self.sketch_curve_links => |sketch_curve_links| &sketch_curve_links.target;
            self.persistent_design_links => |design_links| &design_links.target;
            self.persistent_subentity_tags => |subentity_tags| &subentity_tags.target;
            self.creation_timestamps => |timestamps| &timestamps.target;
            }
        );
        Ok(())
    }

    /// Whether an id of the graph is one of the bodies `selected`, a body
    /// that stores no native key, or an id that they depend on.
    fn reached<'a>(
        &'a self,
        ctx: &DecodeContext<'_>,
        selected: &'a [BodyId],
    ) -> Result<impl Fn(&str) -> bool + 'a, CodecError> {
        let mut adjacency = BrepAdjacency::default();
        macro_rules! dependencies {
            ($($field:ident),*) => {
                let sources = [$(
                    self.asm.$field
                        .iter()
                        .map(|row| adjacency.held(row.id.as_str()))
                        .collect::<Vec<_>>(),
                )*];
                let [$($field,)*] = sources;
                $(
                    for (row, source) in self.asm.$field.iter().zip($field) {
                        add_dependencies(ctx, &mut adjacency, source, row.id.as_str(), row)?;
                    }
                )*
            };
        }
        dependencies!(
            bodies, regions, shells, faces, loops, coedges, edges, vertices, points, surfaces,
            curves, pcurves
        );
        for region in &self.asm.regions {
            adjacency.insert(region.body.as_str(), region.id.as_str());
        }
        for shell in &self.asm.shells {
            adjacency.insert(shell.region.as_str(), shell.id.as_str());
        }
        for face in &self.asm.faces {
            adjacency.insert(face.shell.as_str(), face.id.as_str());
        }
        macro_rules! native_dependencies {
            ($($field:ident => $owner:ident),*) => {$(
                for row in &self.asm.$field {
                    let owner = row.$owner.as_str();
                    let source = adjacency.held(owner);
                    add_dependencies(ctx, &mut adjacency, source, owner, row)?;
                }
            )*};
        }
        native_dependencies!(edge_continuities => edge, edge_ownerships => edge,
            vertex_ownerships => vertex, face_sidedness => face, face_native_keys => face,
            tolerant_coedge_parameters => coedge, tolerant_edge_tails => edge,
            tolerant_vertex_tails => vertex, mesh_surface_sentinels => surface,
            transform_hints => body, body_native_keys => body, wire_topologies => shell);
        for row in &self.asm.unknowns {
            let owner = row.id().as_str();
            let source = adjacency.held(owner);
            add_dependencies(ctx, &mut adjacency, source, owner, row)?;
        }
        // Definitions are attached to carriers even when the carrier has a solved cache.
        // A tuple is an association, not an unowned row to retain indiscriminately.
        for (carrier, definition) in &self.asm.procedural_surfaces {
            let source = adjacency.held(carrier.as_str());
            add_dependencies(ctx, &mut adjacency, source, carrier.as_str(), definition)?;
        }
        for (carrier, definition) in &self.asm.procedural_curves {
            let source = adjacency.held(carrier.as_str());
            add_dependencies(ctx, &mut adjacency, source, carrier.as_str(), definition)?;
        }
        let native = self
            .asm
            .body_native_keys
            .iter()
            .map(|native| native.body.as_str())
            .collect::<HashSet<_>>();
        let seeds = selected
            .iter()
            .map(BodyId::as_str)
            .chain(
                self.asm
                    .bodies
                    .iter()
                    .map(|body| body.id.as_str())
                    .filter(|body| !native.contains(body)),
            )
            .collect::<Vec<_>>();
        for &seed in &seeds {
            adjacency.held(seed);
        }
        let visited = adjacency.reach(seeds);
        Ok(move |id: &str| adjacency.nodes.get(id).is_some_and(|&node| visited[node]))
    }

    /// The id that [`Self::qualify_ids`] gives the body `body` under
    /// `namespace`.
    pub(crate) fn qualified_body(
        format: IdFormat,
        namespace: &str,
        body: &BodyId,
    ) -> Result<BodyId, CodecError> {
        BodyId::mint(Qualifier::new(format, namespace).id(body.as_str()))
            .map_err(CodecError::malformed)
    }

    /// Qualify only the F3D link records and ASM-native namespace records derived
    /// from an already-qualified ASM graph.
    pub(crate) fn qualify_f3d_links(
        &mut self,
        ctx: &DecodeContext<'_>,
        format: IdFormat,
        namespace: &str,
    ) -> Result<(), CodecError> {
        let qualifier = Qualifier::new(format, namespace);
        for link in &mut self.sketch_curve_links {
            link.id = qualifier.id(&link.id);
        }
        for link in &mut self.persistent_design_links {
            link.id = qualifier.id(&link.id);
        }
        for tag in &mut self.persistent_subentity_tags {
            tag.id = qualifier.id(&tag.id);
        }
        for timestamp in &mut self.creation_timestamps {
            timestamp.id = qualifier.id(&timestamp.id);
        }
        let asm_prefix = format!("{format}:asm:");
        let qualified_asm = format!("{format}:brep/{namespace}/asm:");
        let mut map = IdentityMap::new(|source: &str| {
            if let Some(rest) = source.strip_prefix(&asm_prefix) {
                let mut out = String::with_capacity(qualified_asm.len() + rest.len());
                out.push_str(&qualified_asm);
                out.push_str(rest);
                Ok(out)
            } else {
                Ok(source.to_owned())
            }
        });
        macro_rules! qualify_asm_vec {
            ($($field:ident),* $(,)?) => {
                $(
                    if !self.asm.$field.is_empty() {
                        let taken = std::mem::take(&mut self.asm.$field);
                        self.asm.$field = taken.rewrite_identities(ctx, &mut map)?;
                    }
                )*
            };
        }
        qualify_asm_vec!(
            edge_continuities,
            edge_ownerships,
            vertex_ownerships,
            face_sidedness,
            face_native_keys,
            tolerant_coedge_parameters,
            tolerant_edge_tails,
            tolerant_vertex_tails,
            mesh_surface_sentinels,
            transform_hints,
            body_native_keys,
            wire_topologies,
        );
        map.finish()?;
        let qualified_prefix = format!("{format}:brep/{namespace}/");
        let unqualified_prefix = format!("{format}:");
        for attribute in &mut self.asm.attributes {
            for value in attribute.values.iter_mut().flatten() {
                if let cadmpeg_ir::attributes::AttributeValue::Reference(reference) = value {
                    if reference.starts_with(&qualified_prefix) {
                        reference
                            .replace_range(unqualified_prefix.len()..qualified_prefix.len(), "");
                    }
                }
            }
        }
        Ok(())
    }

    /// Qualify identity fields while preserving ordinary text and numeric payloads.
    pub(crate) fn qualify_ids(
        &mut self,
        ctx: &DecodeContext<'_>,
        format: IdFormat,
        namespace: &str,
    ) -> Result<(), CodecError> {
        let qualifier = Qualifier::new(format, namespace);
        let mut map = qualifier.identity_map(namespace);
        let source = std::mem::take(self);
        let rewritten = source.rewrite_identities(ctx, &mut map);
        map.finish()?;
        *self = rewritten?;
        Ok(())
    }

    /// Gives up each topology record the ASM decode of the BREP entry `entry`
    /// read and left out, as a part over the record's bytes in the entry's
    /// stream. The inflated entry bytes are retained in no other record, so
    /// each part keeps them. A part marks only a shell the graph still
    /// holds. `namespace` qualifies the ids the parts drop and mark as
    /// [`Brep::qualify_ids`] qualifies the graph's own.
    ///
    /// # Errors
    ///
    /// [`CodecError::Malformed`] when a qualified id is no identity, or a
    /// refusal of the part helper.
    pub(crate) fn give_up_withheld(
        &mut self,
        ctx: &DecodeContext<'_>,
        scan: &ContainerScan<'_>,
        entry: &str,
        namespace: Option<&str>,
    ) -> Result<Vec<GivenUpPart>, CodecError> {
        let mut withheld = std::mem::take(&mut self.asm.withheld);
        if withheld.is_empty() {
            return Ok(Vec::new());
        }
        for record in &mut withheld {
            record.marked.retain(|marked| {
                self.asm
                    .shells
                    .iter()
                    .any(|shell| shell.id.as_str() == marked.as_str())
            });
        }
        if let Some(namespace) = namespace {
            let qualifier = Qualifier::new(ID_FORMAT, namespace);
            let mut map = qualifier.identity_map(namespace);
            let rewritten = withheld.rewrite_identities(ctx, &mut map);
            map.finish()?;
            withheld = rewritten?;
        }
        let stream = scan.entry_stream(entry)?;
        withheld
            .into_iter()
            .map(|record| {
                let part = record.part("f3d").in_stream(stream.clone());
                ctx.give_up_part(part, record.cause, record.error())
            })
            .collect()
    }
}

/// The name of a tag group for one of its Design references: whether it is on
/// a face, its token with the integer, its discriminator, and the reference.
fn tag_name(tag: &PersistentSubentityTag, reference: i64) -> (bool, &str, u32, u32, i64) {
    let on_face = matches!(tag.target, AttributeTarget::Face(_));
    (
        on_face,
        tag.token.as_str(),
        tag.token_integer,
        tag.discriminator,
        reference,
    )
}

/// Qualify only the `.id` field of tag groups whose targets were already
/// minted under `namespace`.
pub(crate) fn qualify_tag_ids(
    tags: &mut [PersistentSubentityTag],
    format: IdFormat,
    namespace: &str,
) {
    if tags.is_empty() {
        return;
    }
    let qualifier = Qualifier::new(format, namespace);
    for tag in tags {
        tag.id = qualifier.id(&tag.id);
    }
}

/// The tag groups `tags` with the ids that [`Brep::qualify_ids`] gives the
/// graph of the blob under `namespace`.
pub(crate) fn qualify_tags(
    ctx: &DecodeContext<'_>,
    tags: Vec<PersistentSubentityTag>,
    namespace: &str,
) -> Result<Vec<PersistentSubentityTag>, CodecError> {
    if tags.is_empty() {
        return Ok(tags);
    }
    let qualifier = Qualifier::new(ID_FORMAT, namespace);
    let mut map = IdentityMap::new(|source: &str| Ok(qualifier.id(source)));
    let rewritten = tags.rewrite_identities(ctx, &mut map);
    map.finish()?;
    rewritten
}

/// What gives each id of the BREP graph of one blob the id it takes in the
/// graph of that blob's namespace.
pub(crate) struct Qualifier {
    /// The text that opens an id of the format.
    format: String,
    /// The text that opens a qualified id.
    qualified: String,
}

impl Qualifier {
    pub(crate) fn new(format: IdFormat, namespace: &str) -> Self {
        Self {
            format: format!("{format}:"),
            qualified: format!("{format}:brep/{namespace}/"),
        }
    }

    /// The id `source` takes.
    pub(crate) fn id(&self, source: &str) -> String {
        let suffix = source.strip_prefix(self.format.as_str()).unwrap_or(source);
        let mut id = String::with_capacity(self.qualified.len() + suffix.len());
        id.push_str(&self.qualified);
        id.push_str(suffix);
        id
    }

    pub(crate) fn identity_map<'a>(&'a self, namespace: &str) -> IdentityMap<'a> {
        let inserted = format!("brep/{namespace}/");
        IdentityMap::bijective_prefix(&self.format, &inserted, move |source: &str| {
            Ok(self.id(source))
        })
        .unwrap_or_else(|| IdentityMap::new(move |source: &str| Ok(self.id(source))))
    }
}

impl RewriteIdentities for Brep {
    fn visit_identity_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        let _depth = ctx.enter_nested("walk F3D BREP typed references")?;

        self.asm.visit_identity_references(ctx, visitor)?;
        self.sketch_curve_links
            .visit_identity_references(ctx, visitor)?;
        self.persistent_design_links
            .visit_identity_references(ctx, visitor)?;
        self.persistent_subentity_tags
            .visit_identity_references(ctx, visitor)?;
        self.creation_timestamps
            .visit_identity_references(ctx, visitor)
    }
    fn rewrite_identities(
        mut self,
        ctx: &DecodeContext<'_>,
        map: &mut IdentityMap<'_>,
    ) -> Result<Self, CodecError> {
        let _depth = ctx.enter_nested("rewrite F3D BREP typed fields")?;

        self.asm = self.asm.rewrite_identities(ctx, map)?;
        self.sketch_curve_links = self.sketch_curve_links.rewrite_identities(ctx, map)?;
        self.persistent_design_links = self.persistent_design_links.rewrite_identities(ctx, map)?;
        self.persistent_subentity_tags = self
            .persistent_subentity_tags
            .rewrite_identities(ctx, map)?;
        self.creation_timestamps = self.creation_timestamps.rewrite_identities(ctx, map)?;
        Ok(self)
    }
}

/// [`Brep::sketch_region_bodies`] of a graph whose sketch-curve links are
/// those its attributes store.
pub(crate) fn sketch_region_bodies(asm: &AsmBrep) -> HashSet<BodyId> {
    let linked_edges = asm
        .attributes
        .iter()
        .filter(|attribute| super::stores_sketch_curve_link(attribute))
        .filter_map(|attribute| match &attribute.target.entity {
            AttributeTarget::Edge(edge) => Some(edge.as_str()),
            _ => None,
        })
        .collect();
    region_bodies(asm, &linked_edges)
}

/// Bodies of `asm` whose every lump has an edge, has no edge outside
/// `linked_edges`, and has no face that stores an attribute.
fn region_bodies(asm: &AsmBrep, linked_edges: &HashSet<&str>) -> HashSet<BodyId> {
    let mut attributed_faces = FastSet::default();
    for attribute in &asm.attributes {
        if let AttributeTarget::Face(face) = &attribute.target.entity {
            attributed_faces.insert(face.as_str());
        }
    }
    let mut loops_by_face = FastMap::<&str, Vec<&str>>::default();
    for row in &asm.loops {
        loops_by_face
            .entry(row.face.as_str())
            .or_default()
            .push(row.id.as_str());
    }
    let mut faces_by_shell = FastMap::<&str, Vec<&str>>::default();
    for face in &asm.faces {
        faces_by_shell
            .entry(face.shell.as_str())
            .or_default()
            .push(face.id.as_str());
    }
    let mut edges_by_loop = FastMap::<&str, Vec<&str>>::default();
    for coedge in &asm.coedges {
        edges_by_loop
            .entry(coedge.owner_loop.as_str())
            .or_default()
            .push(coedge.edge.as_str());
    }
    let shells = asm
        .shells
        .iter()
        .map(|shell| (shell.region.as_str(), shell))
        .fold(
            FastMap::<&str, Vec<_>>::default(),
            |mut by_region, (region, shell)| {
                by_region.entry(region).or_default().push(shell);
                by_region
            },
        );
    let mut bodies = FastMap::<&BodyId, bool>::default();
    for row in &asm.regions {
        let mut lump_edges = 0_usize;
        let shells = shells.get(row.id.as_str()).map_or(&[][..], Vec::as_slice);
        let linked = shells.iter().all(|shell| {
            shell.wire_edges().next().is_none()
                && faces_by_shell
                    .get(shell.id.as_str())
                    .into_iter()
                    .flatten()
                    .all(|face| {
                        !attributed_faces.contains(face)
                            && loops_by_face
                                .get(face)
                                .into_iter()
                                .flatten()
                                .flat_map(|ring| edges_by_loop.get(ring).into_iter().flatten())
                                .all(|edge| {
                                    lump_edges += 1;
                                    linked_edges.contains(edge)
                                })
                    })
        });
        *bodies.entry(&row.body).or_insert(true) &= linked && lump_edges != 0;
    }
    bodies
        .into_iter()
        .filter(|(_, all_regions)| *all_regions)
        .map(|(body, _)| body.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::Brep;
    use cadmpeg_asm::brep::AsmBrep;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::ids::{BodyId, PointId};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::topology::{Body, BodyKind, Point};
    use cadmpeg_ir::units::FinitePoint3;
    use std::collections::HashSet;

    fn graph() -> Brep {
        Brep {
            asm: AsmBrep {
                bodies: vec![Body {
                    id: BodyId::mint("f3d:brep:entity#1").unwrap(),
                    kind: BodyKind::default(),
                    transform: None,
                    name: Some("f3d:brep:entity#1".into()),
                    color: None,
                    visible: None,
                    unstated: None,
                }],
                points: vec![Point::new(
                    PointId::mint("f3d:brep:point#2").unwrap(),
                    FinitePoint3::new(Point3 {
                        x: f64::MAX,
                        y: f64::MIN_POSITIVE,
                        z: -0.0,
                    })
                    .unwrap(),
                    None,
                )],
                ..AsmBrep::default()
            },
            ..Brep::default()
        }
    }

    #[test]
    fn typed_brep_qualification_preserves_coordinate_bits_and_plain_identity_text() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let mut brep = graph();
        let original = brep.asm.points[0].position();
        brep.qualify_ids(&ctx, crate::ids::ID_FORMAT, "source")
            .unwrap();
        assert_eq!(
            brep.asm.bodies[0].id.as_str(),
            "f3d:brep/source/brep:entity#1"
        );
        assert_eq!(
            brep.asm.bodies[0].name.as_deref(),
            Some("f3d:brep:entity#1")
        );
        assert_eq!(
            brep.asm.points[0].id.as_str(),
            "f3d:brep/source/brep:point#2"
        );
        assert_eq!(
            brep.asm.points[0].position().x.to_bits(),
            original.x.to_bits()
        );
        assert_eq!(
            brep.asm.points[0].position().y.to_bits(),
            original.y.to_bits()
        );
        assert_eq!(
            brep.asm.points[0].position().z.to_bits(),
            original.z.to_bits()
        );
        ctx.finish_session().unwrap();
    }

    #[test]
    fn typed_brep_graph_paths_preserve_recursion_depth_refusal() {
        for qualification in [false, true] {
            let arena = DecodeArena::new();
            let mut policy = DecodePolicy::service();
            policy.limits.max_recursion_depth = 0;
            let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
            let mut brep = graph();
            let error = if qualification {
                brep.qualify_ids(&ctx, crate::ids::ID_FORMAT, "source")
            } else {
                brep.retain_body_keys(&ctx, &HashSet::new(), false)
            }
            .unwrap_err();
            let CodecError::ResourceLimit(first) = error else {
                panic!("BREP graph must refuse");
            };
            assert_eq!(first.dimension, ResourceDimension::RecursionDepth);
            assert!(
                matches!(ctx.finish_session(), Err(CodecError::ResourceLimit(limit)) if limit == first)
            );
        }
    }

    #[test]
    fn carrier_selection_keeps_its_procedure_and_support_surface() {
        use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
        use cadmpeg_ir::geometry::{ProceduralSurface, Surface};
        let mut geometry = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
        let carrier = geometry.faces[0].surface.clone();
        let support = cadmpeg_ir::ids::SurfaceId::mint("f3d:brep:surface#support").unwrap();
        geometry.surfaces.push(Surface {
            id: support.clone(),
            geometry: geometry.surfaces[0].geometry.clone(),
            source_object: None,
        });
        let definition = ProceduralSurface::new(
            "f3d:brep:procedure#replica".try_into().unwrap(),
            ProceduralSurfaceDefinition::Replica {
                source: support.clone(),
                transform: cadmpeg_ir::transform::Transform::identity(),
            },
            None,
        );
        let mut brep = Brep {
            asm: AsmBrep {
                bodies: geometry.bodies,
                regions: geometry.regions,
                shells: geometry.shells,
                faces: geometry.faces,
                loops: geometry.loops,
                coedges: geometry.coedges,
                edges: geometry.edges,
                vertices: geometry.vertices,
                points: geometry.points,
                surfaces: geometry.surfaces,
                curves: geometry.curves,
                pcurves: geometry.pcurves,
                procedural_surfaces: vec![(carrier, definition)],
                ..AsmBrep::default()
            },
            ..Brep::default()
        };
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        brep.retain_body_keys(&ctx, &HashSet::new(), false).unwrap();
        assert_eq!(brep.asm.procedural_surfaces.len(), 1);
        assert!(brep
            .asm
            .surfaces
            .iter()
            .any(|surface| surface.id == support));
        ctx.finish_session().unwrap();
    }

    #[test]
    fn direct_namespace_matches_qualify_ids() {
        let format = crate::ids::ID_FORMAT;
        let namespace = "blob-42";
        let records = vec![cadmpeg_asm::sab::Record {
            index: 1,
            name: "point".to_owned(),
            tokens: cadmpeg_asm::sab::TokenSlice::from_vec(vec![
                cadmpeg_asm::sab::Token::Ref(-1),
                cadmpeg_asm::sab::Token::Double(1.0),
                cadmpeg_asm::sab::Token::Double(2.0),
                cadmpeg_asm::sab::Token::Double(3.0),
            ]),
            offset: 0,
            len: 0,
        }];
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let mut unqualified = crate::brep::decode_with_workers(&ctx, &records, &[], "s", format, 1)
            .expect("unqualified decode");
        let mut direct = cadmpeg_asm::ids::with_brep_namespace(Some(namespace), || {
            let mut part = crate::brep::decode_with_workers(&ctx, &records, &[], "s", format, 1)
                .expect("direct decode");
            part.asm
                .body_native_keys
                .push(cadmpeg_asm::brep::records::BodyNativeKey {
                    source_namespace:
                        cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(format),
                    record_index: 1,
                    body: cadmpeg_ir::ids::BodyId::mint(format!(
                        "{format}:brep/{namespace}/brep:entity#1"
                    ))
                    .unwrap(),
                    body_ordinal: 0,
                    source_brep: None,
                    asm_body_key: Some(7),
                });
            part
        });
        unqualified
            .asm
            .body_native_keys
            .push(cadmpeg_asm::brep::records::BodyNativeKey {
                source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
                    format,
                ),
                record_index: 1,
                body: cadmpeg_ir::ids::BodyId::mint(format!("{format}:brep:entity#1")).unwrap(),
                body_ordinal: 0,
                source_brep: None,
                asm_body_key: Some(7),
            });
        unqualified
            .qualify_ids(&ctx, format, namespace)
            .expect("qualify_ids");
        direct
            .qualify_f3d_links(&ctx, format, namespace)
            .expect("qualify_f3d_links");
        let q_json = serde_json::to_string(&unqualified).unwrap();
        let d_json = serde_json::to_string(&direct).unwrap();
        assert_eq!(d_json, q_json);
    }
}
