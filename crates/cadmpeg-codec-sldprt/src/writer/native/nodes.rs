// SPDX-License-Identifier: Apache-2.0
//! The nodes of the default feature tree, each with what the object streams
//! and `KeyWords` state of it: the first layout and the first identifier set
//! of sldprt.md §2.3, "Object identifiers". `15` and `18` stay free: the
//! set's third directional light, which the skeleton does not write (open
//! item EV-34), and an object the tree does not hold.

/// Where the object of a node stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// At the top level of `Config-0-ResolvedFeatures`.
    Tree,
    /// In another object, or in `Config-0`.
    Inner,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::writer) struct Node {
    pub(super) id: u32,
    pub(super) class: &'static str,
    pub(super) name: &'static str,
    /// The `Type` of the node's `KeyWords` record.
    pub(super) label: &'static str,
    place: Place,
}

const fn node(
    id: u32,
    class: &'static str,
    name: &'static str,
    label: &'static str,
    place: Place,
) -> Node {
    Node {
        id,
        class,
        name,
        label,
        place,
    }
}

use crate::classification::PrincipalPlane;
use Place::{Inner, Tree};

macro_rules! default_nodes {
    ($($key:ident: ($id:expr) $class:literal $name:literal $label:literal $place:ident;)*) => {
        $(pub(super) const $key: Node = node($id, $class, $name, $label, $place);)*
        /// The default nodes, in the order of their identifiers.
        pub(super) const DEFAULT: &[Node] = &[$($key),*];
    };
}

default_nodes! {
    ANNOTATIONS: (1) "moDetailCabinet_c" "Annotations" "Annotations" Tree;
    FRONT_PLANE: (PrincipalPlane::ORDINALS[0]) "moRefPlane_c" "Front Plane" "Plane" Tree;
    TOP_PLANE: (PrincipalPlane::ORDINALS[1]) "moRefPlane_c" "Top Plane" "Plane" Tree;
    RIGHT_PLANE: (PrincipalPlane::ORDINALS[2]) "moRefPlane_c" "Right Plane" "Plane" Tree;
    ORIGIN: (5) "moOriginProfileFeature_c" "Origin" "Origin" Tree;
    LIGHTS: (6) "moEnvFolder_c" "Lights, Cameras and Scene" "Lights, Cameras and Scene" Inner;
    DESIGN_BINDER: (7) "moDocsFolder_c" "Design Binder" "Design Binder" Tree;
    COMMENTS: (8) "moCommentsFolder_c" "Comments" "Comments" Tree;
    SOLID_BODIES: (9) "moSolidBodyFolder_c" "Solid Bodies" "Solid Bodies" Tree;
    SURFACE_BODIES: (10) "moSurfaceBodyFolder_c" "Surface Bodies" "Surface Bodies" Tree;
    MATERIAL: (11) "moMaterialFolder_c" "Material <not specified>" "SOLIDWORKS Materials" Tree;
    AMBIENT: (12) "moAmbientLight_c" "Ambient" "Ambient" Inner;
    DIRECTIONAL_1: (13) "moDirectionLight_c" "Directional1" "Directional" Inner;
    DIRECTIONAL_2: (14) "moDirectionLight_c" "Directional2" "Directional" Inner;
    EQUATIONS: (16) "moEqnFolder_c" "Equations" "Equations" Tree;
    EXPLODED_VIEWS: (17) "moPrtExplViewManager_c" "" "Exploded Views" Inner;
    SENSORS: (19) "moSensorFolder_c" "Sensors" "Sensors" Tree;
    FAVORITES: (20) "moFavoriteFolder_c" "Favorites" "Favorites" Tree;
    HISTORY: (21) "moHistoryFolder_c" "History" "History" Tree;
    SELECTION_SETS: (22) "moSelectionSetFolder_c" "Selection Sets" "Selection Sets" Tree;
}

pub(super) const FIRST_USER: u32 = 23;

/// The default nodes that take the identifiers after the part's own objects.
pub(super) const fn numbered(notes: u32, notes_end: u32, markups: u32) -> [Node; 3] {
    let area = "moNotesAreaFtrFolder_c";
    [
        node(notes, area, "Notes", "Notes", Inner),
        node(notes_end, area, "Notes1___EndTag___", "Notes", Inner),
        node(markups, "moInkMarkupFolder_c", "Markups", "Markups", Tree),
    ]
}

pub(super) fn at_top_level<'a>(nodes: impl IntoIterator<Item = &'a Node>) -> usize {
    nodes.into_iter().filter(|node| node.place == Tree).count()
}
