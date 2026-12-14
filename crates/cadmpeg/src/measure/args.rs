// SPDX-License-Identifier: Apache-2.0
//! `measure` selectors and their resolution against a loaded document.

use anyhow::anyhow;
use cadmpeg_ir::CadIr;
use cadmpeg_measure::report::MeasureReport;
use cadmpeg_measure::{FaceFilter, RadiusRange, Selection, SurfaceKind};
use clap::{Args, ValueEnum};

use crate::application::refusal::ApplicationError;
use crate::selection::{select, Candidate, Selector};

/// A canonical surface kind on the command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum KindArg {
    /// A plane.
    Plane,
    /// A circular cylinder.
    Cylinder,
    /// A cone.
    Cone,
    /// A sphere.
    Sphere,
    /// A torus.
    Torus,
    /// A NURBS surface.
    Nurbs,
    /// A polygonal surface.
    Polygonal,
    /// A procedural surface.
    Procedural,
    /// An unknown surface.
    Unknown,
}

impl From<KindArg> for SurfaceKind {
    fn from(kind: KindArg) -> Self {
        match kind {
            KindArg::Plane => Self::Plane,
            KindArg::Cylinder => Self::Cylinder,
            KindArg::Cone => Self::Cone,
            KindArg::Sphere => Self::Sphere,
            KindArg::Torus => Self::Torus,
            KindArg::Nurbs => Self::Nurbs,
            KindArg::Polygonal => Self::Polygonal,
            KindArg::Procedural => Self::Procedural,
            KindArg::Unknown => Self::Unknown,
        }
    }
}

/// A radius range: `MIN..MAX`, `MIN..`, `..MAX`, or `R`.
#[derive(Debug, Clone)]
pub(crate) struct RadiusArg {
    text: String,
    range: RadiusRange,
}

fn radius_bound(text: &str) -> Result<Option<cadmpeg_ir::scalar::NonNegativeLength>, String> {
    if text.is_empty() {
        return Ok(None);
    }
    let value: f64 = text
        .parse()
        .map_err(|_| format!("{text:?} is not a number"))?;
    cadmpeg_ir::scalar::NonNegativeLength::new(value)
        .map(Some)
        .ok_or_else(|| format!("{text:?} is not a finite non-negative length"))
}

fn parse_radius(text: &str) -> Result<RadiusArg, String> {
    let (min, max) = match text.split_once("..") {
        Some((min, max)) => (radius_bound(min)?, radius_bound(max)?),
        None => {
            let value = radius_bound(text)?;
            if value.is_none() {
                return Err("a radius range needs a bound".to_owned());
            }
            (value, value)
        }
    };
    if min.is_none() && max.is_none() {
        return Err("a radius range needs a bound".to_owned());
    }
    let range = RadiusRange::new(min, max).ok_or("MIN must not exceed MAX")?;
    Ok(RadiusArg {
        text: text.to_owned(),
        range,
    })
}

/// Evaluation, configuration, and stale-state selection.
#[derive(Debug, Args)]
pub(crate) struct HistoryArgs {
    /// Measure the stored evaluation ID: an exact id or a unique id suffix.
    #[arg(long, value_name = "ID", conflicts_with = "config")]
    pub(crate) evaluation: Option<String>,
    /// Measure the configuration CONFIG: an exact id, a unique name, or a
    /// unique id suffix.
    #[arg(long, value_name = "CONFIG")]
    pub(crate) config: Option<String>,
    /// Scope of `--config`: an exact product-definition id, a unique name,
    /// or a unique id suffix.
    #[arg(long, value_name = "SCOPE", requires = "config")]
    pub(crate) scope: Option<String>,
    /// Exit 1 when the measured state is not current. Without `--evaluation`
    /// or `--config`, exit 1 when any current state is not current.
    #[arg(long)]
    pub(crate) reject_stale: bool,
}

impl HistoryArgs {
    /// Whether the command reads design records.
    pub(crate) fn needs_design(&self) -> bool {
        self.evaluation.is_some() || self.config.is_some() || self.reject_stale
    }
}

/// What `measure` measures.
#[derive(Debug, Args)]
pub(crate) struct SelectionArgs {
    /// Measure only these bodies: an exact ID or a unique ID suffix. Repeatable.
    #[arg(long = "body", value_name = "ID")]
    bodies: Vec<String>,
    /// Print a row for this face: an exact ID or a unique ID suffix. Repeatable.
    #[arg(long = "face", value_name = "ID")]
    faces: Vec<String>,
    /// Print a row for this edge: an exact ID or a unique ID suffix. Repeatable.
    #[arg(long = "edge", value_name = "ID")]
    edges: Vec<String>,
    /// Print the carrier row of this surface: an exact ID or a unique ID
    /// suffix. Repeatable. A surface row holds the carrier's parameters and
    /// no bounded measure.
    #[arg(long = "surface", value_name = "ID")]
    surfaces: Vec<String>,
    /// Measure in the instance space of this occurrence: an exact ID or a
    /// unique ID suffix. The scope is the bodies of its prototype and of
    /// the prototypes of its subtree, each placed by its own transform and
    /// then by the occurrence chain from the root. Repeatable: the last
    /// value is the occurrence, and the ones before it, outermost first,
    /// select one of its instances where a definition above it is placed
    /// more than once.
    #[arg(long = "occurrence", value_name = "ID")]
    occurrence: Vec<String>,
    /// Enumerate every placed instance of the root definition's bodies
    /// (and unlisted bodies), placing each by its own transform and then
    /// by its occurrence chain from the root.
    #[arg(long, conflicts_with = "occurrence")]
    instances: bool,
    /// Print a row for every face in scope.
    #[arg(long = "faces")]
    all_faces: bool,
    /// Print a row for every edge in scope.
    #[arg(long = "edges")]
    all_edges: bool,
    /// Keep face rows of these canonical surface kinds.
    #[arg(long, value_enum, value_delimiter = ',', value_name = "KIND")]
    kind: Vec<KindArg>,
    /// Keep face rows whose radius lies in RANGE: `MIN..MAX`, `MIN..`,
    /// `..MAX`, or `R`. The radius is a cylinder's radius, a sphere's radius
    /// or a torus's tube radius; other faces never match.
    #[arg(long, value_parser = parse_radius, value_name = "RANGE")]
    radius: Option<RadiusArg>,
}

/// The one table `--tsv` prints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Level {
    Bodies,
    Faces,
    Edges,
    Surfaces,
}

impl SelectionArgs {
    /// Whether a face selector or filter is given.
    pub(super) fn face_level(&self) -> bool {
        !self.faces.is_empty() || self.all_faces || !self.kind.is_empty() || self.radius.is_some()
    }

    /// Whether an edge selector is given.
    pub(super) fn edge_level(&self) -> bool {
        !self.edges.is_empty() || self.all_edges
    }

    /// Whether a surface selector is given.
    pub(super) fn surface_level(&self) -> bool {
        !self.surfaces.is_empty()
    }

    /// The number of row levels other than bodies the selectors select.
    pub(super) fn levels(&self) -> usize {
        [self.face_level(), self.edge_level(), self.surface_level()]
            .into_iter()
            .filter(|selected| *selected)
            .count()
    }

    pub(super) fn level(&self) -> Level {
        if self.face_level() {
            Level::Faces
        } else if self.edge_level() {
            Level::Edges
        } else if self.surface_level() {
            Level::Surfaces
        } else {
            Level::Bodies
        }
    }

    /// Resolve every selector against `ir`. Every unresolved or ambiguous
    /// selector is reported before the command exits.
    pub(super) fn resolve(&self, ir: &CadIr) -> Result<Selection, ApplicationError> {
        let mut errors = Vec::new();
        let bodies = resolve_all(
            &self.bodies,
            Arena {
                kind: "body",
                flag: "--body",
                path: "geometry.bodies",
            },
            &ir.geometry.bodies.iter().map(|body| &body.id),
            cadmpeg_ir::ids::BodyId::as_str,
            &mut errors,
        );
        let faces = resolve_all(
            &self.faces,
            Arena {
                kind: "face",
                flag: "--face",
                path: "geometry.faces",
            },
            &ir.geometry.faces.iter().map(|face| &face.id),
            cadmpeg_ir::ids::FaceId::as_str,
            &mut errors,
        );
        let edges = resolve_all(
            &self.edges,
            Arena {
                kind: "edge",
                flag: "--edge",
                path: "geometry.edges",
            },
            &ir.geometry.edges.iter().map(|edge| &edge.id),
            cadmpeg_ir::ids::EdgeId::as_str,
            &mut errors,
        );
        let surfaces = resolve_all(
            &self.surfaces,
            Arena {
                kind: "surface",
                flag: "--surface",
                path: "geometry.surfaces",
            },
            &ir.geometry.surfaces.iter().map(|surface| &surface.id),
            cadmpeg_ir::ids::SurfaceId::as_str,
            &mut errors,
        );
        let mut occurrence_above = resolve_each(
            self.occurrence.as_slice(),
            Arena {
                kind: "occurrence",
                flag: "--occurrence",
                path: "model.occurrences",
            },
            &ir.model.occurrences.iter().map(|occurrence| &occurrence.id),
            cadmpeg_ir::ids::OccurrenceId::as_str,
            &mut errors,
        );
        let occurrence = occurrence_above.pop();
        if !errors.is_empty() {
            return Err(anyhow!("{}", errors.join("\n")).into());
        }
        Ok(Selection {
            bodies,
            faces,
            edges,
            surfaces,
            occurrence,
            occurrence_above,
            instances: self.instances,
            all_faces: self.all_faces,
            all_edges: self.all_edges,
            face_filter: FaceFilter {
                kinds: self.kind.iter().copied().map(SurfaceKind::from).collect(),
                radius: self.radius.as_ref().map(|radius| radius.range),
            },
        })
    }

    /// The note printed when a face or edge selection matches no row.
    pub(super) fn empty_note(&self, report: &MeasureReport) -> Option<String> {
        if self.face_level() && report.faces().is_empty() {
            let mut filters = Vec::new();
            if !self.kind.is_empty() {
                let kinds: Vec<&str> = self
                    .kind
                    .iter()
                    .map(|kind| SurfaceKind::from(*kind).as_str())
                    .collect();
                filters.push(format!("--kind {}", kinds.join(",")));
            }
            if let Some(radius) = &self.radius {
                filters.push(format!("--radius {}", radius.text));
            }
            return Some(if filters.is_empty() {
                "note: no face matches the selection".to_owned()
            } else {
                format!("note: no face matches {}", filters.join(" "))
            });
        }
        if self.edge_level() && report.edges().is_empty() {
            return Some("note: no edge matches the selection".to_owned());
        }
        None
    }
}

/// The arena a selector reads, for messages.
#[derive(Clone, Copy)]
struct Arena {
    kind: &'static str,
    flag: &'static str,
    path: &'static str,
}

/// Resolve each request against the arena's IDs, once per distinct ID,
/// recording each failure.
fn resolve_all<'a, T: Clone + 'a>(
    requests: &[String],
    arena: Arena,
    ids: &(impl Iterator<Item = &'a T> + Clone),
    name: fn(&T) -> &str,
    errors: &mut Vec<String>,
) -> Vec<T> {
    let mut resolved: Vec<T> = Vec::new();
    for id in resolve_each(requests, arena, ids, name, errors) {
        if !resolved.iter().any(|existing| name(existing) == name(&id)) {
            resolved.push(id);
        }
    }
    resolved
}

/// Resolve each request against the arena's IDs in request order, one ID
/// per request, by [`crate::selection`], recording each failure.
fn resolve_each<'a, T: Clone + 'a>(
    requests: &[String],
    arena: Arena,
    ids: &(impl Iterator<Item = &'a T> + Clone),
    name: fn(&T) -> &str,
    errors: &mut Vec<String>,
) -> Vec<T> {
    if requests.is_empty() {
        return Vec::new();
    }
    let records: Vec<&T> = ids.clone().collect();
    let candidates: Vec<Candidate> = records.iter().map(|id| Candidate::id(name(id))).collect();
    let listing = format!(
        "cadmpeg query item FILE {} --head {} --fields id",
        arena.path,
        records.len()
    );
    let selector = Selector {
        kind: arena.kind,
        flag: arena.flag,
        listing: Some(&listing),
    };
    requests
        .iter()
        .filter_map(|request| match select(&selector, request, &candidates) {
            Ok(index) => Some(records[index].clone()),
            Err(message) => {
                errors.push(message);
                None
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::parse_radius;

    #[test]
    fn radius_ranges_parse_open_and_closed_forms() {
        for (text, inside, outside) in [
            ("9..11", 10.0, 12.0),
            ("20..", 25.0, 10.0),
            ("..5", 4.0, 6.0),
            ("10", 10.0, 10.5),
        ] {
            let range = parse_radius(text).unwrap().range;
            assert!(range.contains(inside, 0.0), "{text}");
            assert!(!range.contains(outside, 0.0), "{text}");
        }
        for text in ["", "..", "11..9", "-1", "abc", "inf"] {
            assert!(parse_radius(text).is_err(), "{text}");
        }
    }
}
