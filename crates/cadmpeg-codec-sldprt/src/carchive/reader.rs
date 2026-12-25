//! The byte reader and object-pointer resolution behind the class rules.
//!
//! Rules read with the consuming primitives (`u16`, `f64`, `cstring`, `ptr`,
//! ...) and look ahead with the peeking ones (`eq`, `zeros`, `byte`, `pu32`,
//! ...), which take an absolute offset: a range past the end compares unequal
//! rather than failing, while an index past the end fails.

use cadmpeg_core::text::lower_hex;
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::sync::Arc;

use cadmpeg_container::compression::inflate_zlib_exact_owned;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, ExpandSpec, ResourceLimit, View};

use super::declaration::declaration_at;
use super::layered_map::LayeredMap;
use super::word::{word_at, Word, CLASS_TAG_BIT, LONG_CLASS_TAG_BIT, LONG_TAG_WORD};
use crate::archive::clipped;
use crate::framed_string::{text_range, utf16_units, MARKER};
use crate::layout::stream_end_trailer;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Stop {
    /// The bytes do not have the shape a rule expects.
    Bad(String),
    /// An object of a class with no rule.
    Unknown(Arc<str>),
    /// A read or index past the end of the stream.
    End(usize),
    /// The decode context refused more objects or nesting.
    Refused(ResourceLimit),
    /// The archive exhausted the available object nesting.
    DepthLimit,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StopSite {
    pub(crate) class: Option<Arc<str>>,
    pub(crate) at: usize,
    pub(crate) tag: u16,
}

pub(crate) type Res<T> = Result<T, Stop>;

pub(crate) fn bad(message: impl Into<String>) -> Stop {
    Stop::Bad(message.into())
}

fn stopped(error: cadmpeg_core::CodecError) -> Stop {
    match error {
        cadmpeg_core::CodecError::ResourceLimit(limit) => Stop::Refused(limit),
        error => Stop::Bad(error.to_string()),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Ptr {
    /// No object.
    Null,
    /// A back-reference to the object at `index`, whose class is known when
    /// the stream read it.
    Ref { index: u32, class: Option<Arc<str>> },
    /// An object: its class and the value the class's rule returned.
    Obj { class: Arc<str>, value: V },
}

impl Ptr {
    pub(crate) fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    pub(crate) fn is_ref(&self) -> bool {
        matches!(self, Self::Ref { .. })
    }

    pub(crate) fn is_obj(&self) -> bool {
        matches!(self, Self::Obj { .. })
    }

    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Null => "null",
            Self::Ref { .. } => "ref",
            Self::Obj { .. } => "obj",
        }
    }

    pub(crate) fn obj_class(&self) -> Option<&str> {
        match self {
            Self::Obj { class, .. } => Some(class),
            _ => None,
        }
    }

    pub(crate) fn ref_class(&self) -> Option<&str> {
        match self {
            Self::Ref { class, .. } => class.as_deref(),
            _ => None,
        }
    }

    pub(crate) fn class(&self) -> Option<&str> {
        self.obj_class().or_else(|| self.ref_class())
    }

    pub(crate) fn value(&self) -> Option<&V> {
        match self {
            Self::Obj { value, .. } => Some(value),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) enum V {
    #[default]
    None,
    Bool(bool),
    Int(i64),
    F(f64),
    Str(String),
    Bytes(Vec<u8>),
    List(Vec<V>),
    Map(BTreeMap<String, V>),
    Ptr(Box<Ptr>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ScaleTail {
    pub(crate) name: Option<String>,
    pub(crate) scale: Scale,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Scale {
    pub(crate) factors: [f64; 3],
    pub(crate) center: ScaleCenter,
    pub(crate) bodies: Option<Vec<u32>>,
}

/// The point a `moScale_c` object scales about, by its center word
/// (sldprt.md §2.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScaleCenter {
    /// The centroid of the scaled bodies: word `0`.
    Centroid,
    /// The model origin: word `1`.
    Origin,
}

impl ScaleCenter {
    pub(crate) fn from_word(word: u32) -> Option<Self> {
        match word {
            0 => Some(Self::Centroid),
            1 => Some(Self::Origin),
            _ => None,
        }
    }

    pub(crate) fn property(self) -> &'static str {
        match self {
            Self::Centroid => "Centroid",
            Self::Origin => "Origin",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct CabinetTail {
    pub(crate) name: Option<String>,
    pub(crate) selector: u16,
    pub(crate) option: Option<u16>,
    pub(crate) values: [f64; 2],
    pub(crate) word: u16,
}

impl V {
    pub(crate) fn map<const N: usize>(pairs: [(&str, V); N]) -> Self {
        Self::Map(
            pairs
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect(),
        )
    }

    pub(crate) fn get(&self, key: &str) -> &V {
        static NONE: V = V::None;
        match self {
            Self::Map(map) => map.get(key).unwrap_or(&NONE),
            _ => &NONE,
        }
    }

    pub(crate) fn set(&mut self, key: &str, value: V) {
        if let Self::Map(map) = self {
            map.insert(key.to_owned(), value);
        }
    }

    pub(crate) fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(value) => Some(*value),
            Self::Bool(value) => Some(i64::from(*value)),
            _ => None,
        }
    }

    pub(crate) fn as_f64(&self) -> Option<f64> {
        match self {
            Self::F(value) => Some(*value),
            Self::Int(value) => cadmpeg_core::convert::f64_from_i64(*value),
            _ => None,
        }
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(value) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn as_list(&self) -> Option<&[V]> {
        match self {
            Self::List(value) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn truthy(&self) -> bool {
        match self {
            Self::None => false,
            Self::Bool(value) => *value,
            Self::Int(value) => *value != 0,
            Self::F(value) => *value != 0.0,
            Self::Str(value) => !value.is_empty(),
            Self::Bytes(value) => !value.is_empty(),
            Self::List(value) => !value.is_empty(),
            Self::Map(value) => !value.is_empty(),
            Self::Ptr(_) => true,
        }
    }
}

impl From<Ptr> for V {
    fn from(value: Ptr) -> Self {
        Self::Ptr(Box::new(value))
    }
}

impl From<i64> for V {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<u32> for V {
    fn from(value: u32) -> Self {
        Self::Int(i64::from(value))
    }
}

impl From<u16> for V {
    fn from(value: u16) -> Self {
        Self::Int(i64::from(value))
    }
}

impl From<u8> for V {
    fn from(value: u8) -> Self {
        Self::Int(i64::from(value))
    }
}

impl From<f64> for V {
    fn from(value: f64) -> Self {
        Self::F(value)
    }
}

impl From<bool> for V {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<String> for V {
    fn from(value: String) -> Self {
        Self::Str(value)
    }
}

impl From<&str> for V {
    fn from(value: &str) -> Self {
        Self::Str(value.to_owned())
    }
}

impl<T: Into<V>> From<Vec<T>> for V {
    fn from(value: Vec<T>) -> Self {
        Self::List(value.into_iter().map(Into::into).collect())
    }
}

impl<T: Into<V>> From<Option<T>> for V {
    fn from(value: Option<T>) -> Self {
        value.map_or(Self::None, Into::into)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Trace {
    pub(crate) class: Arc<str>,
    pub(crate) body: usize,
    pub(crate) at: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParameterRecord {
    pub(crate) class: Arc<str>,
    pub(crate) name: V,
    pub(crate) value: f64,
    pub(crate) at: usize,
    /// Where the value (an f64, or the integer's u32) starts.
    pub(crate) value_at: usize,
    /// The object identifier after the trailer's zero byte and tolerance
    /// pointer (§2.3); `None` where the rule reads no identifier.
    pub(crate) object_id: Option<u32>,
}

const PROFILE_FAMILY: [&str; 3] = [
    "moProfileFeature_c",
    "moOriginProfileFeature_c",
    "moSketchBlockDef_c",
];

/// The class of the object an `sgSketch` tail's plane pointer names (§2.3).
const PLANE_CLASS: &str = "moCompRefPlane_c";

/// The feature number of a plane written in place (§2.3).
const IN_PLACE_PLANE: u32 = u32::MAX;

/// The word that opens a class declaration (`ff ff`).
const NEW_CLASS_WORD: u16 = 0xffff;

const FIELD_WORD_CEILING: u16 = 0x100;

const MARK_RECORD_CLASS: &str = "moPMarkRecord_c";

const TAG_LEN: usize = 2;

const LONG_TAG_LEN: usize = 6;

const OPENING_BYTES: usize = 6;

const PASSED_INDICES: u32 = 4;

/// Whether a class tag that lies above the index its declaration took names that class
/// (sldprt.md §2.3).
#[derive(PartialEq, Eq)]
enum PassedIndices {
    /// It names the class.
    Names,
    /// It names no class: a walk that tests a candidate opening count (§2.2) reads no class that
    /// the tested count did not give it.
    Unread,
}

const HOP_CLASS_SUFFIX: &str = "IdRep_c";

const HOP_IDENTITY_CLASS: &str = "moFR_c";

/// The object pointer that ends an `sgSketch` tail and names the sketch's
/// plane (`docs/formats/sldprt.md` §2.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SketchPlanePointer {
    pub(crate) site: usize,
    pub(crate) plane: Option<PlaneObject>,
}

/// A `moCompRefPlane_c` object the walk read to its end (§2.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PlaneObject {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) feature: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct GlyphOutline {
    pub(crate) loop_segment_counts: Vec<u32>,
    pub(crate) segment_kinds: Vec<u32>,
    pub(crate) segment_point_counts: Vec<u32>,
    pub(crate) points: Vec<[f64; 3]>,
}

impl GlyphOutline {
    pub(crate) fn closed_loop_count(&self) -> Option<usize> {
        let mut segment = 0usize;
        let mut point = 0usize;
        let mut closed = 0usize;
        for count in &self.loop_segment_counts {
            let mut first = None;
            let mut previous = None;
            let mut connected = *count != 0;
            for _ in 0..*count {
                self.segment_kinds.get(segment)?;
                let count = usize::try_from(*self.segment_point_counts.get(segment)?).ok()?;
                if count < 2 {
                    return None;
                }
                let end = point.checked_add(count)?;
                let points = self.points.get(point..end)?;
                if points.iter().flatten().any(|value| !value.is_finite()) {
                    return None;
                }
                let start = points[0];
                if previous.is_some_and(|previous| previous != start) {
                    connected = false;
                }
                first.get_or_insert(start);
                previous = points.last().copied();
                point = end;
                segment += 1;
            }
            closed += usize::from(connected && first == previous);
        }
        (segment == self.segment_kinds.len()
            && segment == self.segment_point_counts.len()
            && point == self.points.len())
        .then_some(closed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct WalkedCharacter {
    pub(crate) position: [f64; 3],
    pub(crate) loops: u32,
    pub(crate) normal: [f64; 3],
}

/// A `moDimText_c` object the walk read to its end (§2.3).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedText {
    pub(crate) outline: Arc<GlyphOutline>,
    pub(crate) characters: Vec<WalkedCharacter>,
    pub(crate) at: usize,
    pub(crate) content: String,
    pub(crate) position: [f64; 3],
    pub(crate) format: Option<WalkedCharFormat>,
    pub(crate) on_path: bool,
}

/// A `utCharFormat_c` object the walk read (§2.3).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedCharFormat {
    pub(crate) outline: Arc<GlyphOutline>,
    pub(crate) at: usize,
    pub(crate) font: String,
    pub(crate) size: TextSize,
}

/// The size a `utCharFormat_c` states (§2.3).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum TextSize {
    /// The cap height slot, in metres.
    CapHeight(f64),
    /// The font size, in points, after a cap height slot of `-1`.
    Points(u32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WalkedFaceHop {
    pub(crate) class: String,
    pub(crate) fid: u32,
    pub(crate) ts: u32,
    pub(crate) own: Vec<u8>,
    pub(crate) wraps: Option<(Box<WalkedFaceHop>, Vec<u32>)>,
}

impl WalkedFaceHop {
    pub(crate) fn list(&self) -> Option<Vec<u32>> {
        use crate::resolved_features::hops::{face_id_list, wrapper_list};
        match &self.wraps {
            None => face_id_list(&self.class, self.fid, self.ts, &self.own),
            Some((inner, words)) => {
                wrapper_list(&self.class, self.fid, self.ts, words, &inner.list()?)
            }
        }
    }

    pub(crate) fn names_edge(&self) -> bool {
        self.class.ends_with(EDGE_IDENTITY_SUFFIX)
            || self.class == PROJECTED_LINE_IDENTITY
            || (self.class == EXTENSION_NEIGHBOR_IDENTITY
                && self
                    .wraps
                    .as_ref()
                    .is_some_and(|(inner, _)| inner.names_edge()))
    }

    pub(crate) fn unlisted(&self) -> bool {
        use crate::resolved_features::hops::{listed_class, own_words};
        let listed = match &self.wraps {
            None => own_words(&self.class).is_some(),
            Some(_) => listed_class(&self.class),
        };
        !listed
            || self
                .wraps
                .as_ref()
                .is_some_and(|(inner, _)| inner.unlisted())
    }
}

fn only_in<'a, T>(kept: &'a [(usize, T)], span: &std::ops::Range<usize>) -> Option<&'a T> {
    let first = kept.partition_point(|(at, _)| *at < span.start);
    let mut held = kept[first..].iter().take_while(|(at, _)| *at < span.end);
    match (held.next(), held.next()) {
        (Some((_, entry)), None) => Some(entry),
        _ => None,
    }
}

const FACE_IDENTITY_SUFFIX: &str = "SurfIdRep_c";
const EDGE_IDENTITY_SUFFIX: &str = "EdgeIdRep_c";
const PROJECTED_LINE_IDENTITY: &str = "moPLineProjIdRep_c";
const EXTENSION_NEIGHBOR_IDENTITY: &str = "moSurfExtNeighborIdRep_c";

/// The data of a surface extension (`moExtendRefSurfaceData_c`) that the walk read.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedExtension {
    /// Where the data ends: the object of its limit follows.
    pub(crate) at: usize,
    /// What each of its edges names.
    pub(crate) edges: Vec<Option<WalkedEntity>>,
    /// Whether it ends at the entity that the next object names, not at a distance.
    pub(crate) up_to: bool,
    /// Whether the feature makes faces of its own (`moExtensionSurfIdRep_c`).
    pub(crate) own_faces: bool,
}

/// One `moFaceRef_c` object read inside an archive walk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WalkedFaceReference {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) marker: usize,
    pub(crate) hops: Vec<WalkedFaceHop>,
}

/// The sources of a sweep that the walk read, by the numbers of their features.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedSweep {
    pub(crate) name: String,
    pub(crate) section: Option<u32>,
    pub(crate) path: Option<u32>,
    /// The curves of the path in its sketch, by their chain identifiers, in
    /// the order of the path.
    pub(crate) chain: Option<Vec<u32>>,
    pub(crate) options: Option<WalkedSweepOptions>,
    pub(crate) curve: WalkedSweepCurve,
}

/// The curve feature that the pointer after the options of a sweep refers to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WalkedSweepCurve {
    /// The walk did not read the pointer or the class that it refers to.
    Unread,
    /// The pointer is null.
    None,
    /// The class of the curve feature.
    Class(String),
}

/// The options of a sweep that the walk read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct WalkedSweepOptions {
    /// The wall type of a thin sweep.
    pub(crate) thin: Option<u32>,
    /// The diameter in metres of a generated circular section.
    pub(crate) diameter_m: Option<f64>,
}

/// The values of a cosmetic thread (`moCThreadData_c`) that the walk read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ThreadValues {
    /// Where the values stand.
    pub(crate) at: usize,
    /// The threads on one millimetre of the axis. `1` is also written where
    /// the thread has another pitch.
    pub(crate) per_mm: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedThread {
    pub(crate) name: String,
    pub(crate) size: String,
    pub(crate) profile: String,
    pub(crate) axis: [f64; 6],
    pub(crate) start: Option<Vec<Vec<u32>>>,
    pub(crate) end: WalkedThreadEnd,
    pub(crate) face: Option<Vec<u32>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WalkedThreadEnd {
    /// No reference: the dimension of the length states the end.
    Stated,
    /// A face, with its list.
    Face(Option<Vec<u32>>),
    /// An edge, with the lists of its faces.
    Edge(Option<Vec<Vec<u32>>>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ComponentPath {
    pub(crate) assembly: String,
    pub(crate) instances: Vec<String>,
    pub(crate) configuration: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WalkedContext {
    pub(crate) at: usize,
    pub(crate) own: bool,
    pub(crate) path: Arc<ComponentPath>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ForeignEntity {
    pub(crate) target: Option<Arc<ComponentPath>>,
    pub(crate) own: Option<Arc<ComponentPath>>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedEndSpec {
    pub(crate) header: usize,
    pub(crate) kind_at: usize,
    pub(crate) end: usize,
    pub(crate) target: Option<WalkedEndTarget>,
    pub(crate) marks: [usize; 3],
    pub(crate) references: Option<Vec<Option<WalkedEndTarget>>>,
    /// The normal of the plane or the direction of the line that the end spec names as the
    /// direction of its extrusion, in model coordinates.
    pub(crate) direction: Option<[f64; 3]>,
}

/// One curve of a contact of a fill surface (`moCurveContactData_c`) that the walk read.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedCurveContact {
    /// Where the object ends.
    pub(crate) end: usize,
    /// What the component of its curve reference names.
    pub(crate) curve: Option<WalkedEntity>,
    /// The word that ends it: how the surface meets the curve. `None` where the walk did not
    /// find that word.
    pub(crate) condition: Option<u32>,
}

/// What a component of a reference names in this part (`sldprt.md` §2.3), each face by its
/// `FACE_ID_2001` list.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum WalkedEntity {
    /// The reference plane or the reference axis of a feature, by the feature's number.
    Datum(u32),
    /// A face.
    Face(Vec<u32>),
    /// An edge, by the faces beside it and at its ends.
    Edge(Vec<Vec<u32>>),
    /// An edge by an identity of its own, or a face by an identity of a class that has no list.
    Identity(Box<WalkedFaceHop>),
    /// An edge, by the identities of the two faces beside it and of what lies at its ends, where a
    /// face has no list.
    Beside(Vec<WalkedFaceHop>),
    /// A vertex, by the faces that meet at it.
    Vertex(Vec<Vec<u32>>),
    /// A body, by the list of the face that its component names. `None` for a body of another
    /// document, and for a face without a list.
    Body(Option<Vec<u32>>),
    /// A point of the sketch whose feature has the number `sketch`, and the model position, in
    /// metres, that the reference stores after its handle block.
    SketchPoint { sketch: u32, held: Option<[f64; 3]> },
    /// The sketch whose feature has this number.
    Sketch(u32),
}

impl WalkedEntity {
    /// Whether the entity is an edge.
    pub(crate) fn is_edge(&self) -> bool {
        match self {
            Self::Edge(_) | Self::Beside(_) => true,
            Self::Identity(hop) => hop.names_edge(),
            _ => false,
        }
    }
}

/// A chamfer, whose object lists hold edges and faces as those of a fillet do.
const CHAMFER_CLASS: &str = "Chamfer_c";

/// An object list whose members the walk read.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedList {
    /// The tag position of the list.
    pub(crate) at: usize,
    /// What each member names, where it names an entity.
    pub(crate) members: Vec<Option<WalkedEntity>>,
}

impl WalkedEntity {
    /// Whether the entity is a face.
    pub(crate) fn names_face(&self) -> bool {
        match self {
            Self::Face(_) => true,
            Self::Identity(hop) => !hop.names_edge(),
            _ => false,
        }
    }
}

/// The classes of the components that a [`WalkedEntity`] states.
const ENTITY_CLASSES: &[&str] = &[
    PLANE_CLASS,
    "moCompRefAxis_c",
    "moCompFace_c",
    "moCompEdge_c",
    "moCompVertex_c",
    SKETCH_ENTITY_CLASS,
    "moCompSolidBody_c",
    "moCompSurfaceBody_c",
];
/// The three i32 `-12345` of a handle block.
const HANDLE_RUN: [u8; 12] = [
    0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff,
];
const HELD_LINE_REACH: usize = 64;
/// The bytes from that block's run to the seven f64 of the line.
const HELD_LINE_LEAD: usize = 32;
/// Those bytes where no i32 `-1` follows the version.
const HELD_LINE_SHORT_LEAD: usize = 28;
const EPS_HELD_DIRECTION: f64 = 1.0e-9;

const REFERENCE_CLASSES: &[&str] = &["moFaceRef_c", "moEdgeRef_c", "moVertexRef_c"];
/// The classes of the component of a curve that a fill surface meets.
const CONTACT_CLASSES: &[&str] = &[
    "moCompEdge_c",
    PROFILE_CLASS,
    "moCompRefCurve_c",
    "moCompReferenceCurve_c",
];
/// The classes of a component that names a body.
const BODY_CLASSES: &[&str] = &["moCompSolidBody_c", "moCompSurfaceBody_c"];
const PROFILE_CLASS: &str = "moCompProfile_c";
const SKETCH_ENTITY_CLASS: &str = "moCompSketchEntHandle_c";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MeshSource {
    /// Its own object holds the mesh.
    Held,
    /// The feature of this number holds the mesh.
    Feature(u32),
}

/// The plane of a mirror of features (`moMirrorPattern_c`) or of bodies (`moMirrorSolid_c`) that the
/// walk read.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedMirror {
    pub(crate) name: String,
    pub(crate) plane: WalkedEntity,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct WalkedLine {
    pub(crate) at: usize,
    pub(crate) sketch: u32,
    pub(crate) slot: u16,
    /// The seven f64 after the handle block of the component: the length of the line, its start
    /// and its direction, in metres and model coordinates.
    pub(crate) held: [f64; 7],
}

/// The radius that an `edgeRadiusObject_c` of a fillet gives to one edge.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedRadius {
    /// The tag position of the object.
    pub(crate) at: usize,
    /// The name of its radius dimension.
    pub(crate) name: String,
    /// The edge, where its component names one.
    pub(crate) edge: Option<WalkedEntity>,
}

/// The classes of a fillet.
const FILLET_CLASSES: &[&str] = &["Fillet_c", "VarFillet_c"];

/// What a `Chamfer_c` that the walk read selects.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedChamfer {
    pub(crate) name: String,
    pub(crate) selected: Vec<Option<WalkedEntity>>,
    pub(crate) edge: Vec<Vec<u32>>,
    pub(crate) reference: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedStart {
    pub(crate) kind_at: usize,
    pub(crate) end: usize,
    pub(crate) target: WalkedEndTarget,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ForeignVertex {
    pub(crate) class: String,
    pub(crate) lists: Vec<Vec<u32>>,
    pub(crate) place: ForeignEntity,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum WalkedEndTarget {
    /// One face: the offset of its reference's 16-byte marker, and the `FACE_ID_2001` list of the
    /// reference's first hop.
    Face {
        marker: usize,
        list: Option<Vec<u32>>,
        foreign: Option<ForeignEntity>,
    },
    /// A vertex; `at` is the tag position of its reference, and `entity` what it names in this
    /// part.
    Vertex {
        at: usize,
        entity: Option<WalkedEntity>,
        /// What it names in another document of the assembly.
        foreign: Option<ForeignVertex>,
    },
    /// The reference plane of a feature, by the feature's number.
    Plane(u32),
    /// A body, by the `FACE_ID_2001` list of a face of it.
    Body(Vec<u32>),
}

/// A sketch's profile body: the compressed body of its `sgSketch` tail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProfileBody {
    /// Where the body's nested stream starts: its u32 `B`.
    pub(crate) stream: usize,
    pub(crate) owner: usize,
}

/// The end a fillet of `swVersion` 6000 to 9000 was read through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FilletEnd {
    /// Its radius entries.
    Entries,
    /// Its short end block.
    EndBlock,
}

pub(crate) type ClassTable = LayeredMap<u32, Arc<str>>;

pub(crate) struct Reader<'b> {
    pub(crate) b: &'b [u8],
    /// The decode context that charges the walk and caps its nesting.
    ctx: &'b DecodeContext<'b>,
    depth_stopped: bool,
    pub(crate) p: usize,
    pub(crate) known: ClassTable,
    pub(crate) counter: u32,
    pub(crate) objs: ClassTable,
    pub(crate) trace: Vec<Trace>,
    /// The file's `swVersion`.
    pub(crate) ver: Option<u32>,
    pub(crate) compact_base_body: bool,
    pub(crate) st: super::rules::State,
    pub(crate) parameters: Vec<ParameterRecord>,
    pub(crate) mates: Vec<V>,
    pub(crate) depth: usize,
    pub(crate) favflag: Option<usize>,
    pub(crate) open: Vec<(Arc<str>, usize)>,
    pub(crate) checkpoints: Vec<Checkpoint>,
    pub(crate) ends: LayeredMap<usize, usize>,
    pub(crate) profile_bodies: Vec<ProfileBody>,
    pub(crate) sketch_planes: Vec<SketchPlanePointer>,
    pub(crate) plane_objects: LayeredMap<usize, PlaneObject>,
    pub(crate) sweeps: Vec<WalkedSweep>,
    /// The curve identifiers of each `moSketchChain_c` read, with the position
    /// after the object, in stream order.
    pub(crate) sketch_chains: Vec<(usize, Vec<u32>)>,
    /// Every `moFaceRef_c` object read, in stream order.
    pub(crate) face_refs: Vec<WalkedFaceReference>,
    pub(crate) edge_refs: Vec<(usize, Vec<Vec<u32>>)>,
    /// The hop that names the edge itself in each edge reference that has one, with the position
    /// of the reference's marker.
    edge_identities: Vec<(usize, WalkedFaceHop)>,
    /// The hops of each edge reference with two faces beside the edge and a hop that has no list,
    /// with the position of the reference's marker.
    edge_sides: Vec<(usize, Vec<WalkedFaceHop>)>,
    pub(crate) end_specs: Vec<WalkedEndSpec>,
    /// The vector of the direction reference that the end spec being read holds.
    pub(crate) end_direction: Option<[f64; 3]>,
    /// The modeled threads read, in stream order.
    pub(crate) threads: Vec<WalkedThread>,
    pub(crate) flat_faces: Vec<(String, Vec<u32>)>,
    pub(crate) lines: Vec<WalkedLine>,
    /// The values of the cosmetic threads read, in stream order.
    pub(crate) thread_values: Vec<ThreadValues>,
    /// Where the body of each `moThinSpec_c` object read starts, and its wall type, in stream
    /// order.
    pub(crate) thin_walls: Vec<(usize, u32)>,
    /// Where each `moRevEndSpec_c` body read starts, and its end condition, in stream order.
    pub(crate) turn_ends: Vec<(usize, u32)>,
    /// Where each `moRevolvSurfData_c` body read starts, and its reverse byte, in stream order.
    pub(crate) surface_turns: Vec<(usize, u32)>,
    /// The chamfers read, in stream order.
    pub(crate) chamfers: Vec<WalkedChamfer>,
    pub(crate) mesh_sources: Vec<(u32, MeshSource)>,
    /// The lengths that `moDisplayDistanceDim_c` objects show, in metres, each with the position of its
    /// object, and none for a display object of another class.
    pub(crate) displayed: Vec<(usize, Option<f64>)>,
    /// The value that the handle of the display dimension being read holds.
    pub(crate) handle_value: Option<f64>,
    /// The numbers of the features that the block of each feature object names as its children, by
    /// the number of the feature, in stream order.
    pub(crate) feature_children: Vec<(u32, Vec<u32>)>,
    /// The number of each feature read, by the position of its tag.
    pub(crate) feature_numbers: LayeredMap<usize, u32>,
    /// The surface extensions read, in stream order.
    pub(crate) extensions: Vec<WalkedExtension>,
    /// The curves of the contacts of fill surfaces, in stream order.
    pub(crate) curve_contacts: Vec<WalkedCurveContact>,
    /// The name of each solid loft read and the word that states whether it merges its result, in
    /// stream order.
    pub(crate) loft_merges: Vec<(String, u32)>,
    /// The body mirrors whose plane names one entity, in stream order.
    pub(crate) mirrors: Vec<WalkedMirror>,
    pub(crate) combine_words: Vec<(usize, u32)>,
    /// The identity hops that the objects read name, in stream order, each with the position after
    /// the pointer or the hop that names it.
    hop_reads: Vec<(usize, Arc<WalkedFaceHop>)>,
    /// What each component names, by the position of its tag. A component whose entity is of
    /// another document or not read has none.
    pub(super) entities: LayeredMap<usize, Option<WalkedEntity>>,
    /// Where each face, edge or vertex reference read ends, by the position of its tag.
    references: LayeredMap<usize, usize>,
    pub(crate) entity_reads: Vec<(usize, Option<WalkedEntity>)>,
    /// What the components of each object list of a fillet name, by the tag position of the list.
    pub(crate) fillet_lists: Vec<WalkedList>,
    /// The radii of single edges of fillets, in stream order.
    pub(crate) edge_radii: Vec<WalkedRadius>,
    /// Every `moFromEndSpec_c` object read that starts at a named entity, in stream order.
    pub(crate) starts: Vec<WalkedStart>,
    pub(crate) start_types: Vec<(usize, u32)>,
    pub(crate) plane_face_refs: LayeredMap<usize, Vec<usize>>,
    scoped_face_refs: LayeredMap<usize, Vec<usize>>,
    id_reps: LayeredMap<usize, Arc<WalkedFaceHop>>,
    fr_ids: LayeredMap<usize, (u32, u32)>,
    active_face_refs: Vec<(usize, usize, Vec<Arc<WalkedFaceHop>>)>,
    /// The text of each `moCStringHandle_c` object, by its tag position.
    strings: LayeredMap<usize, String>,
    /// The component path of each reference chain and of its feature list, by tag position.
    component_paths: LayeredMap<usize, Arc<ComponentPath>>,
    /// The document path and the instance name of each external feature read, by its tag position.
    external_features: LayeredMap<usize, [Option<String>; 2]>,
    pub(crate) contexts: Vec<WalkedContext>,
    pub(crate) names: LayeredMap<usize, String>,
    pub(crate) marks: Vec<MarkOwner>,
    pub(crate) jumped: bool,
    pub(crate) native_body_lists: Arc<Vec<V>>,
    pub(crate) hole_scopes: Vec<(u32, Vec<u32>)>,
    /// The identifiers of the bodies that each feature body head makes, with the start of the
    /// feature object.
    pub(crate) made_bodies: Vec<(usize, Vec<u32>)>,
    /// The body lists of the hole scopes: the object identifier of the hole, where its list
    /// starts, and its count.
    pub(crate) hole_targets: Vec<(u32, usize, usize)>,
    pub(crate) cabinet_tails: Vec<CabinetTail>,
    pub(crate) block_flags: Vec<(u32, usize)>,
    pub(crate) scale_tails: Vec<ScaleTail>,
    pub(crate) macro_meshes: Vec<(u32, u32)>,
    pub(crate) texts: Vec<WalkedText>,
    pub(crate) char_formats: Vec<WalkedCharFormat>,
    pub(crate) layout_assumptions: Vec<String>,
    pub(crate) chamfer_identity_tails: Vec<(u32, u16)>,
    pub(crate) fillet_zero_blocks: Vec<(usize, u32)>,
    pub(crate) sheet_allowances: Vec<(String, [u8; 5])>,
    pub(crate) positions: LayeredMap<u32, usize>,
    /// The opening of the body of each class this stream declared, by the map index its declaration
    /// took.
    declared_openings: LayeredMap<u32, [u8; OPENING_BYTES]>,
    /// Whether a class tag above the index its declaration took names that class.
    passed_indices: PassedIndices,
    pub(crate) profile_inputs: Vec<(String, String)>,
    pub(crate) pattern_seeds: Vec<PatternSeedList>,
    pub(crate) base_bodies: Vec<BaseBody>,
    pub(crate) stop_site: Option<StopSite>,
    pub(crate) stop_open: Vec<usize>,
    pub(crate) last_tag: Option<(usize, u16)>,
    /// The end a fillet of `swVersion` 6000 to 9000 was read through, or `None` while no such
    /// fillet has ended. A speculative read restores the previous value.
    fillet_end: Option<FilletEnd>,
    /// Tag of the `Chamfer_c` open at the stop, or of the refused object when that object is
    /// the chamfer. Cleared with [`Self::stop_site`].
    stop_chamfer: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BaseBody {
    pub(crate) lane: String,
    pub(crate) name: String,
    pub(crate) assumed: bool,
    pub(crate) tail_unread: bool,
    pub(crate) properties: BTreeMap<String, String>,
}

/// A feature pattern's seed list as the walk read it (sldprt.md §2.3).
#[derive(Debug, Clone)]
pub(crate) struct PatternSeedList {
    pub(crate) at: usize,
    pub(crate) seeds: Vec<Option<u32>>,
    pub(crate) parameters: Vec<ParameterRecord>,
    /// A circular pattern's axis tail: its seven f64 and the byte after them.
    pub(crate) axis: Option<([f64; 7], u8)>,
    pub(crate) axis_line: bool,
    pub(crate) other_sources: bool,
    pub(crate) mirror_plane: Option<PlaneObject>,
    pub(crate) body_sources: Option<(usize, usize)>,
    pub(crate) axis_reference: Option<usize>,
    pub(crate) axis_entity: Option<WalkedEntity>,
    pub(crate) directions: [Option<WalkedEntity>; 2],
    pub(crate) body_carrier: Option<PatternBodyCarrier>,
    pub(crate) reverse: Option<[bool; 2]>,
}

/// The values of a circular body pattern that have no portable
/// interpretation (sldprt.md §2.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PatternBodyCarrier {
    pub(crate) helper_byte: u8,
    pub(crate) end: Option<PatternBodyEnd>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PatternBodyEnd {
    pub(crate) rows: Vec<(u32, Vec<u32>)>,
    pub(crate) body_ids: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MarkOwner {
    pub(crate) at: usize,
    pub(crate) end: usize,
    pub(crate) owner: Option<String>,
    pub(crate) holder: Option<usize>,
}

const CHECKPOINTS_KEPT: usize = 16;

#[derive(Debug, Clone)]
pub(crate) struct Checkpoint {
    pub(crate) at: usize,
    pub(crate) known: ClassTable,
    pub(crate) counter: u32,
}

pub(crate) struct Snapshot {
    p: usize,
    counter: u32,
    positions: LayeredMap<u32, usize>,
    objs: ClassTable,
    known: ClassTable,
    declared_openings: LayeredMap<u32, [u8; OPENING_BYTES]>,
    trace: usize,
    parameters: usize,
    mates: usize,
    ver: Option<u32>,
    compact_base_body: bool,
    st: super::rules::State,
    favflag: Option<usize>,
    depth: usize,
    open: Vec<(Arc<str>, usize)>,
    ends: LayeredMap<usize, usize>,
    profile_bodies: usize,
    sketch_planes: usize,
    plane_objects: LayeredMap<usize, PlaneObject>,
    sweeps: usize,
    sketch_chains: usize,
    face_refs: usize,
    end_specs: usize,
    edge_refs: usize,
    edge_identities: usize,
    edge_sides: usize,
    threads: usize,
    flat_faces: usize,
    lines: usize,
    thread_values: usize,
    thin_walls: usize,
    turn_ends: usize,
    surface_turns: usize,
    chamfers: usize,
    mesh_sources: usize,
    displayed: usize,
    handle_value: Option<f64>,
    feature_children: usize,
    feature_numbers: LayeredMap<usize, u32>,
    extensions: usize,
    curve_contacts: usize,
    loft_merges: usize,
    mirrors: usize,
    combine_words: usize,
    hop_reads: usize,
    entities: LayeredMap<usize, Option<WalkedEntity>>,
    /// Where each face, edge or vertex reference read ends, by the position of its tag.
    references: LayeredMap<usize, usize>,
    entity_reads: usize,
    fillet_lists: usize,
    edge_radii: usize,
    starts: usize,
    plane_face_refs: LayeredMap<usize, Vec<usize>>,
    scoped_face_refs: LayeredMap<usize, Vec<usize>>,
    strings: LayeredMap<usize, String>,
    component_paths: LayeredMap<usize, Arc<ComponentPath>>,
    external_features: LayeredMap<usize, [Option<String>; 2]>,
    start_types: usize,
    contexts: usize,
    id_reps: LayeredMap<usize, Arc<WalkedFaceHop>>,
    fr_ids: LayeredMap<usize, (u32, u32)>,
    active_face_refs: Vec<(usize, usize, Vec<Arc<WalkedFaceHop>>)>,
    names: LayeredMap<usize, String>,
    marks: usize,
    jumped: bool,
    native_body_lists: Arc<Vec<V>>,
    hole_scopes: usize,
    made_bodies: usize,
    hole_targets: usize,
    cabinet_tails: usize,
    block_flags: usize,
    scale_tails: usize,
    macro_meshes: usize,
    texts: usize,
    char_formats: usize,
    layout_assumptions: usize,
    chamfer_identity_tails: usize,
    fillet_zero_blocks: usize,
    profile_inputs: usize,
    pattern_seeds: usize,
    base_bodies: usize,
    sheet_allowances: usize,
    fillet_end: Option<FilletEnd>,
}

impl<'b> Reader<'b> {
    pub(crate) fn new(
        ctx: &'b DecodeContext<'b>,
        b: &'b [u8],
        pos: usize,
        known: HashMap<u32, Arc<str>>,
        counter: u32,
        ver: Option<u32>,
    ) -> Self {
        Self {
            b,
            ctx,
            depth_stopped: false,
            p: pos,
            known: known.into(),
            counter,
            objs: ClassTable::default(),
            trace: Vec::new(),
            ver,
            compact_base_body: false,
            st: super::rules::State::default(),
            parameters: Vec::new(),
            mates: Vec::new(),
            depth: 0,
            favflag: None,
            open: Vec::new(),
            ends: LayeredMap::default(),
            profile_bodies: Vec::new(),
            sketch_planes: Vec::new(),
            plane_objects: LayeredMap::default(),
            sweeps: Vec::new(),
            sketch_chains: Vec::new(),
            face_refs: Vec::new(),
            end_specs: Vec::new(),
            end_direction: None,
            edge_refs: Vec::new(),
            edge_identities: Vec::new(),
            edge_sides: Vec::new(),
            threads: Vec::new(),
            flat_faces: Vec::new(),
            lines: Vec::new(),
            thread_values: Vec::new(),
            thin_walls: Vec::new(),
            turn_ends: Vec::new(),
            surface_turns: Vec::new(),
            chamfers: Vec::new(),
            mesh_sources: Vec::new(),
            displayed: Vec::new(),
            handle_value: None,
            feature_children: Vec::new(),
            feature_numbers: LayeredMap::default(),
            extensions: Vec::new(),
            curve_contacts: Vec::new(),
            loft_merges: Vec::new(),
            mirrors: Vec::new(),
            combine_words: Vec::new(),
            hop_reads: Vec::new(),
            entities: LayeredMap::default(),
            references: LayeredMap::default(),
            entity_reads: Vec::new(),
            fillet_lists: Vec::new(),
            edge_radii: Vec::new(),
            starts: Vec::new(),
            plane_face_refs: LayeredMap::default(),
            scoped_face_refs: LayeredMap::default(),
            id_reps: LayeredMap::default(),
            strings: LayeredMap::default(),
            component_paths: LayeredMap::default(),
            external_features: LayeredMap::default(),
            start_types: Vec::new(),
            contexts: Vec::new(),
            fr_ids: LayeredMap::default(),
            active_face_refs: Vec::new(),
            names: LayeredMap::default(),
            marks: Vec::new(),
            jumped: false,
            native_body_lists: Arc::default(),
            hole_scopes: Vec::new(),
            made_bodies: Vec::new(),
            hole_targets: Vec::new(),
            cabinet_tails: Vec::new(),
            block_flags: Vec::new(),
            scale_tails: Vec::new(),
            macro_meshes: Vec::new(),
            texts: Vec::new(),
            char_formats: Vec::new(),
            layout_assumptions: Vec::new(),
            chamfer_identity_tails: Vec::new(),
            fillet_zero_blocks: Vec::new(),
            sheet_allowances: Vec::new(),
            positions: LayeredMap::default(),
            declared_openings: LayeredMap::default(),
            passed_indices: PassedIndices::Names,
            profile_inputs: Vec::new(),
            pattern_seeds: Vec::new(),
            base_bodies: Vec::new(),
            stop_site: None,
            stop_open: Vec::new(),
            last_tag: None,
            fillet_end: None,
            stop_chamfer: None,
            checkpoints: Vec::new(),
        }
    }

    pub(crate) fn note_fillet_end(&mut self, end: FilletEnd) {
        self.fillet_end = Some(end);
    }

    pub(crate) fn note_refused_class(&mut self, class: &str, at: usize) {
        self.stop_chamfer = if class == "Chamfer_c" {
            Some(at)
        } else {
            self.open
                .iter()
                .rev()
                .find(|(name, _)| name.as_ref() == "Chamfer_c")
                .map(|(_, open)| *open)
        };
    }

    pub(crate) fn stopped_chamfer_after_short_end(&self) -> Option<usize> {
        if self.fillet_end.is_some() {
            self.stop_chamfer
        } else {
            None
        }
    }

    pub(crate) fn mark(&mut self) {
        if self
            .checkpoints
            .last()
            .is_some_and(|last| last.at == self.p)
        {
            self.checkpoints.pop();
        }
        if self.checkpoints.len() == CHECKPOINTS_KEPT {
            self.checkpoints.remove(0);
        }
        self.checkpoints.push(Checkpoint {
            at: self.p,
            known: self.known.clone(),
            counter: self.counter,
        });
    }

    pub(crate) fn snapshot(&self) -> Snapshot {
        Snapshot {
            p: self.p,
            counter: self.counter,
            positions: self.positions.clone(),
            objs: self.objs.clone(),
            known: self.known.clone(),
            declared_openings: self.declared_openings.clone(),
            trace: self.trace.len(),
            parameters: self.parameters.len(),
            mates: self.mates.len(),
            ver: self.ver,
            compact_base_body: self.compact_base_body,
            st: self.st.clone(),
            favflag: self.favflag,
            depth: self.depth,
            open: self.open.clone(),
            ends: self.ends.clone(),
            profile_bodies: self.profile_bodies.len(),
            sketch_planes: self.sketch_planes.len(),
            plane_objects: self.plane_objects.clone(),
            sweeps: self.sweeps.len(),
            sketch_chains: self.sketch_chains.len(),
            face_refs: self.face_refs.len(),
            end_specs: self.end_specs.len(),
            edge_refs: self.edge_refs.len(),
            edge_identities: self.edge_identities.len(),
            edge_sides: self.edge_sides.len(),
            threads: self.threads.len(),
            flat_faces: self.flat_faces.len(),
            lines: self.lines.len(),
            thread_values: self.thread_values.len(),
            thin_walls: self.thin_walls.len(),
            turn_ends: self.turn_ends.len(),
            surface_turns: self.surface_turns.len(),
            chamfers: self.chamfers.len(),
            mesh_sources: self.mesh_sources.len(),
            displayed: self.displayed.len(),
            handle_value: self.handle_value,
            feature_children: self.feature_children.len(),
            feature_numbers: self.feature_numbers.clone(),
            extensions: self.extensions.len(),
            curve_contacts: self.curve_contacts.len(),
            loft_merges: self.loft_merges.len(),
            mirrors: self.mirrors.len(),
            combine_words: self.combine_words.len(),
            hop_reads: self.hop_reads.len(),
            entities: self.entities.clone(),
            references: self.references.clone(),
            entity_reads: self.entity_reads.len(),
            fillet_lists: self.fillet_lists.len(),
            edge_radii: self.edge_radii.len(),
            starts: self.starts.len(),
            start_types: self.start_types.len(),
            plane_face_refs: self.plane_face_refs.clone(),
            scoped_face_refs: self.scoped_face_refs.clone(),
            id_reps: self.id_reps.clone(),
            strings: self.strings.clone(),
            component_paths: self.component_paths.clone(),
            external_features: self.external_features.clone(),
            contexts: self.contexts.len(),
            fr_ids: self.fr_ids.clone(),
            active_face_refs: self.active_face_refs.clone(),
            names: self.names.clone(),
            marks: self.marks.len(),
            jumped: self.jumped,
            native_body_lists: self.native_body_lists.clone(),
            hole_scopes: self.hole_scopes.len(),
            made_bodies: self.made_bodies.len(),
            hole_targets: self.hole_targets.len(),
            cabinet_tails: self.cabinet_tails.len(),
            block_flags: self.block_flags.len(),
            scale_tails: self.scale_tails.len(),
            macro_meshes: self.macro_meshes.len(),
            texts: self.texts.len(),
            char_formats: self.char_formats.len(),
            layout_assumptions: self.layout_assumptions.len(),
            chamfer_identity_tails: self.chamfer_identity_tails.len(),
            fillet_zero_blocks: self.fillet_zero_blocks.len(),
            profile_inputs: self.profile_inputs.len(),
            pattern_seeds: self.pattern_seeds.len(),
            base_bodies: self.base_bodies.len(),
            sheet_allowances: self.sheet_allowances.len(),
            fillet_end: self.fillet_end,
        }
    }

    pub(crate) fn restore(&mut self, snapshot: Snapshot) {
        self.p = snapshot.p;
        self.counter = snapshot.counter;
        self.objs = snapshot.objs;
        self.known = snapshot.known;
        self.declared_openings = snapshot.declared_openings;
        self.trace.truncate(snapshot.trace);
        self.parameters.truncate(snapshot.parameters);
        self.mates.truncate(snapshot.mates);
        self.ver = snapshot.ver;
        self.compact_base_body = snapshot.compact_base_body;
        self.st = snapshot.st;
        self.favflag = snapshot.favflag;
        self.depth = snapshot.depth;
        self.open = snapshot.open;
        self.ends = snapshot.ends;
        self.profile_bodies.truncate(snapshot.profile_bodies);
        self.sketch_planes.truncate(snapshot.sketch_planes);
        self.plane_objects = snapshot.plane_objects;
        self.sweeps.truncate(snapshot.sweeps);
        self.sketch_chains.truncate(snapshot.sketch_chains);
        self.face_refs.truncate(snapshot.face_refs);
        self.end_specs.truncate(snapshot.end_specs);
        self.edge_refs.truncate(snapshot.edge_refs);
        self.edge_identities.truncate(snapshot.edge_identities);
        self.edge_sides.truncate(snapshot.edge_sides);
        self.threads.truncate(snapshot.threads);
        self.flat_faces.truncate(snapshot.flat_faces);
        self.lines.truncate(snapshot.lines);
        self.thread_values.truncate(snapshot.thread_values);
        self.thin_walls.truncate(snapshot.thin_walls);
        self.turn_ends.truncate(snapshot.turn_ends);
        self.surface_turns.truncate(snapshot.surface_turns);
        self.chamfers.truncate(snapshot.chamfers);
        self.mesh_sources.truncate(snapshot.mesh_sources);
        self.displayed.truncate(snapshot.displayed);
        self.handle_value = snapshot.handle_value;
        self.feature_children.truncate(snapshot.feature_children);
        self.feature_numbers = snapshot.feature_numbers;
        self.extensions.truncate(snapshot.extensions);
        self.curve_contacts.truncate(snapshot.curve_contacts);
        self.loft_merges.truncate(snapshot.loft_merges);
        self.mirrors.truncate(snapshot.mirrors);
        self.combine_words.truncate(snapshot.combine_words);
        self.hop_reads.truncate(snapshot.hop_reads);
        self.entities = snapshot.entities;
        self.references = snapshot.references;
        self.entity_reads.truncate(snapshot.entity_reads);
        self.fillet_lists.truncate(snapshot.fillet_lists);
        self.edge_radii.truncate(snapshot.edge_radii);
        self.starts.truncate(snapshot.starts);
        self.start_types.truncate(snapshot.start_types);
        self.plane_face_refs = snapshot.plane_face_refs;
        self.scoped_face_refs = snapshot.scoped_face_refs;
        self.id_reps = snapshot.id_reps;
        self.strings = snapshot.strings;
        self.component_paths = snapshot.component_paths;
        self.external_features = snapshot.external_features;
        self.contexts.truncate(snapshot.contexts);
        self.fr_ids = snapshot.fr_ids;
        self.active_face_refs = snapshot.active_face_refs;
        self.names = snapshot.names;
        self.marks.truncate(snapshot.marks);
        self.jumped = snapshot.jumped;
        self.native_body_lists = snapshot.native_body_lists;
        self.hole_scopes.truncate(snapshot.hole_scopes);
        self.made_bodies.truncate(snapshot.made_bodies);
        self.hole_targets.truncate(snapshot.hole_targets);
        self.positions = snapshot.positions;
        self.profile_inputs.truncate(snapshot.profile_inputs);
        self.pattern_seeds.truncate(snapshot.pattern_seeds);
        self.base_bodies.truncate(snapshot.base_bodies);
        self.cabinet_tails.truncate(snapshot.cabinet_tails);
        self.block_flags.truncate(snapshot.block_flags);
        self.scale_tails.truncate(snapshot.scale_tails);
        self.macro_meshes.truncate(snapshot.macro_meshes);
        self.texts.truncate(snapshot.texts);
        self.char_formats.truncate(snapshot.char_formats);
        self.layout_assumptions
            .truncate(snapshot.layout_assumptions);
        self.chamfer_identity_tails
            .truncate(snapshot.chamfer_identity_tails);
        self.fillet_zero_blocks
            .truncate(snapshot.fillet_zero_blocks);
        self.sheet_allowances.truncate(snapshot.sheet_allowances);
        self.fillet_end = snapshot.fillet_end;
        self.stop_site = None;
        self.stop_chamfer = None;
    }

    pub(crate) fn attempt<T>(
        &mut self,
        read: impl FnOnce(&mut Self) -> Res<T>,
    ) -> Res<Result<T, Stop>> {
        let snapshot = self.snapshot();
        let stop = match read(self) {
            Ok(value) => return Ok(Ok(value)),
            Err(stop) => stop,
        };
        self.restore(snapshot);
        match stop {
            Stop::Refused(_) | Stop::DepthLimit => Err(stop),
            _ => Ok(Err(stop)),
        }
    }

    pub(crate) fn look_ahead<T>(&mut self, read: impl FnOnce(&mut Self) -> T) -> T {
        let snapshot = self.snapshot();
        let seen = read(self);
        self.restore(snapshot);
        seen
    }

    pub(crate) fn profile_recovery_reader(&self) -> Self {
        let mut reader = Self::new(self.ctx, self.b, self.p, HashMap::new(), 0, self.ver);
        reader.restore(self.snapshot());
        reader.positions.clone_from(&self.positions);
        reader
    }

    pub(crate) fn copy_bytes(&self, at: usize, count: usize) -> Res<Vec<u8>> {
        self.check_depth_stop()?;
        let mut view = View::over_retained(self.b);
        view.seek(at).ok_or(Stop::End(at))?;
        let count = view
            .counted(u64_from_index(count), 1)
            .ok_or(Stop::End(at))?
            .get();
        let mut bytes = self
            .ctx
            .alloc_filled(count, 0_u8, "read SLDPRT archive bytes")
            .map_err(stopped)?;
        bytes.copy_from_slice(view.take(count).ok_or(Stop::End(at))?);
        Ok(bytes)
    }

    pub(crate) fn read_bytes(&mut self, count: usize) -> Res<Vec<u8>> {
        let bytes = self.copy_bytes(self.p, count)?;
        self.p = self.p.checked_add(count).ok_or(Stop::End(self.p))?;
        Ok(bytes)
    }

    pub(crate) fn hex_bytes(&self, bytes: &[u8]) -> Res<String> {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let count = u64_from_index(bytes.len())
            .checked_mul(2)
            .and_then(|count| count.checked_add(4))
            .ok_or_else(|| bad("native byte text length overflows"))?;
        self.ctx
            .retain_bytes(count, "retain SLDPRT native byte text")
            .map_err(stopped)?;
        let mut text = String::from("hex:");
        for byte in bytes {
            text.push(char::from(HEX[usize::from(byte >> 4)]));
            text.push(char::from(HEX[usize::from(byte & 15)]));
        }
        Ok(text)
    }

    pub(crate) fn u32_list_storage(&self, count: u32) -> Res<Vec<V>> {
        let remaining = self.len().checked_sub(self.p).ok_or(Stop::End(self.p))?;
        let count = cadmpeg_core::decode::bounded_count(u64::from(count), 4, remaining)
            .ok_or(Stop::End(self.p))?;
        self.ctx
            .alloc_filled_bounded(count, V::None, "read SLDPRT archive u32 list")
            .map_err(stopped)
    }

    pub(crate) fn object_list_storage(&self, count: u32) -> Res<Vec<V>> {
        let remaining = self.len().checked_sub(self.p).ok_or(Stop::End(self.p))?;
        let count = cadmpeg_core::decode::bounded_count(u64::from(count), 2, remaining)
            .ok_or(Stop::End(self.p))?;
        self.ctx
            .alloc_filled_bounded(count, V::None, "read SLDPRT archive object list")
            .map_err(stopped)
    }

    pub(crate) fn note_pattern_seeds(&mut self, list: &Ptr) {
        let (
            Ptr::Obj {
                value: V::List(entries),
                ..
            },
            Some(&(_, at)),
        ) = (list, self.open.last())
        else {
            return;
        };
        let seeds = entries
            .iter()
            .map(|entry| match entry {
                V::Ptr(pointer) => match &**pointer {
                    Ptr::Ref { index, .. } => Some(*index),
                    Ptr::Obj { value, .. } => {
                        let mut head = value;
                        while head.get("name").as_str().is_none()
                            && !matches!(head.get("n"), V::None)
                        {
                            head = head.get("n");
                        }
                        head.get("name").as_str().and_then(|name| {
                            let mut matching = self.positions.iter().filter(|(_, at)| {
                                self.names
                                    .get(at)
                                    .is_some_and(|candidate| candidate == name)
                            });
                            let (&index, _) = matching.next()?;
                            matching.next().is_none().then_some(index)
                        })
                    }
                    Ptr::Null => None,
                },
                _ => None,
            })
            .collect();
        if self.pattern_seeds.last().is_some_and(|list| list.at == at) {
            self.pattern_seeds.pop();
        }
        self.pattern_seeds.push(PatternSeedList {
            at,
            seeds,
            parameters: Vec::new(),
            axis: None,
            body_sources: None,
            axis_line: false,
            axis_reference: None,
            axis_entity: None,
            directions: [None, None],
            body_carrier: None,
            other_sources: false,
            mirror_plane: None,
            reverse: None,
        });
    }

    fn open_pattern_list(&mut self) -> Option<&mut PatternSeedList> {
        let &(_, owner) = self.open.last()?;
        self.pattern_seeds
            .last_mut()
            .filter(|list| list.at == owner)
    }

    pub(crate) fn note_pattern_body_helper(&mut self, helper_byte: u8) {
        if let Some(list) = self.open_pattern_list() {
            list.body_carrier = Some(PatternBodyCarrier {
                helper_byte,
                end: None,
            });
        }
    }

    pub(crate) fn note_pattern_body_end(&mut self, end: PatternBodyEnd) {
        if let Some(carrier) = self
            .open_pattern_list()
            .and_then(|list| list.body_carrier.as_mut())
        {
            carrier.end = Some(end);
        }
    }

    pub(crate) fn note_pattern_body_sources(&mut self, at: usize, count: usize) {
        if let Some(list) = self.open_pattern_list() {
            if list.seeds.is_empty() {
                list.body_sources = Some((at, count));
            }
        }
    }

    pub(crate) fn note_pattern_axis_reference(&mut self, at: usize, entity: Option<WalkedEntity>) {
        if let Some(list) = self.open_pattern_list() {
            if list.axis.is_some() {
                list.axis_reference = Some(at);
                list.axis_entity = entity;
            }
        }
    }

    pub(crate) fn note_pattern_direction(&mut self, index: usize, entity: Option<WalkedEntity>) {
        let Some(list) = self.open_pattern_list() else {
            return;
        };
        if let Some(direction) = list.directions.get_mut(index) {
            *direction = entity;
        }
    }

    pub(crate) fn note_pattern_axis(&mut self, tail: &V, flag: u8, line: bool) {
        let (V::List(values), Some(&(_, at))) = (tail, self.open.last()) else {
            return;
        };
        let mut axis = [0.0; 7];
        for (slot, value) in axis.iter_mut().zip(values) {
            let V::F(value) = value else {
                return;
            };
            *slot = *value;
        }
        if values.len() != axis.len() {
            return;
        }
        if let Some(list) = self
            .pattern_seeds
            .iter_mut()
            .rev()
            .find(|list| list.at == at)
        {
            list.axis = Some((axis, flag));
            list.axis_line = line;
        }
    }

    pub(crate) fn note_pattern_parameters(&mut self, from: usize, opened: u32) {
        let Some(&(_, at)) = self.open.last() else {
            return;
        };
        let Some(list) = self
            .pattern_seeds
            .iter_mut()
            .rev()
            .find(|list| list.at == at)
        else {
            return;
        };
        let axis_read = list.axis.is_some();
        let other_sources = self.objs.iter().any(|(index, class)| {
            *index >= opened
                && match &**class {
                    "moCirPatternSurfIdRep_c" | "moCirPatternSurfIdRep2_c" => true,
                    "moTempAxisRef_w" => !axis_read,
                    _ => false,
                }
        });
        list.parameters = self.parameters.get(from..).unwrap_or_default().to_vec();
        list.other_sources = other_sources;
    }

    /// Give the seed list of the linear pattern being read the reverse flags
    /// of its flag word (sldprt.md §2.3).
    pub(crate) fn note_pattern_reverse(&mut self, word: u32) {
        use crate::layout::linear_pattern_reverse_flags as flags;
        let bytes = word.to_le_bytes();
        let flag = |at: usize| match bytes[at] {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        };
        let (Some(first), Some(second), Some(&(_, at))) =
            (flag(flags::FIRST), flag(flags::SECOND), self.open.last())
        else {
            return;
        };
        if bytes[flags::ZERO..flags::ZERO + flags::ZERO_VALUE.len()] != flags::ZERO_VALUE {
            return;
        }
        if let Some(list) = self
            .pattern_seeds
            .iter_mut()
            .rev()
            .find(|list| list.at == at)
        {
            list.reverse = Some([first, second]);
        }
    }

    pub(crate) fn note_pattern_mirror_plane(&mut self, site: usize, plane: &Ptr) {
        let Some(&(_, at)) = self.open.last() else {
            return;
        };
        let plane = self.resolve_plane_object(site, plane);
        if let Some(list) = self
            .pattern_seeds
            .iter_mut()
            .rev()
            .find(|list| list.at == at)
        {
            list.mirror_plane = plane;
        }
    }

    pub(super) fn check_depth_stop(&self) -> Res<()> {
        if self.depth_stopped {
            Err(Stop::DepthLimit)
        } else {
            Ok(())
        }
    }

    fn check_object_depth(&mut self) -> Res<()> {
        self.check_depth_stop()?;
        if self.ctx.nesting_headroom() == 0 {
            self.depth_stopped = true;
            return Err(Stop::DepthLimit);
        }
        Ok(())
    }

    fn take<const N: usize>(&mut self) -> Res<[u8; N]> {
        self.check_depth_stop()?;
        let bytes = self
            .p
            .checked_add(N)
            .and_then(|end| self.b.get(self.p..end))
            .ok_or(Stop::End(self.p))?;
        let mut out = [0; N];
        out.copy_from_slice(bytes);
        self.p += N;
        Ok(out)
    }

    pub(crate) fn u8(&mut self) -> Res<u8> {
        Ok(self.take::<1>()?[0])
    }

    pub(crate) fn u16(&mut self) -> Res<u16> {
        self.check_depth_stop()?;
        let value = View::u16_le_at(self.b, self.p).ok_or(Stop::End(self.p))?;
        self.p += 2;
        Ok(value)
    }

    pub(crate) fn u32(&mut self) -> Res<u32> {
        self.check_depth_stop()?;
        let value = View::u32_le_at(self.b, self.p).ok_or(Stop::End(self.p))?;
        self.p += 4;
        Ok(value)
    }

    pub(crate) fn u64(&mut self) -> Res<u64> {
        self.check_depth_stop()?;
        let value = View::u64_le_at(self.b, self.p).ok_or(Stop::End(self.p))?;
        self.p += 8;
        Ok(value)
    }

    pub(crate) fn f64(&mut self) -> Res<f64> {
        self.check_depth_stop()?;
        let value = View::f64_le_at(self.b, self.p).ok_or(Stop::End(self.p))?;
        self.p += 8;
        Ok(value)
    }

    pub(crate) fn skip(&mut self, n: usize) {
        self.p = self.p.checked_add(n).unwrap_or(self.b.len());
    }

    pub(crate) fn jump(&mut self, to: usize) -> Res<()> {
        self.check_depth_stop()?;
        let from = self.p;
        self.p = to;
        if to > from {
            self.jumped = true;
            self.count_skipped(from, to.min(self.b.len()))?;
        }
        Ok(())
    }

    fn count_skipped(&mut self, from: usize, to: usize) -> Res<()> {
        self.check_depth_stop()?;
        let bytes = self.b;
        let mut at = from;
        while at + TAG_LEN <= to {
            let word = View::u16_le_at(bytes, at).ok_or(Stop::End(at))?;
            if word == NEW_CLASS_WORD {
                let declaration = declaration_at(bytes, at)
                    .filter(|found| found.is_distinct() && found.body() <= to);
                if let Some(declaration) = declaration {
                    let end = declaration.body();
                    let class: Arc<str> = declaration.name.into();
                    self.ctx
                        .retain_bytes(
                            u64_from_index(class.len()),
                            "retain SLDPRT archive class name",
                        )
                        .map_err(stopped)?;
                    self.note_declared_opening(self.counter, end);
                    self.known.insert(self.counter, class.clone());
                    self.bump_counter()?;
                    self.count_skipped_object(class, at)?;
                    at = end;
                    continue;
                }
            } else if word == LONG_TAG_WORD && at + LONG_TAG_LEN <= to {
                let index = View::u32_le_at(bytes, at + TAG_LEN).ok_or(Stop::End(at))?;
                if index & LONG_CLASS_TAG_BIT == 0 {
                    if (1..self.counter).contains(&index) {
                        at += LONG_TAG_LEN;
                        continue;
                    }
                } else if let Some(class) = self.known.get(&(index & !LONG_CLASS_TAG_BIT)).cloned()
                {
                    self.count_skipped_object(class, at)?;
                    at += LONG_TAG_LEN;
                    continue;
                }
            } else if word & CLASS_TAG_BIT != 0 && at + 2 * TAG_LEN <= to {
                let class = self.known.get(&u32::from(word & !CLASS_TAG_BIT)).cloned();
                let next = View::u16_le_at(bytes, at + TAG_LEN).ok_or(Stop::End(at))?;
                if let Some(class) = class.filter(|class| self.opens_object(at, class, next)) {
                    self.count_skipped_object(class, at)?;
                    at += TAG_LEN;
                    continue;
                }
            }
            at += 1;
        }
        Ok(())
    }

    /// Whether the class tag of `class` at `at`, followed by the word `next`, opens an object. What follows the tag is
    /// the first field of the object's body: a null pointer, a back-reference to an object that exists (a number below
    /// the map counter), a count or a flag (a number below [`FIELD_WORD_CEILING`]), the tag of a class that the map
    /// holds (a nested object), a class declaration, or the `CString` of a named object. An identity hop opens with a
    /// back-reference of any size to its owner, and its `moFR_c` follows. A `moPMarkRecord_c` opens
    /// with its mark, a number of any size, so a [`Word::Small`] follows its tag whatever the
    /// counter is. Any other word is data that only looks like a tag: a tag word is followed by a class that exists,
    /// so a word with bit 15 set that names none, or a number that no object index can hold, cannot follow an
    /// object's tag.
    fn opens_object(&self, at: usize, class: &str, next: u16) -> bool {
        let counted = u32::from(next) < self.counter;
        match word_at(self.b, at + TAG_LEN) {
            Word::End => false,
            Word::Declaration => {
                declaration_at(self.b, at + TAG_LEN).is_some_and(|found| found.is_distinct())
            }
            Word::String => true,
            Word::Tag => self.known.contains_key(&u32::from(next & !CLASS_TAG_BIT)),
            word @ (Word::Small | Word::Data) => {
                next < FIELD_WORD_CEILING
                    || (word == Word::Small && (class == MARK_RECORD_CLASS || counted))
                    || (counted
                        && class.ends_with(HOP_CLASS_SUFFIX)
                        && self
                            .tagged_class_at(at + 2 * TAG_LEN)
                            .is_some_and(|inner| &**inner == HOP_IDENTITY_CLASS))
            }
        }
    }

    /// Gives no class to a class tag above its declaration's index, so a walk that tests a
    /// candidate counter (§2.2) reads no class that the tested count did not give it.
    pub(crate) fn without_passed_indices(&mut self) {
        self.passed_indices = PassedIndices::Unread;
    }

    fn note_declared_opening(&mut self, index: u32, body: usize) {
        let Some(bytes) = self.b.get(body..body + OPENING_BYTES) else {
            return;
        };
        let mut opening = [0_u8; OPENING_BYTES];
        opening.copy_from_slice(bytes);
        self.declared_openings.insert(index, opening);
    }

    /// The class that the class tag at `at`, which names `index`, opens where the map holds no class
    /// at that index: a class this stream declared below it whose body opening the six bytes after
    /// the tag are. The walk passed objects that its rules do not count, so the class takes the
    /// tag's index and every index from the one the declaration took moves by the difference
    /// (sldprt.md §2.3). `None` where the map holds no class below the tag whose body opening those
    /// bytes are, or where two of them state them.
    fn passed_class(&mut self, index: u32, at: usize) -> Option<Arc<str>> {
        if self.passed_indices == PassedIndices::Unread {
            return None;
        }
        let bytes = self.b.get(at + TAG_LEN..at + TAG_LEN + OPENING_BYTES)?;
        let mut opening = [0_u8; OPENING_BYTES];
        opening.copy_from_slice(bytes);
        let mut found = None;
        for passed in 1..=PASSED_INDICES {
            let Some(below) = index.checked_sub(passed) else {
                break;
            };
            if self.declared_openings.get(&below) != Some(&opening) {
                continue;
            }
            if found.is_some() {
                return None;
            }
            found = Some(below);
        }
        let below = found?;
        let class = self.known.get(&below).cloned()?;
        if !self.shift_passed(below, index) {
            return None;
        }
        self.layout_assumptions.push(format!(
            "the class tag at +{at} names the class that its declaration placed at map index \
             {below}, so the walk passed {} object(s) whose bytes no rule of the enclosing classes \
             counts",
            index - below
        ));
        Some(class)
    }

    fn shift_passed(&mut self, below: u32, index: u32) -> bool {
        let Some(shift) = index.checked_sub(below).filter(|shift| *shift > 0) else {
            return false;
        };
        let Some(counter) = self.counter.checked_add(shift) else {
            return false;
        };
        let raise = |kept: u32| if kept >= below { kept + shift } else { kept };
        self.known.rekey(raise);
        self.objs.rekey(raise);
        self.positions.rekey(raise);
        self.declared_openings.rekey(raise);
        self.counter = counter;
        true
    }

    pub(crate) fn take_tagged_object(&mut self) -> Res<()> {
        self.check_depth_stop()?;
        let at = self.p;
        let word = self.pu16(at)?;
        let class = self
            .known
            .get(&u32::from(word & !CLASS_TAG_BIT))
            .filter(|_| word & CLASS_TAG_BIT != 0 && word != NEW_CLASS_WORD)
            .cloned()
            .ok_or_else(|| bad(format!("no class tag at {at}")))?;
        self.count_skipped_object(class, at)?;
        self.skip(TAG_LEN);
        Ok(())
    }

    fn count_skipped_object(&mut self, class: Arc<str>, at: usize) -> Res<()> {
        self.check_depth_stop()?;
        self.ctx
            .charge_entities(1, "count SLDPRT CArchive skipped object")
            .map_err(stopped)?;
        self.objs.insert(self.counter, class);
        self.positions.insert(self.counter, at);
        self.bump_counter()
    }

    /// The `declared` bytes that the one zlib member filling `compressed`
    /// expands to.
    pub(crate) fn zlib_exact(&self, compressed: &[u8], declared: u32) -> Res<Vec<u8>> {
        let size = ExpandSpec::Exact(u64::from(declared));
        inflate_zlib_exact_owned(self.ctx, View::over_retained(compressed), size).map_err(|error| {
            match stopped(error) {
                Stop::Bad(_) => bad("blob zlib"),
                refused => refused,
            }
        })
    }

    pub(crate) fn bump_counter(&mut self) -> Res<()> {
        self.check_depth_stop()?;
        self.counter = self
            .counter
            .checked_add(1)
            .ok_or_else(|| bad("archive map counter overflows"))?;
        Ok(())
    }

    pub(crate) fn expect_bytes(&mut self, bytes: &[u8], what: &str) -> Res<()> {
        self.check_depth_stop()?;
        if !self.eq(self.p, bytes) {
            return Err(bad(format!(
                "expected {} {what} at +{}",
                lower_hex(bytes),
                self.p
            )));
        }
        self.p += bytes.len();
        Ok(())
    }

    pub(crate) fn expect_zeros(&mut self, n: usize, what: &str) -> Res<()> {
        self.check_depth_stop()?;
        if !self.zeros(self.p, n) {
            return Err(bad(format!(
                "expected {n} zero bytes {what} at +{}",
                self.p
            )));
        }
        self.p += n;
        Ok(())
    }

    /// `r.cstring()`: an MFC `CString` (`ff fe ff`, a u8 or `ff` and a u16
    /// length, UTF-16LE).
    pub(crate) fn cstring(&mut self) -> Res<String> {
        let text = self.cstring_text()?;
        let end = text.end;
        let units = utf16_units(self.b.get(text).ok_or(Stop::End(end))?);
        let value = char::decode_utf16(units)
            .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect::<String>();
        self.p = end;
        self.ctx
            .retain_bytes(u64_from_index(value.len()), "retain SLDPRT archive CString")
            .map_err(stopped)?;
        Ok(value)
    }

    /// `r.skip_cstring()`: the position after an MFC `CString` at the reader's
    /// position, whose text the caller does not keep. It retains no bytes.
    pub(crate) fn skip_cstring(&mut self) -> Res<()> {
        self.p = self.cstring_text()?.end;
        Ok(())
    }

    /// The bytes of the UTF-16LE text of the MFC `CString` at the reader's
    /// position.
    fn cstring_text(&self) -> Res<Range<usize>> {
        self.check_depth_stop()?;
        if !self.eq(self.p, &MARKER) {
            return Err(match self.last_class() {
                Some(class) => bad(format!("no CString at {} in {class}", self.p)),
                None => bad(format!("no CString at {}", self.p)),
            });
        }
        text_range(self.b, self.p).ok_or(Stop::End(self.p))
    }

    pub(crate) fn ptr(&mut self, want: Option<&[&str]>) -> Res<Ptr> {
        self.check_depth_stop()?;
        let w = self.u16()?;
        if w == 0 {
            return Ok(Ptr::Null);
        }
        let at = self.p - 2;
        if w == 0xffff && self.at_stream_trailer(at) {
            // The eight bytes that end the stream are no object: the pointer is null and the stream is read.
            // Their owner is open item EV-24, so the reading is reported as an assumption.
            self.layout_assumptions
                .push("stream: assume the eight-byte end trailer".into());
            self.p = self.b.len();
            return Ok(Ptr::Null);
        }
        self.last_tag = Some((at, w));
        let opens_object = if w == 0x7fff {
            self.pu32(self.p)? & 0x8000_0000 != 0
        } else {
            w & 0x8000 != 0
        };
        if opens_object {
            self.check_object_depth()?;
        }
        let class: Arc<str> = if w == 0xffff {
            self.u16()?;
            let n = usize::from(self.u16()?);
            let start = self.p;
            let end = start.checked_add(n).ok_or(Stop::End(start))?;
            let bytes = &self.b[start.min(self.b.len())..end.min(self.b.len())];
            let class: Arc<str> = bytes
                .iter()
                .map(|&byte| char::from(byte))
                .collect::<String>()
                .into();
            self.p = end;
            self.note_declared_opening(self.counter, end);
            self.known.insert(self.counter, class.clone());
            self.bump_counter()?;
            class
        } else if w == 0x7fff {
            let v = self.u32()?;
            if v & 0x8000_0000 == 0 {
                self.note_ref_pointer(v)?;
                return Ok(Ptr::Ref {
                    index: v,
                    class: self.objs.get(&v).cloned(),
                });
            }
            self.known
                .get(&(v & 0x7fff_ffff))
                .cloned()
                .ok_or_else(|| bad(format!("unknown long class index {}", v & 0x7fff_ffff)))?
        } else if w & 0x8000 != 0 {
            let index = u32::from(w & 0x7fff);
            match self.known.get(&index).cloned() {
                Some(class) => class,
                None => self.passed_class(index, at).ok_or_else(|| {
                    bad(format!(
                        "unknown class index {} at {}",
                        w & 0x7fff,
                        self.p - 2
                    ))
                })?,
            }
        } else {
            let index = u32::from(w);
            self.note_ref_pointer(index)?;
            return Ok(Ptr::Ref {
                index,
                class: self.objs.get(&index).cloned(),
            });
        };
        self.ctx
            .retain_bytes(
                u64_from_index(class.len()),
                "retain SLDPRT archive class name",
            )
            .map_err(stopped)?;
        self.objs.insert(self.counter, class.clone());
        self.positions.insert(self.counter, at);
        self.bump_counter()?;
        let outcome = self.open_object(class.clone(), at, want);
        match &outcome {
            Ok(_) => {
                self.stop_site = None;
                self.stop_chamfer = None;
            }
            Err(_) if self.stop_site.is_none() => {
                self.stop_site = Some(StopSite {
                    class: Some(class.clone()),
                    at,
                    tag: w,
                });
                self.stop_open = self
                    .open
                    .iter()
                    .map(|&(_, open)| open)
                    .chain(std::iter::once(at))
                    .collect();
                self.note_refused_class(&class, at);
            }
            Err(_) => {}
        }
        outcome
    }

    fn open_object(&mut self, class: Arc<str>, at: usize, want: Option<&[&str]>) -> Res<Ptr> {
        self.check_object_depth()?;
        if let Some(want) = want {
            if !want.contains(&&*class) {
                return Err(bad(format!("{class} where {} expected", want.join("/"))));
            }
        }
        let Some(rule) = super::rules::rule(&class) else {
            return Err(Stop::Unknown(class));
        };
        self.trace.push(Trace {
            class: class.clone(),
            body: self.p,
            at,
        });
        self.ctx
            .charge_entities(1, "walk SLDPRT CArchive object")
            .map_err(stopped)?;
        let guard = self
            .ctx
            .enter_nested_limit("walk SLDPRT CArchive object")
            .map_err(Stop::Refused)?;
        self.depth = self
            .depth
            .checked_add(1)
            .ok_or_else(|| bad("archive object depth overflows"))?;
        self.open.push((class.clone(), at));
        let value = rule(self);
        self.open.pop();
        drop(guard);
        self.depth -= 1;
        self.check_depth_stop()?;
        let value = value?;
        if PROFILE_FAMILY.contains(&&*class) {
            self.ends.insert(at, self.p);
        }
        if &*class == PLANE_CLASS {
            let feature = value
                .get("fid")
                .as_int()
                .and_then(|fid| u32::try_from(fid).ok())
                .filter(|fid| *fid != IN_PLACE_PLANE);
            self.plane_objects.insert(
                at,
                PlaneObject {
                    start: at,
                    end: self.p,
                    feature,
                },
            );
        }
        if ENTITY_CLASSES.contains(&&*class) {
            let entity = self.entity(&class, at, &value).or_else(|| {
                BODY_CLASSES
                    .contains(&&*class)
                    .then_some(WalkedEntity::Body(None))
            });
            self.entities.insert(at, entity.clone());
            self.entity_reads.push((self.p, entity));
        }
        if REFERENCE_CLASSES.contains(&&*class) {
            self.references.insert(at, self.p);
        }
        if &*class == PROFILE_CLASS {
            let feature = value.get("fid").as_int();
            let feature = feature.and_then(|feature| u32::try_from(feature).ok());
            self.entities.insert(at, feature.map(WalkedEntity::Sketch));
        }
        let retained = retained_value_bytes(&value)?;
        self.ctx
            .retain_bytes(retained, "retain SLDPRT CArchive object value")
            .map_err(stopped)?;
        Ok(Ptr::Obj { class, value })
    }

    fn entity(&self, class: &str, at: usize, value: &V) -> Option<WalkedEntity> {
        let read = self.trace.iter().rev().take_while(|object| object.at > at);
        if read
            .into_iter()
            .any(|object| &*object.class == "moContextChainComponent_c")
        {
            return None;
        }
        if matches!(class, PLANE_CLASS | "moCompRefAxis_c") {
            let feature = value.get("fid").as_int()?;
            return u32::try_from(feature)
                .ok()
                .filter(|feature| *feature != IN_PLACE_PLANE)
                .map(WalkedEntity::Datum);
        }
        if class == SKETCH_ENTITY_CLASS {
            return self.entities.get(&at).cloned().flatten();
        }
        let first = self.hop_reads.partition_point(|(end, _)| *end <= at);
        if class == "moCompEdge_c" {
            let span = at..self.p;
            let faces = self.edge_ref_in(span.clone()).map(WalkedEntity::Edge);
            let own = || self.edge_identity_in(span.clone()).cloned();
            let own = || own().map(|hop| WalkedEntity::Identity(Box::new(hop)));
            let beside = || only_in(&self.edge_sides, &span).cloned();
            return faces
                .or_else(own)
                .or_else(|| beside().map(WalkedEntity::Beside));
        }
        let mut hops = self.hop_reads[first..].iter().map(|(_, hop)| &**hop);
        if class == "moCompFace_c" {
            let hop = hops.next()?;
            let identity = || {
                let own = hop.class.ends_with(FACE_IDENTITY_SUFFIX) && hop.unlisted();
                own.then(|| WalkedEntity::Identity(Box::new(hop.clone())))
            };
            return hop.list().map(WalkedEntity::Face).or_else(identity);
        }
        let mut lists = hops.map(WalkedFaceHop::list);
        match class {
            _ if BODY_CLASSES.contains(&class) => {
                return lists.next()?.map(|list| WalkedEntity::Body(Some(list)));
            }
            _ => {}
        }
        lists.collect::<Option<Vec<_>>>().map(WalkedEntity::Vertex)
    }

    /// Keep the features among `children`, the objects of the block of the open feature.
    pub(crate) fn note_children(&mut self, children: &V) {
        let numbers = &self.feature_numbers;
        let number = |child: &V| match child {
            V::Ptr(child) => match &**child {
                Ptr::Ref { index, .. } => numbers.get(self.positions.get(index)?).copied(),
                Ptr::Obj { value, .. } => u32::try_from(value.get("oid").as_int()?).ok(),
                Ptr::Null => None,
            },
            _ => None,
        };
        let children = children.as_list().unwrap_or_default().iter();
        let children = children.filter_map(number).collect::<Vec<_>>();
        let feature = self
            .open
            .last()
            .and_then(|(_, at)| numbers.get(at).copied());
        if let Some(feature) = feature.filter(|_| !children.is_empty()) {
            self.feature_children.push((feature, children));
        }
    }

    /// Keep the curve of a contact whose object began at `start` and ends with `condition`.
    pub(crate) fn note_curve_contact(&mut self, start: usize, condition: Option<u32>) {
        let read = self.trace.iter().rev();
        let read = read.take_while(|object| object.at >= start);
        let component = read
            .filter(|object| CONTACT_CLASSES.contains(&&*object.class))
            .last();
        let curve = match component.map(|object| object.at) {
            Some(at) => self.component(at),
            // The reference points back to a component.
            None => self.entities_from(start).into_iter().next().flatten(),
        };
        self.curve_contacts.push(WalkedCurveContact {
            end: self.p,
            curve,
            condition,
        });
    }

    /// What the component whose tag stands at `at` names.
    pub(super) fn component(&self, at: usize) -> Option<WalkedEntity> {
        self.entities.get(&at).cloned().flatten()
    }

    /// Whether the object list being read belongs to a fillet or a chamfer. Its members are then
    /// kept.
    pub(crate) fn starts_fillet_list(&mut self) -> bool {
        let [owners @ .., (_, at)] = &self.open[..] else {
            return false;
        };
        // The mark record of the feature writes the first list.
        let mut owners = owners.iter().rev().map(|(class, _)| &**class);
        let owner = owners.find(|class| *class != "moPMarkRecord_c");
        let fillet =
            owner.is_some_and(|class| FILLET_CLASSES.contains(&class) || class == CHAMFER_CLASS);
        if fillet {
            self.fillet_lists.push(WalkedList {
                at: *at,
                members: Vec::new(),
            });
        }
        fillet
    }

    /// Keep the edge radius object being read: the name of its length parameter, and what its
    /// `edge` names, whose pointer stands at `edge_at`.
    pub(crate) fn note_edge_radius(&mut self, edge_at: usize, edge: &Ptr) {
        let Some(&(_, at)) = self.open.last() else {
            return;
        };
        let read = self.trace.iter().rev();
        let inside = read.take_while(|object| object.at > at);
        let mut lengths = inside.filter(|object| &*object.class == "moLengthParameter_c");
        let length = lengths.next().filter(|_| lengths.next().is_none());
        let Some(name) = length
            .and_then(|object| self.names.get(&object.at))
            .cloned()
        else {
            return;
        };
        let edge = self
            .pointed_at(edge_at, edge)
            .and_then(|at| self.entities.get(&at).cloned().flatten());
        self.edge_radii.push(WalkedRadius { at, name, edge });
    }

    /// Keep what the `member` of the fillet list begun last names. Its pointer stands at `at`.
    pub(crate) fn note_fillet_member(&mut self, at: usize, member: &Ptr) {
        let named = self
            .pointed_at(at, member)
            .and_then(|at| self.entities.get(&at).cloned().flatten());
        if let Some(list) = self.fillet_lists.last_mut() {
            list.members.push(named);
        }
    }

    /// Keep that the sketch entity component being read names a point of the sketch `feature`.
    pub(crate) fn note_sketch_point(&mut self, feature: u32) {
        if let Some(&(_, at)) = self.open.last() {
            let point = WalkedEntity::SketchPoint {
                sketch: feature,
                held: None,
            };
            self.entities.insert(at, Some(point));
        }
    }

    /// Keep the line `slot` of the sketch `sketch` that the component being read names, where its
    /// reference holds the line after the handle block: three i32 `-12345`, u32 `0`, the version,
    /// twelve zero bytes, i32 `-1`, eight zero bytes and seven f64; or twenty zero bytes after the
    /// version.
    pub(crate) fn note_sketch_line(&mut self, sketch: u32, slot: u16) {
        let Some(&(_, at)) = self.open.last() else {
            return;
        };
        if let Some(held) = self.held_line(self.p) {
            self.lines.push(WalkedLine {
                at,
                sketch,
                slot,
                held,
            });
        }
    }

    fn held_line(&self, from: usize) -> Option<[f64; 7]> {
        let run = self.find(&HANDLE_RUN, from, from + HELD_LINE_REACH)?;
        let tail = run + HANDLE_RUN.len();
        if !self.zeros(tail, 4) || !self.zeros(tail + 8, 12) {
            return None;
        }
        let values = if self.eq(tail + 20, &[0xff; 4]) && self.zeros(tail + 24, 8) {
            tail + HELD_LINE_LEAD
        } else if self.zeros(tail + 20, 8) {
            tail + HELD_LINE_SHORT_LEAD
        } else {
            return None;
        };
        let mut held = [0.0; 7];
        for (index, value) in held.iter_mut().enumerate() {
            *value = self
                .pf64(values + 8 * index)
                .ok()
                .filter(|value| value.is_finite())?;
        }
        let [length, .., x, y, z] = held;
        let unit = (x * x + y * y + z * z - 1.0).abs() <= EPS_HELD_DIRECTION;
        (unit && length > 0.0).then_some(held)
    }

    pub(crate) fn entities_from(&self, start: usize) -> Vec<Option<WalkedEntity>> {
        let first = self.entity_reads.partition_point(|(end, _)| *end <= start);
        let read = self.entity_reads[first..].iter();
        read.map(|(_, entity)| entity.clone()).collect()
    }

    pub(crate) fn entity_from(&self, start: usize) -> Option<WalkedEntity> {
        self.entity_in(start..usize::MAX)
    }

    pub(crate) fn entity_in(&self, span: std::ops::Range<usize>) -> Option<WalkedEntity> {
        let [first, last] = [span.start, span.end]
            .map(|at| self.entity_reads.partition_point(|(end, _)| *end <= at));
        match self.entity_reads.get(first..last)? {
            [(_, entity)] => entity.clone(),
            _ => None,
        }
    }

    pub(crate) fn obj(&mut self, want: Option<&[&str]>) -> Res<Ptr> {
        let at = self.p;
        let v = self.ptr(want)?;
        if !v.is_obj() {
            return Err(bad(format!(
                "{} where an object was expected at +{at}",
                v.kind()
            )));
        }
        Ok(v)
    }

    pub(crate) fn note_profile_body(&mut self, stream: usize) {
        if let Some(&(_, owner)) = self
            .open
            .iter()
            .rev()
            .find(|(class, _)| PROFILE_FAMILY.contains(&&**class))
        {
            self.profile_bodies.push(ProfileBody { stream, owner });
        }
    }

    fn resolve_plane_object(&self, site: usize, plane: &Ptr) -> Option<PlaneObject> {
        let start = match plane {
            Ptr::Obj { class, .. } if &**class == PLANE_CLASS => Some(site),
            Ptr::Ref {
                index,
                class: Some(class),
            } if &**class == PLANE_CLASS => self.positions.get(index).copied(),
            _ => None,
        };
        start.and_then(|start| self.plane_objects.get(&start).copied())
    }

    pub(crate) fn note_sketch_plane(&mut self, site: usize, plane: &Ptr) {
        let plane = self.resolve_plane_object(site, plane);
        self.sketch_planes.push(SketchPlanePointer { site, plane });
    }

    pub(crate) fn note_fr(&mut self, fid: u32, ts: u32) {
        if let Some((class, at)) = self.open.last() {
            if &**class == "moFR_c" {
                self.fr_ids.insert(*at, (fid, ts));
            }
        }
    }

    pub(crate) fn fr_ids_of(&self, pointer: &Ptr) -> Option<(u32, u32)> {
        match pointer {
            Ptr::Obj { value, .. } => match (value.get("fid"), value.get("ts")) {
                (V::Int(fid), V::Int(ts)) => {
                    Some((u32::try_from(*fid).ok()?, u32::try_from(*ts).ok()?))
                }
                _ => None,
            },
            Ptr::Ref { index, .. } => self
                .positions
                .get(index)
                .and_then(|at| self.fr_ids.get(at).copied()),
            Ptr::Null => None,
        }
    }

    pub(crate) fn note_id_rep(&mut self, class: &str, fid: u32, ts: u32, own: Vec<u8>) {
        let hop = WalkedFaceHop {
            class: class.to_owned(),
            fid,
            ts,
            own,
            wraps: None,
        };
        self.keep_hop(hop);
    }

    pub(crate) fn hop_marks(&self) -> [usize; 2] {
        let open = self.active_face_refs.last();
        [
            self.hop_reads.len(),
            open.map_or(0, |(_, _, hops)| hops.len()),
        ]
    }

    pub(crate) fn note_wrapping_id_rep(
        &mut self,
        class: &str,
        ids: Option<(u32, u32)>,
        [reads, held]: [usize; 2],
        words: &[V],
    ) {
        let mut inner = self.hop_reads.split_off(reads.min(self.hop_reads.len()));
        if let Some((_, _, hops)) = self.active_face_refs.last_mut() {
            hops.truncate(held);
        }
        let words = words
            .iter()
            .map(|word| word.as_int().and_then(|word| u32::try_from(word).ok()))
            .collect::<Option<Vec<_>>>();
        let wraps = match (inner.pop(), words) {
            (Some((_, hop)), Some(words)) if inner.is_empty() => {
                Some((Box::new(Arc::unwrap_or_clone(hop)), words))
            }
            _ => None,
        };
        let (fid, ts) = ids.unwrap_or_default();
        self.keep_hop(WalkedFaceHop {
            class: class.to_owned(),
            fid,
            ts,
            own: Vec::new(),
            wraps,
        });
    }

    fn keep_hop(&mut self, hop: WalkedFaceHop) {
        let hop = Arc::new(hop);
        if let Some((_, at)) = self.open.last() {
            self.id_reps.insert(*at, hop.clone());
        }
        self.hop_reads.push((self.p, hop.clone()));
        self.push_active_face_hop(hop);
    }

    pub(crate) fn note_string(&mut self, text: &str) {
        if let Some(&(_, at)) = self.open.last() {
            self.strings.insert(at, text.to_owned());
        }
    }

    fn pointed_at(&self, at: usize, pointer: &Ptr) -> Option<usize> {
        match pointer {
            Ptr::Null => None,
            Ptr::Ref { index, .. } => self.positions.get(index).copied(),
            Ptr::Obj { .. } => Some(at),
        }
    }

    pub(crate) fn pointed_string(&self, pointer: &Ptr) -> Option<String> {
        match pointer {
            Ptr::Obj {
                value: V::Str(text),
                ..
            } => Some(text.clone()),
            Ptr::Ref { index, .. } => self.strings.get(self.positions.get(index)?).cloned(),
            _ => None,
        }
    }

    pub(crate) fn note_component_path(&mut self, path: Arc<ComponentPath>) {
        if let Some(&(_, at)) = self.open.last() {
            self.component_paths.insert(at, path);
        }
    }

    pub(crate) fn note_external_feature(&mut self, names: [Option<String>; 2]) {
        if let Some(&(_, at)) = self.open.last() {
            self.external_features.insert(at, names);
        }
    }

    pub(crate) fn pointed_external_feature(
        &self,
        at: usize,
        pointer: &Ptr,
    ) -> Option<&[Option<String>; 2]> {
        self.external_features.get(&self.pointed_at(at, pointer)?)
    }

    pub(crate) fn pointed_component_path(
        &self,
        at: usize,
        pointer: &Ptr,
    ) -> Option<Arc<ComponentPath>> {
        self.component_paths
            .get(&self.pointed_at(at, pointer)?)
            .cloned()
    }

    pub(crate) fn note_context(&mut self, own: bool, path: Arc<ComponentPath>) {
        if let Some(&(_, at)) = self.open.last() {
            self.contexts.push(WalkedContext { at, own, path });
        }
    }

    pub(crate) fn lists_from(&self, start: usize) -> Option<Vec<Vec<u32>>> {
        self.lists_in(start..usize::MAX)
    }

    pub(crate) fn lists_in(&self, span: std::ops::Range<usize>) -> Option<Vec<Vec<u32>>> {
        let [first, last] =
            [span.start, span.end].map(|at| self.hop_reads.partition_point(|(end, _)| *end <= at));
        self.hop_reads
            .get(first..last)?
            .iter()
            .map(|(_, hop)| hop.list())
            .collect()
    }

    pub(crate) fn note_edge_ref(&mut self, marker: usize, entries: u32, from: usize) {
        let hops = self.hop_reads.get(from..).unwrap_or_default();
        if usize::try_from(entries).ok() != Some(hops.len()) {
            return;
        }
        let lists = hops.iter().map(|(_, hop)| hop.list());
        if let Some(lists) = lists.collect::<Option<Vec<_>>>() {
            self.edge_refs.push((marker, lists));
        } else if matches!(hops, [(_, first), (_, second), ..] if !first.names_edge() && !second.names_edge())
        {
            let hops = hops.iter().map(|(_, hop)| (**hop).clone()).collect();
            self.edge_sides.push((marker, hops));
        }
    }

    pub(crate) fn edge_ref_in(&self, span: std::ops::Range<usize>) -> Option<Vec<Vec<u32>>> {
        only_in(&self.edge_refs, &span).cloned()
    }

    pub(crate) fn note_edge_identity(&mut self, marker: usize, before: usize) {
        if let Some([(_, hop)]) = self.hop_reads.get(before..) {
            if hop.names_edge() {
                self.edge_identities.push((marker, (**hop).clone()));
            }
        }
    }

    pub(crate) fn forget_hops(&mut self, before: usize) {
        self.hop_reads.truncate(before);
    }

    fn edge_identity_in(&self, span: std::ops::Range<usize>) -> Option<&WalkedFaceHop> {
        only_in(&self.edge_identities, &span)
    }

    pub(crate) fn begin_face_ref(&mut self, start: usize, marker: usize) {
        self.active_face_refs.push((start, marker, Vec::new()));
    }

    pub(crate) fn end_face_ref(&mut self, commit: bool) {
        let Some((start, marker, hops)) = self.active_face_refs.pop() else {
            return;
        };
        if !commit {
            return;
        }
        let idx = self.face_refs.len();
        self.face_refs.push(WalkedFaceReference {
            start,
            end: self.p,
            marker,
            hops: hops.into_iter().map(Arc::unwrap_or_clone).collect(),
        });
        self.attach_face_ref_to_open_scopes(start, &[idx]);
    }

    fn push_active_face_hop(&mut self, hop: Arc<WalkedFaceHop>) {
        let innermost_face_ref = self
            .open
            .iter()
            .rev()
            .find(|(cls, _)| &**cls == "moFaceRef_c")
            .map(|&(_, at)| at);
        if let Some(active) = self.active_face_refs.last_mut() {
            if Some(active.0) == innermost_face_ref {
                active.2.push(hop);
            }
        }
    }

    fn note_ref_pointer(&mut self, index: u32) -> Res<()> {
        let Some(&target_at) = self.positions.get(&index) else {
            return Ok(());
        };
        if let Some(hop) = self.id_reps.get(&target_at).cloned() {
            self.hop_reads.push((self.p, hop.clone()));
            self.push_active_face_hop(hop);
        }
        if let Some(entity) = self.entities.get(&target_at).cloned() {
            self.entity_reads.push((self.p, entity));
        }
        if let Some(end) = self.references.get(&target_at).copied() {
            self.repeat_reference(target_at..end)?;
        }
        if let Some(indices) = self.scoped_face_refs.get(&target_at).cloned() {
            self.attach_face_ref_to_open_scopes(target_at, &indices);
        }
        Ok(())
    }

    fn repeat_reference(&mut self, span: std::ops::Range<usize>) -> Res<()> {
        let pointer = self.p - size_of::<u16>();
        let [first, last] =
            [span.start, span.end].map(|at| self.hop_reads.partition_point(|(end, _)| *end <= at));
        self.ctx
            .charge_entities(
                cadmpeg_core::decode::u64_from_index(last - first),
                "repeat SLDPRT CArchive reference",
            )
            .map_err(stopped)?;
        for index in first..last {
            let hop = self.hop_reads[index].1.clone();
            self.hop_reads.push((self.p, hop));
        }
        if let Some(lists) = self.edge_ref_in(span.clone()) {
            self.edge_refs.push((pointer, lists));
        }
        if let Some(hop) = self.edge_identity_in(span.clone()).cloned() {
            self.edge_identities.push((pointer, hop));
        }
        if let Some(hops) = only_in(&self.edge_sides, &span).cloned() {
            self.edge_sides.push((pointer, hops));
        }
        Ok(())
    }

    fn attach_face_ref_to_open_scopes(&mut self, origin_at: usize, indices: &[usize]) {
        const FACE_SCOPES: &[&str] = &[
            PLANE_CLASS,
            "moFaceRefPlnData_c",
            "moCompFace_c",
            "moFaceRef_c",
        ];
        let add = |slot: &mut Vec<usize>| {
            for &idx in indices {
                if !slot.contains(&idx) {
                    slot.push(idx);
                }
            }
        };
        self.scoped_face_refs.update(origin_at, add);
        for (class, at) in &self.open {
            if FACE_SCOPES.contains(&&**class) {
                self.scoped_face_refs.update(*at, add);
                if &**class == PLANE_CLASS {
                    self.plane_face_refs.update(*at, add);
                }
            }
        }
    }

    pub(crate) fn holder_name(&self) -> Option<String> {
        self.open
            .iter()
            .rev()
            .skip(1)
            .find_map(|(_, at)| self.names.get(at).cloned())
    }

    pub(crate) fn last_class(&self) -> Option<Arc<str>> {
        self.trace.last().map(|trace| trace.class.clone())
    }

    fn at_stream_trailer(&self, at: usize) -> bool {
        at.checked_add(stream_end_trailer::LEN) == Some(self.b.len())
            && self.eq(
                at + stream_end_trailer::MARKER,
                &stream_end_trailer::MARKER_VALUE,
            )
    }

    pub(crate) fn eq(&self, at: usize, bytes: &[u8]) -> bool {
        at.checked_add(bytes.len())
            .and_then(|end| self.b.get(at..end))
            .is_some_and(|window| window == bytes)
            || (bytes.is_empty())
    }

    /// The end of the MFC `CString` at `at`, or `None` where none is there.
    pub(crate) fn cstring_end(&self, at: usize) -> Option<usize> {
        text_range(self.b, at).map(|text| text.end)
    }

    /// Whether the `n` bytes at `at` are zero.
    pub(crate) fn zeros(&self, at: usize, n: usize) -> bool {
        n == 0
            || at
                .checked_add(n)
                .and_then(|end| self.b.get(at..end))
                .is_some_and(|window| window.iter().all(|&byte| byte == 0))
    }

    pub(crate) fn ffs(&self, at: usize, n: usize) -> bool {
        at.checked_add(n)
            .and_then(|end| self.b.get(at..end))
            .is_some_and(|window| window.iter().all(|&byte| byte == 0xff))
    }

    pub(crate) fn slice(&self, at: usize, n: usize) -> &'b [u8] {
        clipped(self.b, at, n)
    }

    pub(crate) fn byte(&self, at: usize) -> Res<u8> {
        self.check_depth_stop()?;
        self.b.get(at).copied().ok_or(Stop::End(at))
    }

    /// The little-endian u16 at `at`.
    pub(crate) fn pu16(&self, at: usize) -> Res<u16> {
        self.check_depth_stop()?;
        View::u16_le_at(self.b, at).ok_or(Stop::End(at))
    }

    /// The little-endian u32 at `at`.
    pub(crate) fn pu32(&self, at: usize) -> Res<u32> {
        self.check_depth_stop()?;
        View::u32_le_at(self.b, at).ok_or(Stop::End(at))
    }

    /// The class that a class tag at `at` names: a u16 with bit 15 set, or
    /// u16 `0x7fff` and a u32 with bit 31 set.
    pub(crate) fn tagged_class_at(&self, at: usize) -> Option<&Arc<str>> {
        let word = self.pu16(at).ok()?;
        let index = if word == 0x7fff {
            let long = self.pu32(at + 2).ok()?;
            if long & 0x8000_0000 == 0 {
                return None;
            }
            long & 0x7fff_ffff
        } else if word & 0x8000 != 0 && word != 0xffff {
            u32::from(word & 0x7fff)
        } else {
            return None;
        };
        self.known.get(&index)
    }

    /// The little-endian f64 at `at`.
    pub(crate) fn pf64(&self, at: usize) -> Res<f64> {
        self.check_depth_stop()?;
        View::f64_le_at(self.b, at).ok_or(Stop::End(at))
    }

    pub(crate) fn find(&self, pattern: &[u8], start: usize, end: usize) -> Option<usize> {
        let end = end.min(self.b.len());
        if start > end || pattern.len() > end - start {
            return if pattern.is_empty() && start <= end {
                Some(start)
            } else {
                None
            };
        }
        self.b[start..end]
            .windows(pattern.len().max(1))
            .position(|window| pattern.is_empty() || window == pattern)
            .map(|index| start + index)
    }

    pub(crate) fn len(&self) -> usize {
        self.b.len()
    }
}

fn retained_value_bytes(value: &V) -> Res<u64> {
    let overflow = || bad("archive value size overflows");
    let mut total = u64_from_index(std::mem::size_of::<V>());
    match value {
        V::List(items) => {
            for item in items {
                total = total
                    .checked_add(retained_value_bytes(item)?)
                    .ok_or_else(overflow)?;
            }
        }
        V::Map(map) => {
            for (key, value) in map {
                let key_bytes = u64_from_index(key.len());
                let value_bytes = retained_value_bytes(value)?;
                total = total
                    .checked_add(key_bytes)
                    .and_then(|total| total.checked_add(value_bytes))
                    .ok_or_else(overflow)?;
            }
        }
        V::Ptr(_) => {
            total = total
                .checked_add(u64_from_index(std::mem::size_of::<Ptr>()))
                .ok_or_else(overflow)?;
        }
        V::Bytes(bytes) => {
            total = total
                .checked_add(u64_from_index(bytes.len()))
                .ok_or_else(overflow)?;
        }
        V::None | V::Bool(_) | V::Int(_) | V::F(_) | V::Str(_) => {}
    }
    Ok(total)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod glyph_outline_tests {
    use super::GlyphOutline;

    #[test]
    fn a_text_outline_checks_each_loop_without_assigning_segment_semantics() {
        let a = [0.0, 0.0, 0.0];
        let b = [1.0, 0.0, 0.0];
        let c = [0.25, 0.25, 0.0];
        let d = [0.5, 0.25, 0.0];
        let outline = GlyphOutline {
            loop_segment_counts: vec![2, 2],
            segment_kinds: vec![1, 2, 1, 2],
            segment_point_counts: vec![2, 3, 2, 4],
            points: vec![
                a,
                b,
                b,
                [0.5, 1.0, 0.0],
                a,
                c,
                d,
                d,
                [0.5, 0.5, 0.0],
                [0.25, 0.5, 0.0],
                c,
            ],
        };
        assert_eq!(outline.closed_loop_count(), Some(2));
        let shared = std::sync::Arc::new(outline);
        assert!(std::sync::Arc::ptr_eq(&shared, &shared.clone()));
        let mut open = shared.as_ref().clone();
        open.points[4] = b;
        assert_eq!(open.closed_loop_count(), Some(1));
        open.points.pop();
        assert_eq!(open.closed_loop_count(), None);
    }

    #[test]
    fn a_rotated_text_outline_preserves_loop_connectivity() {
        let a = [3.0, 4.0, 0.0];
        let b = [3.0, 5.0, 0.0];
        let outline = GlyphOutline {
            loop_segment_counts: vec![2],
            segment_kinds: vec![1, 2],
            segment_point_counts: vec![2, 3],
            points: vec![a, b, b, [2.0, 5.0, 0.0], a],
        };
        assert_eq!(outline.closed_loop_count(), Some(1));
        let mut invalid = outline.clone();
        invalid.points[3][0] = f64::NAN;
        assert_eq!(invalid.closed_loop_count(), None);
        let mut surplus = outline.clone();
        surplus.points.push(a);
        assert_eq!(surplus.closed_loop_count(), None);
        let mut disconnected = outline;
        disconnected.points[2] = a;
        assert_eq!(disconnected.closed_loop_count(), Some(0));
    }
}
