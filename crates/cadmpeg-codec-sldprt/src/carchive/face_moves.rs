// SPDX-License-Identifier: Apache-2.0
//! The faces and the motion that a face move (`moMoveFace_c`) holds.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::reader::{Reader, Trace, WalkedEntity};
use crate::layout::{face_move_frame_tail as frame_tail, face_move_lead as move_lead};

pub(super) const FACE_MOVE_CLASS: &str = "moMoveFace_c";
const FACE_CLASS: &str = "moCompFace_c";
const RECORD_CLASS: &str = "moPMarkRecord_c";

/// The motion words.
const OFFSET: u32 = 0;
const TRANSLATION: u32 = 1;

/// How a face move moves its faces.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum FaceMotion {
    /// Along their normals, or against them.
    Offset { reversed: bool },
    /// By a vector along the axes of the model, in metres.
    Translation { delta_m: [f64; 3] },
}

/// One face move that the walk read.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FaceMove {
    /// The end of its object.
    pub(crate) end: usize,
    /// How it moves the faces, where that is read.
    pub(crate) motion: Option<FaceMotion>,
    /// The faces that it moves.
    pub(crate) faces: Vec<Option<WalkedEntity>>,
}

/// The face moves that the walk of `reader` read, in stream order.
pub(super) fn moves(reader: &Reader<'_>) -> Vec<FaceMove> {
    let read = reader.trace.iter().enumerate();
    read.filter(|(_, object)| &*object.class == FACE_MOVE_CLASS)
        .filter_map(|(index, object)| {
            let end = *reader.ends.get(&object.at)?;
            let nested = index
                .checked_add(1_usize)
                .and_then(|start| reader.trace.get(start..))?;
            let inside = nested.partition_point(|object| object.at < end);
            face_move(reader, nested.get(..inside)?, end)
        })
        .collect()
}

fn face_move(reader: &Reader<'_>, nested: &[Trace], end: usize) -> Option<FaceMove> {
    let record = nested
        .iter()
        .rposition(|object| &*object.class == RECORD_CLASS)?;
    let faces: Vec<_> = nested[record..]
        .iter()
        .filter(|object| &*object.class == FACE_CLASS)
        .collect();
    let (first, (motion, reversed, count)) = faces
        .iter()
        .enumerate()
        .find_map(|(first, face)| Some((first, lead(reader, face.at)?)))?;
    let moved = faces.get(first..first.checked_add(count)?)?;
    let motion = match motion {
        OFFSET => Some(FaceMotion::Offset {
            reversed: reversed == 1,
        }),
        TRANSLATION if reversed == 0 => {
            let from = nested.last().map_or(end, |object| object.at);
            translation(reader, from, end).map(|delta_m| FaceMotion::Translation { delta_m })
        }
        _ => None,
    };
    Some(FaceMove {
        end,
        motion,
        faces: moved.iter().map(|face| reader.component(face.at)).collect(),
    })
}

/// The motion word, the reversal flag and the count of faces before the face
/// at `at`.
fn lead(reader: &Reader<'_>, at: usize) -> Option<(u32, u32, usize)> {
    let from = at.checked_sub(move_lead::LEN)?;
    let motion = reader.pu32(from.checked_add(move_lead::MOTION)?).ok()?;
    let gap = reader.pu16(from.checked_add(move_lead::ZERO)?).ok()?;
    let reversed = reader.pu32(from.checked_add(move_lead::REVERSED)?).ok()?;
    let one = reader.pu32(from.checked_add(move_lead::ONE)?).ok()?;
    let count = reader.pu16(from.checked_add(move_lead::FACE_COUNT)?).ok()?;
    let fits =
        gap == move_lead::ZERO_VALUE && reversed <= 1 && one == move_lead::ONE_VALUE && count > 0;
    fits.then_some((motion, reversed, usize::from(count)))
}

/// The translation in the frame that ends the object between `from` and
/// `end`, where the frame has the axes of the model.
fn translation(reader: &Reader<'_>, from: usize, end: usize) -> Option<[f64; 3]> {
    let bytes = reader.slice(from, end.checked_sub(from)?);
    let last = bytes
        .windows(frame_tail::END_VALUE.len())
        .rposition(|window| window == frame_tail::END_VALUE)?;
    let rotation = from.checked_add(last)?.checked_sub(frame_tail::END)?;
    for (index, row) in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        .concat()
        .into_iter()
        .enumerate()
    {
        let at = rotation
            .checked_add(frame_tail::ROTATION)?
            .checked_add(8_usize.checked_mul(index)?)?;
        if reader.pf64(at).ok()?.total_cmp(&row).is_ne() {
            return None;
        }
    }
    let mut delta = [0.0; 3];
    for (index, value) in delta.iter_mut().enumerate() {
        let at = rotation
            .checked_add(frame_tail::TRANSLATION)?
            .checked_add(8_usize.checked_mul(index)?)?;
        let read = reader.pf64(at).ok()?;
        *value = Some(read).filter(|value| value.is_finite())?;
    }
    delta.iter().any(|value| value.abs() > 0.0).then_some(delta)
}

#[cfg(test)]
mod tests {
    use super::{frame_tail, moves, FaceMotion, FACE_CLASS, FACE_MOVE_CLASS, RECORD_CLASS};
    use crate::carchive::reader::Trace;
    use crate::test_support::carchive::read_with;

    /// The motion and the count of faces of a move with the words `motion` and
    /// `reversed` before `faces` faces, of which its count is `count`, and
    /// with `delta` in a frame whose rotation starts with `first`.
    fn read(
        [motion, reversed]: [u32; 2],
        [faces, count]: [u16; 2],
        first: f64,
        delta: [f64; 3],
    ) -> Option<(Option<FaceMotion>, usize)> {
        let mut bytes = motion.to_le_bytes().to_vec();
        bytes.extend([0; 2]);
        bytes.extend(reversed.to_le_bytes());
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend(count.to_le_bytes());
        let face = bytes.len();
        bytes.extend(vec![7; usize::from(faces)]);
        let rotation = [first, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
        bytes.extend(rotation.iter().flat_map(|value| value.to_le_bytes()));
        bytes.extend([0; 4]);
        bytes.extend(delta.iter().flat_map(|value| value.to_le_bytes()));
        bytes.extend([5; 86]);
        bytes.extend(frame_tail::END_VALUE);
        read_with(&bytes, None, |reader| {
            let object = |class: &str, at: usize| Trace {
                class: class.into(),
                body: at,
                at,
            };
            reader.trace = vec![object(FACE_MOVE_CLASS, 0), object(RECORD_CLASS, 1)];
            let faces = 0..usize::from(faces);
            let faces = faces.map(|index| object(FACE_CLASS, face + index));
            reader.trace.extend(faces);
            reader.ends.insert(0, bytes.len());
            let read = moves(reader).pop()?;
            Some((read.motion, read.faces.len()))
        })
    }

    #[test]
    fn a_face_move_states_an_offset_and_its_reversal() {
        for reversed in [0, 1] {
            let motion = FaceMotion::Offset {
                reversed: reversed == 1,
            };
            let read = read([0, reversed], [2, 2], 1.0, [0.0; 3]);
            assert_eq!(read, Some((Some(motion), 2)));
        }
        assert_eq!(read([0, 0], [1, 2], 1.0, [0.0; 3]), None);
    }

    #[test]
    fn a_face_move_states_a_translation_in_an_unturned_frame() {
        let delta_m = [0.003, 0.0, -0.001];
        let translation = FaceMotion::Translation { delta_m };
        assert_eq!(
            read([1, 0], [1, 1], 1.0, delta_m),
            Some((Some(translation), 1))
        );
        for (words, first, delta) in [
            ([1, 0], -1.0, delta_m),
            ([1, 0], 1.0, [0.0; 3]),
            ([2, 0], 1.0, delta_m),
        ] {
            assert_eq!(read(words, [1, 1], first, delta), Some((None, 1)));
        }
    }
}
