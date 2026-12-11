//! What the lane objects of patterns and mirrors store (sldprt.md §2).

use std::collections::HashMap;

use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::units::UnitVector3;

use super::axes::{
    circular_pattern_axes, compact_line_reference_directions, declared_line_reference_directions,
    linear_pattern_display_directions, temporary_axis_reference, typed_linear_pattern_dimensions,
    without_rounding, TypedRun,
};
use super::bindings::history_metadata_ids;
use super::compact_reference_planes::CompactReferencePlaneIndex;
use super::datums::PlaneFrame;
use super::reference_geometry::explicit_reference_plane_frame;
use super::scalars::FeatureObjectNames;
use super::selections::generated_surface_identities;
use crate::classification::{native_object_class, NativeClassKind};
use crate::history::literals::parse_positive_dimension_length_mm;
use crate::records::{
    Feature, FeatureHistory, FeatureInputGeneratedSurfaceIdentity, FeatureInputLane,
};

/// How far the cosine of two parallel directions may lie from one.
const EPS_PATTERN_PARALLEL: f64 = 1e-12;

/// The operands that the lane objects of a pattern store, each with the
/// values that the lanes give it.
#[derive(Debug, Default)]
pub(crate) struct PatternOperands<'a> {
    /// The count and the spacing that its typed dimension objects name.
    pub(crate) run: Option<TypedRun<'a>>,
    /// The directions of its runs, in order.
    pub(crate) directions: Vec<UnitVector3>,
    pub(crate) axes: Vec<AxisValue>,
    /// The frames of its mirror plane.
    pub(crate) planes: Vec<PlaneFrame>,
    pub(crate) plane_sources: Vec<&'a Feature>,
    pub(crate) seeds: Vec<&'a Feature>,
    /// The sketches of its path.
    pub(crate) paths: Vec<&'a Feature>,
}

/// The patterns of `histories` with what `lanes` store of each, by record id.
pub(crate) fn pattern_operands<'a>(
    histories: &'a [FeatureHistory],
    lanes: &'a [FeatureInputLane],
) -> Result<HashMap<String, PatternOperands<'a>>, CodecError> {
    let metadata_ids = history_metadata_ids(histories);
    let records = histories
        .iter()
        .flat_map(|history| &history.features)
        .collect::<Vec<_>>();
    let mut patterns = HashMap::<String, PatternOperands<'a>>::new();
    for lane in lanes {
        let discovered;
        let identities = if lane.generated_surface_identities.is_empty() {
            discovered = generated_surface_identities(lane)?;
            &discovered
        } else {
            &lane.generated_surface_identities
        };
        let names = FeatureObjectNames::new(&lane.names);
        let plane_index = CompactReferencePlaneIndex::new(&lane.native_payload);
        let mut starts = records
            .iter()
            .filter(|record| !metadata_ids.contains(record.id.as_str()))
            .filter_map(|record| {
                let offset = usize::try_from(names.of(record)?.offset).ok()?;
                Some((offset, *record))
            })
            .collect::<Vec<_>>();
        starts.sort_unstable_by_key(|(offset, _)| *offset);
        for (index, &(start, record)) in starts.iter().enumerate() {
            let class = record.input_class.as_deref().unwrap_or_default();
            let mut following = starts[index + 1..].iter();
            let mut next = following.next();
            if let Some((_, thread)) = next {
                if thread.input_class.as_deref() == Some("moDerivedCosmeticThread_c") {
                    next = following.next();
                }
            }
            let end = next.map_or(lane.native_payload.len(), |(offset, _)| *offset);
            if start >= end {
                continue;
            }
            let object = Object {
                record,
                lane,
                start,
                end,
            };
            if native_object_class(class) == NativeClassKind::MirrorPattern {
                let frame = explicit_reference_plane_frame(&lane.native_payload[start..end]);
                let pattern = patterns.entry(record.id.clone()).or_default();
                extend(&mut pattern.planes, frame.ok().flatten());
                if let Some(source) = plane_index.reference_source(start, end) {
                    let mut matching = records.iter().copied().filter(|candidate| {
                        candidate.source_value() == Some(source)
                            && candidate.input_class.as_deref() == Some("moRefPlane_c")
                    });
                    if let Some(plane) = matching.next().filter(|_| matching.next().is_none()) {
                        extend(&mut pattern.plane_sources, Some(plane));
                    }
                }
            } else if class == "moCirPattern_c" {
                let pattern = patterns.entry(record.id.clone()).or_default();
                extend(&mut pattern.seeds, object.seed(identities, &records));
                let axis = temporary_axis_reference(&lane.native_payload, start, end);
                let axis = axis.map(|(origin, direction)| AxisValue { origin, direction });
                extend(&mut pattern.axes, axis);
                extend(
                    &mut pattern.axes,
                    circular_pattern_axes(&lane.native_payload, start, end),
                );
            } else if class == "moLPattern_c" {
                let pattern = patterns.entry(record.id.clone()).or_default();
                if pattern.run.is_none() {
                    pattern.run = typed_linear_pattern_dimensions(record, lane, start, end);
                }
                extend(&mut pattern.directions, object.directions());
            } else if class == "moCurvePattern_c" {
                let pattern = patterns.entry(record.id.clone()).or_default();
                let seed = index.checked_sub(1).and_then(|index| starts.get(index));
                extend(&mut pattern.seeds, seed.map(|(_, seed)| *seed));
                let path = starts
                    .get(index + 1)
                    .map(|(_, path)| *path)
                    .filter(|path| path.input_class.as_deref() == Some("moProfileFeature_c"));
                extend(&mut pattern.paths, path);
            }
        }
    }
    Ok(patterns)
}

/// Add each of `values` that `known` does not hold.
fn extend<T: PartialEq>(known: &mut Vec<T>, values: impl IntoIterator<Item = T>) {
    for value in values {
        if !known.contains(&value) {
            known.push(value);
        }
    }
}

/// The object of a pattern in a lane.
struct Object<'a> {
    record: &'a Feature,
    lane: &'a FeatureInputLane,
    start: usize,
    end: usize,
}

impl<'a> Object<'a> {
    /// The one feature that the generated-surface identities of the circular
    /// pattern name.
    fn seed(
        &self,
        identities: &[FeatureInputGeneratedSurfaceIdentity],
        records: &[&'a Feature],
    ) -> Option<&'a Feature> {
        let pattern = self.record.source_value()?;
        let mut seeds = Vec::new();
        for identity in identities {
            let inside = usize::try_from(identity.offset)
                .is_ok_and(|offset| (self.start..self.end).contains(&offset));
            let source = |component: &crate::records::FeatureInputComponentPathEntry| {
                View::u32_le_at(component.type_signature.as_ref(), 4)
            };
            let first = identity.components.first();
            let last = identity.components.last();
            if !inside
                || first.and_then(source) != Some(pattern)
                || last.is_none_or(|last| {
                    source(last) != Some(identity.feature_source_id.value())
                        || last.local_id != Some(identity.local_identity)
                })
            {
                continue;
            }
            let mut named = records
                .iter()
                .filter(|record| record.source_value() == Some(identity.feature_source_id.value()));
            let seed = named.next().filter(|_| named.next().is_none());
            extend(&mut seeds, seed.copied());
        }
        seeds.retain(|seed| seed.id != self.record.id);
        match seeds[..] {
            [seed] => Some(seed),
            _ => None,
        }
    }

    /// The one or two directions of the linear pattern.
    fn directions(&self) -> Vec<UnitVector3> {
        let payload = &self.lane.native_payload;
        let interval = u64_from_index(self.start)..u64_from_index(self.end);
        let declarations = self.lane.classes.iter().filter(|class| {
            class.name == "moLineRef_w"
                && class.offset > interval.start
                && class.offset < interval.end
        });
        let mut directions = Vec::new();
        let mut excluded_handles = Vec::new();
        for class in declarations {
            let declared = declared_line_reference_directions(payload, class.offset, self.end);
            directions.extend(declared);
            if let Ok(offset) = usize::try_from(class.offset) {
                excluded_handles.extend([offset + 136, offset + 144]);
            }
        }
        directions.extend(compact_line_reference_directions(
            payload,
            self.start,
            self.end,
            &excluded_handles,
        ));
        if directions.is_empty() {
            let spacing = |name: &str| {
                let text = self.record.parameters.get(name)?;
                parse_positive_dimension_length_mm(text).map(|value| value.get() / 1000.0)
            };
            directions.extend(linear_pattern_display_directions(
                payload,
                self.start,
                self.end,
                &self.lane.names,
                [spacing("D3"), spacing("D4")],
            ));
        }
        let mut unique = Vec::<UnitVector3>::new();
        for direction in directions {
            let direction = without_rounding(direction);
            let parallel = |known: &UnitVector3| {
                (known.as_raw().dot(*direction.as_raw()).abs() - 1.0).abs() <= EPS_PATTERN_PARALLEL
            };
            if !unique.iter().any(parallel) {
                unique.push(direction);
            }
        }
        if !matches!(unique.len(), 1 | 2) {
            unique.clear();
        }
        unique
    }
}
