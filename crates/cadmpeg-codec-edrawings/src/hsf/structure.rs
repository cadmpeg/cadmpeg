// SPDX-License-Identifier: Apache-2.0
//! Structural extraction from a [`SegmentTree`]: library bodies, assembly and
//! instance tree nodes, document identity, and display states.

use std::collections::BTreeMap;

use cadmpeg_core::convert::truncate_f64_to_u8;

use super::tree::{
    latin1, option_fields, utf16, RecordKind, SegmentId, SegmentTree, SlotKind, Span,
};
use crate::dialect::Grammar;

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
/// Name of the display state container.
const DISPLAY_STATES_SEGMENT: &str = "displaystates";

/// A library body: its path, colour, and shell placeholder slots.
#[derive(Debug, Default)]
pub(super) struct LibraryBody {
    /// The segment path, as written.
    pub(super) path: String,
    /// The body colour.
    pub(super) colour: Option<[u8; 3]>,
    /// The materials of the sub-segments, in stream order: the colour of
    /// each, `None` when the description holds no colour.
    pub(super) sub_colours: Vec<Option<[u8; 3]>>,
    /// Object ids of the shell placeholders, in stream order.
    pub(super) slots: Vec<u32>,
}

/// A tree node.
#[derive(Debug, Default)]
pub(super) struct Node {
    /// The segment name.
    pub(super) segment: String,
    /// Index of the enclosing node.
    pub(super) parent: Option<usize>,
    /// Whether the node has a `part` child: a placed instance.
    pub(super) is_instance: bool,
    /// The modelling matrix, row-vector convention.
    pub(super) matrix: Option<[f32; 12]>,
    /// The include paths of the instance bodies, in stream order.
    pub(super) body_paths: Vec<String>,
    /// Object id of the `refname` text.
    pub(super) refname_slot: Option<u32>,
    /// Object id of the `name` text.
    pub(super) name_slot: Option<u32>,
    /// The `name` of the node's user option.
    pub(super) user_name: Option<String>,
    /// The colour of the material that the node itself carries.
    pub(super) colour: Option<[u8; 3]>,
    /// The `defaultcolor` of the node's user option.
    pub(super) default_colour: Option<[u8; 3]>,
    /// Whether the node's user option sets `defaultvisibility=off`.
    pub(super) hidden_by_default: bool,
    /// The bytes of the node segment, from its open record to its close
    /// record.
    pub(super) span: Span,
}

/// One component of a display state.
#[derive(Debug)]
pub(super) struct Component {
    /// The display state it belongs to.
    pub(super) state: String,
    /// The tree path it names.
    pub(super) path: String,
    /// Whether the node is visible.
    pub(super) visible: bool,
    /// Whether the component overrides the colour or the transmission.
    pub(super) overrides_appearance: bool,
}

/// Structural view extracted from a [`SegmentTree`].
#[derive(Debug, Default)]
pub(super) struct Structure {
    /// The record rules the stream was read with.
    pub(super) grammar: Option<Grammar>,
    /// Library bodies in stream order.
    pub(super) bodies: Vec<LibraryBody>,
    /// Tree nodes in stream order.
    pub(super) nodes: Vec<Node>,
    /// The document name text slot.
    pub(super) document_slot: Option<u32>,
    /// Display state components.
    pub(super) components: Vec<Component>,
    /// Display state names, in stream order.
    pub(super) states: Vec<String>,
    /// The name of the active display state.
    pub(super) current_state: Option<String>,
    /// The name of the default display state.
    default_state: Option<String>,
    /// Slots of shell placeholders that lie outside every library body.
    pub(super) orphan_slots: Vec<u32>,
}

/// A channel in `0..=1` as a byte.
fn channel_byte(value: f64) -> Option<u8> {
    truncate_f64_to_u8((value * f64::from(u8::MAX)).round())
}

/// The colour of a material description: the numbers after `r=`, `g=`, and
/// `b=` of its diffuse colour, in `0..=1`.
pub(super) fn diffuse_colour(text: &str) -> Option<[u8; 3]> {
    let (_, rest) = text.split_once("diffuse color=")?;
    let mut channels = [None; 3];
    for token in rest.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '`' | ',')) {
        for (slot, key) in channels.iter_mut().zip(["r=", "g=", "b="]) {
            if let Some(number) = token.strip_prefix(key) {
                *slot = number.parse::<f64>().ok();
            }
        }
        if token.starts_with("diffuse") && !token.starts_with("diffuse color") {
            break;
        }
    }
    let [Some(r), Some(g), Some(b)] = channels else {
        return None;
    };
    Some([channel_byte(r)?, channel_byte(g)?, channel_byte(b)?])
}

/// The three channels of an `r g b` option value, bytes.
fn option_colour(value: &str) -> Option<[u8; 3]> {
    let mut channels = value
        .split_whitespace()
        .map(|part| part.parse::<f64>().ok());
    let (r, g, b) = (channels.next()??, channels.next()??, channels.next()??);
    Some([channel_byte(r)?, channel_byte(g)?, channel_byte(b)?])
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
    Other,
}

impl Structure {
    /// Extracts structural data from `tree`.
    pub(super) fn from_tree(tree: &SegmentTree<'_>) -> Self {
        let mut extractor = Extractor {
            tree,
            grammar: tree.grammar,
            body_index: BTreeMap::new(),
            roles: vec![Role::Other; tree.segments.len()],
            structure: Self {
                grammar: Some(tree.grammar),
                ..Self::default()
            },
        };
        let root = tree.root();
        extractor.visit(root, None, None, Role::Other, Role::Other);
        if extractor.grammar.solidworks_layout() && extractor.structure.current_state.is_none() {
            extractor.structure.current_state = extractor.structure.default_state.take();
        }
        extractor.structure
    }
}

struct Extractor<'a, 't> {
    tree: &'t SegmentTree<'a>,
    grammar: Grammar,
    body_index: BTreeMap<String, usize>,
    roles: Vec<Role>,
    structure: Structure,
}

impl Extractor<'_, '_> {
    fn classify(
        &mut self,
        id: SegmentId,
        name: &str,
        span: Span,
        enclosing_body: Option<usize>,
        enclosing_node: Option<usize>,
        parent_role: Role,
    ) -> Role {
        if (name.starts_with(LIBRARY_PREFIX) || name.starts_with(RELATIVE_PREFIX))
            && name.contains(BODY_INFIX)
            && enclosing_body.is_none()
        {
            let index = match self.body_index.get(name).copied() {
                Some(index) => index,
                None => {
                    let index = self.structure.bodies.len();
                    self.body_index.insert(name.to_owned(), index);
                    self.structure.bodies.push(LibraryBody {
                        path: name.to_owned(),
                        ..LibraryBody::default()
                    });
                    index
                }
            };
            Role::Body(index)
        } else if NODE_PREFIXES.iter().any(|prefix| name.starts_with(prefix)) {
            let index = self.structure.nodes.len();
            self.structure.nodes.push(Node {
                segment: name.to_owned(),
                parent: enclosing_node,
                span,
                ..Node::default()
            });
            Role::Node(index)
        } else if name == PART_SEGMENT && matches!(parent_role, Role::Node(_)) {
            if let Role::Node(index) = parent_role {
                if let Some(node) = self.structure.nodes.get_mut(index) {
                    node.is_instance = true;
                }
            }
            Role::Part
        } else if name == REFERENCE_SEGMENT {
            Role::Reference
        } else if name == REFNAME_SEGMENT && parent_role == Role::Reference {
            Role::RefName
        } else if name == NAME_SEGMENT && matches!(parent_role, Role::Node(_)) {
            Role::NameSlot
        } else if name == DISPLAY_STATES_SEGMENT {
            Role::DisplayStates
        } else if parent_role == Role::DisplayStates {
            let index = self.structure.states.len();
            self.structure.states.push(name.to_owned());
            Role::State(index)
        } else if let (Role::State(state), true) = (parent_role, name != NAME_SEGMENT) {
            let state_name = self
                .structure
                .states
                .get(state)
                .cloned()
                .unwrap_or_default();
            let index = self.structure.components.len();
            self.structure.components.push(Component {
                state: state_name,
                path: String::new(),
                visible: true,
                overrides_appearance: false,
            });
            Role::Component(index)
        } else {
            let _ = id;
            Role::Other
        }
    }

    fn visit(
        &mut self,
        seg_id: SegmentId,
        enclosing_body: Option<usize>,
        enclosing_node: Option<usize>,
        parent_role: Role,
        grandparent_role: Role,
    ) {
        let Some(segment) = self.tree.segment(seg_id) else {
            return;
        };
        let role = if seg_id == self.tree.root() {
            Role::Other
        } else {
            self.classify(
                seg_id,
                &segment.name,
                segment.span,
                enclosing_body,
                enclosing_node,
                parent_role,
            )
        };
        if let Some(slot) = self.roles.get_mut(seg_id.0) {
            *slot = role;
        }
        let body = match role {
            Role::Body(index) => Some(index),
            _ => enclosing_body,
        };
        let node = match role {
            Role::Node(index) => Some(index),
            _ => enclosing_node,
        };
        let solidworks = self.grammar.solidworks_layout();
        for record in &segment.records {
            match record.kind {
                RecordKind::UserOption(bytes) => {
                    self.user_option(role, &latin1(bytes), solidworks);
                }
                RecordKind::UserOptionWide(bytes) => {
                    self.user_option(role, &utf16(bytes), solidworks);
                }
                RecordKind::Colour { rgb, .. } => {
                    if let Role::Body(index) = role {
                        if let Some(library) = self.structure.bodies.get_mut(index) {
                            library.colour = library.colour.or(Some(rgb));
                        }
                    }
                }
                RecordKind::Material(material) if solidworks => {
                    if let Some(text) = material.diffuse_text() {
                        self.material(role, parent_role, diffuse_colour(&latin1(text)));
                    }
                }
                RecordKind::ModellingMatrix(matrix) => {
                    if matches!(role, Role::Part | Role::Node(_)) {
                        if let Some(target) =
                            node.and_then(|index| self.structure.nodes.get_mut(index))
                        {
                            target.matrix = target.matrix.or(Some(matrix));
                        }
                    }
                }
                RecordKind::Include { path, .. } => {
                    if role == Role::Part {
                        if let Some(target) =
                            node.and_then(|index| self.structure.nodes.get_mut(index))
                        {
                            target.body_paths.push(latin1(path));
                        }
                    }
                }
                RecordKind::Slot {
                    id,
                    kind,
                    closed_segment,
                } => self.slot(id, kind, closed_segment, body, node),
                _ => {}
            }
        }
        let _ = grandparent_role;
        for &child in &segment.children {
            self.visit(child, body, node, role, parent_role);
        }
    }

    fn user_option(&mut self, role: Role, text: &str, solidworks: bool) {
        match role {
            Role::Node(index) => {
                if let Some(node) = self.structure.nodes.get_mut(index) {
                    for (key, value) in option_fields(text) {
                        match key {
                            "name" => node.user_name = Some(value.to_owned()),
                            "defaultvisibility" if solidworks => {
                                node.hidden_by_default = value == "off";
                            }
                            "defaultcolor" if solidworks => {
                                node.default_colour = option_colour(value);
                            }
                            _ => {}
                        }
                    }
                }
            }
            Role::DisplayStates => {
                for (key, value) in option_fields(text) {
                    match key {
                        "current" => self.structure.current_state = Some(value.to_owned()),
                        "default" if solidworks => {
                            self.structure.default_state = Some(value.to_owned());
                        }
                        _ => {}
                    }
                }
            }
            Role::Component(index) => {
                if let Some(component) = self.structure.components.get_mut(index) {
                    for (key, value) in option_fields(text) {
                        match key {
                            "path" => value.clone_into(&mut component.path),
                            "vis" => component.visible = value != "off",
                            "color" | "transmission" => component.overrides_appearance = true,
                            _ => {}
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn material(&mut self, role: Role, parent_role: Role, colour: Option<[u8; 3]>) {
        match (role, parent_role) {
            (Role::Body(index), _) => {
                if let Some(body) = self.structure.bodies.get_mut(index) {
                    body.colour = body.colour.or(colour);
                }
            }
            (Role::Node(index), _) => {
                if let Some(node) = self.structure.nodes.get_mut(index) {
                    node.colour = node.colour.or(colour);
                }
            }
            (Role::Other, Role::Body(index)) => {
                if let Some(body) = self.structure.bodies.get_mut(index) {
                    body.sub_colours.push(colour);
                }
            }
            _ => {}
        }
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
                let closed_name = closed_segment
                    .and_then(|seg| self.tree.segment(seg))
                    .map(|seg| seg.name.as_str());
                match closed_name {
                    Some(REFNAME_SEGMENT) => {
                        let closed_parent = closed_segment
                            .and_then(|seg| self.tree.segment(seg))
                            .and_then(|seg| seg.parent)
                            .and_then(|parent| self.roles.get(parent.0).copied());
                        if closed_parent == Some(Role::Reference) {
                            match node {
                                Some(index) => {
                                    if let Some(target) = self.structure.nodes.get_mut(index) {
                                        target.refname_slot = target.refname_slot.or(Some(id));
                                    }
                                }
                                None => {
                                    self.structure.document_slot =
                                        self.structure.document_slot.or(Some(id));
                                }
                            }
                        }
                    }
                    Some(NAME_SEGMENT) => {
                        let closed_parent = closed_segment
                            .and_then(|seg| self.tree.segment(seg))
                            .and_then(|seg| seg.parent)
                            .and_then(|parent| self.roles.get(parent.0).copied());
                        if matches!(closed_parent, Some(Role::Node(_))) {
                            if let Some(target) =
                                node.and_then(|index| self.structure.nodes.get_mut(index))
                            {
                                target.name_slot = target.name_slot.or(Some(id));
                            }
                        }
                    }
                    _ => {}
                }
            }
            SlotKind::Texture | SlotKind::Other => {}
        }
    }
}
