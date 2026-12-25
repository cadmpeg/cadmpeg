// SPDX-License-Identifier: Apache-2.0
//! Structural extraction from a [`SegmentTree`]: units, configurations,
//! library bodies, assembly and instance tree nodes, document identity, and
//! display states.
//!
//! No writer- or version-gated switch is used: every option, material,
//! visibility record, and display-state reference that the stream carries is
//! read under one set of rules.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::convert::f32_from_f64;
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::transform::Transform;

use super::shape::MILLIMETRES_PER_METRE;
use super::tree::{
    for_each_option, latin1, parse_rgb_floats, parse_unit_float, slot_segment, user_index_name,
    RecordKind, SegmentId, SegmentTree, SlotKind, Span,
};
use super::walk::Record;

/// Most duplicate library body names retained for loss messages.
// resource-cap: MAX_DUPLICATE_BODY_LIST = N
const MAX_DUPLICATE_BODY_LIST: usize = 5;
/// Operation label for retained structural extraction storage.
const RETAIN_STRUCTURE: &str = "edrawings_structure";
/// Amortized overhead charged per interned path segment, edge, or key map entry.
const MAP_ENTRY_OVERHEAD: usize = 48;

/// Assigns unique keys in insertion order in amortized linear total time
/// while skipping keys already used explicitly (such as `disp0-2`).
#[derive(Default)]
struct UniqueKeyTable {
    used: HashSet<String>,
    next_suffix: HashMap<String, usize>,
}

impl UniqueKeyTable {
    fn assign(&mut self, base: &str) -> (String, bool) {
        if self.used.insert(base.to_owned()) {
            return (base.to_owned(), false);
        }
        let next = self.next_suffix.entry(base.to_owned()).or_insert(2);
        loop {
            let candidate = format!("{base}-{next}");
            *next += 1;
            if self.used.insert(candidate.clone()) {
                return (candidate, true);
            }
        }
    }
}

/// Prefix trie storing `/`-separated path segments once so deep hierarchies
/// never duplicate ancestor strings per node, library body, or include.
#[derive(Debug)]
pub(super) struct PathTable {
    segments: Vec<String>,
    seg_ids: HashMap<String, u32>,
    /// `(parent_id, segment_id)` for each path node; index `0` is the root.
    nodes: Vec<(u32, u32)>,
    edges: HashMap<(u32, u32), u32>,
}

impl Default for PathTable {
    fn default() -> Self {
        Self {
            segments: Vec::new(),
            seg_ids: HashMap::new(),
            nodes: vec![(0, u32::MAX)],
            edges: HashMap::new(),
        }
    }
}

impl PathTable {
    fn intern_seg(&mut self, ctx: &DecodeContext<'_>, name: &str) -> Result<u32, CodecError> {
        if let Some(&id) = self.seg_ids.get(name) {
            return Ok(id);
        }
        let id = u32::try_from(self.segments.len())
            .map_err(|_| CodecError::malformed("path segment count overflows u32"))?;
        let bytes = 2 * (std::mem::size_of::<String>() + name.len()) + MAP_ENTRY_OVERHEAD;
        ctx.retain_bytes(u64_from_index(bytes), RETAIN_STRUCTURE)?;
        let owned = name.to_owned();
        self.segments.push(owned.clone());
        self.seg_ids.insert(owned, id);
        Ok(id)
    }

    fn intern_path_from(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut base: u32,
        path: &str,
    ) -> Result<u32, CodecError> {
        for part in path.split('/').filter(|part| !part.is_empty()) {
            let seg = self.intern_seg(ctx, part)?;
            if let Some(&existing) = self.edges.get(&(base, seg)) {
                base = existing;
                continue;
            }
            let id = u32::try_from(self.nodes.len())
                .map_err(|_| CodecError::malformed("path node count overflows u32"))?;
            let bytes = std::mem::size_of::<(u32, u32)>() + MAP_ENTRY_OVERHEAD;
            ctx.retain_bytes(u64_from_index(bytes), RETAIN_STRUCTURE)?;
            self.nodes.push((base, seg));
            self.edges.insert((base, seg), id);
            base = id;
        }
        Ok(base)
    }

    fn segment_name(&self, id: u32) -> Option<&str> {
        let &(_, seg) = self.nodes.get(usize::try_from(id).ok()?)?;
        self.segments
            .get(usize::try_from(seg).ok()?)
            .map(String::as_str)
    }

    pub(super) fn format_path(&self, mut id: u32, leading_slash: bool) -> String {
        let mut parts: Vec<&str> = Vec::new();
        while id != 0 {
            let Some(idx) = usize::try_from(id).ok() else {
                break;
            };
            let Some(&(parent, seg)) = self.nodes.get(idx) else {
                break;
            };
            if let Some(name) = usize::try_from(seg).ok().and_then(|s| self.segments.get(s)) {
                parts.push(name.as_str());
            }
            id = parent;
        }
        parts.reverse();
        if leading_slash && !parts.is_empty() {
            format!("/{}", parts.join("/"))
        } else {
            parts.join("/")
        }
    }

    /// Extracts the body name (stripping trailing `/sub<digits>` after `body*`).
    pub(super) fn body_name(&self, id: u32) -> &str {
        let Some(last) = self.segment_name(id) else {
            return "";
        };
        if last
            .strip_prefix("sub")
            .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
        {
            if let Some(&(parent, _)) = usize::try_from(id).ok().and_then(|i| self.nodes.get(i)) {
                if let Some(prev) = self.segment_name(parent) {
                    if prev.starts_with("body") {
                        return prev;
                    }
                }
            }
        }
        last
    }
}

/// Prefix of a library segment name.
const LIBRARY_PREFIX: &str = "/include library/";
/// Prefix of a library segment name written as a relative path.
const RELATIVE_PREFIX: &str = "../";
/// Infix of a library body segment name.
const BODY_INFIX: &str = "/shared/body";
/// Name prefixes of tree nodes.
const NODE_PREFIXES: [&str; 3] = ["assempart", "instance", "subassem"];
/// Name of the segment that holds a node's geometry and matrix.
const PART_SEGMENT: &str = "part";
/// Name of the segment that holds a node's name slots.
const REFERENCE_SEGMENT: &str = "reference";
/// Name of the display name slot segment.
const REFNAME_SEGMENT: &str = "refname";
/// Name of the second name slot segment.
const NAME_SEGMENT: &str = "name";
/// Name of the segment that names a configuration.
const CONFIG_NAME_SEGMENT: &str = "config name";
/// Name of the display state container.
const DISPLAY_STATES_SEGMENT: &str = "displaystates";
/// Name of the includes segment holding assembly nodes.
const INCLUDES_SEGMENT: &str = "includes";
/// Name of a 2D drawing container under a drawing view.
const MODEL_2D_SEGMENT: &str = "2dmodel";
/// Name of a 3D model container under a drawing view.
const MODEL_3D_SEGMENT: &str = "3dmodel";
/// Name of a virtual model root segment carrying document index metadata.
const MODEL_ROOT_SEGMENT: &str = "model_root";
/// Prefix of the exchange-based writer build identifier.
const EXCHANGE_WRITER_PREFIX: &str = "HoopsExchange";
/// Low 26 visibility bits whose clearing hides a whole segment subtree.
const HIDE_ALL_MASK: u32 = 0x03ff_ffff;
/// Identity matrix in stream row-vector layout.
pub(super) const IDENTITY_MATRIX: [f32; 12] =
    [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
/// Element tolerance when treating a matrix as identity.
const IDENTITY_MATRIX_TOL: f64 = 1e-6;

/// A saved configuration (`configN` child of the root).
#[derive(Debug, Default)]
pub(super) struct ConfigInfo {
    /// Disambiguated key derived from the configuration segment name.
    pub(super) key: String,
    /// Display name from `config name=` option or `config name` text slot.
    pub(super) name: Option<String>,
    /// Text slot id supplying `name`, when read from a text slot.
    pub(super) name_slot: Option<u32>,
    /// Whether this configuration was selected as the active one.
    pub(super) active: bool,
    /// Number of saved display states under this configuration.
    pub(super) display_states: usize,
}

/// A saved display state inside the active configuration (or root).
#[derive(Debug, Default)]
pub(super) struct DisplayState {
    /// Segment name, such as `disp0`.
    pub(super) segment: String,
    /// Disambiguated key derived from [`Self::segment`].
    pub(super) key: String,
    /// Display name from `name=` option or `name` child text slot.
    pub(super) name: Option<String>,
    /// Text slot id supplying `name`, when read from a text slot.
    pub(super) name_slot: Option<u32>,
    /// Whether any component carries untransferred non-visibility fields.
    pub(super) has_untransferred_props: bool,
}

/// A library body: its interned canonical path, defining segment id, and shell
/// placeholder slots.
#[derive(Debug, Default)]
pub(super) struct LibraryBody {
    /// Segment id of the first definition of this library body.
    pub(super) seg_id: SegmentId,
    /// Interned id in [`Structure::paths`].
    pub(super) path_id: u32,
    /// Object ids of the shell placeholders, in stream order.
    pub(super) slots: Vec<u32>,
}

/// A tree node.
#[derive(Debug, Default)]
pub(super) struct Node {
    /// Segment id in [`SegmentTree::segments`].
    pub(super) seg_id: SegmentId,
    /// The segment name.
    pub(super) segment: String,
    /// Parent node index within the enclosing `includes` subtree.
    pub(super) includes_parent: Option<usize>,
    /// Index of the enclosing node.
    pub(super) parent: Option<usize>,
    /// Whether the node has a `part` child or a direct include: a placed instance.
    pub(super) is_instance: bool,
    /// The modelling matrix, row-vector convention.
    pub(super) matrix: Option<[f32; 12]>,
    /// Interned canonical include path ids of the instance bodies, in stream order.
    pub(super) body_path_ids: Vec<u32>,
    /// Object id of the `refname` text.
    pub(super) refname_slot: Option<u32>,
    /// Object id of the `name` text.
    pub(super) name_slot: Option<u32>,
    /// Axis marker index declared by `axislineseg=`.
    pub(super) axis_line_seg: Option<u32>,
    /// UTF-8 `name` from `UserIndexData` (`m`) on the node or its `part` child.
    pub(super) index_name: Option<String>,
    /// The `name=` of the node's user option.
    pub(super) user_name: Option<String>,
    /// The `refname=` option inside the node's `reference` segment.
    pub(super) refname_option: Option<String>,
    /// The leaf component before `@` of `mbd_comp_name=`.
    pub(super) mbd_name: Option<String>,
    /// The `display name=` of the node's user option.
    pub(super) display_name_option: Option<String>,
    /// Whether the node's user option sets `defaultvisibility=off`.
    pub(super) hidden_by_default: bool,
    /// Whether the node itself carries a visibility record hiding all geometry.
    pub(super) hidden_by_visibility: bool,
    /// The bytes of the node segment, from its open record to its close
    /// record.
    pub(super) span: Span,
}

/// One component of a display state.
#[derive(Debug)]
pub(super) struct Component {
    /// Index into [`Structure::states`].
    pub(super) state: usize,
    /// The tree path it names.
    pub(super) path: String,
    /// Whether the node is visible.
    pub(super) visible: bool,
    /// Optional RGB colour override on `0..=1`.
    pub(super) colour: Option<[f64; 3]>,
    /// Optional transmission override on `0..=1` (`0` opaque, `1` transparent).
    pub(super) transmission: Option<f64>,
}

/// Structural view extracted from a [`SegmentTree`].
#[derive(Debug)]
pub(super) struct Structure {
    /// Millimetres per stored length unit (`1000.0` by default).
    pub(super) unit_scale: f64,
    /// Whether an exchange-based writer stated no valid `model_units=`.
    pub(super) units_assumed: bool,
    /// Declared document length unit symbol, when known.
    pub(super) unit_symbol: Option<UnitSymbol>,
    /// Display length unit symbol from the root `length=` option, when known.
    pub(super) display_length_unit: Option<UnitSymbol>,
    /// Whether the root `angle=` option specifies degrees (`angle=0`).
    pub(super) display_angle_degrees: bool,
    /// Saved configurations (`configN` segments), in stream order.
    pub(super) configurations: Vec<ConfigInfo>,
    /// Segment id of the active configuration, when the stream declares `configN`.
    pub(super) active_config: Option<SegmentId>,
    /// Whether multiple configurations had no unique active marker.
    pub(super) configuration_ambiguous: bool,
    /// Prefix trie backing `body_path_ids` and `LibraryBody::path_id`.
    pub(super) paths: PathTable,
    /// Library bodies reachable from the active configuration (or root).
    pub(super) bodies: Vec<LibraryBody>,
    /// Tree nodes reachable from the active configuration (or root).
    pub(super) nodes: Vec<Node>,
    /// The document name text slot.
    pub(super) document_slot: Option<u32>,
    /// Document name from `/model_root` (or root) `UserIndexData` (`m`).
    pub(super) document_index_name: Option<String>,
    /// Display state components of the active configuration (or root).
    pub(super) components: Vec<Component>,
    /// Saved display states of the active configuration (or root).
    pub(super) states: Vec<DisplayState>,
    /// Segment name of the active display state.
    pub(super) current_state: Option<String>,
    /// Index into [`Self::states`] of the active display state.
    pub(super) current_state_idx: Option<usize>,
    /// Slots of shell placeholders that lie outside every library body.
    pub(super) orphan_slots: Vec<u32>,
    /// Non-identity modelling matrices not applied because they sit on an
    /// unsupported segment or repeat within one segment.
    pub(super) ignored_matrices: usize,
    /// Segment names holding ignored non-identity modelling matrices.
    pub(super) ignored_matrix_segments: BTreeSet<String>,
    /// Sample canonical library body paths defined more than once (capped).
    pub(super) duplicate_bodies: Vec<String>,
    /// Total count of duplicate library body definitions merged.
    pub(super) duplicate_body_count: usize,
    /// Include records ignored because they sit outside node and `part`
    /// segments.
    pub(super) ignored_includes: usize,
    /// Narrow user options consumed here whose non-ASCII bytes assumed Latin-1.
    pub(super) assumed_option_encodings: usize,
    /// Repeated configuration segment names that received disambiguated keys.
    pub(super) duplicate_config_keys: usize,
    /// Display-state component segments carrying `texscaleu` or `texscalev` overrides.
    pub(super) texscale_overrides: usize,
    /// Colour or transmission display-state overrides belonging to inactive
    /// configurations.
    pub(super) inactive_config_overrides: usize,
}

impl Default for Structure {
    fn default() -> Self {
        Self {
            unit_scale: MILLIMETRES_PER_METRE,
            units_assumed: false,
            unit_symbol: None,
            display_length_unit: None,
            display_angle_degrees: false,
            configurations: Vec::new(),
            active_config: None,
            configuration_ambiguous: false,
            paths: PathTable::default(),
            bodies: Vec::new(),
            nodes: Vec::new(),
            document_slot: None,
            document_index_name: None,
            components: Vec::new(),
            states: Vec::new(),
            current_state: None,
            current_state_idx: None,
            orphan_slots: Vec::new(),
            ignored_matrices: 0,
            ignored_matrix_segments: BTreeSet::new(),
            duplicate_bodies: Vec::new(),
            duplicate_body_count: 0,
            ignored_includes: 0,
            assumed_option_encodings: 0,
            duplicate_config_keys: 0,
            texscale_overrides: 0,
            inactive_config_overrides: 0,
        }
    }
}

impl Structure {
    /// Reconstructs the `/`-joined path of node `index` relative to its
    /// enclosing `includes` segment.
    #[cfg(test)]
    pub(super) fn node_includes_path(&self, index: usize) -> String {
        let mut parts = Vec::new();
        let mut cursor = Some(index);
        while let Some(id) = cursor {
            let Some(node) = self.nodes.get(id) else {
                break;
            };
            parts.push(node.segment.as_str());
            cursor = node.includes_parent;
        }
        parts.reverse();
        parts.join("/")
    }
}

/// Returns whether every element of `matrix` matches the identity within
/// [`IDENTITY_MATRIX_TOL`].
pub(super) fn is_identity_matrix(matrix: &[f32; 12]) -> bool {
    matrix
        .iter()
        .zip(IDENTITY_MATRIX)
        .all(|(&got, want)| (f64::from(got) - f64::from(want)).abs() <= IDENTITY_MATRIX_TOL)
}

/// The largest [`Transform::rigid_deviation`] of a rotation that a stream
/// matrix or a product of stream matrices rounds to single precision.
pub(super) const RIGID_MATRIX_TOL: f64 = 1.0e-5;

/// The column-vector form of a stream matrix, with its translation times
/// `unit_scale`. `None` when a value is not finite.
pub(super) fn column_transform(matrix: &[f32; 12], unit_scale: f64) -> Option<Transform> {
    let [r0, r1, r2, r3, r4, r5, r6, r7, r8, tx, ty, tz] = matrix.map(f64::from);
    Transform::affine([
        [r0, r3, r6, tx * unit_scale],
        [r1, r4, r7, ty * unit_scale],
        [r2, r5, r8, tz * unit_scale],
    ])
}

/// Composes two row-vector affines so that `p' = (p * inner) * outer`.
pub(super) fn compose_row(inner: &[f32; 12], outer: &[f32; 12]) -> [f32; 12] {
    let [a0, a1, a2, a3, a4, a5, a6, a7, a8, ax, ay, az] = inner.map(f64::from);
    let [b0, b1, b2, b3, b4, b5, b6, b7, b8, bx, by, bz] = outer.map(f64::from);
    let to_f32 = |v: f64| f32_from_f64(v).unwrap_or(f32::NAN);
    [
        to_f32(a0 * b0 + a1 * b3 + a2 * b6),
        to_f32(a0 * b1 + a1 * b4 + a2 * b7),
        to_f32(a0 * b2 + a1 * b5 + a2 * b8),
        to_f32(a3 * b0 + a4 * b3 + a5 * b6),
        to_f32(a3 * b1 + a4 * b4 + a5 * b7),
        to_f32(a3 * b2 + a4 * b5 + a5 * b8),
        to_f32(a6 * b0 + a7 * b3 + a8 * b6),
        to_f32(a6 * b1 + a7 * b4 + a8 * b7),
        to_f32(a6 * b2 + a7 * b5 + a8 * b8),
        to_f32(ax * b0 + ay * b3 + az * b6 + bx),
        to_f32(ax * b1 + ay * b4 + az * b7 + by),
        to_f32(ax * b2 + ay * b5 + az * b8 + bz),
    ]
}

/// Returns whether `name` is `prefix` followed by a canonical non-negative
/// decimal integer (no leading zeros except `"0"`).
pub(super) fn is_numbered(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix).is_some_and(|digits| {
        !digits.is_empty()
            && digits.bytes().all(|b| b.is_ascii_digit())
            && (digits == "0" || !digits.starts_with('0'))
    })
}

/// Returns whether a visibility record hides every geometry class.
const fn hides_all(mask: u32, value: u32) -> bool {
    (mask & HIDE_ALL_MASK) == HIDE_ALL_MASK && value == 0
}

/// Relative tolerance when matching `model_units` to a known length unit.
const UNIT_SCALE_REL_TOL: f64 = 1e-6;

/// Maps a numeric `model_units` factor (mm per unit) to its exact length unit.
fn unit_symbol_from_scale(scale: f64) -> Option<UnitSymbol> {
    const KNOWN: [(f64, UnitSymbol); 5] = [
        (1.0, UnitSymbol::Mm),
        (10.0, UnitSymbol::Cm),
        (25.4, UnitSymbol::In),
        (304.8, UnitSymbol::Ft),
        (1000.0, UnitSymbol::M),
    ];
    KNOWN
        .into_iter()
        .find(|&(factor, _)| (scale - factor).abs() <= factor * UNIT_SCALE_REL_TOL)
        .map(|(_, symbol)| symbol)
}

/// Millimetres per unit for a known [`UnitSymbol`].
pub(super) const fn unit_to_mm(symbol: UnitSymbol) -> Option<f64> {
    match symbol {
        UnitSymbol::Mm => Some(1.0),
        UnitSymbol::Cm => Some(10.0),
        UnitSymbol::In => Some(25.4),
        UnitSymbol::Ft => Some(304.8),
        UnitSymbol::M => Some(1000.0),
        _ => None,
    }
}

/// Maps the `length=` option code to a length unit symbol.
fn unit_symbol_from_length_code(value: &str) -> Option<UnitSymbol> {
    match value.trim() {
        "3" => Some(UnitSymbol::Mm),
        "8" => Some(UnitSymbol::In),
        "10" => Some(UnitSymbol::Ft),
        _ => None,
    }
}

/// Extracts the last `/`-separated component before `@` from `mbd_comp_name=`.
fn mbd_leaf_name(value: &str) -> Option<String> {
    let before_at = value.split('@').next().unwrap_or(value);
    let leaf = before_at.rsplit('/').next().unwrap_or(before_at).trim();
    (!leaf.is_empty()).then(|| leaf.to_owned())
}

/// Returns whether a segment name is a canonical numbered tree node segment.
fn is_node_segment(name: &str) -> bool {
    NODE_PREFIXES.iter().any(|prefix| is_numbered(name, prefix))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Body(usize),
    Node(usize),
    Part,
    Reference,
    RefName,
    NameSlot,
    DisplayStates,
    State(usize),
    Component(usize),
    Includes,
    Other,
}

impl Structure {
    /// Extracts structural data from `tree`, using `header_configuration`
    /// only as a fallback when visibility records on `configN` segments do not
    /// select a unique active configuration, and `header_build` from
    /// [`crate::header::parse`] to detect exchange-based writers.
    pub(super) fn from_tree_with_header(
        ctx: &DecodeContext<'_>,
        tree: &SegmentTree<'_>,
        header_configuration: Option<&str>,
        header_build: Option<&str>,
    ) -> Result<Self, CodecError> {
        let header_include_path = tree
            .header
            .map(|h| latin1(h.include_path))
            .filter(|path| !path.is_empty());
        let is_exchange_writer =
            header_build.is_some_and(|build| build.starts_with(EXCHANGE_WRITER_PREFIX));

        let root = tree.root();
        let mut assumed_option_encodings = 0_usize;
        let selected = select_configurations(
            ctx,
            tree,
            root,
            header_configuration,
            &mut assumed_option_encodings,
        )?;
        let active_config_seg = selected.active_config;

        let search_root = active_config_seg.unwrap_or(root);
        let model_views = find_model_views(tree, search_root);

        let mut paths = PathTable::default();
        let library_prefix_id = paths.intern_path_from(ctx, 0, LIBRARY_PREFIX)?;
        let header_base_id = match header_include_path.as_deref() {
            Some(base) => Some(paths.intern_path_from(ctx, 0, base)?),
            None => None,
        };

        let mut extractor = Extractor {
            ctx,
            tree,
            library_prefix_id,
            header_base_id,
            is_exchange_writer,
            root_model_units: None,
            includes_model_units: None,
            invalid_model_units: false,
            length_unit: None,
            angle_is_degrees: false,
            current_state: None,
            current_linked_state: None,
            default_state: None,
            default_linked_state: None,
            active_config_seg,
            model_views,
            path_stack: Vec::new(),
            node_id_stack: Vec::new(),
            body_index: BTreeMap::new(),
            state_keys: UniqueKeyTable::default(),
            roles: vec![Role::Other; tree.segments.len()],
            structure: Self {
                configurations: selected.configurations,
                active_config: active_config_seg,
                configuration_ambiguous: selected.ambiguous,
                paths,
                assumed_option_encodings,
                duplicate_config_keys: selected.duplicate_keys,
                texscale_overrides: selected.inactive_texscale,
                inactive_config_overrides: selected.inactive_overrides,
                ..Self::default()
            },
        };
        extractor.visit(root, None, None, Role::Other, false, false)?;

        let model_units = extractor
            .root_model_units
            .or(extractor.includes_model_units);
        extractor.structure.display_length_unit = extractor.length_unit;
        extractor.structure.display_angle_degrees = extractor.angle_is_degrees;
        if let Some(scale) = model_units {
            extractor.structure.unit_scale = scale;
            extractor.structure.unit_symbol = unit_symbol_from_scale(scale);
        } else {
            extractor.structure.unit_scale = MILLIMETRES_PER_METRE;
            extractor.structure.unit_symbol = extractor.length_unit;
            if extractor.invalid_model_units || extractor.is_exchange_writer {
                extractor.structure.units_assumed = true;
            }
        }
        extractor.structure.current_state = extractor
            .current_state
            .or(extractor.current_linked_state)
            .or(extractor.default_state)
            .or(extractor.default_linked_state);
        extractor.structure.current_state_idx = extractor
            .structure
            .current_state
            .as_deref()
            .and_then(|name| {
                extractor
                    .structure
                    .states
                    .iter()
                    .position(|s| s.segment == name)
            });
        Ok(extractor.structure)
    }

    /// Formats the canonical absolute library path of `path_id`.
    #[cfg(test)]
    pub(super) fn body_path(&self, path_id: u32) -> String {
        self.paths.format_path(path_id, true)
    }
}

/// Counts `texscaleu`/`texscalev` and colour/transmission overrides per
/// component segment inside an inactive configuration's `displaystates` subtree.
fn count_ds_appearance_overrides(
    tree: &SegmentTree<'_>,
    seg_id: SegmentId,
    is_comp: bool,
    texscale: &mut usize,
    overrides: &mut usize,
) {
    let Some(seg) = tree.segment(seg_id) else {
        return;
    };
    if is_comp {
        let mut has_path = false;
        let mut has_colour = false;
        let mut has_transmission = false;
        let mut has_texscale = false;
        for record in &seg.records {
            for_each_option(record.kind, |key, value, _| match key {
                "path" => has_path = !value.is_empty(),
                "color" => has_colour = parse_rgb_floats(value).is_some(),
                "transmission" => has_transmission = parse_unit_float(value).is_some(),
                "texscaleu" | "texscalev" => has_texscale = true,
                _ => {}
            });
        }
        if has_texscale {
            *texscale += 1;
        }
        if has_path && (has_colour || has_transmission) {
            *overrides += 1;
        }
    }
    for &child in &seg.children {
        let Some(child_seg) = tree.segment(child) else {
            continue;
        };
        if child_seg.name != NAME_SEGMENT {
            count_ds_appearance_overrides(tree, child, true, texscale, overrides);
        }
    }
}

#[derive(Default)]
struct SelectedConfigurations {
    configurations: Vec<ConfigInfo>,
    active_config: Option<SegmentId>,
    ambiguous: bool,
    duplicate_keys: usize,
    inactive_texscale: usize,
    inactive_overrides: usize,
}

/// Scans direct `configN` children of `root`, reads their visibility markers,
/// names, and display-state counts, and picks the active configuration.
fn select_configurations(
    ctx: &DecodeContext<'_>,
    tree: &SegmentTree<'_>,
    root: SegmentId,
    header_configuration: Option<&str>,
    assumed_encodings: &mut usize,
) -> Result<SelectedConfigurations, CodecError> {
    let Some(root_seg) = tree.segment(root) else {
        return Ok(SelectedConfigurations::default());
    };
    let mut entries: Vec<(SegmentId, bool, ConfigInfo)> = Vec::new();
    let mut config_keys = UniqueKeyTable::default();
    let mut duplicate_config_keys = 0_usize;
    for &child in &root_seg.children {
        let Some(seg) = tree.segment(child) else {
            continue;
        };
        if !is_numbered(&seg.name, "config") {
            continue;
        }
        let mut hidden = false;
        let mut name: Option<String> = None;
        let mut name_slot: Option<u32> = None;
        let mut display_states = 0_usize;
        for record in &seg.records {
            if for_each_option(record.kind, |key, value, assumed| {
                if assumed && key == CONFIG_NAME_SEGMENT {
                    *assumed_encodings += 1;
                }
                if name.is_none() && key == CONFIG_NAME_SEGMENT {
                    let trimmed = value.trim();
                    if !trimmed.is_empty() {
                        name = Some(trimmed.to_owned());
                    }
                }
            }) {
                continue;
            }
            match record.kind {
                RecordKind::Visibility { mask, value } => {
                    if hides_all(mask, value) {
                        hidden = true;
                    }
                }
                RecordKind::Slot {
                    id,
                    kind: SlotKind::Text,
                    closed_segment,
                } if name.is_none()
                    && slot_segment(closed_segment)
                        .and_then(|c| tree.segment(c))
                        .is_some_and(|c| c.name == CONFIG_NAME_SEGMENT) =>
                {
                    if let Some(text) = tree.text(id).map(str::trim).filter(|t| !t.is_empty()) {
                        name = Some(text.to_owned());
                        name_slot = Some(id);
                    }
                }
                _ => {}
            }
        }
        for &sub in &seg.children {
            let Some(sub_seg) = tree.segment(sub) else {
                continue;
            };
            if sub_seg.name == DISPLAY_STATES_SEGMENT {
                display_states += sub_seg.children.len();
            }
        }
        let (key, collided) = config_keys.assign(&seg.name);
        duplicate_config_keys += usize::from(collided);
        let retained = std::mem::size_of::<ConfigInfo>()
            + key.len()
            + name.as_ref().map_or(0, String::len)
            + MAP_ENTRY_OVERHEAD;
        ctx.retain_bytes(u64_from_index(retained), RETAIN_STRUCTURE)?;
        entries.push((
            child,
            hidden,
            ConfigInfo {
                key,
                name,
                name_slot,
                active: false,
                display_states,
            },
        ));
    }
    if entries.is_empty() {
        return Ok(SelectedConfigurations::default());
    }
    let visible: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, (_, hidden, _))| !*hidden)
        .map(|(i, _)| i)
        .collect();
    let (active_idx, ambiguous) = if entries.len() == 1 {
        (0, false)
    } else if visible.len() == 1 {
        (visible[0], false)
    } else if let Some(target) = header_configuration
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let matched: Vec<usize> = entries
            .iter()
            .enumerate()
            .filter(|(_, (_, _, info))| info.name.as_deref() == Some(target))
            .map(|(i, _)| i)
            .collect();
        if matched.len() == 1 {
            (matched[0], false)
        } else {
            (visible.first().copied().unwrap_or(0), true)
        }
    } else {
        (visible.first().copied().unwrap_or(0), true)
    };
    let active_seg = entries[active_idx].0;
    entries[active_idx].2.active = true;
    let mut inactive_texscale = 0_usize;
    let mut inactive_overrides = 0_usize;
    for &(seg_id, _, _) in &entries {
        if seg_id == active_seg {
            continue;
        }
        let Some(cfg_seg) = tree.segment(seg_id) else {
            continue;
        };
        for &sub in &cfg_seg.children {
            if tree
                .segment(sub)
                .is_some_and(|s| s.name == DISPLAY_STATES_SEGMENT)
            {
                for &state in tree.children(sub) {
                    count_ds_appearance_overrides(
                        tree,
                        state,
                        false,
                        &mut inactive_texscale,
                        &mut inactive_overrides,
                    );
                }
            }
        }
    }
    let configs = entries.into_iter().map(|(_, _, info)| info).collect();
    Ok(SelectedConfigurations {
        configurations: configs,
        active_config: Some(active_seg),
        ambiguous,
        duplicate_keys: duplicate_config_keys,
        inactive_texscale,
        inactive_overrides,
    })
}

/// Finds `sheet*/view*` segments under `root` whose `3dmodel/includes`
/// subtree holds at least one assembly/instance node.
fn find_model_views(tree: &SegmentTree<'_>, root: SegmentId) -> BTreeSet<SegmentId> {
    let mut views = BTreeSet::new();
    let Some(root_seg) = tree.segment(root) else {
        return views;
    };
    for &sheet_id in &root_seg.children {
        let Some(sheet) = tree.segment(sheet_id) else {
            continue;
        };
        if !is_numbered(&sheet.name, "sheet") {
            continue;
        }
        for &view_id in &sheet.children {
            let Some(view) = tree.segment(view_id) else {
                continue;
            };
            if !is_numbered(&view.name, "view") {
                continue;
            }
            if view_has_model_nodes(tree, view_id) {
                views.insert(view_id);
            }
        }
    }
    views
}

fn view_has_model_nodes(tree: &SegmentTree<'_>, view_id: SegmentId) -> bool {
    let Some(view) = tree.segment(view_id) else {
        return false;
    };
    view.children.iter().any(|&child_id| {
        let Some(child) = tree.segment(child_id) else {
            return false;
        };
        child.name == MODEL_3D_SEGMENT
            && child.children.iter().any(|&inc_id| {
                let Some(inc) = tree.segment(inc_id) else {
                    return false;
                };
                inc.name == INCLUDES_SEGMENT
                    && inc.children.iter().any(|&node_id| {
                        tree.segment(node_id)
                            .is_some_and(|node| is_node_segment(&node.name))
                    })
            })
    })
}

struct Extractor<'a, 't, 'c> {
    ctx: &'c DecodeContext<'a>,
    tree: &'t SegmentTree<'a>,
    library_prefix_id: u32,
    header_base_id: Option<u32>,
    is_exchange_writer: bool,
    root_model_units: Option<f64>,
    includes_model_units: Option<f64>,
    invalid_model_units: bool,
    length_unit: Option<UnitSymbol>,
    angle_is_degrees: bool,
    current_state: Option<String>,
    current_linked_state: Option<String>,
    default_state: Option<String>,
    default_linked_state: Option<String>,
    active_config_seg: Option<SegmentId>,
    model_views: BTreeSet<SegmentId>,
    path_stack: Vec<&'t str>,
    node_id_stack: Vec<usize>,
    body_index: BTreeMap<u32, usize>,
    state_keys: UniqueKeyTable,
    roles: Vec<Role>,
    structure: Structure,
}

impl Extractor<'_, '_, '_> {
    fn intern_canonical_path(&mut self, raw: &str) -> Result<u32, CodecError> {
        let trimmed = raw.trim();
        if !trimmed.starts_with(RELATIVE_PREFIX) {
            return self.structure.paths.intern_path_from(self.ctx, 0, trimmed);
        }
        let mut ups = 0_usize;
        let mut rest = trimmed;
        while let Some(after) = rest.strip_prefix(RELATIVE_PREFIX) {
            ups += 1;
            rest = after;
        }
        if ups <= self.path_stack.len() {
            let keep = self.path_stack.len() - ups;
            let mut base = 0_u32;
            for &part in self.path_stack.iter().take(keep) {
                base = self
                    .structure
                    .paths
                    .intern_path_from(self.ctx, base, part)?;
            }
            return self.structure.paths.intern_path_from(self.ctx, base, rest);
        }
        if ups == self.path_stack.len() + 1 {
            return self
                .structure
                .paths
                .intern_path_from(self.ctx, self.library_prefix_id, rest);
        }
        if let Some(base) = self.header_base_id {
            let tail = rest.split_once('/').map_or(rest, |(_, tail)| tail);
            return self.structure.paths.intern_path_from(self.ctx, base, tail);
        }
        self.structure.paths.intern_path_from(self.ctx, 0, trimmed)
    }

    fn classify(
        &mut self,
        id: SegmentId,
        segment: &super::tree::Segment<'_>,
        enclosing_body: Option<usize>,
        enclosing_node: Option<usize>,
        parent_role: Role,
    ) -> Result<Role, CodecError> {
        let (name, parent, span) = (segment.name.as_str(), segment.parent, segment.span);
        let is_model_view = self.model_views.len() > 1 && self.model_views.contains(&id);
        if (name.starts_with(LIBRARY_PREFIX) || name.starts_with(RELATIVE_PREFIX))
            && name.contains(BODY_INFIX)
            && enclosing_body.is_none()
        {
            let path_id = self.intern_canonical_path(name)?;
            let index = match self.body_index.get(&path_id).copied() {
                Some(index) => {
                    self.structure.duplicate_body_count += 1;
                    if self.structure.duplicate_bodies.len() < MAX_DUPLICATE_BODY_LIST {
                        self.structure
                            .duplicate_bodies
                            .push(self.structure.paths.format_path(path_id, true));
                    }
                    index
                }
                None => {
                    let index = self.structure.bodies.len();
                    self.ctx.retain_bytes(
                        u64_from_index(std::mem::size_of::<LibraryBody>()),
                        RETAIN_STRUCTURE,
                    )?;
                    self.body_index.insert(path_id, index);
                    self.structure.bodies.push(LibraryBody {
                        seg_id: id,
                        path_id,
                        ..LibraryBody::default()
                    });
                    index
                }
            };
            Ok(Role::Body(index))
        } else if is_model_view || is_node_segment(name) {
            let index = self.structure.nodes.len();
            self.ctx.retain_bytes(
                u64_from_index(std::mem::size_of::<Node>() + name.len()),
                RETAIN_STRUCTURE,
            )?;
            self.structure.nodes.push(Node {
                seg_id: id,
                segment: name.to_owned(),
                includes_parent: (!is_model_view)
                    .then(|| self.node_id_stack.last().copied())
                    .flatten(),
                parent: enclosing_node,
                span,
                ..Node::default()
            });
            Ok(Role::Node(index))
        } else if let (PART_SEGMENT, Role::Node(index)) = (name, parent_role) {
            if let Some(node) = self.structure.nodes.get_mut(index) {
                node.is_instance = true;
            }
            Ok(Role::Part)
        } else if name == REFERENCE_SEGMENT {
            Ok(Role::Reference)
        } else if name == REFNAME_SEGMENT && parent_role == Role::Reference {
            Ok(Role::RefName)
        } else if name == NAME_SEGMENT && matches!(parent_role, Role::Node(_) | Role::State(_)) {
            Ok(Role::NameSlot)
        } else if name == DISPLAY_STATES_SEGMENT
            && (parent == Some(self.tree.root()) || parent == self.active_config_seg)
        {
            Ok(Role::DisplayStates)
        } else if parent_role == Role::DisplayStates {
            let (key, _) = self.state_keys.assign(name);
            let index = self.structure.states.len();
            self.ctx.retain_bytes(
                u64_from_index(
                    std::mem::size_of::<DisplayState>()
                        + name.len()
                        + key.len()
                        + MAP_ENTRY_OVERHEAD,
                ),
                RETAIN_STRUCTURE,
            )?;
            self.structure.states.push(DisplayState {
                segment: name.to_owned(),
                key,
                ..DisplayState::default()
            });
            Ok(Role::State(index))
        } else if let (Some(state), true) = (
            match parent_role {
                Role::State(state) => Some(state),
                Role::Component(parent_comp) => {
                    self.structure.components.get(parent_comp).map(|c| c.state)
                }
                _ => None,
            },
            name != NAME_SEGMENT,
        ) {
            let index = self.structure.components.len();
            self.ctx.retain_bytes(
                u64_from_index(std::mem::size_of::<Component>()),
                RETAIN_STRUCTURE,
            )?;
            self.structure.components.push(Component {
                state,
                path: String::new(),
                visible: true,
                colour: None,
                transmission: None,
            });
            Ok(Role::Component(index))
        } else if name == INCLUDES_SEGMENT {
            Ok(Role::Includes)
        } else {
            Ok(Role::Other)
        }
    }

    fn visit(
        &mut self,
        seg_id: SegmentId,
        enclosing_body: Option<usize>,
        enclosing_node: Option<usize>,
        parent_role: Role,
        drawing_2d: bool,
        parent_is_model_view: bool,
    ) -> Result<(), CodecError> {
        let Some(segment) = self.tree.segment(seg_id) else {
            return Ok(());
        };
        let is_root = seg_id == self.tree.root();
        // Skip inactive configN subtrees completely so their bodies, nodes, and
        // display states never enter the active model.
        if !is_root
            && segment.parent == Some(self.tree.root())
            && is_numbered(&segment.name, "config")
            && self.active_config_seg != Some(seg_id)
        {
            return Ok(());
        }
        let role = if is_root {
            Role::Other
        } else {
            self.classify(seg_id, segment, enclosing_body, enclosing_node, parent_role)?
        };
        if let Some(slot) = self.roles.get_mut(seg_id.0) {
            *slot = role;
        }
        let pushed_path = !is_root;
        if pushed_path {
            self.path_stack.push(segment.name.as_str());
        }
        let saved_node_stack = if role == Role::Includes {
            Some(std::mem::take(&mut self.node_id_stack))
        } else {
            None
        };
        let is_model_view = self.model_views.len() > 1 && self.model_views.contains(&seg_id);
        let is_drawing_3d = parent_is_model_view && segment.name == MODEL_3D_SEGMENT;
        let is_drawing_2d =
            drawing_2d || (parent_is_model_view && segment.name == MODEL_2D_SEGMENT);
        let pushed_node = if let (false, Role::Node(index)) = (is_model_view, role) {
            self.node_id_stack.push(index);
            true
        } else {
            false
        };
        let body = match role {
            Role::Body(index) => Some(index),
            _ => enclosing_body,
        };
        let node = match role {
            Role::Node(index) => Some(index),
            _ => enclosing_node,
        };
        let mut seen_matrix = false;
        let mut has_texscale = false;
        for record in &segment.records {
            if self.user_option(
                is_root,
                role,
                parent_role,
                node,
                record.kind,
                &mut has_texscale,
            )? {
                continue;
            }
            match record.kind {
                RecordKind::UserIndexData(span) => {
                    if let Some(Record::UserIndexData { count, entries }) =
                        self.tree.parse_record(span)
                    {
                        if let Some(index_name) = user_index_name(count, entries) {
                            if is_root || segment.name == MODEL_ROOT_SEGMENT {
                                if self.structure.document_index_name.is_none() {
                                    self.structure.document_index_name = Some(index_name);
                                }
                            } else if matches!(role, Role::Node(_) | Role::Part) {
                                if let Some(target) =
                                    node.and_then(|index| self.structure.nodes.get_mut(index))
                                {
                                    if target.index_name.is_none() {
                                        target.index_name = Some(index_name);
                                    }
                                }
                            }
                        }
                    }
                }
                RecordKind::Visibility { mask, value } => {
                    if let Role::Node(index) = role {
                        if hides_all(mask, value) {
                            if let Some(target) = self.structure.nodes.get_mut(index) {
                                target.hidden_by_visibility = true;
                            }
                        }
                    }
                }
                RecordKind::ModellingMatrix(span) => {
                    let Some(Record::ModellingMatrix(matrix)) = self.tree.parse_record(span) else {
                        continue;
                    };
                    if matches!(role, Role::Part | Role::Node(_)) {
                        if let Some(target) =
                            node.and_then(|index| self.structure.nodes.get_mut(index))
                        {
                            if seen_matrix {
                                if !is_identity_matrix(&matrix) {
                                    self.structure.ignored_matrices += 1;
                                    if !self
                                        .structure
                                        .ignored_matrix_segments
                                        .contains(&segment.name)
                                    {
                                        self.structure
                                            .ignored_matrix_segments
                                            .insert(segment.name.clone());
                                    }
                                }
                            } else {
                                seen_matrix = true;
                                target.matrix = Some(match target.matrix {
                                    Some(outer) => compose_row(&matrix, &outer),
                                    None => matrix,
                                });
                            }
                        }
                    } else if !is_drawing_2d
                        && !is_drawing_3d
                        && (body.is_some() || node.is_some())
                        && !is_identity_matrix(&matrix)
                    {
                        self.structure.ignored_matrices += 1;
                        if !self
                            .structure
                            .ignored_matrix_segments
                            .contains(&segment.name)
                        {
                            self.structure
                                .ignored_matrix_segments
                                .insert(segment.name.clone());
                        }
                    }
                }
                RecordKind::Include { path, .. } => {
                    if matches!(role, Role::Part | Role::Node(_)) {
                        let resolved_id = self.intern_canonical_path(&latin1(path))?;
                        if let Some(target) =
                            node.and_then(|index| self.structure.nodes.get_mut(index))
                        {
                            target.is_instance = true;
                            target.body_path_ids.push(resolved_id);
                        }
                    } else {
                        self.structure.ignored_includes += 1;
                    }
                }
                RecordKind::Slot {
                    id,
                    kind,
                    closed_segment,
                } => self.slot(id, kind, slot_segment(closed_segment), body, node),
                _ => {}
            }
        }
        if has_texscale {
            self.structure.texscale_overrides += 1;
        }
        for &child in &segment.children {
            self.visit(child, body, node, role, is_drawing_2d, is_model_view)?;
        }
        if pushed_node {
            self.node_id_stack.pop();
        }
        if let Some(previous) = saved_node_stack {
            self.node_id_stack = previous;
        }
        if pushed_path {
            self.path_stack.pop();
        }
        Ok(())
    }

    fn read_unit_option(&mut self, is_root: bool, key: &str, value: &str) {
        match key {
            "model_units" => {
                let parsed = value.trim().parse::<f64>().ok();
                match parsed.filter(|v| v.is_finite() && *v > 0.0) {
                    Some(scale) => {
                        if is_root {
                            self.root_model_units.get_or_insert(scale);
                        } else {
                            self.includes_model_units.get_or_insert(scale);
                        }
                    }
                    None => self.invalid_model_units = true,
                }
            }
            "length" if is_root => {
                if self.length_unit.is_none() {
                    self.length_unit = unit_symbol_from_length_code(value);
                }
            }
            "angle" if is_root => {
                self.angle_is_degrees = value.trim() == "0";
            }
            "hefiletype" => self.is_exchange_writer = true,
            _ => {}
        }
    }

    fn user_option(
        &mut self,
        is_root: bool,
        role: Role,
        parent_role: Role,
        enclosing_node: Option<usize>,
        kind: RecordKind<'_>,
        has_texscale: &mut bool,
    ) -> Result<bool, CodecError> {
        let mut path_bytes_added = 0_usize;
        let matched = for_each_option(kind, |key, value, assumed| {
            if assumed
                && ((is_root || role == Role::Includes)
                    && matches!(key, "model_units" | "length" | "angle" | "hefiletype")
                    || matches!(
                        role,
                        Role::DisplayStates | Role::State(_) | Role::Component(_)
                    )
                    || (role == Role::Reference
                        && matches!(parent_role, Role::Node(_))
                        && key == "refname"))
            {
                self.structure.assumed_option_encodings += 1;
            }
            if is_root || role == Role::Includes {
                self.read_unit_option(is_root, key, value);
            }
            match role {
                Role::Node(index) => {
                    if let Some(node) = self.structure.nodes.get_mut(index) {
                        match key {
                            "name" => node.user_name = Some(value.to_owned()),
                            "mbd_comp_name" => {
                                if node.mbd_name.is_none() {
                                    node.mbd_name = mbd_leaf_name(value);
                                }
                            }
                            "display name" => {
                                let trimmed = value.trim();
                                if !trimmed.is_empty() && node.display_name_option.is_none() {
                                    node.display_name_option = Some(trimmed.to_owned());
                                }
                            }
                            "axislineseg" => {
                                if node.axis_line_seg.is_none() {
                                    node.axis_line_seg = value.trim().parse::<u32>().ok();
                                }
                            }
                            "defaultvisibility" => {
                                node.hidden_by_default = value == "off";
                            }
                            _ => {}
                        }
                    }
                }
                Role::Reference if matches!(parent_role, Role::Node(_)) => {
                    if let Some(node) =
                        enclosing_node.and_then(|index| self.structure.nodes.get_mut(index))
                    {
                        if key == "refname" {
                            let trimmed = value.trim();
                            if !trimmed.is_empty() && node.refname_option.is_none() {
                                node.refname_option = Some(trimmed.to_owned());
                            }
                        }
                    }
                }
                Role::DisplayStates => match key {
                    "current" => self.current_state = Some(value.to_owned()),
                    "current_linked" => self.current_linked_state = Some(value.to_owned()),
                    "default" => self.default_state = Some(value.to_owned()),
                    "default_linked" => self.default_linked_state = Some(value.to_owned()),
                    _ => {}
                },
                Role::State(index) => {
                    if let Some(state) = self.structure.states.get_mut(index) {
                        if key == "name" {
                            let trimmed = value.trim();
                            if !trimmed.is_empty() {
                                state.name = Some(trimmed.to_owned());
                            }
                        }
                    }
                }
                Role::Component(index) => {
                    let mut untransferred = false;
                    let mut state_index = None;
                    if let Some(component) = self.structure.components.get_mut(index) {
                        match key {
                            "path" => {
                                let old_cap = component.path.capacity();
                                value.clone_into(&mut component.path);
                                let new_cap = component.path.capacity();
                                if new_cap > old_cap {
                                    path_bytes_added += new_cap - old_cap;
                                }
                            }
                            "vis" => component.visible = value != "off",
                            "color" => component.colour = parse_rgb_floats(value),
                            "transmission" => component.transmission = parse_unit_float(value),
                            "texscaleu" | "texscalev" => {
                                *has_texscale = true;
                                untransferred = true;
                                state_index = Some(component.state);
                            }
                            _ => {
                                untransferred = true;
                                state_index = Some(component.state);
                            }
                        }
                    }
                    if untransferred {
                        if let Some(state) =
                            state_index.and_then(|s| self.structure.states.get_mut(s))
                        {
                            state.has_untransferred_props = true;
                        }
                    }
                }
                _ => {}
            }
        });
        if path_bytes_added > 0 {
            self.ctx
                .retain_bytes(u64_from_index(path_bytes_added), RETAIN_STRUCTURE)?;
        }
        Ok(matched)
    }

    fn slot(
        &mut self,
        id: u32,
        kind: SlotKind,
        closed_segment: Option<SegmentId>,
        body: Option<usize>,
        node: Option<usize>,
    ) {
        match kind {
            SlotKind::Shell => match body {
                Some(index) => {
                    if let Some(library) = self.structure.bodies.get_mut(index) {
                        library.slots.push(id);
                    }
                }
                None => self.structure.orphan_slots.push(id),
            },
            SlotKind::Text => {
                let closed = closed_segment.and_then(|seg| self.tree.segment(seg));
                let closed_name = closed.map(|seg| seg.name.as_str());
                let closed_parent = closed
                    .and_then(|seg| seg.parent)
                    .and_then(|parent| self.roles.get(parent.0).copied());
                match closed_name {
                    Some(REFNAME_SEGMENT) if closed_parent == Some(Role::Reference) => match node {
                        Some(index) => {
                            if let Some(target) = self.structure.nodes.get_mut(index) {
                                target.refname_slot = target.refname_slot.or(Some(id));
                            }
                        }
                        None => {
                            let ref_parent = closed
                                .and_then(|seg| seg.parent)
                                .and_then(|parent| self.tree.segment(parent))
                                .and_then(|parent| parent.parent);
                            let is_doc_scope = ref_parent == Some(self.tree.root())
                                || ref_parent == self.active_config_seg
                                || ref_parent
                                    .and_then(|p| self.tree.segment(p))
                                    .is_some_and(|p| p.name == MODEL_ROOT_SEGMENT);
                            if is_doc_scope {
                                self.structure.document_slot =
                                    self.structure.document_slot.or(Some(id));
                            }
                        }
                    },
                    Some(NAME_SEGMENT) => match closed_parent {
                        Some(Role::Node(_)) => {
                            if let Some(target) =
                                node.and_then(|index| self.structure.nodes.get_mut(index))
                            {
                                target.name_slot = target.name_slot.or(Some(id));
                            }
                        }
                        Some(Role::State(index)) => {
                            if let Some(state) = self.structure.states.get_mut(index) {
                                if state.name.is_none() {
                                    if let Some(text) =
                                        self.tree.text(id).map(str::trim).filter(|t| !t.is_empty())
                                    {
                                        state.name = Some(text.to_owned());
                                        state.name_slot = Some(id);
                                    }
                                }
                            }
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
            SlotKind::Texture | SlotKind::Other => {}
        }
    }
}

#[cfg(test)]
mod tests;
