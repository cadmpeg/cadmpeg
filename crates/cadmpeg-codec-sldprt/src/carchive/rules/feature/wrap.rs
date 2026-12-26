// SPDX-License-Identifier: Apache-2.0
//! The depth, the kind and the face of a wrap (`moEmboss_c`).

use super::framedfeature;
use crate::carchive::reader::{Reader, Res, WalkedEntity, WalkedWrap, V};
use crate::layout::wrap_values;

/// The tag of a pointer that writes its index as a u32.
const LONG_POINTER: u16 = 0x7fff;

/// `moEmboss_c`: a framed feature. After its mark record come a pointer to its sketch, u32 `1`,
/// the depth as an f64 in metres and a byte for the kind of the wrap.
pub(crate) fn wrap(r: &mut Reader<'_>) -> Res<V> {
    let start = r.p;
    let n = framedfeature(r)?;
    let feature = n.get("oid").as_int();
    let Some(feature) = feature.and_then(|feature| u32::try_from(feature).ok()) else {
        return Ok(n);
    };
    let read = r.trace.iter().rev().take_while(|object| object.at > start);
    let marks = read.filter(|object| &*object.class == "moPMarkRecord_c");
    let Some(mark) = marks.map(|object| object.body).last() else {
        return Ok(n);
    };
    let mut owners = r.feature_children.iter().rev();
    let children = owners.find(|(owner, _)| *owner == feature);
    let children = children.map_or(&[][..], |(_, children)| children);
    if let Some((depth_m, kind)) = values(r, children, mark..r.p) {
        let face = last_face(r.entities_from(mark));
        r.wraps.push(WalkedWrap {
            feature,
            depth_m,
            kind,
            face,
        });
    }
    Ok(n)
}

fn last_face(read: Vec<Option<WalkedEntity>>) -> Option<WalkedEntity> {
    read.into_iter()
        .flatten()
        .rev()
        .find(|entity| match entity {
            WalkedEntity::Face(_) => true,
            WalkedEntity::Identity(hop) => !hop.names_edge(),
            _ => false,
        })
}

/// The depth and the kind after the pointer in `span` to the object of one of the features
/// `children`.
fn values(r: &Reader<'_>, children: &[u32], span: std::ops::Range<usize>) -> Option<(f64, u8)> {
    span.clone().find_map(|at| {
        let (pointer, values) = match r.pu16(at).ok()? {
            LONG_POINTER => (r.pu32(at + 2).ok()?, at + 6),
            short => (u32::from(short), at + 2),
        };
        let object = r.positions.get(&pointer);
        let number = object.and_then(|at| r.feature_numbers.get(at))?;
        if !children.contains(number) || values + wrap_values::LEN > span.end {
            return None;
        }
        let depth = r.pf64(values + wrap_values::DEPTH).ok()?;
        let kind = r.byte(values + wrap_values::KIND).ok()?;
        let marked = r.pu32(values + wrap_values::MARKER).ok()? == wrap_values::MARKER_VALUE;
        (marked && depth.is_finite() && depth > 0.0).then_some((depth, kind))
    })
}

#[cfg(test)]
mod tests {
    use super::{last_face, values};
    use crate::carchive::reader::WalkedEntity;
    use crate::test_support::carchive::{put_u32, reader_over};

    /// The mark record before the pointer can hold entries, so its length varies.
    #[test]
    fn a_wrap_writes_its_depth_and_its_kind_after_a_pointer_to_its_sketch() {
        for (index, pointer) in [
            (0x4532, &[0x32_u8, 0x45][..]),
            (0xefda, &[0xff, 0x7f, 0xda, 0xef, 0, 0]),
        ] {
            for mark in [66, 131] {
                let mut bytes = vec![0; mark];
                bytes.extend_from_slice(pointer);
                put_u32(&mut bytes, 1);
                bytes.extend(0.0002_f64.to_le_bytes());
                bytes.push(2);
                let ctx = cadmpeg_core::decode::test_support::service_decode_context();
                let read = |bytes: &[u8], children: &[u32]| {
                    let mut reader = reader_over(&ctx, bytes);
                    reader.positions.insert(index, 5000);
                    reader.feature_numbers.insert(5000, 21);
                    values(&reader, children, 0..bytes.len())
                };
                let (depth, kind) = read(&bytes, &[21]).expect("the values");
                assert!((depth - 0.0002).abs() < 1e-12);
                assert_eq!(kind, 2);
                assert_eq!(read(&bytes, &[22]), None);
                assert_eq!(read(&bytes[..bytes.len() - 1], &[21]), None);
                bytes[mark + pointer.len()] = 3;
                assert_eq!(read(&bytes, &[21]), None);
            }
        }
    }

    #[test]
    fn the_last_face_of_a_wrap_stands_before_other_entities() {
        let face = |feature| WalkedEntity::Face(vec![1, feature]);
        let edge = WalkedEntity::Edge(vec![vec![1, 8], vec![1, 9]]);
        let read = vec![Some(face(8)), Some(face(9)), Some(edge.clone()), None];
        assert_eq!(last_face(read), Some(face(9)));
        assert_eq!(last_face(vec![Some(edge)]), None);
    }
}
