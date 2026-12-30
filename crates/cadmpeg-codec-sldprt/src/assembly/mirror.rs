// SPDX-License-Identifier: Apache-2.0
//! Component mirrors of an assembly (`docs/formats/sldprt.md` §11.7).
//!
//! `KeyWords` lists each mirror feature. The configuration's
//! `ResolvedFeatures` stream holds its plane, orientation code, and seed
//! stamps, and the `Config-N` stream holds the component that the feature
//! made. A record is read through the class declarations of its objects, so
//! only the first record that declares them is read. A mirror whose seed or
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

use crate::framed_string::text_range;
use crate::layout::component_mirror_plane as stored_plane;
use crate::sole::sole;
use crate::stored::millimetres;

pub(super) const KEYWORD_TYPE: &str = "MirrorComponent";

const FEATURE_CLASS: &str = "moMirrorCompFeat_c";
const PLANE_CLASS: &str = "moPlaneRef_w";
const DATA_CLASS: &str = "moMirrorCompFeatData_c";
const WORD_ARRAY_CLASS: &str = "su_CDWordArray";
const PATTERN_COMPONENT_CLASS: &str = "moReferencePattern_c";
const PATTERN_ITEM_CLASS: &str = "moLPatternItemId_c";
const EPS_PLANE_FRAME: f64 = 1e-9;
const EPS_PLANE_OFFSET_METRES: f64 = 1e-9;
const EPS_RESULT_ROTATION: f64 = 1e-9;
const EPS_RESULT_TRANSLATION: f64 = 1e-6;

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
    if !near(dot(normal, normal), 1.0, EPS_PLANE_FRAME) {
        return None;
    }
    let flag = *bytes.get(at.checked_add(stored_plane::FLAG)?)?;
    let frame = at.checked_add(stored_plane::ROTATION)?;
    let (columns, translation, scale) = match flag {
        0 => (
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            View::f64s_le_at::<3>(bytes, frame)?,
            frame.checked_add(24)?,
        ),
        1 => {
            let rows = [
                View::f64s_le_at::<3>(bytes, frame)?,
                View::f64s_le_at::<3>(bytes, frame.checked_add(24)?)?,
                View::f64s_le_at::<3>(bytes, frame.checked_add(48)?)?,
            ];
            let column = |index: usize| [rows[0][index], rows[1][index], rows[2][index]];
            (
                [column(0), column(1), column(2)],
                View::f64s_le_at::<3>(bytes, at.checked_add(stored_plane::TRANSLATION)?)?,
                at.checked_add(stored_plane::SCALE)?,
            )
        }
        _ => return None,
    };
    if View::f64_le_at(bytes, scale)?.to_bits() != 1.0_f64.to_bits() {
        return None;
    }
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

fn record(bytes: &[u8]) -> Option<Record> {
    let (_, feature_class) = declaration(bytes, FEATURE_CLASS, 0)?;
    let (_, feature, header) = named_object(bytes, feature_class)?;
    let (data, data_class) = declaration(bytes, DATA_CLASS, header)?;
    let plane = declaration(bytes, PLANE_CLASS, header)
        .filter(|(start, _)| *start < data)
        .and_then(|(_, end)| only_plane(bytes.get(end..data)?));
    let code = View::u32_le_at(bytes, data_class.checked_add(2)?)?;
    let (_, words) = declaration(bytes, WORD_ARRAY_CLASS, data_class)?;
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

fn pattern_component(bytes: &[u8]) -> Option<(u32, u32)> {
    let (_, class) = declaration(bytes, PATTERN_COMPONENT_CLASS, 0)?;
    let (name, component, header) = named_object(bytes, class)?;
    let (item, _) = declaration(bytes, PATTERN_ITEM_CLASS, header)?;
    let link = item.checked_sub(12)?;
    let link_end = link.checked_add(8)?;
    if bytes.get(link..link_end)? != [0xff; 8] {
        return None;
    }
    let feature = View::u32_le_at(bytes, link_end)?;
    let mut instance = crate::framed_string::encode_units(&name)?;
    let at = instance.len();
    instance.extend_from_slice(&feature.to_le_bytes());
    let window_len = instance.len().checked_add(2)?;
    let after_gap = at.checked_add(2)?;
    let named = bytes
        .get(header..link)?
        .windows(window_len)
        .any(|window| window[..at] == instance[..at] && window[after_gap..] == instance[at..]);
    named.then_some((feature, component))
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
    mirrored_placement(plane, Some(orientation), seed, result).is_some_and(|placement| {
        result.agrees_with(placement, EPS_RESULT_TRANSLATION, EPS_RESULT_ROTATION)
    })
}

fn operands(
    listed: &ListedMirror,
    record: Option<&Record>,
    made: Option<(u32, u32)>,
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
        .filter(|(feature, _)| *feature == listed.id)
        .and_then(|(_, component)| {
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
    let record = streams.resolved_features.and_then(record);
    let made = streams.configuration.and_then(pattern_component);
    listed
        .iter()
        .filter_map(|mirror| {
            let id = FeatureId::mint(format!("sldprt:assembly:mirror#{}", mirror.id)).ok()?;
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
