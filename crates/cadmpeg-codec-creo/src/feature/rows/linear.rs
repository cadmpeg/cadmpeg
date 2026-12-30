// SPDX-License-Identifier: Apache-2.0
//! Stored termination choices of positional linear section sweeps.

use super::FeatureRow;
use crate::feature::schema::SchemaClass;
use crate::psb;
use cadmpeg_core::bytes::find_in;
use cadmpeg_core::decode::View;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DepthChoice {
    Blind,
    Symmetric,
    ThroughAll,
}

pub(crate) fn depth_choice(rows: &[FeatureRow], feature_id: u32) -> Option<DepthChoice> {
    let mut choices = rows
        .iter()
        .filter(|row| row.feature_id == feature_id)
        .map(row_depth_choice);
    let first = choices.next()??;
    choices.all(|choice| choice == Some(first)).then_some(first)
}

pub(crate) fn is_linear(rows: &[FeatureRow], feature_id: u32) -> bool {
    rows.iter().any(|row| {
        row.feature_id == feature_id
            && matches!(
                row.root_schema_class,
                Some(SchemaClass::Cut | SchemaClass::Protrusion)
            )
            && row.feature_form() == Some(1)
    })
}

fn row_depth_choice(row: &FeatureRow) -> Option<DepthChoice> {
    const CHOICES: &[u8] = &[0x83, 0xdf, 0xf6, 0xe3];
    matches!(
        row.root_schema_class,
        Some(SchemaClass::Cut | SchemaClass::Protrusion)
    )
    .then_some(())?;
    (row.feature_form()? == 1).then_some(())?;
    let start = find_in(
        &row.body,
        CHOICES,
        row.schema_prefix_end()?,
        row.body.len().min(80),
    )?
    .checked_add(CHOICES.len())?;
    let mut view = View::over_retained(row.body.get(start..)?);
    let blend = choice_word(&mut view)?;
    let depth = choice_word(&mut view)?;
    let angle = choice_word(&mut view)?;
    (blend == 0 && angle == 0).then_some(())?;
    match depth {
        0x0004_1000 => Some(DepthChoice::Blind),
        0x1000_1000 => Some(DepthChoice::Symmetric),
        0x0010_1000 => Some(DepthChoice::ThroughAll),
        _ => None,
    }
}

fn choice_word(view: &mut View<'_>) -> Option<u32> {
    match view.unread().first()? {
        0xea => {
            view.skip(1)?;
            let [a, b, c] = view.array::<3>()?;
            Some((u32::from(a) << 16) | (u32::from(b) << 8) | u32::from(c))
        }
        0xeb => {
            view.skip(1)?;
            let [a, b, c, d] = view.array::<4>()?;
            Some((u32::from(a) << 24) | (u32::from(b) << 16) | (u32::from(c) << 8) | u32::from(d))
        }
        _ => {
            let (word, end) = psb::packed_compact_int(view.window(), view.position())?;
            view.seek(end)?;
            Some(word)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feature::rows::rows;
    use std::collections::BTreeSet;

    fn read(choice: &[u8]) -> Vec<FeatureRow> {
        let mut payload = b"#AllFeatur\n\x07\x90\x01\x00\xe6\xe3\xf6\x83\x95\xe1\x01\x00\xc1\x00\x00\x00\xe4\x04\x00\xe5\x10\x00\xe5\x00\x83\xdf\xf6\xe3\x00".to_vec();
        payload.extend_from_slice(choice);
        payload.extend_from_slice(b"\x00\xf6\xe3");
        rows(&payload, &BTreeSet::from([7]), 0)
    }

    #[test]
    fn allfeatur_linear_choices_preserve_termination_modes() {
        for (bytes, expected) in [
            (&b"\xc4\x10\x00"[..], DepthChoice::Blind),
            (&b"\xeb\x10\x00\x10\x00"[..], DepthChoice::Symmetric),
            (&b"\xd0\x10\x00"[..], DepthChoice::ThroughAll),
        ] {
            assert_eq!(depth_choice(&read(bytes), 7), Some(expected));
        }
    }

    #[test]
    fn allfeatur_unread_start_and_conflicting_rows_refuse_a_blind_choice() {
        assert_eq!(depth_choice(&read(b"\xc4\x08\x00"), 7), None);
        assert_eq!(depth_choice(&read(b"\xeb\x10"), 7), None);
        let mut conflicting = read(b"\xc4\x10\x00");
        conflicting.extend(read(b"\xd0\x10\x00"));
        assert_eq!(depth_choice(&conflicting, 7), None);
    }
}
