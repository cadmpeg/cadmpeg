// SPDX-License-Identifier: Apache-2.0
//! The copies of operations, as the rows the feature arena parses.

use cadmpeg_core::json;
use serde_json::{Map, Value};

use crate::reader::operation::{ChamferSize, End, Fit, Head, Hole, Made, Operation, Standard, Tip};
use crate::reader::selection::{Axis, Entities, Picked, Profile, RingUse};
use crate::reader::topology::point;

fn ring(uses: &[RingUse]) -> Vec<Value> {
    uses.iter()
        .map(|usage| {
            json!({"entity": usage.entity, "parameter_range": usage.interval,
                "reversed": usage.reversed})
        })
        .collect()
}

fn profile(profile: &Profile) -> Value {
    match profile {
        Profile::Sketch(sketch) => json!({"kind": "sketch", "value": sketch}),
        Profile::Entities(Entities { sketch, entities }) => {
            json!({"kind":"sketch_entities","value":{"sketch":sketch,"entities":entities}})
        }
        Profile::Regions { sketch, regions } => {
            let regions: Vec<_> = regions
                .iter()
                .map(|region| {
                    json!({"kind": "trimmed", "outer_boundary": ring(&region.outer),
                        "hole_boundaries": region.holes.iter().map(|hole| ring(hole)).collect::<Vec<_>>()})
                })
                .collect();
            json!({"kind":"sketch_regions","value":{"sketch":sketch,"regions":regions}})
        }
    }
}

fn axis(axis: &Axis) -> Value {
    let mut row = json!({"origin": point(axis.origin), "direction": point(axis.direction)});
    if let Some((sketch, line)) = &axis.line {
        row["reference"] =
            json!({"kind":"sketch_curves","value":{"sketch":sketch,"curves":[line]}});
    }
    row
}

fn picked(picked: &Picked, kind: &str) -> Value {
    let mut value = json!({"state": picked.state, "native": picked.native});
    value[kind] = json!(picked.ids);
    json!({"kind": "historical", "value": value})
}

fn made(bodies: &[Made], record: &str) -> Value {
    let bodies: Vec<_> = bodies
        .iter()
        .map(|made| json!({"feature": made.feature, "local_id": made.body}))
        .collect();
    json!({"kind":"generated","value":{"bodies":bodies,"native":record}})
}

fn specification(standard: &Standard) -> Value {
    let mut row = json!({"standard": standard.name, "hand": standard.hand,
        "modeled": standard.modeled, "cosmetic": standard.cosmetic, "depth": {"kind": "hole_depth"}});
    if let Some(size) = &standard.size {
        row["designation"] = json!(size);
    }
    match &standard.fit {
        Fit::Clearance(fit) => {
            row["kind"] = json!("clearance");
            if let Some(fit) = fit {
                row["fit"] = json!(fit);
            }
        }
        Fit::Threaded(thread) => {
            row["kind"] = json!("threaded");
            if let Some(depth) = thread.depth {
                row["depth"] = json!({"kind": "blind", "depth": depth});
            }
            if let Some(pitch) = thread.pitch {
                row["pitch"] = json!(pitch);
            }
            if let Some(diameter) = thread.major_diameter {
                row["major_diameter"] = json!(diameter);
            }
        }
    }
    row
}

fn hole(hole: &Hole) -> Value {
    let head = match hole.head {
        Head::Simple => json!({"kind":"simple"}),
        Head::Counterbore { diameter, depth } => {
            json!({"kind":"counterbore","diameter":diameter,"depth":depth})
        }
        Head::Countersink { diameter, angle } => {
            json!({"kind":"countersink","diameter":diameter,"angle":angle})
        }
    };
    let mut form = json!({"kind": head});
    if let Some(standard) = &hole.standard {
        form["specification"] = specification(standard);
    }
    let mut row = json!({"profile": profile(&hole.profile), "profile_filter": "points",
        "shape": {"diameter": hole.diameter, "construction": {"kind": "form", "value": form}}});
    match &hole.blind {
        None => row["extent"] = json!({"kind": "through_all"}),
        Some((depth, tip)) => {
            row["extent"] = json!({"kind": "blind", "length": depth});
            row["bottom"] = match tip {
                Tip::Flat => json!({"kind": "flat"}),
                Tip::Angled {
                    angle,
                    depth_to_tip,
                } => {
                    json!({"kind": "angled", "included_angle": angle, "depth_to_tip": depth_to_tip})
                }
            };
        }
    }
    row
}

pub(super) fn native(kind: &str) -> Value {
    json!({"kind": "operation", "value": {"kind": "native", "value": {"kind": kind, "parameters": {}}}})
}

/// The row of `operation`.
pub(super) fn row(operation: &Operation) -> Value {
    let (kind, value) = match operation {
        Operation::StoredGeometry => ("stored_geometry", json!({})),
        Operation::Variable => (
            "tree_node",
            json!({"role":"equations", "children":{"children":[]}}),
        ),
        Operation::Sketch(sketch) => (
            "sketch",
            json!({"sketch": {"kind": "planar", "sketch": sketch}}),
        ),
        Operation::OffsetPlane(plane) => (
            "datum_offset_plane",
            json!({"reference":{"kind":"resolved_plane","frame":plane.support.json()},
                "distance":plane.distance}),
        ),
        Operation::Extrude {
            profile: section,
            reversed,
            symmetric,
            end,
            op,
        } => {
            let termination = match end {
                End::Blind(length) => json!({"kind": "blind", "length": length}),
                End::ThroughAll => json!({"kind": "through_all"}),
                End::Face(face) => json!({"kind": "to_face", "face": picked(face, "faces")}),
            };
            let direction = if *reversed {
                "reversed_profile_normal"
            } else {
                "profile_normal"
            };
            (
                "extrude",
                json!({"profile": {"kind": "planar", "value": profile(section)},
                    "direction": {"kind": direction}, "start": {"kind": "profile_plane"},
                    "extent": {"kind": if *symmetric {"symmetric"} else {"one_sided"},
                        "side": {"termination": termination}},
                    "op": op, "solid": true}),
            )
        }
        Operation::Revolve {
            profile: section,
            axis: line,
            angle,
            op,
        } => (
            "revolve",
            json!({"construction": {"kind": "resolved", "value": {"profile": profile(section),
                "axis": axis(line),
                "extent": {"kind": "one_sided", "termination": {"kind": "angle", "angle": angle}}}},
                "op": op}),
        ),
        Operation::Sweep {
            profile: section,
            path,
            op,
        } => (
            "sweep",
            json!({
                "shape":{"kind":"solid", "op":op,
                    "section":{"kind":"profile", "value":profile(section)}, "sections":[]},
                "path":{"kind":"sketch_curves", "value":{"sketch":path.sketch, "curves":path.entities}},
                "path_tangent":false, "linearize":false
            }),
        ),
        Operation::Fillet { edges, radius, .. } => (
            "fillet",
            json!({"groups": [{"edges": picked(edges, "edges"),
                "radius": {"kind": "constant", "radius": radius}}]}),
        ),
        Operation::Chamfer {
            edges,
            size,
            flipped,
            ..
        } => {
            let spec = match size {
                ChamferSize::Distance(distance) => {
                    json!({"kind": "distance", "distance": distance})
                }
                ChamferSize::Distances(first, second) => {
                    json!({"kind": "two_distances", "first": first, "second": second})
                }
                ChamferSize::DistanceAngle(distance, angle) => {
                    json!({"kind": "distance_angle", "distance": distance, "angle": angle})
                }
            };
            (
                "chamfer",
                json!({"groups": [{"edges": picked(edges, "edges"), "spec": spec}],
                    "flip_direction": flipped}),
            )
        }
        Operation::Shell { faces, thickness } => (
            "shell",
            json!({"removed_faces": picked(faces, "faces"), "thickness": thickness, "outward": false}),
        ),
        Operation::Hole(read) => ("hole", hole(read)),
        Operation::Cut {
            target,
            tools,
            keep,
            record,
        } => (
            "combine",
            json!({"operands": {"target": made(target, record), "tools": made(tools, record)},
                "op":"cut", "keep_tools":keep, "destination":"target_component"}),
        ),
        Operation::Native(kind) => return native(kind),
    };
    json!({"kind": "operation", "value": {"kind": kind, "value": value}})
}

/// The source properties of `operation`.
pub(super) fn properties(operation: &Operation) -> Map<String, Value> {
    let mut properties = Map::new();
    match operation {
        Operation::Fillet { tangent, .. } | Operation::Chamfer { tangent, .. } => {
            let tangent = if *tangent { "resolved" } else { "off" };
            properties.insert("tangent_propagation".into(), tangent.into());
        }
        Operation::Extrude {
            symmetric: true, ..
        } => {
            properties.insert("symmetric_distance_parameter".into(), "total".into());
        }
        _ => {}
    }
    properties
}
