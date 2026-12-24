// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::View;
use cadmpeg_ir::report::loss::LossNote;

use super::scalars::LaneObjects;
use crate::layout::{wrap_scalar_compact as compact, wrap_scalar_expanded as expanded};
use crate::loss::SldprtLossCode;
use crate::records::{indexed_features, FeatureHistory, FeatureInputLane};
use std::ops::Range;

fn scalar(bytes: &[u8]) -> Option<f64> {
    if View::f64_le_at(bytes, compact::HEADER_VALUE)? != 2.0 {
        return None;
    }
    let mut candidates = [
        (
            compact::SCALAR,
            compact::REFERENCE,
            compact::MARKER,
            compact::EMPTY_TEXT,
        ),
        (
            expanded::SCALAR,
            expanded::REFERENCE,
            expanded::MARKER,
            expanded::EMPTY_TEXT,
        ),
    ]
    .into_iter()
    .filter_map(|(value, reference, count, text)| {
        let token = View::u16_le_at(bytes, reference)?;
        if token & 0x8000 == 0
            || token == u16::MAX
            || View::u32_le_at(bytes, count)? != 30
            || bytes.get(text..text.checked_add(4)?)? != [0xff, 0xfe, 0xff, 0]
        {
            return None;
        }
        View::f64_le_at(bytes, value).filter(|value| value.is_finite())
    });
    candidates.next()
}

/// The scalar of the wrap object with the bytes `object`, which start with the
/// name of its feature.
fn object_scalar(object: &[u8]) -> Option<f64> {
    let count = usize::from(*object.get(5)?);
    if count == 0xff || object.get(2..5)? != [0xff, 0xfe, 0xff] {
        return None;
    }
    scalar(object.get(6 + count * 2..)?)
}

/// Retain the scalar that every lane which holds a wrap object states for it.
pub(crate) fn enrich(
    histories: &mut [FeatureHistory],
    lanes: &[FeatureInputLane],
) -> Vec<LossNote> {
    let objects = LaneObjects::new(histories, lanes);
    let scalars = indexed_features(histories)
        .filter(|(_, feature)| {
            feature.kind == "Wrap" && feature.input_class.as_deref() == Some("moEmboss_c")
        })
        .map(|(key, feature)| {
            let read = |lane: &FeatureInputLane, object: Range<usize>| {
                object_scalar(&lane.native_payload[object])
            };
            (key, objects.agreed(feature, read))
        })
        .collect::<Vec<_>>();
    let mut losses = Vec::new();
    for ((history, feature), scalar) in scalars {
        let feature = &mut histories[history].features[feature];
        let code = match scalar {
            Some(value) if !feature.properties.contains_key("StoredWrapScalar") => {
                feature.properties.insert(
                    cadmpeg_core::nonblank_literal!("StoredWrapScalar"),
                    value.to_string(),
                );
                SldprtLossCode::FeatureWrapScalarRetained
            }
            _ => SldprtLossCode::FeatureWrapInputsUnread,
        };
        losses.push(code.note(format!(
            "feature {}: wrap effect, scalar meaning, units, and operands remain unresolved.",
            feature.id
        )));
    }
    losses
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(value: f64, expanded_form: bool) -> Vec<u8> {
        let mut bytes = 2.0f64.to_le_bytes().to_vec();
        let gap = if expanded_form { 55 } else { 47 };
        bytes.extend(std::iter::repeat_n(0, gap));
        bytes.extend(value.to_le_bytes());
        bytes.extend(0x8001u16.to_le_bytes());
        bytes.extend(30u32.to_le_bytes());
        bytes.extend([0xff, 0xfe, 0xff, 0]);
        let expected_len = if expanded_form {
            expanded::LEN
        } else {
            compact::LEN
        };
        assert_eq!(bytes.len(), expected_len);
        bytes
    }

    #[test]
    fn compact_scalar_is_retained_without_units() {
        assert_eq!(scalar(&record(0.25, false)), Some(0.25));
    }

    #[test]
    fn expanded_scalar_is_retained_without_units() {
        assert_eq!(scalar(&record(-0.5, true)), Some(-0.5));
    }

    #[test]
    fn scalar_requires_finite_value_and_complete_trailer() {
        assert_eq!(scalar(&record(f64::NAN, false)), None);
        let bytes = record(0.25, false);
        assert_eq!(scalar(&bytes[..bytes.len() - 1]), None);
    }
    #[test]
    fn scalar_requires_header_token_and_marker() {
        for (offset, replacement) in [(0, 0u8), (compact::REFERENCE + 1, 0), (compact::MARKER, 29)]
        {
            let mut bytes = record(0.25, false);
            if offset == 0 {
                bytes[..8].copy_from_slice(&1.0f64.to_le_bytes());
            } else {
                bytes[offset] = replacement;
            }
            assert_eq!(scalar(&bytes), None);
        }
    }

    #[test]
    fn compact_trailer_excludes_the_expanded_reference() {
        let mut bytes = record(0.5, true);
        let compact = record(0.25, false);
        bytes[compact::SCALAR..compact::LEN].copy_from_slice(&compact[compact::SCALAR..]);
        assert_eq!(
            View::u16_le_at(&bytes, expanded::REFERENCE).unwrap() & 0x8000,
            0
        );
        assert_eq!(scalar(&bytes), Some(0.25));
    }

    /// The retained scalar and the loss code of one wrap feature whose object
    /// each of `values` states in its own lane.
    fn enriched(values: &[f64]) -> (Option<String>, String) {
        let history: FeatureHistory =
            cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                "id": "h", "features": [{"id":"f", "parent":"h", "ordinal":0,
                    "name":"W", "kind":"Wrap", "input_class":"moEmboss_c"}]
            }))
            .unwrap();
        let lanes = values
            .iter()
            .map(|value| {
                let mut payload = vec![4, 128, 255, 254, 255, 1, b'W', 0];
                payload.extend(record(*value, false));
                let encoded = cadmpeg_ir::native::bytes::NativeBytes::from(payload).to_string();
                let wire: crate::records::FeatureInputLaneWire =
                    cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                        "id":"lane", "native_payload":encoded,
                        "names":[{"id":"n", "parent":"lane", "ordinal":0, "offset":0, "value":"W"}]
                    }))
                    .unwrap();
                wire.admit().unwrap()
            })
            .collect::<Vec<_>>();
        let mut histories = [history];
        let losses = enrich(&mut histories, &lanes);
        assert_eq!(losses.len(), 1);
        (
            histories[0].features[0]
                .properties
                .get("StoredWrapScalar")
                .cloned(),
            losses[0].code.local_code().to_owned(),
        )
    }

    #[test]
    fn scalar_reaches_the_native_feature_property() {
        assert_eq!(
            enriched(&[0.25]),
            (Some("0.25".into()), "feature.wrap-scalar-retained".into())
        );
    }

    #[test]
    fn lanes_that_state_one_scalar_retain_it() {
        assert_eq!(
            enriched(&[0.25, 0.25]),
            (Some("0.25".into()), "feature.wrap-scalar-retained".into())
        );
        assert_eq!(
            enriched(&[0.25, 0.5]),
            (None, "feature.wrap-inputs-unread".into())
        );
    }
}
