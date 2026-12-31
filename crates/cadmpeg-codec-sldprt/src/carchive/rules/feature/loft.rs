// SPDX-License-Identifier: Apache-2.0
//! Lofts and loft cuts (`moBlend_c`, `moBlendCut_c`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::sweep_options::curve_source;
use super::{
    blend, bodies_with_selectors, bodyhead, feature, framed_members, isclass, objat, u32s, units,
    PMARK,
};
use crate::carchive::reader::{bad, GuideContour, Ptr, Reader, Res, WalkedGuides, V};
use crate::layout::loft_group_member_tail as tail;

const LOFT_FRAME_REACH: usize = 32768;

const LOFT_MEMBERS: &[&str] = &[
    "moGeneralCurveRef_w",
    "moCompEntGroup_c",
    "moContourChooser_c",
    "moWireContact_c",
    "moLoftSynchRef_c",
    "moCompProfile_c",
    "moCompEdge_c",
    "moCompFace_c",
];

/// The u32 `1` and u16 `1` before a loft cut's units.
const LOFT_CUT_UNITS_LEAD: [u8; 6] = [1, 0, 0, 0, 1, 0];

/// The bytes that end a solid loft, after the word that states whether it merges its result. Its
/// 201-byte options block ends with four zero bytes more.
const LOFT_ENDS: [&[u8]; 2] = [&[1; 5], &[1, 1, 1, 1, 1, 0, 0, 0, 0]];

/// Keep the merge word of the solid loft (`moBlend_c`) that ends at the read position.
pub(crate) fn note_merge(r: &mut Reader<'_>) {
    let name = r.open.last().and_then(|(_, at)| r.names.get(at).cloned());
    let mut ends = LOFT_ENDS.iter().filter_map(|end| {
        let at = r.p.checked_sub(end.len())?;
        r.eq(at, end).then_some(at)
    });
    let end = ends.next();
    let word = end.and_then(|end| r.pu32(end.checked_sub(size_of::<u32>())?).ok());
    if let (Some(name), Some(word)) = (name, word) {
        r.loft_merges.push((name, word));
    }
}

/// Where the next member of a group of entities stands, after the tail of a multiple-edge member at
/// the read position.
pub(super) fn next_group_member(r: &Reader<'_>) -> Option<usize> {
    let words = r.p.checked_add(tail::WORDS)?;
    let after = words.checked_add(tail::WORDS_VALUE.len())?;
    let next = r.p.checked_add(tail::LEN)?;
    let zeros = r.zeros(r.p, tail::WORDS) && r.zeros(after, next.checked_sub(after)?);
    (zeros && r.eq(words, &tail::WORDS_VALUE) && objat(r, next)).then_some(next)
}

/// The members of the group of entities (`moCompEntGroup_c`) that `curve` refers to.
fn group_members(curve: &Ptr) -> Option<&[V]> {
    let value = curve.value()?;
    if curve.obj_class() == Some("moCompEntGroup_c") {
        return value.as_list();
    }
    // A curve reference is its entity, or a list that starts with it.
    let entity = value.as_list().map_or(Some(value), <[V]>::first)?;
    match entity {
        V::Ptr(entity) => group_members(entity),
        _ => None,
    }
}

/// The contour of a sketch that the guide `curve` is: a group of one component profile whose
/// chooser holds a chain for each contour chosen in the sketch, and the number of its own. The
/// curve was read from `from` on.
fn guide_contour(r: &Reader<'_>, curve: &Ptr, from: usize) -> Option<GuideContour> {
    let [member] = group_members(curve)? else {
        return None;
    };
    let sketch = curve_source(member)?;
    let contours = r.contours.iter().filter(|(end, _)| *end > from);
    let (_, contour) = crate::sole::sole(contours)?;
    let chains = r.sketch_chains.iter().filter(|chain| chain.end > from);
    let chain = crate::sole::sole(chains.filter(|chain| chain.contour == *contour))?;
    (!chain.curves.is_empty()).then(|| GuideContour {
        sketch,
        curves: chain.curves.clone(),
    })
}

/// `moBlend_c`, `moBlendCut_c`: a loft or a loft cut: a feature, a body head,
/// the profile ids, a closing id, two u32, the option words (a loft cut's units), a
/// mark record, the profile curves, the wire contact pairs and a block that
/// ends at the next named object. The block is open item EV-10.
pub(crate) fn loft(r: &mut Reader<'_>) -> Res<V> {
    let class = r.last_class().map_or_else(String::new, |c| c.to_string());
    let mut n = feature(r, &class)?;
    let head = bodyhead(r, &class)?;
    if class == "moBlend_c" && head.get("g").as_int() == Some(0) {
        let count = n.clone();
        if let Ok(value) = r.attempt(|r| blend::read_after_head(r, count, &head))? {
            return Ok(value);
        }
    }
    let (profiles, closing) = if isclass(r, r.p, PMARK)? {
        (V::None, 0)
    } else {
        let (profiles, closing) = loft_selector(r)?;
        if r.eq(r.p, &[1, 0, 0, 0])
            && match r.p.checked_add(4) {
                Some(at) => isclass(r, at, PMARK)?,
                None => false,
            }
        {
            // u32 `1` and the mark record, without option words.
            r.skip(4);
        } else if r.eq(r.p, &LOFT_CUT_UNITS_LEAD) {
            // A loft cut's u32 `1` and u16 `1`, then its per-body units.
            r.skip(LOFT_CUT_UNITS_LEAD.len());
            units(r)?;
        } else {
            r.expect_bytes(&LOFT_OPTIONS, "loft options")?;
        }
        (V::from(profiles), closing)
    };
    let mark = r.ptr(Some(PMARK))?;
    r.u32()?;
    let k = r.u16()?;
    let mut curves = Vec::new();
    for _ in 0..k {
        curves.push(V::from(r.ptr(None)?));
    }
    let c = r.u16()?;
    let mut contacts = Vec::new();
    let mut guides = Vec::new();
    for _ in 0..c {
        let contact = r.ptr(Some(&["moWireContact_c"]))?;
        let curve_at = r.p;
        let curve = r.ptr(None)?;
        guides.push(guide_contour(r, &curve, curve_at));
        contacts.push(V::List(vec![V::from(contact), V::from(curve)]));
    }
    let at = r.p;
    let mut parts = Vec::new();
    framed_members(r, &mut parts, LOFT_MEMBERS, LOFT_FRAME_REACH, false)?;
    let block_len =
        r.p.checked_sub(at)
            .ok_or_else(|| bad("loft block length"))?;
    let block = r.slice(at, block_len).to_vec();
    n.set("head", head);
    n.set("profiles", profiles);
    n.set("closing", V::from(closing));
    n.set("mark", V::from(mark));
    n.set("curves", V::from(curves));
    n.set("contacts", V::from(contacts));
    if let (V::Str(name), true) = (n.get("name"), guides.iter().any(Option::is_some)) {
        let name = name.clone();
        r.guides.push(WalkedGuides { name, guides });
    }
    n.set("parts", V::from(parts));
    n.set("block", V::Bytes(block));
    Ok(n)
}

/// The bytes after a loft's closing id and its two u32: u32 `1` and the
/// option words.
const LOFT_OPTIONS: [u8; 30] = [
    1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0,
];
const LOFT_PROFILES: u32 = 1024;

/// The selector after a loft's body head: the profile ids, the closing id and two u32, which are
/// both `0`, or both nonzero where ids are listed. Gives the ids and the closing id.
fn loft_selector(r: &mut Reader<'_>) -> Res<(Vec<V>, u32)> {
    let profiles = loft_ids(r)?;
    let closing = r.u32()?;
    let at = r.p;
    let words = [r.u32()?, r.u32()?];
    if words != [0, 0] && (words.contains(&0) || profiles.is_empty()) {
        return Err(bad(format!("loft words after the profile ids at +{at}")));
    }
    Ok((profiles, closing))
}

fn loft_ids(r: &mut Reader<'_>) -> Res<Vec<V>> {
    let n = r.u32()?;
    if n > LOFT_PROFILES {
        return Err(bad(format!("loft profile count {n}")));
    }
    u32s(r, n)
}

/// The zero bytes before u32 `1` in a body head that lists bodies after that word.
pub(super) const BODY_LIST_HEAD_ZEROS: usize = 10;
const BODY_LIST_HEAD_BODIES: u16 = 64;

/// Whether ten zero bytes, u32 `1`, u32 `1`, a u16 count and an object stand at `at`.
pub(super) fn body_list_head_at(r: &Reader<'_>, at: usize) -> bool {
    let Some(words) = at.checked_add(BODY_LIST_HEAD_ZEROS) else {
        return false;
    };
    let Some(count_list_word) = words.checked_add(4) else {
        return false;
    };
    let Some(count_at) = words.checked_add(8) else {
        return false;
    };
    let Some(obj_at) = words.checked_add(10) else {
        return false;
    };
    r.zeros(at, BODY_LIST_HEAD_ZEROS)
        && r.eq(words, &[1, 0, 0, 0])
        && r.eq(count_list_word, &[1, 0, 0, 0])
        && r.pu16(count_at)
            .is_ok_and(|n| (1..=BODY_LIST_HEAD_BODIES).contains(&n))
        && objat(r, obj_at)
}

/// The bodies of such a head after its first u32 `1`: u32 `1`, a u16 count and that many bodies, a
/// body selector before each body after the first.
pub(super) fn head_bodies(r: &mut Reader<'_>) -> Res<V> {
    r.skip(4);
    bodies_with_selectors(r).map(V::from)
}

#[cfg(test)]
mod tests {
    use super::{guide_contour, loft_selector};
    use crate::carchive::reader::{GuideContour, Ptr, SketchChain, Stop, V};
    use crate::test_support::carchive::read_with;
    use cadmpeg_test_support::bytes::push_fields;

    fn selector(fields: &str) -> Result<(Vec<V>, u32, usize), Stop> {
        let mut bytes = Vec::new();
        push_fields(&mut bytes, fields);
        push_fields(&mut bytes, "u32:1");
        read_with(&bytes, None, |reader| {
            loft_selector(reader).map(|(ids, closing)| (ids, closing, reader.p))
        })
    }

    #[test]
    fn two_words_follow_the_closing_id_of_a_loft() {
        for words in ["u32:0 u32:0", "u32:9 u32:300"] {
            let (ids, closing, end) =
                selector(&format!("u32:2 u32:12 u32:11 u32:5 {words}")).expect(words);
            assert_eq!(ids, [V::from(12_u32), V::from(11_u32)]);
            assert_eq!((closing, end), (5, 24));
        }
        assert_eq!(selector("u32:0 u32:0 u32:0 u32:0").expect("no ids").2, 16);
    }

    #[test]
    fn one_word_after_the_closing_id_of_a_loft_is_refused() {
        for fields in [
            "u32:1 u32:12 u32:5 u32:9 u32:0",
            "u32:1 u32:12 u32:5 u32:0 u32:300",
            "u32:0 u32:5 u32:9 u32:300",
        ] {
            assert!(matches!(selector(fields), Err(Stop::Bad(_))), "{fields}");
        }
    }

    #[test]
    fn the_merge_word_of_a_loft_stands_before_five_bytes_of_one() {
        let merge = |bytes: &[u8]| {
            read_with(bytes, None, |reader| {
                reader.open.push(("moBlend_c".into(), 0));
                reader.names.insert(0, "Loft1".to_owned());
                reader.p = bytes.len();
                super::note_merge(reader);
                reader.loft_merges.clone()
            })
        };
        let ends =
            |word: u8, last: u8| [&[1, 0, 0, 0, word, 0, 0, 0][..], &[1, 1, 1, 1, last]].concat();
        assert_eq!(merge(&ends(0, 1)), [("Loft1".to_owned(), 0)]);
        assert_eq!(merge(&ends(2, 1)), [("Loft1".to_owned(), 2)]);
        let block = [&ends(1, 1)[..], &[0; 4]].concat();
        assert_eq!(merge(&block), [("Loft1".to_owned(), 1)]);
        assert_eq!(merge(&ends(1, 0)), []);
        assert_eq!(merge(&[1; 5]), []);
    }

    /// The curve reference to a group of the component profile of the sketch 100, `members`
    /// times.
    fn group(members: usize) -> Ptr {
        let profile = V::map([("fid", V::from(100_u32))]);
        let group = Ptr::Obj {
            class: "moCompEntGroup_c".into(),
            value: V::List(vec![profile; members]),
        };
        Ptr::Obj {
            class: "moGeneralCurveRef_w".into(),
            value: V::List(vec![V::from(group), V::from(1_u32)]),
        }
    }

    #[test]
    fn a_guide_is_the_chain_of_its_own_contour() {
        read_with(&[0; 64], None, |reader| {
            // The chooser of the second guide holds the contours of both.
            for (end, contour, curves) in [(10, 1, vec![7]), (30, 1, vec![7]), (32, 2, vec![3, 5])]
            {
                reader.sketch_chains.push(SketchChain {
                    end,
                    contour,
                    curves,
                });
            }
            reader.contours = vec![(12, 1), (34, 2)];
            let of = |curves| {
                Some(GuideContour {
                    sketch: 100,
                    curves,
                })
            };
            assert_eq!(guide_contour(reader, &group(1), 20), of(vec![3, 5]));
            // Two profiles, and a contour without a chain.
            assert_eq!(guide_contour(reader, &group(2), 20), None);
            reader.contours = vec![(34, 4)];
            assert_eq!(guide_contour(reader, &group(1), 20), None);
        });
    }
}
