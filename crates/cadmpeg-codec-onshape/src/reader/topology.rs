// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::reader::MM_PER_METRE;
use cadmpeg_core::text::split_extension;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use cadmpeg_core::json;
use serde_json::Value;

mod evaluations;
mod next;

const PROFILE_NORMAL_PARALLEL_TOLERANCE: f64 = 1e-9;
const PROFILE_PLANE_OFFSET_TOLERANCE_MM: f64 = 1e-6;

use super::refusal::{Cause, Reading, Refusal};
use super::selection::{Axis, Picked};
use super::{archive::Bundle, coordinate, features::queries, optional_rows, rows, text, Mapping};

pub(crate) fn vector(row: &Value, factor: f64) -> Mapping<[f64; 3]> {
    if let Some(values) = row.as_array() {
        let [x, y, z] = values.as_slice() else {
            return Err("a geometric vector needs three coordinates".into());
        };
        let scalar = |v: &Value| {
            v.as_f64()
                .filter(|v| v.is_finite())
                .ok_or_else(|| "a geometric coordinate is invalid".to_owned())
        };
        let result = [
            scalar(x)? * factor,
            scalar(y)? * factor,
            scalar(z)? * factor,
        ];
        return if result.iter().all(|v| v.is_finite()) {
            Ok(result)
        } else {
            Err("geometry exceeds the finite range".into())
        };
    }
    if !row.is_object() {
        return Err("a geometric vector is missing".into());
    }
    let result = [
        coordinate(row, "x")? * factor,
        coordinate(row, "y")? * factor,
        coordinate(row, "z")? * factor,
    ];
    if result.iter().all(|n| n.is_finite()) {
        Ok(result)
    } else {
        Err("geometry exceeds the finite range".into())
    }
}

fn dot(u: [f64; 3], v: [f64; 3]) -> f64 {
    u[0] * v[0] + u[1] * v[1] + u[2] * v[2]
}

fn conic_forward(
    kind: &str,
    geometry: &Value,
    [start, mid, end, center]: [[f64; 3]; 4],
    require_start_vector: bool,
    start_derivative: impl FnOnce() -> Mapping<[f64; 3]>,
    open_angles: impl FnOnce() -> Mapping<(f64, f64, f64)>,
) -> Mapping<bool> {
    let scale = super::intersection::extent([start, mid, end, center].into_iter().flatten());
    let gap = sub(end, start);
    let closed = dot(gap, gap).sqrt() <= ELLIPSE_CLOSED_RELATIVE * scale;
    if closed {
        let Some(stated) = geometry.get("startVector") else {
            return if require_start_vector {
                Err(format!(
                    "a closed {kind} edge does not state its traversal direction"
                ))
            } else {
                Ok(true)
            };
        };
        let stated = unit(vector(stated, 1.0)?)?;
        let derivative = start_derivative()?;
        let alignment = dot(stated, derivative);
        if alignment.abs() < 1.0 - ELLIPSE_TANGENT_ALIGNMENT_TOLERANCE {
            return Err(format!(
                "closed {kind} startVector is not tangent to its carrier"
            ));
        }
        Ok(alignment > 0.0)
    } else {
        let (from, mid_angle, to) = open_angles()?;
        let turn = |target: f64| f64::rem_euclid(target - from, std::f64::consts::TAU);
        Ok(turn(mid_angle) < turn(to))
    }
}

pub(crate) fn point([x, y, z]: [f64; 3]) -> Value {
    json!({"x": x, "y": y, "z": z})
}
pub(crate) fn sub(
    [first_x, first_y, first_z]: [f64; 3],
    [second_x, second_y, second_z]: [f64; 3],
) -> [f64; 3] {
    [first_x - second_x, first_y - second_y, first_z - second_z]
}
pub(crate) fn cross(
    [first_x, first_y, first_z]: [f64; 3],
    [second_x, second_y, second_z]: [f64; 3],
) -> [f64; 3] {
    [
        first_y * second_z - first_z * second_y,
        first_z * second_x - first_x * second_z,
        first_x * second_y - first_y * second_x,
    ]
}
pub(crate) fn unit(v: [f64; 3]) -> Mapping<[f64; 3]> {
    let length = v.iter().map(|v| v * v).sum::<f64>().sqrt();
    if length > 0.0 && length.is_finite() {
        Ok(v.map(|n| n / length))
    } else {
        Err("geometry has no finite direction".into())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum OperandKind {
    Body,
    Face,
    Edge,
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::reader) struct EdgeSample {
    pub(in crate::reader) edge: String,
    pub(in crate::reader) interior: [f64; 3],
    pub(in crate::reader) start: [f64; 3],
    pub(in crate::reader) end: [f64; 3],
    pub(in crate::reader) tangent: [f64; 3],
    pub(in crate::reader) vertices: Option<[String; 2]>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::reader) struct Cylinder {
    pub(in crate::reader) origin: [f64; 3],
    pub(in crate::reader) axis: [f64; 3],
    pub(in crate::reader) radius: f64,
    pub(in crate::reader) low: f64,
    pub(in crate::reader) high: f64,
}

#[derive(Debug, Clone)]
pub(in crate::reader) struct FaceSample {
    pub(in crate::reader) face: String,
    pub(in crate::reader) origin: [f64; 3],
    pub(in crate::reader) direction: [f64; 3],
}

#[derive(Debug, Clone)]
pub(in crate::reader) struct InputState {
    pub(in crate::reader) bodies: Vec<String>,
    pub(in crate::reader) samples: Vec<EdgeSample>,
    pub(in crate::reader) faces: Vec<FaceSample>,
}

pub(crate) struct State {
    pub(in crate::reader) input: InputState,
    faces: BTreeMap<String, Value>,
    live_faces: BTreeSet<String>,
    edges: BTreeMap<String, Value>,
    absent_edges: BTreeMap<String, String>,
    complete_vertices: bool,
    vertices: BTreeMap<String, Option<[f64; 3]>>,
    owners: BTreeMap<String, String>,
}
type EdgeIndex = (BTreeMap<String, Vec<usize>>, BTreeSet<String>);

pub(crate) struct Inputs<'a> {
    bundle: &'a Bundle<'a>,
    prefix: &'a str,
    mid: &'a str,
    sketch_planes: Mapping<BTreeMap<&'a str, Option<&'a Value>>>,
    snapshot: Option<Value>,
    creators: std::cell::OnceCell<BTreeMap<String, Vec<(usize, &'a str)>>>,
    edge_index: std::cell::OnceCell<EdgeIndex>,
    final_topology: Option<Value>,
    indices: BTreeSet<usize>,
    features: &'a [Value],
    body_features: Vec<usize>,
    provenance: std::cell::RefCell<Provenance<'a>>,
    pub(super) regions: std::cell::RefCell<super::regions::Recovery>,
    pub(super) profiles: std::cell::RefCell<
        BTreeMap<(String, String), super::refusal::Reading<super::selection::Profile>>,
    >,
    pub(super) sampling_report: std::cell::RefCell<super::Report>,
    assumed_states: std::cell::RefCell<BTreeSet<usize>>,
    pub(super) sketches: std::cell::RefCell<Vec<super::sketch::SolvedSketch>>,
    blend_states: std::cell::RefCell<BTreeMap<usize, Rc<InputState>>>,
}

fn rollback_indices(bundle: &Bundle<'_>, prefix: &str) -> Mapping<BTreeSet<usize>> {
    let index = bundle
        .json(&format!("{prefix}/bodydetails/index.json"))
        .map_err(|_| "bodydetails/index.json is missing or unreadable; fetch a new bundle")?;
    let entries = index
        .as_array()
        .or_else(|| index.get("indices").and_then(Value::as_array))
        .filter(|rows| rows.len() <= crate::archive::ROWS)
        .ok_or("the bodydetails index is missing or exceeds the rollback limit")?;
    let mut indices = BTreeSet::new();
    for entry in entries {
        let ordinal = if let Some(ordinal) = entry.as_u64() {
            usize::try_from(ordinal)
                .map_err(|_| "a rollback index exceeds this platform's range")?
        } else {
            entry
                .as_str()
                .and_then(split_extension)
                .filter(|(_, extension)| extension.eq_ignore_ascii_case("json"))
                .and_then(|(i, _)| i.parse::<usize>().ok())
                .ok_or("a rollback index has no integer or file name")?
        };
        if !indices.insert(ordinal) {
            return Err("the bodydetails index repeats a rollback index".into());
        }
    }
    Ok(indices)
}

fn sketch_planes<'a>(
    bundle: &'a Bundle<'_>,
    prefix: &str,
) -> Mapping<BTreeMap<&'a str, Option<&'a Value>>> {
    let path = format!("{prefix}/sketches.json");
    if !bundle.contains(&path) {
        return Ok(BTreeMap::new());
    }
    let response = bundle
        .json(&path)
        .map_err(|_| "the sketch attachment response is unreadable")?;
    let mut index = BTreeMap::new();
    for row in rows(response, "sketches")? {
        let Some(native) = row.get("featureId").and_then(Value::as_str) else {
            continue;
        };
        cadmpeg_core::decode::insert_unique(&mut index, native, row);
    }
    Ok(index)
}

impl<'a> Inputs<'a> {
    pub(crate) fn new(
        bundle: &'a Bundle<'a>,
        prefix: &'a str,
        mid: &'a str,
        features: &'a [Value],
        report: &mut super::Report,
    ) -> Self {
        let path = format!("{prefix}/featurescript.json");
        let snapshot = if bundle.contains(&path) {
            match bundle
                .json(&path)
                .map_err(|e| e.to_string())
                .and_then(super::snapshot::read)
            {
                Ok(snapshot) => Some(snapshot),
                Err(reason) => {
                    report.push_coded(
                        &path,
                        crate::loss::OnshapeLossCode::SnapshotUnreadable,
                        format!("{reason}; used the legacy responses"),
                    );
                    None
                }
            }
        } else {
            None
        };
        let final_topology =
            snapshot
                .as_ref()
                .and_then(|snapshot| match super::snapshot::topology(snapshot) {
                    Ok(topology) => Some(topology),
                    Err(reason) => {
                        report.push_coded(
                            &path,
                            crate::loss::OnshapeLossCode::SnapshotUnreadable,
                            format!("{reason}; used the legacy rollback responses for topology"),
                        );
                        None
                    }
                });
        let indices = rollback_indices(bundle, prefix).unwrap_or_else(|reason| {
            report.push_coded(
                "bodydetails index",
                crate::loss::OnshapeLossCode::RecordMalformed,
                format!(
                    "{reason}; features that need rollback topology keep the final STEP geometry"
                ),
            );
            BTreeSet::new()
        });
        Self {
            bundle,
            prefix,
            mid,
            indices,
            snapshot,
            creators: std::cell::OnceCell::new(),
            edge_index: std::cell::OnceCell::new(),
            final_topology,
            sketch_planes: sketch_planes(bundle, prefix),
            features,
            body_features: features
                .iter()
                .enumerate()
                .filter(|(_, feature)| {
                    !matches!(
                        feature.get("featureType").and_then(Value::as_str),
                        Some("newSketch" | "assignVariable")
                    ) && !super::variables::is_reference(feature)
                        && feature.get("suppressed").and_then(Value::as_bool) != Some(true)
                        && feature.get("parentSuppressed").and_then(Value::as_bool) != Some(true)
                })
                .map(|(ordinal, _)| ordinal)
                .collect(),
            provenance: std::cell::RefCell::default(),
            regions: std::cell::RefCell::default(),
            profiles: std::cell::RefCell::default(),
            sampling_report: std::cell::RefCell::default(),
            assumed_states: std::cell::RefCell::default(),
            sketches: std::cell::RefCell::default(),
            blend_states: std::cell::RefCell::default(),
        }
    }

    pub(super) fn variable_value(
        &self,
        name: &str,
        dimension: super::expression::Dimension,
    ) -> Option<f64> {
        let value = self.snapshot.as_ref()?.get("variables")?.get(name)?;
        let value = value
            .as_f64()
            .or_else(|| value.get("value").and_then(Value::as_f64))?;
        let factor = if dimension == super::expression::Dimension::Length {
            MM_PER_METRE
        } else {
            1.0
        };
        let value = value * factor;
        value.is_finite().then_some(value)
    }

    pub(crate) fn sketch_plane(&self, native: &str) -> Mapping<Option<Value>> {
        let snapshot = self
            .snapshot
            .as_ref()
            .and_then(|s| s.get("sketchPlanes"))
            .and_then(|s| s.get(native))
            .filter(|v| !v.is_null())
            .map(snapshot_plane);
        let (unread, filled) = match snapshot {
            Some(Ok((plane, None))) => return Ok(Some(plane)),
            Some(Ok((plane, Some(reason)))) => (reason, Some(plane)),
            Some(Err(reason)) => (reason, None),
            None => return self.legacy_sketch_plane(native),
        };
        let charge = |detail: String| {
            self.sampling_report.borrow_mut().push_coded(
                native,
                crate::loss::OnshapeLossCode::SnapshotUnreadable,
                detail,
            );
        };
        match (self.legacy_sketch_plane(native), filled) {
            (Ok(Some(plane)), _) => {
                charge(format!("{unread}; used the legacy sketch attachment"));
                Ok(Some(plane))
            }
            (_, Some(plane)) => {
                charge(format!("{unread}; read each omitted coordinate as 0"));
                Ok(Some(plane))
            }
            _ => {
                charge(format!("{unread}; used the support face frame"));
                Ok(None)
            }
        }
    }

    pub(in crate::reader) fn feature_record(&self, native: &str) -> Option<(usize, &Value)> {
        self.features
            .iter()
            .enumerate()
            .find(|(_, feature)| feature.get("featureId").and_then(Value::as_str) == Some(native))
    }

    pub(crate) fn plane_sketch_attachment(&self, plane: &str) -> Mapping<Option<Value>> {
        for feature in self.features {
            if super::sketch::plane_feature(feature).as_deref() != Some(plane) {
                continue;
            }
            if let Some(stored) = feature.get("plane") {
                return Ok(Some(stored.clone()));
            }
            let Some(sketch) = feature.get("featureId").and_then(Value::as_str) else {
                continue;
            };
            if let Some(stored) = self.sketch_plane(sketch)? {
                return Ok(Some(stored));
            }
        }
        Ok(None)
    }

    fn legacy_sketch_plane(&self, native: &str) -> Mapping<Option<Value>> {
        let index = self.sketch_planes.as_ref().map_err(Clone::clone)?;
        match index.get(native) {
            None => Ok(None),
            Some(None) => Err("the sketch attachment identity repeats".into()),
            Some(Some(row)) => super::planes::sketch_plane(row).map(Some),
        }
    }

    pub(crate) fn sketch_entities(&self, sketch: &str) -> Mapping<&[Value]> {
        let sketch = self
            .features
            .iter()
            .find(|feature| feature.get("featureId").and_then(Value::as_str) == Some(sketch))
            .ok_or("the region's source sketch is missing")?;
        rows(sketch, "entities")
    }

    pub(crate) fn sketch_entity(&self, sketch: &str, entity: &str) -> Mapping<&Value> {
        self.sketch_entities(sketch)?
            .iter()
            .find(|source| source.get("entityId").and_then(Value::as_str) == Some(entity))
            .ok_or_else(|| "the region's source sketch entity is missing".into())
    }

    pub(crate) fn load(&self, ordinal: usize, feature: &Value) -> Mapping<State> {
        if !self.indices.contains(&ordinal) {
            if let Some(response) = &self.final_topology {
                if self.body_features.iter().any(|&later| later >= ordinal)
                    && self.assumed_states.borrow_mut().insert(ordinal)
                {
                    self.sampling_report.borrow_mut().push_coded(
                        feature
                            .get("featureId")
                            .and_then(Value::as_str)
                            .unwrap_or("feature"),
                        crate::loss::OnshapeLossCode::SnapshotInputStateAssumed,
                        format!(
                            "no rollback response for index {ordinal}; the state before this feature was read as the final snapshot topology"
                        ),
                    );
                }
                let mut state = load_response(
                    response,
                    ordinal,
                    feature,
                    &mut self.sampling_report.borrow_mut(),
                )?;
                // The snapshot does not state the body of a vertex or an edge.
                state.owners.clear();
                return Ok(state);
            }
            return Err(format!(
                "bodydetails for rollback index {ordinal} is missing"
            ));
        }
        let mut report = self
            .sampling_report
            .try_borrow_mut()
            .map_err(|_| "edge sampling report is already in use")?;
        let mut state = load(
            self.bundle,
            self.prefix,
            ordinal,
            self.mid,
            feature,
            &mut report,
        )?;
        let mut missing = BTreeSet::new();
        for parameter in optional_rows(feature, "parameters").unwrap_or_default() {
            for query in optional_rows(parameter, "queries").unwrap_or_default() {
                for native in optional_rows(query, "deterministicIds").unwrap_or_default() {
                    let Some(native) = native.as_str() else {
                        continue;
                    };
                    if state.edges.contains_key(native)
                        || state.faces.contains_key(native)
                        || state.vertices.contains_key(native)
                        || state.input.bodies.iter().any(|body| body == native)
                    {
                        continue;
                    }
                    missing.insert(native);
                }
            }
        }
        if !missing.is_empty() {
            let (by_edge, sketch_entities) = self.edge_index.get_or_init(|| {
                let mut by_edge = BTreeMap::<String, Vec<usize>>::new();
                for &at in &self.indices {
                    let Ok(response) = self
                        .bundle
                        .json(&format!("{}/bodydetails/{at}.json", self.prefix))
                    else {
                        continue;
                    };
                    if crate::archive::microversion(response, "microversionId", self.mid).is_err() {
                        continue;
                    }
                    for body in optional_rows(response, "bodies").unwrap_or_default() {
                        for edge in body
                            .get("edges")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                        {
                            if let Some(id) = edge.get("id").and_then(Value::as_str) {
                                let states = by_edge.entry(id.to_owned()).or_default();
                                if states.last() != Some(&at) {
                                    states.push(at);
                                }
                            }
                        }
                    }
                }
                let sketch_entities = self
                    .features
                    .iter()
                    .filter(|feature| {
                        feature.get("featureType").and_then(Value::as_str) == Some("newSketch")
                    })
                    .flat_map(|feature| {
                        feature
                            .get("entities")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                    })
                    .filter_map(|entity| entity.get("entityId").and_then(Value::as_str))
                    .map(str::to_owned)
                    .collect();
                (by_edge, sketch_entities)
            });
            for native in missing {
                let found = by_edge.get(native).map_or(&[][..], Vec::as_slice);
                let sketch = sketch_entities.contains(native);
                state.absent_edges.insert(
                    native.to_owned(),
                    absent_edge_case(ordinal, found, sketch).to_owned(),
                );
            }
        }
        if matches!(
            feature.get("featureType").and_then(Value::as_str),
            Some("fillet" | "chamfer")
        ) {
            self.blend_states
                .borrow_mut()
                .insert(ordinal, Rc::new(state.input.clone()));
        }
        Ok(state)
    }

    pub(in crate::reader) fn input_state(
        &self,
        ordinal: usize,
        feature: &Value,
    ) -> Option<Rc<InputState>> {
        if let Some(state) = self.blend_states.borrow().get(&ordinal) {
            return Some(state.clone());
        }
        self.load(ordinal, feature)
            .ok()
            .map(|state| Rc::new(state.input))
    }

    pub(crate) fn producer(
        &self,
        ordinal: usize,
        native: &str,
        kind: OperandKind,
    ) -> Mapping<String> {
        if let Some(created) = self.snapshot.as_ref().and_then(super::snapshot::creations) {
            let creators = self.creators.get_or_init(|| {
                let mut index = BTreeMap::<String, Vec<_>>::new();
                for (i, feature) in self.features.iter().enumerate() {
                    let Some(id) = feature.get("featureId").and_then(Value::as_str) else {
                        continue;
                    };
                    let Some(ids) = created.get(id).and_then(Value::as_array) else {
                        continue;
                    };
                    for entity in ids.iter().filter_map(Value::as_str) {
                        let entries = index.entry(entity.to_owned()).or_default();
                        if entries.last() != Some(&(i, id)) {
                            entries.push((i, id));
                        }
                    }
                }
                index
            });
            if let Some(entries) = creators.get(native) {
                if let [(i, producer), rest @ ..] = entries.as_slice() {
                    if *i < ordinal && rest.first().is_none_or(|(j, _)| *j >= ordinal) {
                        return Ok((*producer).to_owned());
                    }
                }
            }
        }
        let mut provenance = self
            .provenance
            .try_borrow_mut()
            .map_err(|_| "feature dependency provenance is already in use")?;
        if let Some((index, reason)) = &provenance.failed {
            if ordinal >= *index {
                return Err(reason.clone());
            }
        }
        if provenance.through.is_none_or(|through| through < ordinal) {
            let lower = provenance
                .through
                .map_or(std::ops::Bound::Unbounded, std::ops::Bound::Excluded);
            for index in self
                .indices
                .range((lower, std::ops::Bound::Included(ordinal)))
            {
                let response: &'a Value = self
                    .bundle
                    .json(&format!("{}/bodydetails/{index}.json", self.prefix))
                    .map_err(|_| "feature dependency rollback is unreadable")?;
                let current = match operands(response) {
                    Ok(current) => current,
                    Err(reason) => {
                        provenance.failed = Some((*index, reason.clone()));
                        return Err(reason);
                    }
                };
                provenance.observe(*index, current)?;
            }
        }
        let history = provenance
            .history
            .get(&kind)
            .and_then(|by_id| by_id.get(native))
            .ok_or("feature dependency topology id has no rollback producer")?;
        let position = history.partition_point(|transition| transition.at <= ordinal);
        let interval = position
            .checked_sub(1)
            .and_then(|at| history.get(at))
            .and_then(|transition| transition.interval.clone())
            .ok_or("feature dependency topology producer is unresolved")?;
        let first = self
            .body_features
            .partition_point(|feature| *feature < interval.start);
        let end = self
            .body_features
            .partition_point(|feature| *feature < interval.end);
        let candidates = self
            .body_features
            .get(first..end)
            .ok_or("feature dependency rollback range is unresolved")?;
        let [producer] = candidates else {
            return Err(if candidates.is_empty() {
                "feature dependency topology producer is unresolved"
            } else {
                "feature dependency topology producer is ambiguous"
            }
            .into());
        };
        Ok(text(
            self.features
                .get(*producer)
                .ok_or("feature dependency producer is missing")?,
            "featureId",
        )?
        .to_owned())
    }

    pub(crate) fn created_before(&self, creator: &str, later: &str) -> bool {
        let position = |native: &str| {
            let mut at = self.features.iter().enumerate().filter(|(_, feature)| {
                feature.get("featureId").and_then(Value::as_str) == Some(native)
            });
            match (at.next(), at.next()) {
                (Some((index, _)), None) => Some(index),
                _ => None,
            }
        };
        match (position(creator), position(later)) {
            (Some(creator), Some(later)) => {
                creator < later && self.body_features.binary_search(&creator).is_ok()
            }
            _ => false,
        }
    }

    pub(crate) fn unique_feature(&self, native: &str, ordinal: usize) -> Mapping<()> {
        if self
            .features
            .iter()
            .take(ordinal)
            .filter(|feature| feature.get("featureId").and_then(Value::as_str) == Some(native))
            .count()
            != 1
        {
            return Err("the feature dependency producer id is missing or ambiguous".into());
        }
        Ok(())
    }

    pub(crate) fn solid_parts(&self, ordinal: usize) -> Mapping<BTreeMap<String, Option<String>>> {
        let parts = self.parts(ordinal)?;
        let response = self
            .bundle
            .json(&format!("{}/bodydetails/{ordinal}.json", self.prefix))
            .map_err(|_| "the whole-studio rollback snapshot is unreadable")?;
        for body in rows(response, "bodies")? {
            if !is_free_solid(body)? {
                return Err("the whole-studio selection contains an unresolved or non-solid body; select a studio of separate solids".into());
            }
            text(body, "id")?;
        }
        Ok(parts)
    }

    pub(super) fn symmetric_caps(
        &self,
        ordinal: usize,
        sketch: Option<super::sketch::SketchFrame>,
        depth: f64,
    ) -> Mapping<bool> {
        let Some(sketch) = sketch else {
            return Ok(false);
        };
        let normal = unit(sketch.normal)?;
        let body_index = ordinal
            .checked_add(1)
            .ok_or("body detail ordinal overflow")?;
        let path = format!("{}/bodydetails/{body_index}.json", self.prefix);
        let Ok(response) = self.bundle.json(&path) else {
            return Ok(false);
        };
        let mut offsets = Vec::new();
        for body in rows(response, "bodies")? {
            for face in rows(body, "faces")? {
                if face["surface"]["type"].as_str() != Some("PLANE") {
                    continue;
                }
                let Some(frame) = face_sample("", face) else {
                    continue;
                };
                if cross(unit(frame.direction)?, normal)
                    .iter()
                    .all(|v| v.abs() <= PROFILE_NORMAL_PARALLEL_TOLERANCE)
                {
                    offsets.push(
                        sub(frame.origin, sketch.origin)
                            .into_iter()
                            .zip(normal)
                            .map(|(a, b)| a * b)
                            .sum::<f64>(),
                    );
                }
            }
        }
        offsets.sort_by(f64::total_cmp);
        offsets.dedup_by(|a, b| (*a - *b).abs() <= PROFILE_PLANE_OFFSET_TOLERANCE_MM);
        let [below, above] = offsets.as_slice() else {
            return Ok(false);
        };
        if [below + depth / 2.0, above - depth / 2.0]
            .iter()
            .any(|gap| gap.abs() > PROFILE_PLANE_OFFSET_TOLERANCE_MM)
        {
            return Err("SYMMETRIC endBound stored caps contradict depth as the total distance between caps centred on the sketch plane".into());
        }
        Ok(true)
    }

    pub(crate) fn solid_parts_across(&self, ordinal: usize) -> Mapping<(Parts, Parts)> {
        let others = |at: usize| -> Mapping<BTreeMap<String, String>> {
            let response = self
                .bundle
                .json(&format!("{}/bodydetails/{at}.json", self.prefix))
                .map_err(|_| "the whole-studio rollback snapshot is unreadable")?;
            let mut others = BTreeMap::new();
            for body in rows(response, "bodies")? {
                let kind = text(body, "type")?;
                let consumed = consumed_by_composite(body)?;
                if !is_free_solid(body)? {
                    others.insert(text(body, "id")?.to_owned(), format!("{kind}/{consumed}"));
                }
            }
            Ok(others)
        };
        let after_ordinal = ordinal
            .checked_add(1)
            .ok_or("the derived rollback index overflows")?;
        if others(ordinal)? != others(after_ordinal)? {
            return Err("the derived feature changes a body that is not a free solid".into());
        }
        Ok((self.parts(ordinal)?, self.parts(after_ordinal)?))
    }

    pub(in crate::reader) fn frozen(&self, ordinal: usize) -> Mapping<Value> {
        let parts = self.solid_parts(ordinal)?;
        if parts.is_empty() {
            return Err("the custom feature rollback has no solid bodies".into());
        }
        self.bundle
            .json(&format!("{}/bodydetails/{ordinal}.json", self.prefix))
            .cloned()
            .map_err(|_| "the custom feature rollback is unreadable".into())
    }

    pub(crate) fn parts(&self, ordinal: usize) -> Mapping<BTreeMap<String, Option<String>>> {
        if !self.indices.contains(&ordinal) {
            return Err(format!(
                "bodydetails for rollback index {ordinal} is missing"
            ));
        }
        let response = self
            .bundle
            .json(&format!("{}/bodydetails/{ordinal}.json", self.prefix))
            .map_err(|_| {
                format!("bodydetails for rollback index {ordinal} is missing or unreadable")
            })?;
        crate::archive::microversion(response, "microversionId", self.mid)?;
        let mut parts = BTreeMap::new();
        for body in rows(response, "bodies")? {
            if !is_free_solid(body)? {
                continue;
            }
            let name = body
                .pointer("/properties/name")
                .and_then(Value::as_str)
                .filter(|name| !name.trim().is_empty())
                .map(str::to_owned);
            if parts.insert(text(body, "id")?.to_owned(), name).is_some() {
                return Err("bodydetails repeats a body id".into());
            }
        }
        Ok(parts)
    }
}

fn consumed_by_composite(body: &Value) -> Mapping<bool> {
    body.get("consumedByComposite").map_or(Ok(false), |value| {
        value
            .as_bool()
            .ok_or_else(|| "a body does not state whether a composite consumed it".into())
    })
}

fn is_free_solid(body: &Value) -> Mapping<bool> {
    let solid = body.get("type").and_then(Value::as_str) == Some("SOLID");
    Ok(!consumed_by_composite(body)? && solid)
}

struct Operand<'a> {
    record: &'a Value,
    boundary: Vec<(&'a str, usize)>,
}

const F64_EXACT_INTEGER_LIMIT: u64 = 9_007_199_254_740_992;
const ELLIPSE_CLOSED_RELATIVE: f64 = 1e-9;
const ELLIPSE_TANGENT_ALIGNMENT_TOLERANCE: f64 = 1e-9;

fn stored_equal(first: &Value, second: &Value) -> bool {
    if std::ptr::eq(first, second) {
        return true;
    }
    match (first, second) {
        (Value::Number(first), Value::Number(second)) => {
            if first == second {
                return true;
            }
            if first.is_f64() == second.is_f64() {
                return false;
            }
            let integer = if first.is_f64() { second } else { first };
            let magnitude = integer
                .as_u64()
                .or_else(|| integer.as_i64().map(i64::unsigned_abs));
            magnitude.is_some_and(|value| value <= F64_EXACT_INTEGER_LIMIT)
                && first.as_f64() == second.as_f64()
        }
        (Value::Array(first), Value::Array(second)) => {
            first.len() == second.len()
                && first
                    .iter()
                    .zip(second)
                    .all(|(first, second)| stored_equal(first, second))
        }
        (Value::Object(first), Value::Object(second)) => {
            first.len() == second.len()
                && first.iter().all(|(key, value)| {
                    second
                        .get(key)
                        .is_some_and(|other| stored_equal(value, other))
                })
        }
        _ => first == second,
    }
}

impl PartialEq for Operand<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.boundary == other.boundary && stored_equal(self.record, other.record)
    }
}

type Parts = BTreeMap<String, Option<String>>;

type Operands<'a> = BTreeMap<OperandKind, BTreeMap<&'a str, Operand<'a>>>;

struct Transition {
    at: usize,
    interval: Option<std::ops::Range<usize>>,
}

#[derive(Default)]
struct Provenance<'a> {
    through: Option<usize>,
    previous: Operands<'a>,
    history: BTreeMap<OperandKind, BTreeMap<&'a str, Vec<Transition>>>,
    failed: Option<(usize, String)>,
}

impl<'a> Provenance<'a> {
    fn observe(&mut self, at: usize, mut current: Operands<'a>) -> Mapping<()> {
        for (kind, previous) in &self.previous {
            for native in previous.keys() {
                if current
                    .get(kind)
                    .and_then(|values| values.get(*native))
                    .is_none()
                {
                    self.history
                        .entry(*kind)
                        .or_default()
                        .entry(*native)
                        .or_default()
                        .push(Transition { at, interval: None });
                }
            }
        }
        for kind in [OperandKind::Edge, OperandKind::Face, OperandKind::Body] {
            let Some(values) = current.get_mut(&kind) else {
                continue;
            };
            for (native, value) in values {
                for (edge, revision) in &mut value.boundary {
                    *revision = self
                        .history
                        .get(&OperandKind::Edge)
                        .and_then(|edges| edges.get(*edge))
                        .and_then(|changes| changes.last())
                        .ok_or("feature dependency boundary has no stored edge revision")?
                        .at;
                }
                if self
                    .previous
                    .get(&kind)
                    .and_then(|values| values.get(*native))
                    != Some(value)
                {
                    self.history
                        .entry(kind)
                        .or_default()
                        .entry(*native)
                        .or_default()
                        .push(Transition {
                            at,
                            interval: Some(self.through.unwrap_or(0)..at),
                        });
                }
            }
        }
        self.previous = current;
        self.through = Some(at);
        Ok(())
    }
}

fn operands(response: &Value) -> Mapping<Operands<'_>> {
    let mut result = Operands::new();
    let mut insert = |kind, native, record, boundary| -> Mapping<()> {
        if result
            .entry(kind)
            .or_default()
            .insert(native, Operand { record, boundary })
            .is_some()
        {
            return Err("feature dependency topology id repeats within its kind".into());
        }
        Ok(())
    };
    for body in rows(response, "bodies")? {
        insert(OperandKind::Body, text(body, "id")?, body, Vec::new())?;
        let mut edges = BTreeMap::new();
        for edge in optional_rows(body, "edges")? {
            let native = text(edge, "id")?;
            if edges.insert(native, edge).is_some() {
                return Err("feature dependency topology repeats an edge".into());
            }
            insert(OperandKind::Edge, native, edge, Vec::new())?;
        }
        for face in optional_rows(body, "faces")? {
            let mut boundary = BTreeMap::new();
            for row in optional_rows(face, "loops")? {
                for coedge in optional_rows(row, "coedges")? {
                    let native = text(coedge, "edgeId")?;
                    if !edges.contains_key(native) {
                        return Err("feature dependency boundary edge is unresolved".into());
                    }
                    boundary.insert(native, 0usize);
                }
            }
            insert(
                OperandKind::Face,
                text(face, "id")?,
                face,
                boundary.into_iter().collect(),
            )?;
        }
    }
    Ok(result)
}

fn absent_edge_case(ordinal: usize, states: &[usize], sketch: bool) -> &'static str {
    if ordinal
        .checked_add(1)
        .is_some_and(|next| states.contains(&next))
    {
        "feature own result"
    } else if states.iter().any(|&at| at > ordinal) {
        "later state"
    } else if states.iter().any(|&at| at < ordinal) {
        "earlier state only"
    } else if sketch {
        "sketch edge"
    } else {
        "no captured state"
    }
}

fn load(
    bundle: &Bundle,
    prefix: &str,
    ordinal: usize,
    mid: &str,
    feature: &Value,
    report: &mut super::Report,
) -> Mapping<State> {
    let response = bundle
        .json(&format!("{prefix}/bodydetails/{ordinal}.json"))
        .map_err(|_| {
            format!("bodydetails for rollback index {ordinal} is missing or unreadable")
        })?;
    crate::archive::microversion(response, "microversionId", mid)?;
    load_response(response, ordinal, feature, report)
}

fn load_response(
    response: &Value,
    ordinal: usize,
    feature: &Value,
    report: &mut super::Report,
) -> Mapping<State> {
    let mut faces = BTreeMap::new();
    let mut live_faces = BTreeSet::new();
    let mut edges = BTreeMap::new();
    let mut bodies = BTreeSet::new();
    let mut vertices = BTreeMap::new();
    let mut owners = BTreeMap::new();
    let mut complete_vertices = true;
    let mut samples = Vec::new();
    for body in rows(response, "bodies")? {
        if !bodies.insert(text(body, "id")?.to_owned()) {
            return Err("bodydetails repeats a body id".into());
        }
        let consumed = consumed_by_composite(body)?;
        for face in optional_rows(body, "faces")? {
            let face_id = text(face, "id")?;
            if faces.insert(face_id.to_owned(), face.clone()).is_some() {
                return Err("bodydetails repeats a face id".into());
            }
            if !consumed {
                live_faces.insert(face_id.to_owned());
            }
        }
        let mut body_vertices = BTreeSet::new();
        for vertex in optional_rows(body, "vertices")? {
            let vertex_id = text(vertex, "id")?;
            owners.insert(vertex_id.to_owned(), text(body, "id")?.to_owned());
            let at = vertex
                .get("point")
                .and_then(|at| vector(at, MM_PER_METRE).ok());
            if vertices.insert(vertex_id.to_owned(), at).is_some()
                || !body_vertices.insert(vertex_id.to_owned())
            {
                return Err("bodydetails repeats an input vertex id".into());
            }
        }
        if vertices.len() > crate::archive::ROWS {
            return Err("bodydetails exceeds the vertex limit".into());
        }
        for edge in optional_rows(body, "edges")? {
            owners.insert(text(edge, "id")?.to_owned(), text(body, "id")?.to_owned());
            complete_vertices &=
                edge.get("vertices")
                    .and_then(Value::as_array)
                    .is_some_and(|ids| {
                        ids.len() <= 2
                            && ids
                                .iter()
                                .all(|id| id.as_str().is_some_and(|id| body_vertices.contains(id)))
                    });
            if edges
                .insert(text(edge, "id")?.to_owned(), edge.clone())
                .is_some()
            {
                return Err("bodydetails repeats an edge id".into());
            }
        }
        if faces.len() > crate::archive::ROWS || edges.len() > crate::archive::ROWS {
            return Err("bodydetails exceeds the topology limit".into());
        }
    }
    let mut edge_faces: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
    for face in faces.values() {
        for lp in rows(face, "loops")? {
            for coedge in rows(lp, "coedges")? {
                let edge = text(coedge, "edgeId")?;
                if !edges.contains_key(edge) {
                    return Err("a face loop refers to a missing input edge".into());
                }
                let adjacent = edge_faces.entry(edge).or_default();
                if adjacent
                    .last()
                    .is_none_or(|prev| !std::ptr::eq(*prev, face))
                {
                    adjacent.push(face);
                }
            }
        }
    }
    for (edge_id, edge) in &edges {
        let adjacent = edge_faces
            .get(edge_id.as_str())
            .map_or(&[][..], Vec::as_slice);
        match sample_with_adjacent(edge, adjacent) {
            Ok(sample) => samples.push(sample),
            Err(reason) => report.push_coded(
                edge_id,
                crate::loss::OnshapeLossCode::EdgeGeometryUnsampled,
                format!("rollback index {ordinal}: {reason}; omitted the edge geometry sample"),
            ),
        }
    }
    text(feature, "featureId")?;
    let faces_sampled = faces
        .iter()
        .filter_map(|(id, face)| {
            if face.get("surface").is_some_and(|surface| {
                surface.get("type").and_then(Value::as_str) == Some("CYLINDER")
            }) {
                let (code, message) = if face["surface"].get("axis").is_some() {
                    (
                        crate::loss::OnshapeLossCode::CylinderAxisAssumed,
                        "the cylinder axis is read from the `axis` field, which no recorded sample settles",
                    )
                } else {
                    (
                        crate::loss::OnshapeLossCode::CylinderAxisMissing,
                        "cylinder surface axis is missing; omitted the face witness direction",
                    )
                };
                report.push_coded(
                    id,
                    code,
                    format!("rollback index {ordinal}: {message}"),
                );
            }
            face_sample(id, face)
        })
        .collect();
    Ok(State {
        input: InputState {
            bodies: bodies.into_iter().collect(),
            samples,
            faces: faces_sampled,
        },
        faces,
        live_faces,
        edges,
        absent_edges: BTreeMap::new(),
        complete_vertices,
        vertices,
        owners,
    })
}

pub(super) fn cylinder_axis_frame(surface: &Value) -> Mapping<([f64; 3], [f64; 3])> {
    if text(surface, "type")? != "CYLINDER" {
        return Err("the selected axis face is not cylindrical".into());
    }
    Ok((
        vector(
            surface
                .get("origin")
                .ok_or("the cylinder origin is missing")?,
            MM_PER_METRE,
        )?,
        unit(vector(
            surface.get("axis").ok_or("the cylinder axis is missing")?,
            1.0,
        )?)?,
    ))
}

fn face_sample(id: &str, face: &Value) -> Option<FaceSample> {
    let surface = face.get("surface")?;
    let (origin, direction) = match text(surface, "type").ok()? {
        "PLANE" => (
            vector(surface.get("origin")?, MM_PER_METRE).ok()?,
            unit(vector(surface.get("normal")?, 1.0).ok()?).ok()?,
        ),
        "CYLINDER" => cylinder_axis_frame(surface).ok()?,
        _ => return None,
    };
    Some(FaceSample {
        face: id.to_owned(),
        origin,
        direction,
    })
}

fn sample_with_faces(edge: &Value, faces: &BTreeMap<String, Value>) -> Mapping<EdgeSample> {
    sample(edge).or_else(|reason| {
        if edge.pointer("/curve/type").and_then(Value::as_str) != Some("ICURVE") {
            return Err(reason);
        }
        let edge_id = text(edge, "id").map_err(|_| reason.clone())?;
        let adjacent: Vec<_> = faces
            .values()
            .filter(|face| {
                face.get("loops")
                    .and_then(Value::as_array)
                    .is_some_and(|loops| {
                        loops.iter().any(|lp| {
                            lp.get("coedges")
                                .and_then(Value::as_array)
                                .is_some_and(|coedges| {
                                    coedges.iter().any(|coedge| {
                                        coedge.get("edgeId").and_then(Value::as_str)
                                            == Some(edge_id)
                                    })
                                })
                        })
                    })
            })
            .collect();
        intersection_sample_with_adjacent(edge, &adjacent).ok_or(reason)
    })
}

fn sample_with_adjacent(edge: &Value, adjacent: &[&Value]) -> Mapping<EdgeSample> {
    sample(edge).or_else(|reason| intersection_sample_with_adjacent(edge, adjacent).ok_or(reason))
}

fn intersection_sample_with_adjacent(edge: &Value, adjacent: &[&Value]) -> Option<EdgeSample> {
    if edge.pointer("/curve/type")?.as_str()? != "ICURVE" {
        return None;
    }
    let [first, second] = adjacent else {
        return None;
    };
    let normal = |face: &Value, point: [f64; 3]| -> Option<[f64; 3]> {
        let surface = face.get("surface")?;
        match text(surface, "type").ok()? {
            "PLANE" => unit(vector(surface.get("normal")?, 1.0).ok()?).ok(),
            "CYLINDER" => {
                let (origin, axis) = cylinder_axis_frame(surface).ok()?;
                let offset = sub(point, origin);
                let along = (0..3).map(|i| offset[i] * axis[i]).sum::<f64>();
                unit([0, 1, 2].map(|i| offset[i] - along * axis[i])).ok()
            }
            _ => None,
        }
    };
    let geometry = edge.get("geometry")?;
    let start = vector(geometry.get("startPoint")?, MM_PER_METRE).ok()?;
    let mid = vector(geometry.get("midPoint")?, MM_PER_METRE).ok()?;
    let start_tangent = unit(cross(normal(first, start)?, normal(second, start)?)).ok()?;
    let stated = unit(vector(geometry.get("startVector")?, 1.0).ok()?).ok()?;
    let alignment = (0..3).map(|i| stated[i] * start_tangent[i]).sum::<f64>();
    if alignment.abs() < 1.0 - PROFILE_NORMAL_PARALLEL_TOLERANCE {
        return None;
    }
    let tangent = unit(cross(normal(first, mid)?, normal(second, mid)?)).ok()?;
    let mut line = edge.clone();
    line["curve"] = json!({"type":"LINE","direction":point(tangent)});
    let mut result = sample(&line).ok()?;
    result.tangent = tangent.map(|v| if alignment < 0.0 { -v } else { v });
    Some(result)
}

fn sample(edge: &Value) -> Mapping<EdgeSample> {
    let curve = edge
        .get("curve")
        .ok_or("the input edge has no analytic curve")?;
    let geometry = edge
        .get("geometry")
        .ok_or("the input edge has no geometric data")?;
    let mid = vector(
        geometry.get("midPoint").ok_or("edge midpoint is missing")?,
        MM_PER_METRE,
    )?;
    let start = vector(
        geometry.get("startPoint").ok_or("edge start is missing")?,
        MM_PER_METRE,
    )?;
    let end = vector(
        geometry.get("endPoint").ok_or("edge end is missing")?,
        MM_PER_METRE,
    )?;
    let tangent = match text(curve, "type")? {
        "LINE" => unit(vector(
            curve.get("direction").ok_or("line direction is missing")?,
            1.0,
        )?)?,
        "CIRCLE" => {
            let center = vector(
                curve.get("origin").ok_or("circle center is missing")?,
                MM_PER_METRE,
            )?;
            let axis = unit(vector(
                curve
                    .get("normal")
                    .or_else(|| curve.get("direction"))
                    .ok_or("circle axis is missing")?,
                1.0,
            )?)?;
            let ccw = unit(cross(axis, sub(mid, center)))?;
            let forward = conic_forward(
                "circle",
                geometry,
                [start, mid, end, center],
                false,
                || unit(cross(axis, sub(start, center))),
                || {
                    let u = unit(sub(start, center))?;
                    let v = cross(axis, u);
                    let angle = |point: [f64; 3]| {
                        let offset = sub(point, center);
                        dot(offset, v).atan2(dot(offset, u))
                    };
                    Ok((0.0, angle(mid), angle(end)))
                },
            )?;
            if forward {
                ccw
            } else {
                ccw.map(|v| -v)
            }
        }
        "ELLIPSE" => {
            let center = vector(
                curve.get("origin").ok_or("ellipse center is missing")?,
                MM_PER_METRE,
            )?;
            let normal = unit(vector(
                curve.get("normal").ok_or("ellipse normal is missing")?,
                1.0,
            )?)?;
            let major = unit(vector(
                curve
                    .get("majorAxis")
                    .ok_or("ellipse major axis is missing")?,
                1.0,
            )?)?;
            let radius = |key: &str| {
                super::number(curve, key)
                    .ok()
                    .filter(|r| *r > 0.0)
                    .map(|r| r * MM_PER_METRE)
                    .ok_or_else(|| format!("ellipse {key} is missing or not positive"))
            };
            let (a, b) = (radius("majorRadius")?, radius("minorRadius")?);
            let minor = cross(normal, major);
            let local = |point: [f64; 3]| {
                let offset = sub(point, center);
                (dot(offset, major), dot(offset, minor))
            };
            let (x, y) = local(mid);
            let forward = conic_forward(
                "ellipse",
                geometry,
                [start, mid, end, center],
                true,
                || {
                    let (sx, sy) = local(start);
                    unit([0, 1, 2].map(|i| -a * sy / b * major[i] + b * sx / a * minor[i]))
                },
                || {
                    let angle = |(px, py): (f64, f64)| (py / b).atan2(px / a);
                    Ok((angle(local(start)), angle((x, y)), angle(local(end))))
                },
            )?;
            let sense = if forward { 1.0 } else { -1.0 };
            let (along_major, along_minor) = (-sense * a * y / b, sense * b * x / a);
            unit([0, 1, 2].map(|i| along_major * major[i] + along_minor * minor[i]))?
        }
        other => {
            let mut stored: Vec<&str> = curve
                .as_object()
                .map(|fields| fields.keys().map(String::as_str).collect())
                .unwrap_or_default();
            stored.sort_unstable();
            return Err(format!(
                "{other} input edges have no tangent rule; the stored curve fields are [{}]; the exporter must store an analytic carrier or spline degree, knots, control points and weights; sample points alone do not define the curve",
                stored.join(", ")
            ));
        }
    };
    Ok(EdgeSample {
        edge: text(edge, "id")?.to_owned(),
        interior: mid,
        start,
        end,
        tangent,
        vertices: match edge
            .get("vertices")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
        {
            Some([start, end]) => start
                .as_str()
                .zip(end.as_str())
                .map(|(start, end)| [start.to_owned(), end.to_owned()]),
            _ => None,
        },
    })
}

impl State {
    pub(crate) fn body_scope(&self, feature: &Value) -> Mapping<()> {
        self.body_scope_key(feature, "booleanScope")
    }

    pub(crate) fn body_scope_key(&self, feature: &Value, key: &str) -> Mapping<()> {
        let bodies: BTreeSet<&str> = self.input.bodies.iter().map(String::as_str).collect();
        if bodies.is_empty() {
            return Err("the input body id is missing".into());
        }
        let mut selected = BTreeSet::new();
        for query in queries(feature, key)? {
            for native in rows(query, "deterministicIds")? {
                let native = native
                    .as_str()
                    .ok_or("a Boolean scope id is not a string")?;
                if !selected.insert(native) {
                    return Err("a Boolean scope repeats a deterministic id".into());
                }
            }
        }
        if selected.is_empty() || !selected.is_subset(&bodies) {
            return Err(
                "the Boolean scope does not select bodies that exist at this feature's rollback index"
                    .into(),
            );
        }
        Ok(())
    }

    pub(in crate::reader) fn selection(
        &self,
        feature: &Value,
        key: &str,
        kind: OperandKind,
    ) -> Reading<Picked> {
        let (kind, stored) = match kind {
            OperandKind::Edge => ("edges", &self.edges),
            OperandKind::Body | OperandKind::Face => ("faces", &self.faces),
        };
        let refuse = |reason: String| Refusal::new(Cause::Parameter(key.to_owned()), reason);
        let mut selected = BTreeSet::new();
        for query in queries(feature, key)? {
            let ids = rows(query, "deterministicIds").map_err(refuse)?;
            if ids.is_empty() {
                return Err(refuse(
                    "query strings without deterministic ids are not supported yet".into(),
                ));
            }
            for entry in ids {
                let native = entry
                    .as_str()
                    .ok_or_else(|| refuse("a deterministic id is not a string".into()))?;
                if !stored.contains_key(native) {
                    let case = if kind == "edges" {
                        self.absent_edges.get(native).map(String::as_str)
                    } else {
                        None
                    };
                    let detail = case
                        .map(|case| format!("; {case}; no input edge identity is proved"))
                        .unwrap_or_default();
                    return Err(refuse(format!("deterministic {kind} id {native} is absent at this feature's rollback index{detail}")));
                }
                if !selected.insert(native) {
                    return Err(refuse("a deterministic selection repeats an id".into()));
                }
            }
        }
        Ok(Picked {
            ids: selected.into_iter().map(str::to_owned).collect(),
        })
    }
    pub(in crate::reader) fn tangent_chain(&self, selection: &Picked) -> Mapping<Picked> {
        let reason = "tangent propagation needs complete input vertices and endpoint tangents; this edge set is not supported yet";
        if !self.complete_vertices {
            return Err(reason.into());
        }
        let mut incident: BTreeMap<&str, Vec<(&str, [f64; 3])>> = BTreeMap::new();
        for (edge_id, edge) in &self.edges {
            let vertices = rows(edge, "vertices").map_err(|_| reason)?;
            if vertices.is_empty()
                && edge.pointer("/curve/type").and_then(Value::as_str) == Some("CIRCLE")
            {
                continue;
            }
            let [start, end] = vertices else {
                return Err(reason.into());
            };
            for (vertex, key) in [(start, "startVector"), (end, "endVector")] {
                let vertex = vertex.as_str().ok_or(reason)?;
                let tangent = edge
                    .get("geometry")
                    .and_then(|g| g.get(key))
                    .ok_or(reason)?;
                let tangent =
                    unit(vector(tangent, 1.0).map_err(|_| reason)?).map_err(|_| reason)?;
                incident
                    .entry(vertex)
                    .or_default()
                    .push((edge_id.as_str(), tangent));
            }
        }
        let mut selected: BTreeSet<String> = selection.ids.iter().cloned().collect();
        let mut pending: Vec<String> = selected.iter().cloned().collect();
        while let Some(edge_id) = pending.pop() {
            let edge = self.edges.get(&edge_id).ok_or(reason)?;
            for vertex in rows(edge, "vertices").map_err(|_| reason)? {
                let neighbours = incident.get(vertex.as_str().ok_or(reason)?).ok_or(reason)?;
                let tangent = neighbours
                    .iter()
                    .find(|(id, _)| *id == edge_id)
                    .map(|(_, t)| *t)
                    .ok_or(reason)?;
                for (other, other_tangent) in neighbours {
                    if dot(tangent, *other_tangent).abs() >= 1.0 - PROFILE_NORMAL_PARALLEL_TOLERANCE
                        && selected.insert((*other).to_owned())
                    {
                        pending.push((*other).to_owned());
                    }
                }
            }
        }
        Ok(Picked {
            ids: selected.into_iter().collect(),
        })
    }

    pub(in crate::reader) fn require_edges(&self, selection: &Picked) -> Mapping<()> {
        for edge_id in &selection.ids {
            sample_with_faces(
                self.edges.get(edge_id).ok_or("input edge is missing")?,
                &self.faces,
            )?;
        }
        Ok(())
    }
    pub(in crate::reader) fn next_face(
        &self,
        feature: &Value,
        profile: &super::selection::Profile,
        sketches: &[super::sketch::SolvedSketch],
    ) -> Mapping<Picked> {
        next::prove(self, feature, profile, sketches).map_err(|reason| {
            format!(
                "UP_TO_NEXT needs exact coverage and first intersection over the complete profile: {reason}"
            )
        })
    }

    pub(in crate::reader) fn profile_face_frame(&self, id: &str) -> Mapping<Value> {
        let mut frame = self.face_frame(id)?;
        let oriented = self
            .faces
            .get(id)
            .and_then(|face| face.get("orientation"))
            .and_then(Value::as_bool)
            .ok_or("the profile face orientation is missing")?;
        if !oriented {
            let normal = vector(&frame["normal"], -1.0)?;
            frame["normal"] = point(normal);
        }
        Ok(frame)
    }

    pub(in crate::reader) fn require_profile_plane(&self, selection: &Picked) -> Mapping<()> {
        let mut plane: Option<([f64; 3], [f64; 3])> = None;
        if selection.ids.is_empty() {
            return Err("the body-face profile is empty".into());
        }
        for id in &selection.ids {
            let frame = self.profile_face_frame(id)?;
            let origin = vector(&frame["origin"], 1.0)?;
            let normal = vector(&frame["normal"], 1.0)?;
            if let Some((first_origin, first_normal)) = plane {
                let parallel = cross(first_normal, normal);
                let offset = sub(origin, first_origin);
                if parallel
                    .iter()
                    .any(|v| v.abs() > PROFILE_NORMAL_PARALLEL_TOLERANCE)
                    || offset
                        .iter()
                        .zip(first_normal)
                        .map(|(a, b)| a * b)
                        .sum::<f64>()
                        .abs()
                        > PROFILE_PLANE_OFFSET_TOLERANCE_MM
                {
                    return Err("the body-face profile faces are not coplanar".into());
                }
            } else {
                plane = Some((origin, normal));
            }
        }
        Ok(())
    }

    pub(in crate::reader) fn require_planes(&self, selection: &Picked) -> Mapping<()> {
        let [face_id] = selection.ids.as_slice() else {
            return Err("more than one terminating face is not supported yet".into());
        };
        let face = self.faces.get(face_id).ok_or("input face is missing")?;
        if face.pointer("/surface/type").and_then(Value::as_str) != Some("PLANE") {
            return Err("non-planar terminating faces are not supported yet".into());
        }
        let loops = rows(face, "loops")?;
        if loops.is_empty() {
            return Err("the terminating face boundary is missing".into());
        }
        for lp in loops {
            for coedge in rows(lp, "coedges")? {
                sample_with_faces(
                    self.edges
                        .get(text(coedge, "edgeId")?)
                        .ok_or("face boundary edge is missing")?,
                    &self.faces,
                )?;
            }
        }
        Ok(())
    }

    pub(in crate::reader) fn holders(&self, id: &str) -> &[String] {
        match self.owners.get(id) {
            Some(body) => std::slice::from_ref(body),
            None if self.vertices.contains_key(id) || self.edges.contains_key(id) => {
                &self.input.bodies
            }
            None => &[],
        }
    }

    pub(in crate::reader) fn vertex(&self, id: &str) -> Option<[f64; 3]> {
        *self.vertices.get(id)?
    }

    pub(in crate::reader) fn straight_edge(&self, id: &str) -> Option<&EdgeSample> {
        let edge = self.edges.get(id)?;
        if edge.pointer("/curve/type").and_then(Value::as_str) != Some("LINE") {
            return None;
        }
        self.input.samples.iter().find(|sample| sample.edge == id)
    }
    pub(in crate::reader) fn plane_operand(&self, id: &str) -> Option<&'static str> {
        if self.faces.contains_key(id) {
            return self.face_frame(id).ok().map(|_| "plane");
        }
        if let Some(edge) = self.edges.get(id) {
            return Some(
                if edge.pointer("/curve/type").and_then(Value::as_str) == Some("LINE") {
                    "line"
                } else {
                    "curve"
                },
            );
        }
        self.vertices.contains_key(id).then_some("point")
    }

    pub(crate) fn face_frame(&self, face_id: &str) -> Mapping<Value> {
        let face = self
            .faces
            .get(face_id)
            .ok_or("the sketch face is absent at this feature's rollback index")?;
        let surface = face
            .get("surface")
            .ok_or("the sketch attachment surface is missing")?;
        if text(surface, "type")? != "PLANE" {
            return Err("the sketch attachment surface is not planar".into());
        }
        Ok(
            json!({"origin":point(vector(surface.get("origin").ok_or("the sketch attachment support origin is missing")?,MM_PER_METRE)?),
            "normal":point(unit(vector(surface.get("normal").ok_or("the sketch attachment support normal is missing")?,1.0)?)?)}),
        )
    }

    pub(in crate::reader) fn cylinder(&self, feature: &Value, key: &str) -> Reading<Cylinder> {
        let selection = self.selection(feature, key, OperandKind::Face)?;
        let (
            face,
            Axis {
                origin,
                direction: axis,
                ..
            },
        ) = self.cylinder_axis(&selection)?;
        let radius = super::number(&face["surface"], "radius")? * MM_PER_METRE;
        if !(radius > 0.0 && radius.is_finite()) {
            return Err("the cylinder radius is not positive".into());
        }
        let mut low = f64::INFINITY;
        let mut high = f64::NEG_INFINITY;
        let mut note = |point: [f64; 3]| {
            let along: f64 = sub(point, origin)
                .iter()
                .zip(axis)
                .map(|(a, b)| a * b)
                .sum();
            low = low.min(along);
            high = high.max(along);
        };
        for lp in rows(face, "loops")? {
            for coedge in rows(lp, "coedges")? {
                let edge = self
                    .edges
                    .get(text(coedge, "edgeId")?)
                    .ok_or("a cylinder boundary edge is missing")?;
                if edge.pointer("/curve/type").and_then(Value::as_str) == Some("CIRCLE") {
                    let center = edge
                        .pointer("/curve/origin")
                        .ok_or("a cylinder boundary circle has no origin")?;
                    note(vector(center, MM_PER_METRE)?);
                    continue;
                }
                let geometry = edge
                    .get("geometry")
                    .ok_or("a cylinder boundary edge has no geometry")?;
                for key in ["startPoint", "endPoint"] {
                    note(vector(
                        geometry
                            .get(key)
                            .ok_or("a cylinder boundary edge end is missing")?,
                        MM_PER_METRE,
                    )?);
                }
            }
        }
        if !(low.is_finite() && high.is_finite() && high > low) {
            return Err("the cylinder face has no axial extent".into());
        }
        Ok(Cylinder {
            origin,
            axis,
            radius,
            low,
            high,
        })
    }

    pub(in crate::reader) fn axis(&self, feature: &Value, key: &str) -> Reading<Axis> {
        let selection = match self.selection(feature, key, OperandKind::Edge) {
            Ok(selection) => selection,
            Err(refusal) => {
                return match self.selection(feature, key, OperandKind::Face) {
                    Ok(faces) => Ok(self.cylinder_axis(&faces)?.1),
                    Err(_) => Err(refusal),
                }
            }
        };
        let [edge_id] = selection.ids.as_slice() else {
            return Err("a revolve axis needs exactly one straight input edge".into());
        };
        let edge = self.edges.get(edge_id).ok_or("axis edge is missing")?;
        let curve = edge.get("curve").ok_or("axis curve is missing")?;
        if text(curve, "type")? != "LINE" {
            return Err("a curved revolve axis is not supported yet".into());
        }
        Ok(Axis {
            origin: vector(
                curve.get("origin").ok_or("axis origin is missing")?,
                MM_PER_METRE,
            )?,
            direction: unit(vector(
                curve.get("direction").ok_or("axis direction is missing")?,
                1.0,
            )?)?,
            line: None,
        })
    }
}

impl State {
    /// The one cylindrical face of `faces`, and its axis.
    fn cylinder_axis(&self, faces: &Picked) -> Reading<(&Value, Axis)> {
        let [face_id] = faces.ids.as_slice() else {
            return Err("an axis from a face needs exactly one cylindrical face".into());
        };
        let face = self.faces.get(face_id).ok_or("the axis face is missing")?;
        let surface = face
            .get("surface")
            .ok_or("the axis face surface is missing")?;
        let (origin, direction) = cylinder_axis_frame(surface)?;
        let axis = Axis {
            origin,
            direction,
            line: None,
        };
        Ok((face, axis))
    }
}

#[cfg(test)]
impl State {
    pub(crate) fn testing_faces(faces: Vec<Value>, edges: Vec<Value>) -> Self {
        let mut state = Self::testing(edges);
        state.faces = faces
            .into_iter()
            .filter_map(|face| Some((face.get("id")?.as_str()?.to_owned(), face)))
            .collect();
        state
    }

    pub(crate) fn testing(edges: Vec<Value>) -> Self {
        Self {
            input: InputState {
                bodies: Vec::new(),
                samples: Vec::new(),
                faces: Vec::new(),
            },
            faces: BTreeMap::new(),
            live_faces: BTreeSet::new(),
            absent_edges: BTreeMap::new(),
            complete_vertices: true,
            vertices: BTreeMap::new(),
            owners: BTreeMap::new(),
            edges: edges
                .into_iter()
                .filter_map(|edge| Some((edge.get("id")?.as_str()?.to_owned(), edge)))
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests;

fn snapshot_plane(plane: &Value) -> Mapping<(Value, Option<String>)> {
    if plane.get("sketchMatrix").is_some() {
        return super::planes::sketch_plane(plane).map(|plane| (plane, None));
    }
    let mut omitted = Vec::new();
    let mut triple = |key: &str, factor: f64| -> Mapping<[f64; 3]> {
        let row = plane
            .get(key)
            .ok_or_else(|| format!("snapshot plane {key} is missing"))?;
        if row.is_object() && ["x", "y", "z"].iter().any(|axis| row.get(axis).is_none()) {
            omitted.push(key.to_owned());
        }
        vector(row, factor)
    };
    let origin = point(triple("origin", 1.0)?);
    let normal = point(unit(triple("normal", 1.0)?)?);
    let x = point(unit(triple("x", 1.0)?)?);
    let reason = (!omitted.is_empty()).then(|| {
        format!(
            "snapshot plane {} does not state three coordinates",
            omitted.join(", ")
        )
    });
    Ok((json!({"origin": origin, "normal": normal, "x": x}), reason))
}
