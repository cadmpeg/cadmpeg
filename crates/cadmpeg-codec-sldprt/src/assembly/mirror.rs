// SPDX-License-Identifier: Apache-2.0
//! Component mirrors of an assembly (`docs/formats/sldprt.md` §11.7).
//!
//! `KeyWords` lists each mirror feature. The configuration's
//! `ResolvedFeatures` stream holds its plane, orientation code, and seed
//! stamps, and the `Config-N` stream holds the component that the feature
//! made. The first record declares the classes of its objects. A later record
//! writes class tags, and is found by its feature identifier. A mirror whose seed or
//! result does not join is a native operation. A joined mirror whose plane,
//! orientation code, or placements do not read is unresolved.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::construction::{Construction, PlaneValue};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::assembly::{
    mirrored_placement, MirrorComponents, MirrorOrientation, MirrorResult, MirrorReversal,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{Anchor, Picked, Selection};
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::transform::Transform;

use crate::carchive::rules::frame::stored_frame;
use crate::layout::component_mirror_plane as stored_plane;
use crate::sole::sole;
use crate::stored::millimetres;
use crate::word::is_class_token;
use cadmpeg_core::mfc_string::text_range;

pub(super) const KEYWORD_TYPE: &str = "MirrorComponent";

const FEATURE_CLASS: &str = "moMirrorCompFeat_c";
const PLANE_CLASS: &str = "moPlaneRef_w";
const DATA_CLASS: &str = "moMirrorCompFeatData_c";
const WORD_ARRAY_CLASS: &str = "su_CDWordArray";
const PATTERN_COMPONENT_CLASS: &str = "moReferencePattern_c";
const PATTERN_ITEM_CLASS: &str = "moLPatternItemId_c";
// The flag, the rotation and the translation of the record are a stored frame.
const _: () = assert!(
    stored_plane::ROTATION == stored_plane::FLAG + 1
        && stored_plane::TRANSLATION == stored_plane::ROTATION + 9 * size_of::<f64>()
);

/// The bytes that a plane frame with its rotation holds more than one without.
const PLANE_TURN: usize = 9 * size_of::<f64>();

const EPS_PLANE_FRAME: f64 = 1e-9;
const EPS_PLANE_OFFSET_METRES: f64 = 1e-9;

#[derive(Debug, Clone)]
pub(super) struct RootInstance {
    pub(super) component: Option<u32>,
    pub(super) stamp: Option<u32>,
    pub(super) occurrence: OccurrenceId,
    pub(super) model: String,
    pub(super) transform: Transform,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ListedMirror {
    pub(super) id: u32,
    pub(super) name: String,
    pub(super) suppressed: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct Record {
    feature: u32,
    plane: Option<PlaneValue>,
    code: u32,
    seed_stamps: Vec<u32>,
}

enum Untyped {
    Unjoined(&'static str),
    Unread(&'static str),
}

#[derive(Debug)]
pub(super) struct ProjectedMirror {
    pub(super) feature: Feature,
    pub(super) untyped: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Streams<'a> {
    pub(super) resolved_features: Option<&'a [u8]>,
    pub(super) configuration: Option<&'a [u8]>,
}

fn declaration(bytes: &[u8], class: &str, from: usize) -> Option<(usize, usize)> {
    crate::declaration::declarations(bytes.get(from..)?)
        .find(|declaration| declaration.name == class)
        .and_then(|declaration| {
            Some((
                from.checked_add(declaration.offset)?,
                from.checked_add(declaration.body()?)?,
            ))
        })
}

/// The name units and object identifier of the named object whose class
/// declaration ends at `at`: a name tag, the name, a zero u32, a flag u32,
/// and the identifier. The third value is the end of the identifier.
fn named_object(bytes: &[u8], at: usize) -> Option<(Vec<u16>, u32, usize)> {
    let text = text_range(bytes, at.checked_add(2)?)?;
    let after = text.end;
    let raw = bytes.get(text)?;
    let chunks = raw.chunks_exact(2);
    if !chunks.remainder().is_empty() {
        return None;
    }
    let mut view = View::over_retained(raw);
    let units: Vec<u16> = (0..chunks.len())
        .map(|_| view.u16_le())
        .collect::<Option<_>>()?;
    if char::decode_utf16(units.iter().copied()).any(|unit| unit.is_err()) {
        return None;
    }
    if View::u32_le_at(bytes, after)? != 0 {
        return None;
    }
    let id = View::u32_le_at(bytes, after.checked_add(8)?)?;
    Some((units, id, after.checked_add(12)?))
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn near(a: f64, b: f64, tolerance: f64) -> bool {
    (a - b).abs() <= tolerance
}

/// The mirror plane that starts at `at`: a point and a normal in metres, a
/// flag, the frame (twelve f64 with the flag set, else a translation), and
/// the scale 1. The third frame column is the normal or its opposite, and the
/// frame origin lies on the plane.
fn plane_at(bytes: &[u8], at: usize) -> Option<PlaneValue> {
    let point = View::f64s_le_at::<3>(bytes, at.checked_add(stored_plane::POINT)?)?;
    let normal = View::f64s_le_at::<3>(bytes, at.checked_add(stored_plane::NORMAL)?)?;
    crate::axis_tail::unit_direction_within(normal, EPS_PLANE_FRAME)?;
    let frame = stored_frame(bytes, at.checked_add(stored_plane::FLAG)?)?;
    let columns = frame.rotation.map_or(
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        |[a, b, c, d, e, f, g, h, i]| [[a, d, g], [b, e, h], [c, f, i]],
    );
    let translation = frame.translation;
    let orthonormal =
        Transform::from_columns(columns.map(Vector3::from))?.rigid_deviation() <= EPS_PLANE_FRAME;
    let offset = [0, 1, 2].map(|i| point[i] - translation[i]);
    if !orthonormal
        || !near(dot(columns[2], normal).abs(), 1.0, EPS_PLANE_FRAME)
        || !near(dot(offset, normal), 0.0, EPS_PLANE_OFFSET_METRES)
    {
        return None;
    }
    let unit = |v: [f64; 3]| UnitVector3::normalized(Vector3::new(v[0], v[1], v[2]));
    Some(PlaneValue {
        origin: millimetres(point)?,
        normal: unit(normal)?,
        x_axis: unit(columns[0])?,
    })
}

fn only_plane(bytes: &[u8]) -> Option<PlaneValue> {
    sole((0..bytes.len()).filter_map(|at| plane_at(bytes, at)))
}

fn class_tag_at(bytes: &[u8], at: usize) -> bool {
    View::u16_le_at(bytes, at).is_some_and(is_class_token)
}

/// Where the objects of the declared record stand, which a tagged record
/// repeats with a class tag of two bytes in place of each declaration.
struct Spacing {
    /// From the identifier of the feature object to the data object, without
    /// the declaration of the plane reference.
    to_data: usize,
    /// From the body of the data object to its word array.
    to_words: usize,
}

/// The record of the feature object that ends at `header`, with its data
/// object body at `data` and its word array body at `words`.
fn record_at(
    bytes: &[u8],
    feature: u32,
    plane: Option<PlaneValue>,
    data: usize,
    words: usize,
) -> Option<Record> {
    let code = View::u32_le_at(bytes, data.checked_add(2)?)?;
    let count = usize::from(View::u16_le_at(bytes, words)?);
    let seed_stamps = (0..count)
        .map(|index| {
            let offset = words.checked_add(2)?.checked_add(index.checked_mul(4)?)?;
            View::u32_le_at(bytes, offset)
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Record {
        feature,
        plane,
        code,
        seed_stamps,
    })
}

/// The record that declares the classes, and the spacing of its objects.
fn declared_record(bytes: &[u8]) -> Option<(Record, Option<Spacing>)> {
    let (_, feature_class) = declaration(bytes, FEATURE_CLASS, 0)?;
    let (_, feature, header) = named_object(bytes, feature_class)?;
    let (data, data_class) = declaration(bytes, DATA_CLASS, header)?;
    let reference = declaration(bytes, PLANE_CLASS, header).filter(|(start, _)| *start < data);
    let plane = reference.and_then(|(_, end)| only_plane(bytes.get(end..data)?));
    let (words_start, words) = declaration(bytes, WORD_ARRAY_CLASS, data_class)?;
    let spacing = reference.and_then(|(start, end)| {
        let declared = end.checked_sub(start)?.checked_sub(2)?;
        Some(Spacing {
            to_data: data.checked_sub(header)?.checked_sub(declared)?,
            to_words: words_start.checked_sub(data_class)?,
        })
    });
    let record = record_at(bytes, feature, plane, data_class, words)?;
    Some((record, spacing))
}

/// The record of the mirror feature `feature`. The first record declares its
/// classes; a later one is found by its identifier.
fn record(bytes: &[u8], feature: u32) -> Option<Record> {
    let (declared, spacing) = declared_record(bytes)?;
    if declared.feature == feature {
        return Some(declared);
    }
    let spacing = spacing?;
    let header = sole((0..bytes.len()).filter_map(|at| {
        let object = at.checked_add(2).filter(|_| class_tag_at(bytes, at))?;
        let (_, id, header) = named_object(bytes, object)?;
        (id == feature).then_some(header)
    }))?;
    let straight = header.checked_add(spacing.to_data)?;
    let places = [
        Some(straight),
        straight.checked_add(PLANE_TURN),
        straight.checked_sub(PLANE_TURN),
    ];
    sole(places.into_iter().flatten().filter_map(|data| {
        let body = data.checked_add(2).filter(|_| class_tag_at(bytes, data))?;
        let words = body.checked_add(spacing.to_words)?;
        let words_body = words
            .checked_add(2)
            .filter(|_| class_tag_at(bytes, words))?;
        let plane = only_plane(bytes.get(header..data)?);
        record_at(bytes, feature, plane, body, words_body)
    }))
}

/// The identifier of the component that the feature `feature` made. Its object
/// ends with eight `ff` bytes, the feature identifier and the object of its
/// pattern item.
fn pattern_component(bytes: &[u8], feature: u32) -> Option<u32> {
    let mut link = [0xff; 12];
    link[8..].copy_from_slice(&feature.to_le_bytes());
    let items = declaration(bytes, PATTERN_ITEM_CLASS, 0).map(|(start, _)| start);
    let links = bytes.windows(link.len()).enumerate();
    let links = links.filter_map(|(at, window)| {
        let item = at.checked_add(window.len())?;
        (window == link && (Some(item) == items || class_tag_at(bytes, item))).then_some(at)
    });
    let declared = declaration(bytes, PATTERN_COMPONENT_CLASS, 0).map(|(_, body)| body);
    sole(links.filter_map(|end| {
        let tagged = (0..end)
            .rev()
            .filter(|at| class_tag_at(bytes, *at))
            .filter_map(|at| at.checked_add(2));
        tagged.chain(declared).find_map(|object| {
            let (name, component, header) = named_object(bytes, object)?;
            let mut instance = cadmpeg_core::mfc_string::encode_units(&name)?;
            let at = instance.len();
            instance.extend_from_slice(&feature.to_le_bytes());
            let window_len = instance.len().checked_add(2)?;
            let after_gap = at.checked_add(2)?;
            bytes
                .get(header..end)?
                .windows(window_len)
                .any(|window| {
                    window[..at] == instance[..at] && window[after_gap..] == instance[at..]
                })
                .then_some(component)
        })
    }))
}

fn reversal_of(code: u32) -> Option<MirrorReversal> {
    match code {
        0 => Some(MirrorReversal::Z),
        1 => Some(MirrorReversal::X),
        2 => Some(MirrorReversal::Y),
        3 => Some(MirrorReversal::All),
        _ => None,
    }
}

fn is_mirror_copy(
    plane: &PlaneValue,
    orientation: &MirrorOrientation,
    seed: Transform,
    result: Transform,
) -> bool {
    mirrored_placement(plane, Some(orientation), seed, result)
        .is_some_and(|placement| super::same_placement(result, placement))
}

fn operands(
    listed: &ListedMirror,
    record: Option<&Record>,
    made: Option<u32>,
    instances: &[RootInstance],
) -> Result<MirrorComponents, Untyped> {
    let record = record
        .filter(|record| record.feature == listed.id)
        .ok_or(Untyped::Unjoined("its feature record is not read"))?;
    let &[stamp] = record.seed_stamps.as_slice() else {
        return Err(Untyped::Unjoined(
            "it does not have exactly one seed component",
        ));
    };
    let seed = sole(instances.iter().filter(|item| item.stamp == Some(stamp))).ok_or(
        Untyped::Unjoined("its seed stamp does not name one placed component"),
    )?;
    let result = made
        .and_then(|component| {
            sole(
                instances
                    .iter()
                    .filter(|item| item.component == Some(component)),
            )
        })
        .filter(|result| result.occurrence != seed.occurrence)
        .ok_or(Untyped::Unjoined("the component it made is not identified"))?;
    let plane = record
        .plane
        .clone()
        .ok_or(Untyped::Unread("its mirror plane is not read"))?;
    let orientation = if result.model == seed.model {
        let reversed =
            reversal_of(record.code).ok_or(Untyped::Unread("its orientation code is not known"))?;
        let orientation = MirrorOrientation::SeedAxes {
            reversed,
            about: None,
        };
        if !is_mirror_copy(&plane, &orientation, seed.transform, result.transform) {
            return Err(Untyped::Unread(
                "the stored placements do not agree with its plane and orientation",
            ));
        }
        Some(orientation)
    } else {
        None
    };
    let picked = Picked::component(std::iter::once(seed.occurrence.clone()).collect());
    Ok(MirrorComponents {
        results: vec![MirrorResult {
            orientation,
            ..MirrorResult::new(result.occurrence.clone())
        }],
        ..MirrorComponents::new(
            Selection::one(Anchor::Current, picked),
            Construction::new(Vec::new(), Some(plane)),
        )
    })
}

pub(super) fn project(
    listed: &[ListedMirror],
    streams: Streams<'_>,
    instances: &[RootInstance],
) -> Vec<ProjectedMirror> {
    if listed.is_empty() {
        return Vec::new();
    }
    listed
        .iter()
        .filter_map(|mirror| {
            let id = FeatureId::mint(format!("sldprt:assembly:mirror#{}", mirror.id)).ok()?;
            let record = streams
                .resolved_features
                .and_then(|bytes| record(bytes, mirror.id));
            let made = streams
                .configuration
                .and_then(|bytes| pattern_component(bytes, mirror.id));
            let (operation, untyped) = match operands(mirror, record.as_ref(), made, instances) {
                Ok(operands) => (FeatureOperation::MirrorComponents(Box::new(operands)), None),
                Err(Untyped::Unjoined(why)) => (
                    FeatureOperation::Native {
                        kind: CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), KEYWORD_TYPE)?,
                        marker: None,
                        geometry: None,
                        native_options: NativeOptions::new(),
                        source_settings: NativeOptions::new(),
                    },
                    Some(why),
                ),
                Err(Untyped::Unread(why)) => (
                    FeatureOperation::unresolved(OperationFamily::MirrorComponents),
                    Some(why),
                ),
            };
            let unstated = matches!(
                &operation,
                FeatureOperation::MirrorComponents(mirror)
                    if mirror.results.iter().any(|result| result.orientation.is_some())
            )
            .then_some(Unstated::Members);
            Some(ProjectedMirror {
                feature: Feature {
                    unstated,
                    name: (!mirror.name.is_empty()).then(|| mirror.name.clone()),
                    suppressed: Some(Dimension::Literal(mirror.suppressed)),
                    ..Feature::new(id, FeatureDefinition::new(operation))
                },
                untyped,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
