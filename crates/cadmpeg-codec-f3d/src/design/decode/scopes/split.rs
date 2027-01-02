// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::shared_frames::registered_reference;
use crate::design::decode::meta::StreamTypes;
use crate::layout::{split_body_extension as extension, split_body_scope_prefix as prefix};
use crate::loss::F3dLossCode;
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_f3d_native::bytes::property_block::PropertyBlock;
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayloadMut};
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_ir::report::loss::LossNote;

pub(super) fn decode_split_tool_extension(
    bytes: &[u8],
    types: &StreamTypes<'_>,
    scope: &mut DesignParameterScope,
    losses: &mut Vec<LossNote>,
) {
    let start = scope.byte_offset();
    let end = scope.reference_count_offset();
    let DesignScopePayloadMut::Split(payload) = scope.payload_mut() else {
        return;
    };
    let extension = read_extension(bytes, types, start, end);
    payload.extend_tool = extension;
    if extension.is_none() {
        losses.push(
            F3dLossCode::FeatureSplitToolExtensionUnresolved.note(format!(
                "Split scope {} has no admitted splitting-tool extension control.",
                scope.id
            )),
        );
    }
}

fn read_extension(
    bytes: &[u8],
    types: &StreamTypes<'_>,
    start: u64,
    end: u64,
) -> Option<Located<bool>> {
    let frame = bytes.get(usize::try_from(start).ok()?..usize::try_from(end).ok()?)?;
    let mut view = View::over_retained(frame);
    view.seek(prefix::ZERO_RUN)?;
    if view.take(const { prefix::LEADING_BLOCK_PRESENCE - prefix::ZERO_RUN })? != [0; 8]
        || view.u8()? != prefix::LEADING_BLOCK_PRESENCE_VALUE
    {
        return None;
    }
    let after_properties =
        PropertyBlock::read(frame, const { prefix::LEADING_BLOCK_PRESENCE + 1 })?.end();
    let at = after_properties.checked_add(extension::EXTEND_TOOL)?;
    view.seek(at)?;
    let value = match view.u8()? {
        0 => false,
        1 => true,
        _ => return None,
    };
    match view.u32_le()? {
        0 => {
            if view.u32_le()? != 1 {
                return None;
            }
            registered_reference(&mut view, types)??;
        }
        1 => {
            registered_reference(&mut view, types)?;
        }
        _ => return None,
    }
    let offset = start.checked_add(u64_from_index(at))?;
    Some(Located { value, offset })
}

#[cfg(test)]
mod tests {
    use super::read_extension;
    use crate::design::decode::meta::StreamTypes;
    use cadmpeg_f3d_native::records::identity::Located;

    const START: usize = 5;
    const OPERATION: &str = "00000000-0000-0000-0000-000000000001";
    const GROUP: &str = "00000000-0000-0000-0000-000000000002";

    fn push_reference(out: &mut Vec<u8>, target: u64, guid: Option<&str>) {
        out.push(1);
        out.extend(target.to_le_bytes());
        if let Some(guid) = guid {
            out.extend(36_u32.to_le_bytes());
            out.extend(guid.as_bytes());
        }
        out.extend([0; 2]);
    }

    /// A scope after `START` other bytes: its prologue, `extend`, one entry for
    /// each of `entries`, and the reference to the tool group at record 9.
    fn scope(properties: bool, extend: u8, entries: &[Option<u64>], typed: bool) -> Vec<u8> {
        let mut out = vec![7; START];
        out.extend(3_u32.to_le_bytes());
        out.extend(b"301");
        out.extend(6_u32.to_le_bytes());
        out.extend([0; 9]);
        out.push(u8::from(properties));
        if properties {
            out.extend(0_u32.to_le_bytes());
        }
        out.push(extend);
        out.extend(u32::try_from(entries.len()).unwrap().to_le_bytes());
        for entry in entries {
            match entry {
                Some(target) => push_reference(&mut out, *target, typed.then_some(OPERATION)),
                None => out.push(0),
            }
            out.extend(40_u64.to_le_bytes());
        }
        out.extend(1_u32.to_le_bytes());
        push_reference(&mut out, 9, typed.then_some(GROUP));
        out
    }

    fn read(bytes: &[u8]) -> Option<Located<bool>> {
        let types = [(8, (OPERATION, 2)), (9, (GROUP, 1))];
        let types = types.into_iter().collect::<StreamTypes<'_>>();
        let [start, end] = [START, bytes.len()].map(|at| u64::try_from(at).unwrap());
        read_extension(bytes, &types, start, end)
    }

    #[test]
    fn the_extension_reads_before_entries_of_each_reference_form() {
        let runs: [&[Option<u64>]; 3] = [&[], &[None], &[Some(8)]];
        for (properties, offset) in [(false, 26), (true, 30)] {
            for typed in [false, true] {
                for entries in runs {
                    for (stored, value) in [(0, false), (1, true)] {
                        let bytes = scope(properties, stored, entries, typed);
                        let read = read(&bytes).expect("an extension control");
                        assert_eq!((read.value, read.offset), (value, offset));
                    }
                }
            }
        }
    }

    #[test]
    fn an_extension_without_its_framing_stays_unread() {
        assert!(read(&scope(false, 2, &[Some(8)], true)).is_none());
        assert!(read(&scope(false, 1, &[Some(8), Some(8)], true)).is_none());
        assert!(read(&scope(false, 1, &[Some(9)], true)).is_none());
        let mut bytes = scope(false, 1, &[], true);
        bytes[START + 26] = 2;
        assert!(read(&bytes).is_none());
    }
}
