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

use std::collections::BTreeMap;

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::construction::{Construction, PlaneValue};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::assembly::{
    MirrorComponents, MirrorOrientation, MirrorResult, MirrorReversal,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{
    Anchor, Members, OccurrencePath, PathStep, PickContext, PickTarget, Picked, Picks, Selection,
    StepRef,
};
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use super::METRES_TO_MILLIMETRES;
use crate::layout::component_mirror_plane as stored_plane;

/// The `KeyWords` feature type of a component mirror.
pub(super) const KEYWORD_TYPE: &str = "MirrorComponent";

const FEATURE_CLASS: &str = "moMirrorCompFeat_c";
const PLANE_CLASS: &str = "moPlaneRef_w";
const DATA_CLASS: &str = "moMirrorCompFeatData_c";
const WORD_ARRAY_CLASS: &str = "su_CDWordArray";
const PATTERN_COMPONENT_CLASS: &str = "moReferencePattern_c";
const PATTERN_ITEM_CLASS: &str = "moLPatternItemId_c";
/// The tag that opens a class declaration. A u16 class schema, the u16 name
/// length, and the name follow it.
const DECLARATION: [u8; 2] = [0xff, 0xff];
/// The opening of a Unicode `CString`.
const STRING_MARKER: [u8; 3] = [0xff, 0xfe, 0xff];
/// Largest admitted error of a stored unit vector or orthonormal frame.
const EPS_PLANE_FRAME: f64 = 1e-9;
/// Largest admitted distance in metres of the frame origin from the plane.
const EPS_PLANE_OFFSET_METRES: f64 = 1e-9;
/// Largest admitted error of a rotation entry of a derived result placement.
const EPS_RESULT_ROTATION: f64 = 1e-9;
/// Largest admitted part in millimetres of a result translation that the
/// plane and orientation cannot produce.
const EPS_RESULT_TRANSLATION: f64 = 1e-6;

/// A component instance that the root model places.
#[derive(Debug, Clone)]
pub(super) struct RootInstance {
    /// `swReference/@swID`.
    pub(super) component: Option<u32>,
    /// `swReference/@swTransformStamp`.
    pub(super) stamp: Option<u32>,
    pub(super) occurrence: OccurrenceId,
    /// `swReference/@swModelRef`.
    pub(super) model: String,
    pub(super) transform: Transform,
}

/// A mirror feature that `KeyWords` lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ListedMirror {
    pub(super) id: u32,
    pub(super) name: String,
    pub(super) suppressed: bool,
}

/// The mirror feature record of a `ResolvedFeatures` stream.
#[derive(Debug, Clone, PartialEq)]
struct Record {
    feature: u32,
    plane: Option<PlaneValue>,
    code: u16,
    seed_stamps: Vec<u32>,
}

/// Why a mirror has no operands.
enum Untyped {
    /// Its seed or its result does not join to a placed component.
    Unjoined(&'static str),
    /// Both join, and another operand does not read.
    Unread(&'static str),
}

/// A mirror feature, and why it has no operands, where it has none.
#[derive(Debug)]
pub(super) struct ProjectedMirror {
    pub(super) feature: Feature,
    pub(super) untyped: Option<&'static str>,
}

/// The streams of the active configuration, where the document holds one
/// reading of each.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Streams<'a> {
    pub(super) resolved_features: Option<&'a [u8]>,
    pub(super) configuration: Option<&'a [u8]>,
}

/// The offsets of the first declaration of `class` at or after `from`: its
/// start and the end of its name.
fn declaration(bytes: &[u8], class: &str, from: usize) -> Option<(usize, usize)> {
    let mut name = u16::try_from(class.len()).ok()?.to_le_bytes().to_vec();
    name.extend_from_slice(class.as_bytes());
    // The tag and the schema before the name length.
    let head = DECLARATION.len() + 2;
    bytes
        .get(from..)?
        .windows(head + name.len())
        .position(|window| window.starts_with(&DECLARATION) && window[head..] == name)
        .map(|at| (from + at, from + at + head + name.len()))
}

/// The encoded form of a `CString` shorter than 255 code units.
fn encoded_string(units: &[u16]) -> Option<Vec<u8>> {
    let count = u8::try_from(units.len())
        .ok()
        .filter(|count| *count < u8::MAX)?;
    let mut encoded = STRING_MARKER.to_vec();
    encoded.push(count);
    encoded.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
    Some(encoded)
}

/// The name units and object identifier of the named object whose class
/// declaration ends at `at`: a name tag, the name, a zero u32, a flag u32,
/// and the identifier. The third value is the end of the identifier.
fn named_object(bytes: &[u8], at: usize) -> Option<(Vec<u16>, u32, usize)> {
    let marker = at.checked_add(2)?;
    if bytes.get(marker..marker.checked_add(3)?)? != STRING_MARKER {
        return None;
    }
    let count = usize::from(*bytes.get(marker + 3)?);
    if count == usize::from(u8::MAX) {
        return None;
    }
    let units = (0..count)
        .map(|index| View::u16_le_at(bytes, marker + 4 + 2 * index))
        .collect::<Option<Vec<_>>>()?;
    let after = marker + 4 + 2 * count;
    if View::u32_le_at(bytes, after)? != 0 {
        return None;
    }
    let id = View::u32_le_at(bytes, after + 8)?;
    Some((units, id, after + 12))
}

fn vector(bytes: &[u8], at: usize) -> Option<[f64; 3]> {
    Some([
        View::f64_le_at(bytes, at)?,
        View::f64_le_at(bytes, at + 8)?,
        View::f64_le_at(bytes, at + 16)?,
    ])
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
    let point = vector(bytes, at.checked_add(stored_plane::POINT)?)?;
    let normal = vector(bytes, at.checked_add(stored_plane::NORMAL)?)?;
    if !near(dot(normal, normal), 1.0, EPS_PLANE_FRAME) {
        return None;
    }
    let flag = *bytes.get(at.checked_add(stored_plane::FLAG)?)?;
    // With the flag clear, the translation takes the place of the rotation.
    let frame = at + stored_plane::ROTATION;
    let (columns, translation, scale) = match flag {
        0 => (
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            vector(bytes, frame)?,
            frame + 24,
        ),
        1 => {
            let rows = [
                vector(bytes, frame)?,
                vector(bytes, frame + 24)?,
                vector(bytes, frame + 48)?,
            ];
            let column = |index: usize| [rows[0][index], rows[1][index], rows[2][index]];
            (
                [column(0), column(1), column(2)],
                vector(bytes, at + stored_plane::TRANSLATION)?,
                at + stored_plane::SCALE,
            )
        }
        _ => return None,
    };
    if View::f64_le_at(bytes, scale)?.to_bits() != 1.0_f64.to_bits() {
        return None;
    }
    let orthonormal = (0..3).all(|i| {
        (0..3).all(|j| {
            near(
                dot(columns[i], columns[j]),
                if i == j { 1.0 } else { 0.0 },
                EPS_PLANE_FRAME,
            )
        })
    });
    let offset = [0, 1, 2].map(|i| point[i] - translation[i]);
    if !orthonormal
        || !near(dot(columns[2], normal).abs(), 1.0, EPS_PLANE_FRAME)
        || !near(dot(offset, normal), 0.0, EPS_PLANE_OFFSET_METRES)
    {
        return None;
    }
    let unit = |v: [f64; 3]| UnitVector3::normalized(Vector3::new(v[0], v[1], v[2]));
    let [x, y, z] = point.map(|value| value * METRES_TO_MILLIMETRES);
    Some(PlaneValue {
        origin: FinitePoint3::new(Point3::new(x, y, z))?,
        normal: unit(normal)?,
        x_axis: unit(columns[0])?,
    })
}

/// The only plane in `bytes`, or `None` where none or several read.
fn only_plane(bytes: &[u8]) -> Option<PlaneValue> {
    let mut planes = (0..bytes.len()).filter_map(|at| plane_at(bytes, at));
    let plane = planes.next()?;
    planes.next().is_none().then_some(plane)
}

/// The mirror feature record that declares its classes.
fn record(bytes: &[u8]) -> Option<Record> {
    let (_, feature_class) = declaration(bytes, FEATURE_CLASS, 0)?;
    let (_, feature, header) = named_object(bytes, feature_class)?;
    let (data, data_class) = declaration(bytes, DATA_CLASS, header)?;
    let plane = declaration(bytes, PLANE_CLASS, header)
        .filter(|(start, _)| *start < data)
        .and_then(|(_, end)| only_plane(bytes.get(end..data)?));
    // A word of unestablished meaning precedes the orientation code.
    let code = View::u16_le_at(bytes, data_class.checked_add(2)?)?;
    let (_, words) = declaration(bytes, WORD_ARRAY_CLASS, data_class)?;
    let count = usize::from(View::u16_le_at(bytes, words)?);
    let seed_stamps = (0..count)
        .map(|index| View::u32_le_at(bytes, words + 2 + 4 * index))
        .collect::<Option<Vec<_>>>()?;
    Some(Record {
        feature,
        plane,
        code,
        seed_stamps,
    })
}

/// The first pattern component of a `Config-N` stream that declares its
/// classes: the identifier of the feature that made it and its component
/// identifier. The item record after the component names the feature, and the
/// component's instance name before it names the same feature.
fn pattern_component(bytes: &[u8]) -> Option<(u32, u32)> {
    let (_, class) = declaration(bytes, PATTERN_COMPONENT_CLASS, 0)?;
    let (name, component, header) = named_object(bytes, class)?;
    let (item, _) = declaration(bytes, PATTERN_ITEM_CLASS, header)?;
    let link = item.checked_sub(12)?;
    if bytes.get(link..link + 8)? != [0xff; 8] {
        return None;
    }
    let feature = View::u32_le_at(bytes, link + 8)?;
    let mut instance = encoded_string(&name)?;
    let at = instance.len();
    instance.extend_from_slice(&feature.to_le_bytes());
    let named = bytes
        .get(header..link)?
        .windows(instance.len() + 2)
        .any(|window| window[..at] == instance[..at] && window[at + 2..] == instance[at..]);
    named.then_some((feature, component))
}

fn only<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    let first = items.next()?;
    items.next().is_none().then_some(first)
}

fn reversal_of(code: u16) -> Option<MirrorReversal> {
    match code {
        0 => Some(MirrorReversal::Z),
        1 => Some(MirrorReversal::X),
        2 => Some(MirrorReversal::Y),
        3 => Some(MirrorReversal::All),
        _ => None,
    }
}

/// Whether `result` is `seed` reflected in `plane` and then reversed along
/// `reversed`, an axis of the seed's own frame, through a point the placements
/// do not state. For one reversed axis, that point moves the result only
/// along that axis; for all three, it can move the result in any direction.
fn is_mirror_copy(
    plane: &PlaneValue,
    reversed: MirrorReversal,
    seed: Transform,
    result: Transform,
) -> bool {
    let normal = Vector3::from(plane.normal);
    let n = [normal.x, normal.y, normal.z];
    let origin = plane.origin.get();
    let origin = [origin.x, origin.y, origin.z];
    let seed = seed.affine_rows();
    let result = result.affine_rows();
    let column =
        |rows: &[[f64; 4]; 3], index: usize| [rows[0][index], rows[1][index], rows[2][index]];
    let reflect = |v: [f64; 3]| {
        let along = 2.0 * dot(n, v);
        [0, 1, 2].map(|i| v[i] - along * n[i])
    };
    let signs = match reversed {
        MirrorReversal::X => [-1.0, 1.0, 1.0],
        MirrorReversal::Y => [1.0, -1.0, 1.0],
        MirrorReversal::Z => [1.0, 1.0, -1.0],
        MirrorReversal::All => [-1.0, -1.0, -1.0],
    };
    let rotation = (0..3).all(|axis| {
        let expected = reflect(column(&seed, axis)).map(|value| value * signs[axis]);
        let stored = column(&result, axis);
        (0..3).all(|i| near(stored[i], expected[i], EPS_RESULT_ROTATION))
    });
    if !rotation {
        return false;
    }
    let from_plane = [0, 1, 2].map(|i| column(&seed, 3)[i] - origin[i]);
    let reflected = reflect(from_plane);
    let delta = [0, 1, 2].map(|i| column(&result, 3)[i] - origin[i] - reflected[i]);
    let axis = match reversed {
        MirrorReversal::X => 0,
        MirrorReversal::Y => 1,
        MirrorReversal::Z => 2,
        MirrorReversal::All => return true,
    };
    let axis = column(&result, axis);
    let along = dot(delta, axis);
    let across = [0, 1, 2].map(|i| delta[i] - along * axis[i]);
    dot(across, across).sqrt() <= EPS_RESULT_TRANSLATION
}

/// The operands of the mirror `listed`, or why they are not stated. A result
/// of another component model is an opposite-hand result, which has no
/// orientation.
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
    let seed = only(instances.iter().filter(|item| item.stamp == Some(stamp))).ok_or(
        Untyped::Unjoined("its seed stamp does not name one placed component"),
    )?;
    let result = made
        .filter(|(feature, _)| *feature == listed.id)
        .and_then(|(_, component)| {
            only(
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
        if !is_mirror_copy(&plane, reversed, seed.transform, result.transform) {
            return Err(Untyped::Unread(
                "the stored placements do not agree with its plane and orientation",
            ));
        }
        Some(MirrorOrientation::SeedAxes {
            reversed,
            about: None,
        })
    } else {
        None
    };
    let pick = Picked {
        target: PickTarget::Component,
        context: Some(PickContext::Occurrence(OccurrencePath(vec![PathStep {
            occurrence: StepRef::Occurrence(seed.occurrence.clone()),
            configuration: None,
        }]))),
        native: None,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    };
    Ok(MirrorComponents {
        seeds: Selection {
            at: Anchor::Current,
            picks: Picks::Named(Members::new(vec![pick]).map_err(Untyped::Unread)?),
            native: None,
        },
        plane: Construction {
            inputs: Vec::new(),
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: Some(plane),
            resolved_in: BTreeMap::new(),
        },
        results: vec![MirrorResult {
            occurrence: result.occurrence.clone(),
            orientation,
        }],
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })
}

/// The design feature of each listed mirror, in the order of `listed`.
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
            // A copy does not state the centre of its reversal.
            let unstated = matches!(
                &operation,
                FeatureOperation::MirrorComponents(mirror)
                    if mirror.results.iter().any(|result| result.orientation.is_some())
            )
            .then_some(Unstated::Members);
            Some(ProjectedMirror {
                feature: Feature {
                    unstated,
                    id,
                    name: (!mirror.name.is_empty()).then(|| mirror.name.clone()),
                    suppressed: Some(Dimension::Literal(mirror.suppressed)),
                    definition: FeatureDefinition {
                        operation,
                        assembly: None,
                        refine: None,
                        fuzzy_tolerance: None,
                    },
                    placement: None,
                    component: None,
                    driven_by: None,
                    native_ref: None,
                },
                untyped,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
