// SPDX-License-Identifier: Apache-2.0
//! Emission of a [`Structure`] into CADIR.
//!
//! Each library body that an instance references becomes one body, built from
//! the triangles of all its shells by the mesh B-rep module. An instance
//! references a list of bodies, its body set. A library body that several body
//! sets list becomes one body for each set, so that each body has one owning
//! definition. A file with one instance and no
//! sub-assembly is a plain part: one part definition holds the bodies, and the
//! instance matrix moves the points. Any other file is an assembly: one part
//! definition per distinct body set, one group definition for the assembly and
//! one per sub-assembly, and one occurrence per tree node. A leaf occurrence
//! carries its world matrix. A sub-assembly occurrence takes its own matrix
//! when it has one, with `structure.subassembly-placement-assumed`, and the
//! identity otherwise.

use std::collections::{btree_map, BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, IdentityKey, UnknownId};
use cadmpeg_ir::products::{
    ExternalDocument, Occurrence, ProductDefinition, ProductDefinitionKind, Storage,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::unknown::part::{dropped_with, Cause, GivenUpPart, GivenUpRecord};

use super::shape::{append_shell, MeshData, MILLIMETRES_PER_METRE};
use super::structure::{Component, Structure};
use super::tree::SegmentTree;
use crate::dialect::Grammar;
use crate::loss::EdrawingsLossCode;
use crate::mesh_brep::{
    add_mesh_body, MeshBrepError, MeshBrepOptions, MeshInput, MAX_POSITIONS, MAX_TRIANGLES,
};

/// Operation name for the retained mesh bytes.
const RETAIN_MESH: &str = "edrawings_mesh";
/// Operation name for the retained entities.
const ADMIT_ENTITIES: &str = "edrawings_entity";
/// Bytes one retained position takes.
const POSITION_BYTES: u64 = 24;
/// Bytes one retained triangle takes.
const TRIANGLE_BYTES: u64 = 12;
/// Most shell failures a loss message lists.
// resource-cap: MAX_LISTED = N
const MAX_LISTED: usize = 5;

/// A body that was built.
struct Built {
    id: BodyId,
}

/// Totals over all bodies, for the loss notes.
#[derive(Default)]
struct Totals {
    bodies: usize,
    faces: usize,
    triangles: usize,
    open_bodies: Vec<String>,
    open_edges: usize,
    dropped: usize,
    dropped_zero: usize,
    dropped_thin: usize,
    dropped_component_triangles: usize,
    dropped_sliver: usize,
    collapsed_faces: usize,
    dropped_flat_shells: usize,
    t_junction_splits: usize,
    crack_merged_points: usize,
    fine_weld_bodies: usize,
    reversed_bodies: Vec<String>,
    reversed_components: usize,
}

/// The note for dropped triangles and dropped closed components; each clause
/// is present only when its count is not zero.
fn dropped_message(totals: &Totals) -> Option<String> {
    let mut clauses = Vec::new();
    if totals.dropped > 0 {
        clauses.push(format!(
            "{} degenerate triangles were dropped",
            totals.dropped
        ));
    }
    let components = totals.dropped_zero + totals.dropped_thin;
    if components > 0 {
        let mut kinds = Vec::new();
        if totals.dropped_thin > 0 {
            kinds.push(format!("{} thin cavities", totals.dropped_thin));
        }
        if totals.dropped_zero > 0 {
            kinds.push(format!("{} zero-volume pieces", totals.dropped_zero));
        }
        clauses.push(format!(
            "{components} closed components without a usable volume were dropped ({}; {} triangles)",
            kinds.join(", "),
            totals.dropped_component_triangles
        ));
    }
    if totals.dropped_sliver > 0 {
        clauses.push(format!(
            "{} open slivers below the part size were dropped",
            totals.dropped_sliver
        ));
    }
    if totals.dropped_flat_shells > 0 {
        clauses.push(format!(
            "{} closed shells of fewer than four faces without a volume were dropped",
            totals.dropped_flat_shells
        ));
    }
    if totals.collapsed_faces > 0 {
        clauses.push(format!(
            "{} faces without an area were removed and their neighbours joined",
            totals.collapsed_faces
        ));
    }
    (!clauses.is_empty()).then(|| clauses.join("; "))
}

/// The display name of tree node `index`.
fn display_name(tree: &SegmentTree<'_>, structure: &Structure, index: usize) -> String {
    let Some(node) = structure.nodes.get(index) else {
        return String::new();
    };
    [node.refname_slot, node.name_slot]
        .into_iter()
        .flatten()
        .filter_map(|slot| tree.text(slot))
        .map(str::trim)
        .find(|text| !text.is_empty())
        .map(str::to_owned)
        .or_else(|| node.user_name.clone().filter(|name| !name.is_empty()))
        .unwrap_or_else(|| node.segment.clone())
}

/// First active listing per node, including multi-segment suffix matches.
fn listings(structure: &Structure) -> Vec<Option<&Component>> {
    let mut by_segment = BTreeMap::new();
    for component in &structure.components {
        if Some(&component.state) != structure.current_state.as_ref() {
            continue;
        }
        let mut path = component.path.as_str();
        loop {
            by_segment.entry(path).or_insert(component);
            let Some((_, suffix)) = path.split_once('/') else {
                break;
            };
            path = suffix;
        }
    }
    structure
        .nodes
        .iter()
        .map(|node| by_segment.get(node.segment.as_str()).copied())
        .collect()
}

/// Visibility of tree node `index` in the active display state, and whether
/// the value comes from an inference (`defaultvisibility=off` or a listed
/// ancestor) and not from the listing of the node itself.
fn visibility(
    structure: &Structure,
    listed: &[Option<&Component>],
    index: usize,
) -> (Option<bool>, bool) {
    if structure.grammar.is_some_and(Grammar::solidworks_layout) {
        return inherited_visibility(structure, listed, index);
    }
    (
        listed.get(index).copied().flatten().map(|c| c.visible),
        false,
    )
}

/// Visibility under the rules of `SolidWorks` streams. A leaf follows its own
/// listing, then its own `defaultvisibility=off`, then the nearest listed
/// ancestor. A sub-assembly shows only its own listing. The second element is
/// true when the value comes from `defaultvisibility` or from an ancestor, or
/// when a listed ancestor holds the other value than the node's own listing.
/// This order is one reading of the two that the observed files allow
/// (EDR-14).
fn inherited_visibility(
    structure: &Structure,
    listed: &[Option<&Component>],
    index: usize,
) -> (Option<bool>, bool) {
    let Some(node) = structure.nodes.get(index) else {
        return (None, false);
    };
    if let Some(component) = listed.get(index).copied().flatten() {
        // A listed ancestor with the other value contests the node's own listing; the
        // listing wins, and the choice is an inference (EDR-14).
        let contested = ancestor_listing(structure, listed, node.parent)
            .is_some_and(|ancestor| ancestor.visible != component.visible);
        return (Some(component.visible), contested);
    }
    if !node.is_instance {
        return (None, false);
    }
    if node.hidden_by_default {
        return (Some(false), true);
    }
    match ancestor_listing(structure, listed, node.parent) {
        Some(component) => (Some(component.visible), true),
        None => (None, false),
    }
}

/// The listing of the nearest listed node from `cursor` up to the root.
fn ancestor_listing<'s>(
    structure: &'s Structure,
    listed: &[Option<&'s Component>],
    mut cursor: Option<usize>,
) -> Option<&'s Component> {
    while let Some(current) = cursor {
        if let Some(component) = listed.get(current).copied().flatten() {
            return Some(component);
        }
        cursor = structure.nodes.get(current).and_then(|n| n.parent);
    }
    None
}

/// The occurrence transform of a stream matrix: the column-vector form, in
/// millimetres. `None` when a value is not finite.
fn placement(matrix: Option<&[f32; 12]>) -> Option<Transform> {
    let Some(matrix) = matrix else {
        return Some(Transform::identity());
    };
    let [r0, r1, r2, r3, r4, r5, r6, r7, r8, tx, ty, tz] = matrix.map(f64::from);
    let scale = MILLIMETRES_PER_METRE;
    Transform::affine([
        [r0, r3, r6, tx * scale],
        [r1, r4, r7, ty * scale],
        [r2, r5, r8, tz * scale],
    ])
}

/// The last path component of a library body path.
fn body_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn lead(items: &[String]) -> String {
    let shown: Vec<&str> = items.iter().take(MAX_LISTED).map(String::as_str).collect();
    let more = items.len() - shown.len();
    if more > 0 {
        format!("{} and {more} more", shown.join(", "))
    } else {
        shown.join(", ")
    }
}

/// The body set of every instance: the library bodies that its includes name,
/// in order of first mention, and the instances that name none.
struct BodySets {
    /// Distinct body sets in order of first use.
    sets: Vec<Vec<usize>>,
    /// Index into `sets` by instance node.
    of_instance: BTreeMap<usize, usize>,
    /// Instance nodes that name no library body.
    unresolved: Vec<usize>,
    /// Include references that name no library body in instances that name
    /// another one.
    dangling: usize,
}

fn body_sets(structure: &Structure, instances: &[usize]) -> BodySets {
    let mut by_path: BTreeMap<&str, usize> = BTreeMap::new();
    for (index, body) in structure.bodies.iter().enumerate() {
        by_path.entry(body.path.as_str()).or_insert(index);
    }
    let mut result = BodySets {
        sets: Vec::new(),
        of_instance: BTreeMap::new(),
        unresolved: Vec::new(),
        dangling: 0,
    };
    let mut known: BTreeMap<Vec<usize>, usize> = BTreeMap::new();
    for &index in instances {
        let Some(node) = structure.nodes.get(index) else {
            continue;
        };
        let mut set: Vec<usize> = Vec::new();
        let mut missing = 0_usize;
        for path in &node.body_paths {
            match by_path.get(path.as_str()) {
                Some(&body) if !set.contains(&body) => set.push(body),
                Some(_) => {}
                None => missing += 1,
            }
        }
        if set.is_empty() {
            result.unresolved.push(index);
            continue;
        }
        result.dangling += missing;
        let next = result.sets.len();
        let slot = *known.entry(set.clone()).or_insert_with(|| {
            result.sets.push(set);
            next
        });
        result.of_instance.insert(index, slot);
    }
    result
}

/// Appearance that the stream holds and the output cannot carry: the colour
/// precedence between body, sub-segment, and part is open item EDR-13.
fn appearance_losses(structure: &Structure, built: &[usize], losses: &mut Vec<LossNote>) {
    if !structure.grammar.is_some_and(Grammar::solidworks_layout) {
        return;
    }
    let mut faces = 0_usize;
    let mut bodies = 0_usize;
    for library in built.iter().filter_map(|&i| structure.bodies.get(i)) {
        let differing = library
            .sub_colours
            .iter()
            .filter(|colour| colour.is_some() && **colour != library.colour)
            .count();
        if differing > 0 {
            bodies += 1;
            faces += differing;
        }
    }
    if faces > 0 {
        losses.push(EdrawingsLossCode::AppearanceFaceColourReduced.note(format!(
            "{faces} face group colours in {bodies} bodies were reduced to the colour of their body"
        )));
    }
    let leaves = structure
        .nodes
        .iter()
        .filter(|n| n.is_instance && (n.colour.is_some() || n.default_colour.is_some()))
        .count();
    let states = structure
        .components
        .iter()
        .filter(|c| c.overrides_appearance)
        .count();
    if leaves + states > 0 {
        losses.push(EdrawingsLossCode::AppearanceOverrideDropped.note(format!(
            "{leaves} part colour overrides and {states} display state colour or transparency \
             overrides were not transferred"
        )));
    }
}

/// The id of the body built under `scope`.
fn body_id(scope: &str) -> BodyId {
    BodyId::compose(
        &cadmpeg_ir::identity_namespace!("edrawings", "model", "body"),
        IdentityKey::encode_segment(scope),
    )
}

/// Emits `structure` into `ir`, and gives up into `given_up` the object records
/// and the tree nodes it does not transfer. Returns whether any body was
/// built.
pub(super) fn emit(
    ctx: &DecodeContext<'_>,
    tree: &SegmentTree<'_>,
    structure: &Structure,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<bool, CodecError> {
    let instances: Vec<usize> = (0..structure.nodes.len())
        .filter(|&i| structure.nodes.get(i).is_some_and(|n| n.is_instance))
        .collect();
    let single = instances.len() == 1 && structure.nodes.len() == 1;
    let sets = body_sets(structure, &instances);

    // The library bodies in order of first use, each built for the first set
    // that lists it; every later set that lists it gets a copy of its own.
    let mut order: Vec<usize> = Vec::new();
    let mut position: BTreeMap<usize, usize> = BTreeMap::new();
    let mut builds: Vec<(usize, String)> = Vec::new();
    let mut build_of: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for (set_index, set) in sets.sets.iter().enumerate() {
        for &body in set {
            position.entry(body).or_insert_with(|| {
                order.push(body);
                builds.push((body, format!("body{}", order.len() - 1)));
                build_of.insert((set_index, body), builds.len() - 1);
                order.len() - 1
            });
        }
    }
    for (set_index, set) in sets.sets.iter().enumerate() {
        for &body in set {
            if let (Some(&k), None) = (position.get(&body), build_of.get(&(set_index, body))) {
                builds.push((body, format!("body{k}-{set_index}")));
                build_of.insert((set_index, body), builds.len() - 1);
            }
        }
    }
    let mut first_instances = BTreeMap::new();
    for (&node, &set) in &sets.of_instance {
        first_instances.entry(set).or_insert(node);
    }
    let first_instance_of_set = |set: usize| first_instances.get(&set).copied();
    let single_node = single
        .then(|| sets.of_instance.keys().next().copied())
        .flatten();

    // Bodies.
    let mut built: Vec<Option<Built>> = Vec::new();
    let mut totals = Totals::default();
    let mut shell_failures: Vec<String> = Vec::new();
    let mut shell_failure_count = 0_usize;
    let mut dropped_normal_shells = 0_usize;
    let mut dropped_normal_bodies: Vec<String> = Vec::new();
    let mut dropped_normal_reasons: BTreeSet<&'static str> = BTreeSet::new();
    let mut shell_parts: BTreeMap<u32, Option<UnknownId>> = BTreeMap::new();
    let shell_code = EdrawingsLossCode::ModelShellInvalid.kind();
    let mut admitted = u64_from_index(ir.entity_count());
    let options = MeshBrepOptions::default();
    let lone_set = matches!(sets.sets.as_slice(), [set] if set.len() == 1);
    let world = single_node
        .and_then(|node| structure.nodes.get(node))
        .and_then(|n| n.matrix);
    for (body_index, scope) in &builds {
        let Some(library) = structure.bodies.get(*body_index) else {
            built.push(None);
            continue;
        };
        let name = match single_node {
            Some(node) if lone_set => display_name(tree, structure, node),
            _ => body_name(&library.path).to_owned(),
        };
        let mut mesh = MeshData::default();
        let mut failed_shell: Option<UnknownId> = None;
        let mut names_absent_object = false;
        for &slot in &library.slots {
            if let Err(error) = append_shell(
                tree,
                slot,
                world.as_ref(),
                (MAX_POSITIONS, MAX_TRIANGLES),
                &mut mesh,
            ) {
                if let btree_map::Entry::Vacant(entry) = shell_parts.entry(slot) {
                    let part = match tree.objects.get(&slot) {
                        Some(stored) => {
                            let part = super::give_up_span(
                                ctx,
                                tree,
                                super::OBJECT_PART,
                                stored.span,
                                error.cause(),
                                CodecError::malformed(format_args!(
                                    "{shell_code}: {}",
                                    error.text()
                                )),
                            )?;
                            let id = part.id().clone();
                            given_up.push(part);
                            Some(id)
                        }
                        None => None,
                    };
                    entry.insert(part);
                }
                let part = shell_parts.get(&slot).cloned().flatten();
                if part.is_none() {
                    names_absent_object = true;
                    shell_failure_count += 1;
                    if shell_failures.len() < MAX_LISTED {
                        shell_failures.push(format!("object {slot} of {name}: {}", error.text()));
                    }
                }
                if failed_shell.is_none() {
                    failed_shell = part;
                }
            }
        }
        if mesh.dropped_normal_shells > 0 {
            dropped_normal_shells += mesh.dropped_normal_shells;
            dropped_normal_bodies.push(name.clone());
            if let Some(error) = mesh.dropped_normals_error {
                dropped_normal_reasons.insert(error.text());
            }
        }
        ctx.retain_bytes(
            u64_from_index(mesh.positions.len()) * POSITION_BYTES
                + u64_from_index(mesh.triangles.len()) * TRIANGLE_BYTES,
            RETAIN_MESH,
        )?;
        let colour = library
            .colour
            .map(|[r, g, b]| Color::from_rgba8(r, g, b, u8::MAX));
        let input = MeshInput {
            scope,
            name: Some(&name),
            color: colour,
            positions: &mesh.positions,
            triangles: &mesh.triangles,
        };
        match add_mesh_body(ir, &input, options) {
            Ok(summary) => {
                totals.bodies += 1;
                totals.faces += summary.faces;
                totals.triangles += summary.triangles;
                totals.dropped += summary.dropped_degenerate_triangles;
                totals.dropped_zero += summary.dropped_zero_components;
                totals.dropped_thin += summary.dropped_thin_components;
                totals.dropped_component_triangles += summary.dropped_component_triangles;
                totals.dropped_sliver += summary.dropped_sliver_components;
                totals.collapsed_faces += summary.collapsed_faces;
                totals.dropped_flat_shells += summary.dropped_flat_shells;
                totals.t_junction_splits += summary.t_junction_splits;
                totals.crack_merged_points += summary.crack_merged_points;
                totals.fine_weld_bodies += usize::from(summary.fine_weld);
                if summary.reversed {
                    totals.reversed_bodies.push(name.clone());
                    totals.reversed_components += summary.reversed_components;
                }
                if !summary.closed {
                    totals.open_bodies.push(name.clone());
                    totals.open_edges += summary.open_edges + summary.non_manifold_edges;
                }
                built.push(Some(Built { id: summary.body }));
            }
            Err(error) => {
                let body = body_id(scope);
                let cause = match error {
                    MeshBrepError::Empty if names_absent_object => Cause::Unreadable,
                    _ => error.cause(),
                };
                losses.push(match (&error, &failed_shell) {
                    (MeshBrepError::Empty, Some(shell)) => dropped_with(&body, shell),
                    _ => GivenUpRecord::new(
                        &body,
                        cause,
                        format_args!("body {name} could not be built: {error}"),
                    )
                    .loss(),
                });
                built.push(None);
            }
        }
        ctx.admit_entities(
            u64_from_index(ir.entity_count()),
            &mut admitted,
            ADMIT_ENTITIES,
        )?;
    }

    if shell_failure_count > 0 {
        losses.push(EdrawingsLossCode::ModelShellInvalid.note(format!(
            "{shell_failure_count} shells that the store does not hold were left out of their \
             bodies: {}",
            lead(&shell_failures)
        )));
    }
    if dropped_normal_shells > 0 {
        let reasons: Vec<&str> = dropped_normal_reasons.into_iter().collect();
        losses.push(EdrawingsLossCode::ModelShellInvalid.note(format!(
            "{dropped_normal_shells} shells of {} bodies had unusable vertex normals ({}); their \
             points and triangles were kept without stored normals: {}",
            dropped_normal_bodies.len(),
            reasons.join(", "),
            lead(&dropped_normal_bodies)
        )));
    }
    let code = EdrawingsLossCode::ModelObjectInvalid.kind();
    for node in sets
        .unresolved
        .iter()
        .filter_map(|&index| structure.nodes.get(index))
    {
        given_up.push(super::give_up_span(
            ctx,
            tree,
            super::NODE_PART,
            node.span,
            Cause::Undecoded,
            CodecError::malformed(format_args!("{code}: the instance names no library body")),
        )?);
    }
    if sets.dangling > 0 {
        losses.push(EdrawingsLossCode::ModelObjectInvalid.note(format!(
            "{} body references of instances name no library body and were left out",
            sets.dangling
        )));
    }
    if totals.bodies == 0 {
        if super::drawings::emit(tree, structure, ir, losses) {
            let root_id = crate::ids::definition(0);
            ir.model.product_definitions.push(ProductDefinition {
                id: root_id.clone(),
                kind: Some(ProductDefinitionKind::Group),
                source_name: structure
                    .document_slot
                    .and_then(|slot| tree.text(slot))
                    .map(|text| text.trim().to_owned())
                    .filter(|text| !text.is_empty()),
                label: None,
                bodies: Vec::new(),
                ..ProductDefinition::root(root_id, ExternalDocument::default())
            });
            return finish(ctx, ir, &mut admitted);
        }
        losses.push(
            EdrawingsLossCode::ModelNoGeometry
                .note("the model stream holds no instance with a body that could be built"),
        );
        return Ok(false);
    }
    let mut clauses: Vec<String> = Vec::new();
    if totals.t_junction_splits + totals.crack_merged_points > 0 {
        clauses.push(format!(
            "{} T-junction edge splits, {} crack points merged",
            totals.t_junction_splits, totals.crack_merged_points
        ));
    }
    if totals.fine_weld_bodies > 0 {
        clauses.push(format!(
            "{} bodies welded finer to keep features as thin as the weld tolerance",
            totals.fine_weld_bodies
        ));
    }
    let repairs = if clauses.is_empty() {
        String::new()
    } else {
        format!("; {}", clauses.join("; "))
    };
    losses.push(EdrawingsLossCode::GeometryReconstructedFromMesh.note(format!(
        "{} bodies were rebuilt from display meshes ({} triangles{repairs}) as {} planar faces with straight \
         edges; the source stores no analytic surfaces or curves",
        totals.bodies, totals.triangles, totals.faces
    )));
    if !totals.open_bodies.is_empty() {
        losses.push(EdrawingsLossCode::GeometryOpenBody.note(format!(
            "{} bodies are not watertight and are sheets ({} open or non-manifold edges): {}",
            totals.open_bodies.len(),
            totals.open_edges,
            lead(&totals.open_bodies)
        )));
    }
    if !totals.reversed_bodies.is_empty() {
        losses.push(EdrawingsLossCode::GeometryBodyReversed.note(format!(
            "{} closed components of {} bodies faced the wrong way for their nesting and were reversed: {}",
            totals.reversed_components,
            totals.reversed_bodies.len(),
            lead(&totals.reversed_bodies)
        )));
    }
    if let Some(message) = dropped_message(&totals) {
        losses.push(EdrawingsLossCode::GeometryDegenerateTriangles.note(message));
    }
    let built_libraries: Vec<usize> = builds
        .iter()
        .zip(&built)
        .filter(|(_, body)| body.is_some())
        .map(|(&(library, _), _)| library)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    appearance_losses(structure, &built_libraries, losses);

    // Definitions: one part per body set with at least one built body.
    let mut part_definition: BTreeMap<usize, usize> = BTreeMap::new();
    for (set_index, set) in sets.sets.iter().enumerate() {
        let bodies: Vec<BodyId> = set
            .iter()
            .filter_map(|&body| build_of.get(&(set_index, body)))
            .filter_map(|&build| built.get(build).and_then(Option::as_ref))
            .map(|body| body.id.clone())
            .collect();
        if bodies.is_empty() {
            continue;
        }
        let label =
            first_instance_of_set(set_index).map(|node| display_name(tree, structure, node));
        let only = match set.as_slice() {
            [body] => structure.bodies.get(*body),
            _ => None,
        };
        let (source_name, label) = match (single, only) {
            (true, _) => (label, None),
            (false, Some(library)) => (Some(body_name(&library.path).to_owned()), label),
            (false, None) => (None, label),
        };
        let index = ir.model.product_definitions.len();
        let id = crate::ids::definition(index);
        let mut definition = if single {
            ProductDefinition::root(id, ExternalDocument::default())
        } else {
            ProductDefinition::new(id, Storage::Embedded)
        };
        definition.kind = Some(ProductDefinitionKind::Part);
        definition.source_name = source_name;
        definition.label = label;
        definition.bodies = bodies;
        ir.model.product_definitions.push(definition);
        part_definition.insert(set_index, index);
    }
    if single {
        display_states_dropped(structure, losses);
        // discarded-value: bodies were already emitted; return value only suppresses model.no-geometry.
        let _ = super::drawings::emit(tree, structure, ir, losses);
        return finish(ctx, ir, &mut admitted);
    }

    // The assembly root and sub-assemblies.
    let root_definition = ir.model.product_definitions.len();
    let document = structure
        .document_slot
        .and_then(|slot| tree.text(slot))
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty());
    ir.model.product_definitions.push(ProductDefinition {
        id: crate::ids::definition(root_definition),
        kind: Some(ProductDefinitionKind::Group),
        source_name: document,
        label: None,
        bodies: Vec::new(),
        ..ProductDefinition::root(
            crate::ids::definition(root_definition),
            ExternalDocument::default(),
        )
    });
    let mut assembly_definition: BTreeMap<usize, usize> = BTreeMap::new();
    for (index, node) in structure.nodes.iter().enumerate() {
        if node.is_instance {
            continue;
        }
        let definition = ir.model.product_definitions.len();
        ir.model.product_definitions.push(ProductDefinition {
            id: crate::ids::definition(definition),
            kind: Some(ProductDefinitionKind::Group),
            source_name: Some(display_name(tree, structure, index)),
            label: None,
            bodies: Vec::new(),
            ..ProductDefinition::new(crate::ids::definition(definition), Storage::Embedded)
        });
        assembly_definition.insert(index, definition);
    }

    let mut invalid_placements = Vec::new();
    let listed = listings(structure);
    let mut inferred_visibility = Vec::new();
    let mut dropped_occurrences = Vec::new();
    for (index, node) in structure.nodes.iter().enumerate() {
        let definition = if node.is_instance {
            sets.of_instance
                .get(&index)
                .and_then(|set| part_definition.get(set))
        } else {
            assembly_definition.get(&index)
        };
        let Some(&definition) = definition else {
            if let Some(&set) = sets.of_instance.get(&index) {
                dropped_occurrences.push((index, set));
            }
            continue;
        };
        let owner = node
            .parent
            .and_then(|parent| assembly_definition.get(&parent).copied())
            .unwrap_or(root_definition);
        let transform = placement(node.matrix.as_ref()).unwrap_or_else(|| {
            invalid_placements.push(display_name(tree, structure, index));
            Transform::identity()
        });
        let mut occurrence = Occurrence::new(
            crate::ids::occurrence(index),
            crate::ids::definition(definition),
            Some(transform),
        );
        occurrence.name = Some(display_name(tree, structure, index));
        let (visible, inferred) = visibility(structure, &listed, index);
        occurrence.visible = visible;
        if inferred {
            inferred_visibility.push(display_name(tree, structure, index));
        }
        ir.model.product_definitions[owner]
            .occurrences
            .push(occurrence.id.clone());
        ir.model.occurrences.push(occurrence);
    }
    if !invalid_placements.is_empty() {
        losses.push(EdrawingsLossCode::StructurePlacementInvalid.note(format!(
            "{} placements hold a non-finite value and were set to the identity: {}",
            invalid_placements.len(),
            lead(&invalid_placements)
        )));
    }
    if !dropped_occurrences.is_empty() {
        let names: Vec<String> = dropped_occurrences
            .iter()
            .map(|&(index, _)| display_name(tree, structure, index))
            .collect();
        losses.push(EdrawingsLossCode::StructureOccurrenceDropped.note(format!(
            "{} instances have no occurrence because none of their bodies was built, and their \
             placements were not transferred: {}",
            names.len(),
            lead(&names)
        )));
        for &(index, set) in &dropped_occurrences {
            let body = sets
                .sets
                .get(set)
                .and_then(|bodies| bodies.first())
                .and_then(|&body| build_of.get(&(set, body)))
                .and_then(|&build| builds.get(build));
            if let Some((_, scope)) = body {
                losses.push(dropped_with(crate::ids::occurrence(index), body_id(scope)));
            }
        }
    }
    // EDR-09: a matrix on a sub-assembly has no observed case.
    let matrixed: Vec<String> = structure
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| !node.is_instance && node.matrix.is_some())
        .map(|(index, _)| display_name(tree, structure, index))
        .collect();
    if !matrixed.is_empty() {
        losses.push(
            EdrawingsLossCode::StructureSubassemblyPlacementAssumed.note(format!(
                "{} sub-assemblies hold a matrix that became the transform of their occurrence; \
                 how it combines with the matrices of the instances below is not known: {}",
                matrixed.len(),
                lead(&matrixed)
            )),
        );
    }
    display_states_dropped(structure, losses);
    if !inferred_visibility.is_empty() {
        losses.push(EdrawingsLossCode::StructureVisibilityInferred.note(format!(
            "{} occurrences take their visibility from defaultvisibility=off or from a listed \
             ancestor, or keep their own listing against a listed ancestor with the other value, \
             a reading that the format does not settle: {}",
            inferred_visibility.len(),
            lead(&inferred_visibility)
        )));
    }
    // discarded-value: bodies were already emitted; return value only suppresses model.no-geometry.
    let _ = super::drawings::emit(tree, structure, ir, losses);
    finish(ctx, ir, &mut admitted)
}

/// Charges the display states other than the applied one (EDR-09).
fn display_states_dropped(structure: &Structure, losses: &mut Vec<LossNote>) {
    let unapplied: Vec<String> = structure
        .states
        .iter()
        .filter(|state| structure.current_state.as_ref() != Some(*state))
        .cloned()
        .collect();
    if !unapplied.is_empty() {
        losses.push(
            EdrawingsLossCode::StructureDisplayStatesDropped.note(format!(
                "{} display states other than the current one were not applied: {}",
                unapplied.len(),
                lead(&unapplied)
            )),
        );
    }
}

fn finish(ctx: &DecodeContext<'_>, ir: &mut CadIr, admitted: &mut u64) -> Result<bool, CodecError> {
    ctx.admit_entities(u64_from_index(ir.entity_count()), admitted, ADMIT_ENTITIES)?;
    Ok(true)
}
