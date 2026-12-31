// SPDX-License-Identifier: Apache-2.0
//! The records that an edit changed, with the proof that it changed only the
//! fields that a patch writes.

use std::collections::BTreeMap;

/// Why a patch cannot write the edit of an arena.
#[derive(Debug, PartialEq, Eq)]
pub enum UnwritableEdit<K, E> {
    /// The edit adds or removes a record.
    Records,
    /// The edit changes a field of this record that the patch does not write.
    Field(K),
    /// The source's value of a writable field cannot be put back.
    Restore(E),
}

/// The records that an edit changed, each as its key, the source's record and
/// the edited record.
pub type EditedRecords<'a, K, T> = Vec<(K, &'a T, &'a T)>;

/// The records of `after` that differ from the record of `before` with the
/// same key.
///
/// `restore` puts the source's value back into every field that the patch
/// writes. A record that still differs then has an edit that the patch would
/// lose, also in a field that `restore` does not know.
///
/// # Errors
///
/// Refuses an edit that the patch cannot write.
pub fn edited_records<'a, T, K, E>(
    before: &'a [T],
    after: &'a [T],
    key: impl Fn(&'a T) -> K,
    restore: impl Fn(&mut T, &T) -> Result<(), E>,
) -> Result<EditedRecords<'a, K, T>, UnwritableEdit<K, E>>
where
    T: Clone + PartialEq,
    K: Ord,
{
    if before.iter().map(&key).eq(after.iter().map(&key)) {
        return edited(before.iter().zip(after), key, restore);
    }
    // The first record of a repeated key wins, as in the diff.
    let [before, after] = [before, after].map(|records| {
        records
            .iter()
            .rev()
            .map(|record| (key(record), record))
            .collect::<BTreeMap<_, _>>()
    });
    if before.keys().ne(after.keys()) {
        return Err(UnwritableEdit::Records);
    }
    edited(before.into_values().zip(after.into_values()), key, restore)
}

fn edited<'a, T, K, E>(
    pairs: impl Iterator<Item = (&'a T, &'a T)>,
    key: impl Fn(&'a T) -> K,
    restore: impl Fn(&mut T, &T) -> Result<(), E>,
) -> Result<EditedRecords<'a, K, T>, UnwritableEdit<K, E>>
where
    T: Clone + PartialEq,
{
    let mut edited = Vec::new();
    for (before, after) in pairs.filter(|(before, after)| before != after) {
        let mut rest = after.clone();
        restore(&mut rest, before).map_err(UnwritableEdit::Restore)?;
        if rest != *before {
            return Err(UnwritableEdit::Field(key(after)));
        }
        edited.push((key(after), before, after));
    }
    Ok(edited)
}

#[cfg(test)]
mod tests {
    use super::{edited_records, EditedRecords, UnwritableEdit};
    use std::convert::Infallible;

    #[derive(Debug, Clone, PartialEq)]
    struct Record {
        id: u32,
        colour: &'static str,
        width: f64,
    }

    fn record(id: u32, colour: &'static str, width: f64) -> Record {
        Record { id, colour, width }
    }

    fn colours<'a>(
        before: &'a [Record],
        after: &'a [Record],
    ) -> Result<EditedRecords<'a, u32, Record>, UnwritableEdit<u32, Infallible>> {
        edited_records(
            before,
            after,
            |record| record.id,
            |rest, before| {
                rest.colour = before.colour;
                Ok(())
            },
        )
    }

    #[test]
    fn only_the_records_with_a_written_edit_come_back() {
        let before = [record(1, "red", 1.0), record(2, "red", 2.0)];
        let after = [record(1, "red", 1.0), record(2, "blue", 2.0)];
        assert_eq!(
            colours(&before, &after),
            Ok(vec![(2, &before[1], &after[1])])
        );
        let reordered = [after[1].clone(), after[0].clone()];
        assert_eq!(
            colours(&before, &reordered),
            Ok(vec![(2, &before[1], &reordered[0])])
        );
    }

    #[test]
    fn an_edit_that_the_patch_would_lose_is_refused() {
        let before = [record(1, "red", 1.0), record(2, "red", 2.0)];
        assert_eq!(
            colours(&before, &[record(1, "red", 1.0), record(2, "blue", 3.0)]),
            Err(UnwritableEdit::Field(2))
        );
        assert_eq!(colours(&before, &before[..1]), Err(UnwritableEdit::Records));
        assert_eq!(
            colours(&before, &[record(1, "red", 1.0), record(3, "red", 2.0)]),
            Err(UnwritableEdit::Records)
        );
    }

    #[test]
    fn the_first_record_of_a_repeated_key_holds_the_edit() {
        let before = [
            record(1, "red", 1.0),
            record(1, "blue", 1.0),
            record(2, "red", 2.0),
        ];
        let after = [
            record(2, "red", 2.0),
            record(1, "green", 1.0),
            record(1, "blue", 1.0),
        ];
        assert_eq!(
            colours(&before, &after),
            Ok(vec![(1, &before[0], &after[1])])
        );
    }
}
