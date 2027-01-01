// SPDX-License-Identifier: Apache-2.0
//! The words that surface features and ribs write in their objects, and the
//! boxes of the pieces that a feature keeps.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::boundary::{self, BoundarySection};
use super::face_moves::{self, FaceMove, FACE_MOVE_CLASS};
use super::lofts::{self, LoftPart};
use super::reader::{Reader, Trace, WalkedFaceHop};
use super::surface_cuts::{self, SurfaceCut, SURFACE_CUT_CLASS};

/// What the closing words of one surface feature, or the words of a rib, state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum SurfaceWords {
    /// A knit (`moSewRefSurface_c`).
    Knit {
        /// Whether a closed result becomes a solid.
        solid: bool,
        /// Whether the entities of the result merge.
        merge: bool,
        /// The largest gap that the knit closes, in metres.
        tolerance_m: f64,
    },
    /// A face deletion (`moDelFace_c`): whether it closes the gap.
    Deletion { closes: bool },
    /// A surface offset (`moOffsetRefSurface_c`): whether it is reversed.
    Offset { reversed: bool },
    /// A thicken (`moThicken_c`): the words after its thickness.
    Thicken { side: u32, merge: u32 },
    /// A shell (`moShell_c`) whose closing bytes are zero.
    Shell,
    /// A ruled surface (`moRuledSrfFromEdge_c`).
    Ruled {
        /// How its lines leave the edges.
        kind: u32,
        /// Three words of options.
        options: [u32; 3],
        /// Whether the last entity that its object names is the one of its
        /// direction (`moDirectionSpec_c`).
        directed: bool,
    },
    /// A rib (`moRib_c`): its flag word.
    Rib { flags: u32 },
}

/// The box of one piece (`moBBoxCenterData_c`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PieceBox {
    /// Where the object stands.
    pub(crate) at: usize,
    /// The center of the box, in metres.
    pub(crate) center_m: [f64; 3],
    /// The `FACE_ID_2001` lists of the faces on the edges around the piece.
    pub(crate) faces: Vec<Vec<u32>>,
    /// The identities of the faces on those edges that have no such list.
    pub(crate) identities: Vec<WalkedFaceHop>,
    /// The number of the body of the result that the piece is part of.
    pub(crate) number: u32,
    /// How many pieces the list counts that this one starts.
    pub(crate) count: Option<u16>,
}

/// What the walk of one stream read of its surface features.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct WalkedSurfaces {
    /// The closing words of the features, each with the end of its object.
    pub(crate) words: Vec<(usize, SurfaceWords)>,
    /// The boxes of pieces, in stream order.
    pub(crate) boxes: Vec<PieceBox>,
    /// The face moves, in stream order.
    pub(crate) moves: Vec<FaceMove>,
    /// The cuts by a surface, in stream order.
    pub(crate) cuts: Vec<SurfaceCut>,
    /// The sections of boundary features, in stream order.
    pub(crate) sections: Vec<BoundarySection>,
    /// The objects that can be parts of lofts, in stream order.
    pub(crate) loft_parts: Vec<LoftPart>,
}

/// What the walk of `reader` read of the surface features.
pub(super) fn surfaces(reader: &Reader<'_>) -> WalkedSurfaces {
    WalkedSurfaces {
        words: closings(reader),
        boxes: boxes(reader),
        moves: face_moves::moves(reader),
        cuts: surface_cuts::cuts(reader),
        sections: boundary::sections(reader),
        loft_parts: lofts::parts(reader),
    }
}

const KNIT_CLASS: &str = "moSewRefSurface_c";
const DELETION_CLASS: &str = "moDelFace_c";
const OFFSET_CLASS: &str = "moOffsetRefSurface_c";
const THICKEN_CLASS: &str = "moThicken_c";
/// The class of the list of the surfaces that a thicken thickens.
const LIST_CLASS: &str = "suObList";
const SHELL_CLASS: &str = "moShell_c";
/// The class of the last object of a display dimension.
const HANDLE_CLASS: &str = "moFavoriteHandle_c";
/// The zero bytes after the display dimension of a shell.
const SHELL_ZEROS: usize = 48;
const RULED_CLASS: &str = "moRuledSrfFromEdge_c";
const DIRECTION_CLASS: &str = "moDirectionSpec_c";
const RIB_CLASS: &str = "moRib_c";
/// The class of the thickness dimension of a rib.
const THICKNESS_CLASS: &str = "moDisplayDistanceDim_c";
/// The classes whose objects are read up to their ends.
pub(super) const CLOSED_CLASSES: &[&str] = &[
    KNIT_CLASS,
    DELETION_CLASS,
    OFFSET_CLASS,
    THICKEN_CLASS,
    FACE_MOVE_CLASS,
    SHELL_CLASS,
    SURFACE_CUT_CLASS,
    RULED_CLASS,
    RIB_CLASS,
];
/// The largest error in the length of the unit direction of a ruled surface.
const EPS_RULED_DIRECTION: f64 = 1e-9;
/// The kinds of a ruled surface.
const RULED_KINDS: u32 = 5;
/// The class of the arrays after the words of a face deletion.
const ARRAY_CLASS: &str = "su_CDWordArray";
/// The words of a knit before its three f64.
const KNIT_WORDS: usize = 7;
/// The bytes from the closing word of a face deletion to its array count.
const DELETION_WORDS: usize = 16;

/// The closing words that the walk of `reader` read, each with the end of its
/// object.
fn closings(reader: &Reader<'_>) -> Vec<(usize, SurfaceWords)> {
    let read = reader.trace.iter().enumerate();
    read.filter_map(|(index, object)| {
        let end = *reader.ends.get(&object.at)?;
        let nested = index
            .checked_add(1_usize)
            .and_then(|start| reader.trace.get(start..))
            .unwrap_or_default();
        let words = match &*object.class {
            KNIT_CLASS => knit(reader, end),
            DELETION_CLASS => deletion(reader, nested, end),
            OFFSET_CLASS => offset(reader, end),
            THICKEN_CLASS => thicken(reader, nested, end),
            SHELL_CLASS => shell(reader, nested, end),
            RULED_CLASS => ruled(reader, nested, end),
            RIB_CLASS => rib(reader, nested, end),
            _ => None,
        };
        Some((end, words?))
    })
    .collect()
}

/// Seven u32 and three f64 end a knit: `0`, the solid flag, `0`, the solid
/// flag, a word, the merge flag, `1`, the tolerance and the range of gaps.
fn knit(reader: &Reader<'_>, end: usize) -> Option<SurfaceWords> {
    let gaps = end.checked_sub(24)?;
    let words = gaps.checked_sub(4_usize.checked_mul(KNIT_WORDS)?)?;
    let word = |index: usize| {
        reader
            .pu32(words.checked_add(4_usize.checked_mul(index)?)?)
            .ok()
    };
    let [solid, again, merge] = [word(1)?, word(3)?, word(5)?];
    let gap = |index: usize| {
        reader
            .pf64(gaps.checked_add(8_usize.checked_mul(index)?)?)
            .ok()
    };
    let (tolerance_m, least, most) = (gap(0)?, gap(1)?, gap(2)?);
    let fits = [word(0)?, word(2)?, word(6)?] == [0, 0, 1]
        && solid == again
        && solid <= 1
        && merge <= 1
        && least > 0.0
        && (least..=most).contains(&tolerance_m);
    fits.then_some(SurfaceWords::Knit {
        solid: solid == 1,
        merge: merge == 1,
        tolerance_m,
    })
}

/// Four u32 and a u16 count of arrays end a face deletion: the closing flag,
/// `2`, `0` and a flag.
fn deletion(reader: &Reader<'_>, nested: &[Trace], end: usize) -> Option<SurfaceWords> {
    let inside = nested.iter().take_while(|object| object.at < end);
    let mut arrays = inside.filter(|object| &*object.class == ARRAY_CLASS);
    let first = arrays.next().map(|array| array.at);
    let count = first.unwrap_or(end).checked_sub(2)?;
    let stated = usize::from(reader.pu16(count).ok()?);
    let words = count.checked_sub(DELETION_WORDS)?;
    let word = |index: usize| {
        reader
            .pu32(words.checked_add(4_usize.checked_mul(index)?)?)
            .ok()
    };
    let closes = word(0)?;
    let fits = closes <= 1
        && [word(1)?, word(2)?] == [2, 0]
        && word(3)? <= 1
        && Some(stated) == usize::from(first.is_some()).checked_add(arrays.count());
    fits.then_some(SurfaceWords::Deletion {
        closes: closes == 1,
    })
}

/// u32 `0` and the direction flag end a surface offset.
fn offset(reader: &Reader<'_>, end: usize) -> Option<SurfaceWords> {
    let word = |back: usize| reader.pu32(end.checked_sub(back)?).ok();
    let reversed = word(4)?;
    (word(8)? == 0 && reversed <= 1).then_some(SurfaceWords::Offset {
        reversed: reversed == 1,
    })
}

/// The f64 thickness, the side and the merge word of a thicken stand before the
/// list of its surfaces.
fn thicken(reader: &Reader<'_>, nested: &[Trace], end: usize) -> Option<SurfaceWords> {
    let mut inside = nested.iter().take_while(|object| object.at < end);
    let list = inside.find(|object| &*object.class == LIST_CLASS)?.at;
    let word = |back: usize| reader.pu32(list.checked_sub(back)?).ok();
    let thickness = reader.pf64(list.checked_sub(16)?).ok()?;
    let (side, merge) = (word(8)?, word(4)?);
    (thickness > 0.0 && thickness.is_finite() && side <= 2 && merge <= 1)
        .then_some(SurfaceWords::Thicken { side, merge })
}

/// Zero bytes end the display dimension of a shell before the next object, or
/// before the end of the shell.
fn shell(reader: &Reader<'_>, nested: &[Trace], end: usize) -> Option<SurfaceWords> {
    let inside = nested.partition_point(|object| object.at < end);
    let inside = nested.get(..inside)?;
    let handle = inside
        .iter()
        .rposition(|object| &*object.class == HANDLE_CLASS)?;
    let next = handle
        .checked_add(1_usize)
        .and_then(|next| inside.get(next))
        .map_or(end, |object| object.at);
    let from = next.checked_sub(SHELL_ZEROS)?;
    let after = inside.get(handle)?.body <= from;
    (after && reader.zeros(from, SHELL_ZEROS)).then_some(SurfaceWords::Shell)
}

/// Four bytes of options, a zero byte, the u32 kind, the f64 angle, a u32 option, a unit
/// direction and a u32 option end a ruled surface.
fn ruled(reader: &Reader<'_>, nested: &[Trace], end: usize) -> Option<SurfaceWords> {
    let word = |back: usize| reader.pu32(end.checked_sub(back)?).ok();
    let axis = |back: usize| reader.pf64(end.checked_sub(back)?).ok();
    let options = [word(49)?, word(32)?, word(4)?];
    let kind = word(44)?;
    let [flags, others @ ..] = options;
    let fits = kind < RULED_KINDS
        && flags.to_le_bytes().iter().all(|flag| *flag <= 1)
        && others.iter().all(|word| *word <= 1)
        && crate::axis_tail::unit_direction_within(
            [axis(28)?, axis(20)?, axis(12)?],
            2.0 * EPS_RULED_DIRECTION,
        )
        .is_some();
    fits.then_some(SurfaceWords::Ruled {
        kind,
        options,
        directed: ends_with_direction(reader, nested, end),
    })
}

/// Whether the object before `end`, which holds the objects `nested`, has one direction, and one
/// entity stands after the start of that direction.
fn ends_with_direction(reader: &Reader<'_>, nested: &[Trace], end: usize) -> bool {
    let inside = nested.iter().take_while(|object| object.at < end);
    let mut directions = inside.filter(|object| &*object.class == DIRECTION_CLASS);
    let (Some(direction), None) = (directions.next(), directions.next()) else {
        return false;
    };
    reader.entities_in(direction.at..end).len() == 1
}

/// A flag word and the u32 number of a line of the profile stand before the
/// first dimension of a rib, its thickness.
fn rib(reader: &Reader<'_>, nested: &[Trace], end: usize) -> Option<SurfaceWords> {
    let mut inside = nested.iter().take_while(|object| object.at < end);
    let thickness = inside.find(|object| &*object.class == THICKNESS_CLASS)?;
    let flags = reader.pu32(thickness.at.checked_sub(8)?).ok()?;
    Some(SurfaceWords::Rib { flags })
}

/// The objects that hold one piece of a list; the second form can write the piece to a file.
const CHOOSER_CLASSES: [&str; 2] = [
    "moPerBodyChooserData_c",
    "moPerBodyChooserDataWithFileName_c",
];

/// The boxes of pieces that the walk of `reader` read, in stream order: u32
/// `1`, the center, a size and the number of a body of the result. The u16
/// before the chooser of the first piece of a list counts the pieces, and u16
/// `0` stands before the chooser of each other piece. The chooser holds the
/// edges around the piece, each with its face.
fn boxes(reader: &Reader<'_>) -> Vec<PieceBox> {
    let mut count = None;
    let mut chooser = 0;
    reader
        .trace
        .iter()
        .filter_map(|object| {
            if CHOOSER_CLASSES.contains(&&*object.class) {
                let lead = object.at.checked_sub(2).and_then(|at| reader.pu16(at).ok());
                count = lead.filter(|count| *count > 0);
                chooser = object.at;
            }
            if &*object.class != "moBBoxCenterData_c" {
                return None;
            }
            let value = |index: usize| {
                let offset = object
                    .body
                    .checked_add(4_usize)?
                    .checked_add(8_usize.checked_mul(index)?)?;
                let value = reader.pf64(offset).ok();
                value.filter(|value| value.is_finite())
            };
            Some(PieceBox {
                at: object.at,
                center_m: [value(0)?, value(1)?, value(2)?],
                faces: reader.faces_in(chooser..object.at),
                identities: reader.unlisted_faces_in(chooser..object.at),
                number: reader.pu32(object.body.checked_add(36_usize)?).ok()?,
                count: count.take(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        deletion, knit, offset, rib, ruled, shell, surfaces, thicken, PieceBox, SurfaceWords,
        ARRAY_CLASS, CHOOSER_CLASSES, DIRECTION_CLASS, HANDLE_CLASS,
    };
    use crate::carchive::reader::{Trace, WalkedFaceHop};
    use crate::test_support::carchive::read_with;

    fn words(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|word| word.to_le_bytes()).collect()
    }

    fn knit_end(values: [u32; 7], gaps: [f64; 3]) -> Option<SurfaceWords> {
        let mut bytes = words(&values);
        bytes.extend(gaps.iter().flat_map(|gap| gap.to_le_bytes()));
        read_with(&bytes, None, |reader| knit(reader, bytes.len()))
    }

    #[test]
    fn a_knit_ends_with_its_flags_and_its_gap() {
        let range = [4.0e-6, 2.5e-6, 1.0e-4];
        for (values, solid, merge) in [
            ([0, 1, 0, 1, 0, 1, 1], true, true),
            ([0, 0, 0, 0, 1, 0, 1], false, false),
        ] {
            let stated = SurfaceWords::Knit {
                solid,
                merge,
                tolerance_m: 4.0e-6,
            };
            assert_eq!(knit_end(values, range), Some(stated));
        }
        assert_eq!(knit_end([0, 1, 0, 0, 0, 1, 1], range), None);
        assert_eq!(knit_end([0, 0, 0, 0, 0, 0, 1], [1.0, 2.5e-6, 1.0e-4]), None);
    }

    #[test]
    fn a_face_deletion_states_its_gap_before_its_arrays() {
        for (closes, arrays) in [(1, 0), (0, 2)] {
            let mut bytes = words(&[closes, 2, 0, 0]);
            bytes.extend(u16::try_from(arrays).unwrap().to_le_bytes());
            let first = bytes.len();
            bytes.extend(vec![9; 8 * arrays]);
            let nested: Vec<_> = (0..arrays)
                .map(|index| Trace {
                    class: ARRAY_CLASS.into(),
                    body: first + 8 * index + 2,
                    at: first + 8 * index,
                })
                .collect();
            let read = |nested: &[Trace]| {
                read_with(&bytes, None, |reader| deletion(reader, nested, bytes.len()))
            };
            let stated = SurfaceWords::Deletion {
                closes: closes == 1,
            };
            assert_eq!(read(&nested), Some(stated));
            if arrays > 0 {
                assert_eq!(read(&nested[..1]), None);
            }
        }
    }

    #[test]
    fn the_words_of_a_thicken_stand_before_its_surfaces() {
        let read = |thickness: f64, side: u32, merge: u32| {
            let mut bytes = thickness.to_le_bytes().to_vec();
            bytes.extend(words(&[side, merge, 0]));
            let trace = [Trace {
                class: "suObList".into(),
                body: 18,
                at: 16,
            }];
            read_with(&bytes, None, |reader| thicken(reader, &trace, bytes.len()))
        };
        let stated = SurfaceWords::Thicken { side: 1, merge: 1 };
        assert_eq!(read(0.003, 1, 1), Some(stated));
        assert_eq!(read(0.0, 1, 1), None);
        assert_eq!(read(0.003, 3, 1), None);
    }

    #[test]
    fn a_ruled_surface_ends_with_its_kind_and_its_options() {
        let end = |kind: u32, x: f64, options: [u32; 3]| {
            let mut bytes = words(&[options[0]]);
            bytes.push(0);
            bytes.extend(words(&[kind]));
            bytes.extend(0.25_f64.to_le_bytes());
            bytes.extend(words(&[options[1]]));
            bytes.extend([x, 0.0, 0.0].iter().flat_map(|value| value.to_le_bytes()));
            bytes.extend(words(&[options[2]]));
            read_with(&bytes, None, |reader| ruled(reader, &[], bytes.len()))
        };
        let options = [1, 0, 1];
        let ruled = |kind, options| SurfaceWords::Ruled {
            kind,
            options,
            directed: false,
        };
        let stated = ruled(3, options);
        assert_eq!(end(3, 1.0, options), Some(stated));
        // Another byte of the first four.
        let options = [0x0100_0000, 0, 1];
        let stated = ruled(0, options);
        assert_eq!(end(0, 1.0, options), Some(stated));
        assert_eq!(end(0, 1.0, [2, 0, 1]), None);
        assert_eq!(end(5, 1.0, options), None);
        assert_eq!(end(3, 0.5, options), None);
        assert_eq!(end(3, 1.0, [1, 2, 1]), None);
    }

    #[test]
    fn a_direction_names_the_one_entity_after_its_start() {
        let direction = |at| Trace {
            class: DIRECTION_CLASS.into(),
            body: at,
            at,
        };
        let directed = |nested: &[Trace], entities: &[usize]| {
            read_with(&[0; 60], None, |reader| {
                let entities = entities.iter().map(|end| (*end, None));
                reader.entity_reads = entities.collect();
                super::ends_with_direction(reader, nested, 60)
            })
        };
        assert!(directed(&[direction(20)], &[10, 30]));
        assert!(!directed(&[direction(20)], &[10, 20]));
        assert!(!directed(&[direction(20)], &[10, 30, 40]));
        assert!(!directed(&[], &[10, 30]));
        assert!(!directed(&[direction(20), direction(35)], &[10, 40]));
    }

    #[test]
    fn the_flags_of_a_rib_stand_before_its_first_dimension() {
        let bytes = words(&[0, 0x172, 1, 0, 0]);
        let trace = [
            (12, "moDisplayDistanceDim_c"),
            (16, "moDisplayDistanceDim_c"),
        ];
        let trace = trace.map(|(at, class)| Trace {
            class: class.into(),
            body: at + 2,
            at,
        });
        read_with(&bytes, None, |reader| {
            let stated = SurfaceWords::Rib { flags: 0x172 };
            assert_eq!(rib(reader, &trace, bytes.len()), Some(stated));
            assert_eq!(rib(reader, &trace, 12), None);
        });
    }

    #[test]
    fn a_surface_offset_ends_with_its_reversal_flag() {
        for (values, reversed) in [([0, 1], Some(true)), ([0, 0], Some(false)), ([1, 1], None)] {
            let bytes = words(&values);
            let read = read_with(&bytes, None, |reader| offset(reader, bytes.len()));
            let stated = reversed.map(|reversed| SurfaceWords::Offset { reversed });
            assert_eq!(read, stated);
        }
    }

    #[test]
    fn a_shell_has_zero_bytes_after_its_thickness() {
        for (zeros, plain) in [(48, true), (47, false)] {
            let mut bytes = vec![7; 2];
            bytes.extend(vec![0; zeros]);
            let nested = [Trace {
                class: HANDLE_CLASS.into(),
                body: 1,
                at: 0,
            }];
            let read = read_with(&bytes, None, |reader| shell(reader, &nested, bytes.len()));
            assert_eq!(read, plain.then_some(SurfaceWords::Shell));
        }
    }

    #[test]
    fn a_box_states_its_center_its_number_and_the_faces_of_its_edges() {
        let mut bytes = vec![3, 0];
        bytes.extend(words(&[1]));
        bytes.extend(
            [0.1, 0.2, 0.3, 5.0_f64]
                .iter()
                .flat_map(|value| value.to_le_bytes()),
        );
        bytes.extend(words(&[2]));
        let read = CHOOSER_CLASSES.map(|chooser| {
            read_with(&bytes, None, |reader| {
                for (class, at) in [(chooser, 2), ("moBBoxCenterData_c", 4)] {
                    reader.trace.push(Trace {
                        class: class.into(),
                        body: 2,
                        at,
                    });
                }
                // Hops before the chooser, in it, and in the object after the box.
                for (at, entity) in [(2, 8), (4, 9), (5, 7)] {
                    reader.p = at;
                    let own = u32::to_le_bytes(entity).to_vec();
                    reader.note_id_rep("moFromSktEntSurfIdRep_c", 12, 34, own);
                    reader.note_id_rep("moTopEdgeIdRep_c", 12, 34, Vec::new());
                    reader.note_id_rep("moPLineSurfIdRep_c", entity, 34, vec![1]);
                }
                surfaces(reader)
            })
        });
        let piece = PieceBox {
            at: 4,
            center_m: [0.1, 0.2, 0.3],
            faces: vec![vec![74, 12, 34, 0, 9]],
            // The identity has no list.
            identities: vec![WalkedFaceHop {
                class: "moPLineSurfIdRep_c".into(),
                fid: 9,
                ts: 34,
                own: vec![1],
                wraps: None,
            }],
            number: 2,
            count: Some(3),
        };
        for read in read {
            assert_eq!((read.boxes, read.words), (vec![piece.clone()], Vec::new()));
        }
    }
}
