// SPDX-License-Identifier: Apache-2.0
//! Emission of a [`Structure`] into CADIR.
//!
//! Each library body that an active-configuration instance references becomes
//! one body, built from the triangles of all its shells by the mesh B-rep
//! module. An instance references a list of bodies, its body set. A library
//! body that several body sets list becomes one body for each set, so that
//! each body has one owning definition. A file with one instance and no
//! sub-assembly is a plain part: one part definition holds the bodies, and the
//! instance matrix moves the points. Any other file is an assembly: one part
//! definition per distinct body set, one group definition for the assembly and
//! one per sub-assembly (and per drawing view when multiple views hold 3D
//! model nodes), and one occurrence per tree node. A leaf occurrence carries
//! its absolute matrix in millimetres. A sub-assembly occurrence takes its own
//! matrix when it has one, with `structure.subassembly-placement-assumed`,
//! and the identity otherwise.

use std::collections::{btree_map, BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::AssetId;
use cadmpeg_ir::design::configuration::{
    Arrangement, ArrangementKind, DesignConfiguration, OccurrenceOverride, Overrides,
};
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::units::UnitSystem;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, IdentityKey, OccurrenceId, ProductDefinitionId, UnknownId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::products::{
    ExternalDocument, Occurrence, ProductDefinition, ProductDefinitionKind, Storage,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::tessellation::{
    ColorAddressing, MeshColors, Meshed, Tessellation, TessellationMesh,
    TessellationTextureAssignment, TextureCoordinateAddressing, TextureCoordinates,
};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FinitePoint2, FinitePoint3, FiniteVector3};
use cadmpeg_ir::unknown::part::{dropped_with, Cause, GivenUpPart, GivenUpRecord};

use super::appearance::{
    parse_shell_uvs, AppearanceContext, EmittedOccurrence, FinishInputs, PreparedBody,
};
use super::shape::{append_shell_with_attrs, MeshData};
use super::structure::{column_transform, Component, Structure, RIGID_MATRIX_TOL};
use super::tree::{ClaimedSide, SegmentTree};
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
/// Bytes one retained normal takes.
const NORMAL_BYTES: u64 = 24;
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
    deduped_double_sided: usize,
    collapsed_faces: usize,
    t_junction_splits: usize,
    crack_merged_points: usize,
    fine_weld_bodies: usize,
    reversed_bodies: Vec<String>,
    reversed_components: usize,
}

/// The note for dropped degenerate triangles, deduplicated double-sided
/// back-side triangles, and collapsed digon faces; each clause is present only
/// when its count is not zero.
fn dropped_message(totals: &Totals) -> Option<String> {
    let mut clauses = Vec::new();
    if totals.dropped > 0 {
        clauses.push(format!(
            "{} degenerate triangles were dropped",
            totals.dropped
        ));
    }
    if totals.deduped_double_sided > 0 {
        clauses.push(format!(
            "{} duplicate back-side triangles were removed from double-sided surfaces",
            totals.deduped_double_sided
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

/// The display name of tree node `index` and the text slot id it came from,
/// when taken from `refname` or `name`.
///
/// Precedence: `refname` text slot, `name` text slot, UTF-8 `UserIndexData`
/// `name`, `name=` option, `refname=` option, leaf of `mbd_comp_name=`,
/// `display name=` option, then segment name.
fn display_name_with_slot(
    tree: &SegmentTree<'_>,
    structure: &Structure,
    index: usize,
) -> (String, Option<u32>) {
    let Some(node) = structure.nodes.get(index) else {
        return (String::new(), None);
    };
    for slot in [node.refname_slot, node.name_slot].into_iter().flatten() {
        if let Some(text) = tree.text(slot).map(str::trim).filter(|t| !t.is_empty()) {
            return (text.to_owned(), Some(slot));
        }
    }
    let name = node
        .index_name
        .clone()
        .filter(|name| !name.is_empty())
        .or_else(|| node.user_name.clone().filter(|name| !name.is_empty()))
        .or_else(|| node.refname_option.clone().filter(|name| !name.is_empty()))
        .or_else(|| node.mbd_name.clone().filter(|name| !name.is_empty()))
        .or_else(|| {
            node.display_name_option
                .clone()
                .filter(|name| !name.is_empty())
        })
        .unwrap_or_else(|| node.segment.clone());
    (name, None)
}

fn display_name(tree: &SegmentTree<'_>, structure: &Structure, index: usize) -> String {
    display_name_with_slot(tree, structure, index).0
}

/// Normalizes a display-state component path to the portion after `/includes/`.
fn normalize_component_path(raw: &str) -> &str {
    let trimmed = raw.trim().trim_matches('/');
    trimmed
        .split_once("/includes/")
        .map_or(trimmed, |(_, tail)| tail.trim_matches('/'))
}

/// Result of matching a display-state component path against active-config nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NodeMatch {
    Unique(usize),
    Ambiguous,
    None,
}

/// Lookup table mapping display-state component paths to active-config nodes
/// without collapsing duplicate segment names across sub-assemblies.
pub(super) struct NodeMatcher<'a> {
    by_child: HashMap<(Option<usize>, &'a str), Option<usize>>,
    unique_segment: HashMap<&'a str, Option<usize>>,
}

impl<'a> NodeMatcher<'a> {
    pub(super) fn new(structure: &'a Structure) -> Self {
        let mut by_child: HashMap<(Option<usize>, &'a str), Option<usize>> =
            HashMap::with_capacity(structure.nodes.len());
        let mut unique_segment: HashMap<&'a str, Option<usize>> =
            HashMap::with_capacity(structure.nodes.len());
        for (index, node) in structure.nodes.iter().enumerate() {
            by_child
                .entry((node.includes_parent, node.segment.as_str()))
                .and_modify(|slot| *slot = None)
                .or_insert(Some(index));
            unique_segment
                .entry(node.segment.as_str())
                .and_modify(|slot| *slot = None)
                .or_insert(Some(index));
        }
        Self {
            by_child,
            unique_segment,
        }
    }

    pub(super) fn resolve(&self, raw_path: &str) -> NodeMatch {
        let norm = normalize_component_path(raw_path);
        if norm.is_empty() {
            return NodeMatch::None;
        }
        let parts: Vec<&str> = norm.split('/').filter(|p| !p.is_empty()).collect();
        let Some(&last) = parts.last() else {
            return NodeMatch::None;
        };
        for start in 0..parts.len() {
            let mut parent: Option<usize> = None;
            let mut matched = true;
            for &part in &parts[start..] {
                match self.by_child.get(&(parent, part)).copied() {
                    Some(Some(index)) => parent = Some(index),
                    Some(None) => return NodeMatch::Ambiguous,
                    None => {
                        matched = false;
                        break;
                    }
                }
            }
            if matched {
                return parent.map_or(NodeMatch::None, NodeMatch::Unique);
            }
        }
        self.unique_segment
            .get(last)
            .copied()
            .flatten()
            .map_or(NodeMatch::None, NodeMatch::Unique)
    }
}

/// First active display-state listing per node.
fn listings<'a>(structure: &'a Structure, matcher: &NodeMatcher<'_>) -> Vec<Option<&'a Component>> {
    let mut out = vec![None; structure.nodes.len()];
    let Some(current_idx) = structure.current_state_idx else {
        return out;
    };
    for component in &structure.components {
        if component.state != current_idx {
            continue;
        }
        if let NodeMatch::Unique(index) = matcher.resolve(&component.path) {
            if let Some(slot) = out.get_mut(index) {
                if slot.is_none() {
                    *slot = Some(component);
                }
            }
        }
    }
    out
}

/// Visibility of tree node `index` in the active display state, and whether
/// the value comes from an inference (`defaultvisibility=off` or a listed
/// ancestor, or a listing contested by an ancestor with the opposite value).
fn visibility(
    structure: &Structure,
    listed: &[Option<&Component>],
    index: usize,
) -> (Option<bool>, bool) {
    let Some(node) = structure.nodes.get(index) else {
        return (None, false);
    };
    if let Some(component) = listed.get(index).copied().flatten() {
        let contested = ancestor_listing(structure, listed, node.parent)
            .is_some_and(|ancestor| ancestor.visible != component.visible);
        return (Some(component.visible), contested);
    }
    if !node.is_instance {
        return if node.hidden_by_visibility {
            (Some(false), false)
        } else {
            (None, false)
        };
    }
    if node.hidden_by_default {
        return (Some(false), true);
    }
    if node.hidden_by_visibility {
        return (Some(false), false);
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

/// The occurrence transform of a stream matrix, in millimetres, with a
/// rounded rotation made exact. `None` when a value is not finite.
fn placement(matrix: Option<&[f32; 12]>, unit_scale: f64) -> Option<Transform> {
    let Some(matrix) = matrix else {
        return Some(Transform::identity());
    };
    let stored = column_transform(matrix, unit_scale)?;
    Some(
        stored
            .nearest_rigid(RIGID_MATRIX_TOL)
            .map_or(stored, Transform::from),
    )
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
    of_instance: HashMap<usize, usize>,
    /// Instance nodes that name no library body.
    unresolved: Vec<usize>,
    /// Include references that name no library body in instances that name
    /// another one.
    dangling: usize,
}

fn body_sets(structure: &Structure, instances: &[usize]) -> BodySets {
    let mut by_path_id: HashMap<u32, usize> = HashMap::with_capacity(structure.bodies.len());
    for (index, body) in structure.bodies.iter().enumerate() {
        by_path_id.entry(body.path_id).or_insert(index);
    }
    let mut result = BodySets {
        sets: Vec::new(),
        of_instance: HashMap::with_capacity(instances.len()),
        unresolved: Vec::new(),
        dangling: 0,
    };
    let mut known: HashMap<Vec<usize>, usize> = HashMap::new();
    let mut seen: HashSet<usize> = HashSet::new();
    for &index in instances {
        let Some(node) = structure.nodes.get(index) else {
            continue;
        };
        let mut set: Vec<usize> = Vec::with_capacity(node.body_path_ids.len());
        seen.clear();
        let mut missing = 0_usize;
        for &path_id in &node.body_path_ids {
            match by_path_id.get(&path_id) {
                Some(&body) => {
                    if seen.insert(body) {
                        set.push(body);
                    }
                }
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

/// Optional appearance attachments for the body's single display [`Tessellation`].
struct MeshExtras {
    tri_colours: Option<Vec<Color>>,
    uvs: Option<Vec<FinitePoint2>>,
    tri_textures: Vec<Option<AssetId>>,
}

/// Drops recorded while assembling display [`Tessellation`] records.
#[derive(Default)]
struct TessellationDrops {
    mesh: usize,
    normals: usize,
    colours: usize,
    uvs: usize,
    tex_assignments: usize,
}

/// Owned, finite display-mesh buffers ready to hand to `Tessellation`.
struct CompactedMesh {
    positions: Vec<FinitePoint3>,
    triangles: Vec<[u32; 3]>,
    normals: Option<Vec<FiniteVector3>>,
    uvs: Option<Vec<FinitePoint2>>,
}

/// Compacts `mesh` vertices (and aligned normals / UVs) to vertices referenced
/// by `triangles` when any stored vertex or normal is non-finite.
fn compact_if_nonfinite(
    mesh: &MeshData,
    mut uvs: Option<Vec<FinitePoint2>>,
    drops: &mut TessellationDrops,
) -> Option<CompactedMesh> {
    let any_bad_pos = mesh
        .positions
        .iter()
        .any(|p| !p[0].is_finite() || !p[1].is_finite() || !p[2].is_finite());
    let has_matching_normals = mesh
        .normals
        .as_deref()
        .is_some_and(|n| n.len() == mesh.positions.len());
    let any_bad_norm = has_matching_normals
        && mesh.normals.as_deref().is_some_and(|ns| {
            ns.iter()
                .any(|n| !n[0].is_finite() || !n[1].is_finite() || !n[2].is_finite())
        });
    if !any_bad_pos && !any_bad_norm {
        let positions: Vec<FinitePoint3> = mesh
            .positions
            .iter()
            .map(|&[x, y, z]| FinitePoint3::new(Point3::new(x, y, z)))
            .collect::<Option<Vec<_>>>()?;
        let normals = if has_matching_normals {
            mesh.normals.as_deref().and_then(|ns| {
                ns.iter()
                    .map(|&[x, y, z]| FiniteVector3::new(Vector3::new(x, y, z)))
                    .collect::<Option<Vec<_>>>()
            })
        } else {
            None
        };
        return Some(CompactedMesh {
            positions,
            triangles: mesh.triangles.clone(),
            normals,
            uvs,
        });
    }

    let mut remap: Vec<Option<u32>> = vec![None; mesh.positions.len()];
    let mut positions = Vec::new();
    let mut normals: Option<Vec<FiniteVector3>> = has_matching_normals.then(Vec::new);
    let uvs_aligned = uvs
        .as_ref()
        .is_some_and(|v| v.len() == mesh.positions.len());
    let mut out_uvs: Option<Vec<FinitePoint2>> = uvs_aligned.then(Vec::new);
    let mut triangles = Vec::with_capacity(mesh.triangles.len());
    for &[a, b, c] in &mesh.triangles {
        let mut mapped = [0_u32; 3];
        for (slot, old_u32) in mapped.iter_mut().zip([a, b, c]) {
            let old = usize::try_from(old_u32).ok()?;
            let new_idx =
                match *remap.get(old)? {
                    Some(idx) => idx,
                    None => {
                        let &[x, y, z] = mesh.positions.get(old)?;
                        let pos = FinitePoint3::new(Point3::new(x, y, z))?;
                        let idx = u32::try_from(positions.len()).ok()?;
                        positions.push(pos);
                        if let Some(norm_out) = normals.as_mut() {
                            match mesh.normals.as_deref().and_then(|ns| ns.get(old)).and_then(
                                |&[nx, ny, nz]| FiniteVector3::new(Vector3::new(nx, ny, nz)),
                            ) {
                                Some(n) => norm_out.push(n),
                                None => {
                                    normals = None;
                                    drops.normals += 1;
                                }
                            }
                        }
                        if let (Some(uv_in), Some(uv_out)) = (uvs.as_ref(), out_uvs.as_mut()) {
                            uv_out.push(uv_in[old]);
                        }
                        remap[old] = Some(idx);
                        idx
                    }
                };
            *slot = new_idx;
        }
        triangles.push(mapped);
    }
    if uvs.is_some() && !uvs_aligned {
        drops.uvs += 1;
        uvs = None;
        out_uvs = uvs;
    }
    Some(CompactedMesh {
        positions,
        triangles,
        normals,
        uvs: out_uvs,
    })
}

/// Builds the single display [`Tessellation`] for `body`, preserving stored
/// vertex normals (`ShadedList`) when every referenced vertex supplies usable
/// normals and omitting shading normals (`List`) otherwise. Attaches optional
/// colours, UVs, and texture assignments independently so a bad extra never
/// drops the display mesh.
fn build_tessellation(
    scope: &str,
    body: &BodyId,
    mesh: &MeshData,
    extras: MeshExtras,
    drops: &mut TessellationDrops,
) -> Option<Tessellation> {
    if mesh.positions.is_empty() || mesh.triangles.is_empty() {
        return None;
    }
    let Some(CompactedMesh {
        positions,
        triangles,
        normals,
        uvs,
    }) = compact_if_nonfinite(mesh, extras.uvs, drops)
    else {
        drops.mesh += 1;
        return None;
    };
    let vert_count = positions.len();
    let tri_count = triangles.len();
    let Ok(lanes) = TessellationMesh::from_checked_list_lanes(positions, triangles, normals) else {
        drops.mesh += 1;
        return None;
    };
    let Ok(mut tessellation) =
        Tessellation::from_parts(crate::ids::tessellation(scope), lanes, Vec::new())
    else {
        drops.mesh += 1;
        return None;
    };
    tessellation = tessellation.with_of(Meshed::Body {
        body: body.clone(),
        faces: Vec::new(),
    });
    if let Some(values) = extras.tri_colours {
        if values.len() == tri_count {
            if let Ok(updated) = tessellation.with_colors(Some(MeshColors {
                addressing: ColorAddressing::Triangle,
                values,
            })) {
                tessellation = updated;
            } else {
                drops.mesh += 1;
                return None;
            }
        } else {
            drops.colours += 1;
        }
    }
    if let Some(uv_values) = uvs {
        if uv_values.len() == vert_count {
            let uv_set = TextureCoordinates {
                name: cadmpeg_core::nonblank_const!("uv"),
                addressing: TextureCoordinateAddressing::Vertex,
                values: uv_values,
            };
            if let Ok(updated) = tessellation.with_texture_coordinates(vec![uv_set]) {
                tessellation = updated;
            } else {
                drops.mesh += 1;
                return None;
            }
            if !extras.tri_textures.is_empty() {
                if extras.tri_textures.len() == tri_count {
                    let mut by_asset: BTreeMap<AssetId, Vec<u32>> = BTreeMap::new();
                    for (ti, asset) in extras.tri_textures.into_iter().enumerate() {
                        if let (Some(asset), Ok(ord)) = (asset, u32::try_from(ti)) {
                            by_asset.entry(asset).or_default().push(ord);
                        }
                    }
                    let assignments: Vec<TessellationTextureAssignment> = by_asset
                        .into_iter()
                        .filter(|(_, tris)| !tris.is_empty())
                        .map(|(texture, tris)| TessellationTextureAssignment {
                            source_id: None,
                            texture,
                            triangles: tris,
                        })
                        .collect();
                    if !assignments.is_empty() {
                        if let Ok(updated) = tessellation.with_texture_assignments(assignments) {
                            tessellation = updated;
                        } else {
                            drops.mesh += 1;
                            return None;
                        }
                    }
                } else {
                    drops.tex_assignments += 1;
                }
            }
        } else {
            drops.uvs += 1;
        }
    }
    Some(tessellation)
}
/// The id of the body built under `scope`.
fn body_id(scope: &str) -> BodyId {
    BodyId::compose(
        &cadmpeg_ir::identity_namespace!("edrawings", "model", "body"),
        IdentityKey::encode_segment(scope),
    )
}

/// Emits configuration and unit losses that apply to both parts and assemblies.
fn structure_losses(structure: &Structure, losses: &mut Vec<LossNote>) {
    if structure.units_assumed {
        losses.push(EdrawingsLossCode::StructureUnitsAssumed.note(
            "an exchange-writer stream stated no valid model_units option; metres were assumed",
        ));
    }
    if structure.configuration_ambiguous {
        losses.push(EdrawingsLossCode::StructureConfigurationAmbiguous.note(
            "multiple configurations carried no unique visibility marker selecting the active \
             configuration; the first candidate was used",
        ));
    }
    if structure.configurations.len() > 1 {
        let inactive = structure.configurations.len() - 1;
        losses.push(
            EdrawingsLossCode::StructureConfigurationsReduced.note(format!(
            "{inactive} inactive saved configurations were named without duplicating their geometry"
        )),
        );
    }
    if structure.ignored_matrices > 0 {
        let names: Vec<String> = structure.ignored_matrix_segments.iter().cloned().collect();
        losses.push(EdrawingsLossCode::StructurePlacementIgnored.note(format!(
            "{} non-identity modelling matrices on unsupported or repeated segments were not \
             applied: {}",
            structure.ignored_matrices,
            lead(&names)
        )));
    }
    if structure.duplicate_body_count > 0 {
        let extra = if structure.duplicate_body_count > structure.duplicate_bodies.len() {
            structure.duplicate_body_count - structure.duplicate_bodies.len()
        } else {
            0
        };
        let suffix = if extra > 0 {
            format!("{} and {extra} more", structure.duplicate_bodies.join(", "))
        } else {
            lead(&structure.duplicate_bodies)
        };
        losses.push(EdrawingsLossCode::ModelObjectInvalid.note(format!(
            "{} library body definitions repeated an existing canonical path and were merged: \
             {suffix}",
            structure.duplicate_body_count
        )));
    }
    if structure.ignored_includes > 0 {
        losses.push(EdrawingsLossCode::ModelObjectInvalid.note(format!(
            "{} include records lie outside node and part segments and were not applied",
            structure.ignored_includes
        )));
    }
    if structure.assumed_option_encodings > 0 {
        losses.push(EdrawingsLossCode::PropertyEncodingAssumed.note(format!(
            "{} narrow user option strings contain non-ASCII bytes without a stated code page; \
             Latin-1 decoding was assumed",
            structure.assumed_option_encodings
        )));
    }
}

/// Emits the [`DesignScope`], all [`DesignConfiguration`] records, and (for
/// assemblies) one [`ArrangementKind::Display`] per saved display state of the
/// active configuration.
fn emit_design(
    structure: &Structure,
    root_def_id: &ProductDefinitionId,
    matcher: Option<&NodeMatcher<'_>>,
    emitted_occurrences: Option<&HashMap<usize, OccurrenceId>>,
    ir: &mut CadIr,
    claimed: &mut ClaimedSide,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let has_configs = !structure.configurations.is_empty();
    let emit_arrangements = emitted_occurrences.is_some() && !structure.states.is_empty();
    if !has_configs && !emit_arrangements {
        if emitted_occurrences.is_none() && !structure.states.is_empty() {
            let names: Vec<String> = structure
                .states
                .iter()
                .map(|s| s.name.clone().unwrap_or_else(|| s.segment.clone()))
                .collect();
            losses.push(
                EdrawingsLossCode::StructureDisplayStatesDropped.note(format!(
                    "{} display states could not be attached to a single-part model without \
                 occurrences: {}",
                    names.len(),
                    lead(&names)
                )),
            );
        }
        return Ok(());
    }

    let mut active_config_id: Option<ConfigurationId> = None;
    for (position, config) in structure.configurations.iter().enumerate() {
        let id = crate::ids::configuration(&config.key);
        if config.active {
            active_config_id = Some(id.clone());
        }
        let name = config.name.clone().and_then(NonBlankString::new);
        if name.is_some() {
            if let Some(slot) = config.name_slot {
                claimed.texts.insert(slot);
            }
        }
        ir.design.configurations.push(DesignConfiguration {
            id,
            scope: root_def_id.clone(),
            name,
            position: u32::try_from(position).ok(),
            parent: None,
            comment: None,
            overrides: Overrides::default(),
            active_arrangements: BTreeSet::new(),
            materials: Vec::new(),
            unstated: None,
            native_ref: None,
        });
    }
    if structure.duplicate_config_keys > 0 {
        losses.push(EdrawingsLossCode::ModelObjectInvalid.note(format!(
            "{} repeated configuration segment names were disambiguated",
            structure.duplicate_config_keys
        )));
    }

    let mut active_arrangements = BTreeSet::new();
    let mut untransferred_states: Vec<String> = Vec::new();
    let mut dup_state_keys = 0_usize;
    let mut unmatched_components = 0_usize;
    let mut ambiguous_components = 0_usize;
    let mut unemitted_components = 0_usize;
    if let (Some(matcher), Some(emitted)) = (matcher, emitted_occurrences) {
        let mut by_state: HashMap<usize, Vec<&Component>> = HashMap::new();
        for component in &structure.components {
            by_state.entry(component.state).or_default().push(component);
        }
        for (state_idx, state) in structure.states.iter().enumerate() {
            let mut overrides = Overrides::default();
            if let Some(components) = by_state.get(&state_idx) {
                for component in components {
                    let node_index = match matcher.resolve(&component.path) {
                        NodeMatch::Unique(idx) => idx,
                        NodeMatch::Ambiguous => {
                            ambiguous_components += 1;
                            continue;
                        }
                        NodeMatch::None => {
                            unmatched_components += 1;
                            continue;
                        }
                    };
                    let Some(occ_id) = emitted.get(&node_index) else {
                        unemitted_components += 1;
                        continue;
                    };
                    overrides
                        .occurrences
                        .entry(occ_id.clone())
                        .or_insert_with(|| OccurrenceOverride {
                            visible: Some(component.visible),
                            ..OccurrenceOverride::default()
                        });
                }
            }
            if state.key != state.segment {
                dup_state_keys += 1;
            }
            let arrangement_id = crate::ids::arrangement(&state.key)?;
            if structure.current_state_idx == Some(state_idx) {
                active_arrangements.insert(arrangement_id.clone());
            }
            let label = state.name.clone().unwrap_or_else(|| state.segment.clone());
            if state.name.is_some() {
                if let Some(slot) = state.name_slot {
                    claimed.texts.insert(slot);
                }
            }
            if state.has_untransferred_props {
                untransferred_states.push(label.clone());
            }
            ir.design.arrangements.push(Arrangement {
                id: arrangement_id,
                scope: root_def_id.clone(),
                name: NonBlankString::new(label),
                kind: Some(ArrangementKind::Display),
                configuration: active_config_id.clone(),
                overrides,
                appearances: Vec::new(),
                moves: Vec::new(),
                nested: Vec::new(),
                unstated: None,
                native_ref: None,
            });
        }
    }

    // Attach active display arrangements to the active configuration when one
    // exists so they are never forced into inactive configurations in the same
    // scope.
    let scope_active_arrangements = if let Some(active_id) = active_config_id.as_ref() {
        if let Some(config) = ir
            .design
            .configurations
            .iter_mut()
            .find(|c| &c.id == active_id)
        {
            config.active_arrangements = active_arrangements;
        }
        BTreeSet::new()
    } else {
        active_arrangements
    };
    let spanned = ir.spanned_definitions(root_def_id);
    let unproduced: BTreeSet<BodyId> = ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| spanned.contains(definition.id.as_str()))
        .flat_map(|definition| definition.bodies.iter().cloned())
        .collect();
    ir.design.scopes.push(DesignScope {
        definition: root_def_id.clone(),
        roots: Vec::new(),
        active_configuration: active_config_id,
        active_arrangements: scope_active_arrangements,
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced,
        unstated: None,
    });

    if dup_state_keys > 0 {
        losses.push(EdrawingsLossCode::ModelObjectInvalid.note(format!(
            "{dup_state_keys} repeated display-state segment names were disambiguated"
        )));
    }
    let inactive_states: usize = structure
        .configurations
        .iter()
        .filter(|c| !c.active)
        .map(|c| c.display_states)
        .sum();
    if !untransferred_states.is_empty()
        || inactive_states > 0
        || unmatched_components > 0
        || ambiguous_components > 0
        || unemitted_components > 0
    {
        let mut parts = Vec::new();
        if !untransferred_states.is_empty() {
            parts.push(format!(
                "{} display states carry non-visibility fields that were not transferred: {}",
                untransferred_states.len(),
                lead(&untransferred_states)
            ));
        }
        if inactive_states > 0 {
            parts.push(format!(
                "{inactive_states} display states of inactive configurations were not transferred"
            ));
        }
        if unmatched_components > 0 {
            parts.push(format!(
                "{unmatched_components} display-state component entries matched no node"
            ));
        }
        if ambiguous_components > 0 {
            parts.push(format!(
                "{ambiguous_components} display-state component entries matched more than one node"
            ));
        }
        if unemitted_components > 0 {
            parts.push(format!(
                "{unemitted_components} display-state component entries targeted nodes without an emitted occurrence"
            ));
        }
        losses.push(EdrawingsLossCode::StructureDisplayStatesDropped.note(parts.join("; ")));
    }
    Ok(())
}

/// Inputs to [`emit`].
pub(super) struct EmitInputs<'a, 't> {
    pub(super) tree: &'t SegmentTree<'a>,
    pub(super) structure: &'t Structure,
    pub(super) materials_xml: Option<View<'a>>,
}

/// Emits `structure` into `ir`, and gives up into `given_up` the object
/// records and the tree nodes it does not transfer. Returns whether any body
/// or drawing was built.
pub(super) fn emit(
    ctx: &DecodeContext<'_>,
    inputs: &EmitInputs<'_, '_>,
    ir: &mut CadIr,
    claimed: &mut ClaimedSide,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<bool, CodecError> {
    let EmitInputs {
        tree,
        structure,
        materials_xml,
    } = *inputs;
    let unit_scale = structure.unit_scale;
    let unit_system = structure.unit_symbol.map(|length| UnitSystem {
        length,
        angle: None,
        mass: None,
        time: None,
    });
    let instances: Vec<usize> = (0..structure.nodes.len())
        .filter(|&i| structure.nodes.get(i).is_some_and(|n| n.is_instance))
        .collect();
    let single = instances.len() == 1 && structure.nodes.len() == 1;
    let sets = body_sets(structure, &instances);

    // The library bodies in order of first use, each built for the first set
    // that lists it; every later set that lists it gets a copy of its own.
    let mut order: Vec<usize> = Vec::new();
    let mut position: HashMap<usize, usize> = HashMap::new();
    let mut builds: Vec<(usize, String)> = Vec::new();
    let mut build_of: HashMap<(usize, usize), usize> = HashMap::new();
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
    let mut first_instances = HashMap::new();
    for &node in &instances {
        if let Some(&set) = sets.of_instance.get(&node) {
            first_instances.entry(set).or_insert(node);
        }
    }
    let first_instance_of_set = |set: usize| first_instances.get(&set).copied();
    let single_node = single
        .then(|| sets.of_instance.keys().next().copied())
        .flatten();

    // Bodies.
    let matcher = NodeMatcher::new(structure);
    let mut appearance =
        AppearanceContext::new(ctx, tree, structure, &matcher, materials_xml, ir, losses)?;
    let mut built: Vec<Option<Built>> = Vec::new();
    let mut totals = Totals::default();
    let mut shell_failures: Vec<String> = Vec::new();
    let mut shell_failure_count = 0_usize;
    let mut dropped_normal_shells = 0_usize;
    let mut dropped_normal_bodies: Vec<String> = Vec::new();
    let mut dropped_normal_reasons: BTreeSet<&'static str> = BTreeSet::new();
    let mut uncoloured_mesh_bodies = 0_usize;
    let mut reduced_sub_faces = 0_usize;
    let mut reduced_sub_bodies = 0_usize;
    let mut tess_drops = TessellationDrops::default();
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
            _ => structure.paths.body_name(library.path_id).to_owned(),
        };
        let prev_assets = ir.model.assets.len();
        let prepared: PreparedBody = appearance.prepare_body(
            ctx,
            structure,
            (*body_index, single_node),
            ir,
            claimed,
            &mut admitted,
        )?;
        let mut mesh = MeshData::default();
        let mut tri_groups: Vec<u32> = Vec::new();
        let mut tri_colours: Option<Vec<Color>> = prepared.has_diff_colours.then(Vec::new);
        let mut uvs: Vec<FinitePoint2> = Vec::new();
        let mut tri_textures: Vec<Option<AssetId>> = Vec::new();
        let mut any_uv = false;
        let mut missing_uv_shells = 0_usize;
        let mut failed_sub_slots = 0_usize;
        let mut failed_shell: Option<UnknownId> = None;
        let mut names_absent_object = false;
        for &slot in &library.slots {
            let group_id = prepared.slot_groups.get(&slot).copied().unwrap_or(0);
            let pos_start = mesh.positions.len();
            let tri_start = mesh.triangles.len();
            match append_shell_with_attrs(
                tree,
                slot,
                world.as_ref(),
                unit_scale,
                (MAX_POSITIONS, MAX_TRIANGLES),
                &mut mesh,
            ) {
                Ok(attributes) => {
                    let added_tris = mesh.triangles.len() - tri_start;
                    if prepared.has_diff_groups {
                        tri_groups.extend(std::iter::repeat_n(group_id, added_tris));
                    }
                    if let Some(colours_out) = tri_colours.as_mut() {
                        let group_colour = prepared
                            .group_apps
                            .get(usize::try_from(group_id).unwrap_or(0))
                            .and_then(|app| app.base_color)
                            .or(prepared.body_app.base_color);
                        if let Some(colour) = group_colour {
                            colours_out.extend(std::iter::repeat_n(colour, added_tris));
                        } else {
                            tri_colours = None;
                        }
                    }
                    if prepared.has_textures {
                        let added_pos = mesh.positions.len() - pos_start;
                        let shell_uvs = parse_shell_uvs(
                            attributes,
                            u32::try_from(added_pos).unwrap_or(0),
                            tree.grammar.version(),
                        );
                        let mut shell_missing_uv = shell_uvs.is_none();
                        if shell_uvs.is_some() {
                            any_uv = true;
                        }
                        for vi in 0..added_pos {
                            let uv = match shell_uvs
                                .as_ref()
                                .and_then(|v| v.get(vi).copied())
                                .and_then(|[u, v]| FinitePoint2::new(Point2 { u, v }))
                            {
                                Some(uv) => uv,
                                None => {
                                    shell_missing_uv = true;
                                    FinitePoint2::ZERO
                                }
                            };
                            uvs.push(uv);
                        }
                        if shell_missing_uv {
                            missing_uv_shells += 1;
                        }
                        let tex_id = prepared
                            .group_textures
                            .get(usize::try_from(group_id).unwrap_or(0))
                            .cloned()
                            .flatten();
                        tri_textures.extend(std::iter::repeat_n(tex_id, added_tris));
                    }
                }
                Err(error) => {
                    if group_id != 0 {
                        failed_sub_slots += 1;
                    }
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
                            shell_failures
                                .push(format!("object {slot} of {name}: {}", error.text()));
                        }
                    }
                    if failed_shell.is_none() {
                        failed_shell = part;
                    }
                }
            }
        }
        if failed_sub_slots > 0 {
            reduced_sub_bodies += 1;
            reduced_sub_faces += failed_sub_slots;
        }
        if mesh.dropped_normal_shells > 0 {
            dropped_normal_shells += mesh.dropped_normal_shells;
            dropped_normal_bodies.push(name.clone());
            if let Some(error) = mesh.dropped_normals_error {
                dropped_normal_reasons.insert(error.text());
            }
        }
        ctx.retain_bytes(
            u64_from_index(mesh.positions.len()) * (POSITION_BYTES + NORMAL_BYTES)
                + u64_from_index(mesh.triangles.len()) * TRIANGLE_BYTES,
            RETAIN_MESH,
        )?;
        let face_start = ir.geometry.faces.len();
        let input = MeshInput {
            scope,
            name: Some(&name),
            color: prepared.body_app.base_color,
            positions: &mesh.positions,
            triangles: &mesh.triangles,
            groups: prepared.has_diff_groups.then_some(tri_groups.as_slice()),
        };
        match add_mesh_body(ir, &input, options) {
            Ok(summary) => {
                totals.bodies += 1;
                totals.faces += summary.faces;
                totals.triangles += summary.triangles;
                totals.dropped += summary.dropped_degenerate_triangles;
                totals.deduped_double_sided += summary.deduped_double_sided_triangles;
                totals.collapsed_faces += summary.collapsed_faces;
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
                if prepared.has_diff_colours && tri_colours.is_none() {
                    uncoloured_mesh_bodies += 1;
                }
                if prepared.has_textures {
                    if any_uv && missing_uv_shells > 0 {
                        appearance.record_texture_note(
                            "shells of textured bodies had no readable texture coordinates and received (0, 0)",
                            missing_uv_shells,
                        );
                    } else if !any_uv {
                        appearance.record_texture_note(
                            "textured bodies had no readable texture coordinates and mesh textures were omitted",
                            1,
                        );
                    }
                }
                appearance.bind_body_and_faces(
                    ctx,
                    &summary.body,
                    &prepared,
                    (face_start, &summary.face_groups),
                    ir,
                    &mut admitted,
                )?;
                let extras = MeshExtras {
                    tri_colours,
                    uvs: (prepared.has_textures && any_uv).then_some(uvs),
                    tri_textures,
                };
                if let Some(tessellation) =
                    build_tessellation(scope, &summary.body, &mesh, extras, &mut tess_drops)
                {
                    ir.model.tessellations.push(tessellation);
                }
                built.push(Some(Built { id: summary.body }));
            }
            Err(error) => {
                appearance.rollback_assets_since(prev_assets, ir, &mut admitted);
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

    if tess_drops.mesh > 0 {
        losses.push(EdrawingsLossCode::ModelShellInvalid.note(format!(
            "{} display meshes could not be constructed",
            tess_drops.mesh
        )));
    }
    if tess_drops.normals > 0 {
        losses.push(EdrawingsLossCode::ModelShellInvalid.note(format!(
            "{} display meshes dropped vertex normals because a referenced normal was non-finite",
            tess_drops.normals
        )));
    }
    if reduced_sub_faces > 0 {
        losses.push(EdrawingsLossCode::AppearanceFaceColourReduced.note(format!(
            "{reduced_sub_faces} face group appearances in {reduced_sub_bodies} bodies could not be transferred because their \
             shell failed to decode"
        )));
    }
    if uncoloured_mesh_bodies > 0 {
        losses.push(EdrawingsLossCode::AppearanceFaceColourReduced.note(format!(
            "{uncoloured_mesh_bodies} bodies mix coloured sub-segments with uncoloured triangles; differing colours stay on B-rep faces and per-triangle display-mesh colours were omitted"
        )));
    }
    if tess_drops.colours > 0 {
        losses.push(EdrawingsLossCode::AppearanceFaceColourReduced.note(format!(
            "{} display meshes dropped per-triangle colours because their length did not match the triangles",
            tess_drops.colours
        )));
    }
    if tess_drops.uvs > 0 {
        appearance.record_texture_note(
            "display meshes dropped texture coordinates because their length did not match the vertices",
            tess_drops.uvs,
        );
    }
    if tess_drops.tex_assignments > 0 {
        appearance.record_texture_note(
            "display meshes dropped texture assignments because their length did not match the triangles",
            tess_drops.tex_assignments,
        );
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
        if super::drawings::emit(ctx, tree, structure, ir, claimed, &mut admitted, losses)? {
            let root_id = crate::ids::definition(0);
            let source_name = structure
                .document_slot
                .and_then(|slot| tree.text(slot).map(|text| (slot, text.trim())))
                .filter(|(_, text)| !text.is_empty())
                .map(|(slot, text)| {
                    claimed.texts.insert(slot);
                    text.to_owned()
                });
            ir.model.product_definitions.push(ProductDefinition {
                id: root_id.clone(),
                kind: Some(ProductDefinitionKind::Group),
                source_name,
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
    structure_losses(structure, losses);

    // Definitions: one part per body set with at least one built body.
    let mut part_definition: HashMap<usize, usize> = HashMap::new();
    let mut root_def_id: Option<ProductDefinitionId> = None;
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
        let (label, label_slot) = match first_instance_of_set(set_index) {
            Some(node) => {
                let (name, slot) = display_name_with_slot(tree, structure, node);
                (Some(name), slot)
            }
            None => (None, None),
        };
        if let Some(slot) = label_slot {
            claimed.texts.insert(slot);
        }
        let only = match set.as_slice() {
            [body] => structure.bodies.get(*body),
            _ => None,
        };
        let (source_name, label) = match (single, only) {
            (true, _) => (label, None),
            (false, Some(library)) => (
                Some(structure.paths.body_name(library.path_id).to_owned()),
                label,
            ),
            (false, None) => (None, label),
        };
        let index = ir.model.product_definitions.len();
        let id = crate::ids::definition(index);
        let mut definition = if single {
            root_def_id = Some(id.clone());
            ProductDefinition::root(id, ExternalDocument::default())
        } else {
            ProductDefinition::new(id, Storage::Embedded)
        };
        definition.kind = Some(ProductDefinitionKind::Part);
        definition.source_name = source_name;
        definition.label = label;
        definition.bodies = bodies;
        if single {
            definition.units.clone_from(&unit_system);
        }
        ir.model.product_definitions.push(definition);
        part_definition.insert(set_index, index);
    }
    if single {
        if let Some(root_id) = root_def_id.as_ref() {
            emit_design(structure, root_id, None, None, ir, claimed, losses)?;
        }
        appearance.finish(
            ctx,
            FinishInputs {
                structure,
                matcher: &matcher,
                occurrences: &[],
                single_node,
                root_definition: root_def_id.as_ref(),
            },
            ir,
            claimed,
            &mut admitted,
            losses,
        )?;
        // discarded-value: bodies were already emitted; return value only suppresses model.no-geometry.
        let _ = super::drawings::emit(ctx, tree, structure, ir, claimed, &mut admitted, losses)?;
        return finish(ctx, ir, &mut admitted);
    }

    // The assembly root and sub-assemblies.
    let root_definition = ir.model.product_definitions.len();
    let root_id = crate::ids::definition(root_definition);
    let document = structure
        .document_slot
        .and_then(|slot| tree.text(slot).map(|text| (slot, text.trim())))
        .filter(|(_, text)| !text.is_empty())
        .map(|(slot, text)| {
            claimed.texts.insert(slot);
            text.to_owned()
        })
        .or_else(|| {
            structure
                .document_index_name
                .clone()
                .filter(|name| !name.is_empty())
        });
    ir.model.product_definitions.push(ProductDefinition {
        id: root_id.clone(),
        kind: Some(ProductDefinitionKind::Group),
        source_name: document,
        label: None,
        bodies: Vec::new(),
        units: unit_system,
        ..ProductDefinition::root(root_id.clone(), ExternalDocument::default())
    });
    let has_children: HashSet<usize> = structure.nodes.iter().filter_map(|n| n.parent).collect();
    let instance_parents: Vec<String> = structure
        .nodes
        .iter()
        .enumerate()
        .filter(|(index, node)| node.is_instance && has_children.contains(index))
        .map(|(index, _)| display_name(tree, structure, index))
        .collect();
    if !instance_parents.is_empty() {
        losses.push(EdrawingsLossCode::StructurePlacementIgnored.note(format!(
            "{} placed instances also hold child nodes; the children keep their own placement: {}",
            instance_parents.len(),
            lead(&instance_parents)
        )));
    }
    let mut assembly_definition: HashMap<usize, usize> = HashMap::new();
    for (index, node) in structure.nodes.iter().enumerate() {
        if node.is_instance {
            continue;
        }
        let definition = ir.model.product_definitions.len();
        let (name, slot) = display_name_with_slot(tree, structure, index);
        if let Some(slot) = slot {
            claimed.texts.insert(slot);
        }
        ir.model.product_definitions.push(ProductDefinition {
            id: crate::ids::definition(definition),
            kind: Some(ProductDefinitionKind::Group),
            source_name: Some(name),
            label: None,
            bodies: Vec::new(),
            ..ProductDefinition::new(crate::ids::definition(definition), Storage::Embedded)
        });
        assembly_definition.insert(index, definition);
    }

    let listed = listings(structure, &matcher);
    let mut invalid_placements = Vec::new();
    let mut inferred_visibility = Vec::new();
    let mut dropped_occurrences = Vec::new();
    let mut emitted_occurrences: HashMap<usize, OccurrenceId> =
        HashMap::with_capacity(structure.nodes.len());
    let mut emitted_occurrence_list: Vec<EmittedOccurrence> =
        Vec::with_capacity(structure.nodes.len());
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
        let transform = placement(node.matrix.as_ref(), unit_scale).unwrap_or_else(|| {
            invalid_placements.push(display_name(tree, structure, index));
            Transform::identity()
        });
        let (name, slot) = display_name_with_slot(tree, structure, index);
        if let Some(slot) = slot {
            claimed.texts.insert(slot);
        }
        let occ_id = crate::ids::occurrence(index);
        let mut occurrence = Occurrence::new(
            occ_id.clone(),
            crate::ids::definition(definition),
            Some(transform),
        );
        occurrence.name = Some(name.clone());
        let (visible, inferred) = visibility(structure, &listed, index);
        occurrence.visible = visible;
        if inferred {
            inferred_visibility.push(name);
        }
        emitted_occurrence_list.push(EmittedOccurrence {
            node_index: index,
            occurrence_id: occ_id.clone(),
            parent_node: node.parent,
        });
        ir.model.product_definitions[owner]
            .occurrences
            .push(occurrence.id.clone());
        ir.model.occurrences.push(occurrence);
        emitted_occurrences.insert(index, occ_id);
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
    emit_design(
        structure,
        &root_id,
        Some(&matcher),
        Some(&emitted_occurrences),
        ir,
        claimed,
        losses,
    )?;
    if !inferred_visibility.is_empty() {
        losses.push(EdrawingsLossCode::StructureVisibilityInferred.note(format!(
            "{} occurrences take their visibility from defaultvisibility=off or from a listed \
             ancestor, or keep their own listing against a listed ancestor with the other value, \
             a reading that the format does not settle: {}",
            inferred_visibility.len(),
            lead(&inferred_visibility)
        )));
    }
    appearance.finish(
        ctx,
        FinishInputs {
            structure,
            matcher: &matcher,
            occurrences: &emitted_occurrence_list,
            single_node: None,
            root_definition: Some(&root_id),
        },
        ir,
        claimed,
        &mut admitted,
        losses,
    )?;
    // discarded-value: bodies were already emitted; return value only suppresses model.no-geometry.
    let _ = super::drawings::emit(ctx, tree, structure, ir, claimed, &mut admitted, losses)?;
    finish(ctx, ir, &mut admitted)
}

fn finish(ctx: &DecodeContext<'_>, ir: &mut CadIr, admitted: &mut u64) -> Result<bool, CodecError> {
    ctx.admit_entities(u64_from_index(ir.entity_count()), admitted, ADMIT_ENTITIES)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use cadmpeg_ir::appearance::AppearanceTarget;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    use crate::loss::EdrawingsLossCode;
    use crate::test_support::hsf::{box_shells, Item, Stream};
    use crate::test_support::part_package;
    use crate::EdrawingsCodec;

    #[test]
    fn an_occurrence_with_a_rounded_rotation_is_rigid_and_a_mirrored_one_stays_as_stored() {
        let (sine, cosine) = std::f64::consts::FRAC_PI_6.sin_cos();
        let [sine, cosine] = [sine as f32, cosine as f32];
        let turned = [
            cosine, sine, 0.0, -sine, cosine, 0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 3.0,
        ];
        let stored = super::column_transform(&turned, 10.0).unwrap();
        assert!(!stored.is_proper_rigid());
        let placed = super::placement(Some(&turned), 10.0).unwrap();
        assert!(placed.is_proper_rigid());
        assert!(placed.agrees_with(stored, 0.0, 1.0e-6));

        let mut mirrored = turned;
        mirrored[8] = -1.0;
        assert_eq!(
            super::placement(Some(&mirrored), 10.0),
            super::column_transform(&mirrored, 10.0)
        );
    }

    fn decode(
        bytes: &[u8],
    ) -> (
        cadmpeg_ir::document::CadIr,
        Vec<cadmpeg_ir::report::loss::LossNote>,
    ) {
        let decoded = EdrawingsCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode succeeds");
        (decoded.ir().clone(), decoded.report().losses.clone())
    }

    fn emit_textured_part(
        shell_uv_mask: &[bool],
    ) -> (
        cadmpeg_ir::document::CadIr,
        Vec<cadmpeg_ir::report::loss::LossNote>,
    ) {
        let jpg: &[u8] = &[
            0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00, 0x01, 0x01, 0x00,
            0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0xff, 0xd9,
        ];
        let uv_tail = {
            let mut t = vec![27, 2];
            for f in [0.0_f32, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0] {
                t.extend_from_slice(&f.to_le_bytes());
            }
            t
        };
        let mut s = Stream::new();
        s.header(0).camera("default");
        s.open("config0")
            .open("sheet0")
            .open("view0")
            .open("3dmodel")
            .open("includes");
        s.open("instance0").open("part");
        s.open("/include library/shared/body0");
        s.raw(&[
            b'V', 0x40, 0x00, b't', 3, b't', b'e', b'x', 3, b't', b'e', b'x', 0x01, 0xc0, 0x02,
            0x00, 0x01, 0x01,
        ]);
        s.raw(b"i");
        s.raw(&[0; 12]);
        s.raw(&163_u32.to_le_bytes());
        s.raw(&[3, b't', b'e', b'x', 2, 0, 0, 0, 2, 0, 0, 0, 2]);
        s.raw(&u32::try_from(jpg.len()).unwrap().to_le_bytes());
        s.raw(jpg);
        s.raw(&[0x00, 0xff]);
        s.material("diffuse texture=(tex)");
        for _ in 0..6 {
            s.shell_placeholder().slot();
        }
        s.close();
        s.include("/include library/shared/body0");
        s.close().close().close().close().close().close();
        s.separator();
        for (idx, item) in box_shells([0.01, 0.01, 0.01]).into_iter().enumerate() {
            let Item::Shell { points, strips } = item else {
                continue;
            };
            let tail = if shell_uv_mask.get(idx).copied().unwrap_or(false) {
                uv_tail.as_slice()
            } else {
                &[]
            };
            s.shell_with_tail(u32::try_from(idx).unwrap(), &points, &strips, tail);
        }
        s.separator().trailer_and_end();
        decode(&part_package(&s.into_bytes()))
    }

    #[test]
    fn textured_body_reports_partial_and_missing_shell_uvs() {
        let (_, partial_losses) = emit_textured_part(&[true, false, false, false, false, false]);
        assert!(partial_losses
            .iter()
            .any(|l| l.code == EdrawingsLossCode::AppearanceTextureReduced.kind()));
        let (ir, none_losses) = emit_textured_part(&[false; 6]);
        assert!(ir.model.tessellations[0].texture_coordinates().is_empty());
        assert!(none_losses
            .iter()
            .any(|l| l.code == EdrawingsLossCode::AppearanceTextureReduced.kind()));
    }

    #[test]
    fn unreferenced_nan_vertex_keeps_display_tessellation() {
        let mut s = Stream::new();
        s.header(0).camera("default");
        s.open("config0")
            .open("sheet0")
            .open("view0")
            .open("3dmodel")
            .open("includes");
        s.open("instance0").open("part");
        s.open("/include library/shared/body0");
        for _ in 0..6 {
            s.shell_placeholder().slot();
        }
        s.close();
        s.include("/include library/shared/body0");
        s.close().close().close().close().close().close();
        s.separator();
        for (idx, item) in box_shells([0.01, 0.01, 0.01]).into_iter().enumerate() {
            let Item::Shell { mut points, strips } = item else {
                continue;
            };
            if idx == 0 {
                points.push([f32::NAN, 0.0, 0.0]);
            }
            s.shell(u32::try_from(idx).unwrap(), &points, &strips);
        }
        s.separator().trailer_and_end();

        let (ir, _) = decode(&part_package(&s.into_bytes()));
        assert_eq!(ir.geometry.bodies.len(), 1);
        assert_eq!(ir.model.tessellations.len(), 1);
    }

    #[test]
    fn uncoloured_body_with_coloured_sub_omits_invented_grey_mesh_colours() {
        let mut s = Stream::new();
        s.header(0).camera("default");
        s.open("config0")
            .open("sheet0")
            .open("view0")
            .open("3dmodel")
            .open("includes");
        s.open("instance0").open("part");
        s.open("/include library/shared/body0");
        s.open("body0sub0").colour([255, 0, 0]);
        for _ in 0..3 {
            s.shell_placeholder().slot();
        }
        s.close();
        s.open("body0sub1");
        for _ in 0..3 {
            s.shell_placeholder().slot();
        }
        s.close().close();
        s.include("/include library/shared/body0");
        s.close().close().close().close().close().close();
        s.separator();
        for (idx, item) in box_shells([0.01, 0.01, 0.01]).into_iter().enumerate() {
            let Item::Shell { points, strips } = item else {
                continue;
            };
            s.shell(u32::try_from(idx).unwrap(), &points, &strips);
        }
        s.separator().trailer_and_end();

        let (ir, losses) = decode(&part_package(&s.into_bytes()));
        assert_eq!(ir.model.tessellations.len(), 1);
        assert!(ir.model.tessellations[0].colors().is_none());
        assert!(ir
            .model
            .appearance_bindings
            .iter()
            .any(|b| matches!(b.target.entity, AppearanceTarget::Face(_))));
        assert!(losses
            .iter()
            .any(|l| l.code == EdrawingsLossCode::AppearanceFaceColourReduced.kind()));
    }

    #[test]
    fn emit_design_counts_unmatched_display_state_components() {
        let mut s = Stream::new();
        s.header(0).camera("default");
        s.open("config0");
        s.open("displaystates");
        s.user_option("current=disp0");
        s.open("disp0");
        s.open("comp0")
            .user_option("path=missing_sub/missing_part,vis=off")
            .close();
        s.close().close();
        s.open("sheet0")
            .open("view0")
            .open("3dmodel")
            .open("includes");
        s.open("assempart0").open("part");
        s.open("/include library/shared/body0");
        for _ in 0..6 {
            s.shell_placeholder().slot();
        }
        s.close();
        s.include("/include library/shared/body0");
        s.close().close();
        s.open("assempart1").open("part");
        s.include("/include library/shared/body0");
        s.close().close();
        s.close().close().close().close().close();
        s.separator();
        for (idx, item) in box_shells([0.01, 0.01, 0.01]).into_iter().enumerate() {
            let Item::Shell { points, strips } = item else {
                continue;
            };
            s.shell(u32::try_from(idx).unwrap(), &points, &strips);
        }
        s.separator().trailer_and_end();

        let (_, losses) = decode(&part_package(&s.into_bytes()));
        assert!(losses
            .iter()
            .any(|l| l.code == EdrawingsLossCode::StructureDisplayStatesDropped.kind()));
    }

    #[test]
    fn ambiguous_full_path_does_not_fall_back_to_shorter_suffix() {
        let mut s = Stream::new();
        s.header(0).camera("default");
        s.open("config0");
        s.open("displaystates");
        s.user_option("current=disp0");
        s.open("disp0");
        s.open("comp0")
            .user_option("path=subassem0/assempart0,vis=off")
            .close();
        s.close().close();
        s.open("sheet0")
            .open("view0")
            .open("3dmodel")
            .open("includes");
        s.open("subassem0");
        s.open("assempart0").open("part");
        s.open("/include library/shared/body0");
        for _ in 0..6 {
            s.shell_placeholder().slot();
        }
        s.close();
        s.include("/include library/shared/body0");
        s.close().close();
        s.open("assempart0").open("part");
        s.include("/include library/shared/body0");
        s.close().close();
        s.close();
        // Top-level unique node sharing the leaf name "assempart0".
        s.open("assempart0").open("part");
        s.include("/include library/shared/body0");
        s.close().close();
        s.close().close().close().close().close();
        s.separator();
        for (idx, item) in box_shells([0.01, 0.01, 0.01]).into_iter().enumerate() {
            let Item::Shell { points, strips } = item else {
                continue;
            };
            s.shell(u32::try_from(idx).unwrap(), &points, &strips);
        }
        s.separator().trailer_and_end();

        let (ir, losses) = decode(&part_package(&s.into_bytes()));
        let top_part = ir
            .model
            .occurrences
            .iter()
            .find(|o| o.name.as_deref() == Some("assempart0") && o.visible == Some(false));
        assert!(
            top_part.is_none(),
            "ambiguous sub/assempart0 wrongly matched top-level assempart0"
        );
        assert!(losses.iter().any(|l| {
            l.code == EdrawingsLossCode::StructureDisplayStatesDropped.kind()
                && l.message.contains("more than one node")
        }));
    }

    #[test]
    fn build_tessellation_drops_only_bad_extras() {
        use super::{body_id, build_tessellation, MeshData, MeshExtras, TessellationDrops};
        use cadmpeg_ir::assets::AssetId;
        use cadmpeg_ir::topology::Color;
        use cadmpeg_ir::units::FinitePoint2;

        let body = body_id("body0");
        let mesh = MeshData {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            triangles: vec![[0, 1, 2]],
            normals: None,
            dropped_normal_shells: 0,
            dropped_normals_error: None,
        };
        let asset = AssetId::compose(
            &cadmpeg_ir::identity_namespace!("edrawings", "model", "asset"),
            0,
        );

        let mut drops = TessellationDrops::default();
        let tess = build_tessellation(
            "body0",
            &body,
            &mesh,
            MeshExtras {
                tri_colours: Some(vec![Color::from_rgba8(255, 0, 0, 255); 2]),
                uvs: Some(vec![FinitePoint2::ZERO; 3]),
                tri_textures: vec![Some(asset.clone())],
            },
            &mut drops,
        )
        .expect("bad colours keep mesh and uvs");
        assert_eq!(drops.colours, 1);
        assert!(tess.colors().is_none());
        assert_eq!(tess.texture_coordinates().len(), 1);

        let mut drops = TessellationDrops::default();
        let tess = build_tessellation(
            "body0",
            &body,
            &mesh,
            MeshExtras {
                tri_colours: Some(vec![Color::from_rgba8(255, 0, 0, 255)]),
                uvs: Some(vec![FinitePoint2::ZERO; 2]),
                tri_textures: vec![Some(asset.clone())],
            },
            &mut drops,
        )
        .expect("bad uvs keep mesh and colours");
        assert_eq!(drops.uvs, 1);
        assert!(tess.colors().is_some());
        assert!(tess.texture_coordinates().is_empty());

        let mut drops = TessellationDrops::default();
        let tess = build_tessellation(
            "body0",
            &body,
            &mesh,
            MeshExtras {
                tri_colours: Some(vec![Color::from_rgba8(255, 0, 0, 255)]),
                uvs: Some(vec![FinitePoint2::ZERO; 3]),
                tri_textures: vec![Some(asset); 2],
            },
            &mut drops,
        )
        .expect("bad texture assignments keep mesh, colours, and uvs");
        assert_eq!(drops.tex_assignments, 1);
        assert!(tess.colors().is_some());
        assert_eq!(tess.texture_coordinates().len(), 1);
    }

    #[test]
    fn charges_coloured_assembly_entities_exactly_once() {
        use super::{emit, EmitInputs};
        use crate::dialect::Grammar;
        use crate::hsf::structure::Structure;
        use crate::hsf::tree::{ClaimedSide, SegmentTree};
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};
        use cadmpeg_core::CodecError;
        use cadmpeg_ir::document::CadIr;

        let mut s = Stream::new();
        s.header(3).camera("default");
        s.open("config0");
        s.open("displaystates");
        s.user_option("current=disp0");
        s.open("disp0");
        s.open("comp0")
            .user_option("path=assempart0,vis=on,color=0 0 1,transmission=0")
            .close();
        s.close();
        s.open("disp1");
        s.open("comp0")
            .user_option("path=assempart1,vis=on,color=1 0 0,transmission=0.5")
            .close();
        s.close().close();
        s.open("sheet0")
            .open("view0")
            .open("3dmodel")
            .open("includes");
        s.open("assempart0").user_option("name=PartA").open("part");
        s.open("/include library/shared/body0");
        s.colour([200, 200, 200]);
        s.open("body0sub0").colour([255, 0, 0]);
        for _ in 0..3 {
            s.shell_placeholder().slot();
        }
        s.close();
        s.open("body0sub1").colour([0, 255, 0]);
        for _ in 0..3 {
            s.shell_placeholder().slot();
        }
        s.close().close();
        s.include("/include library/shared/body0");
        s.close().close();
        s.open("assempart1").user_option("name=PartB").open("part");
        s.include("/include library/shared/body0");
        s.close().close();
        s.close().close().close().close().close();
        s.separator();
        for (idx, item) in box_shells([0.01, 0.01, 0.01]).into_iter().enumerate() {
            let Item::Shell { points, strips } = item else {
                continue;
            };
            s.shell(u32::try_from(idx).unwrap(), &points, &strips);
        }
        s.separator().trailer_and_end();
        let bytes = s.into_bytes();

        let run_with_limit = |limit: u64, do_emit: bool| -> Result<usize, CodecError> {
            let mut policy = DecodePolicy::default();
            policy.limits.max_entities = limit;
            let arena = DecodeArena::new();
            let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy)?;
            let tree =
                SegmentTree::collect(&ctx, View::over_retained(&bytes), Grammar::new(19, 10))?;
            assert!(tree.stop.is_none());
            let structure = Structure::from_tree_with_header(&ctx, &tree, None, None)?;
            if !do_emit {
                return Ok(0);
            }
            let mut ir = CadIr::empty();
            let mut claimed = ClaimedSide::default();
            let mut losses = Vec::new();
            let mut given_up = Vec::new();
            let transferred = emit(
                &ctx,
                &EmitInputs {
                    tree: &tree,
                    structure: &structure,
                    materials_xml: None,
                },
                &mut ir,
                &mut claimed,
                &mut losses,
                &mut given_up,
            )?;
            assert!(transferred);
            Ok(ir.entity_count())
        };

        let find_min_limit = |do_emit: bool| -> (u64, usize) {
            let mut lo = 0_u64;
            let mut hi = 4096_u64;
            let emitted = run_with_limit(hi, do_emit).expect("generous limit succeeds");
            while lo + 1 < hi {
                let mid = lo + (hi - lo) / 2;
                if run_with_limit(mid, do_emit).is_ok() {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            (hi, emitted)
        };

        let (pre_emit, _) = find_min_limit(false);
        let (exact, emitted) = find_min_limit(true);
        assert_eq!(
            exact,
            pre_emit + u64::try_from(emitted).unwrap(),
            "appearance and emit must share one entity total"
        );
        assert!(run_with_limit(exact, true).is_ok());
        assert!(matches!(
            run_with_limit(exact - 1, true),
            Err(CodecError::ResourceLimit(_))
        ));
    }
}
