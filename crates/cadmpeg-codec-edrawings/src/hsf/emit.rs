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
use super::structure::{Component, Structure};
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

/// Lookup table mapping display-state component paths to active-config nodes
/// without collapsing duplicate segment names across sub-assemblies.
struct NodeMatcher<'a> {
    structure: &'a Structure,
    by_includes_path_id: HashMap<u32, usize>,
    unique_segment: HashMap<&'a str, Option<usize>>,
}

impl<'a> NodeMatcher<'a> {
    fn new(structure: &'a Structure) -> Self {
        let mut by_includes_path_id: HashMap<u32, usize> =
            HashMap::with_capacity(structure.nodes.len());
        let mut unique_segment: HashMap<&'a str, Option<usize>> =
            HashMap::with_capacity(structure.nodes.len());
        for (index, node) in structure.nodes.iter().enumerate() {
            by_includes_path_id
                .entry(node.includes_path_id)
                .or_insert(index);
            unique_segment
                .entry(node.segment.as_str())
                .and_modify(|slot| *slot = None)
                .or_insert(Some(index));
        }
        Self {
            structure,
            by_includes_path_id,
            unique_segment,
        }
    }

    fn resolve(&self, raw_path: &str) -> Option<usize> {
        let norm = normalize_component_path(raw_path);
        if norm.is_empty() {
            return None;
        }
        if let Some(id) = self.structure.paths.resolve_path(norm) {
            if let Some(&index) = self.by_includes_path_id.get(&id) {
                return Some(index);
            }
        }
        let mut cursor = norm;
        while let Some((_, suffix)) = cursor.split_once('/') {
            if let Some(id) = self.structure.paths.resolve_path(suffix) {
                if let Some(&index) = self.by_includes_path_id.get(&id) {
                    return Some(index);
                }
            }
            cursor = suffix;
        }
        self.unique_segment.get(cursor).copied().flatten()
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
        if let Some(index) = matcher.resolve(&component.path) {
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

/// The occurrence transform of a stream matrix: the column-vector form, in
/// millimetres. `None` when a value is not finite.
fn placement(matrix: Option<&[f32; 12]>, unit_scale: f64) -> Option<Transform> {
    let Some(matrix) = matrix else {
        return Some(Transform::identity());
    };
    let [r0, r1, r2, r3, r4, r5, r6, r7, r8, tx, ty, tz] = matrix.map(f64::from);
    Transform::affine([
        [r0, r3, r6, tx * unit_scale],
        [r1, r4, r7, ty * unit_scale],
        [r2, r5, r8, tz * unit_scale],
    ])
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

/// Builds the single display [`Tessellation`] for `body`, preserving stored
/// vertex normals (`ShadedList`) when every shell supplies usable normals and
/// omitting shading normals (`List`) otherwise. Attaches per-triangle colours
/// and vertex UVs / texture assignments when present.
fn build_tessellation(
    scope: &str,
    body: &BodyId,
    mesh: &MeshData,
    extras: MeshExtras,
) -> Option<Tessellation> {
    if mesh.positions.is_empty() || mesh.triangles.is_empty() {
        return None;
    }
    let positions: Vec<FinitePoint3> = mesh
        .positions
        .iter()
        .map(|&[x, y, z]| FinitePoint3::new(Point3::new(x, y, z)))
        .collect::<Option<Vec<_>>>()?;
    let normals: Option<Vec<FiniteVector3>> = match mesh.normals.as_deref() {
        Some(stored) if stored.len() == mesh.positions.len() => stored
            .iter()
            .map(|&[x, y, z]| FiniteVector3::new(Vector3::new(x, y, z)))
            .collect::<Option<Vec<_>>>(),
        _ => None,
    };
    let lanes =
        TessellationMesh::from_checked_list_lanes(positions, mesh.triangles.clone(), normals)
            .ok()?;
    let mut tessellation =
        Tessellation::from_parts(crate::ids::tessellation(scope), lanes, Vec::new())
            .ok()?
            .with_of(Meshed::Body {
                body: body.clone(),
                faces: Vec::new(),
            });
    if let Some(values) = extras.tri_colours {
        tessellation = tessellation
            .with_colors(Some(MeshColors {
                addressing: ColorAddressing::Triangle,
                values,
            }))
            .ok()?;
    }
    if let Some(uv_values) = extras.uvs {
        let uv_set = TextureCoordinates {
            name: cadmpeg_core::nonblank_const!("uv"),
            addressing: TextureCoordinateAddressing::Vertex,
            values: uv_values,
        };
        tessellation = tessellation.with_texture_coordinates(vec![uv_set]).ok()?;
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
            tessellation = tessellation.with_texture_assignments(assignments).ok()?;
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
    if let Some(reason) = structure.cap_stop {
        losses.push(EdrawingsLossCode::ModelObjectInvalid.note(format!(
            "structural extraction stopped early because {reason}"
        )));
    }
}

fn unique_segment_key(used: &mut BTreeSet<String>, base: &str) -> (String, bool) {
    if used.insert(base.to_owned()) {
        return (base.to_owned(), false);
    }
    let mut suffix = 2_usize;
    loop {
        let candidate = format!("{base}-{suffix}");
        if used.insert(candidate.clone()) {
            return (candidate, true);
        }
        suffix += 1;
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
    let mut used_config_keys: BTreeSet<String> = BTreeSet::new();
    let mut dup_config_keys = 0_usize;
    for (position, config) in structure.configurations.iter().enumerate() {
        let (key, collided) = unique_segment_key(&mut used_config_keys, &config.segment);
        if collided {
            dup_config_keys += 1;
        }
        let id = crate::ids::configuration(&key);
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
    if dup_config_keys > 0 {
        losses.push(EdrawingsLossCode::ModelObjectInvalid.note(format!(
            "{dup_config_keys} repeated configuration segment names were disambiguated"
        )));
    }

    let mut active_arrangements = BTreeSet::new();
    let mut untransferred_states: Vec<String> = Vec::new();
    let mut dup_state_keys = 0_usize;
    if let (Some(matcher), Some(emitted)) = (matcher, emitted_occurrences) {
        let mut by_state: HashMap<usize, Vec<&Component>> = HashMap::new();
        for component in &structure.components {
            by_state.entry(component.state).or_default().push(component);
        }
        let mut used_state_keys: BTreeSet<String> = BTreeSet::new();
        for (state_idx, state) in structure.states.iter().enumerate() {
            let mut overrides = Overrides::default();
            if let Some(components) = by_state.get(&state_idx) {
                for component in components {
                    let Some(node_index) = matcher.resolve(&component.path) else {
                        continue;
                    };
                    let Some(occ_id) = emitted.get(&node_index) else {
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
            let (state_key, collided) = unique_segment_key(&mut used_state_keys, &state.segment);
            if collided {
                dup_state_keys += 1;
            }
            let arrangement_id = crate::ids::arrangement(&state_key)?;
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
    if !untransferred_states.is_empty() || inactive_states > 0 {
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
    let mut appearance = AppearanceContext::new(ctx, tree, structure, materials_xml, ir, losses)?;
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
    let single_part = single && lone_set;
    let world = single_node
        .and_then(|node| structure.nodes.get(node))
        .and_then(|n| n.matrix);
    let fallback_colour = Color::from_rgba8(200, 200, 200, u8::MAX);
    for (body_index, scope) in &builds {
        let Some(library) = structure.bodies.get(*body_index) else {
            built.push(None);
            continue;
        };
        let name = match single_node {
            Some(node) if lone_set => display_name(tree, structure, node),
            _ => structure.paths.body_name(library.path_id).to_owned(),
        };
        let prepared: PreparedBody =
            appearance.prepare_body(ctx, structure, *body_index, single_part, ir, claimed)?;
        let mut mesh = MeshData::default();
        let mut tri_groups: Vec<u32> = Vec::new();
        let mut tri_colours: Vec<Color> = Vec::new();
        let mut uvs: Vec<FinitePoint2> = Vec::new();
        let mut tri_textures: Vec<Option<AssetId>> = Vec::new();
        let mut any_uv = false;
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
                    if prepared.has_diff_colours {
                        tri_groups.extend(std::iter::repeat_n(group_id, added_tris));
                        let group_colour = prepared
                            .group_apps
                            .get(usize::try_from(group_id).unwrap_or(0))
                            .and_then(|app| app.base_color)
                            .or(prepared.body_app.base_color)
                            .unwrap_or(fallback_colour);
                        tri_colours.extend(std::iter::repeat_n(group_colour, added_tris));
                    }
                    if prepared.has_textures {
                        let added_pos = mesh.positions.len() - pos_start;
                        let shell_uvs = parse_shell_uvs(
                            attributes,
                            u32::try_from(added_pos).unwrap_or(0),
                            tree.grammar.version(),
                        );
                        if shell_uvs.is_some() {
                            any_uv = true;
                        }
                        for vi in 0..added_pos {
                            let uv = shell_uvs
                                .as_ref()
                                .and_then(|v| v.get(vi).copied())
                                .and_then(|[u, v]| FinitePoint2::new(Point2 { u, v }))
                                .unwrap_or(FinitePoint2::ZERO);
                            uvs.push(uv);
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
                    if group_id != 0
                        && prepared
                            .group_apps
                            .get(usize::try_from(group_id).unwrap_or(0))
                            .is_some_and(|app| app.base_color != prepared.body_app.base_color)
                    {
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
        appearance.record_failed_sub_slots(failed_sub_slots);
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
            groups: prepared.has_diff_colours.then_some(tri_groups.as_slice()),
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
                appearance.bind_body_and_faces(
                    ctx,
                    &summary.body,
                    &prepared,
                    face_start,
                    &summary.face_groups,
                    ir,
                )?;
                let extras = MeshExtras {
                    tri_colours: prepared.has_diff_colours.then_some(tri_colours),
                    uvs: (prepared.has_textures && any_uv).then_some(uvs),
                    tri_textures,
                };
                if let Some(tessellation) = build_tessellation(scope, &summary.body, &mesh, extras)
                {
                    ir.model.tessellations.push(tessellation);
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
        if super::drawings::emit(tree, structure, ir, claimed, losses) {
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
                occurrences: &[],
                root_definition: root_def_id.as_ref(),
            },
            ir,
            claimed,
            losses,
        )?;
        // discarded-value: bodies were already emitted; return value only suppresses model.no-geometry.
        let _ = super::drawings::emit(tree, structure, ir, claimed, losses);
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

    let matcher = NodeMatcher::new(structure);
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
            occurrences: &emitted_occurrence_list,
            root_definition: Some(&root_id),
        },
        ir,
        claimed,
        losses,
    )?;
    // discarded-value: bodies were already emitted; return value only suppresses model.no-geometry.
    let _ = super::drawings::emit(tree, structure, ir, claimed, losses);
    finish(ctx, ir, &mut admitted)
}

fn finish(ctx: &DecodeContext<'_>, ir: &mut CadIr, admitted: &mut u64) -> Result<bool, CodecError> {
    ctx.admit_entities(u64_from_index(ir.entity_count()), admitted, ADMIT_ENTITIES)?;
    Ok(true)
}
