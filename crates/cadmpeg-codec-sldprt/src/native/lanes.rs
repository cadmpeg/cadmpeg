// SPDX-License-Identifier: Apache-2.0
use super::SldprtNative;
use crate::records::{FeatureInputLane, SketchInputEntity};
use crate::resolved_features::assembly::is_supplemental_config_lane;
use crate::resolved_features::bindings::finalize_lane_bindings;
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_ir::scalar::PositiveLength;

pub(crate) enum Difference {
    Classes,
    NameStructure,
    NameValue(String),
    Scalars(String),
    RelationBindings,
    RelationInstances,
    References,
}

impl Difference {
    fn refusal(self) -> cadmpeg_ir::NativeConvertError {
        let message = match self {
            Self::Classes => "class index does not match its native payload".into(),
            Self::NameStructure => "name structure does not match its native payload".into(),
            Self::NameValue(detail) => {
                format!("name value does not match its native payload: {detail}")
            }
            Self::Scalars(detail) => {
                format!("scalar index does not match its native payload: {detail}")
            }
            Self::RelationBindings => "relation bindings do not match the native payload".into(),
            Self::RelationInstances => "relation instances do not match the native payload".into(),
            Self::References => "reference index does not match its native payload".into(),
        };
        cadmpeg_ir::NativeConvertError::InvalidOwner(format!("SolidWorks feature-input {message}"))
    }
}

pub(crate) fn declared_difference(lane: &FeatureInputLane) -> Option<Difference> {
    use crate::resolved_features::names;

    let payload = &lane.native_payload;
    if !names::class_declarations_match(payload, &lane.id, &lane.classes) {
        return Some(Difference::Classes);
    }
    if !names::object_names_structure_match(payload, &lane.id, &lane.names) {
        return Some(Difference::NameStructure);
    }
    let (index, actual, units) = names::first_object_name_value_mismatch(payload, &lane.names)?;
    let expected = char::decode_utf16(cadmpeg_core::decode::utf16le_units(units))
        .filter_map(Result::ok)
        .collect::<String>();
    Some(Difference::NameValue(format!(
        "lane {} name {index} states {:?}, its payload states {expected:?}",
        lane.id, actual.value
    )))
}

pub(crate) fn derived_difference(
    lane: &FeatureInputLane,
    expected: &FeatureInputLane,
) -> Option<Difference> {
    use crate::resolved_features::scalars::scalar_indices_match;

    if !scalar_indices_match(&lane.scalars, &expected.scalars) {
        let differing = lane
            .scalars
            .iter()
            .zip(&expected.scalars)
            .find(|&(actual, expected)| {
                !scalar_indices_match(std::slice::from_ref(actual), std::slice::from_ref(expected))
            });
        return Some(Difference::Scalars(match differing {
            Some((actual, expected)) => format!("{actual:?} != {expected:?}"),
            None => format!("count {} != {}", lane.scalars.len(), expected.scalars.len()),
        }));
    }
    if lane.relation_bindings != expected.relation_bindings {
        return Some(Difference::RelationBindings);
    }
    if lane.relation_instances != expected.relation_instances {
        return Some(Difference::RelationInstances);
    }
    (lane.references != expected.references).then_some(Difference::References)
}

/// What a sketch marker states other than the payload and the histories
/// decide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MarkerFault {
    Feature,
    Links,
}

/// The markers of `lane` whose owner or local links differ from those of
/// `expected`.
pub(crate) fn marker_faults<'a>(
    lane: &'a FeatureInputLane,
    expected: &'a FeatureInputLane,
) -> impl Iterator<Item = (&'a SketchInputEntity, MarkerFault)> {
    lane.sketch_entities
        .iter()
        .zip(&expected.sketch_entities)
        .flat_map(|(entity, expected)| {
            [
                (entity.feature_ref != expected.feature_ref).then_some(MarkerFault::Feature),
                (entity.links != expected.links).then_some(MarkerFault::Links),
            ]
            .into_iter()
            .flatten()
            .map(move |fault| (entity, fault))
        })
}

pub(super) fn admit(
    native: &SldprtNative,
    ctx: &DecodeContext<'_>,
    linear: PositiveLength,
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    for lane in &native.feature_input_lanes {
        if let Some(difference) = declared_difference(lane) {
            return Err(difference.refusal());
        }
        let mut entities = lane.sketch_entities.iter();
        for (index, position) in
            crate::resolved_features::markers::sketch_marker_positions(&lane.native_payload)
                .enumerate()
        {
            let Some(entity) = entities.next() else {
                return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                    "SolidWorks feature-input lane {} omits marker at offset {position}",
                    lane.id
                )));
            };
            if usize::try_from(entity.ordinal()).ok() != Some(index) {
                return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                    "SolidWorks feature-input lane expects entity ordinal {index}, found {}",
                    entity.ordinal()
                )));
            }
            if entity.offset() != u64_from_index(position) {
                return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                    "SolidWorks feature-input lane {} omits marker at offset {position} \
                     or has an extra or unordered entity",
                    lane.id
                )));
            }
        }
        if entities.next().is_some() {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(
                "SolidWorks sketch entity is extra, duplicates an existing marker offset, \
                 or lies outside its native payload marker set"
                    .into(),
            ));
        }
    }
    let expected = expected_lanes(ctx, native, linear)?;
    for (lane, expected_lane) in expected {
        if let Some(difference) = derived_difference(lane, &expected_lane) {
            return Err(difference.refusal());
        }
        if let Some((entity, _)) = marker_faults(lane, &expected_lane).next() {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                "sketch input entity {} has inconsistent lane or feature ownership",
                entity.id()
            )));
        }
    }
    Ok(())
}

pub(crate) fn expected_lanes<'a>(
    ctx: &DecodeContext<'_>,
    native: &'a SldprtNative,
    linear: PositiveLength,
) -> Result<Vec<(&'a FeatureInputLane, FeatureInputLane)>, cadmpeg_ir::NativeConvertError> {
    let mut expected_primary_lanes: Vec<FeatureInputLane> = native
        .feature_input_lanes
        .iter()
        .filter(|lane| !is_supplemental_config_lane(lane))
        .cloned()
        .collect();
    let mut expected_supplemental_lanes: Vec<FeatureInputLane> = native
        .feature_input_lanes
        .iter()
        .filter(|lane| is_supplemental_config_lane(lane))
        .cloned()
        .collect();
    for lane in expected_primary_lanes
        .iter_mut()
        .chain(&mut expected_supplemental_lanes)
    {
        derive_scalar_records(lane)?;
    }
    Ok(expected_lane_pairs_impl(
        native,
        expected_primary_lanes,
        expected_supplemental_lanes,
        ctx,
        linear,
    )?
    .collect())
}

fn expected_lane_pairs_impl<'a>(
    native: &'a SldprtNative,
    mut expected_primary_lanes: Vec<FeatureInputLane>,
    mut expected_supplemental_lanes: Vec<FeatureInputLane>,
    ctx: &DecodeContext<'_>,
    linear: PositiveLength,
) -> Result<
    impl Iterator<Item = (&'a FeatureInputLane, FeatureInputLane)> + 'a,
    cadmpeg_ir::NativeConvertError,
> {
    crate::resolved_features::bindings::bind_scalar_operands(
        ctx,
        &native.feature_histories,
        &mut expected_primary_lanes,
        linear,
    )?;
    crate::resolved_features::bindings::bind_scalar_operands(
        ctx,
        &native.feature_histories,
        &mut expected_supplemental_lanes,
        linear,
    )?;
    for (expected_lane, actual_lane) in expected_supplemental_lanes.iter_mut().zip(
        native
            .feature_input_lanes
            .iter()
            .filter(|lane| is_supplemental_config_lane(lane)),
    ) {
        restore_owners(expected_lane, actual_lane);
        finalize_lane_bindings(&native.feature_histories, expected_lane, linear)?;
    }
    Ok(native
        .feature_input_lanes
        .iter()
        .filter(|lane| !is_supplemental_config_lane(lane))
        .zip(expected_primary_lanes)
        .chain(
            native
                .feature_input_lanes
                .iter()
                .filter(|lane| is_supplemental_config_lane(lane))
                .zip(expected_supplemental_lanes),
        ))
}

/// Gives the markers, the references and the scalars of `expected` the features that own them in
/// `actual`. A binding without owners can type a marker by a curve of another feature, so each
/// marker starts from its stored state. Its links are bound again.
fn restore_owners(expected: &mut FeatureInputLane, actual: &FeatureInputLane) {
    let markers = expected.sketch_entities.iter_mut();
    for (expected, actual) in markers.zip(&actual.sketch_entities) {
        expected.clone_from(actual);
        expected.links = None;
    }
    take_value_owners(expected, actual);
}

/// Gives the records of `expected`, which start from their stored state, the features that own them
/// in `actual`. The walk of the stream that names the sketch objects of a `Config-N` lane decides
/// them, and the lane does not hold it.
pub(crate) fn take_owners(expected: &mut FeatureInputLane, actual: &FeatureInputLane) {
    let markers = expected.sketch_entities.iter_mut();
    for (expected, actual) in markers.zip(&actual.sketch_entities) {
        expected.feature_ref.clone_from(&actual.feature_ref);
        expected.links = None;
    }
    take_value_owners(expected, actual);
}

fn take_value_owners(expected: &mut FeatureInputLane, actual: &FeatureInputLane) {
    let references = expected.references.iter_mut();
    for (expected, actual) in references.zip(&actual.references) {
        expected.feature_ref.clone_from(&actual.feature_ref);
    }
    for (expected, actual) in expected.scalars.iter_mut().zip(&actual.scalars) {
        expected.feature_ref.clone_from(&actual.feature_ref);
    }
}

pub(crate) fn derive_scalar_records(
    lane: &mut FeatureInputLane,
) -> Result<(), cadmpeg_core::CodecError> {
    crate::resolved_features::assembly::derive_scalar_tables(lane)?;
    crate::resolved_features::parameter_classes::recover_lane_real_cells(lane);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::restore_owners;
    use crate::records::{SketchInputEntity, SketchInputKind};
    use crate::test_support::history::bare_lane;

    #[test]
    fn a_marker_starts_from_its_stored_kind_in_the_last_binding() {
        let lane = |kind, owner: Option<&str>| {
            let mut marker =
                SketchInputEntity::new("marker".to_owned(), "lane".to_owned(), 0, 40, kind);
            marker.feature_ref = owner.map(str::to_owned);
            let mut lane = bare_lane("lane");
            lane.sketch_entities.push(marker);
            lane
        };
        let stored = lane(SketchInputKind::Arc, Some("sketch"));
        let mut bound = lane(SketchInputKind::Point, None);
        restore_owners(&mut bound, &stored);
        assert_eq!(bound.sketch_entities, stored.sketch_entities);
    }
}
