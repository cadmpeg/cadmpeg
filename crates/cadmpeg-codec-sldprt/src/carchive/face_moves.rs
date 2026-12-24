// SPDX-License-Identifier: Apache-2.0
//! The faces and the motion that a face move (`moMoveFace_c`) holds.

use super::reader::{Reader, Trace, WalkedEntity};

pub(super) const FACE_MOVE_CLASS: &str = "moMoveFace_c";
const FACE_CLASS: &str = "moCompFace_c";
const RECORD_CLASS: &str = "moPMarkRecord_c";

/// The bytes from the motion word to the first face: the motion, u16 `0`, the
/// reversal flag, u32 `1` and the u16 count of faces.
const LEAD: usize = 16;
/// The motion words.
const OFFSET: u32 = 0;
const TRANSLATION: u32 = 1;

/// The bytes that close the frame of a move: `03 02` and twelve zero bytes.
const FRAME_END: [u8; 14] = [3, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
/// The bytes from the rotation of the frame to that end.
const FRAME_BYTES: usize = 186;
/// Where the translation stands after the start of the rotation: nine f64 and
/// a u32.
const TRANSLATION_AT: usize = 76;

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
            let nested = reader.trace.get(index + 1..)?;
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
    let from = at.checked_sub(LEAD)?;
    let motion = reader.pu32(from).ok()?;
    let gap = reader.pu16(from + 4).ok()?;
    let reversed = reader.pu32(from + 6).ok()?;
    let one = reader.pu32(from + 10).ok()?;
    let count = reader.pu16(from + 14).ok()?;
    let fits = gap == 0 && reversed <= 1 && one == 1 && count > 0;
    fits.then_some((motion, reversed, usize::from(count)))
}

/// The translation in the frame that ends the object between `from` and
/// `end`, where the frame has the axes of the model.
fn translation(reader: &Reader<'_>, from: usize, end: usize) -> Option<[f64; 3]> {
    let bytes = reader.slice(from, end.checked_sub(from)?);
    let last = bytes
        .windows(FRAME_END.len())
        .rposition(|window| window == FRAME_END)?;
    let rotation = (from + last).checked_sub(FRAME_BYTES)?;
    for (index, row) in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        .concat()
        .into_iter()
        .enumerate()
    {
        if reader
            .pf64(rotation + 8 * index)
            .ok()?
            .total_cmp(&row)
            .is_ne()
        {
            return None;
        }
    }
    let mut delta = [0.0; 3];
    for (index, value) in delta.iter_mut().enumerate() {
        let read = reader.pf64(rotation + TRANSLATION_AT + 8 * index).ok()?;
        *value = Some(read).filter(|value| value.is_finite())?;
    }
    delta.iter().any(|value| value.abs() > 0.0).then_some(delta)
}

#[cfg(test)]
mod tests {
    use super::{moves, FaceMotion, FACE_CLASS, FACE_MOVE_CLASS, FRAME_END, RECORD_CLASS};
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
        bytes.extend(FRAME_END);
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
