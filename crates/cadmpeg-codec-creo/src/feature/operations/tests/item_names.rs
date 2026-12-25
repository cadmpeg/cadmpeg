// SPDX-License-Identifier: Apache-2.0

use super::super::operation_states;

/// Two `mtrack_record_ptr` rows with `modif_time` 2013-05-07 09:20:10.
const TIMESTAMPED_ROWS: &[u8] = b"\xe1C77\0\xe2\x0a\x14\x09\x05\x07qProtrusion id 6210\0\
    \xf6\x82\x15\xe4\xe1C77\0\xe2\x0a\x14\x09\x05\x07qDatum Plane id 6211\0";

#[test]
fn item_name_starts_after_the_timestamp_year() {
    let states = operation_states(TIMESTAMPED_ROWS);
    assert_eq!(states.len(), 2);
    for (state, (feature_id, family, name)) in states.iter().zip([
        (6210, "Protrusion", "Protrusion id 6210"),
        (6211, "Datum Plane", "Datum Plane id 6211"),
    ]) {
        assert_eq!(state.feature_id, feature_id);
        assert_eq!(state.kind.as_str(), family);
        assert_eq!(state.stored_name().as_deref(), Some(name));
        assert_eq!(
            TIMESTAMPED_ROWS.get(state.offset..state.offset + name.len()),
            Some(name.as_bytes())
        );
    }
}
