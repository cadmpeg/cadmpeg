//! Line reference directions and revolution axis inputs.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::component_paths::is_profile_feature_object;
use super::curves::compact_bounded_curve_tangent;
use super::endpoints::coordinate_rosters::CoordinateRosters;
use super::endpoints::{
    compact_indexed_curve_endpoint_indices, extended_wide_horizontal_relation_endpoint_indices,
    feature_roster, marker_is_selected_construction_line, roster_curve_endpoint_markers,
    wide_indexed_curve_endpoint_indices,
};
use super::grid::QUANTUM;
use super::scalars::{FeatureObjectNames, FeatureObjects};
use super::transforms::{frame_marker_transform, MarkerTransform};
use super::turn_sense::{turn_sense, TurnSense};
use super::{is_class_token, CLASS_MARKER, SKETCH_MARKER};
use crate::axis_tail::AxisTail;
use crate::frame::Frame;
use crate::layout::revolution_line_reference_nested_end as nested_end;
use crate::layout::revolution_line_reference_record_tail as record_tail;
use crate::layout::revolution_line_reference_source_cell as source_cell;
use crate::layout::revolution_line_reference_versioned_prefix as versioned;
use crate::layout::temporary_axis_compact_boundary as axis_compact_end;
use crate::layout::temporary_axis_declared_boundary_prefix as axis_declared_end;
use crate::layout::temporary_axis_reference_nine_scalar as temporary_axis;
use crate::records::FeatureSource;
use crate::records::ObjectId;
use crate::records::{FeatureInputLane, FeatureInputName, SketchInputEntity, SketchInputKind};
use crate::resolved_features::stream_votes::StreamVotes;
use crate::resolved_features::sweeps::paths::same_point;
use crate::sole::{sole, unanimous, unanimous_by};
use crate::stored::{millimetres, triple, NATIVE_TO_IR};
use cadmpeg_core::decode::index_from_u64;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::decode::View;
use cadmpeg_core::text::NamedCount;
use cadmpeg_ir::design::construction::{AxisValue, FrameValue};
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::regions::linear_form::{LinearForm, Side};
use cadmpeg_ir::geometry::{Surface, SurfaceGeometry};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::scalar::{SumSquaresUnitVector3, UnitVector3};
use cadmpeg_ir::topology::parallel;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

const EPS_AXES_PROFILE_ROSTER_CONSTRUCTION_AXIS_E9: f64 = 1e-9;
const EPS_AXES_PROFILE_GENERATED_SURFACE_AXIS_E9: f64 = 1e-9;
const EPS_AXES_PROFILE_ROSTER_ORIGIN_AXIS_ENDPOINTS_E9: f64 = 1e-9;
const EPS_AXES_PROFILE_ROSTER_PRINCIPAL_AXIS_ENDPOINTS_E9: f64 = 1e-9;
pub(crate) const EPS_AXES_AXIS_IN_PLANE_DIRECTION_E9: f64 = 1e-9;

pub(super) fn without_rounding(direction: UnitVector3) -> UnitVector3 {
    const EPS_ROUNDED_COMPONENT: f64 = 1.0e-12;
    let component = |value: f64| {
        if value.abs() <= EPS_ROUNDED_COMPONENT {
            0.0
        } else {
            value
        }
    };
    let Vector3 { x, y, z } = *direction.as_raw();
    let rounded = Vector3::new(component(x), component(y), component(z));
    UnitVector3::new(rounded).unwrap_or(direction)
}

fn square_sum_unit_direction(values: [f64; 3]) -> Option<UnitVector3> {
    let [x, y, z] = values;
    SumSquaresUnitVector3::new(Vector3::new(x, y, z)).map(SumSquaresUnitVector3::normalized)
}

/// The segment of a line that the tail of an `moLineRef_w` record states
/// (sldprt.md §2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct LineTail {
    pub(super) origin: cadmpeg_ir::scalar::FinitePoint3,
    pub(super) direction: UnitVector3,
    pub(super) end: cadmpeg_ir::scalar::FinitePoint3,
}

pub(super) fn line_segment(
    origin: cadmpeg_ir::scalar::FinitePoint3,
    direction: UnitVector3,
    length: f64,
) -> Option<(
    cadmpeg_ir::scalar::FinitePoint3,
    cadmpeg_ir::scalar::FinitePoint3,
)> {
    if !length.is_finite() || length <= 0.0 || length > 1.0e6 {
        return None;
    }
    let length = length * NATIVE_TO_IR;
    let start = origin.get();
    let direction = direction.as_raw();
    let end = cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(
        start.x + length * direction.x,
        start.y + length * direction.y,
        start.z + length * direction.z,
    ))?;
    Some((origin, end))
}

fn line_reference_tail(payload: &[u8], tail: usize) -> Option<LineTail> {
    let tail = AxisTail::at(payload, tail)?;
    if tail.point.iter().any(|value| value.abs() > 1.0e6) {
        return None;
    }
    let [x, y, z] = tail.direction;
    let direction = UnitVector3::normalized(Vector3::new(x, y, z))?;
    let (origin, end) = line_segment(tail.origin()?, direction, tail.length)?;
    Some(LineTail {
        origin,
        direction,
        end,
    })
}

/// A line block of an `moLineRef_w` record (sldprt.md §2), as
/// [`line_block_tail`] reads it, with its end.
pub(super) struct LineBlock {
    pub(super) start: usize,
    pub(super) line: LineTail,
    pub(super) terminated: bool,
    pub(super) flagged: bool,
}

const HANDLE: [u8; 4] = [0xc7, 0xcf, 0xff, 0xff];

fn is_handle(payload: &[u8], at: usize) -> bool {
    at.checked_add(HANDLE.len())
        .and_then(|end| payload.get(at..end))
        == Some(HANDLE.as_slice())
}

/// Where the tail of the line block whose first handle word stands at `start`
/// begins, and the tail: two or three handle words that another handle word of
/// the object does not precede, a zero u32, a version number, and zero bytes or
/// the versioned prefix.
fn line_block_tail(payload: &[u8], object_start: usize, start: usize) -> Option<(usize, LineTail)> {
    const GAPS: std::ops::RangeInclusive<usize> = 8..=40;
    let follows_handle = || {
        let previous = start.checked_sub(HANDLE.len());
        previous.is_some_and(|at| at >= object_start && is_handle(payload, at))
    };
    if !is_handle(payload, start) || follows_handle() {
        return None;
    }
    let handle_count = (0_usize..4)
        .take_while(|index| {
            index
                .checked_mul(HANDLE.len())
                .and_then(|offset| start.checked_add(offset))
                .is_some_and(|at| is_handle(payload, at))
        })
        .count();
    if !(2..=3).contains(&handle_count) {
        return None;
    }
    let handles_end = start.checked_add(handle_count.checked_mul(HANDLE.len())?)?;
    let version = versioned::VERSION..versioned::VERSION + 4;
    let field = |offset: usize, value: &[u8]| {
        handles_end
            .checked_add(offset)
            .and_then(|s| s.checked_add(value.len()).and_then(|e| payload.get(s..e)))
            == Some(value)
    };
    GAPS.step_by(4).find_map(|gap| {
        let tail = handles_end.checked_add(gap)?;
        let zero_gap = payload.get(handles_end..tail).is_some_and(|bytes| {
            bytes
                .iter()
                .enumerate()
                .all(|(index, byte)| version.contains(&index) || *byte == 0)
        });
        let versioned_gap = gap == versioned::LEN
            && handle_count == 3
            && field(versioned::ZERO_WORD, &versioned::ZERO_WORD_VALUE)
            && View::u32_le_at(payload, handles_end.checked_add(versioned::VERSION)?)
                .is_some_and(|version| version != 0)
            && field(versioned::ZERO_RUN, &versioned::ZERO_RUN_VALUE)
            && field(versioned::MARKER, &versioned::MARKER_VALUE)
            && field(versioned::ZERO_SCALAR, &versioned::ZERO_SCALAR_VALUE);
        if !(zero_gap || versioned_gap) {
            return None;
        }
        Some((tail, line_reference_tail(payload, tail)?))
    })
}

fn is_class_boundary(payload: &[u8], at: usize) -> bool {
    at.checked_add(CLASS_MARKER.len())
        .and_then(|end| payload.get(at..end))
        == Some(CLASS_MARKER)
        || View::u16_le_at(payload, at).is_some_and(is_class_token)
}

fn declares_temporary_axis(payload: &[u8], at: usize) -> bool {
    let field = |offset: usize, value: &[u8]| {
        at.checked_add(offset)
            .and_then(|s| s.checked_add(value.len()).and_then(|e| payload.get(s..e)))
            == Some(value)
    };
    field(
        temporary_axis::CLASS_MARKER,
        &temporary_axis::CLASS_MARKER_VALUE,
    ) && field(
        temporary_axis::NAME_LENGTH,
        &temporary_axis::NAME_LENGTH_VALUE.to_le_bytes(),
    ) && field(temporary_axis::NAME, &temporary_axis::NAME_VALUE)
}

/// The line blocks whose handle words start in an object interval and whose
/// tails end before `object_end`, in stream order. The handle run at `+223`
/// of an `moTempAxisRef_w` declaration belongs to that record, which
/// [`temporary_axis_reference`] reads. A part whose `part_version` is below
/// the first version with known line blocks holds none that this reads: at
/// version 3400 a handle pair, a zero u32 and a point and a unit direction
/// form a record with no length (open item DI-32). A part of unknown version
/// reads as one with line blocks.
pub(super) fn line_blocks(
    payload: &[u8],
    object_start: usize,
    object_end: usize,
    part_version: Option<u32>,
) -> Vec<LineBlock> {
    const FIRST_VERSION: u32 = 3800;
    if part_version.is_some_and(|version| version < FIRST_VERSION) {
        return Vec::new();
    }
    let Some(end) = super::DeclaredEnd::of(object_end, payload.len()).map(super::DeclaredEnd::get)
    else {
        return Vec::new();
    };
    let payload = &payload[..end];
    let block = |start: usize| {
        let (tail, line) = line_block_tail(payload, object_start, start)?;
        let declaration = start.checked_sub(temporary_axis::HANDLES);
        let after = tail.checked_add(record_tail::LEN)?;
        if declaration.is_some_and(|at| declares_temporary_axis(payload, at))
            || tail
                .checked_add(record_tail::ZERO)
                .and_then(|s| payload.get(s..after))
                != Some(record_tail::ZERO_VALUE.as_slice())
        {
            return None;
        }
        let terminated = is_class_boundary(payload, after);
        let flagged = !terminated
            && payload.get(after).is_some_and(|flag| *flag <= 1)
            && after
                .checked_add(1)
                .and_then(|next| payload.get(next..).map(|bytes| (next, bytes)))
                .is_some_and(|(next, bytes)| {
                    let padding = bytes.iter().take_while(|byte| **byte == 0).count();
                    next.checked_add(padding)
                        .is_some_and(|pos| is_class_boundary(payload, pos))
                });
        Some(LineBlock {
            start,
            line,
            terminated,
            flagged,
        })
    };
    (object_start..end).filter_map(block).collect()
}

/// The axes of the line blocks of an object interval that `read` accepts, each
/// once. The words before the handles are not read (DI-86).
pub(super) fn line_block_axes(
    payload: &[u8],
    start: usize,
    end: usize,
    part_version: Option<u32>,
    read: impl Fn(&LineBlock) -> bool,
) -> Vec<AxisValue> {
    let mut axes = Vec::new();
    for block in line_blocks(payload, start, end, part_version) {
        let axis = AxisValue {
            origin: block.line.origin,
            direction: block.line.direction,
        };
        if read(&block) && !axes.contains(&axis) {
            axes.push(axis);
        }
    }
    axes
}

pub(super) fn linear_pattern_display_directions(
    payload: &[u8],
    object_start: usize,
    object_end: usize,
    names: &[FeatureInputName],
    expected_spacing_m: [Option<f64>; 2],
) -> Vec<UnitVector3> {
    const VALUE_OFFSET: usize = 32;
    const DIRECTION_OFFSET: usize = 161;
    const LENGTH_TOLERANCE_M: f64 = 1e-8;

    let Some(end) = super::DeclaredEnd::of(object_end, payload.len()).map(super::DeclaredEnd::get)
    else {
        return Vec::new();
    };
    ["D3", "D4"]
        .into_iter()
        .zip(expected_spacing_m)
        .filter_map(|(dimension_name, expected)| {
            let expected = expected?;
            let name = sole(names.iter().filter(|name| {
                name.object_id == Some(ObjectId::Absent)
                    && name.value == dimension_name
                    && (u64_from_index(object_start)..u64_from_index(end)).contains(&name.offset)
            }))?;
            let offset = usize::try_from(name.offset).ok()?;
            let value_offset = offset.checked_add(VALUE_OFFSET)?;
            let direction_offset = offset.checked_add(DIRECTION_OFFSET)?;
            if direction_offset.checked_add(24)? > end {
                return None;
            }
            let stored_spacing = View::f64_le_at(payload, value_offset)?;
            if !stored_spacing.is_finite()
                || stored_spacing <= 0.0
                || (stored_spacing - expected).abs() > LENGTH_TOLERANCE_M
            {
                return None;
            }
            square_sum_unit_direction(triple(payload, direction_offset)?)
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TypedRun<'a> {
    pub(crate) count: (&'a str, u32),
    pub(crate) spacing: (&'a str, PositiveLength),
}

pub(super) fn typed_linear_pattern_dimensions<'a>(
    feature: &'a crate::records::Feature,
    lane: &FeatureInputLane,
    object_start: usize,
    object_end: usize,
) -> Option<TypedRun<'a>> {
    let parameter = |class_name: &str| {
        let classes = lane.classes.iter().filter(|class| {
            class.name == class_name
                && (u64_from_index(object_start)..u64_from_index(object_end))
                    .contains(&class.offset)
        });
        let class = sole(classes)?;
        let class_offset = usize::try_from(class.offset).ok()?;
        let name_end = class_offset.checked_add(128)?.min(object_end);
        let names = lane.names.iter().filter(|name| {
            name.object_id == Some(ObjectId::Absent)
                && (u64_from_index(class_offset)..u64_from_index(name_end)).contains(&name.offset)
                && feature.parameters.contains_key(name.value.as_str())
        });
        let name = sole(names)?;
        feature.parameters.get_key_value(name.value.as_str())
    };
    let (count, text) = parameter("moNumberDim_c")?;
    let count = (
        count.as_str(),
        text.trim().parse::<u32>().ok().filter(|count| *count > 0)?,
    );
    let (spacing, text) = parameter("ParallelPlaneDistanceDim_c")?;
    let spacing = (
        spacing.as_str(),
        crate::history::literals::parse_positive_dimension_length_mm(text)?,
    );
    Some(TypedRun { count, spacing })
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct LineReference {
    pub(super) source: u32,
    pub(super) line: Option<u16>,
    pub(super) origin: cadmpeg_ir::scalar::FinitePoint3,
    pub(super) direction: UnitVector3,
    pub(super) end: Option<cadmpeg_ir::scalar::FinitePoint3>,
}

fn revolution_line_reference_inputs(
    payload: &[u8],
    object_start: usize,
    object_end: usize,
    profile_sources: &HashSet<u32>,
) -> Option<LineReference> {
    const CELL_TO_HANDLES: usize = 44;
    const WIDE_CELL_TO_HANDLES: usize = 48;
    const LONGEST_PADDING: usize = 24;

    let lookahead = payload;
    let payload = &payload[..super::DeclaredEnd::of(object_end, payload.len())?.get()];
    let word = |at: usize| View::u32_le_at(payload, at);
    let source_cell = |offset: usize| {
        let source = word(offset.checked_add(source_cell::SOURCE)?)?;
        let identity = word(offset.checked_add(source_cell::IDENTITY)?)?;
        let token = View::u16_le_at(payload, offset.checked_add(source_cell::TOKEN)?)?;
        let line = View::u16_le_at(payload, offset.checked_add(source_cell::LINE)?)?;
        let marker = offset.checked_add(source_cell::MARKER)?;
        (profile_sources.contains(&source)
            && identity != 0
            && is_class_token(token)
            && marker
                .checked_add(source_cell::MARKER_VALUE.len())
                .and_then(|stop| payload.get(marker..stop))
                == Some(&source_cell::MARKER_VALUE))
        .then_some((source, Some(line)))
    };
    let own_source = |handles: usize| {
        let cell_before = |distance: usize| {
            let cell = handles.checked_sub(distance)?;
            (cell >= object_start).then(|| source_cell(cell))?
        };
        if word(handles.checked_sub(28)?)? == 0
            || word(handles.checked_sub(24)?)? != 1
            || word(handles.checked_sub(20)?)? != 0
            || word(handles.checked_sub(16)?)? == 0
            || payload.get(handles.checked_sub(12)?..handles) != Some(&[0; 12])
        {
            return None;
        }
        cell_before(CELL_TO_HANDLES).or_else(|| {
            (word(handles.checked_sub(32)?)? == 0)
                .then(|| cell_before(WIDE_CELL_TO_HANDLES))
                .flatten()
        })
    };
    let object_source = |handles: usize| {
        let cells = (object_start..handles.checked_sub(15)?).filter_map(&source_cell);
        let cells = cells.collect::<Vec<_>>();
        let source = unanimous(cells.iter().map(|(source, _)| *source))?;
        let line = unanimous(cells.iter().map(|(_, line)| *line)).flatten();
        Some((source, line))
    };
    let mut references = Vec::new();
    for start in object_start..payload.len() {
        let Some((tail, line)) = line_block_tail(payload, object_start, start) else {
            continue;
        };
        let own = own_source(start);
        let Some(record_end) = tail.checked_add(record_tail::ZERO) else {
            continue;
        };
        let padding = lookahead[record_end..]
            .iter()
            .take(LONGEST_PADDING)
            .take_while(|byte| **byte == 0)
            .count();
        let nested = || {
            let end = record_end
                .checked_add(nested_end::LEN)
                .and_then(|stop| lookahead.get(record_end..stop));
            end.is_some_and(|end| {
                end[nested_end::ZERO..nested_end::SELECTOR] == nested_end::ZERO_VALUE
                    && end[nested_end::SELECTOR] != 0
            })
        };
        // The low byte of a token can be zero.
        let bounded = record_end.checked_add(padding).is_some_and(|pos| {
            is_class_boundary(lookahead, pos)
                || (padding > 0
                    && pos
                        .checked_sub(1)
                        .is_some_and(|prev| is_class_boundary(lookahead, prev)))
        });
        if !(bounded || own.is_some() && nested()) {
            continue;
        }
        let versioned = || {
            let handles = (0_usize..3)
                .take_while(|index| {
                    index
                        .checked_mul(4)
                        .and_then(|offset| start.checked_add(offset))
                        .is_some_and(|at| is_handle(payload, at))
                })
                .count();
            handles
                .checked_mul(4)
                .and_then(|offset| start.checked_add(offset)?.checked_add(versioned::VERSION))
                .and_then(word)
                .is_some_and(|word| word != 0)
        };
        let source = own.or_else(|| versioned().then(|| object_source(start)).flatten());
        if let Some((source, slot)) = source {
            references.push(LineReference {
                source,
                line: slot,
                origin: line.origin,
                direction: line.direction,
                end: Some(line.end),
            });
        }
    }
    let first = *references.first()?;
    let axis =
        |reference: &LineReference| (reference.source, reference.origin, reference.direction);
    unanimous(references.iter().map(axis))?;
    let line = unanimous(references.iter().map(|reference| reference.line)).flatten();
    let end = unanimous(references.iter().map(|reference| reference.end)).flatten();
    Some(LineReference { line, end, ..first })
}

pub(super) fn temporary_axis_reference(
    payload: &[u8],
    object_start: usize,
    object_end: usize,
) -> Option<AxisValue> {
    const TOKEN_TO_HANDLES: usize =
        temporary_axis::HANDLES - temporary_axis::NAME - temporary_axis::NAME_VALUE.len() + 2;
    let end = super::DeclaredEnd::of(object_end, payload.len())?.get();
    let is_named = |handles: usize| {
        let name_at = |distance: usize| {
            let name = handles.checked_sub(distance)?;
            (name >= object_start).then_some(name)
        };
        let declared = name_at(temporary_axis::HANDLES);
        declared.is_some_and(|at| declares_temporary_axis(payload, at))
            || name_at(TOKEN_TO_HANDLES).is_some_and(|token| {
                View::u16_le_at(payload, token).is_some_and(is_class_token)
                    && memchr::memmem::find_iter(&payload[..token], &temporary_axis::NAME_VALUE)
                        .filter_map(|name| name.checked_sub(temporary_axis::NAME))
                        .any(|declaration| declares_temporary_axis(payload, declaration))
            })
    };
    let payload_to_end = &payload[..end];
    let runs = memchr::memmem::find_iter(payload_to_end, &temporary_axis::HANDLES_VALUE);
    unanimous(runs.filter_map(|handles| {
        // Offsets of the layout begin at the declaration, which the handles fix.
        let at = |offset: usize| {
            handles
                .checked_add(offset)?
                .checked_sub(temporary_axis::HANDLES)
        };
        let zero = at(temporary_axis::ZERO_BEFORE_VERSION)?;
        if zero
            .checked_add(temporary_axis::ZERO_BEFORE_VERSION_VALUE.len())
            .and_then(|stop| payload.get(zero..stop))
            != Some(&temporary_axis::ZERO_BEFORE_VERSION_VALUE)
            || !is_named(handles)
        {
            return None;
        }
        let mut frame = [0.0; 9];
        for (index, scalar) in frame.iter_mut().enumerate() {
            let offset = at(temporary_axis::AXIS_FRAME)?.checked_add(index.checked_mul(8)?)?;
            let value = View::f64_le_at(payload, offset)?;
            if !value.is_finite() || value.abs() > 1.0e6 {
                return None;
            }
            *scalar = value;
        }
        let origin = millimetres([frame[3], frame[4], frame[5]])?;
        let direction = square_sum_unit_direction([frame[6], frame[7], frame[8]])?;
        let tail = payload.get(at(temporary_axis::LEN)?..end)?;
        let compact = tail.get(axis_compact_end::ZERO..axis_compact_end::PROLOGUE)
            == Some(axis_compact_end::ZERO_VALUE.as_slice())
            && tail.get(axis_compact_end::PROLOGUE..axis_compact_end::LEN)
                == Some(axis_compact_end::PROLOGUE_VALUE.as_slice());
        let declared = tail.get(axis_declared_end::ZERO..axis_declared_end::CLASS_MARKER)
            == Some(axis_declared_end::ZERO_VALUE.as_slice())
            && tail.get(axis_declared_end::CLASS_MARKER..axis_declared_end::NAME_LENGTH)
                == Some(axis_declared_end::CLASS_MARKER_VALUE.as_slice())
            && crate::declaration::declaration_at(tail, axis_declared_end::CLASS_MARKER)
                .is_some_and(|declared| {
                    declared
                        .body()
                        .is_some_and(|body| body >= axis_declared_end::LEN)
                });
        (compact != declared).then_some(AxisValue { origin, direction })
    }))
}

#[derive(Clone, Default)]
pub(crate) struct RevolutionInput {
    pub(crate) profile: Option<u32>,
    pub(crate) axis: Option<AxisValue>,
    pub(crate) sense: Option<TurnSense>,
    pub(crate) line: Option<u16>,
    pub(crate) axis_end: Option<cadmpeg_ir::scalar::FinitePoint3>,
    tails: Tails,
    pub(crate) first_of_several: bool,
}

/// The `moLineRef_w` records of a revolution whose words before the scalar
/// record no branch reads (DI-86).
#[derive(Clone, Default, PartialEq)]
enum Tails {
    #[default]
    Absent,
    Taken,
    Untaken,
}

impl RevolutionInput {
    pub(crate) fn inherit(&mut self, base: &Self) {
        self.profile = self.profile.or(base.profile);
        if self.axis.is_none() {
            self.axis.clone_from(&base.axis);
            self.sense = base.sense;
            self.line = base.line;
            self.axis_end = base.axis_end;
            self.first_of_several = base.first_of_several;
        }
    }

    pub(crate) fn turned_axis(&self) -> Option<AxisValue> {
        let AxisValue { origin, direction } = self.axis.as_ref()?;
        let turned = |value: f64| match self.sense {
            Some(TurnSense::Reversed) => 0.0 - value,
            Some(TurnSense::Stored) | None => value,
        };
        let stored = direction.as_raw();
        let direction = UnitVector3::new(Vector3::new(
            turned(stored.x),
            turned(stored.y),
            turned(stored.z),
        ))?;
        Some(AxisValue {
            origin: *origin,
            direction,
        })
    }
}

pub(crate) struct RevolutionInputs<'a> {
    pub(crate) sources: HashMap<&'a str, u32>,
    pub(crate) inputs: HashMap<String, RevolutionInput>,
}

/// The components of a direction, to compare them as [`same_point`] compares
/// coordinates.
fn direction_point(direction: cadmpeg_ir::scalar::UnitVector3) -> Point3 {
    let direction = Vector3::from(direction);
    Point3::new(direction.x, direction.y, direction.z)
}

pub(crate) fn revolution_inputs<'a>(
    histories: &'a [crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    part_version: Option<u32>,
    votes: &StreamVotes,
) -> RevolutionInputs<'a> {
    let mut read = agreed_revolution_inputs(histories, lanes, part_version);
    // The stream of the active configuration decides for each revolution that
    // it holds.
    if let Some(active) = lanes.iter().find(|lane| votes.is_active(lane)) {
        let active = std::slice::from_ref(active);
        let own = agreed_revolution_inputs(histories, active, part_version);
        read.inputs.extend(own.inputs);
    }
    read
}

/// What all of `lanes` that hold a revolution state for it.
fn agreed_revolution_inputs<'a>(
    histories: &'a [crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    part_version: Option<u32>,
) -> RevolutionInputs<'a> {
    let unique_names = cadmpeg_core::decode::unique_keys(
        histories
            .iter()
            .flat_map(|history| &history.features)
            .map(|feature| feature.name.clone()),
    );
    let lane_names = lanes
        .iter()
        .map(|lane| FeatureObjectNames::new(&lane.names))
        .collect::<Vec<_>>();
    let mut sources = HashMap::new();
    for feature in histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|feature| feature.source_id.is_none() && is_profile_feature_object(feature))
    {
        if !unique_names.contains(feature.name.as_str()) {
            continue;
        }
        let mut object_ids = Vec::new();
        for names in &lane_names {
            if let Some(id) = names.of(feature).and_then(|name| name.object_id?.value()) {
                object_ids.push(id);
            }
        }
        object_ids.sort_unstable_by(Ord::cmp);
        object_ids.dedup();
        if let [object_id] = object_ids.as_slice() {
            sources.insert(feature.id.as_str(), *object_id);
        }
    }
    let mut profile_sources = Vec::new();
    let mut profile_source_owner = HashMap::<String, usize>::new();
    for (history_index, history) in histories.iter().enumerate() {
        let mut known = HashSet::new();
        for feature in history
            .features
            .iter()
            .filter(|feature| is_profile_feature_object(feature))
        {
            known.extend(feature.source_value());
            known.extend(
                lane_names
                    .iter()
                    .filter_map(|names| names.of(feature)?.object_id?.value()),
            );
        }
        profile_sources.push(known);
        for feature in &history.features {
            profile_source_owner.insert(feature.id.clone(), history_index);
        }
    }
    let mut profiles = HashMap::<String, Vec<Option<u32>>>::new();
    let mut inputs = HashMap::<String, Vec<Option<AxisValue>>>::new();
    let mut senses = HashMap::<String, Vec<Option<TurnSense>>>::new();
    let mut lines = HashMap::<String, Vec<Option<u16>>>::new();
    let mut ends = HashMap::<String, Vec<Option<cadmpeg_ir::scalar::FinitePoint3>>>::new();
    let mut tail_read = HashSet::<String>::new();
    let mut tail_conflict = HashSet::<String>::new();
    for (lane, names) in lanes.iter().zip(&lane_names) {
        for history in histories {
            let objects = FeatureObjects::among(&history.features, lane);
            for feature in &history.features {
                if !matches!(
                    feature.input_class.as_deref(),
                    Some("moRevolution_c" | "moRevCut_c")
                ) {
                    continue;
                }
                let Some(Range { start, end }) = objects.span(feature) else {
                    continue;
                };
                let immediate_profile = objects
                    .before(start)
                    .last()
                    .map(|(_, feature)| *feature)
                    .filter(|feature| is_profile_feature_object(feature))
                    .and_then(|feature| names.of(feature)?.object_id?.value());
                let Some(known_profiles) = profile_source_owner
                    .get(feature.id.as_str())
                    .and_then(|owner| profile_sources.get(*owner))
                else {
                    continue;
                };
                let line_reference = revolution_line_reference_inputs(
                    &lane.native_payload,
                    start,
                    end,
                    known_profiles,
                );
                let tail_axes = if line_reference.is_none() {
                    line_block_axes(&lane.native_payload, start, end, part_version, |block| {
                        block.terminated
                    })
                } else {
                    Vec::new()
                };
                let placed_axis = match (line_reference, tail_axes.as_slice()) {
                    (Some(reference), _) => Some(AxisValue {
                        origin: reference.origin,
                        direction: reference.direction,
                    }),
                    (None, []) => temporary_axis_reference(&lane.native_payload, start, end),
                    (None, [axis]) => {
                        tail_read.insert(feature.id.clone());
                        Some(axis.clone())
                    }
                    (None, _) => {
                        tail_conflict.insert(feature.id.clone());
                        temporary_axis_reference(&lane.native_payload, start, end)
                    }
                };
                profiles
                    .entry(feature.id.clone())
                    .or_default()
                    .push(immediate_profile.or_else(|| line_reference.map(|input| input.source)));
                lines
                    .entry(feature.id.clone())
                    .or_default()
                    .push(line_reference.and_then(|input| input.line));
                ends.entry(feature.id.clone())
                    .or_default()
                    .push(line_reference.and_then(|input| input.end));
                inputs
                    .entry(feature.id.clone())
                    .or_default()
                    .push(placed_axis);
                senses
                    .entry(feature.id.clone())
                    .or_default()
                    .push(turn_sense(&lane.native_payload, start, end));
            }
        }
    }
    let mut stated = HashMap::new();
    for (id, votes) in inputs {
        let known = profile_source_owner
            .get(&id)
            .and_then(|owner| profile_sources.get(*owner));
        let axis = unanimous_by(votes, |left, right| match (left, right) {
            (Some(left), Some(right)) => {
                same_point(left.origin.get(), right.origin.get())
                    && same_point(
                        direction_point(left.direction),
                        direction_point(right.direction),
                    )
            }
            (left, right) => left == right,
        })
        .flatten();
        stated.insert(
            id.clone(),
            RevolutionInput {
                profile: profiles
                    .get(&id)
                    .and_then(|votes| unanimous(votes.iter().copied()).flatten())
                    .filter(|profile| known.is_some_and(|known| known.contains(profile))),
                sense: axis.as_ref().and_then(|_| unanimous(senses.remove(&id)?)?),
                line: axis.as_ref().and_then(|_| unanimous(lines.remove(&id)?)?),
                axis_end: axis.as_ref().and_then(|_| {
                    unanimous_by(ends.remove(&id)?, |left, right| match (left, right) {
                        (Some(left), Some(right)) => same_point(left.get(), right.get()),
                        (left, right) => left == right,
                    })?
                }),
                tails: if axis.is_some() && tail_read.contains(&id) {
                    Tails::Taken
                } else if tail_read.contains(&id) || tail_conflict.contains(&id) {
                    Tails::Untaken
                } else {
                    Tails::Absent
                },
                axis,
                first_of_several: false,
            },
        );
    }
    RevolutionInputs {
        sources,
        inputs: stated,
    }
}

impl RevolutionInputs<'_> {
    pub(crate) fn add_walked_axes(
        &mut self,
        histories: &[crate::records::FeatureHistory],
        lanes: &[FeatureInputLane],
        exact: &super::profiles::ExactProfiles,
        votes: &StreamVotes,
    ) {
        for history in histories {
            let objects = lanes
                .iter()
                .map(|lane| (lane, FeatureObjects::among(&history.features, lane)))
                .collect::<Vec<_>>();
            for feature in &history.features {
                let turned = matches!(
                    feature.input_class.as_deref(),
                    Some(
                        "moRevolution_c"
                            | "moRevCut_c"
                            | "moRevolutionThin_c"
                            | "moRevCutThin_c"
                            | "moRevolvRefSurf_c"
                    )
                );
                let read = self.inputs.get(&feature.id);
                if !turned || read.is_some_and(|input| input.axis.is_some()) {
                    continue;
                }
                let mut several = false;
                let lines_of_lanes = objects.iter().filter_map(|(lane, objects)| {
                    let span = objects.span(feature)?;
                    let after = |at: usize| {
                        let next = objects.next_start(at);
                        next.unwrap_or(lane.native_payload.len())
                    };
                    let spans = match feature.source_value() {
                        Some(source) => exact.own_spans(&lane.id, source, span, after),
                        None => vec![span],
                    };
                    let mut lines = spans.iter().flat_map(|span| exact.lines(&lane.id, span));
                    let line = lines.next()?;
                    several |= lines.any(|other| other.held != line.held);
                    let stored = spans
                        .iter()
                        .filter_map(|span| turn_sense(&lane.native_payload, span.start, span.end))
                        .collect::<Vec<_>>();
                    let sense = if stored.is_empty() {
                        let turns = spans.iter();
                        sole(turns.filter_map(|span| exact.surface_turn(&lane.id, span)))
                    } else {
                        sole(stored)
                    };
                    Some((*lane, (*line, sense)))
                });
                // The line of the stream of the active configuration decides.
                let mut stated = lines_of_lanes.collect::<Vec<_>>();
                if stated.iter().any(|(lane, _)| votes.is_active(lane)) {
                    stated.retain(|(lane, _)| votes.is_active(lane));
                }
                if let Some(input) = walked_input(stated.into_iter().map(|(_, line)| line)) {
                    let input = RevolutionInput {
                        profile: read.and_then(|input| input.profile),
                        first_of_several: several,
                        ..input
                    };
                    self.inputs.insert(feature.id.clone(), input);
                }
            }
        }
    }
}

fn walked_input(
    votes: impl Iterator<Item = (crate::carchive::reader::WalkedLine, Option<TurnSense>)>,
) -> Option<RevolutionInput> {
    let votes = votes.collect::<Vec<_>>();
    let (line, sense) = votes.first()?;
    if votes
        .iter()
        .any(|(other, turned)| other.held != line.held || turned != sense)
    {
        return None;
    }
    let axis = line.held.axis()?;
    Some(RevolutionInput {
        profile: None,
        axis_end: line_segment(axis.origin, axis.direction, line.held.length).map(|(_, end)| end),
        axis: Some(axis),
        sense: *sense,
        line: Some(line.slot),
        tails: Tails::Absent,
        first_of_several: false,
    })
}

/// Add profile ownership and placed axes carried by revolution reference
/// records, and name the revolutions whose record words before the scalar
/// record no branch reads (DI-86).
pub(crate) fn enrich_history_revolution_inputs(
    histories: &mut [crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    part_version: Option<u32>,
    votes: &StreamVotes,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let RevolutionInputs { sources, inputs } =
        revolution_inputs(histories, lanes, part_version, votes);
    let sources = sources
        .into_iter()
        .map(|(id, source)| (id.to_owned(), source))
        .collect::<HashMap<_, _>>();
    let mut noted = HashSet::new();
    let mut taken = NamedCount::default();
    let mut untaken = NamedCount::default();
    for feature in histories
        .iter_mut()
        .flat_map(|history| &mut history.features)
    {
        if let Some(source) = sources.get(&feature.id) {
            feature.source_id = FeatureSource::from_value(*source);
        }
        let Some(input) = inputs.get(&feature.id) else {
            continue;
        };
        if let Some(profile) = input.profile {
            if !feature.properties.contains_key("Profile") {
                feature.properties.insert(
                    cadmpeg_core::nonblank_literal!("Profile"),
                    profile.to_string(),
                );
            }
        }
        if feature.states_any(&crate::records::REVOLUTION_AXIS_PROPERTIES) {
            continue;
        }
        if input.tails != Tails::Absent && noted.insert(feature.id.clone()) {
            if input.tails == Tails::Taken {
                taken.push(&feature.name);
            } else {
                untaken.push(&feature.name);
            }
        }
        if let Some(AxisValue { origin, direction }) = input.turned_axis() {
            if let Some(sense) = input.sense {
                feature.properties.insert(
                    cadmpeg_core::nonblank_literal!("TurnSense"),
                    sense.property().into(),
                );
            }
            let (origin, direction) = (origin.get(), direction.as_raw());
            feature.properties.insert(
                cadmpeg_core::nonblank_literal!("AxisOrigin"),
                format!("{}mm,{}mm,{}mm", origin.x, origin.y, origin.z),
            );
            feature.properties.insert(
                cadmpeg_core::nonblank_literal!("AxisDirection"),
                format!("{},{},{}", direction.x, direction.y, direction.z),
            );
        }
    }
    let code = crate::loss::SldprtLossCode::FeatureRevolveAxisRecordPrefixUnread;
    let mut notes = Vec::new();
    if !taken.is_empty() {
        notes.push(code.note(format!(
            "{} revolution(s) take their axis from the tail of an `moLineRef_w` record \
             whose words before the scalar record are not read (sldprt-open-items.md \
             DI-86): {taken}.",
            taken.count(),
        )));
    }
    if !untaken.is_empty() {
        notes.push(code.note(format!(
            "{} revolution(s) hold `moLineRef_w` records whose words before the scalar \
             record are not read and whose tails state different axes; the axis comes from \
             the temporary-axis record, the first sketch line that the references in the \
             object name, or the profile sketch, where one states it (sldprt-open-items.md \
             DI-86): {untaken}.",
            untaken.count(),
        )));
    }
    notes
}

pub(crate) struct PlacedProfile<'a> {
    pub(crate) record: &'a str,
    pub(crate) sketch: &'a SketchId,
    pub(crate) frame: Frame,
    pub(crate) curves: Option<&'a [&'a PlanarCurve]>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum AxisSource {
    SelectedChord([cadmpeg_ir::scalar::FinitePoint3; 2]),
    Derived,
}

pub(crate) fn profile_axis<'a>(
    lanes: impl IntoIterator<Item = &'a FeatureInputLane>,
    profile: &PlacedProfile<'_>,
    surfaces: &[Surface],
) -> Option<(AxisValue, AxisSource)> {
    let mut candidates = lanes
        .into_iter()
        .filter_map(|lane| profile_roster_construction_axis(lane, profile, surfaces));
    let (axis, first_source) = candidates.next()?;
    let mut source = first_source;
    for (other, other_source) in candidates {
        if other != axis {
            return None;
        }
        if other_source != first_source {
            source = AxisSource::Derived;
        }
    }
    Some((axis, source))
}

fn profile_roster_construction_axis(
    lane: &FeatureInputLane,
    profile: &PlacedProfile<'_>,
    surfaces: &[Surface],
) -> Option<(AxisValue, AxisSource)> {
    let (origin, normal, u_axis) = profile.frame;
    let profile_native = profile.record;

    let mut markers = Vec::new();
    for marker in &lane.sketch_entities {
        markers.push(marker);
    }
    let lists = super::sketch_lists::SketchRecordLists::new(&lane.native_payload);
    let markers = CoordinateRosters::new(markers, &lists);
    let mut first_axis = None;
    let mut second_axis = None;
    let mut marked = 0_usize;
    for marker in lane
        .sketch_entities
        .iter()
        .filter(|marker| marker.feature_ref.as_deref() == Some(profile_native))
    {
        let Some(offset) = index_from_u64(marker.offset()) else {
            continue;
        };
        if !marker_is_selected_construction_line(&lane.native_payload, offset) {
            continue;
        }
        if let Some(next) = marked.checked_add(1) {
            marked = next;
        }
        let endpoints = roster_curve_endpoint_markers(&lane.native_payload, marker, &markers);
        let [start, end] = endpoints.as_slice() else {
            continue;
        };
        let endpoints = [*start, *end];
        if first_axis.is_none() {
            first_axis = Some(endpoints);
        } else {
            second_axis = Some(endpoints);
            break;
        }
    }
    let selected_chord = marked == 1 && matches!((first_axis, second_axis), (Some(_), None));
    let native_endpoints = match (first_axis, second_axis) {
        (Some(endpoints), None) => {
            let (Some(start), Some(end)) = (endpoints[0].coordinates_m, endpoints[1].coordinates_m)
            else {
                return None;
            };
            Some([start.get(), end.get()])
        }
        (None, None) => {
            if let Some(endpoints) =
                profile_roster_implicit_axis_endpoints(lane, profile_native, &markers)
            {
                let (Some(start), Some(end)) =
                    (endpoints[0].coordinates_m, endpoints[1].coordinates_m)
                else {
                    return None;
                };
                Some([start.get(), end.get()])
            } else {
                match profile_roster_origin_axis_endpoints(lane, profile_native, &markers) {
                    Some(endpoints) => Some(endpoints),
                    None => profile_roster_principal_axis_endpoints(lane, profile_native, &markers),
                }
            }
        }
        _ => return None,
    };
    let transform = frame_marker_transform(profile.sketch, profile.frame, QUANTUM)?;
    let Some([native_start, native_end]) = native_endpoints else {
        return profile_generated_surface_axis(lane, profile, &markers, &transform, surfaces)
            .map(|axis| (axis, AxisSource::Derived));
    };
    let project = |point: [f64; 2]| transform.place_native(point);
    let (Some(start), Some(end)) = (project(native_start), project(native_end)) else {
        return None;
    };
    let v_axis = normal.cross(u_axis.get());
    let point = |point: Point2| {
        Point3::new(
            origin.x + point.u * u_axis.x + point.v * v_axis.x,
            origin.y + point.u * u_axis.y + point.v * v_axis.y,
            origin.z + point.u * u_axis.z + point.v * v_axis.z,
        )
    };
    let start = point(start);
    let end = point(end);
    let delta = Vector3::new(end.x - start.x, end.y - start.y, end.z - start.z);
    let length = (delta.x * delta.x + delta.y * delta.y + delta.z * delta.z).sqrt();
    if !length.is_finite() || length <= EPS_AXES_PROFILE_ROSTER_CONSTRUCTION_AXIS_E9 {
        return None;
    }
    let (Some(origin), Some(chord_end), Some(direction)) = (
        cadmpeg_ir::scalar::FinitePoint3::new(start),
        cadmpeg_ir::scalar::FinitePoint3::new(end),
        UnitVector3::normalized_by_square_sum_division(delta),
    ) else {
        return None;
    };
    let source = if selected_chord {
        AxisSource::SelectedChord([origin, chord_end])
    } else {
        AxisSource::Derived
    };
    Some((AxisValue { origin, direction }, source))
}

fn profile_generated_surface_axis(
    lane: &FeatureInputLane,
    profile: &PlacedProfile<'_>,
    markers: &CoordinateRosters<'_, '_>,
    transform: &MarkerTransform,
    surfaces: &[Surface],
) -> Option<AxisValue> {
    const LINE_TOLERANCE: f64 = 1e-6;
    let (origin, normal, u_axis) = profile.frame;

    let mut axis = common_generated_surface_axis(surfaces)?;
    let frame = FrameValue::from_normal_and_u_axis(origin, normal, u_axis)?;
    let direction = *axis.direction.as_raw();
    let form = LinearForm::toward_normal_in_plane(
        &frame,
        axis.origin.get(),
        direction,
        EPS_AXES_PROFILE_GENERATED_SURFACE_AXIS_E9,
        Some(LINE_TOLERANCE),
    )?;
    let origin_offset = origin.get().vector_from(axis.origin.get());
    let perpendicular = origin_offset.cross(direction);
    if perpendicular.norm() <= LINE_TOLERANCE {
        axis.origin = origin;
    } else {
        let projection = origin_offset.dot(direction);
        let projected_origin = cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(
            axis.origin.x + projection * direction.x,
            axis.origin.y + projection * direction.y,
            axis.origin.z + projection * direction.z,
        ))?;
        axis.origin = projected_origin;
    }
    let side = profile
        .curves
        .and_then(|curves| form.side_over(curves.iter().copied(), LINE_TOLERANCE));
    if side == Some(Side::Both) {
        return None;
    }
    let mut endpoint_ids = HashSet::new();
    let mut observed_one = false;
    let mut observed_two = false;
    let mut points = Side::On;
    for curve in markers
        .iter()
        .copied()
        .filter(|marker| marker.feature_ref.as_deref() == Some(profile.record))
    {
        let curve_endpoints = roster_curve_endpoint_markers(&lane.native_payload, curve, markers);
        for endpoint in curve_endpoints
            .into_iter()
            .filter(|endpoint| endpoint.object_index().is_some())
        {
            if endpoint_ids.contains(endpoint.id()) {
                continue;
            }
            endpoint_ids.insert(endpoint.id());
            let coordinates = endpoint.coordinates_m?;
            let height = form.at(transform.place_native(coordinates.get())?);
            observed_two |= observed_one;
            observed_one = true;
            points = points.and(Side::of([height; 2], LINE_TOLERANCE));
        }
    }
    (observed_two && points.positive().is_some()).then_some(axis)
}

fn common_generated_surface_axis(surfaces: &[Surface]) -> Option<AxisValue> {
    const DIRECTION_TOLERANCE: f64 = 1e-9;
    const LINE_TOLERANCE: f64 = 1e-6;

    let (origin, direction) = parallel::common_axis_line(
        surfaces
            .iter()
            .filter_map(|surface| match &surface.geometry {
                SurfaceGeometry::Solved(surface) => {
                    let (origin, direction) = surface.revolution_axis()?;
                    Some((origin.get(), direction))
                }
                SurfaceGeometry::Procedural { .. } => None,
            }),
        2,
        DIRECTION_TOLERANCE,
        LINE_TOLERANCE,
        DIRECTION_TOLERANCE,
    )?;
    Some(AxisValue { origin, direction })
}

fn profile_curve_endpoint_ids<'a>(
    lane: &FeatureInputLane,
    profile_native: &str,
    markers: &CoordinateRosters<'_, 'a>,
    indexed_only: bool,
) -> HashSet<&'a str> {
    let mut ids = HashSet::new();
    for curve in markers
        .iter()
        .copied()
        .filter(|marker| marker.feature_ref.as_deref() == Some(profile_native))
    {
        for endpoint in roster_curve_endpoint_markers(&lane.native_payload, curve, markers) {
            if (indexed_only && endpoint.object_index().is_none()) || ids.contains(endpoint.id()) {
                continue;
            }
            ids.insert(endpoint.id());
        }
    }
    ids
}

fn profile_roster_origin_axis_endpoints(
    lane: &FeatureInputLane,
    profile_native: &str,
    markers: &CoordinateRosters<'_, '_>,
) -> Option<[[f64; 2]; 2]> {
    let curve_endpoints = profile_curve_endpoint_ids(lane, profile_native, markers, true);
    let unreferenced_points = markers.iter().copied().filter(|marker| {
        marker.feature_ref.as_deref() == Some(profile_native)
            && matches!(
                marker.kind(),
                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
            )
            && marker.coordinates_m.is_some()
            && !curve_endpoints.contains(marker.id())
    });
    let coordinates = sole(unreferenced_points)?.coordinates_m?;
    let [origin_u, origin_v] = coordinates.get();
    if origin_u.abs() > EPS_AXES_PROFILE_ROSTER_ORIGIN_AXIS_ENDPOINTS_E9
        || origin_v.abs() > EPS_AXES_PROFILE_ROSTER_ORIGIN_AXIS_ENDPOINTS_E9
    {
        return None;
    }
    let candidates = markers
        .iter()
        .copied()
        .filter(|marker| marker.object_index().is_some() && curve_endpoints.contains(marker.id()))
        .filter_map(|marker| {
            let end = marker.coordinates_m?.get();
            let endpoints = [[origin_u, origin_v], end];
            bounded_profile_axis_coordinates(profile_native, markers, &curve_endpoints, endpoints)
                .then_some(endpoints)
        });
    let mut candidates_sorted = Vec::new();
    for candidate in candidates {
        candidates_sorted.push(candidate);
    }
    candidates_sorted.sort_by(|left, right| {
        left[1][0]
            .total_cmp(&right[1][0])
            .then(left[1][1].total_cmp(&right[1][1]))
    });
    let mut lines = Vec::<[[f64; 2]; 2]>::new();
    for candidate in candidates_sorted {
        let [u, v] = [candidate[1][0] - origin_u, candidate[1][1] - origin_v];
        if lines.iter().any(|line| {
            let [line_u, line_v] = [line[1][0] - origin_u, line[1][1] - origin_v];
            (u * line_v - v * line_u).abs()
                <= EPS_AXES_PROFILE_ROSTER_ORIGIN_AXIS_ENDPOINTS_E9
                    * u.hypot(v)
                    * line_u.hypot(line_v)
        }) {
            continue;
        }
        lines.push(candidate);
    }
    let incidence = |line: &[[f64; 2]; 2]| {
        let [line_u, line_v] = [line[1][0] - origin_u, line[1][1] - origin_v];
        markers
            .iter()
            .filter(|marker| {
                marker.object_index().is_some() && curve_endpoints.contains(marker.id())
            })
            .filter_map(|marker| {
                marker
                    .coordinates_m
                    .map(cadmpeg_ir::scalar::FiniteVector::get)
            })
            .filter(|[u, v]| {
                let relative_u = u - origin_u;
                let relative_v = v - origin_v;
                (relative_u * line_v - relative_v * line_u).abs()
                    <= EPS_AXES_PROFILE_ROSTER_ORIGIN_AXIS_ENDPOINTS_E9
                        * relative_u.hypot(relative_v)
                        * line_u.hypot(line_v)
            })
            .count()
    };
    let maximum_incidence = lines.iter().map(incidence).max()?;
    let axis = |line: &&[[f64; 2]; 2]| incidence(line) == maximum_incidence;
    sole(lines.iter().filter(axis)).copied()
}

fn profile_roster_principal_axis_endpoints(
    lane: &FeatureInputLane,
    profile_native: &str,
    markers: &CoordinateRosters<'_, '_>,
) -> Option<[[f64; 2]; 2]> {
    let curve_endpoints = profile_curve_endpoint_ids(lane, profile_native, markers, true);
    let incidence = |axis: &[[f64; 2]; 2]| {
        let [axis_u, axis_v] = axis[1];
        markers
            .iter()
            .filter(|marker| curve_endpoints.contains(marker.id()))
            .filter_map(|marker| {
                marker
                    .coordinates_m
                    .map(cadmpeg_ir::scalar::FiniteVector::get)
            })
            .filter(|[u, v]| {
                (u * axis_v - v * axis_u).abs()
                    <= EPS_AXES_PROFILE_ROSTER_PRINCIPAL_AXIS_ENDPOINTS_E9 * u.hypot(*v)
            })
            .count()
    };
    let axes = [[[0.0, 0.0], [1.0, 0.0]], [[0.0, 0.0], [0.0, 1.0]]];
    let candidates = axes
        .into_iter()
        .filter(|axis| {
            bounded_profile_axis_coordinates(profile_native, markers, &curve_endpoints, *axis)
        })
        .map(|axis| (incidence(&axis), axis))
        .collect::<Vec<_>>();
    let maximum_incidence = candidates.iter().map(|(count, _)| *count).max()?;
    if maximum_incidence < 2 {
        return None;
    }
    let selected = candidates
        .iter()
        .filter(|(count, _)| *count == maximum_incidence)
        .collect::<Vec<_>>();
    let [(_, axis)] = selected.as_slice() else {
        return None;
    };
    Some(*axis)
}

fn profile_roster_implicit_axis_endpoints<'a>(
    lane: &FeatureInputLane,
    profile_native: &str,
    markers: &CoordinateRosters<'_, 'a>,
) -> Option<[&'a SketchInputEntity; 2]> {
    let curve_candidates = markers.iter().copied().filter(|marker| {
        let Ok(offset) = usize::try_from(marker.offset()) else {
            return false;
        };
        if marker.feature_ref.as_deref() != Some(profile_native) {
            return false;
        }
        let current_code_two = offset
            .checked_add(SKETCH_MARKER.len())
            .and_then(|end| lane.native_payload.get(offset..end))
            == Some(SKETCH_MARKER)
            && offset
                .checked_add(17)
                .zip(offset.checked_add(21))
                .and_then(|(s, e)| lane.native_payload.get(s..e))
                == Some(&2u32.to_le_bytes())
            && (compact_indexed_curve_endpoint_indices(&lane.native_payload, offset).is_some()
                || wide_indexed_curve_endpoint_indices(&lane.native_payload, offset).is_some());
        let detailed_indexed_curve = offset
            .checked_add(17)
            .and_then(|at| View::u32_le_at(&lane.native_payload, at))
            .is_some_and(|code| matches!(code, 0 | 2))
            && compact_bounded_curve_tangent(&lane.native_payload, offset).is_some();
        current_code_two || detailed_indexed_curve
    });
    let curve_candidates = curve_candidates.take(2).collect::<Vec<_>>();
    let curve_endpoints = profile_curve_endpoint_ids(lane, profile_native, markers, false);
    let candidates = markers.iter().copied().filter(|marker| {
        marker.feature_ref.as_deref() == Some(profile_native)
            && matches!(
                marker.kind(),
                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
            )
            && marker.coordinates_m.is_some()
            && !curve_endpoints.contains(marker.id())
    });
    let mut unreferenced_points = Vec::new();
    for marker in candidates {
        unreferenced_points.push(marker);
    }
    if let [start, end] = unreferenced_points.as_slice() {
        let endpoints = [*start, *end];
        if bounded_profile_axis_endpoints(profile_native, markers, &curve_endpoints, endpoints) {
            return Some(endpoints);
        }
    }
    let selected_endpoints = unreferenced_points
        .iter()
        .copied()
        .filter(|marker| {
            index_from_u64(marker.offset()).is_some_and(|offset| {
                offset
                    .checked_add(76)
                    .zip(offset.checked_add(80))
                    .and_then(|(s, e)| lane.native_payload.get(s..e))
                    == Some(&1u32.to_le_bytes())
            })
        })
        .take(3)
        .collect::<Vec<_>>();
    if let [start, end] = selected_endpoints.as_slice() {
        let endpoints = [*start, *end];
        if bounded_profile_axis_endpoints(profile_native, markers, &curve_endpoints, endpoints) {
            return Some(endpoints);
        }
    }
    if let [end] = selected_endpoints.as_slice() {
        let owned = feature_roster(markers.iter().copied(), Some(profile_native));
        if let Some(start) = owned
            .windows(2)
            .find_map(|pair| (pair[1].id() == end.id()).then_some(pair[0]))
            .filter(|marker| {
                marker.coordinates_m.is_some()
                    && matches!(
                        marker.kind(),
                        SketchInputKind::Point | SketchInputKind::ConstrainedPoint
                    )
            })
        {
            let endpoints = [start, *end];
            if bounded_profile_axis_endpoints(profile_native, markers, &curve_endpoints, endpoints)
            {
                return Some(endpoints);
            }
        }
    }
    let mut boundary_relations = Vec::new();
    for candidate in markers
        .iter()
        .copied()
        .filter(|marker| marker.feature_ref.as_deref() == Some(profile_native))
    {
        if !index_from_u64(candidate.offset()).is_some_and(|offset| {
            extended_wide_horizontal_relation_endpoint_indices(&lane.native_payload, offset)
                .is_some()
        }) {
            continue;
        }
        let endpoints = roster_curve_endpoint_markers(&lane.native_payload, candidate, markers);
        let [start, end] = endpoints.as_slice() else {
            continue;
        };
        let endpoints = [*start, *end];
        if !bounded_profile_axis_endpoints(profile_native, markers, &curve_endpoints, endpoints) {
            continue;
        }
        boundary_relations.push(endpoints);
    }
    boundary_relations.sort_unstable_by(|left, right| {
        [left[0].offset(), left[1].offset()].cmp(&[right[0].offset(), right[1].offset()])
    });
    boundary_relations.dedup_by_key(|endpoints| [endpoints[0].id(), endpoints[1].id()]);
    match boundary_relations.as_slice() {
        [endpoints] => return Some(*endpoints),
        [] => {}
        _ => return None,
    }
    let [candidate] = curve_candidates.as_slice() else {
        return None;
    };
    let endpoints = roster_curve_endpoint_markers(&lane.native_payload, candidate, markers);
    let [start, end] = endpoints.as_slice() else {
        return None;
    };
    let endpoints = [*start, *end];
    bounded_profile_axis_endpoints(profile_native, markers, &curve_endpoints, endpoints)
        .then_some(endpoints)
}

fn bounded_profile_axis_endpoints(
    profile_native: &str,
    markers: &[&SketchInputEntity],
    curve_endpoints: &HashSet<&str>,
    endpoints: [&SketchInputEntity; 2],
) -> bool {
    let [Some(start), Some(end)] = endpoints.map(|endpoint| {
        endpoint
            .coordinates_m
            .map(cadmpeg_ir::scalar::FiniteVector::get)
    }) else {
        return false;
    };
    bounded_profile_axis_coordinates(profile_native, markers, curve_endpoints, [start, end])
}

fn bounded_profile_axis_coordinates(
    profile_native: &str,
    markers: &[&SketchInputEntity],
    curve_endpoints: &HashSet<&str>,
    endpoints: [[f64; 2]; 2],
) -> bool {
    const TOLERANCE_M: f64 = 1e-9;

    let [[start_u, start_v], [end_u, end_v]] = endpoints;
    let delta_u = end_u - start_u;
    let delta_v = end_v - start_v;
    let length = delta_u.hypot(delta_v);
    if !length.is_finite() || length <= TOLERANCE_M {
        return false;
    }
    let left = LinearForm::left_of(
        Point2::new(start_u, start_v),
        [delta_u / length, delta_v / length],
    );
    let points = markers.iter().filter_map(|marker| {
        (marker.feature_ref.as_deref() == Some(profile_native)
            && matches!(
                marker.kind(),
                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
            )
            && marker.object_index().is_some()
            && curve_endpoints.contains(marker.id()))
        .then_some(
            marker
                .coordinates_m
                .map(cadmpeg_ir::scalar::FiniteVector::get),
        )
        .flatten()
    });
    left.hull(points.map(|[u, v]| Point2::new(u, v)))
        .is_some_and(|range| Side::of(range, TOLERANCE_M) != Side::Both)
}

#[cfg(test)]
mod axes_tests;

#[cfg(test)]
mod versioned_reference_tests;

#[cfg(test)]
mod walked_axis_tests;
