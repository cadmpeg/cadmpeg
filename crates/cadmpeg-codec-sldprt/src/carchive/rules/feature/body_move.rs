// SPDX-License-Identifier: Apache-2.0
//! The transform block of a move or copy of bodies (`moMoveCopyBodyData_c`).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::carchive::reader::{BodyMotion, Reader, TurnReference, WalkedBodyMove, WalkedMate, V};
use crate::layout::body_move_transform as block;
use cadmpeg_core::decode::View;

/// How far a row of the stored rotation can lie from a unit row at right angles
/// to the others.
const EPS_ROTATION: f64 = 1.0e-6;

/// Keep the transform block at `at` of the move or copy whose data starts at
/// `data`, where its fields hold what they must. `reference` is the point or the
/// line of the turn that the data names, and `bodies` the number of bodies in its list.
pub(super) fn note(
    reader: &mut Reader<'_>,
    data: usize,
    at: usize,
    reference: Option<TurnReference>,
    bodies: u16,
) {
    if let Some(motion) = motion(reader, at, reference) {
        let mates = mates(reader, data);
        let motion = BodyMotion {
            bodies,
            mates,
            ..motion
        };
        reader.body_moves.push(WalkedBodyMove { at: data, motion });
    }
}

/// The class prefix of a mate.
const MATE: &str = "moMate";
/// The class suffix of a reference.
const REFERENCE: &str = "Ref_w";
/// The classes that a mate holds.
const MATE_DATA: [&str; 2] = ["moMateAnalysisData_c", "moMateEntityHelpData_c"];

/// The mates that stand in the object of the move or copy before its data at `data`.
fn mates(reader: &Reader<'_>, data: usize) -> Vec<WalkedMate> {
    let mut open = reader.open.iter().rev();
    let Some((_, owner)) = open.find(|(class, _)| &**class == "moMoveCopyBody_c") else {
        return Vec::new();
    };
    let Some(after_owner) = owner.checked_add(1) else {
        return Vec::new();
    };
    let mut mates = Vec::<WalkedMate>::new();
    let mut inside = *owner;
    let held = reader.trace.iter();
    for object in held.filter(|object| (after_owner..data).contains(&object.at)) {
        if object.at < inside {
            continue;
        }
        if object.class.starts_with(MATE) && !MATE_DATA.contains(&&*object.class) {
            mates.push(WalkedMate {
                class: object.class.to_string(),
                number: reader.feature_numbers.get(&object.at).copied(),
                alignment: None,
                entities: Vec::new(),
            });
        } else if object.class.ends_with(REFERENCE) {
            let entity = reader.component(object.body);
            if let Some(mate) = mates.last_mut() {
                mate.entities.push((object.class.to_string(), entity));
            }
            inside = reader.ends.get(&object.at).copied().unwrap_or(inside);
        }
    }
    // The mates were read last, and each kept the flag bytes that start with its alignment.
    let read = reader.mates.len().checked_sub(mates.len());
    let read = read.and_then(|first| reader.mates.get(first..));
    for (mate, read) in mates.iter_mut().zip(read.unwrap_or_default()) {
        if read.get("class").as_str() == Some(mate.class.as_str()) {
            if let V::Bytes(flags) = read.get("flags") {
                mate.alignment = View::u16_le_at(flags, 0);
            }
        }
    }
    mates
}

fn motion(reader: &Reader<'_>, at: usize, reference: Option<TurnReference>) -> Option<BodyMotion> {
    let triple = |offset: usize| {
        let value = |index: usize| {
            let byte_off = 8_usize.checked_mul(index)?;
            let pos = at.checked_add(offset)?.checked_add(byte_off)?;
            let value = reader.pf64(pos).ok()?;
            value.is_finite().then_some(value)
        };
        Some([value(0)?, value(1)?, value(2)?])
    };
    let rotation = [
        triple(block::ROTATION)?,
        triple(block::ROTATION.checked_add(24)?)?,
        triple(block::ROTATION.checked_add(48)?)?,
    ];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let square = (0..3).all(|row| {
        (0..3).all(|other| {
            let unit = f64::from(u8::from(row == other));
            (dot(rotation[row], rotation[other]) - unit).abs() <= EPS_ROTATION
        })
    });
    let fixed = reader.pf64(at.checked_add(block::UNIT)?).ok()? == block::UNIT_VALUE
        && reader.eq(at.checked_add(block::ZEROS)?, &block::ZEROS_VALUE)
        && reader.eq(at.checked_add(block::ZERO)?, &block::ZERO_VALUE);
    if !square || !fixed {
        return None;
    }
    let count = reader.pu32(at.checked_add(block::COPIES)?).ok()?;
    let copies = match reader.pu32(at.checked_add(block::COPY)?).ok()? {
        0 => None,
        1 => Some(count),
        _ => return None,
    };
    Some(BodyMotion {
        rotation,
        shift_m: triple(block::SHIFT)?,
        center_m: triple(block::CENTER)?,
        angles: triple(block::ANGLES)?,
        delta_m: triple(block::DELTA)?,
        copies,
        reference,
        bodies: 0,
        mates: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::{block, mates, motion};
    use crate::carchive::reader::{BodyMotion, Trace, WalkedEntity, V};
    use crate::test_support::carchive::read_with;

    fn stream(edit: impl FnOnce(&mut Vec<u8>)) -> Option<BodyMotion> {
        let mut bytes = vec![0; block::LEN];
        let mut put = |at: usize, values: &[f64]| {
            for (index, value) in values.iter().enumerate() {
                bytes[at + 8 * index..][..8].copy_from_slice(&value.to_le_bytes());
            }
        };
        // A quarter turn about z through (1, 0, 0), then a move along z.
        put(
            block::ROTATION,
            &[0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0],
        );
        put(block::SHIFT, &[1.0, -1.0, 0.5]);
        put(block::UNIT, &[1.0]);
        put(block::CENTER, &[1.0, 0.0, 0.0]);
        put(block::ANGLES, &[0.0, 0.0, std::f64::consts::FRAC_PI_2]);
        put(block::DELTA, &[0.0, 0.0, 0.5]);
        bytes[block::COPY] = 1;
        bytes[block::COPIES] = 3;
        edit(&mut bytes);
        read_with(&bytes, None, |reader| motion(reader, 0, None))
    }

    #[test]
    fn a_transform_block_holds_the_turn_the_shift_and_the_copies() {
        let read = stream(|_| {}).expect("the block");
        assert_eq!(read.rotation[0], [0.0, 1.0, 0.0]);
        assert_eq!(read.shift_m, [1.0, -1.0, 0.5]);
        assert_eq!(read.center_m, [1.0, 0.0, 0.0]);
        assert_eq!(read.angles, [0.0, 0.0, std::f64::consts::FRAC_PI_2]);
        assert_eq!(read.delta_m, [0.0, 0.0, 0.5]);
        assert_eq!(read.copies, Some(3));
        let moved = stream(|bytes| bytes[block::COPY] = 0).expect("the block");
        assert_eq!(moved.copies, None);
    }

    /// The mates stand between the start of the move and its data. A reference inside another one
    /// is not that of the mate.
    #[test]
    fn a_move_holds_the_mates_before_its_data() {
        let objects = [
            ("moMoveCopyBody_c", 10, 90),
            ("moMateCoincident", 20, 50),
            ("moPlaneRef_w", 30, 40),
            ("moSketchExtRef_w", 34, 36),
            ("moPlaneRef_w", 40, 48),
            ("moMateAnalysisData_c", 48, 50),
            ("moMateConcentric", 50, 80),
            ("moCylinderRef_w", 60, 70),
            ("moMoveCopyBodyData_c", 80, 90),
        ];
        let read = read_with(&[0; 100], None, |reader| {
            for (class, at, end) in objects {
                let body = at + 2;
                reader.trace.push(Trace {
                    class: class.into(),
                    body,
                    at,
                });
                reader.ends.insert(at, end);
                if class.ends_with("Ref_w") {
                    let datum = u32::try_from(at).unwrap();
                    reader
                        .entities
                        .insert(body, Some(WalkedEntity::Datum(datum)));
                }
            }
            for (class, flags) in [
                ("moMateParallel", [7, 0, 1, 0, 0]),
                ("moMateCoincident", [2, 0, 1, 0, 0]),
                ("moMateConcentric", [1, 0, 1, 0, 0]),
            ] {
                reader.mates.push(V::map([
                    ("class", V::from(class)),
                    ("flags", V::Bytes(flags.to_vec())),
                ]));
            }
            reader.feature_numbers.insert(50, 2198);
            reader.open = vec![("moMoveCopyBody_c".into(), 10)];
            let held = mates(reader, 80);
            reader.open.clear();
            assert!(mates(reader, 80).is_empty());
            held
        });
        let read = read.iter().map(|mate| {
            let entities = mate.entities.iter();
            let entities = entities.map(|(class, entity)| (class.as_str(), entity.clone()));
            let entities = entities.collect::<Vec<_>>();
            (mate.class.as_str(), mate.number, mate.alignment, entities)
        });
        let datum = |at| Some(WalkedEntity::Datum(at));
        assert_eq!(
            read.collect::<Vec<_>>(),
            [
                (
                    "moMateCoincident",
                    None,
                    Some(2),
                    vec![("moPlaneRef_w", datum(30)), ("moPlaneRef_w", datum(40))]
                ),
                (
                    "moMateConcentric",
                    Some(2198),
                    Some(1),
                    vec![("moCylinderRef_w", datum(60))]
                ),
            ]
        );
    }

    #[test]
    fn a_block_whose_fields_do_not_hold_is_none() {
        for at in [block::COPY, block::ZEROS, block::ZERO, block::UNIT + 6] {
            assert_eq!(stream(|bytes| bytes[at] = 2), None, "{at}");
        }
        let skewed = stream(|bytes| {
            bytes[block::ROTATION..][..8].copy_from_slice(&0.5_f64.to_le_bytes());
        });
        assert_eq!(skewed, None);
    }
}
