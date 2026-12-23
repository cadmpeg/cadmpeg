// SPDX-License-Identifier: Apache-2.0
//! Encodes Part 21 DATA instances.
//!
//! The emitter allocates instance names, formats scalar values, counts entity
//! types, and interns repeated points and directions.

use std::collections::BTreeSet;
use std::collections::{BTreeMap, HashMap};
use std::hash::BuildHasher;
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use cadmpeg_ir::index::FastBuildHasher;
use hashbrown::HashTable;

use crate::options::StepSchema;

static NON_FINITE_EVER: AtomicBool = AtomicBool::new(false);

macro_rules! step_tallies {
    (@match $name:expr; $idx:expr; [$($arms:tt)*]) => {
        match $name {
            $($arms)*
            _ => None,
        }
    };
    (@match $name:expr; $idx:expr; [$($arms:tt)*] $lit:literal $(, $rest:literal)*) => {
        step_tallies!(@match $name; $idx + 1; [$($arms)* $lit => Some(const { $idx }),] $($rest),*)
    };
    ($($variant:ident => $name:literal),* $(,)?) => {
        const TALLY_NAMES: &[&str] = &[$($name,)*];
        const N_TALLIES: usize = TALLY_NAMES.len();

        fn tally_index(name: &str) -> Option<usize> {
            step_tallies!(@match name; 0; [] $($name),*)
        }
    };
}

step_tallies! {
    CartesianPoint => "CARTESIAN_POINT",
    Direction => "DIRECTION",
    VertexPoint => "VERTEX_POINT",
    Vector => "VECTOR",
    Line => "LINE",
    Circle => "CIRCLE",
    Ellipse => "ELLIPSE",
    Parabola => "PARABOLA",
    Hyperbola => "HYPERBOLA",
    Polyline => "POLYLINE",
    BSplineCurveWithKnots => "B_SPLINE_CURVE_WITH_KNOTS",
    TrimmedCurve => "TRIMMED_CURVE",
    CurveReplica => "CURVE_REPLICA",
    OffsetCurve2d => "OFFSET_CURVE_2D",
    OffsetCurve3d => "OFFSET_CURVE_3D",
    CompositeCurve => "COMPOSITE_CURVE",
    CompositeCurveSegment => "COMPOSITE_CURVE_SEGMENT",
    Axis1Placement => "AXIS1_PLACEMENT",
    Axis2Placement2d => "AXIS2_PLACEMENT_2D",
    Axis2Placement3d => "AXIS2_PLACEMENT_3D",
    CartesianTransformationOperator => "CARTESIAN_TRANSFORMATION_OPERATOR",
    CartesianTransformationOperator2d => "CARTESIAN_TRANSFORMATION_OPERATOR_2D",
    CartesianTransformationOperator3d => "CARTESIAN_TRANSFORMATION_OPERATOR_3D",
    Plane => "PLANE",
    CylindricalSurface => "CYLINDRICAL_SURFACE",
    ConicalSurface => "CONICAL_SURFACE",
    SphericalSurface => "SPHERICAL_SURFACE",
    ToroidalSurface => "TOROIDAL_SURFACE",
    DegenerateToroidalSurface => "DEGENERATE_TOROIDAL_SURFACE",
    BSplineSurfaceWithKnots => "B_SPLINE_SURFACE_WITH_KNOTS",
    SurfaceOfLinearExtrusion => "SURFACE_OF_LINEAR_EXTRUSION",
    SurfaceOfRevolution => "SURFACE_OF_REVOLUTION",
    SurfaceReplica => "SURFACE_REPLICA",
    OffsetSurface => "OFFSET_SURFACE",
    RectangularTrimmedSurface => "RECTANGULAR_TRIMMED_SURFACE",
    DefinitionalRepresentation => "DEFINITIONAL_REPRESENTATION",
    GeometricRepresentationContext => "GEOMETRIC_REPRESENTATION_CONTEXT",
    Pcurve => "PCURVE",
    SurfaceCurve => "SURFACE_CURVE",
    SeamCurve => "SEAM_CURVE",
    EdgeCurve => "EDGE_CURVE",
    SeamEdge => "SEAM_EDGE",
    OrientedEdge => "ORIENTED_EDGE",
    EdgeLoop => "EDGE_LOOP",
    VertexLoop => "VERTEX_LOOP",
    FaceOuterBound => "FACE_OUTER_BOUND",
    FaceBound => "FACE_BOUND",
    AdvancedFace => "ADVANCED_FACE",
    ClosedShell => "CLOSED_SHELL",
    OpenShell => "OPEN_SHELL",
    OrientedClosedShell => "ORIENTED_CLOSED_SHELL",
    ManifoldSolidBrep => "MANIFOLD_SOLID_BREP",
    ShellBasedSurfaceModel => "SHELL_BASED_SURFACE_MODEL",
    BrepWithVoids => "BREP_WITH_VOIDS",
    GeometricSet => "GEOMETRIC_SET",
    GeometricCurveSet => "GEOMETRIC_CURVE_SET",
    MappedItem => "MAPPED_ITEM",
    RepresentationMap => "REPRESENTATION_MAP",
    ShapeRepresentation => "SHAPE_REPRESENTATION",
    AdvancedBrepShapeRepresentation => "ADVANCED_BREP_SHAPE_REPRESENTATION",
    ManifoldSurfaceShapeRepresentation => "MANIFOLD_SURFACE_SHAPE_REPRESENTATION",
    StyledItem => "STYLED_ITEM",
    PresentationStyleAssignment => "PRESENTATION_STYLE_ASSIGNMENT",
    ColourRgb => "COLOUR_RGB",
    SurfaceStyleRendering => "SURFACE_STYLE_RENDERING",
    SurfaceSideStyle => "SURFACE_SIDE_STYLE",
    SurfaceStyleUsage => "SURFACE_STYLE_USAGE",
    FillAreaStyleColour => "FILL_AREA_STYLE_COLOUR",
    FillAreaStyle => "FILL_AREA_STYLE",
    SurfaceStyleFillArea => "SURFACE_STYLE_FILL_AREA",
    CurveStyle => "CURVE_STYLE",
    DraughtingPreDefinedColour => "DRAUGHTING_PRE_DEFINED_COLOUR",
    OverRidingStyledItem => "OVER_RIDING_STYLED_ITEM",
    MechanicalDesignGeometricPresentationRepresentation => "MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION",
}

pub(crate) mod target;

/// A STEP instance name such as `#42`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Ref(pub u64);

impl std::fmt::Display for Ref {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// The text [`Emitter::real`] writes for a non-finite number. No Part 21
/// token holds a NUL character (strings write control characters as `\X\`
/// escapes), so a line that contains it holds a value Part 21 cannot state.
pub(super) const NON_FINITE: &str = "\0";

/// A DATA instance [`Emitter::drop_non_finite`] left out of the section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DroppedInstance {
    /// The instance name the instance would have had.
    pub(crate) name: Ref,
    /// Its entity-count key.
    pub(crate) tally: &'static str,
    /// The document record it was written for ([`Emitter::write_for`]).
    pub(crate) record: Option<Rc<str>>,
}

/// A point in the emission that [`Emitter::take_non_finite_since`] reads
/// back from.
#[derive(Debug, Clone, Copy)]
pub(crate) struct NonFiniteMark {
    /// The length of [`Emitter::non_finite`] at the mark.
    pub(crate) non_finite: usize,
    /// The number of instances emitted before the mark.
    pub(crate) line: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct CoordinateKey {
    pub(super) direction: bool,
    pub(super) bits: [u64; 3],
}

/// Sink for Part 21 DATA instances.
pub(crate) trait StepEmit {
    fn operator_2d_entity(&self) -> &'static str;
    fn supports_operator_3d(&self) -> bool;
    fn non_finite_mark(&self) -> NonFiniteMark;
    fn take_non_finite_since(&mut self, mark: NonFiniteMark) -> bool;
    fn emit_with(&mut self, tally: &'static str, body: impl FnOnce(&mut String)) -> Ref;
    fn emit_entity(&mut self, type_: &'static str, params: impl FnOnce(&mut String)) -> Ref {
        self.emit_with(type_, |out| {
            out.push_str(type_);
            out.push('(');
            params(out);
            out.push(')');
        })
    }
    /// A `VERTEX_POINT` at the point record `point`.
    fn vertex_point(&mut self, point: Ref) -> Ref {
        self.emit_entity("VERTEX_POINT", |out| {
            out.push_str("'',");
            push_ref(out, point);
        })
    }
    /// A `PCURVE` that places the parameter curve `curve` on `surface`.
    fn pcurve(&mut self, surface: Ref, curve: Ref, context: Ref) -> Ref {
        let representation = self.emit_entity("DEFINITIONAL_REPRESENTATION", |out| {
            out.push_str("'',(");
            push_ref(out, curve);
            out.push_str("),");
            push_ref(out, context);
        });
        self.emit_entity("PCURVE", |out| {
            out.push_str("'',");
            push_ref(out, surface);
            out.push(',');
            push_ref(out, representation);
        })
    }
    /// An `EDGE_CURVE` in the sense of its curve.
    fn edge_curve(&mut self, start: Ref, end: Ref, curve: Ref) -> Ref {
        self.emit_entity("EDGE_CURVE", |out| {
            out.push_str("'',");
            push_ref(out, start);
            out.push(',');
            push_ref(out, end);
            out.push(',');
            push_ref(out, curve);
            out.push_str(",.T.");
        })
    }
    fn edge_loop(&mut self, uses: &[Ref]) -> Ref {
        self.emit_entity("EDGE_LOOP", |out| {
            out.push_str("'',");
            push_refs(out, uses);
        })
    }
    /// A `FACE_BOUND`, or the subtype `kind`, over `bound`.
    fn face_bound(&mut self, kind: &'static str, bound: Ref, flag: &str) -> Ref {
        self.emit_entity(kind, |out| {
            out.push_str("'',");
            push_ref(out, bound);
            out.push(',');
            out.push_str(flag);
        })
    }
    fn coordinates(&mut self, direction: bool, values: &[f64]) -> Ref;
    fn emit_interned(&mut self, type_: &'static str, params: &str) -> Ref;
    fn pcurve_context(&mut self) -> Ref;
}

#[derive(Clone, Copy)]
pub(crate) enum ChunkPiece {
    Lit(usize, usize),
    LocalRef(usize),
}

pub(crate) struct DeferredChunk {
    pub(crate) text: String,
    pub(crate) pieces: Vec<ChunkPiece>,
    pub(crate) local_to_global: Vec<Ref>,
}

enum LineEntry {
    Inline {
        range: Range<usize>,
        tally: &'static str,
    },
    DeferredCoord {
        id: u64,
        chunk_idx: usize,
        text_start: usize,
        text_end: usize,
        tally: &'static str,
    },
    DeferredEntity {
        id: u64,
        chunk_idx: usize,
        piece_start: usize,
        piece_end: usize,
        tally: &'static str,
    },
}

impl LineEntry {
    fn tally(&self) -> &'static str {
        match self {
            Self::Inline { tally, .. }
            | Self::DeferredCoord { tally, .. }
            | Self::DeferredEntity { tally, .. } => tally,
        }
    }
}

type Line = Option<LineEntry>;

const PARALLEL_FORMAT_MIN_LINES: usize = 4096;
const FORMAT_CHUNK_MAX_LINES: usize = 16_384;
const FORMAT_CHUNK_MIN_LINES: usize = 1024;

/// Accumulates DATA instances in allocation order and counts their entity types.
pub(crate) struct Emitter {
    schema: StepSchema,
    /// Each emitted instance, with its entity-count key; a dropped one is
    /// `None`.
    lines: Vec<Line>,
    arena: String,
    deferred_chunks: Vec<DeferredChunk>,
    coordinates: HashMap<CoordinateKey, Ref, FastBuildHasher>,
    last_coordinate: Option<(Ref, CoordinateKey)>,
    /// Run-length encoded document records for emitted instances.
    record_runs: Vec<(usize, Option<Rc<str>>)>,
    /// The record [`Self::write_for`] names for the instances emitted next.
    record: Option<Rc<str>>,
    record_dirty: bool,
    tallies: [usize; N_TALLIES],
    overflow_counts: HashMap<&'static str, usize, FastBuildHasher>,
    /// Hash and instance name for each interned leaf.
    interned: HashTable<(u64, Ref)>,
    /// The buffer an [`Self::emit_interned`] key is written into.
    key: String,
    /// Whether any instance holding a non-finite number has been emitted.
    non_finite_written: bool,
    /// The index in `lines` of each instance that holds a non-finite number,
    /// in emission order, with whether a [`Self::take_non_finite_since`]
    /// caller answered for it.
    non_finite: Vec<(usize, bool)>,
    /// The index ranges in `lines` of the instances emitted for a carrier
    /// that a [`Self::take_non_finite_since`] caller discarded.
    discarded: Vec<std::ops::Range<usize>>,
    /// The shared 2D parametric representation context for pcurves.
    pcurve_context: Option<Ref>,
}

impl Emitter {
    #[cfg(test)]
    pub(crate) fn new() -> Self {
        Self::for_schema(StepSchema::Ap214)
    }

    pub(crate) fn for_schema(schema: StepSchema) -> Self {
        Emitter {
            schema,
            lines: Vec::new(),
            record_runs: Vec::new(),
            record: None,
            record_dirty: false,
            tallies: [0; N_TALLIES],
            overflow_counts: HashMap::default(),
            arena: String::new(),
            deferred_chunks: Vec::new(),
            coordinates: HashMap::default(),
            last_coordinate: None,
            interned: HashTable::new(),
            key: String::new(),
            non_finite_written: false,
            non_finite: Vec::new(),
            discarded: Vec::new(),
            pcurve_context: None,
        }
    }

    pub(crate) fn reserve_for_document(&mut self, geom: &cadmpeg_ir::document::Topology) {
        let est_lines = geom
            .faces
            .len()
            .checked_mul(16)
            .and_then(|n| n.checked_add(geom.edges.len().checked_mul(4)?))
            .and_then(|n| n.checked_add(geom.points.len()))
            .unwrap_or(1 << 22)
            .min(1 << 23);
        if est_lines > self.lines.capacity() {
            self.lines.reserve(est_lines - self.lines.len());
        }
        let est_arena = est_lines
            .checked_mul(72)
            .unwrap_or(512 << 20)
            .min(512 << 20);
        if est_arena > self.arena.capacity() {
            self.arena.reserve(est_arena - self.arena.len());
        }
        let est_coords = geom
            .points
            .len()
            .checked_add(geom.faces.len().checked_mul(2).unwrap_or(0))
            .unwrap_or(1 << 20)
            .min(1 << 22);
        if est_coords > self.coordinates.capacity() {
            self.coordinates
                .reserve(est_coords - self.coordinates.len());
        }
    }

    pub(crate) fn mark_non_finite(&mut self) {
        self.non_finite_written = true;
    }

    pub(crate) fn push_non_finite_line(&mut self, line: usize, answered: bool) {
        self.mark_non_finite();
        self.non_finite.push((line, answered));
    }

    pub(crate) fn push_discarded_range(&mut self, range: Range<usize>) {
        self.discarded.push(range);
    }

    fn increment_tally(&mut self, tally: &'static str) {
        if let Some(idx) = tally_index(tally) {
            self.tallies[idx] += 1;
        } else {
            *self.overflow_counts.entry(tally).or_insert(0) += 1;
        }
    }

    fn decrement_tally(&mut self, tally: &'static str) {
        if let Some(idx) = tally_index(tally) {
            self.tallies[idx] -= 1;
        } else if let Some(count) = self.overflow_counts.get_mut(tally) {
            *count -= 1;
            if *count == 0 {
                self.overflow_counts.remove(tally);
            }
        }
    }

    fn record_for_line(&self, index: usize) -> Option<Rc<str>> {
        let pos = self
            .record_runs
            .partition_point(|(start, _)| *start <= index);
        pos.checked_sub(1)
            .and_then(|i| self.record_runs[i].1.clone())
    }

    pub(crate) fn pcurve_context(&mut self) -> Ref {
        if let Some(context) = self.pcurve_context {
            return context;
        }
        let context = self.emit_raw(
            "GEOMETRIC_REPRESENTATION_CONTEXT",
            "( GEOMETRIC_REPRESENTATION_CONTEXT(2) PARAMETRIC_REPRESENTATION_CONTEXT() REPRESENTATION_CONTEXT('uv','2D') )",
        );
        self.pcurve_context = Some(context);
        context
    }

    pub(crate) fn operator_2d_entity(&self) -> &'static str {
        match self.schema {
            StepSchema::Ap203Edition1 => "CARTESIAN_TRANSFORMATION_OPERATOR",
            _ => "CARTESIAN_TRANSFORMATION_OPERATOR_2D",
        }
    }

    pub(crate) fn supports_operator_3d(&self) -> bool {
        !matches!(self.schema, StepSchema::Ap203Edition1)
    }

    /// Format `v` as a Part 21 real literal.
    ///
    /// A Part 21 real states a finite number only. For a non-finite `v` this
    /// returns a marker, and the instance whose parameters hold it is left
    /// out of the section with every instance that references it
    /// ([`Self::drop_non_finite`]).
    pub(crate) fn real(v: f64) -> String {
        let mut text = String::new();
        Self::push_real(&mut text, v);
        text
    }

    /// Append [`Self::real`] of `v` to `out`.
    pub(crate) fn push_real(out: &mut String, v: f64) {
        if !push_part21_real(out, v) {
            out.push_str(NON_FINITE);
            NON_FINITE_EVER.store(true, Ordering::Relaxed);
        }
    }

    /// Names `record` as the document record the instances emitted next are
    /// written for, until the next call.
    pub(crate) fn write_for(&mut self, record: Option<&str>) {
        if self.record.as_deref() != record {
            self.record = record.map(Rc::from);
            self.record_dirty = true;
        }
    }

    /// A mark for [`Self::take_non_finite_since`].
    pub(crate) fn non_finite_mark(&self) -> NonFiniteMark {
        NonFiniteMark {
            non_finite: self.non_finite.len(),
            line: self.lines.len(),
        }
    }

    /// Whether an instance emitted since `mark` holds a non-finite number
    /// that no nested caller answered for. Every such instance is answered
    /// for from now on, so an enclosing caller does not answer for it again.
    ///
    /// A caller that gets `true` discards what it emitted since `mark`:
    /// [`Self::drop_non_finite`] leaves out each of those instances that no
    /// instance in the section references.
    pub(crate) fn take_non_finite_since(&mut self, mark: NonFiniteMark) -> bool {
        let mut fresh = false;
        for (_, answered) in self.non_finite.iter_mut().skip(mark.non_finite) {
            fresh |= !*answered;
            *answered = true;
        }
        if fresh {
            self.discarded.push(mark.line..self.lines.len());
        }
        fresh
    }

    /// Write the body between the instance name and its terminator.
    pub(crate) fn emit_with(&mut self, tally: &'static str, body: impl FnOnce(&mut String)) -> Ref {
        self.emit_with_checked(tally, None, true, body)
    }

    pub(crate) fn next_deferred_chunk_index(&self) -> usize {
        self.deferred_chunks.len()
    }

    pub(crate) fn push_deferred_chunk(&mut self, chunk: DeferredChunk) {
        self.deferred_chunks.push(chunk);
    }

    pub(crate) fn emit_coord_deferred(
        &mut self,
        key: CoordinateKey,
        finite: bool,
        chunk_idx: usize,
        text_start: usize,
        text_end: usize,
    ) -> (Ref, Option<usize>) {
        if finite {
            if let Some(&reference) = self.coordinates.get(&key) {
                return (reference, None);
            }
        }
        let tally = if key.direction {
            "DIRECTION"
        } else {
            "CARTESIAN_POINT"
        };
        let index = self.lines.len();
        let id = cadmpeg_core::decode::u64_from_index(index) + 1;
        if !finite {
            self.mark_non_finite();
        }
        self.lines.push(Some(LineEntry::DeferredCoord {
            id,
            chunk_idx,
            text_start,
            text_end,
            tally,
        }));
        if self.record_dirty {
            self.record_runs.push((index, self.record.clone()));
            self.record_dirty = false;
        }
        self.increment_tally(tally);
        let reference = Ref(id);
        if finite {
            self.coordinates.insert(key, reference);
            self.last_coordinate = Some((reference, key));
        }
        (reference, Some(index))
    }

    pub(crate) fn emit_entity_deferred(
        &mut self,
        tally: &'static str,
        has_non_finite: bool,
        chunk_idx: usize,
        piece_start: usize,
        piece_end: usize,
    ) -> Ref {
        let index = self.lines.len();
        let id = cadmpeg_core::decode::u64_from_index(index) + 1;
        if has_non_finite {
            self.mark_non_finite();
        }
        self.lines.push(Some(LineEntry::DeferredEntity {
            id,
            chunk_idx,
            piece_start,
            piece_end,
            tally,
        }));
        if self.record_dirty {
            self.record_runs.push((index, self.record.clone()));
            self.record_dirty = false;
        }
        self.increment_tally(tally);
        Ref(id)
    }

    fn emit_with_checked(
        &mut self,
        tally: &'static str,
        known_non_finite: Option<bool>,
        record_non_finite: bool,
        body: impl FnOnce(&mut String),
    ) -> Ref {
        let index = self.lines.len();
        let id = cadmpeg_core::decode::u64_from_index(index) + 1;
        let start = self.arena.len();
        self.arena.push('#');
        self.arena.push_str(itoa::Buffer::new().format(id));
        self.arena.push_str(" = ");
        body(&mut self.arena);
        self.arena.push(';');
        let has_non_finite = match known_non_finite {
            Some(flag) => flag,
            None => {
                NON_FINITE_EVER.load(Ordering::Relaxed)
                    && self.arena.as_bytes()[start..].contains(&0)
            }
        };
        if has_non_finite {
            self.mark_non_finite();
            if record_non_finite {
                self.non_finite.push((index, false));
            }
        }
        self.lines.push(Some(LineEntry::Inline {
            range: start..self.arena.len(),
            tally,
        }));
        self.arena.push('\n');
        if self.record_dirty {
            self.record_runs.push((index, self.record.clone()));
            self.record_dirty = false;
        }
        self.increment_tally(tally);
        Ref(id)
    }

    pub(crate) fn emit(&mut self, type_: &'static str, params: &str) -> Ref {
        self.emit_entity(type_, |out| out.push_str(params))
    }

    pub(crate) fn emit_raw(&mut self, tally: &'static str, body: &str) -> Ref {
        self.emit_with(tally, |out| out.push_str(body))
    }

    /// A missing third coordinate cannot collide with a finite coordinate.
    pub(crate) fn coordinates(&mut self, direction: bool, values: &[f64]) -> Ref {
        let tally = if direction {
            "DIRECTION"
        } else {
            "CARTESIAN_POINT"
        };
        let key = CoordinateKey {
            direction,
            bits: std::array::from_fn(|i| values.get(i).copied().unwrap_or(f64::NAN).to_bits()),
        };
        let finite = values.iter().all(|v| v.is_finite());
        if let Some(&reference) = self.coordinates.get(&key).filter(|_| finite) {
            return reference;
        }
        let reference = self.emit_with_checked(tally, Some(!finite), true, |out| {
            out.push_str(tally);
            out.push_str("('',(");
            for (i, &value) in values.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                Self::push_real(out, value);
            }
            out.push_str("))");
        });
        if finite {
            self.coordinates.insert(key, reference);
            self.last_coordinate = Some((reference, key));
        }
        reference
    }

    /// Emit a value-like leaf or reuse an identical encoded instance. A leaf
    /// that holds a non-finite number is emitted each time and never reused.
    pub(crate) fn emit_interned(&mut self, type_: &'static str, params: &str) -> Ref {
        if NON_FINITE_EVER.load(Ordering::Relaxed) && params.as_bytes().contains(&0) {
            return self.emit_with_checked(type_, Some(true), true, |out| {
                out.push_str(type_);
                out.push('(');
                out.push_str(params);
                out.push(')');
            });
        }
        let mut key = std::mem::take(&mut self.key);
        key.clear();
        push_intern_key(&mut key, type_, params);
        let hash = FastBuildHasher::default().hash_one(key.as_str());
        let r = match self.interned.find(hash, |&(_, reference)| {
            let Some(index) = usize::try_from(reference.0)
                .ok()
                .and_then(|id| id.checked_sub(1))
            else {
                return false;
            };
            self.lines
                .get(index)
                .and_then(Option::as_ref)
                .is_some_and(|entry| match entry {
                    LineEntry::Inline { range: line, tally } => {
                        *tally == type_
                            && self.arena[line.clone()]
                                .split_once(" = ")
                                .and_then(|(_, body)| body.strip_prefix(type_))
                                .and_then(|body| body.strip_prefix('('))
                                .and_then(|body| body.strip_suffix(");"))
                                == Some(params)
                    }
                    LineEntry::DeferredCoord { .. } | LineEntry::DeferredEntity { .. } => false,
                })
        }) {
            Some(&(_, r)) => r,
            None => {
                let r = self.emit_with_checked(type_, Some(false), true, |out| {
                    out.push_str(type_);
                    out.push('(');
                    out.push_str(params);
                    out.push(')');
                });
                self.interned
                    .insert_unique(hash, (hash, r), |entry| entry.0);
                r
            }
        };
        self.key = key;
        r
    }
}

impl StepEmit for Emitter {
    fn operator_2d_entity(&self) -> &'static str {
        self.operator_2d_entity()
    }

    fn supports_operator_3d(&self) -> bool {
        self.supports_operator_3d()
    }

    fn non_finite_mark(&self) -> NonFiniteMark {
        self.non_finite_mark()
    }

    fn take_non_finite_since(&mut self, mark: NonFiniteMark) -> bool {
        self.take_non_finite_since(mark)
    }

    fn emit_with(&mut self, tally: &'static str, body: impl FnOnce(&mut String)) -> Ref {
        self.emit_with(tally, body)
    }

    fn coordinates(&mut self, direction: bool, values: &[f64]) -> Ref {
        self.coordinates(direction, values)
    }

    fn emit_interned(&mut self, type_: &'static str, params: &str) -> Ref {
        self.emit_interned(type_, params)
    }

    fn pcurve_context(&mut self) -> Ref {
        self.pcurve_context()
    }
}

impl Emitter {
    /// The instance `reference` with the representation item name `name`,
    /// or `None` when its name is not the unset `''`. An interned instance
    /// that an instance after it can use keeps its name and the named one is
    /// a copy; the last instance emitted is named in place and is no longer
    /// interned.
    fn ensure_inline(&mut self, index: usize) -> Option<(Range<usize>, &'static str)> {
        let entry = self.lines.get(index)?.as_ref()?;
        match entry {
            LineEntry::Inline { range, tally } => Some((range.clone(), *tally)),
            LineEntry::DeferredCoord {
                id,
                chunk_idx,
                text_start,
                text_end,
                tally,
            } => {
                let id = *id;
                let chunk_idx = *chunk_idx;
                let text_start = *text_start;
                let text_end = *text_end;
                let tally = *tally;
                let start = self.arena.len();
                self.arena.push('#');
                self.arena.push_str(itoa::Buffer::new().format(id));
                self.arena.push_str(" = ");
                self.arena
                    .push_str(&self.deferred_chunks[chunk_idx].text[text_start..text_end]);
                self.arena.push(';');
                let range = start..self.arena.len();
                self.arena.push('\n');
                self.lines[index] = Some(LineEntry::Inline {
                    range: range.clone(),
                    tally,
                });
                Some((range, tally))
            }
            LineEntry::DeferredEntity {
                id,
                chunk_idx,
                piece_start,
                piece_end,
                tally,
            } => {
                let id = *id;
                let chunk_idx = *chunk_idx;
                let piece_start = *piece_start;
                let piece_end = *piece_end;
                let tally = *tally;
                let start = self.arena.len();
                self.arena.push('#');
                self.arena.push_str(itoa::Buffer::new().format(id));
                self.arena.push_str(" = ");
                let chunk = &self.deferred_chunks[chunk_idx];
                for piece in &chunk.pieces[piece_start..piece_end] {
                    match *piece {
                        ChunkPiece::Lit(s, e) => self.arena.push_str(&chunk.text[s..e]),
                        ChunkPiece::LocalRef(idx) => {
                            push_ref(&mut self.arena, chunk.local_to_global[idx]);
                        }
                    }
                }
                self.arena.push(';');
                let range = start..self.arena.len();
                self.arena.push('\n');
                self.lines[index] = Some(LineEntry::Inline {
                    range: range.clone(),
                    tally,
                });
                Some((range, tally))
            }
        }
    }

    fn materialize_all_deferred(&mut self) {
        if self.deferred_chunks.is_empty() {
            return;
        }
        for index in 0..self.lines.len() {
            if !matches!(self.lines[index], None | Some(LineEntry::Inline { .. })) {
                self.ensure_inline(index);
            }
        }
        self.deferred_chunks.clear();
    }

    pub(crate) fn named(&mut self, reference: Ref, name: &str) -> Option<Ref> {
        let index = usize::try_from(reference.0).ok()?.checked_sub(1)?;
        let (line, tally) = self.ensure_inline(index)?;
        let (_, body) = self.arena[line].split_once(" = ")?;
        let body = body.strip_suffix(';')?;
        let named = if body.starts_with('(') {
            let unset = "REPRESENTATION_ITEM('')";
            (body.matches(unset).count() == 1).then(|| {
                body.replacen(unset, &format!("REPRESENTATION_ITEM({})", string(name)), 1)
            })?
        } else {
            let (entity, parameters) = body.split_once('(')?;
            let rest = parameters.strip_prefix("''")?;
            if !(rest.starts_with(',') || rest.starts_with(')')) {
                return None;
            }
            format!("{entity}({}{rest}", string(name))
        };
        // An interned instance is `tally(parameters)` under the key that
        // `emit_interned` gave it.
        let interned = body
            .strip_prefix(tally)
            .and_then(|rest| rest.strip_prefix('('))
            .and_then(|rest| rest.strip_suffix(')'))
            .map(|parameters| {
                let mut key = String::new();
                push_intern_key(&mut key, tally, parameters);
                FastBuildHasher::default().hash_one(key.as_str())
            })
            .filter(|&hash| self.interned.find(hash, |&(_, r)| r == reference).is_some());
        if let Some(hash) = interned {
            if index + 1 < self.lines.len() {
                return Some(self.emit_raw(tally, &named));
            }
            if let Ok(entry) = self.interned.find_entry(hash, |&(_, r)| r == reference) {
                entry.remove();
            }
        }
        if matches!(tally, "CARTESIAN_POINT" | "DIRECTION") && interned.is_none() {
            if index + 1 < self.lines.len() {
                return Some(self.emit_raw(tally, &named));
            }
            if let Some((_, key)) = self.last_coordinate.filter(|(r, _)| *r == reference) {
                self.coordinates.remove(&key);
                self.last_coordinate = None;
            }
        }
        let start = self.arena.len();
        self.arena.push('#');
        self.arena.push_str(itoa::Buffer::new().format(reference.0));
        self.arena.push_str(" = ");
        self.arena.push_str(&named);
        self.arena.push(';');
        self.lines[index] = Some(LineEntry::Inline {
            range: start..self.arena.len(),
            tally,
        });
        self.arena.push('\n');
        Some(reference)
    }

    /// The number of instances emitted so far.
    pub(crate) fn instance_count(&self) -> usize {
        self.lines.len()
    }

    /// Whether the section holds the instance `reference`.
    pub(crate) fn holds(&self, reference: Ref) -> bool {
        usize::try_from(reference.0)
            .ok()
            .and_then(|name| name.checked_sub(1))
            .and_then(|index| self.lines.get(index))
            .is_some_and(Option::is_some)
    }

    /// Whether the section holds an instance emitted after the first
    /// `count`.
    pub(crate) fn holds_after(&self, count: usize) -> bool {
        self.lines.iter().skip(count).any(Option::is_some)
    }

    pub(crate) fn counts(&self) -> BTreeMap<String, usize> {
        let mut out = BTreeMap::new();
        for (&name, &count) in TALLY_NAMES.iter().zip(&self.tallies) {
            if count > 0 {
                out.insert(name.to_owned(), count);
            }
        }
        for (&type_, &count) in &self.overflow_counts {
            out.insert(type_.to_owned(), count);
        }
        out
    }

    /// Leaves out of the section every instance that holds a non-finite
    /// number and every instance that needs one left out, as a record that
    /// needs a dropped record is dropped (CADIR §3.3); a set that lists one
    /// keeps its other members ([`cascade`]). Then it leaves out each
    /// instance a discarded carrier emitted that no instance left in the
    /// section references. The others keep their instance names; Part 21
    /// does not require them to be consecutive. Returns the instances left
    /// out whose non-finite number no [`Self::take_non_finite_since`] caller
    /// answered for, with those that need them: a caller that answered for
    /// one discarded what it wrote, so no kept instance references it.
    pub(crate) fn drop_non_finite(&mut self) -> Vec<DroppedInstance> {
        if self.non_finite.is_empty() {
            return Vec::new();
        }
        self.materialize_all_deferred();
        let all = self.non_finite.iter().map(|(index, _)| *index);
        // A separate reporting cascade is needed only for mixed seeds.
        let report_all = self.non_finite.iter().all(|(_, answered)| !*answered);
        let reported = (!report_all && self.non_finite.iter().any(|(_, answered)| !*answered))
            .then(|| {
                let unanswered = self
                    .non_finite
                    .iter()
                    .filter(|(_, answered)| !*answered)
                    .map(|(index, _)| *index);
                cascade(&self.arena, &self.lines, unanswered).dropped
            });
        let Cascade { dropped, kept } = cascade(&self.arena, &self.lines, all);
        self.non_finite.clear();
        for (index, line) in kept {
            if let Some(LineEntry::Inline { range: held, .. }) =
                self.lines.get_mut(index).and_then(Option::as_mut)
            {
                let start = self.arena.len();
                self.arena.push_str(&line);
                *held = start..self.arena.len();
                self.arena.push('\n');
            }
        }
        let mut out = Vec::new();
        for index in dropped {
            let Some(tally) = self.remove(index) else {
                continue;
            };
            if report_all || reported.as_ref().is_some_and(|set| set.contains(&index)) {
                out.push(DroppedInstance {
                    name: Ref(cadmpeg_core::decode::u64_from_index(index) + 1),
                    tally,
                    record: self.record_for_line(index),
                });
            }
        }
        self.prune_discarded();
        out
    }

    /// Leaves out each instance in a discarded range that no instance left
    /// in the section references. An instance references only instances
    /// emitted before it, so one pass from the last instance back sees every
    /// reference to an instance before it reaches that instance.
    fn prune_discarded(&mut self) {
        if self.discarded.is_empty() {
            return;
        }
        let mut discarded = vec![false; self.lines.len()];
        for range in std::mem::take(&mut self.discarded) {
            for flag in &mut discarded[range] {
                *flag = true;
            }
        }
        let mut referenced = std::collections::BTreeSet::new();
        for index in (0..self.lines.len()).rev() {
            let Some(LineEntry::Inline { range: line, .. }) = &self.lines[index] else {
                continue;
            };
            if discarded[index] && !referenced.contains(&index) {
                self.remove(index);
            } else {
                referenced.extend(instance_references(&self.arena[line.clone()]));
            }
        }
    }

    /// Leaves the instance at `index` out of the section and its entity
    /// count, and returns its entity-count key.
    fn remove(&mut self, index: usize) -> Option<&'static str> {
        let entry = self.lines.get_mut(index)?.take()?;
        let tally = entry.tally();
        self.decrement_tally(tally);
        Some(tally)
    }

    /// Write adjacent live lines in one call, preserving allocation order
    /// across omissions and replacements appended to the arena.
    #[cfg(test)]
    pub(crate) fn write_data(
        self,
        out: &mut (impl std::io::Write + ?Sized),
    ) -> std::io::Result<()> {
        self.write_data_with_workers(1, out)
    }

    /// Write all live DATA lines, formatting deferred entity chunks in
    /// parallel across `workers` before streaming sequentially to `out`.
    pub(crate) fn write_data_with_workers(
        self,
        workers: usize,
        out: &mut (impl std::io::Write + ?Sized),
    ) -> std::io::Result<()> {
        if self.deferred_chunks.is_empty() {
            let bytes = self.arena.as_bytes();
            let mut run = 0..0;
            for entry in self.lines.into_iter().flatten() {
                if let LineEntry::Inline { range, .. } = entry {
                    if range.start != run.end {
                        out.write_all(&bytes[run.clone()])?;
                        run.start = range.start;
                    }
                    run.end = range.end + 1;
                }
            }
            return out.write_all(&bytes[run]);
        }

        let arena_bytes = self.arena.as_bytes();
        let deferred = &self.deferred_chunks;

        if workers < 2
            || cfg!(target_arch = "wasm32")
            || self.lines.len() < PARALLEL_FORMAT_MIN_LINES
        {
            let mut buf = Vec::with_capacity(64 * 1024);
            format_line_slice(&self.lines, arena_bytes, deferred, &mut buf);
            return out.write_all(&buf);
        }

        let target_chunks = workers.checked_mul(4).unwrap_or(workers).max(1);
        let chunk_len = (self.lines.len() / target_chunks)
            .clamp(FORMAT_CHUNK_MIN_LINES, FORMAT_CHUNK_MAX_LINES);
        let chunks: Vec<&[Line]> = self.lines.chunks(chunk_len).collect();
        let mut outcome: std::io::Result<()> = Ok(());
        cadmpeg_core::parallelism::stream(
            chunks.len(),
            workers.min(chunks.len()),
            cadmpeg_core::parallelism::Window {
                items: 2 * workers,
                weight: 32 << 20,
            },
            |idx| {
                let mut buf = Vec::with_capacity(chunks[idx].len() * 64);
                format_line_slice(chunks[idx], arena_bytes, deferred, &mut buf);
                buf
            },
            Vec::len,
            |_idx, buf| {
                if let Err(err) = out.write_all(&buf) {
                    outcome = Err(err);
                    false
                } else {
                    true
                }
            },
        );
        outcome
    }

    #[cfg(test)]
    /// Consume the emitter and return one encoded DATA instance per element,
    /// without the instances [`Self::drop_non_finite`] leaves out.
    pub(crate) fn into_lines(mut self) -> Vec<String> {
        self.drop_non_finite();
        self.materialize_all_deferred();
        self.lines
            .into_iter()
            .flatten()
            .filter_map(|entry| match entry {
                LineEntry::Inline { range, .. } => Some(self.arena[range].to_owned()),
                LineEntry::DeferredCoord { .. } | LineEntry::DeferredEntity { .. } => None,
            })
            .collect()
    }
}

fn format_line_slice(
    lines: &[Line],
    arena_bytes: &[u8],
    deferred_chunks: &[DeferredChunk],
    out: &mut Vec<u8>,
) {
    let mut itoa_buf = itoa::Buffer::new();
    let mut i = 0;
    while i < lines.len() {
        let Some(entry) = &lines[i] else {
            i += 1;
            continue;
        };
        match entry {
            LineEntry::Inline { range, .. } => {
                let run_start = range.start;
                let mut run_end = range.end + 1;
                i += 1;
                while i < lines.len() {
                    if let Some(LineEntry::Inline { range: next, .. }) = &lines[i] {
                        if next.start == run_end {
                            run_end = next.end + 1;
                            i += 1;
                            continue;
                        }
                    }
                    break;
                }
                out.extend_from_slice(&arena_bytes[run_start..run_end]);
            }
            LineEntry::DeferredCoord {
                id,
                chunk_idx,
                text_start,
                text_end,
                ..
            } => {
                out.push(b'#');
                out.extend_from_slice(itoa_buf.format(*id).as_bytes());
                out.extend_from_slice(b" = ");
                let text = deferred_chunks[*chunk_idx].text.as_bytes();
                out.extend_from_slice(&text[*text_start..*text_end]);
                out.extend_from_slice(b";\n");
                i += 1;
            }
            LineEntry::DeferredEntity {
                id,
                chunk_idx,
                piece_start,
                piece_end,
                ..
            } => {
                out.push(b'#');
                out.extend_from_slice(itoa_buf.format(*id).as_bytes());
                out.extend_from_slice(b" = ");
                let chunk = &deferred_chunks[*chunk_idx];
                let text = chunk.text.as_bytes();
                for piece in &chunk.pieces[*piece_start..*piece_end] {
                    match *piece {
                        ChunkPiece::Lit(s, e) => out.extend_from_slice(&text[s..e]),
                        ChunkPiece::LocalRef(idx) => {
                            out.push(b'#');
                            out.extend_from_slice(
                                itoa_buf.format(chunk.local_to_global[idx].0).as_bytes(),
                            );
                        }
                    }
                }
                out.extend_from_slice(b";\n");
                i += 1;
            }
        }
    }
}

/// What leaving the instances at some seeds out of the section does to the
/// instances emitted after them.
struct Cascade {
    /// The seeds and every instance that needs one, directly or through
    /// other such instances.
    dropped: BTreeSet<usize>,
    /// The instances that list a dropped instance as a member of a set and
    /// keep another member, with the text that leaves it out.
    kept: BTreeMap<usize, String>,
}

/// The instances that need `seeds`. An instance whose type [`lists_members`]
/// stays in the section without them while each list keeps a member; any
/// other instance that references one needs it.
///
/// An instance references only instances emitted before it, so one pass in
/// emission order finds them all.
fn cascade(arena: &str, lines: &[Line], seeds: impl Iterator<Item = usize>) -> Cascade {
    let mut dropped: BTreeSet<usize> = seeds.collect();
    let mut kept = BTreeMap::new();
    let Some(&first) = dropped.first() else {
        return Cascade { dropped, kept };
    };
    for (index, line) in lines.iter().enumerate().skip(first + 1) {
        let Some(LineEntry::Inline { range: line, tally }) = line else {
            continue;
        };
        let line = &arena[line.clone()];
        if dropped.contains(&index)
            || !instance_references(line)
                .iter()
                .any(|referenced| dropped.contains(referenced))
        {
            continue;
        }
        match lists_members(tally)
            .then(|| without_members(line, &dropped))
            .flatten()
        {
            Some(line) => {
                kept.insert(index, line);
            }
            None => {
                dropped.insert(index);
            }
        }
    }
    Cascade { dropped, kept }
}

/// Whether instances of the entity type `tally` list the members of a set
/// that holds without any one of them: the items of a representation, the
/// elements of a geometric set, and the items a layer or an invisibility
/// assigns.
fn lists_members(tally: &str) -> bool {
    (tally.ends_with("_REPRESENTATION") && !tally.ends_with("DEFINITION_REPRESENTATION"))
        || matches!(
            tally,
            "DRAUGHTING_MODEL"
                | "PRESENTATION_VIEW"
                | "DRAWING_SHEET_REVISION"
                | "GEOMETRIC_SET"
                | "GEOMETRIC_CURVE_SET"
                | "PRESENTATION_LAYER_ASSIGNMENT"
                | "INVISIBILITY"
        )
}

/// The DATA line `line` with each reference to a `dropped` instance taken
/// out of the aggregate that lists it, or `None` when a parameter outside an
/// aggregate references one or an aggregate loses its last member.
fn without_members(line: &str, dropped: &BTreeSet<usize>) -> Option<String> {
    let (name, parameters) = line.split_once('=')?;
    let mut out = String::with_capacity(line.len());
    out.push_str(name);
    out.push('=');
    // The position in `out` of each open parenthesis, with whether a member
    // left its aggregate.
    let mut open: Vec<(usize, bool)> = Vec::new();
    let mut quoted = false;
    let mut characters = parameters.char_indices().peekable();
    while let Some((at, character)) = characters.next() {
        match character {
            '\'' => {
                quoted = !quoted;
                out.push(character);
            }
            _ if quoted => out.push(character),
            '(' => {
                open.push((out.len(), false));
                out.push(character);
            }
            ')' => {
                let (start, removed) = open.pop()?;
                if removed && out.len() == start + 1 {
                    return None;
                }
                out.push(character);
            }
            '#' => {
                let digits = parameters[at + 1..]
                    .bytes()
                    .take_while(u8::is_ascii_digit)
                    .count();
                let index = parameters[at + 1..at + 1 + digits]
                    .parse::<usize>()
                    .ok()
                    .and_then(|name| name.checked_sub(1));
                if !index.is_some_and(|index| dropped.contains(&index)) {
                    out.push(character);
                    continue;
                }
                // The entity's own parameter list is the first parenthesis;
                // an aggregate parameter is nested in it.
                if open.len() < 2 {
                    return None;
                }
                let (_, removed) = open.last_mut()?;
                *removed = true;
                for _ in 0..digits {
                    characters.next();
                }
                if characters.peek().is_some_and(|(_, next)| *next == ',') {
                    characters.next();
                } else if out.ends_with(',') {
                    out.pop();
                }
            }
            _ => out.push(character),
        }
    }
    Some(out)
}

/// The line index of each instance name `#n` that the parameters of the
/// DATA line `line` reference, outside its string literals.
fn instance_references(line: &str) -> Vec<usize> {
    let parameters = line.split_once('=').map_or("", |(_, rest)| rest);
    let mut quoted = false;
    let mut out = Vec::new();
    let bytes = parameters.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'\'' => quoted = !quoted,
            b'#' if !quoted => {
                let digits = bytes[at + 1..]
                    .iter()
                    .take_while(|byte| byte.is_ascii_digit())
                    .count();
                if let Some(index) = parameters[at + 1..at + 1 + digits]
                    .parse::<usize>()
                    .ok()
                    .and_then(|name| name.checked_sub(1))
                {
                    out.push(index);
                }
                at += digits;
            }
            _ => {}
        }
        at += 1;
    }
    out
}

/// The key under which [`Emitter::emit_interned`] holds an instance.
fn push_intern_key(key: &mut String, type_: &str, params: &str) {
    key.push_str(type_);
    key.push('|');
    key.push_str(params);
}

/// Appends the Part 21 real literal of a finite `v` to `out`, or returns
/// false and appends nothing for a non-finite `v`.
///
/// The literal is the shortest round-tripping decimal, which `Display` never
/// writes in scientific notation, with a decimal point always present.
pub(super) fn push_part21_real(out: &mut String, v: f64) -> bool {
    use std::fmt::Write as _;
    if !v.is_finite() {
        return false;
    }
    if v == 0.0 {
        out.push_str(if v.is_sign_negative() { "-0." } else { "0." });
        return true;
    }
    if v.abs() < 1.0e15 && v.trunc() == v {
        if let Some(integer) = cadmpeg_core::convert::truncate_f64_to_i64(v) {
            out.push_str(itoa::Buffer::new().format(integer));
            out.push('.');
            return true;
        }
    }
    let start = out.len();
    if write!(out, "{v}").is_err() {
        // Writing to a `String` cannot fail.
        out.truncate(start);
        return false;
    }
    if !out[start..].contains('.') {
        out.push('.');
    }
    true
}

/// Encode a Rust string as a Part 21 single-quoted string literal.
///
/// Apostrophes are doubled. Non-ASCII and control characters use
/// `\X2\..\X0\` or `\X4\..\X0\` hexadecimal notation, keeping the encoded file 7-bit.
pub(crate) fn string(s: &str) -> String {
    format!("'{}'", crate::strings::encode(s))
}

/// Join instance references into a Part 21 aggregate such as `(#1,#2,#3)`.
pub(crate) fn refs(items: &[Ref]) -> String {
    let mut out = String::new();
    push_refs(&mut out, items);
    out
}

pub(crate) fn push_ref(out: &mut String, r: Ref) {
    out.push('#');
    out.push_str(itoa::Buffer::new().format(r.0));
}

pub(crate) fn push_refs(out: &mut String, items: &[Ref]) {
    out.push('(');
    for (i, r) in items.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('#');
        out.push_str(itoa::Buffer::new().format(r.0));
    }
    out.push(')');
}

#[cfg(test)]
pub(crate) mod tests;
