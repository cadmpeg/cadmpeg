//! The byte reader and object-pointer resolution behind the class rules.
//!
//! Rules read with the consuming primitives (`u16`, `f64`, `cstring`, `ptr`,
//! ...) and look ahead with the peeking ones (`eq`, `zeros`, `byte`, `pu32`,
//! ...), which take an absolute offset: a range past the end compares unequal
//! rather than failing, while an index past the end fails.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::references::{Named, WRAPPER_SUFFIX};
use super::surface_words::CLOSED_CLASSES;
use crate::stored::ScaleCenter;
use crate::word::{self, short_class_index, tag_at, word_at, Word, LONG_TAG_WORD, TAG_LEN};
use cadmpeg_core::bytes::take_at;
use cadmpeg_core::text::lower_hex;
use cadmpeg_ir::scalar::Angle;
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::sync::Arc;

use cadmpeg_container::compression::inflate_zlib_exact_owned;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, ExpandSpec, ResourceLimit, View};

use super::layered_map::LayeredMap;
use crate::archive::clipped;
use crate::axis_tail::AxisTail;
use crate::declaration::{declaration_at, declaration_head};
use crate::layout::stream_end_trailer;
use crate::sole::sole;
use cadmpeg_core::mfc_string::{text_range, MARKER as STRING_MARKER};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Stop {
    Bad(String),
    Unknown(Arc<str>),
    End(usize),
    Refused(ResourceLimit),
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
    Null,
    /// A back-reference to the object at `index`, whose class is known when
    /// the stream read it.
    Ref {
        index: u32,
        class: Option<Arc<str>>,
    },
    Obj {
        class: Arc<str>,
        value: V,
    },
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

/// Decodes the `(first, second)` reverse flags from a linear pattern's
/// four-byte flag word (`layout::linear_pattern_reverse_flags`).
pub(crate) fn pattern_reverse_flags(word: [u8; 4]) -> Option<[bool; 2]> {
    use crate::layout::linear_pattern_reverse_flags as flags;
    const ZERO_END: usize = flags::ZERO + flags::ZERO_VALUE.len();
    if word[flags::ZERO..ZERO_END] != flags::ZERO_VALUE {
        return None;
    }
    let flag = |offset: usize| match word[offset] {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    };
    Some([flag(flags::FIRST)?, flag(flags::SECOND)?])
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

impl Scale {
    /// Whether three numbers state scale factors. A negative factor reflects;
    /// zero, a subnormal number and a number that is not finite are no factor.
    pub(crate) fn is_stated(factors: [f64; 3]) -> bool {
        factors.into_iter().all(f64::is_normal)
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
    /// The class of the object that writes the parameter in place; `None` where it stands alone.
    pub(crate) holder: Option<Arc<str>>,
    pub(crate) name: V,
    pub(crate) value: f64,
    pub(crate) at: usize,
    pub(crate) value_at: usize,
    /// The object identifier after the trailer's zero byte and tolerance
    /// pointer (§2.3); `None` where the rule reads no identifier.
    pub(crate) object_id: Option<u32>,
}

/// The class of the second size of a circle that another dimension of the sketch sizes.
const SAME_CIRCLE_CLASS: &str = "sgSameCircleDim";

/// The object identifier of a parameter that has none.
const NO_OBJECT_ID: u32 = u32::MAX;

impl ParameterRecord {
    /// Whether the parameter is the second size of a circle that another dimension sizes
    /// (`docs/formats/sldprt.md` §2): its name pointer is null and it has no object identifier,
    /// so it is no dimension of a feature.
    pub(crate) fn is_same_circle_size(&self) -> bool {
        self.holder.as_deref() == Some(SAME_CIRCLE_CLASS)
            && self.object_id == Some(NO_OBJECT_ID)
            && matches!(&self.name, V::Ptr(name) if name.is_null())
    }
}

/// The class of the projection of a split line, whose end the reader keeps.
pub(crate) const SPLIT_PROJECTION_CLASS: &str = "moPLineProject_c";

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

/// The top bytes of an f64 whose magnitude lies between 2^-15 and 2^17, without the exponent's low bits.
const VALUE_TOP_BYTES: [u8; 4] = [0x3f, 0x40, 0xbf, 0xc0];

/// Whether the byte before `end` closes an f64 of ordinary magnitude with a full mantissa, of which only the lowest
/// [`ZERO_LOW_BYTES`] can be zero: the bytes of such a value can hold a class tag, and the exponent's byte then reads as
/// a small field word.
fn ends_stored_value(bytes: &[u8], end: usize) -> bool {
    let value = end
        .checked_sub(size_of::<f64>())
        .and_then(|at| bytes.get(at..end));
    value.is_some_and(|value| {
        VALUE_TOP_BYTES.contains(&value[7])
            && value[ZERO_LOW_BYTES..5].iter().all(|&byte| byte != 0)
    })
}

const ZERO_LOW_BYTES: usize = 2;

/// Whether the class tag at `at` lies in one of two such values that stand side by side, as the coordinates of a point
/// do.
fn in_stored_values(bytes: &[u8], at: usize) -> bool {
    let whole = |end: Option<usize>| end.is_some_and(|end| ends_stored_value(bytes, end));
    (TAG_LEN..=size_of::<f64>()).any(|rest| {
        let end = at.checked_add(rest);
        let beside = [
            end.and_then(|end| end.checked_sub(size_of::<f64>())),
            end.and_then(|end| end.checked_add(size_of::<f64>())),
        ];
        whole(end) && beside.into_iter().any(whole)
    })
}

const MARK_RECORD_CLASS: &str = "moPMarkRecord_c";

/// The end of the name of each class whose body opens with a pointer to a component, and the start of the name of each
/// component class.
const REFERENCE_CLASS_SUFFIX: &str = "Ref_w";
const COMPONENT_CLASS_PREFIX: &str = "moComp";

/// The marker, schema and name length before the name of a class declaration.
const DECLARATION_HEAD: usize = 6;

const OPENING_BYTES: usize = 6;

const PASSED_INDICES: u32 = 4;

/// Whether a class tag that lies above the index its declaration took names that class
/// (sldprt.md §2.3).
#[derive(PartialEq, Eq)]
enum PassedIndices {
    Names,
    /// It names no class: a walk that tests a candidate opening count (§2.2) reads no class that
    /// the tested count did not give it.
    Unread,
}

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
                let points = take_at(&self.points, &mut point, count)?;
                if points.iter().flatten().any(|value| !value.is_finite()) {
                    return None;
                }
                let start = points[0];
                if previous.is_some_and(|previous| previous != start) {
                    connected = false;
                }
                first.get_or_insert(start);
                previous = points.last().copied();
                segment = segment.checked_add(1_usize)?;
            }
            closed = closed.checked_add(usize::from(connected && first == previous))?;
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
    /// The one sketch curve that the text runs along.
    pub(crate) path: Option<WalkedEntity>,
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
    CapHeight(f64),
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
    pub(crate) fn names_edge(&self) -> bool {
        self.class.ends_with(EDGE_IDENTITY_SUFFIX)
            || self.class == PROJECTED_LINE_IDENTITY
            || (self.class == EXTENSION_NEIGHBOR_IDENTITY
                && self
                    .wraps
                    .as_ref()
                    .is_some_and(|(inner, _)| inner.names_edge()))
    }
}

fn only_in<'a, T>(kept: &'a [(usize, T)], span: &std::ops::Range<usize>) -> Option<&'a T> {
    let first = kept.partition_point(|(at, _)| *at < span.start);
    sole(kept[first..].iter().take_while(|(at, _)| *at < span.end)).map(|(_, entry)| entry)
}

const EDGE_IDENTITY_SUFFIX: &str = "EdgeIdRep_c";
const PROJECTED_LINE_IDENTITY: &str = "moPLineProjIdRep_c";
const EXTENSION_NEIGHBOR_IDENTITY: &str = "moSurfExtNeighborIdRep_c";

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedExtension {
    pub(crate) at: usize,
    pub(crate) edges: Vec<Option<WalkedEntity>>,
    pub(crate) up_to: bool,
    pub(crate) own_faces: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WalkedFaceReference {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) marker: usize,
    pub(crate) hops: Vec<WalkedFaceHop>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedSweep {
    pub(crate) name: String,
    pub(crate) section: WalkedSweepSection,
    pub(crate) path: Option<u32>,
    pub(crate) chain: Option<Vec<u32>>,
    /// Whether the path has a contour chooser or a chain, so that it can be a part of its sketch.
    pub(crate) partial: bool,
    pub(crate) options: Option<WalkedSweepOptions>,
    pub(crate) curve: WalkedSweepCurve,
}

/// What a sweep moves along its path.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum WalkedSweepSection {
    Unread,
    /// The sketch or the curve whose feature has this number.
    Source(u32),
    /// A face, where its component names one.
    Face(Option<WalkedEntity>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WalkedSweepCurve {
    Unread,
    None,
    Class(String),
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct WalkedSweepOptions {
    pub(crate) thin: Option<u32>,
    pub(crate) diameter_m: Option<f64>,
    pub(crate) twist: SweepTwist,
}

/// What the options of a sweep state about the turn of its section along the path.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) enum SweepTwist {
    /// The options do not have the form that holds a twist.
    #[default]
    Unstated,
    /// The whole turn, right-handed about the direction of the path.
    Angle(Angle),
    /// The options have the form that holds a twist, and their values differ or are negative.
    Conflicting,
}

/// The values of a cosmetic thread (`moCThreadData_c`).
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ThreadValues {
    pub(crate) at: usize,
    /// The threads on one millimetre.
    pub(crate) per_mm: Option<f64>,
    /// The pitch in metres.
    pub(crate) pitch: Option<f64>,
    /// Its standard, its type and its size designation. An empty text states none.
    pub(crate) names: [String; 3],
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedThread {
    pub(crate) name: String,
    pub(crate) size: String,
    pub(crate) profile: String,
    pub(crate) pitch: Option<f64>,
    pub(crate) axis: [f64; 6],
    pub(crate) start: Option<Vec<Vec<u32>>>,
    pub(crate) end: WalkedThreadEnd,
    pub(crate) method: Option<WalkedThreadMethod>,
    pub(crate) face: Option<Vec<u32>>,
}

/// How a modeled thread changes the body with its profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WalkedThreadMethod {
    Cut,
    Add,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WalkedThreadEnd {
    Stated,
    Face(Option<Vec<u32>>),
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
    pub(crate) direction: Option<[f64; 3]>,
}

/// The datum features whose references, data and dimensions follow their object. Its end is not
/// the end of what the feature holds.
const HEADED_DATUMS: [&str; 3] = ["moRefPlane_c", "moRefAxis_c", "moRefLine_c"];

/// The object of a feature that stands in place in the object of another feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NestedFeature {
    /// The number of the feature that holds it.
    pub(crate) parent: u32,
    /// Where its tag stands.
    pub(crate) at: usize,
    /// Where it ends.
    pub(crate) end: usize,
    /// Whether the object holds only the head of its feature, whose other bytes follow it.
    pub(crate) headed: bool,
}

/// The turn words of a helix (`moHelix_c`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct HelixWords {
    /// The number of the helix feature.
    pub(crate) feature: u32,
    /// Whether the helix advances along the normal of its sketch, or against it.
    pub(crate) along_normal: bool,
    /// Whether it turns clockwise about that normal.
    pub(crate) clockwise: bool,
    /// The advance per turn, in metres.
    pub(crate) pitch_m: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedCurveContact {
    pub(crate) end: usize,
    pub(crate) curve: Option<WalkedEntity>,
    pub(crate) condition: Option<u32>,
}

/// How a split line reaches the faces that it divides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WalkedSplitForm {
    /// A sketch is projected onto the faces, along one direction only where `one_way`. `None`
    /// where the object does not tell it.
    Projection { one_way: Option<bool> },
    /// The tools cross the faces.
    Intersection,
}

/// The tools and the faces of a split line that the walk read.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedSplitLine {
    /// The number of its feature.
    pub(crate) feature: u32,
    pub(crate) form: WalkedSplitForm,
    /// The tools of an intersection.
    pub(crate) tools: Vec<Option<WalkedEntity>>,
    /// The faces that the split line divides.
    pub(crate) faces: Vec<Option<WalkedEntity>>,
}

/// The operands of a wrap that the walk read.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedWrap {
    /// The number of its feature.
    pub(crate) feature: u32,
    /// The depth, in metres.
    pub(crate) depth_m: f64,
    /// The byte of the kind.
    pub(crate) kind: u8,
    /// The face that the sketch is wrapped onto.
    pub(crate) face: Option<WalkedEntity>,
}

/// The operands of a draft that the walk read.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedDraft {
    /// The number of its feature.
    pub(crate) feature: u32,
    /// The plane or the planar face that gives the pull direction.
    pub(crate) direction: Option<WalkedEntity>,
    /// The drafted faces, or the parting edges.
    pub(crate) members: Vec<Option<WalkedEntity>>,
    /// The words before the parting edges, one for each edge.
    pub(crate) sides: Vec<u16>,
}

/// What a component of a reference names in this part (`sldprt.md` §2.3), each face by its
/// `FACE_ID_2001` list.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum WalkedEntity {
    Datum(u32),
    /// The whole surface that the feature of this number makes.
    Surface(u32),
    Face(Vec<u32>),
    Edge(Vec<Vec<u32>>),
    /// A loop: its face, and the faces across its edges in their order around it.
    Loop(Vec<WalkedFaceHop>),
    Identity(Box<WalkedFaceHop>),
    Beside(Vec<WalkedFaceHop>),
    /// A curve of the sketch whose feature has the number `sketch`: the class of its handle, and
    /// its position in the list of the sketch's records of that class.
    SketchCurve {
        sketch: u32,
        handle: String,
        slot: u16,
    },
    Vertex(Vec<Vec<u32>>),
    /// A vertex, by the identities of the edges and the faces that meet there, where one of them
    /// has no list.
    Corner(Vec<WalkedFaceHop>),
    /// An end of an edge. The reference stores the position of that end.
    End(Box<WalkedEntity>),
    Body(Option<Vec<u32>>),
    /// The temporary axis of the feature with this number.
    Axis(u32),
    /// A body, by the identity of the face that its component names, which has no list.
    BodyBy(Box<WalkedFaceHop>),
    /// A body with no face reference, by the identifiers after its component: its own, and then
    /// those that it had before, the oldest last. With none, the component names no body.
    BodyIds(Vec<u32>),
    /// A point of the sketch whose feature has the number `sketch`, its position in the list of
    /// the sketch's points, and the model position, in metres, that the reference stores after its
    /// handle block.
    SketchPoint {
        sketch: u32,
        slot: Option<u16>,
        held: Option<[f64; 3]>,
    },
    /// The sketch or the curve whose feature has this number.
    Curve(u32),
    /// One contour of a sketch.
    Contour(GuideContour),
    /// The members of an entity group.
    Group(Vec<WalkedEntity>),
    /// A silhouette edge of `face`, or a vertex at an end of one, by the class of its component.
    Silhouette {
        class: String,
        face: Box<WalkedEntity>,
    },
    /// A vertex of a facet of the mesh that a feature holds: the number of the feature, and the
    /// words that name the vertex there.
    FacetVertex {
        feature: u32,
        words: Vec<u32>,
    },
}

/// What a record of an `sgSketch` object states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WalkedRecordKind {
    Point,
    Line,
    /// An arc or a circle.
    Arc,
    Ellipse,
    Spline,
    Parabola,
    /// A text, or a face, a plane or a cylinder projected into the sketch.
    Other,
}

/// The records and the relation entries of an `sgSketch` object, in stream order.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct WalkedSketch {
    /// Whether the object is that of the origin feature, which is no sketch of the design.
    pub(crate) origin: bool,

    /// Where the object starts, and its index in the object map.
    pub(crate) at: usize,
    pub(crate) index: Option<u32>,
    /// Where each record starts.
    pub(crate) records: Vec<(usize, WalkedRecordKind)>,
    /// The relations outside the groups.
    pub(crate) rows: Vec<WalkedRow>,
    pub(crate) groups: Vec<WalkedGroup>,
    pub(crate) offsets: Vec<WalkedOffset>,
    pub(crate) dimensions: Vec<WalkedDimension>,
}

impl WalkedSketch {
    /// The bytes from the start of the object to its last record, relation or dimension.
    pub(crate) fn span(&self) -> std::ops::RangeInclusive<usize> {
        let records = self.records.iter().map(|(at, _)| *at);
        let members = self.groups.iter().flat_map(|group| &group.members);
        let rows = self.rows.iter().chain(members.map(|member| &member.row));
        let dimensions = self.dimensions.iter().map(|dimension| dimension.end);
        let ends = records.chain(rows.map(|row| row.at)).chain(dimensions);
        self.at..=ends.max().unwrap_or(self.at)
    }
}

/// A dimension of a sketch.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedDimension {
    /// Where the object starts and ends.
    pub(crate) at: usize,
    pub(crate) end: usize,
    pub(crate) class: String,
    /// The name of its parameter.
    pub(crate) name: String,
    /// The value of its parameter, in metres or in radians.
    pub(crate) value: Option<f64>,
    /// The relation code of what the parameter measures.
    pub(crate) measure: Option<u32>,
    /// Whether the sketch applies the dimension.
    pub(crate) applied: bool,
    /// The class of each operand handle and the slot that it names.
    pub(crate) operands: Vec<(String, Option<u16>)>,
    /// For a distance between two operands, the number of the side of each at which an arc is
    /// measured.
    pub(crate) sides: Option<[u16; 2]>,
    /// The direction, in the coordinates of the sketch, from which the angle of one line is
    /// measured.
    pub(crate) direction: Option<[f64; 3]>,
}

/// The class of the angle of one line, which a point places.
const ONE_LINE_ANGLE: &str = "sgOneEntAnglDim";

/// The class of the angle of three points, which writes its last handle outside its parameter.
const POINT_ANGLE: &str = "sgValG3Dim";

/// The numbers of the sides of an arc that a distance can be measured at.
const SIDES: std::ops::RangeInclusive<u16> = 1..=3;

/// How the class of each handle of a sketch entity ends.
const HANDLE_SUFFIX: &str = "Handle";

/// An offset dimension of a sketch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WalkedOffset {
    /// The name of its parameter.
    pub(crate) name: String,
    /// Whether it sizes the relations of type 47 (`sgSkOffsetDim`), and not one of type 16.
    pub(crate) sketch: bool,
    /// Whether the sketch applies the dimension.
    pub(crate) applied: bool,
    pub(crate) operand: Option<u16>,
}

/// Whether the sketch applies the dimension of `parameter`: bit 0 of the word after its operand
/// count is clear.
pub(crate) fn applied(parameter: &V) -> bool {
    let word = parameter.get("role").as_int();
    word.is_some_and(|word| word & 1 == 0)
}

/// A relation of a sketch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WalkedRow {
    /// Where the relation type stands.
    pub(crate) at: usize,
    /// Where the first operand handle stands.
    pub(crate) cells: usize,
    /// The relation group that lists it, and its position there.
    pub(crate) place: Option<(usize, usize)>,
    /// Whether the sketch applies the relation.
    pub(crate) applied: bool,
    /// The last word of its head.
    pub(crate) index: u32,
    /// The class of each operand handle and the slot that it names.
    pub(crate) operands: Vec<(String, Option<u16>)>,
}

/// The polygons or the patterns of one relation group, with the relations that bind their members.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedGroup {
    pub(crate) entries: Vec<WalkedEntry>,
    pub(crate) members: Vec<WalkedMember>,
}

/// An entry of a relation group.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedEntry {
    /// The identifier; `None` for a placeholder.
    pub(crate) id: Option<u32>,
    /// The name of the count parameter.
    pub(crate) count: Option<String>,
    pub(crate) form: WalkedForm,
}

/// What an entry of a relation group makes. A slot is the position of a record among the sketch's
/// records of its kind.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum WalkedForm {
    /// A polygon, or a circular pattern whose count no dimension states.
    Polygon {
        ordinal: u16,
        /// The sides, or the instances.
        sides: u16,
        circle: Option<u16>,
        center: Option<u16>,
        /// Where the center stands in the sketch, in metres.
        at: [f64; 2],
    },
    Circular {
        ordinal: u16,
        instances: u16,
        center: Option<u16>,
        /// Where the center stands in the sketch, in metres.
        at: [f64; 2],
    },
    /// One direction of a linear pattern.
    Linear {
        /// The entries of the two directions; one entry twice for a pattern of one direction.
        ordinals: [u16; 2],
        instances: [u16; 2],
        direction: [f64; 2],
        /// The line that gives the direction.
        line: Option<u16>,
        /// The distance between neighbours, in metres.
        pitch: f64,
    },
}

impl WalkedForm {
    /// The slot of the center point.
    pub(crate) fn center(&self) -> Option<u16> {
        match self {
            Self::Polygon { center, .. } | Self::Circular { center, .. } => *center,
            Self::Linear { .. } => None,
        }
    }
}

/// A relation that binds a member of a polygon or a pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WalkedMember {
    pub(crate) row: WalkedRow,
    /// The entry of the group that it belongs to.
    pub(crate) entry: u16,
    /// The steps of the copy from the seed in each direction.
    pub(crate) steps: [u16; 2],
}

/// What a sketch record projected from outside its sketch names.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedProjection {
    /// Where the object pointer of the record stands.
    pub(crate) at: usize,
    /// Whether the record names the temporary axis of the entity.
    pub(crate) axis: bool,
    pub(crate) entity: Option<WalkedEntity>,
    /// The entity of another document that the record names: the class of the component, and the
    /// identities that it holds.
    pub(crate) foreign: Option<Box<ForeignVertex>>,
    /// The copy of the geometry of the entity that the reference keeps.
    pub(crate) held: Option<HeldCopy>,
    /// The place of a silhouette on its face.
    pub(crate) place: Option<SilhouettePlace>,
    /// Where the record names an entity of a sketch block instance, the numbers of the features of
    /// the instances that place an entity with its identifier. Each is in another host sketch.
    pub(crate) blocks: Option<Vec<u32>>,
}

/// The place of a silhouette on its face: the parameters of the surface of the face in the middle
/// of the silhouette, and for a vertex the number of the end that it is at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SilhouettePlace {
    pub(crate) parameters: [f64; 2],
    pub(crate) end: Option<u32>,
}

/// The copy of an entity, in metres. A point, a line and an arc are in the frame of the sketch
/// that refers to them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum HeldCopy {
    Point([f64; 3]),
    Line([[f64; 3]; 2]),
    /// An arc that runs counter-clockwise about the sketch normal from the first end to the
    /// second, or a circle where the ends are one point.
    Arc {
        ends: [[f64; 3]; 2],
        center: [f64; 3],
    },
    /// A temporary axis, in the frame of the part.
    Axis {
        point: [f64; 3],
        direction: [f64; 3],
    },
}

/// The most identifiers of one body.
const BODY_IDENTIFIERS: usize = 256;

impl WalkedEntity {
    pub(crate) fn is_edge(&self) -> bool {
        match self {
            Self::Edge(_) | Self::Beside(_) => true,
            Self::Identity(hop) => hop.names_edge(),
            _ => false,
        }
    }
}

/// One chain of the curves of a sketch (`moSketchChain_c`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchChain {
    /// The position after the object.
    pub(crate) end: usize,
    /// The number of the contour that the chain makes.
    pub(crate) contour: u32,
    /// The chain identifiers of its curves, in order.
    pub(crate) curves: Vec<u32>,
}

/// One curve of a contour (`moOneContour_c`), by the chain identifiers that its edge names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContourCurve {
    pub(crate) curve: u32,
    /// The curves that meet it at its ends, each where the end names one.
    pub(crate) beside: [Option<u32>; 2],
}

/// A `moOneContour_c` object: one region of a sketch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WalkedContour {
    /// Where the object, or the back-reference to it, stands.
    pub(crate) at: usize,
    /// Its curves, without the edges that name no curve of the sketch.
    pub(crate) curves: Vec<ContourCurve>,
}

/// The bounding box of a contour (`moBBoxCenterData_c`), in the space of the model in metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ContourBox {
    pub(crate) center: [f64; 3],
    pub(crate) diagonal: f64,
}

/// A region of a sketch that a profile feature takes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedRegion {
    /// Its curves, without the edges that name no curve of the sketch.
    pub(crate) curves: Vec<ContourCurve>,
    pub(crate) around: Option<ContourBox>,
}

/// An object that holds contours or chains of a sketch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContourHolder {
    /// `moContourChooser_c`.
    Chooser,
    /// `moSketchRegion_c`.
    Region,
}

/// The parts of its sketch that a profile feature takes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedSelection {
    /// The name of the profile feature.
    pub(crate) name: String,
    pub(crate) regions: Vec<WalkedRegion>,
    /// The chain identifiers of the curves of each chain, in order.
    pub(crate) chains: Vec<Vec<u32>>,
    /// Whether a contour chooser holds the parts.
    pub(crate) chosen: bool,
}

/// The guide curves of a loft.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedGuides {
    /// The name of the loft feature.
    pub(crate) name: String,
    /// Each guide, where it is one contour of one sketch.
    pub(crate) guides: Vec<Option<GuideContour>>,
}

/// A guide curve that is one contour of a sketch.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GuideContour {
    /// The feature number of the sketch.
    pub(crate) sketch: u32,
    /// The chain identifiers of the curves of the contour, in order.
    pub(crate) curves: Vec<u32>,
}

/// The fixed face of an object of a flat pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FixedFace {
    pub(crate) list: Vec<u32>,
    /// Whether the second component of the object names another face.
    pub(crate) differs: bool,
}

impl FixedFace {
    /// The face that the two components of the object name: that of the first one.
    pub(crate) fn of(first: Option<WalkedEntity>, second: Option<&WalkedEntity>) -> Option<Self> {
        let Some(WalkedEntity::Face(list)) = first else {
            return None;
        };
        let differs = match second {
            None => false,
            Some(WalkedEntity::Face(other)) => *other != list,
            Some(_) => return None,
        };
        Some(Self { list, differs })
    }
}

impl WalkedEntity {
    /// Whether the entity is a body of this part.
    pub(crate) fn is_body(&self) -> bool {
        match self {
            Self::Body(face) => face.is_some(),
            Self::BodyBy(_) => true,
            Self::BodyIds(ids) => !ids.is_empty(),
            _ => false,
        }
    }
}

/// The motion of a move or copy of bodies, and where its data object starts.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedBodyMove {
    pub(crate) at: usize,
    pub(crate) motion: BodyMotion,
}

/// The motion that the transform block of a move or copy of bodies states, in metres and radians.
/// A point *p* goes to *pR* + *t* with the rotation *R* and the shift *t*.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BodyMotion {
    /// The rows of the rotation, which multiplies a row vector from the right.
    pub(crate) rotation: [[f64; 3]; 3],
    /// The shift after the rotation.
    pub(crate) shift_m: [f64; 3],
    /// The center of the bodies, through which the axes of the turns run unless the feature names
    /// a point or a line.
    pub(crate) center_m: [f64; 3],
    /// The turns about axes along x, y and z.
    pub(crate) angles: [f64; 3],
    /// The move along x, y and z.
    pub(crate) delta_m: [f64; 3],
    /// The number of copies, where the feature copies the bodies.
    pub(crate) copies: Option<u32>,
    /// The point or the line that the feature turns about, where it names one.
    pub(crate) reference: Option<TurnReference>,
    /// The number of bodies that the feature selects.
    pub(crate) bodies: u16,
    /// The mates that place the bodies, in their order.
    pub(crate) mates: Vec<WalkedMate>,
}

/// A mate in the object of a move or copy of bodies.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedMate {
    pub(crate) class: String,
    /// The number of the mate in the feature tree.
    pub(crate) number: Option<u32>,
    /// `1` for aligned, `2` for opposed and `0` for no sense.
    pub(crate) alignment: Option<u16>,
    /// The class of each reference and what it names.
    pub(crate) entities: Vec<(String, Option<WalkedEntity>)>,
}

/// The point or the line that a move or copy of bodies turns about.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TurnReference {
    /// Whether it is a line.
    pub(crate) line: bool,
    /// What it names.
    pub(crate) entity: Option<WalkedEntity>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedList {
    pub(crate) at: usize,
    pub(crate) members: Vec<Option<WalkedEntity>>,
}

impl WalkedEntity {
    pub(crate) fn names_face(&self) -> bool {
        match self {
            Self::Face(_) => true,
            Self::Identity(hop) => !hop.names_edge(),
            _ => false,
        }
    }

    /// Whether it names an edge with a reference that has no list.
    pub(crate) fn is_unlisted_edge(&self) -> bool {
        self.is_edge() && !matches!(self, Self::Edge(_))
    }

    /// Whether it names an edge.
    pub(crate) fn names_edge(&self) -> bool {
        match self {
            Self::Edge(_) | Self::Beside(_) => true,
            Self::Identity(hop) => hop.names_edge(),
            _ => false,
        }
    }
}

const LOOP_CLASS: &str = "moCompLoop_c";

const ENTITY_CLASSES: &[&str] = &[
    LOOP_CLASS,
    PLANE_CLASS,
    "moCompRefAxis_c",
    "moCompFace_c",
    "moCompEdge_c",
    "moCompVertex_c",
    SKETCH_ENTITY_CLASS,
    "moCompSolidBody_c",
    "moCompSurfaceBody_c",
    REFERENCE_SURFACE_CLASS,
];
/// The class of a component that names the surface that a feature makes.
const REFERENCE_SURFACE_CLASS: &str = "moCompRefSurface_c";
/// The three i32 `-12345` of a handle block.
const HANDLE_RUN: [u8; 12] = [
    0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff,
];
const HELD_LINE_REACH: usize = 64;
const SILHOUETTE_CLASSES: [&str; 2] = ["moCompSilhEdge_c", "moCompSilhVertex_c"];
/// The words of a facet vertex from its time stamp to the last one that differs between vertices.
const FACET_VERTEX_WORDS: usize = 7;
const POINT_CLASS: &str = "moCompRefPoint_c";
/// The class of a component that names the axis that a feature turns about.
const TURNED_CLASS: &str = "moCompBodyFeature_c";
/// The end of the names of the classes that hold a copy of the geometry of an entity.
const COPY_SUFFIX: &str = "BackedUpData_c";
const POINT_COPY_CLASS: &str = "moPointBackedUpData_c";

const REFERENCE_CLASSES: &[&str] = &["moFaceRef_c", "moEdgeRef_c", "moVertexRef_c"];
/// The identities of a curve of a sketch that others trim; the first word is its chain
/// identifier.
const TRIMMED_CURVE_IDENTITIES: &[&str] =
    &["moSegmLeftTrimEdgeIdRep_c", "moSegmRightTrimEdgeIdRep_c"];
const CONTACT_CLASSES: &[&str] = &[
    "moCompEdge_c",
    "moCompProfile_c",
    "moCompRefCurve_c",
    "moCompReferenceCurve_c",
];
const BODY_CLASSES: &[&str] = &["moCompSolidBody_c", "moCompSurfaceBody_c"];
const SKETCH_CLASS: &str = "sgSketch";
/// The classes of a component that names a sketch or another curve feature.
const CURVE_CLASSES: &[&str] = &[
    "moCompProfile_c",
    "moCompRefCurve_c",
    "moCompReferenceCurve_c",
];
/// The class of a component that names a group of entities.
pub(super) const GROUP_CLASS: &str = "moCompEntGroup_c";
const SKETCH_ENTITY_CLASS: &str = "moCompSketchEntHandle_c";

/// The tables of the mesh of a macro feature: the offset of the first record of each and the
/// count of its records.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct MacroMesh {
    pub(crate) vertices: (usize, u32),
    pub(crate) faces: (usize, u32),
}

/// What a reference of a macro feature names.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum MacroReference {
    Entity(WalkedEntity),
    /// The point or curve at `slot` of the sketch `sketch`.
    InSketch {
        sketch: u32,
        slot: u16,
    },
}

/// What a part of a macro feature (`moMacroFeature_c`) holds.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct WalkedMacro {
    /// What each reference that the user selected names, in stream order.
    pub(crate) references: Vec<Option<MacroReference>>,
    /// The selection mark of each reference.
    pub(crate) marks: Vec<u32>,
    /// The name, the type word and the text of each setting.
    pub(crate) settings: Vec<(String, u32, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MeshSource {
    Held,
    Feature(u32),
}

/// How a reference places a plane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PlaneRelation {
    Coincident,
    Parallel,
    Perpendicular,
    Tangent,
    /// At this angle, in radians.
    Angle(f64),
    /// At the angle that the dimension of the plane holds.
    DimensionAngle,
    /// Midway between this reference and another one.
    Midway,
}

/// One reference of a plane that constraints place.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedPlaneReference {
    /// `None` for an angle that the walk did not read.
    pub(crate) relation: Option<PlaneRelation>,
    /// What the reference names, where it names one entity.
    pub(crate) entity: Option<WalkedEntity>,
    /// The sketch line that the reference names, where it names one.
    pub(crate) line: Option<WalkedLine>,
}

/// The references of a plane that constraints place (`moConstraintRefplaneInterfaceData_c`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedPlane {
    /// The name of the plane.
    pub(crate) name: String,
    /// The object number of the plane, where its object holds one.
    pub(crate) number: Option<u32>,
    pub(crate) references: Vec<WalkedPlaneReference>,
}

/// How the reference of a point places it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PointPlace {
    /// On a curve, at this distance in metres along it.
    AlongCurve(f64),
    /// At the center of an edge.
    EdgeCenter,
}

/// The reference of a point, and where its data object ends.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedPoint {
    pub(crate) end: usize,
    pub(crate) place: PointPlace,
    /// What the reference names, where it names one entity.
    pub(crate) entity: Option<WalkedEntity>,
}

/// What the object of a fill pattern holds.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedFill {
    /// Where the feature of the object ends.
    pub(crate) at: usize,
    /// The shape of the seed that the pattern makes itself.
    pub(crate) shape: Option<u32>,
    /// What gives the direction of the rows.
    pub(crate) direction: Option<WalkedEntity>,
    /// The line of a sketch that gives it.
    pub(crate) line: Option<WalkedLine>,
    /// What bounds the area.
    pub(crate) boundary: Vec<Option<WalkedEntity>>,
    /// The place of each instance, as stored.
    pub(crate) points: Vec<[f64; 3]>,
}

impl WalkedFill {
    pub(crate) fn new(at: usize) -> Self {
        Self {
            at,
            shape: None,
            direction: None,
            line: None,
            boundary: Vec::new(),
            points: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedMirror {
    pub(crate) name: String,
    pub(crate) plane: WalkedEntity,
    /// The mirror plane's stored point and normal when the trailing flag is `1`.
    pub(crate) stored_plane: Option<([f64; 3], [f64; 3])>,
}

/// A part of the object of a structural member.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum MemberPart {
    /// The sketch lines that place the profile in a group of segments (`moContourOrientation_c`).
    Alignment(Vec<WalkedLine>),
    /// The line of a segment (`moWeldSegment_c`), and its u32 kind and the u32 of each end.
    Segment(Option<(WalkedLine, [u32; 3])>),
    /// The point of a trim (`moXPointRef_w`) in model coordinates, in metres, the f64 after it and
    /// the line of the segment that trims.
    Trim(Option<([f64; 3], f64, Option<WalkedLine>)>),
}

const ORIENTATION_CLASS: &str = "moContourOrientation_c";
const SEGMENT_CLASS: &str = "moWeldSegment_c";
const TRIM_POINT_CLASS: &str = "moXPointRef_w";
/// The bytes of the seven f64 of a held line.
const LINE_VALUES: usize = 7 * size_of::<f64>();

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct WalkedLine {
    pub(crate) at: usize,
    pub(crate) sketch: u32,
    pub(crate) slot: u16,
    /// The seven f64 after the handle block of the component, in model coordinates.
    pub(crate) held: AxisTail,
}

/// What the size of a [`WalkedRadius`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RadiusForm {
    /// The radius of an edge (`edgeRadiusObject_c`).
    Edge,
    /// The first of the two distances of an edge (`edgeParamsObject_c`).
    Distance,
    /// The radius at a vertex (`moVertDim_c`).
    Vertex,
}

/// The size that an object of a fillet gives to one edge or at one vertex.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedRadius {
    pub(crate) at: usize,
    pub(crate) form: RadiusForm,
    /// The name of its dimension.
    pub(crate) name: String,
    /// The edge or the vertex, where its component names one.
    pub(crate) edge: Option<WalkedEntity>,
}

/// The size of a variable fillet on one of its edges.
const EDGE_DIMENSION: &str = "moEdgeDim_c";
const LIST_OWNERS: &[&str] = &[
    "Chamfer_c",
    "Fillet_c",
    "VarFillet_c",
    "moShell_c",
    "moDome_c",
];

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
    Vertex {
        at: usize,
        entity: Option<WalkedEntity>,
        foreign: Option<ForeignVertex>,
    },
    Plane(u32),
    /// A solid or surface body, by one of its faces.
    Body(Box<WalkedEntity>),
}

/// A sketch's profile body: the compressed body of its `sgSketch` tail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProfileBody {
    pub(crate) stream: usize,
    pub(crate) owner: usize,
}

/// The end a fillet of `swVersion` 6000 to 9000 was read through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FilletEnd {
    Entries,
    EndBlock,
}

pub(crate) type ClassTable = LayeredMap<u32, Arc<str>>;

pub(crate) struct Reader<'b> {
    pub(crate) b: &'b [u8],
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
    /// Where each profile-family object and each object of [`CLOSED_CLASSES`], each
    /// component, each wrapper of a component and each element of a hem edge chain ends, by its
    /// tag position.
    pub(crate) ends: LayeredMap<usize, usize>,
    pub(crate) profile_bodies: Vec<ProfileBody>,
    pub(crate) sketch_planes: Vec<SketchPlanePointer>,
    pub(crate) plane_objects: LayeredMap<usize, PlaneObject>,
    pub(crate) sweeps: Vec<WalkedSweep>,
    /// The `moSketchChain_c` objects read, in stream order.
    pub(crate) sketch_chains: Vec<SketchChain>,
    /// The number of the contour that each component profile with a chooser takes, with the
    /// position after the chooser, in stream order.
    pub(crate) contours: Vec<(usize, u32)>,
    /// The lofts read whose guide curves are contours of sketches, in stream order.
    pub(crate) guides: Vec<WalkedGuides>,
    /// The contours read, in stream order.
    pub(crate) region_contours: Vec<WalkedContour>,
    /// The boxes of contours read, with where each starts, in stream order.
    pub(crate) contour_boxes: Vec<(usize, ContourBox)>,
    /// The span of each object read that holds contours or chains.
    pub(crate) contour_holders: Vec<(ContourHolder, std::ops::Range<usize>)>,
    pub(crate) selections: Vec<WalkedSelection>,
    pub(crate) face_refs: Vec<WalkedFaceReference>,
    pub(crate) edge_refs: Vec<(usize, Vec<Vec<u32>>)>,
    edge_identities: Vec<(usize, WalkedFaceHop)>,
    edge_sides: Vec<(usize, Vec<WalkedFaceHop>)>,
    /// The face of each loop that a reference names, and the faces around it in order.
    loop_refs: Vec<(usize, Vec<WalkedFaceHop>)>,
    /// The edges with a reference that has no list, such as an identity of the edge itself, each
    /// with the lists of the two faces that bound it.
    pub(crate) unlisted_edges: Vec<(WalkedEntity, [Vec<u32>; 2])>,
    pub(crate) end_specs: Vec<WalkedEndSpec>,
    pub(crate) end_direction: Option<[f64; 3]>,
    pub(crate) threads: Vec<WalkedThread>,
    /// The fixed face of each flat pattern object read, with its name, in stream order.
    pub(crate) flat_faces: Vec<(String, Option<FixedFace>)>,
    /// The edge of each edge record of an edge flange, with the name of the flange, in stream order.
    pub(crate) flange_edges: Vec<(String, Option<WalkedEntity>)>,
    /// What each element of a hem edge chain names, with where the chain starts, in stream order.
    pub(crate) hem_chains: Vec<(usize, Named)>,
    pub(crate) lines: Vec<WalkedLine>,
    /// The parts of structural members, each with the place of its object, in stream order.
    pub(crate) member_parts: Vec<(usize, MemberPart)>,
    /// Where the next reference of the last of these starts.
    member_next: Option<usize>,
    pub(crate) thread_values: Vec<ThreadValues>,
    pub(crate) thin_walls: Vec<(usize, u32)>,
    /// Where each `moThinSpec_c` body read that holds the dimension display of its cap ends
    /// starts, in stream order.
    pub(crate) wall_caps: Vec<usize>,
    /// The motions of the moves and copies of bodies read, in stream order.
    pub(crate) body_moves: Vec<WalkedBodyMove>,
    /// Where each `moRevEndSpec_c` body read starts, and its end condition, in stream order.
    pub(crate) turn_ends: Vec<(usize, u32)>,
    /// What the face reference in the end of each revolution that ends at a face names, by where
    /// that end starts.
    pub(crate) turn_faces: Vec<(usize, Option<WalkedEntity>)>,
    /// Where each `moRevolvSurfData_c` body read starts, and its reverse byte, in stream order.
    pub(crate) surface_turns: Vec<(usize, u32)>,
    pub(crate) chamfers: Vec<WalkedChamfer>,
    pub(crate) mesh_sources: Vec<(u32, MeshSource)>,
    pub(crate) macros: Vec<(u32, WalkedMacro)>,
    /// The sketch and the slot that each sketch entity component names, with the place of the
    /// component.
    pub(crate) sketch_slots: Vec<(usize, u32, u16)>,
    pub(crate) displayed: Vec<(usize, Option<f64>)>,
    pub(crate) handle_value: Option<f64>,
    pub(crate) feature_children: Vec<(u32, Vec<u32>)>,
    pub(crate) feature_numbers: LayeredMap<usize, u32>,
    /// The features that stand in place in the object of another feature, by where they end.
    pub(crate) nested_features: Vec<NestedFeature>,
    pub(crate) extensions: Vec<WalkedExtension>,
    pub(crate) curve_contacts: Vec<WalkedCurveContact>,
    pub(crate) loft_merges: Vec<(String, u32)>,
    /// The split lines read, in stream order.
    pub(crate) split_lines: Vec<WalkedSplitLine>,
    /// The wraps read, in stream order.
    pub(crate) wraps: Vec<WalkedWrap>,
    /// The drafts read, in stream order.
    pub(crate) drafts: Vec<WalkedDraft>,
    /// The references of the planes that constraints place, in stream order.
    pub(crate) plane_references: Vec<WalkedPlane>,
    /// The turn words of each helix read, in stream order.
    pub(crate) helices: Vec<HelixWords>,
    pub(crate) point_references: Vec<WalkedPoint>,
    /// The number of the feature of each dome read whose closing option bytes are zero.
    pub(crate) plain_domes: Vec<u32>,
    pub(crate) mirrors: Vec<WalkedMirror>,
    /// The fill patterns, in stream order.
    pub(crate) fills: Vec<WalkedFill>,
    pub(crate) combine_words: Vec<(usize, u32)>,
    hop_reads: Vec<(usize, Arc<WalkedFaceHop>)>,
    pub(super) entities: LayeredMap<usize, Option<WalkedEntity>>,
    references: LayeredMap<usize, usize>,
    pub(crate) entity_reads: Vec<(usize, Option<WalkedEntity>)>,
    pub(crate) projections: Vec<WalkedProjection>,
    pub(crate) sketches: Vec<WalkedSketch>,
    /// Where the record head of each `sgSlot_c` object stands.
    pub(crate) slots: Vec<usize>,
    /// The profile features whose sketch object an earlier stream holds, by name, each with the
    /// index of that object in the object map.
    pub(crate) shared_sketches: Vec<(String, u32)>,
    /// Where each profile feature starts, with its name.
    profile_names: Vec<(usize, String)>,
    pub(crate) reused_profiles: Vec<(String, String)>,
    /// The curves of sketches that components name, by where each component starts.
    sketch_references: LayeredMap<usize, WalkedEntity>,
    /// The end and the members of each group of entities, without members where one is unread.
    pub(crate) group_reads: Vec<(usize, Vec<WalkedEntity>)>,
    pub(crate) fillet_lists: Vec<WalkedList>,
    pub(crate) edge_radii: Vec<WalkedRadius>,
    pub(crate) starts: Vec<WalkedStart>,
    pub(crate) start_types: Vec<(usize, u32)>,
    pub(crate) plane_face_refs: LayeredMap<usize, Vec<usize>>,
    scoped_face_refs: LayeredMap<usize, Vec<usize>>,
    id_reps: LayeredMap<usize, Arc<WalkedFaceHop>>,
    fr_ids: LayeredMap<usize, (u32, u32)>,
    active_face_refs: Vec<(usize, usize, Vec<Arc<WalkedFaceHop>>)>,
    strings: LayeredMap<usize, String>,
    /// The strings that the objects of the earlier stream hold, by map index.
    earlier_strings: Arc<std::collections::BTreeMap<u32, String>>,
    component_paths: LayeredMap<usize, Arc<ComponentPath>>,
    external_features: LayeredMap<usize, [Option<String>; 2]>,
    pub(crate) contexts: Vec<WalkedContext>,
    /// Each `moContextUnitComponent_c`, by its place, with the configuration that it names.
    unit_contexts: Vec<(usize, Option<String>)>,
    /// Where the seven values of each temporary axis start.
    axes: Vec<usize>,
    /// Where the place of each silhouette on its face starts.
    silhouettes: Vec<(usize, Option<u32>)>,
    /// The entities that the sketch blocks place: the number of the feature of the block instance,
    /// and the identifier of the entity in the host sketch.
    block_entities: Vec<(u32, u32)>,
    /// The identifier in the host sketch of each sketch entity component that names an entity of a
    /// block instance, by where the component starts.
    block_references: LayeredMap<usize, u32>,
    pub(crate) names: LayeredMap<usize, String>,
    pub(crate) marks: Vec<MarkOwner>,
    /// Whether a jump took map indices for objects that no rule read.
    pub(crate) jumped: bool,
    pub(crate) native_body_lists: Arc<Vec<V>>,
    pub(crate) hole_scopes: Vec<(u32, Vec<u32>)>,
    pub(crate) made_bodies: Vec<(usize, Vec<u32>)>,
    pub(crate) hole_targets: Vec<(u32, usize, usize)>,
    pub(crate) cabinet_tails: Vec<CabinetTail>,
    pub(crate) block_flags: Vec<(u32, usize)>,
    pub(crate) scale_tails: Vec<ScaleTail>,
    pub(crate) macro_meshes: Vec<MacroMesh>,
    pub(crate) texts: Vec<WalkedText>,
    pub(crate) char_formats: Vec<WalkedCharFormat>,
    pub(crate) layout_assumptions: Vec<String>,
    pub(crate) chamfer_identity_tails: Vec<(u32, u16)>,
    /// The path of the file of each bend table that a flange holds.
    pub(crate) bend_tables: Vec<String>,
    /// Variable-pitch range records read from each helix feature table.
    pub(crate) helix_ranges: Vec<(Option<u32>, Vec<Vec<f64>>)>,
    pub(crate) fillet_zero_blocks: Vec<(usize, u32)>,
    pub(crate) sheet_allowances: Vec<(String, [u8; 5])>,
    pub(crate) positions: LayeredMap<u32, usize>,
    declared_openings: LayeredMap<u32, [u8; OPENING_BYTES]>,
    /// The passed objects that [`Self::shift_passed`] counted: the first index behind them and
    /// their number, in the order of the indices.
    passed_runs: Vec<(u32, u32)>,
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
    /// The u16 after the seed lists of a sketch-driven pattern.
    pub(crate) copy_word: Option<u16>,
    pub(crate) mirror_plane: Option<PlaneObject>,
    pub(crate) body_sources: Option<(usize, usize)>,
    pub(crate) axis_reference: Option<usize>,
    pub(crate) axis_entity: Option<WalkedEntity>,
    pub(crate) directions: [Option<WalkedEntity>; 2],
    pub(crate) body_carrier: Option<PatternBodyCarrier>,
    pub(crate) reverse: Option<[bool; 2]>,
    pub(crate) table_pattern: Option<TablePatternData>,
}

/// The walked skipped-instance records of a table-driven pattern (`moTablePatternItemId_c`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TablePatternSkipped {
    /// Distinct one-based row indices in `1..=points.len()`, sorted in ascending order.
    Rows(Vec<u32>),
    /// A skipped-instance array contained a malformed, duplicate, or out-of-range entry.
    Unread,
}

impl Default for TablePatternSkipped {
    fn default() -> Self {
        Self::Rows(Vec::new())
    }
}

/// The reference that places a table-driven pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TableReference {
    Centroid,
    SketchPoint { sketch: u32, slot: u16 },
    Unread,
}

/// The walked fields of a table-driven pattern (`moTablePattern_c`, sldprt.md §2.3).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TablePatternData {
    /// Ordered `(x, y)` copy coordinates in metres, in the referenced coordinate system's frame.
    pub(crate) points: Vec<[f64; 2]>,
    /// The feature source id of the referenced `moCoordSys_c`, if stated.
    pub(crate) coordinate_system: Option<u32>,
    /// The world-space reference point in metres from the trailing triple.
    pub(crate) reference_point: [f64; 3],
    pub(crate) reference: TableReference,
    /// Skipped one-based table row indices, or `Unread` when the skip array could not be decoded.
    pub(crate) skipped_instances: TablePatternSkipped,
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

macro_rules! snapshot_fields {
    (
        fixed: [ $( $fixed:ident ),* $(,)? ],
        copy: [ $( $copy:ident : $copy_ty:ty ),* $(,)? ],
        clone: [ $( $clone:ident : $clone_ty:ty ),* $(,)? ],
        vec: [ $( $vec:ident ),* $(,)? ] $(,)?
    ) => {
        pub(crate) struct Snapshot {
            $( $copy: $copy_ty, )*
            $( $clone: $clone_ty, )*
            $( $vec: usize, )*
        }

        impl Reader<'_> {
            pub(crate) fn snapshot(&self) -> Snapshot {
                let Self {
                    $( $fixed: _, )*
                    $( $copy, )*
                    $( $clone, )*
                    $( $vec, )*
                } = self;
                Snapshot {
                    $( $copy: *$copy, )*
                    $( $clone: $clone.clone(), )*
                    $( $vec: $vec.len(), )*
                }
            }

            pub(crate) fn restore(&mut self, snapshot: Snapshot) {
                $( self.$copy = snapshot.$copy; )*
                $( self.$clone = snapshot.$clone; )*
                $( self.$vec.truncate(snapshot.$vec); )*
                self.stop_site = None;
                self.stop_chamfer = None;
            }
        }
    };
}

snapshot_fields! {
    fixed: [b, ctx, earlier_strings, depth_stopped, passed_indices, stop_site, stop_open, stop_chamfer],
    copy: [
        p: usize,
        counter: u32,
        ver: Option<u32>,
        compact_base_body: bool,
        favflag: Option<usize>,
        depth: usize,
        handle_value: Option<f64>,
        jumped: bool,
        fillet_end: Option<FilletEnd>,
        end_direction: Option<[f64; 3]>,
        last_tag: Option<(usize, u16)>,
        member_next: Option<usize>,
    ],
    clone: [
        positions: LayeredMap<u32, usize>,
        objs: ClassTable,
        known: ClassTable,
        declared_openings: LayeredMap<u32, [u8; OPENING_BYTES]>,
        passed_runs: Vec<(u32, u32)>,
        st: super::rules::State,
        open: Vec<(Arc<str>, usize)>,
        ends: LayeredMap<usize, usize>,
        plane_objects: LayeredMap<usize, PlaneObject>,
        feature_numbers: LayeredMap<usize, u32>,
        entities: LayeredMap<usize, Option<WalkedEntity>>,
        references: LayeredMap<usize, usize>,
        sketch_references: LayeredMap<usize, WalkedEntity>,
        block_references: LayeredMap<usize, u32>,
        plane_face_refs: LayeredMap<usize, Vec<usize>>,
        scoped_face_refs: LayeredMap<usize, Vec<usize>>,
        strings: LayeredMap<usize, String>,
        component_paths: LayeredMap<usize, Arc<ComponentPath>>,
        external_features: LayeredMap<usize, [Option<String>; 2]>,
        id_reps: LayeredMap<usize, Arc<WalkedFaceHop>>,
        fr_ids: LayeredMap<usize, (u32, u32)>,
        active_face_refs: Vec<(usize, usize, Vec<Arc<WalkedFaceHop>>)>,
        names: LayeredMap<usize, String>,
        native_body_lists: Arc<Vec<V>>,
        checkpoints: Vec<Checkpoint>,
    ],
    vec: [
        group_reads,
        reused_profiles,
        profile_names,
        member_parts,
        plain_domes,
        sketch_slots,
        macros,
        slots,
        selections,
        contour_holders,
        contour_boxes,
        region_contours,
        trace,
        parameters,
        mates,
        profile_bodies,
        sketch_planes,
        sweeps,
        sketch_chains,
        contours,
        guides,
        face_refs,
        end_specs,
        edge_refs,
        edge_identities,
        edge_sides,
        loop_refs,
        unlisted_edges,
        threads,
        flat_faces,
        flange_edges,
        hem_chains,
        lines,
        thread_values,
        thin_walls,
        wall_caps,
        body_moves,
        turn_ends,
        turn_faces,
        surface_turns,
        chamfers,
        mesh_sources,
        displayed,
        feature_children,
        nested_features,
        extensions,
        curve_contacts,
        loft_merges,
        split_lines,
        wraps,
        drafts,
        plane_references,
        helices,
        point_references,
        mirrors,
        fills,
        combine_words,
        hop_reads,
        entity_reads,
        projections,
        sketches,
        shared_sketches,
        fillet_lists,
        edge_radii,
        starts,
        start_types,
        contexts,
        unit_contexts,
        axes,
        silhouettes,
        block_entities,
        marks,
        hole_scopes,
        made_bodies,
        hole_targets,
        cabinet_tails,
        block_flags,
        scale_tails,
        macro_meshes,
        texts,
        char_formats,
        layout_assumptions,
        chamfer_identity_tails,
        bend_tables,
        helix_ranges,
        fillet_zero_blocks,
        profile_inputs,
        pattern_seeds,
        base_bodies,
        sheet_allowances,
    ],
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
            contours: Vec::new(),
            guides: Vec::new(),
            region_contours: Vec::new(),
            contour_boxes: Vec::new(),
            contour_holders: Vec::new(),
            selections: Vec::new(),
            face_refs: Vec::new(),
            end_specs: Vec::new(),
            end_direction: None,
            edge_refs: Vec::new(),
            edge_identities: Vec::new(),
            edge_sides: Vec::new(),
            loop_refs: Vec::new(),
            unlisted_edges: Vec::new(),
            threads: Vec::new(),
            flat_faces: Vec::new(),
            flange_edges: Vec::new(),
            hem_chains: Vec::new(),
            lines: Vec::new(),
            member_parts: Vec::new(),
            member_next: None,
            thread_values: Vec::new(),
            thin_walls: Vec::new(),
            wall_caps: Vec::new(),
            body_moves: Vec::new(),
            turn_ends: Vec::new(),
            turn_faces: Vec::new(),
            surface_turns: Vec::new(),
            chamfers: Vec::new(),
            mesh_sources: Vec::new(),
            macros: Vec::new(),
            sketch_slots: Vec::new(),
            displayed: Vec::new(),
            handle_value: None,
            feature_children: Vec::new(),
            feature_numbers: LayeredMap::default(),
            nested_features: Vec::new(),
            extensions: Vec::new(),
            curve_contacts: Vec::new(),
            loft_merges: Vec::new(),
            split_lines: Vec::new(),
            wraps: Vec::new(),
            drafts: Vec::new(),
            plane_references: Vec::new(),
            helices: Vec::new(),
            point_references: Vec::new(),
            plain_domes: Vec::new(),
            mirrors: Vec::new(),
            fills: Vec::new(),
            combine_words: Vec::new(),
            hop_reads: Vec::new(),
            entities: LayeredMap::default(),
            references: LayeredMap::default(),
            entity_reads: Vec::new(),
            projections: Vec::new(),
            sketches: Vec::new(),
            slots: Vec::new(),
            shared_sketches: Vec::new(),
            profile_names: Vec::new(),
            reused_profiles: Vec::new(),
            sketch_references: LayeredMap::default(),
            group_reads: Vec::new(),
            fillet_lists: Vec::new(),
            edge_radii: Vec::new(),
            starts: Vec::new(),
            plane_face_refs: LayeredMap::default(),
            scoped_face_refs: LayeredMap::default(),
            id_reps: LayeredMap::default(),
            strings: LayeredMap::default(),
            earlier_strings: Arc::default(),
            component_paths: LayeredMap::default(),
            external_features: LayeredMap::default(),
            start_types: Vec::new(),
            contexts: Vec::new(),
            unit_contexts: Vec::new(),
            axes: Vec::new(),
            silhouettes: Vec::new(),
            block_entities: Vec::new(),
            block_references: LayeredMap::default(),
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
            bend_tables: Vec::new(),
            helix_ranges: Vec::new(),
            fillet_zero_blocks: Vec::new(),
            sheet_allowances: Vec::new(),
            positions: LayeredMap::default(),
            declared_openings: LayeredMap::default(),
            passed_runs: Vec::new(),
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

    /// Reads a form that the bytes can fail to have: `Ok(None)` puts the reader back where the form
    /// started. An error passes on.
    pub(crate) fn form<T>(
        &mut self,
        read: impl FnOnce(&mut Self) -> Res<Option<T>>,
    ) -> Res<Option<T>> {
        let snapshot = self.snapshot();
        let found = read(self)?;
        if found.is_none() {
            self.restore(snapshot);
        }
        Ok(found)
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
        reader.earlier_strings = Arc::clone(&self.earlier_strings);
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

    pub(crate) fn list_storage(
        &self,
        count: u32,
        min_item_bytes: usize,
        what: &'static str,
    ) -> Res<Vec<V>> {
        let remaining = self.len().checked_sub(self.p).ok_or(Stop::End(self.p))?;
        let count =
            cadmpeg_core::decode::bounded_count(u64::from(count), min_item_bytes, remaining)
                .ok_or(Stop::End(self.p))?;
        self.ctx
            .alloc_filled_bounded(count, V::None, what)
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
                            let matching = self.positions.iter().filter(|(_, at)| {
                                self.names
                                    .get(at)
                                    .is_some_and(|candidate| candidate == name)
                            });
                            sole(matching).map(|(&index, _)| index)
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
            copy_word: None,
            mirror_plane: None,
            reverse: None,
            table_pattern: None,
        });
    }

    fn open_pattern_list(&mut self) -> Option<&mut PatternSeedList> {
        let &(_, owner) = self.open.last()?;
        self.pattern_seeds
            .last_mut()
            .filter(|list| list.at == owner)
    }

    pub(crate) fn note_pattern_copy_word(&mut self, word: Option<u16>) {
        if let Some(list) = self.open_pattern_list() {
            list.copy_word = word;
        }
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
        let (Some(flags), Some(&(_, at))) =
            (pattern_reverse_flags(word.to_le_bytes()), self.open.last())
        else {
            return;
        };
        if let Some(list) = self
            .pattern_seeds
            .iter_mut()
            .rev()
            .find(|list| list.at == at)
        {
            list.reverse = Some(flags);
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

    /// Give the seed list of the table-driven pattern being read its walked
    /// table fields (sldprt.md §2.3).
    pub(crate) fn note_table_pattern(&mut self, data: TablePatternData) {
        if let Some(list) = self.open_pattern_list() {
            list.table_pattern = Some(data);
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
        let start = self.p;
        let bytes = cadmpeg_core::bytes::take_at(self.b, &mut self.p, N).ok_or(Stop::End(start))?;
        let mut out = [0; N];
        out.copy_from_slice(bytes);
        Ok(out)
    }

    pub(crate) fn u8(&mut self) -> Res<u8> {
        Ok(self.take::<1>()?[0])
    }

    fn scalar<T, const N: usize>(
        &mut self,
        read: impl FnOnce(&[u8], usize) -> Option<T>,
    ) -> Res<T> {
        self.check_depth_stop()?;
        let value = read(self.b, self.p).ok_or(Stop::End(self.p))?;
        self.p = self.p.checked_add(N).ok_or(Stop::End(self.p))?;
        Ok(value)
    }

    pub(crate) fn u16(&mut self) -> Res<u16> {
        self.scalar::<_, 2>(View::u16_le_at)
    }

    pub(crate) fn u32(&mut self) -> Res<u32> {
        self.scalar::<_, 4>(View::u32_le_at)
    }

    pub(crate) fn u64(&mut self) -> Res<u64> {
        self.scalar::<_, 8>(View::u64_le_at)
    }

    pub(crate) fn f64(&mut self) -> Res<f64> {
        self.scalar::<_, 8>(View::f64_le_at)
    }

    pub(crate) fn skip(&mut self, n: usize) {
        if let Some(next) = self.p.checked_add(n) {
            self.p = next;
        } else {
            self.p = self.b.len();
        }
    }

    pub(crate) fn jump(&mut self, to: usize) -> Res<()> {
        self.check_depth_stop()?;
        let from = self.p;
        self.p = to;
        if to > from {
            let first = self.counter;
            self.count_skipped(from, to.min(self.b.len()))?;
            self.jumped |= self.counter != first;
        }
        Ok(())
    }

    fn count_skipped(&mut self, from: usize, to: usize) -> Res<()> {
        const TWO_TAGS: usize = 2 * TAG_LEN;
        self.check_depth_stop()?;
        let bytes = self.b;
        let mut at = from;
        while at.checked_add(TAG_LEN).is_some_and(|end| end <= to) {
            let word = View::u16_le_at(bytes, at).ok_or(Stop::End(at))?;
            if word == NEW_CLASS_WORD {
                let declaration = declaration_at(bytes, at).filter(|found| {
                    found.is_distinct() && found.body().is_some_and(|end| end <= to)
                });
                if let Some(declaration) = declaration {
                    let end = declaration
                        .body()
                        .ok_or_else(|| bad("class declaration overflow"))?;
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
            } else if word == LONG_TAG_WORD {
                if let Some(tag) = tag_at(bytes, at).filter(|tag| tag.end <= to) {
                    if !tag.class {
                        if (1..self.counter).contains(&tag.index) {
                            at = tag.end;
                            continue;
                        }
                    } else if let Some(class) = self.known.get(&tag.index).cloned() {
                        self.count_skipped_object(class, at)?;
                        at = tag.end;
                        continue;
                    }
                }
            } else if let Some(index) = short_class_index(word)
                .filter(|_| at.checked_add(TWO_TAGS).is_some_and(|end| end <= to))
            {
                let class = self.known.get(&u32::from(index)).cloned();
                let next_at = at.checked_add(TAG_LEN).ok_or(Stop::End(at))?;
                let next = View::u16_le_at(bytes, next_at).ok_or(Stop::End(at))?;
                if let Some(class) = class.filter(|class| self.opens_object(at, class, next)) {
                    self.count_skipped_object(class, at)?;
                    at = next_at;
                    continue;
                }
            }
            at = at.checked_add(1_usize).ok_or(Stop::End(at))?;
        }
        Ok(())
    }

    /// Whether the class tag of `class` at `at`, followed by the word `next`, opens an object. What follows the tag is
    /// the first field of the object's body: a null pointer, a back-reference to an object that exists (a number below
    /// the map counter), a count or a flag (a number below [`FIELD_WORD_CEILING`]), the tag of a class that the map
    /// holds (a nested object), a class declaration, or the `CString` of a named object. An identity hop opens with a
    /// back-reference of any size to its owner, and its `moFR_c` follows. A `moPMarkRecord_c` opens
    /// with its mark, a number of any size, so a [`Word::Small`] follows its tag whatever the
    /// counter is. A reference (a class of a name that ends with `Ref_w`) opens with a pointer to its
    /// component. Any other word is data that only looks like a tag: a tag word is followed by a class that exists,
    /// so a word with bit 15 set that names none, or a number that no object index can hold, cannot follow an
    /// object's tag.
    fn opens_object(&self, at: usize, class: &str, next: u16) -> bool {
        const TWO_TAGS: usize = 2 * TAG_LEN;
        let Some(after_tag) = at.checked_add(TAG_LEN) else {
            return false;
        };
        let Some(after_tag_byte) = after_tag.checked_add(1_usize) else {
            return false;
        };
        let counted = u32::from(next) < self.counter;
        if in_stored_values(self.b, at) {
            return false;
        }
        match word_at(self.b, after_tag) {
            Word::Small | Word::Data if ends_stored_value(self.b, after_tag_byte) => false,
            Word::End => false,
            Word::Declaration => {
                declaration_at(self.b, after_tag).is_some_and(|found| found.is_distinct())
            }
            Word::String => true,
            Word::Tag => self.tagged_class_at(after_tag).is_some(),
            Word::Small | Word::Data if next != 0 && class.ends_with(REFERENCE_CLASS_SUFFIX) => {
                let named = self.objs.get(&u32::from(next));
                named.is_some_and(|named| named.starts_with(COMPONENT_CLASS_PREFIX))
            }
            word @ (Word::Small | Word::Data) => {
                next < FIELD_WORD_CEILING
                    || (word == Word::Small && (class == MARK_RECORD_CLASS || counted))
                    || (counted
                        && crate::word::is_id_rep_class(class)
                        && at
                            .checked_add(TWO_TAGS)
                            .and_then(|pos| self.tagged_class_at(pos))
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
        let Some(bytes) = body
            .checked_add(OPENING_BYTES)
            .and_then(|end| self.b.get(body..end))
        else {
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
    /// (sldprt.md §2.3). Where two such classes state those bytes, [`Self::owned_shift`] chooses
    /// between them. `None` where the map holds no class below the tag whose body opening those
    /// bytes are, where the bytes do not choose one, or where an earlier tag showed passed objects
    /// between the open object and the class.
    fn passed_class(&mut self, index: u32, at: usize) -> Option<Arc<str>> {
        if self.passed_indices == PassedIndices::Unread {
            return None;
        }
        let opening_start = at.checked_add(TAG_LEN)?;
        let opening_end = opening_start.checked_add(OPENING_BYTES)?;
        let bytes = self.b.get(opening_start..opening_end)?;
        let mut opening = [0_u8; OPENING_BYTES];
        opening.copy_from_slice(bytes);
        let shifts: Vec<u32> = (1..=PASSED_INDICES)
            .filter(|&passed| {
                index
                    .checked_sub(passed)
                    .is_some_and(|below| self.declared_openings.get(&below) == Some(&opening))
            })
            .collect();
        let (shift, owner) = match shifts.as_slice() {
            [] => return None,
            &[shift] => (shift, None),
            several => {
                let (shift, owner) = self.owned_shift(several, opening)?;
                (shift, Some(owner))
            }
        };
        let below = index.checked_sub(shift)?;
        let class = self.known.get(&below).cloned()?;
        let from = owner.map_or(below, |owner| owner.min(below));
        let counted_between = |&(start, _): &(u32, u32)| start > from && start <= below;
        if self.passed_runs.iter().any(counted_between) {
            // Those objects take a part of the shift, so the class would not reach the tag's index.
            return None;
        }
        if !self.shift_passed(from, shift) {
            return None;
        }
        self.layout_assumptions.push(format!(
            "the class tag at +{at} names the class that its declaration placed at map index \
             {below}, so the walk passed {shift} object(s) whose bytes no rule of the enclosing classes \
             counts",
        ));
        Some(class)
    }

    /// The one shift of `shifts` that puts an open object at the index that the back-reference at
    /// the start of the body opening `opening` states, and the index that the map gives that object.
    fn owned_shift(&self, shifts: &[u32], opening: [u8; OPENING_BYTES]) -> Option<(u32, u32)> {
        let word = View::u16_le_at(&opening, 0)?;
        if word == 0 || word >= LONG_TAG_WORD {
            return None;
        }
        let mut owned = shifts.iter().filter_map(|&shift| {
            let owner = u32::from(word).checked_sub(shift)?;
            let at = self.positions.get(&owner)?;
            let open = self.open.iter().any(|(_, open)| open == at);
            open.then_some((shift, owner))
        });
        let found = owned.next()?;
        owned.next().is_none().then_some(found)
    }

    /// Moves every map index from `below` up by `shift`, and the counter with them. A class tag
    /// shows only that the walk passed the objects before the class's declaration, so the objects
    /// that an earlier call counted before a later declaration can be the same ones: an index
    /// behind those moves only by what they leave of `shift`.
    fn shift_passed(&mut self, below: u32, shift: u32) -> bool {
        let mut left = shift;
        let mut moves = vec![(below, shift)];
        let mut runs: Vec<(u32, u32)> = Vec::new();
        for &(start, passed) in &self.passed_runs {
            if start <= below {
                runs.push((start, passed));
                continue;
            }
            let shared = passed.min(left);
            let (Some(more), Some(rest)) = (passed.checked_sub(shared), left.checked_sub(shared))
            else {
                return false;
            };
            left = rest;
            moves.push((start, left));
            if more > 0 {
                let Some(start) = start.checked_add(left) else {
                    return false;
                };
                runs.push((start, more));
            }
        }
        let (Some(behind), Some(counter)) =
            (below.checked_add(shift), self.counter.checked_add(left))
        else {
            return false;
        };
        let raise = |kept: u32| {
            moves
                .iter()
                .rev()
                .find(|&&(from, _)| kept >= from)
                .and_then(|&(_, by)| kept.checked_add(by))
                .unwrap_or(kept)
        };
        self.known.rekey(raise);
        self.objs.rekey(raise);
        self.positions.rekey(raise);
        self.declared_openings.rekey(raise);
        runs.push((behind, shift));
        runs.sort_unstable();
        self.passed_runs = runs;
        self.counter = counter;
        true
    }

    pub(crate) fn take_tagged_object(&mut self) -> Res<()> {
        self.check_depth_stop()?;
        let at = self.p;
        let class = self
            .tagged_class_at(at)
            .cloned()
            .ok_or_else(|| bad(format!("no class tag at {at}")))?;
        self.count_skipped_object(class, at)?;
        self.p = self.tag_end(at);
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
            match stopped(error.into()) {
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

    fn expect_span(
        &mut self,
        len: usize,
        matches: impl FnOnce(&Self) -> bool,
        expected: impl FnOnce() -> String,
        what: &str,
    ) -> Res<()> {
        self.check_depth_stop()?;
        if !matches(self) {
            return Err(bad(format!(
                "expected {} {what} at +{}",
                expected(),
                self.p
            )));
        }
        self.p = self.p.checked_add(len).ok_or(Stop::End(self.p))?;
        Ok(())
    }

    pub(crate) fn expect_bytes(&mut self, bytes: &[u8], what: &str) -> Res<()> {
        self.expect_span(bytes.len(), |r| r.eq(r.p, bytes), || lower_hex(bytes), what)
    }

    pub(crate) fn expect_zeros(&mut self, n: usize, what: &str) -> Res<()> {
        self.expect_span(n, |r| r.zeros(r.p, n), || format!("{n} zero bytes"), what)
    }

    /// `r.cstring()`: an MFC `CString` (`ff fe ff`, a u8 or `ff` and a u16
    /// length, UTF-16LE).
    pub(crate) fn cstring(&mut self) -> Res<String> {
        let text = self.cstring_text()?;
        let end = text.end;
        let value = self.retained_utf16(text, "retain SLDPRT archive CString")?;
        self.p = end;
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
        if !self.eq(self.p, &STRING_MARKER) {
            return Err(match self.last_class() {
                Some(class) => bad(format!("no CString at {} in {class}", self.p)),
                None => bad(format!("no CString at {}", self.p)),
            });
        }
        text_range(self.b, self.p).ok_or(Stop::End(self.p))
    }

    /// The class that the declaration at `at` names, leaving the reader at the object's body. Bytes
    /// that are no class name stop the walk at the declaration, and the stop states where they stand
    /// instead of repeating them.
    pub(crate) fn declared_class(&mut self, at: usize) -> Res<Arc<str>> {
        declaration_head(self.b, at).ok_or(Stop::End(at))?;
        let declaration =
            declaration_at(self.b, at).ok_or_else(|| bad(format!("no class name at {at}")))?;
        self.p = declaration.body().ok_or(Stop::End(at))?;
        Ok(declaration.name.into())
    }

    pub(crate) fn ptr(&mut self, want: Option<&[&str]>) -> Res<Ptr> {
        self.check_depth_stop()?;
        let w = self.u16()?;
        if w == 0 {
            return Ok(Ptr::Null);
        }
        let at = self.p.checked_sub(2_usize).ok_or(Stop::End(self.p))?;
        if w == 0xffff && self.at_stream_trailer(at) {
            // The eight bytes that end the stream are no object: the pointer is null and the stream is read.
            // Their owner is open item EV-24, so the reading is reported as an assumption.
            self.layout_assumptions
                .push("stream: assume the eight-byte end trailer".into());
            self.p = self.b.len();
            return Ok(Ptr::Null);
        }
        self.last_tag = Some((at, w));
        if tag_at(self.b, at).is_some_and(|tag| tag.class) {
            self.check_object_depth()?;
        }
        let class: Arc<str> = if w == 0xffff {
            let class = self.declared_class(at)?;
            self.note_declared_opening(self.counter, self.p);
            self.known.insert(self.counter, class.clone());
            self.bump_counter()?;
            class
        } else if w == LONG_TAG_WORD {
            self.u32()?;
            let tag = tag_at(self.b, at).ok_or(Stop::End(at))?;
            if !tag.class {
                self.note_ref_pointer(tag.index)?;
                return Ok(Ptr::Ref {
                    index: tag.index,
                    class: self.objs.get(&tag.index).cloned(),
                });
            }
            self.known
                .get(&tag.index)
                .cloned()
                .ok_or_else(|| bad(format!("unknown long class index {}", tag.index)))?
        } else if let Some(index) = short_class_index(w).map(u32::from) {
            match self.known.get(&index).cloned() {
                Some(class) => class,
                None => self
                    .passed_class(index, at)
                    .ok_or_else(|| bad(format!("unknown class index {index} at {at}")))?,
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

    /// Keep the end of the feature object of `class` at `at`, where it stands in place in the
    /// object of another feature.
    fn note_nested(&mut self, class: &str, at: usize) {
        let numbers = &self.feature_numbers;
        if !numbers.contains_key(&at) {
            return;
        }
        let mut holders = self.open.iter().rev();
        let holder = holders.find_map(|(_, holder)| numbers.get(holder));
        if let Some(parent) = holder.copied() {
            self.nested_features.push(NestedFeature {
                parent,
                at,
                end: self.p,
                headed: HEADED_DATUMS.contains(&class),
            });
        }
    }

    /// The place in `nested_features` of the datum in place whose object ends at `at`. The objects
    /// of the features that hold it can end there too.
    pub(crate) fn closed_datum(&self, at: usize) -> Option<usize> {
        let nested = self.nested_features.iter().enumerate().rev();
        let mut ended = nested.take_while(|(_, own)| own.end == at);
        ended.find(|(_, own)| own.headed).map(|(place, _)| place)
    }

    /// Let the datum `datum` hold what the walk read after its object: its data and the features
    /// in place there.
    pub(crate) fn extend_datum(&mut self, datum: Option<usize>) {
        let held = datum.and_then(|datum| self.nested_features.get_mut(datum..));
        let Some([datum, after @ ..]) = held else {
            return;
        };
        let from = std::mem::replace(&mut datum.end, self.p);
        if let Some(number) = self.feature_numbers.get(&datum.at) {
            let holder = datum.parent;
            let held = |inner: &&mut NestedFeature| inner.parent == holder && inner.at >= from;
            for inner in after.iter_mut().filter(held) {
                inner.parent = *number;
            }
        }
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
        let data = super::rules::feature::ref_plane::is_plane_data(&class);
        let datum = data.then(|| self.closed_datum(at)).flatten();
        let value = rule(self);
        self.open.pop();
        drop(guard);
        self.depth = self
            .depth
            .checked_sub(1_usize)
            .ok_or_else(|| bad("archive object depth underflows"))?;
        self.check_depth_stop()?;
        let value = value?;
        if PROFILE_FAMILY.contains(&&*class)
            || CLOSED_CLASSES.contains(&&*class)
            || &*class == SPLIT_PROJECTION_CLASS
            || ENTITY_CLASSES.contains(&&*class)
            || CURVE_CLASSES.contains(&&*class)
            || &*class == GROUP_CLASS
            || &*class == crate::sheet_classes::HEM_EDGE_CLASS
            || class.ends_with(WRAPPER_SUFFIX)
            || class.ends_with(HANDLE_SUFFIX)
        {
            self.ends.insert(at, self.p);
        }
        self.note_nested(&class, at);
        self.extend_datum(datum);
        self.note_member_part(&class, at);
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
        if BODY_CLASSES.contains(&&*class) || &*class == SKETCH_CLASS {
            self.ends.insert(at, self.p);
        }
        if ENTITY_CLASSES.contains(&&*class) {
            let entity = self.entity(&class, at, &value).or_else(|| {
                BODY_CLASSES
                    .contains(&&*class)
                    .then(|| self.numbered_body())
            });
            let unlisted = entity.as_ref().filter(|entity| entity.is_unlisted_edge());
            if let Some((edge, faces)) = unlisted.zip(self.edge_faces_in(at..self.p)) {
                self.unlisted_edges.push((edge.clone(), faces));
            }
            self.entities.insert(at, entity.clone());
            self.entity_reads.push((self.p, entity));
        } else if let Some(entity) = self.sketch_reference(&class, at, &value) {
            self.sketch_references.insert(at, entity);
        }
        if REFERENCE_CLASSES.contains(&&*class) {
            self.references.insert(at, self.p);
        }
        let holder = match &*class {
            "moContourChooser_c" => Some(ContourHolder::Chooser),
            "moSketchRegion_c" => Some(ContourHolder::Region),
            _ => None,
        };
        if let Some(holder) = holder {
            self.contour_holders.push((holder, at..self.p));
        }
        if &*class == "moProfileFeature_c" {
            self.note_selection(at, &value);
        }
        if CURVE_CLASSES.contains(&&*class) {
            let curve = self.curve_feature(at, &value);
            self.entities.insert(at, curve);
        }
        if &*class == GROUP_CLASS {
            let group = self.group(at);
            let members = match &group {
                Some(WalkedEntity::Group(members)) => members.clone(),
                _ => Vec::new(),
            };
            self.group_reads.push((self.p, members));
            self.entities.insert(at, group);
        }
        let retained = retained_value_bytes(&value)?;
        self.ctx
            .retain_bytes(retained, "retain SLDPRT CArchive object value")
            .map_err(stopped)?;
        Ok(Ptr::Obj { class, value })
    }

    /// Whether the object read from `at` on names an entity of another part, through a context
    /// component. Its feature number is then none of this part.
    fn in_context(&self, at: usize) -> bool {
        let mut read = self.trace.iter().rev().take_while(|object| object.at > at);
        read.any(|object| &*object.class == "moContextChainComponent_c")
    }

    /// The sketch or the curve feature that the component `value`, read from `at` on, names.
    fn curve_feature(&self, at: usize, value: &V) -> Option<WalkedEntity> {
        let feature = u32::try_from(value.get("fid").as_int()?).ok()?;
        if self.in_context(at) {
            return None;
        }
        self.curve(at, feature)
    }

    /// What a component of `class`, read from `at` on, names, where only a reference of a sketch
    /// reads it.
    fn sketch_reference(&self, class: &str, at: usize, value: &V) -> Option<WalkedEntity> {
        let named = [SILHOUETTE_CLASSES.as_slice(), &[POINT_CLASS, TURNED_CLASS]];
        if !named.iter().any(|classes| classes.contains(&class)) || self.in_context(at) {
            return None;
        }
        let feature = || u32::try_from(value.get("fid").as_int()?).ok();
        match class {
            POINT_CLASS => feature().map(WalkedEntity::Datum),
            TURNED_CLASS => feature().map(WalkedEntity::Axis),
            _ => {
                // The first identity is that of the face, and those after it are of the faces at
                // the ends of the silhouette.
                let mut hops = self.face_hops(at..self.p);
                let hop = hops.next()?;
                let listed = hop.list().map(WalkedEntity::Face);
                let face = listed.unwrap_or_else(|| WalkedEntity::Identity(Box::new(hop.clone())));
                Some(WalkedEntity::Silhouette {
                    class: class.to_owned(),
                    face: Box::new(face),
                })
            }
        }
    }

    fn entity(&self, class: &str, at: usize, value: &V) -> Option<WalkedEntity> {
        if self.in_context(at) {
            return None;
        }
        if class == REFERENCE_SURFACE_CLASS {
            let feature = u32::try_from(value.get("fid").as_int()?).ok()?;
            return Some(WalkedEntity::Surface(feature));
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
        if class == LOOP_CLASS {
            return only_in(&self.loop_refs, &(at..self.p))
                .cloned()
                .map(WalkedEntity::Loop);
        }
        let mut hops = self.hop_reads[first..].iter().map(|(_, hop)| &**hop);
        if class == "moCompFace_c" {
            let hop = hops.next()?;
            let identity = || {
                let own = crate::word::is_surf_id_rep_class(&hop.class) && hop.unlisted();
                own.then(|| WalkedEntity::Identity(Box::new(hop.clone())))
            };
            return hop.list().map(WalkedEntity::Face).or_else(identity);
        }
        if BODY_CLASSES.contains(&class) {
            let hop = hops.next()?;
            let list = hop.list().map(|list| WalkedEntity::Body(Some(list)));
            let identity = || (hop.fid != 0).then(|| WalkedEntity::BodyBy(Box::new(hop.clone())));
            return list.or_else(identity);
        }
        let lists = hops.map(WalkedFaceHop::list);
        let corner = self.hop_reads[first..]
            .iter()
            .map(|(_, hop)| (**hop).clone());
        let corner = || Some(corner.collect::<Vec<_>>()).filter(|hops| !hops.is_empty());
        let vertex = lists.collect::<Option<Vec<_>>>().map(WalkedEntity::Vertex);
        vertex.or_else(|| corner().map(WalkedEntity::Corner))
    }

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

    pub(crate) fn note_curve_contact(&mut self, start: usize, condition: Option<u32>) {
        let read = self.trace.iter().rev();
        let read = read.take_while(|object| object.at >= start);
        let component = read
            .filter(|object| CONTACT_CLASSES.contains(&&*object.class))
            .last();
        let curve = match component.map(|object| object.at) {
            Some(at) => self.component(at),
            None => self.entities_from(start).into_iter().next().flatten(),
        };
        self.curve_contacts.push(WalkedCurveContact {
            end: self.p,
            curve,
            condition,
        });
    }

    /// Where the body of the object read at `at` starts.
    pub(crate) fn body_of(&self, at: usize) -> Option<usize> {
        let mut read = self.trace.iter().rev().take_while(|object| object.at >= at);
        read.find(|object| object.at == at)
            .map(|object| object.body)
    }

    /// Where the object with the map index `index` stands.
    pub(crate) fn object_at(&self, index: u32) -> Option<usize> {
        self.positions.get(&index).copied()
    }

    /// What the component of the reference object at `at` names.
    pub(crate) fn referred(&self, at: usize) -> Option<WalkedEntity> {
        let mut read = self.trace.iter().rev();
        self.component(read.find(|object| object.at == at)?.body)
    }

    /// What the component of the sketch or the curve `feature`, whose tag stands at `at`, names:
    /// one contour where it holds a contour chooser.
    fn curve(&self, at: usize, feature: u32) -> Option<WalkedEntity> {
        let mut contours = self.contours.iter().rev();
        let Some((_, contour)) = contours.next().filter(|(end, _)| *end > at) else {
            return Some(WalkedEntity::Curve(feature));
        };
        let chains = self.sketch_chains.iter().filter(|chain| chain.end > at);
        let chain = crate::sole::sole(chains.filter(|chain| chain.contour == *contour))?;
        (!chain.curves.is_empty()).then(|| {
            WalkedEntity::Contour(GuideContour {
                sketch: feature,
                curves: chain.curves.clone(),
            })
        })
    }

    /// The members of the entity group whose tag stands at `at`: what each component in it names
    /// that stands in no other one.
    fn group(&self, at: usize) -> Option<WalkedEntity> {
        let first = self.trace.partition_point(|object| object.at <= at);
        let mut members = Vec::new();
        let mut inside = at;
        for object in self.trace.get(first..)? {
            let class = &&*object.class;
            if object.at < inside
                || !(ENTITY_CLASSES.contains(class) || CURVE_CLASSES.contains(class))
            {
                continue;
            }
            inside = *self.ends.get(&object.at)?;
            members.push(self.component(object.at)?);
        }
        (!members.is_empty()).then_some(WalkedEntity::Group(members))
    }

    pub(super) fn component(&self, at: usize) -> Option<WalkedEntity> {
        self.entities.get(&at).cloned().flatten()
    }

    /// The class of the feature that the object list being read belongs to. The mark record of the
    /// feature writes its first list.
    pub(crate) fn list_owner(&self) -> Option<&str> {
        let [owners @ .., _] = &self.open[..] else {
            return None;
        };
        let mut owners = owners.iter().rev().map(|(class, _)| &**class);
        owners.find(|class| *class != "moPMarkRecord_c")
    }

    /// Whether the object list being read belongs to a fillet, a chamfer, a shell or a dome. Its
    /// members are then kept.
    pub(crate) fn starts_fillet_list(&mut self) -> bool {
        let fillet = self
            .list_owner()
            .is_some_and(|class| LIST_OWNERS.contains(&class));
        if let (true, Some(&(_, at))) = (fillet, self.open.last()) {
            self.note_empty_list(at);
        }
        fillet
    }

    /// Whether the object being read stands in one of class `class`.
    pub(crate) fn stands_in(&self, class: &str) -> bool {
        let mut around = self.open.iter().rev().skip(1);
        around.next().is_some_and(|(outer, _)| &**outer == class)
    }

    /// The class of the handle `handle`, or of the earlier one that it points to, and the slot that
    /// the handle names.
    fn handle(&self, handle: &Ptr) -> Option<(String, Option<u16>)> {
        let slot = |slot: i64| u16::try_from(slot).ok();
        match handle {
            Ptr::Obj { class, value } if class.ends_with("Handle") => {
                Some((class.to_string(), value.as_int().and_then(slot)))
            }
            Ptr::Ref { index, .. } => {
                let at = *self.positions.get(index)?;
                let mut read = self.trace.iter().rev();
                let object = read.find(|object| object.at == at)?;
                let class = object.class.to_string();
                let named = class.ends_with("Handle");
                named.then(|| (class, self.pu16(object.body).ok()))
            }
            _ => None,
        }
    }

    /// The dimension that `dimension`, read from `start` on, is.
    pub(crate) fn dimension(&self, start: usize, dimension: &Ptr) -> Option<WalkedDimension> {
        let class = dimension.obj_class()?;
        let Some(V::Ptr(parameter)) = dimension.value() else {
            return None;
        };
        let parameter = parameter.value()?;
        let V::Str(name) = parameter.get("name") else {
            return None;
        };
        let stored = parameter.get("ops").as_list().unwrap_or_default().iter();
        let stored = stored.filter_map(|operand| match operand {
            V::Ptr(operand) => self.handle(operand),
            _ => None,
        });
        let mut operands = stored.collect::<Vec<_>>();
        if operands.is_empty() || class == POINT_ANGLE {
            let read = self.trace.iter().rev();
            let read = read.take_while(|object| object.at >= start);
            let handles = read.filter(|object| object.class.ends_with("Handle"));
            operands = handles
                .map(|object| (object.class.to_string(), self.pu16(object.body).ok()))
                .collect();
            operands.reverse();
        }
        let word = |key| {
            parameter
                .get(key)
                .as_int()
                .and_then(|word| u32::try_from(word).ok())
        };
        Some(WalkedDimension {
            at: start,
            end: self.p,
            class: class.to_owned(),
            name: name.clone(),
            value: parameter.get("value").as_f64(),
            measure: word("measure"),
            applied: applied(parameter),
            sides: self.dimension_sides(start).filter(|_| operands.len() == 2),
            direction: self
                .dimension_direction(start)
                .filter(|_| class == ONE_LINE_ANGLE),
            operands,
        })
    }

    /// The two words after the last handle of the dimension that starts at `start`.
    fn dimension_sides(&self, start: usize) -> Option<[u16; 2]> {
        let first = self.after_handles(start)?;
        let second = first.checked_add(size_of::<u16>())?;
        let third = second.checked_add(size_of::<u16>())?;
        let word = |at| self.pu16(at).ok().filter(|word| SIDES.contains(word));
        let sides = [word(first)?, word(second)?];
        word(third).map(|_| sides)
    }

    /// The direction that the dimension that starts at `start` stores after its three words and a
    /// u32 `0`.
    fn dimension_direction(&self, start: usize) -> Option<[f64; 3]> {
        const WORDS_LEN: usize = 3 * size_of::<u16>();
        let words = self.after_handles(start)?;
        let zero = words.checked_add(WORDS_LEN)?;
        let mut at = zero.checked_add(size_of::<u32>())?;
        if View::u32_le_at(self.b, zero)? != 0 {
            return None;
        }
        let mut direction = [0.0; 3];
        for component in &mut direction {
            *component = View::f64_le_at(self.b, at)?;
            at = at.checked_add(size_of::<f64>())?;
        }
        Some(direction)
    }

    /// Where the last handle of the dimension that starts at `start` ends.
    fn after_handles(&self, start: usize) -> Option<usize> {
        let read = self.trace.iter().rev();
        let mut read = read.take_while(|object| object.at >= start);
        let last = read.find(|object| object.class.ends_with(HANDLE_SUFFIX))?;
        self.ends.get(&last.at).copied()
    }

    /// Keep where the open object, the profile feature `name`, starts.
    pub(crate) fn note_profile(&mut self, name: &V) {
        if let V::Str(name) = name {
            self.profile_names.push((self.object_start(), name.clone()));
        }
    }

    /// Keep that the profile feature `name` reuses the sketch of the one that `base` points to.
    pub(crate) fn note_reused_profile(&mut self, name: &V, base: &Ptr) {
        let (V::Str(name), Ptr::Ref { index, .. }) = (name, base) else {
            return;
        };
        let at = self.positions.get(index).copied();
        let mut profiles = self.profile_names.iter();
        if let Some((_, base)) = profiles.find(|(start, _)| Some(*start) == at) {
            self.reused_profiles.push((name.clone(), base.clone()));
        }
    }

    /// Keep that the profile feature `name` has the sketch object that `sketch` points to, where an
    /// earlier stream or another object of this one holds it.
    pub(crate) fn note_shared_sketch(&mut self, name: &V, sketch: &Ptr) {
        if let (V::Str(name), Ptr::Ref { index, .. }) = (name, sketch) {
            let class = self.objs.get(index);
            let here = class.is_some_and(|class| &**class == SKETCH_CLASS);
            if here || !self.positions.contains_key(index) {
                self.shared_sketches.push((name.clone(), *index));
            }
        }
    }

    /// Where the object being read starts.
    pub(crate) fn object_start(&self) -> usize {
        self.open.last().map_or(self.p, |(_, at)| *at)
    }

    /// The name of the parameter of class `class` that the object read from `start` on holds.
    pub(crate) fn parameter_name(&self, start: usize, class: &str) -> Option<String> {
        let read = self.trace.iter().rev();
        let inside = read.take_while(|object| object.at >= start);
        let parameter = sole(inside.filter(|object| &*object.class == class))?;
        self.names.get(&parameter.at).cloned()
    }

    /// Keep the size object of `form` being read: the name of its length parameter, and what its
    pub(crate) fn note_edge_radius(&mut self, form: RadiusForm, edge_at: usize, edge: &Ptr) {
        let Some(&(_, at)) = self.open.last() else {
            return;
        };
        let read = self.trace.iter().rev();
        let inside = read.take_while(|object| object.at > at);
        let length = sole(inside.filter(|object| &*object.class == "moLengthParameter_c"));
        let Some(name) = length
            .and_then(|object| self.names.get(&object.at))
            .cloned()
        else {
            return;
        };
        let edge = self
            .pointed_at(edge_at, edge)
            .and_then(|at| self.entities.get(&at).cloned().flatten());
        self.edge_radii.push(WalkedRadius {
            at,
            form,
            name,
            edge,
        });
    }

    /// Keep the box of a contour, by the coordinates of its center and its diagonal.
    pub(crate) fn note_contour_box(&mut self, values: &[V]) {
        let values = values.iter().map(V::as_f64).collect::<Option<Vec<_>>>();
        if let Some([x, y, z, diagonal]) = values.as_deref() {
            let around = ContourBox {
                center: [*x, *y, *z],
                diagonal: *diagonal,
            };
            self.contour_boxes.push((self.object_start(), around));
        }
    }

    /// The curve that the edge reference read since the identity hop `from` names, with the
    /// curves at its ends.
    pub(crate) fn contour_curve(&self, from: usize) -> Option<ContourCurve> {
        let curve = |hop: &WalkedFaceHop| {
            let trimmed = TRIMMED_CURVE_IDENTITIES.contains(&hop.class.as_str());
            let identifier = View::over_retained(&hop.own).req_u32_le().ok()?;
            trimmed.then_some(identifier)
        };
        let [(_, _face), (_, first), (_, second), (_, own)] = self.hop_reads.get(from..)? else {
            return None;
        };
        Some(ContourCurve {
            curve: curve(own)?,
            beside: [curve(first), curve(second)],
        })
    }

    /// The span of the earlier sketch object in this stream that the profile feature `name` names.
    fn named_sketch(&self, name: &str) -> Option<std::ops::Range<usize>> {
        let mut shared = self.shared_sketches.iter().rev();
        let (_, index) = shared.find(|(feature, _)| feature == name)?;
        let start = *self.positions.get(index)?;
        Some(start..*self.ends.get(&start)?)
    }

    /// Keep the contours and the chains that the profile feature read from `at` takes of its
    /// sketch: those that it holds, or those of the sketch object before it that it names.
    fn note_selection(&mut self, at: usize, value: &V) {
        let V::Str(name) = value.get("name") else {
            return;
        };
        let own = at..self.p;
        let mut holders = self.contour_holders.iter();
        let chosen = holders
            .any(|(holder, span)| *holder == ContourHolder::Chooser && own.contains(&span.start));
        // A feature without a chooser and parts takes those of the sketch before it that it names.
        let selection = self.selection_in(name, &own).or_else(|| {
            let sketch = self.named_sketch(name).filter(|_| !chosen)?;
            self.selection_in(name, &sketch)
        });
        self.selections.extend(selection);
    }

    /// The contours and the chains in the bytes `within` that the profile feature `name` takes:
    /// those of a contour chooser there, or else all outside the regions.
    fn selection_in(&self, name: &str, within: &std::ops::Range<usize>) -> Option<WalkedSelection> {
        let held = self.contour_holders.iter();
        let held = held.filter(|(_, span)| within.contains(&span.start));
        let (choosers, regions): (Vec<_>, Vec<_>) =
            held.partition(|(holder, _)| *holder == ContourHolder::Chooser);
        let taken = |position: usize| {
            within.contains(&position)
                && !regions.iter().any(|(_, span)| span.contains(&position))
                && (choosers.is_empty()
                    || choosers.iter().any(|(_, span)| span.contains(&position)))
        };
        let contours = self
            .region_contours
            .iter()
            .filter(|contour| taken(contour.at));
        let contours = contours.collect::<Vec<_>>();
        let boxes = self.contour_boxes.iter().filter(|(at, _)| taken(*at));
        let boxes = boxes.map(|(_, around)| *around).collect::<Vec<_>>();
        let paired = boxes.len() == contours.len();
        let regions = contours
            .iter()
            .enumerate()
            .map(|(index, contour)| WalkedRegion {
                curves: contour.curves.clone(),
                around: boxes.get(index).copied().filter(|_| paired),
            });
        let chains = self
            .sketch_chains
            .iter()
            .filter(|chain| chain.end.checked_sub(1_usize).is_some_and(&taken));
        let selection = WalkedSelection {
            name: name.to_owned(),
            regions: regions.collect(),
            chains: chains.map(|chain| chain.curves.clone()).collect(),
            chosen: !choosers.is_empty(),
        };
        let empty = selection.regions.is_empty() && selection.chains.is_empty();
        (!empty).then_some(selection)
    }

    /// The body of the component that ends here and has no face reference: a u32 count of
    /// identifiers, the identifiers and i32 `-1` follow it.
    fn numbered_body(&self) -> WalkedEntity {
        let read = || {
            let count = usize::try_from(self.pu32(self.p).ok()?).ok()?;
            let first = self.p.checked_add(size_of::<u32>())?;
            let end = first.checked_add(count.checked_mul(size_of::<u32>())?)?;
            let closed = count <= BODY_IDENTIFIERS && self.eq(end, &[0xff; 4]);
            let ids = (first..end).step_by(size_of::<u32>());
            closed.then(|| ids.map(|at| self.pu32(at).ok()).collect::<Option<Vec<_>>>())?
        };
        read().map_or(WalkedEntity::Body(None), WalkedEntity::BodyIds)
    }

    /// Keep the number of the contour that the component profile being read takes.
    pub(crate) fn note_contour(&mut self, contour: u32) {
        self.contours.push((self.p, contour));
    }

    /// Keep an object list at `at` of a feature whose lists are kept, with no members.
    pub(crate) fn note_empty_list(&mut self, at: usize) {
        self.fillet_lists.push(WalkedList {
            at,
            members: Vec::new(),
        });
    }

    pub(crate) fn note_fillet_member(&mut self, at: usize, member: &Ptr) {
        let named = if member.obj_class() == Some(EDGE_DIMENSION) {
            // The object of a size on an edge holds the edge.
            self.entity_in(at..self.p).filter(WalkedEntity::is_edge)
        } else {
            self.pointed_at(at, member)
                .and_then(|at| self.entities.get(&at).cloned().flatten())
        };
        if let Some(list) = self.fillet_lists.last_mut() {
            list.members.push(named);
        }
    }

    /// Keep that the sketch entity component being read names the point at `slot` of the sketch
    /// `feature`.
    pub(crate) fn note_sketch_point(&mut self, feature: u32, slot: Option<u16>) {
        if let Some(&(_, at)) = self.open.last() {
            let point = WalkedEntity::SketchPoint {
                sketch: feature,
                slot,
                held: None,
            };
            self.sketch_references.insert(at, point.clone());
            self.entities.insert(at, Some(point));
        }
    }

    /// Keep the words from here on that name the facet vertex whose component is being read.
    pub(crate) fn note_facet_vertex(&mut self) {
        let Some(&(_, at)) = self.open.last() else {
            return;
        };
        let word = |index: usize| {
            let offset = index.checked_mul(size_of::<u32>())?;
            self.pu32(self.p.checked_add(offset)?).ok()
        };
        let words = (1..=FACET_VERTEX_WORDS).map(word).collect();
        if let (Some(feature), Some(words), false) = (word(0), words, self.in_context(at)) {
            let vertex = WalkedEntity::FacetVertex { feature, words };
            self.sketch_references.insert(at, vertex);
        }
    }

    /// Keep that the sketch entity component being read names the curve at `slot` of the records
    /// of class `handle` of the sketch `sketch`.
    pub(crate) fn note_sketch_curve(&mut self, sketch: u32, handle: &str, slot: u16) {
        if let Some(&(_, at)) = self.open.last() {
            let curve = WalkedEntity::SketchCurve {
                sketch,
                handle: handle.to_owned(),
                slot,
            };
            self.sketch_references.insert(at, curve);
        }
    }

    /// The one sketch curve that the references in `span` name.
    pub(crate) fn sketch_curve_in(&self, span: &std::ops::Range<usize>) -> Option<WalkedEntity> {
        let objects = self.trace.iter().rev();
        let objects = objects.take_while(|object| object.at >= span.start);
        let objects = objects.filter(|object| object.at < span.end);
        let named = objects.filter_map(|object| self.sketch_references.get(&object.at));
        crate::sole::sole(named).cloned()
    }

    /// Keep what the reference `pointer` at `reference_at` names, for the sketch record whose
    /// `sgExtEnt_c` is being read.
    pub(crate) fn note_projection(&mut self, reference_at: usize, pointer: &Ptr) {
        let Some(&(_, at)) = self.open.last() else {
            return;
        };
        let reference = self
            .pointed_at(reference_at, pointer)
            .and_then(|at| self.trace.iter().rev().find(|object| object.at == at));
        let axis = reference.is_some_and(|object| &*object.class == "moTempAxisRef_w");
        let foreign = reference.and_then(|reference| self.foreign(reference));
        let foreign = foreign.map(Box::new);
        let span = reference.and_then(|reference| {
            let end = *self.ends.get(&reference.at)?;
            Some(reference.at..end)
        });
        let held = span.clone().and_then(|span| self.held_copy(span));
        let place = span.and_then(|span| self.silhouette_place(&span));
        let entity = reference
            .filter(|_| foreign.is_none())
            .map(|object| object.body)
            .and_then(|at| {
                let curve = || self.sketch_references.get(&at).cloned();
                self.component(at).or_else(curve)
            });
        let blocks = reference.and_then(|reference| {
            let entity = *self.block_references.get(&reference.body)?;
            let placed = self
                .block_entities
                .iter()
                .filter(|(_, host)| *host == entity);
            Some(placed.map(|(instance, _)| *instance).collect())
        });
        self.projections.push(WalkedProjection {
            at,
            axis,
            entity,
            foreign,
            held,
            place,
            blocks,
        });
    }

    /// Keep that the block instance of the feature `instance` places the entity `entity` of its
    /// host sketch.
    pub(crate) fn note_block_entity(&mut self, instance: u32, entity: u32) {
        self.block_entities.push((instance, entity));
    }

    /// Keep the identifier that stands here, where the handle `handle`, read at `handle_at`, of
    /// the sketch entity component being read names an entity of a block instance.
    pub(crate) fn note_block_reference(&mut self, handle_at: usize, handle: &Ptr) {
        let named = self.pointed_at(handle_at, handle).and_then(|at| {
            let object = self.trace.iter().rev().find(|object| object.at == at)?;
            let instance = object.body.checked_add(size_of::<u16>())?;
            i32::try_from(self.pu32(instance).ok()?).ok()?;
            self.pu32(self.p).ok()
        });
        if let (Some(entity), Some(&(_, at))) = (named, self.open.last()) {
            self.block_references.insert(at, entity);
        }
    }

    /// Keep that the place of a silhouette on its face starts at `at`.
    pub(crate) fn note_silhouette(&mut self, at: usize, end: Option<u32>) {
        self.silhouettes.push((at, end));
    }

    fn silhouette_place(&self, span: &std::ops::Range<usize>) -> Option<SilhouettePlace> {
        let mut noted = self.silhouettes.iter().rev();
        let &(at, end) = noted.find(|(at, _)| span.contains(at))?;
        let first = at.checked_add(size_of::<u32>())?;
        let second = first.checked_add(size_of::<f64>())?;
        Some(SilhouettePlace {
            parameters: [self.pf64(first).ok()?, self.pf64(second).ok()?],
            end,
        })
    }

    /// Keep that the values of a temporary axis start here.
    pub(crate) fn note_axis(&mut self) {
        self.axes.push(self.p);
    }

    /// The entity of another document that `reference` names through a context component.
    fn foreign(&self, reference: &Trace) -> Option<ForeignVertex> {
        let span = reference.at..*self.ends.get(&reference.at)?;
        let place = |own| {
            let mut contexts = self.contexts.iter();
            contexts
                .find(|context| span.contains(&context.at) && context.own == own)
                .map(|context| context.path.clone())
        };
        let own = place(true);
        let target = place(false).or_else(|| {
            // A component that names a configuration alone is the assembly itself.
            let mut units = self.unit_contexts.iter();
            let (_, configuration) = units.find(|(at, _)| span.contains(at))?;
            Some(Arc::new(ComponentPath {
                assembly: own.as_deref()?.assembly.clone(),
                instances: Vec::new(),
                configuration: configuration.clone(),
            }))
        });
        let target = Some(target?);
        let component = self.trace.iter().rev();
        let component = component
            .take_while(|object| object.at >= reference.at)
            .find(|object| object.at == reference.body)?;
        let lists = match self.sketch_references.get(&component.at) {
            Some(WalkedEntity::SketchCurve { sketch, slot, .. }) => {
                vec![vec![*sketch, u32::from(*slot)]]
            }
            Some(WalkedEntity::SketchPoint { sketch, slot, .. }) => {
                let slot = slot.map(u32::from);
                vec![std::iter::once(*sketch).chain(slot).collect()]
            }
            _ => self.lists_in(span.clone()).unwrap_or_default(),
        };
        Some(ForeignVertex {
            class: component.class.to_string(),
            lists,
            place: ForeignEntity { target, own },
        })
    }

    /// The copy of the geometry of an entity that the reference in `span` keeps.
    fn held_copy(&self, span: std::ops::Range<usize>) -> Option<HeldCopy> {
        let triple = |at: usize| {
            let second = at.checked_add(size_of::<f64>())?;
            let third = second.checked_add(size_of::<f64>())?;
            let value = |at| self.pf64(at).ok().filter(|value| value.is_finite());
            Some([value(at)?, value(second)?, value(third)?])
        };
        if let Some(at) = self.axes.iter().rev().find(|at| span.contains(at)) {
            // One f64 stands before the point.
            let point = at.checked_add(size_of::<f64>())?;
            let direction = point.checked_add(size_of::<[f64; 3]>())?;
            return Some(HeldCopy::Axis {
                point: triple(point)?,
                direction: triple(direction)?,
            });
        }
        let first = self
            .trace
            .iter()
            .rposition(|object| object.at == span.start)?;
        let mut objects = self.trace.get(first..)?.iter();
        let copy = objects.find(|object| object.class.ends_with(COPY_SUFFIX))?;
        let position = |object: &Trace| triple(object.body);
        let mut points = objects
            .filter(|object| &*object.class == POINT_COPY_CLASS)
            .map(position);
        let mut point = || points.next().flatten();
        match &*copy.class {
            POINT_COPY_CLASS => position(copy).map(HeldCopy::Point),
            "moLineBackedUpData_c" => Some(HeldCopy::Line([point()?, point()?])),
            "moArcBackedUpData_c" => Some(HeldCopy::Arc {
                ends: [point()?, point()?],
                center: point()?,
            }),
            _ => None,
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
            let line = WalkedLine {
                at,
                sketch,
                slot,
                held,
            };
            self.lines.push(line);
            self.note_member_line(line);
        } else {
            // The place of a trim names the line of its segment and holds a point of it.
            self.note_member_point(at);
        }
    }

    /// Keep that the weldment object of `class` at `at` was read. Its references follow it.
    fn note_member_part(&mut self, class: &str, at: usize) {
        let part = match class {
            SEGMENT_CLASS => MemberPart::Segment(None),
            ORIENTATION_CLASS => MemberPart::Alignment(Vec::new()),
            TRIM_POINT_CLASS => MemberPart::Trim(None),
            _ => return,
        };
        self.member_parts.push((at, part));
        self.member_next = Some(self.p);
    }

    /// Add `line`, whose reference stands where the values of the last weldment object end, to
    /// this object.
    fn note_member_line(&mut self, line: WalkedLine) {
        let reference = self.open.iter().rev().nth(1).map(|(_, at)| *at);
        if reference.is_none() || reference != self.member_next {
            return;
        }
        let Some(values) = self.held_values(self.p) else {
            return;
        };
        self.member_next = None;
        let Some(after) = values.checked_add(const { LINE_VALUES + 1 }) else {
            return;
        };
        let word = |index: usize| {
            let offset = index.checked_mul(size_of::<u32>())?;
            self.pu32(after.checked_add(offset)?).ok()
        };
        let words = || Some([word(0)?, word(1)?, word(2)?]);
        let words = words();
        match self.member_parts.last_mut() {
            Some((_, MemberPart::Alignment(lines))) => {
                lines.push(line);
                self.member_next = Some(after);
            }
            Some((_, MemberPart::Segment(segment))) => *segment = words.map(|words| (line, words)),
            Some((_, MemberPart::Trim(Some((_, _, by))))) => *by = Some(line),
            _ => {}
        }
    }

    /// Set the point that the reference being read holds, where it stands right after the object of
    /// a trim.
    fn note_member_point(&mut self, at: usize) {
        if self.member_next != Some(at) {
            return;
        }
        self.member_next = None;
        let values = self.held_point_at(self.p);
        let value = |index: usize| {
            let offset = index.checked_mul(size_of::<f64>())?;
            let value = self.pf64(values?.checked_add(offset)?).ok()?;
            value.is_finite().then_some(value)
        };
        let point = || Some(([value(0)?, value(1)?, value(2)?], value(3)?, None));
        let point = point();
        if let Some((_, MemberPart::Trim(trim))) = self.member_parts.last_mut() {
            *trim = point;
            // The f64 and a u32 stand before the reference to the line.
            self.member_next =
                values.and_then(|values| values.checked_add(const { 4 * size_of::<f64>() + 4 }));
        }
    }

    /// Where the point starts that a reference holds after the handle block of its component.
    fn held_point_at(&self, from: usize) -> Option<usize> {
        use crate::layout::{held_point, held_point_old};

        let reach = from.checked_add(HELD_LINE_REACH)?;
        let zeros = |run: usize, start: usize, end: usize| {
            run.checked_add(start)
                .zip(end.checked_sub(start))
                .is_some_and(|(at, len)| self.zeros(at, len))
        };
        if let Some(run) = self.find(&held_point::RUN_VALUE, from, reach) {
            let holds = zeros(run, held_point::ZERO, held_point::VERSION)
                && zeros(run, held_point::ZEROS, held_point::MINUS_ONE)
                && run
                    .checked_add(held_point::MINUS_ONE)
                    .is_some_and(|at| self.eq(at, &held_point::MINUS_ONE_VALUE));
            return holds.then(|| run.checked_add(held_point::POINT)).flatten();
        }
        let run = self.find(&held_point_old::RUN_VALUE, from, reach)?;
        let holds = zeros(run, held_point_old::ZERO, held_point_old::VERSION)
            && zeros(run, held_point_old::ZEROS, held_point_old::POINT);
        holds
            .then(|| run.checked_add(held_point_old::POINT))
            .flatten()
    }

    fn held_line(&self, from: usize) -> Option<AxisTail> {
        AxisTail::at(self.b, self.held_values(from)?)
    }

    /// Where the values start that a reference holds after the handle block of its component.
    fn held_values(&self, from: usize) -> Option<usize> {
        use crate::layout::{held_line, held_line_old, held_line_short};

        let reach = from.checked_add(HELD_LINE_REACH)?;
        let zeros = |run: usize, start: usize, end: usize| {
            run.checked_add(start)
                .zip(end.checked_sub(start))
                .is_some_and(|(at, len)| self.zeros(at, len))
        };
        let line = if let Some(run) = self.find(&HANDLE_RUN, from, reach) {
            if !zeros(run, held_line::ZERO, held_line::VERSION) {
                return None;
            }
            if zeros(run, held_line_short::ZEROS, held_line_short::LINE) {
                run.checked_add(held_line_short::LINE)?
            } else if zeros(run, held_line::ZEROS, held_line::MINUS_ONE)
                && self.eq(
                    run.checked_add(held_line::MINUS_ONE)?,
                    &held_line::MINUS_ONE_VALUE,
                )
                && zeros(run, held_line::TAIL_ZEROS, held_line::LINE)
            {
                run.checked_add(held_line::LINE)?
            } else {
                return None;
            }
        } else {
            let run = self.find(&held_line_old::RUN_VALUE, from, reach)?;
            if !zeros(run, held_line_old::ZERO, held_line_old::VERSION)
                || !zeros(run, held_line_old::ZEROS, held_line_old::LINE)
            {
                return None;
            }
            run.checked_add(held_line_old::LINE)?
        };
        self.check_depth_stop().ok()?;
        Some(line)
    }

    pub(crate) fn entities_from(&self, start: usize) -> Vec<Option<WalkedEntity>> {
        self.entities_in(start..usize::MAX)
    }

    /// What each component that the objects read in `span` hold names, in stream order.
    pub(crate) fn entities_in(&self, span: std::ops::Range<usize>) -> Vec<Option<WalkedEntity>> {
        let first = self
            .entity_reads
            .partition_point(|(end, _)| *end <= span.start);
        self.entity_reads[first..]
            .iter()
            .take_while(|(end, _)| *end <= span.end)
            .map(|(_, entity)| entity.clone())
            .collect()
    }

    pub(crate) fn entity_from(&self, start: usize) -> Option<WalkedEntity> {
        self.entity_in(start..usize::MAX)
    }

    /// Keep the reference of a point, whose component stands in `named`.
    pub(crate) fn note_point_reference(
        &mut self,
        named: std::ops::Range<usize>,
        place: PointPlace,
    ) {
        let entity = self.entity_in(named);
        self.point_references.push(WalkedPoint {
            end: self.p,
            place,
            entity,
        });
    }

    pub(crate) fn entity_in(&self, span: std::ops::Range<usize>) -> Option<WalkedEntity> {
        let [first, last] = [span.start, span.end]
            .map(|at| self.entity_reads.partition_point(|(end, _)| *end <= at));
        match self.entity_reads.get(first..last)? {
            [(_, entity)] => entity.clone(),
            _ => None,
        }
    }

    /// Keeps the edge that the bytes of `span` name for the edge flange that is being read. The
    /// flange is the innermost named object.
    pub(crate) fn note_flange_edge(&mut self, span: std::ops::Range<usize>) {
        let named = self.open.iter().rev().filter_map(|(class, at)| {
            let name = self.names.get(at)?;
            Some((&**class, name))
        });
        // A bend child is written inside its flange and can hold the edge record.
        let mut owners = named.skip_while(|(class, _)| *class == crate::sheet_classes::BEND_CLASS);
        let owner = owners
            .next()
            .filter(|(class, _)| *class == crate::sheet_classes::EDGE_FLANGE_CLASS)
            .map(|(_, name)| name.clone());
        if let Some(flange) = owner {
            let edge = self.entity_in(span);
            self.flange_edges.push((flange, edge));
        }
    }

    /// The edge that the element of a hem edge chain names to which `pointer`, read at `at`,
    /// points.
    pub(crate) fn hem_edge(&self, at: usize, pointer: &Ptr) -> Option<WalkedEntity> {
        if pointer.class() != Some(crate::sheet_classes::HEM_EDGE_CLASS) {
            return None;
        }
        let start = self.pointed_at(at, pointer)?;
        let end = self.ends.get(&start).copied()?;
        self.entity_in(start..end).filter(WalkedEntity::is_edge)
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
            Ptr::Ref { index, .. } => match self.positions.get(index) {
                Some(at) => self.strings.get(at).cloned(),
                None => self.earlier_strings.get(index).cloned(),
            },
            _ => None,
        }
    }

    /// Take `strings` as what the objects of the earlier stream hold.
    pub(crate) fn carry_strings(&mut self, strings: &std::collections::BTreeMap<u32, String>) {
        self.earlier_strings = Arc::new(strings.clone());
    }

    /// The strings that the objects of the stream hold, by map index.
    pub(crate) fn strings_by_index(&self) -> std::collections::BTreeMap<u32, String> {
        let positions = self.positions.iter();
        positions
            .filter_map(|(index, at)| Some((*index, self.strings.get(at)?.clone())))
            .collect()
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

    /// Keep that the object being read names `configuration` of its document and no component.
    pub(crate) fn note_unit_context(&mut self, configuration: &str) {
        if let Some(&(_, at)) = self.open.last() {
            let named = !configuration.trim().is_empty();
            let configuration = named.then(|| configuration.to_owned());
            self.unit_contexts.push((at, configuration));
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

    /// The lists of the hops read in `span` that name a face and have a list, in stream order.
    pub(crate) fn faces_in(&self, span: std::ops::Range<usize>) -> Vec<Vec<u32>> {
        self.face_hops(span)
            .filter_map(WalkedFaceHop::list)
            .collect()
    }

    /// The hops read in `span` that name a face and have no list, in stream order.
    pub(crate) fn unlisted_faces_in(&self, span: std::ops::Range<usize>) -> Vec<WalkedFaceHop> {
        let hops = self.face_hops(span).filter(|hop| hop.list().is_none());
        hops.cloned().collect()
    }

    fn face_hops(&self, span: std::ops::Range<usize>) -> impl Iterator<Item = &WalkedFaceHop> {
        let [first, last] =
            [span.start, span.end].map(|at| self.hop_reads.partition_point(|(end, _)| *end <= at));
        let hops = self.hop_reads.get(first..last).unwrap_or_default().iter();
        hops.map(|(_, hop)| &**hop).filter(|hop| !hop.names_edge())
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

    /// Keep the faces of the loop reference at `marker`, where every one of its `entries` was read
    /// since the identity hop `from`.
    pub(crate) fn note_loop_ref(&mut self, marker: usize, entries: u32, from: usize) {
        let hops = self.hop_reads.get(from..).unwrap_or_default();
        if hops.len() > 1 && usize::try_from(entries).ok() == Some(hops.len()) {
            let hops = hops.iter().map(|(_, hop)| (**hop).clone()).collect();
            self.loop_refs.push((marker, hops));
        }
    }

    pub(crate) fn edge_ref_in(&self, span: std::ops::Range<usize>) -> Option<Vec<Vec<u32>>> {
        only_in(&self.edge_refs, &span).cloned()
    }

    /// The lists of the two faces that bound the one edge that the bytes `span` refer to.
    pub(crate) fn edge_faces_in(&self, span: std::ops::Range<usize>) -> Option<[Vec<u32>; 2]> {
        if let Some([first, second, ..]) = only_in(&self.edge_refs, &span).map(Vec::as_slice) {
            return Some([first.clone(), second.clone()]);
        }
        let [first, second, ..] = only_in(&self.edge_sides, &span)?.as_slice() else {
            return None;
        };
        Some([first.list()?, second.list()?])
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
        let contours = &self.region_contours;
        if let Ok(held) = contours.binary_search_by_key(&target_at, |contour| contour.at) {
            let curves = contours[held].curves.clone();
            let at = self
                .p
                .checked_sub(size_of::<u16>())
                .ok_or(Stop::End(self.p))?;
            self.region_contours.push(WalkedContour { at, curves });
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
        let pointer = self
            .p
            .checked_sub(size_of::<u16>())
            .ok_or(Stop::End(self.p))?;
        let [first, last] =
            [span.start, span.end].map(|at| self.hop_reads.partition_point(|(end, _)| *end <= at));
        let count = last
            .checked_sub(first)
            .ok_or_else(|| bad("reference span underflows"))?;
        self.ctx
            .charge_entities(
                cadmpeg_core::decode::u64_from_index(count),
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
            && at
                .checked_add(stream_end_trailer::MARKER)
                .is_some_and(|marker_at| self.eq(marker_at, &stream_end_trailer::MARKER_VALUE))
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

    pub(crate) fn zeros(&self, at: usize, n: usize) -> bool {
        n == 0 || crate::word::zeros_at(self.b, at, n)
    }

    /// The length of the run of zero bytes at `at`, at most `most`. The end of the stream ends the
    /// run.
    pub(crate) fn zero_run(&self, at: usize, most: usize) -> usize {
        let rest = self.b.get(at..).unwrap_or_default();
        rest.iter()
            .take(most)
            .take_while(|&&byte| byte == 0)
            .count()
    }

    /// Where a string stands behind at most `most` zero bytes at `at`.
    pub(crate) fn string_after_zeros(&self, at: usize, most: usize) -> Option<usize> {
        let string = at.checked_add(self.zero_run(at, most))?;
        self.eq(string, &STRING_MARKER).then_some(string)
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
        self.known.get(&self.class_tag_at(at)?)
    }

    /// The map index that the class tag at `at` names.
    pub(crate) fn class_tag_at(&self, at: usize) -> Option<u32> {
        self.check_depth_stop().ok()?;
        word::class_tag_at(self.b, at).map(|(index, _)| index)
    }

    /// The map index that the back-reference at `at` names: a non-zero u16
    /// with bit 15 clear, or u16 `0x7fff` and a u32 with bit 31 clear.
    pub(crate) fn back_ref_at(&self, at: usize) -> Option<u32> {
        self.check_depth_stop().ok()?;
        word::back_ref_at(self.b, at).map(|(index, _)| index)
    }

    /// The class of the earlier object that the back-reference at `at` names.
    pub(crate) fn back_ref_class(&self, at: usize) -> Option<&str> {
        self.objs.get(&self.back_ref_at(at)?).map(|class| &**class)
    }

    /// Where the class tag or back-reference at `at` ends.
    pub(crate) fn tag_end(&self, at: usize) -> usize {
        word::tag_end(self.b, at)
    }

    /// Where the body of the object that opens at `at` starts: after its
    /// class declaration or its class tag.
    pub(crate) fn body_at(&self, at: usize) -> Res<usize> {
        if self.eq(at, &[0xff; 2]) {
            return declaration_at(self.b, at)
                .and_then(|found| found.body())
                .ok_or_else(|| {
                    if at
                        .checked_add(DECLARATION_HEAD)
                        .is_none_or(|end| end > self.b.len())
                    {
                        Stop::End(at)
                    } else {
                        bad(format!("class declaration at +{at}"))
                    }
                });
        }
        Ok(self.tag_end(at))
    }

    pub(crate) fn retained_utf16(&self, range: Range<usize>, label: &'static str) -> Res<String> {
        self.check_depth_stop()?;
        let end = range.end;
        let value = self
            .ctx
            .utf16le_kept(self.b.get(range).ok_or(Stop::End(end))?);
        self.ctx
            .retain_bytes(u64_from_index(value.len()), label)
            .map_err(stopped)?;
        Ok(value)
    }

    /// The little-endian f64 at `at`.
    pub(crate) fn pf64(&self, at: usize) -> Res<f64> {
        self.check_depth_stop()?;
        View::f64_le_at(self.b, at).ok_or(Stop::End(at))
    }

    pub(crate) fn find(&self, pattern: &[u8], start: usize, end: usize) -> Option<usize> {
        let end = end.min(self.b.len());
        let available = end.checked_sub(start)?;
        if pattern.len() > available {
            return None;
        }
        if pattern.is_empty() {
            return Some(start);
        }
        self.b[start..end]
            .windows(pattern.len())
            .position(|window| window == pattern)
            .and_then(|index| start.checked_add(index))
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

    #[test]
    fn attempt_restores_checkpoints_last_tag_and_end_direction() {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let bytes = [0x01, 0x80, 0x00, 0x00];
        let known = std::collections::HashMap::from([(1_u32, std::sync::Arc::from("moAlpha_c"))]);
        let mut r = super::Reader::new(&ctx, &bytes, 0, known, 2, None);
        let res = r.attempt(|r| {
            r.mark();
            r.end_direction = Some([1.0, 0.0, 0.0]);
            r.sketch_references.insert(
                0,
                super::WalkedEntity::SketchCurve {
                    sketch: 1,
                    handle: "moLine".to_owned(),
                    slot: 2,
                },
            );
            drop(r.ptr(None));
            Err::<(), _>(super::bad("rollback"))
        });
        assert!(matches!(res.unwrap(), Err(super::Stop::Bad(_))));
        assert!(r.checkpoints.is_empty());
        assert!(r.sketch_references.is_empty());
        assert_eq!(r.last_tag, None);
        assert_eq!(r.end_direction, None);
    }

    #[test]
    fn unlisted_surf_id_rep2_is_read_as_an_identity() {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let bytes = [0u8; 4];
        let mut r = super::Reader::new(&ctx, &bytes, 0, std::collections::HashMap::new(), 2, None);
        let hop = super::WalkedFaceHop {
            class: "moIndirectSurfIdRep2_c".into(),
            fid: 11,
            ts: 0,
            own: Vec::new(),
            wraps: None,
        };
        r.hop_reads.push((2, std::sync::Arc::new(hop.clone())));
        assert_eq!(
            r.entity("moCompFace_c", 0, &super::V::None),
            Some(super::WalkedEntity::Identity(Box::new(hop)))
        );
    }
}
