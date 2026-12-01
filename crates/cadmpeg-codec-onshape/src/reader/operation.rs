// SPDX-License-Identifier: Apache-2.0
//! What a feature record states, as the reader reads it.

use cadmpeg_ir::sketches::SketchId;

use super::history::OffsetPlane;
use super::selection::{Axis, Entities, Picked, Profile};

/// The far end of an extrude.
#[derive(Debug)]
pub(super) enum End {
    Blind(f64),
    ThroughAll,
    Face(Picked),
}

/// The sizes of a chamfer.
#[derive(Debug)]
pub(super) enum ChamferSize {
    Distance(f64),
    Distances(f64, f64),
    DistanceAngle(f64, f64),
}

/// The head of a hole.
#[derive(Debug)]
pub(super) enum Head {
    Simple,
    Counterbore { diameter: f64, depth: f64 },
    Countersink { diameter: f64, angle: f64 },
}

/// The bottom of a blind hole.
#[derive(Debug)]
pub(super) enum Tip {
    Flat,
    Angled { angle: f64, depth_to_tip: bool },
}

/// The thread a tapped hole has.
#[derive(Debug)]
pub(super) struct Thread {
    /// The depth of the thread, unless it runs the whole hole.
    pub(super) depth: Option<f64>,
    pub(super) pitch: Option<f64>,
    pub(super) major_diameter: Option<f64>,
}

/// What a hole's standard makes it.
#[derive(Debug)]
pub(super) enum Fit {
    Clearance(Option<String>),
    Threaded(Thread),
}

/// The stored standard of a hole.
#[derive(Debug)]
pub(super) struct Standard {
    pub(super) name: String,
    pub(super) hand: String,
    pub(super) modeled: bool,
    pub(super) cosmetic: bool,
    pub(super) size: Option<String>,
    pub(super) fit: Fit,
}

#[derive(Debug)]
pub(super) struct Hole {
    pub(super) profile: Profile,
    pub(super) diameter: f64,
    pub(super) head: Head,
    pub(super) standard: Option<Standard>,
    /// The depth and the bottom of a blind hole.
    pub(super) blind: Option<(f64, Tip)>,
}

/// A body of an earlier feature.
#[derive(Debug)]
pub(super) struct Made {
    /// The feature that makes the body.
    pub(super) feature: String,
    pub(super) body: String,
}

#[derive(Debug)]
pub(super) enum Operation {
    /// The bodies of the feature are stored geometry.
    StoredGeometry,
    /// A variable of the Part Studio.
    Variable,
    Sketch(SketchId),
    OffsetPlane(OffsetPlane),
    Extrude {
        profile: Profile,
        reversed: bool,
        symmetric: bool,
        end: End,
        op: &'static str,
    },
    Revolve {
        profile: Profile,
        axis: Axis,
        angle: f64,
        op: &'static str,
    },
    Sweep {
        profile: Profile,
        path: Entities,
        op: &'static str,
    },
    Fillet {
        edges: Picked,
        radius: f64,
        tangent: bool,
    },
    Chamfer {
        edges: Picked,
        size: ChamferSize,
        flipped: bool,
        tangent: bool,
    },
    Shell {
        faces: Picked,
        thickness: f64,
    },
    Hole(Hole),
    /// A cut of `target` by `tools`.
    Cut {
        target: Vec<Made>,
        tools: Vec<Made>,
        keep: bool,
        /// The feature record.
        record: String,
    },
    /// A feature the reader keeps as it is stored.
    Native(String),
}
