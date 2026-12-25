// SPDX-License-Identifier: Apache-2.0
use super::SldprtNative;
use crate::records::FeatureInputLane;
use crate::resolved_features::assembly::is_supplemental_config_lane;
use crate::resolved_features::bindings::finalize_lane_bindings;
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_ir::scalar::PositiveLength;

/// A record list of a lane that states something else than the payload of the
/// lane.
pub(crate) enum Difference {
    Classes,
    NameStructure,
    /// The lane, the name, and its stated and its stored value.
    NameValue(String),
    /// The first scalar that differs, or the two counts.
    Scalars(String),
    RelationBindings,
    RelationInstances,
    References,
}

impl Difference {
    /// The refusal of a stored lane that makes a false statement about its
    /// payload.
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

/// The first of the class and name records of `lane` that differs from the
/// payload. Every field of an object-name record, the value included, states
/// the payload bytes at `offset`; a rename is a write-side input, never an
/// edit of a stored lane.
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
    let expected = char::decode_utf16(crate::framed_string::utf16_units(units))
        .filter_map(Result::ok)
        .collect::<String>();
    Some(Difference::NameValue(format!(
        "lane {} name {index} states {:?}, its payload states {expected:?}",
        lane.id, actual.value
    )))
}

/// The first record list of `lane` that differs from the list of `expected`,
/// the lane with the records that its payload gives.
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
        for (index, position) in (0..lane.native_payload.len())
            .filter(|offset| {
                crate::resolved_features::markers::sketch_marker_at(&lane.native_payload, *offset)
            })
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
                "SolidWorks sketch entity offset is outside its native payload marker set".into(),
            ));
        }
    }
    let expected = expected_lanes(ctx, native, linear)?;
    for (lane, expected_lane) in expected {
        if let Some(difference) = derived_difference(lane, &expected_lane) {
            return Err(difference.refusal());
        }
    }
    Ok(())
}

/// Each lane of `native` with the lane its payload derives under the linear
/// tolerance `linear`.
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
        // Detached supplemental objects acquire owners before later projection
        // can replace an unresolved sketch definition. The final model does not
        // retain that intermediate state. Treat the stored owner partition as
        // derived provenance, then re-derive every byte-backed local link from it.
        for (expected, actual) in expected_lane
            .sketch_entities
            .iter_mut()
            .zip(&actual_lane.sketch_entities)
        {
            expected.feature_ref.clone_from(&actual.feature_ref);
            expected.links = None;
        }
        for (expected, actual) in expected_lane
            .references
            .iter_mut()
            .zip(&actual_lane.references)
        {
            expected.feature_ref.clone_from(&actual.feature_ref);
        }
        for (expected, actual) in expected_lane.scalars.iter_mut().zip(&actual_lane.scalars) {
            expected.feature_ref.clone_from(&actual.feature_ref);
        }
        finalize_lane_bindings(ctx, &native.feature_histories, expected_lane, linear)?;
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

/// Gives `lane` the scalars, the relation bindings and the reference cells that
/// its payload, its names and its classes state, before the scalar operands
/// are bound.
pub(crate) fn derive_scalar_records(
    lane: &mut FeatureInputLane,
) -> Result<(), cadmpeg_core::CodecError> {
    lane.scalars = crate::resolved_features::scalars::named_scalars(
        &lane.native_payload,
        &lane.id,
        &lane.names,
    )?;
    crate::resolved_features::parameter_classes::recover_lane_real_cells(lane);
    lane.relation_bindings = crate::resolved_features::markers::relation_bindings(
        &lane.id,
        &lane.classes,
        &lane.scalars,
        &[],
    )?;
    lane.references =
        crate::resolved_features::markers::reference_cells(&lane.scalars, &lane.classes)?;
    Ok(())
}
