// SPDX-License-Identifier: Apache-2.0
//! The rules of a configuration object stream (`Contents/Config-N`): the
//! `moPart_c` object and the objects it holds.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::reader::{bad, DocumentText, Reader, Res, Stop, TextSize, V};
use super::feature::{f64s, feature, isblob, isclass, named, objat, skip_counted_ptrs};
use super::sketch::POINT_SIZED;
use crate::declaration::{declaration_at, Declaration};
use cadmpeg_core::mfc_string::{text_range, MARKER as STRING_MARKER};

/// The first `swVersion` whose marker block writes a leading u32.
const MARKER_COUNTED_SINCE: u32 = 12_000;
/// The first `swVersion` whose marker block writes 82 bytes after its points.
const MARKER_LONG_SINCE: u32 = 13_000;
/// The first `swVersion` whose marker block lists eight-byte entries.
const MARKER_ENTRIES_SINCE: u32 = 19_000;
const FEATURE_COLOUR_TAIL: usize = 14;
/// The first `swVersion` whose visual-properties end opens with a `CString`
/// in place of a u32.
const VISUAL_END_STRING_SINCE: u32 = 12_000;
/// The `swVersion` values whose visual-properties end opens with either.
const VISUAL_END_EITHER: std::ops::Range<u32> = 13_000..14_000;
/// The first `swVersion` whose visual-properties body writes a third `CString`
/// block after its appearance.
const VISUAL_APPEARANCE_SINCE: u32 = 13_000;
/// The first `swVersion` after the three-`CString` appearance block.
const VISUAL_APPEARANCE_UNTIL: u32 = 19_000;
/// The first `swVersion` whose visual-properties body omits its second u32 in
/// the 13000–14999 range.
const VISUAL_SECOND_WORD_UNTIL: u32 = 15_000;
/// The first `swVersion` whose flagged visual-properties body writes six u32.
const VISUAL_SIX_WORDS_SINCE: u32 = 15_000;
/// The first `swVersion` whose visual-properties body ends with a u32.
const VISUAL_TAIL_SINCE: u32 = 17_000;
/// The first `swVersion` whose visual-properties end has three words after its last string.
const VISUAL_THREE_WORDS_SINCE: u32 = 6_000;
/// The first `swVersion` whose visual-properties end has four words after its last string.
const VISUAL_FOUR_WORDS_SINCE: u32 = 10_000;
/// The first `swVersion` whose visual-properties end has five words after its last string.
const VISUAL_FIVE_WORDS_SINCE: u32 = 11_000;
const UNIT_KIND_LIMIT: u32 = 0x100;
const SKETCH_BLOCK_GAP: usize = 30;
const SKETCH_BLOCK_GAP_TAIL: usize = 20;
/// The bytes after the identifiers of a `moSketchBlockMgr_c` before
/// `swVersion` 12000.
const SKETCH_BLOCK_SHORT_GAP: usize = 26;
/// The first `swVersion` whose `moSketchBlockMgr_c` writes 30 bytes after its
/// identifiers.
const SKETCH_BLOCK_LONG_GAP_SINCE: u32 = 12_000;
const SKETCH_BLOCK_IDENTIFIER: usize = 16;
const VIEWS: &[&str] = &["moView_c", "moAnnotationView_c"];
const ANNOTATION_VIEW_TAIL: usize = 50;
/// The bytes an annotation view writes after the common view body before
/// `swVersion` 12000.
const ANNOTATION_VIEW_SHORT_TAIL: usize = 34;
/// The first `swVersion` whose annotation view writes 50 bytes after the
/// common view body.
const ANNOTATION_VIEW_LONG_TAIL_SINCE: u32 = 12_000;
/// The first `swVersion` whose view writes 119 bytes after its frame.
const VIEW_LONG_SINCE: u32 = 15_000;
const ENV_FOLDER_DECLARATION: &[u8] = b"\xff\xff\x01\x00\x0d\x00moEnvFolder_c";
const RELATION_MANAGER_DECLARATION: &[u8] = b"\xff\xff\x01\x00\x0a\x00moRelMgr_c";
const EXPLODED_VIEW_DECLARATION: &[u8] = b"\xff\xff\x01\x00\x16\x00moPrtExplViewManager_c";

const THREAD_DATA: [usize; 2] = [29, 27];
const MANAGERS: &[&str] = &["moCThreadRefMgr_c", "moPrtExplViewManager_c"];
/// The first `swVersion` whose thread reference manager opens with 19 zero bytes.
const THREAD_19_SINCE: u32 = 15_000;
/// The first `swVersion` whose thread reference manager opens with 23 zero bytes.
const THREAD_23_SINCE: u32 = 16_000;
const MARK_KIND: u32 = 0xffff;
const MARK_ENTRIES: u32 = 4096;
const VERSION_RECORD_WORDS: u32 = 16;
const VERSION_RECORD_TAIL: usize = 8;
const GLOBAL_VAR_GAP: usize = 80;
const DECLARATION: &[u8] = &[0xff, 0xff, 0x01, 0x00];
const NAME_TOKEN_REACH: usize = 262_144;
const RELATION_UNIT_GAP: usize = 12;
const TOKEN_CLASSES: &[&str] = &[
    "moRelDimension_c",
    "moRelGlobalVar_c",
    "moRelSharedParam_c",
    "moRelOperator_c",
    "moRelValue_c",
    "moRelComment_c",
    "moRelFunction_c",
];
const WORD_TOKEN_CLASSES: &[&str] = &[
    "moRelOperator_c",
    "moRelValue_c",
    "moRelComment_c",
    "moRelFunction_c",
];

const BODY_RECORD_LEAD: usize = 32;
const BODY_RECORD_IDS: u32 = 64;

const FOLDER_TAIL_REACH: usize = 64;
const PART_LIST: u32 = 65_536;

fn version(r: &Reader<'_>) -> Res<u32> {
    r.ver.ok_or_else(|| bad("configuration: no swVersion"))
}

fn count(r: &mut Reader<'_>, what: &str) -> Res<u32> {
    let n = r.u32()?;
    if n > PART_LIST {
        return Err(bad(format!("{what} count")));
    }
    Ok(n)
}

fn entries(n: u32) -> Res<usize> {
    usize::try_from(n).map_err(|_| bad("configuration: count exceeds address space"))
}

/// `moPart_c`: the part's head, its properties, units, component, curvature,
/// plane data, density and tolerance, marker block, cross-hatch, material and
/// per-body records.
pub(crate) fn part(r: &mut Reader<'_>) -> Res<V> {
    let assembly = r.last_class().is_some_and(|c| &*c == "moAssembly_c");
    let mut block = Vec::new();
    r.st.part.config = true;
    r.u32()?;
    r.expect_zeros(4, "part u32 0")?;
    let part_version = r.u32()?;
    let head = named(r)?;
    if r.u32()? != 0 {
        super::feature::skip_counted_ptrs(r, u16::MAX, "part folder count")?;
        if !isclass(r, r.p, &["moVisualProperties_c"])? {
            if let Some(at) = (0..FOLDER_TAIL_REACH)
                .filter_map(|k| r.p.checked_add(k))
                .find(|&at| isclass(r, at, &["moVisualProperties_c"]).unwrap_or(false))
            {
                r.jump(at)?;
            }
        }
    }
    r.ptr(Some(&["moVisualProperties_c"]))?;
    r.ptr(Some(&["moUnitsTable_c"]))?;
    let outer = std::mem::replace(&mut r.st.part.header, true);
    let component = r.ptr(Some(&["moUnitComponent_c"]));
    r.st.part.header = outer;
    component?;
    r.ptr(Some(&["gcCurvatureObject_c"]))?;
    r.ptr(Some(&["moTransRefPlaneData_c"]))?;
    for _ in 0..4 {
        if r.u32()? > 1 {
            return Err(bad("part flag words"));
        }
    }
    let density = r.f64()?;
    let tolerance = r.f64()?;
    r.expect_bytes(&[2, 0, 0, 0], "part u32 2")?;
    if r.u16()? != 0 {
        r.cstring()?;
        r.ptr(Some(&["moFaceRef_c"]))?;
    }
    marker_block(r)?;
    if assembly {
        let Some(at) = r.find(RELATION_MANAGER_DECLARATION, r.p, r.len()) else {
            return Err(bad(format!(
                "config assembly: no relation manager after +{}",
                r.p
            )));
        };
        let len = at
            .checked_sub(r.p)
            .ok_or_else(|| bad("config assembly: relation manager length"))?;
        block = r.slice(r.p, len).to_vec();
        r.p = at;
        r.mark();
    } else {
        part_bodies(r)?;
    }
    r.ptr(Some(&["moRelMgr_c"]))?;
    r.mark();
    r.ptr(Some(&["moEnvFolder_c"]))?;
    r.mark();
    r.ptr(Some(&["moUnitsTable_c"]))?;
    r.ptr(Some(&["suObList"]))?;
    if version(r)? < VIEW_LONG_SINCE {
        r.expect_zeros(4, "part u32 0 after the list")?;
    }
    r.mark();
    while isclass(r, r.p, VIEWS)? {
        r.ptr(Some(VIEWS))?;
    }
    r.mark();
    r.u8()?;
    r.expect_bytes(&[50, 0, 0, 0, 108, 0, 0, 0], "part u32 50 and u32 108")?;
    if assembly {
        return assembly_tail(r, part_version, head, density, tolerance, block);
    }
    r.ptr(Some(&["moFeatColorTab_c"]))?;
    r.mark();
    r.ptr(Some(&["moSketchBlockMgr_c"]))?;
    r.mark();
    if !isclass(r, r.p, MANAGERS)? {
        let fixed = THREAD_DATA
            .into_iter()
            .filter_map(|len| r.p.checked_add(len))
            .find(|&at| isclass(r, at, MANAGERS).unwrap_or(false));
        let declared = manager_declaration(r, r.p);
        if let Some(at) = fixed.or(declared) {
            r.p = at;
        }
    }
    if isclass(r, r.p, &["moCThreadRefMgr_c"])? {
        r.ptr(Some(&["moCThreadRefMgr_c"]))?;
    }
    let viewer = isclass(r, r.p, &["moPrtExplViewManager_c"])?;
    if viewer {
        r.ptr(Some(&["moPrtExplViewManager_c"]))?;
        r.expect_zeros(8, "part view manager zero bytes")?;
        r.expect_bytes(&[0xff; 8], "part view manager ff bytes")?;
        r.skip(26);
    } else {
        r.expect_zeros(51, "part tail zero bytes")?;
    }
    r.mark();
    r.u32()?;
    r.expect_zeros(8, "part end zero bytes")?;
    if r.p != r.len() {
        return Err(bad(format!("config part: ends at +{} of {}", r.p, r.len())));
    }
    r.mark();
    Ok(V::map([
        ("version", V::from(part_version)),
        ("head", head),
        ("density", V::from(density)),
        ("tolerance", V::from(tolerance)),
        ("assembly block", V::Bytes(block)),
    ]))
}

const ASSEMBLY_TAIL_REACH: usize = 512;
const ASSEMBLY_TAIL_OBJECTS: usize = 64;

/// An assembly configuration's end after u32 `50` and u32 `108`: objects (lists and the sketch
/// block manager) with bytes between them, a `moExplViewManager_c` feature, eight zero bytes,
/// eight `ff` bytes, u16 `0`, an optional `moAssemblyTimings_c` object and the closing bytes.
fn assembly_tail(
    r: &mut Reader<'_>,
    part_version: u32,
    head: V,
    density: f64,
    tolerance: f64,
    block: Vec<u8>,
) -> Res<V> {
    let mut parts = Vec::new();
    let manager = loop {
        let reach =
            r.p.checked_add(ASSEMBLY_TAIL_REACH)
                .ok_or_else(|| bad("config assembly: reach overflow"))?;
        let Some(next) = (r.p..reach).find(|&q| objat(r, q)) else {
            return Err(bad(format!("config assembly: no object after +{}", r.p)));
        };
        if next > r.p {
            let len = next
                .checked_sub(r.p)
                .ok_or_else(|| bad("config assembly: part slice length"))?;
            parts.push(V::Bytes(r.slice(r.p, len).to_vec()));
            r.jump(next)?;
        }
        if isclass(r, r.p, &["moExplViewManager_c"])? {
            r.mark();
            break r.ptr(Some(&["moExplViewManager_c"]))?;
        }
        if parts.len() > 2 * ASSEMBLY_TAIL_OBJECTS {
            return Err(bad(format!("config assembly: objects at +{}", r.p)));
        }
        parts.push(V::from(r.ptr(None)?));
        r.mark();
    };
    r.expect_zeros(8, "assembly view manager zero bytes")?;
    r.expect_bytes(&[0xff; 8], "assembly view manager ff bytes")?;
    r.expect_zeros(2, "assembly view manager u16 0")?;
    let timings = if isclass(r, r.p, &["moAssemblyTimings_c"])? {
        V::from(r.ptr(Some(&["moAssemblyTimings_c"]))?)
    } else {
        V::None
    };
    r.mark();
    let tail_len = r
        .len()
        .checked_sub(r.p)
        .ok_or_else(|| bad("config assembly: tail length"))?;
    let tail = r.slice(r.p, tail_len).to_vec();
    r.p = r.len();
    r.mark();
    Ok(V::map([
        ("version", V::from(part_version)),
        ("head", head),
        ("density", V::from(density)),
        ("tolerance", V::from(tolerance)),
        ("assembly block", V::Bytes(block)),
        ("parts", V::List(parts)),
        ("timings", timings),
        ("manager", V::from(manager)),
        ("tail", V::Bytes(tail)),
    ]))
}

fn part_bodies(r: &mut Reader<'_>) -> Res<()> {
    r.ptr(Some(&["gcXhatch_c"]))?;
    let material = r.ptr(Some(&["moMaterial_c"]))?;
    let bodies = material
        .value()
        .and_then(|value| value.get("bodies").as_int())
        .unwrap_or(0);
    for _ in 0..bodies {
        r.ptr(None)?;
        if let Some(z) = (4..=BODY_RECORD_LEAD).step_by(4).find(|&z| {
            r.zeros(r.p, z)
                && r.p.checked_add(z).is_some_and(|at| {
                    r.pu32(at)
                        .ok()
                        .filter(|n| (1..=BODY_RECORD_IDS).contains(n))
                        .and_then(|n| usize::try_from(n).ok())
                        .and_then(|n| n.checked_mul(4)?.checked_add(4)?.checked_add(at))
                        .is_some_and(|end| r.ffs(end, 4))
                })
        }) {
            // Zero bytes before the body's identifiers.
            r.skip(z);
        }
        let ids = count(r, "body identifier")?;
        let skip = entries(ids)?
            .checked_mul(4)
            .ok_or_else(|| bad("body identifier skip overflow"))?;
        r.skip(skip);
        r.expect_bytes(&[0xff; 4], "body record -1")?;
        r.expect_zeros(8, "body record two u32 0")?;
        r.u32()?;
        r.u32()?;
        if r.u32()? != 0 {
            visual_body(r)?;
        }
    }
    r.u32()?;
    r.expect_zeros(16, "part sixteen zero bytes")?;
    r.u32()?;
    r.u32()?;
    r.u16()?;
    r.u32()?;
    let atoms = count(r, "part atom")?;
    for _ in 0..atoms {
        r.ptr(Some(&["moAtom_c"]))?;
    }
    r.mark();
    version_records(r)?;
    r.mark();
    Ok(())
}

fn marker_block(r: &mut Reader<'_>) -> Res<()> {
    r.expect_bytes(&[0xaa; 4], "marker aaaaaaaa")?;
    r.expect_bytes(&[0xbb; 4], "marker bbbbbbbb")?;
    let v = version(r)?;
    if v < MARKER_COUNTED_SINCE {
        r.skip(if v < 11_000 { 74 } else { 82 });
        return Ok(());
    }
    if r.u32()? == 1 {
        r.expect_bytes(
            &[0x18, 0, 0, 0, 0x10, 0, 0, 0, 1, 0, 0, 0],
            "marker 18 10 1",
        )?;
        let points = count(r, "marker point")?;
        for _ in 0..points {
            f64s(r, 3)?;
        }
    }
    r.skip(if v < MARKER_LONG_SINCE { 78 } else { 82 });
    r.u32()?;
    if v >= MARKER_ENTRIES_SINCE {
        let entries = count(r, "marker entry")?;
        let skip = usize::try_from(entries)
            .ok()
            .and_then(|n| n.checked_mul(8))
            .ok_or_else(|| bad("marker entries"))?;
        r.skip(skip);
        r.u32()?;
    }
    r.expect_zeros(2, "marker u16 0")?;
    Ok(())
}

/// The bytes after the last string of a visual-properties end: two to five words.
fn visual_tail_bytes(v: u32) -> usize {
    match v {
        VISUAL_FIVE_WORDS_SINCE.. => 20,
        VISUAL_FOUR_WORDS_SINCE.. => 16,
        VISUAL_THREE_WORDS_SINCE.. => 12,
        _ => 8,
    }
}

/// Whether a visual-properties tail with its second u32 starts at `at`: a
/// `CString`, two u32, a `CString`, two u32, a `CString` and two to five
/// words, then an object from the version that adds the closing u32.
fn visual_tail_at(r: &Reader<'_>, at: usize, v: u32) -> bool {
    let mut q = at;
    for words in [2_usize, 2, 0] {
        let Some(end) = r.cstring_end(q) else {
            return false;
        };
        let Some(next) = words.checked_mul(4).and_then(|n| end.checked_add(n)) else {
            return false;
        };
        q = next;
    }
    v < VISUAL_TAIL_SINCE
        || q.checked_add(visual_tail_bytes(v))
            .is_some_and(|end| super::feature::objat(r, end))
}

fn short_visual_tail_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    let mut q = at;
    for _ in 0..5 {
        q = r.cstring_end(q)?;
    }
    let end = q.checked_add(4)?;
    if super::feature::objat(r, end) {
        return Some(end);
    }
    fold_identities_after(r, end)
}

const FOLD_IDENTITIES_LEAD: usize = 32;
const FOLD_IDENTITIES: u16 = 64;

/// Where the zero bytes at `at` end when visual properties inside a fold (`moFold_c`,
/// `moUnFold_c`) are followed by the fold's identity list: a u16 count, that many u16 and the
/// next object (the fixed face).
fn fold_identities_after(r: &Reader<'_>, at: usize) -> Option<usize> {
    if !r
        .open
        .iter()
        .any(|(class, _)| matches!(&**class, "moFold_c" | "moUnFold_c"))
    {
        return None;
    }
    (0..=FOLD_IDENTITIES_LEAD)
        .find(|&z| {
            let Some(list_at) = at.checked_add(z) else {
                return false;
            };
            r.zeros(at, z)
                && r.pu16(list_at).is_ok_and(|n| {
                    (1..=FOLD_IDENTITIES).contains(&n)
                        && usize::from(n)
                            .checked_mul(2)
                            .and_then(|bytes| bytes.checked_add(2))
                            .and_then(|off| list_at.checked_add(off))
                            .is_some_and(|next| super::feature::objat(r, next))
                })
        })
        .and_then(|z| at.checked_add(z))
}

/// A visual-properties tail: a `CString`, u32 values, two `CString` values
/// and two to five words.
fn visual_tail(r: &mut Reader<'_>, v: u32, second_word: bool) -> Res<()> {
    r.cstring()?;
    r.u32()?;
    if second_word {
        r.u32()?;
    }
    r.cstring()?;
    r.u32()?;
    r.u32()?;
    r.cstring()?;
    r.skip(visual_tail_bytes(v));
    Ok(())
}

fn visual_value(colour: u32, name: String, material: String, image: String) -> V {
    let image = (!image.is_empty()).then_some(image);
    V::map([
        ("colour", V::from(colour)),
        ("name", V::from(name)),
        ("material", V::from(material)),
        ("image", image.map_or(V::None, V::from)),
    ])
}

/// A `moVisualProperties_c` body (written in place or as the object).
pub(crate) fn visual_body(r: &mut Reader<'_>) -> Res<V> {
    let v = version(r)?;
    let (colour, material_range, end) =
        crate::framed_string::visual_head(r.b, r.p).ok_or_else(|| {
            let lead_at = r.p.checked_add(12).filter(|&at| at < r.len());
            if lead_at.is_none_or(|lead_at| {
                r.eq(lead_at, &STRING_MARKER)
                    || cadmpeg_core::mfc_string::text_range(r.b, lead_at)
                        .is_some_and(|lead| lead.end >= r.len() || r.eq(lead.end, &STRING_MARKER))
            }) {
                Stop::End(r.p)
            } else {
                bad(format!("visual properties head at +{}", r.p))
            }
        })?;
    r.skip(12);
    let name = r.cstring()?;
    let material = r.retained_utf16(material_range, "retain SLDPRT visual material")?;
    r.p = end;
    f64s(r, 6)?;
    let mut image = String::new();
    if r.u32()? != 0 {
        f64s(r, 2)?;
        r.skip(88);
        image = r.cstring()?;
        r.skip(6);
        f64s(r, 2)?;
        r.skip(if v >= VISUAL_SIX_WORDS_SINCE { 24 } else { 20 });
    } else {
        r.skip(4 * 5);
    }
    r.cstring()?;
    r.u32()?;
    if r.u32()? != 0 {
        r.u32()?;
        r.u32()?;
        r.cstring()?;
        r.skip(81);
        r.cstring()?;
        r.skip(12);
        r.cstring()?;
        r.skip(if v < VISUAL_THREE_WORDS_SINCE { 68 } else { 76 });
        if visual_tail_at(r, r.p, v) {
            visual_tail(r, v, true)?;
            return Ok(visual_value(colour, name, material, image));
        }
        if v >= VISUAL_APPEARANCE_SINCE {
            r.cstring()?;
            r.u32()?;
        }
        if (VISUAL_APPEARANCE_SINCE..VISUAL_APPEARANCE_UNTIL).contains(&v) {
            for _ in 0..3 {
                r.cstring()?;
            }
            r.skip(92);
        }
    }
    if v < VISUAL_END_STRING_SINCE || VISUAL_END_EITHER.contains(&v) && !r.eq(r.p, &STRING_MARKER) {
        r.u32()?;
    } else {
        r.cstring()?;
        r.u32()?;
        if !(VISUAL_APPEARANCE_SINCE..VISUAL_SECOND_WORD_UNTIL).contains(&v) {
            r.u32()?;
        }
    }
    r.cstring()?;
    r.u32()?;
    r.u32()?;
    r.cstring()?;
    r.skip(visual_tail_bytes(v));
    if v >= VISUAL_TAIL_SINCE && r.u32()? != 0 {
        r.skip(192);
        if let Some(end) = short_visual_tail_end(r, r.p) {
            r.p = end;
            return Ok(visual_value(colour, name, material, image));
        }
        for _ in 0..5 {
            r.cstring()?;
        }
        r.skip(4);
        for _ in 0..2 {
            r.cstring()?;
        }
        r.skip(28);
        for _ in 0..2 {
            r.cstring()?;
        }
        r.skip(8);
        for _ in 0..3 {
            r.cstring()?;
        }
    }
    Ok(visual_value(colour, name, material, image))
}

pub(crate) fn units_table(r: &mut Reader<'_>) -> Res<V> {
    skip_counted_ptrs(r, u16::MAX, "units table count").map(V::from)
}

pub(crate) fn unit(r: &mut Reader<'_>) -> Res<V> {
    use crate::layout::units_length_unit_block as block;
    let class = r.last_class().ok_or_else(|| bad("unit without a class"))?;
    let kind = r.u32()?;
    r.skip(const { block::UNIT_CODE - std::mem::size_of::<u32>() });
    match &*class {
        "moAngleUserUnits_c" | "moUnitSysUnits_c" | "moForceUnits_c" | "moPowerUnits_c"
        | "moEnergyUnits_c" | "moTimeUnits_c" => {
            r.u16()?;
        }
        "moLengthUserUnits_c" => {
            r.u16()?;
            r.ptr(None)?;
        }
        "moPercentUnits_c" | "moPercentUserUnits_c" => {
            r.u32()?;
        }
        "moDensityUnits_c" => {
            r.u16()?;
            r.u16()?;
            if r.u8()? != 0 {
                r.ptr(None)?;
            }
            r.u16()?;
            r.u32()?;
        }
        _ => {}
    }
    Ok(V::from(kind))
}

/// The part-header form of `moUnitComponent_c`: u16 `2`, a byte, a u32 count
/// and that many face-appearance entries, u32 `0` and a zero byte.
pub(crate) fn part_component(r: &mut Reader<'_>) -> Res<V> {
    let word = r.u16()?;
    if word != super::feature::PART_ROOT && r.st.part.root != Some(u32::from(word)) {
        return Err(bad("part component u16 2"));
    }
    r.u8()?;
    let n = count(r, "face appearance")?;
    for left in (0..n).rev() {
        let padded = r.attempt(|r| {
            appearance(r, false)?;
            appearance_follows(r, left)
        })?;
        if padded.is_err() {
            appearance(r, true)?;
        }
    }
    r.expect_zeros(5, "part component u32 0 and zero byte")?;
    Ok(V::from(n))
}

/// One face-appearance entry: a u32 flag, a visual-properties body when it is
/// set, a `moCompFace_c` pointer, a u32, a `moExtObject_c` pointer and three
/// u32. `unpadded` reads the face reference without the four zero bytes after
/// its version.
fn appearance(r: &mut Reader<'_>, unpadded: bool) -> Res<()> {
    if r.u32()? != 0 {
        visual_body(r)?;
    }
    super::with_flag(
        r,
        |st| st.reference.unpadded_face,
        |st, v| st.reference.unpadded_face = v,
        unpadded,
        |r| r.ptr(None),
    )?;
    r.u32()?;
    r.ptr(None)?;
    r.skip(12);
    Ok(())
}

/// Whether what follows an entry with `left` entries after it reads: the
/// next entry's flag and its visual-properties body or non-null face pointer,
/// or the list's closing u32 `0` and zero byte.
fn appearance_follows(r: &mut Reader<'_>, left: u32) -> Res<()> {
    r.look_ahead(|r| {
        if left == 0 {
            return r.expect_zeros(5, "part component u32 0 and zero byte");
        }
        match r.u32()? {
            0 if r.pu16(r.p)? != 0 => Ok(()),
            0 => Err(bad("face appearance: null face")),
            1 => visual_body(r).map(|_| ()),
            _ => Err(bad("face appearance flag")),
        }
    })
}

/// `gcCurvatureObject_c`: five f64 and a FILETIME.
pub(crate) fn curvature(r: &mut Reader<'_>) -> Res<V> {
    let values = f64s(r, 5)?;
    r.skip(8);
    Ok(V::List(values))
}

/// `moTransRefPlaneData_c`: six u32, a flag byte, a box when set, u32 `0`, a
/// u32 count and that many key-object pairs.
pub(crate) fn trans_plane_data(r: &mut Reader<'_>) -> Res<V> {
    r.skip(24);
    if r.u8()? != 0 {
        f64s(r, 10)?;
    }
    if r.u32()? > 1 {
        return Err(bad(format!("plane data flag at +{}", r.p)));
    }
    let n = count(r, "plane data pair")?;
    for _ in 0..n {
        r.u32()?;
        r.ptr(None)?;
    }
    Ok(V::from(n))
}

/// `gcXhatch_c`: a name, three f64 and four u32.
pub(crate) fn xhatch(r: &mut Reader<'_>) -> Res<V> {
    let name = r.cstring()?;
    f64s(r, 3)?;
    r.skip(16);
    Ok(V::from(name))
}

/// `moMaterial_c`: a density parameter, a byte, model data or null, the body
/// count, a u32 and a visual-properties body when the count is non-zero.
pub(crate) fn material(r: &mut Reader<'_>) -> Res<V> {
    r.ptr(Some(&["moDensityParameter_c"]))?;
    r.u8()?;
    r.ptr(None)?;
    let bodies = count(r, "material body")?;
    r.u32()?;
    if bodies != 0 {
        visual_body(r)?;
    }
    Ok(V::map([("bodies", V::from(bodies))]))
}

/// `moDensityParameter_c`: a named head, a u16 and an f64.
pub(crate) fn density(r: &mut Reader<'_>) -> Res<V> {
    named(r)?;
    r.u16()?;
    Ok(V::from(r.f64()?))
}

pub(crate) fn model_data(r: &mut Reader<'_>) -> Res<V> {
    r.u16()?;
    Ok(V::from(r.u32()?))
}

/// The version records: a u32 version, a u32, a u32 whose low half counts
/// the records, and the records.
fn version_records(r: &mut Reader<'_>) -> Res<()> {
    r.u32()?;
    r.u32()?;
    let records = r.u32()? & 0xffff;
    for _ in 0..records {
        r.u32()?;
        r.u32()?;
        r.u32()?;
        r.expect_bytes(&[0xff; 4], "version record -1")?;
        match r.u32()? {
            0 => {
                if r.u32()? != 0 {
                    r.ptr(None)?;
                } else {
                    r.u32()?;
                }
            }
            words @ 1..=VERSION_RECORD_WORDS => {
                let skip = entries(words)?
                    .checked_mul(4)
                    .ok_or_else(|| bad("version record skip overflow"))?;
                r.skip(skip);
                r.skip(VERSION_RECORD_TAIL);
            }
            _ => return Err(bad(format!("version record flag at +{}", r.p))),
        }
    }
    Ok(())
}

const UNIT_VALUE_AT: usize = 8;
const UNIT_VALUE_MIN: f64 = 1.0e-12;
const UNIT_VALUE_MAX: f64 = 1.0e12;

/// The text font of the detailing settings that end at `end`: the first string that the eight slots
/// of a character format follow.
fn document_text(r: &mut Reader<'_>, end: usize) -> Res<Option<DocumentText>> {
    let found = (r.p..end).find_map(|at| {
        let slots = r.cstring_end(at).filter(|&slots| slots < end)?;
        let mut values = [0.0; 8];
        for (value, offset) in values.iter_mut().zip((0..).step_by(8)) {
            *value = r.pf64(slots.checked_add(offset)?).ok()?;
        }
        let [height, _, _, _, width, _, _, last] = values;
        if width != 1.0 || last != 1.0 {
            return None;
        }
        let size = if height == POINT_SIZED {
            TextSize::Points(r.pu32(slots.checked_add(8)?).ok()?)
        } else if height > 0.0 && height < 1.0 {
            TextSize::CapHeight(height)
        } else {
            return None;
        };
        Some((at, size))
    });
    let Some((at, size)) = found else {
        return Ok(None);
    };
    let back = std::mem::replace(&mut r.p, at);
    let font = r.cstring();
    r.p = back;
    Ok(Some(DocumentText { font: font?, size }))
}

/// `moRelMgr_c`: the relations, a u16, the detailing settings and the
/// parameter list, which ends where the environment folder is declared. A unit
/// object in the settings opens with a small nonzero u32 kind, and its value is zero or has a
/// magnitude from [`UNIT_VALUE_MIN`] to [`UNIT_VALUE_MAX`].
pub(crate) fn relmgr(r: &mut Reader<'_>) -> Res<V> {
    let relations = r.u16()?;
    for _ in 0..relations {
        r.ptr(Some(&["moRelation_c"]))?;
        r.mark();
    }
    r.u16()?;
    let declared_end = r.find(ENV_FOLDER_DECLARATION, r.p, r.len());
    let stored_end = || {
        // A stored form-tool part writes no environment folder; its units table follows.
        r.st.part.root.and_then(|_| {
            (r.p..r.len()).find(|&q| isclass(r, q, &["moUnitsTable_c"]).unwrap_or(false))
        })
    };
    let Some(end) = declared_end.or_else(stored_end) else {
        return Err(bad("relation manager: no environment folder"));
    };
    r.document_text = document_text(r, end)?;
    let mut objects = 0_u32;
    while r.p.checked_add(1).is_some_and(|next| next < end) {
        let at = r.p;
        let held = r.tagged_class_at(at).cloned();
        let declared = declaration_at(r.b, at)
            .as_ref()
            .is_some_and(Declaration::is_distinct);
        let body = r.tag_end(at);
        let kind = r.pu32(body).unwrap_or(0);
        let unit = held.as_deref().is_some_and(|class| {
            (class.ends_with("Units_c")
                && (1..UNIT_KIND_LIMIT).contains(&kind)
                && body.checked_add(UNIT_VALUE_AT).is_some_and(|val_at| {
                    r.pf64(val_at).is_ok_and(|v| {
                        v == 0.0 || (UNIT_VALUE_MIN..=UNIT_VALUE_MAX).contains(&v.abs())
                    })
                }))
                || (class.ends_with("Parameter_c") && parameter_header_at(r, body))
        });
        if declared || unit {
            let read = r.attempt(|r| {
                let outer = std::mem::replace(&mut r.st.part.settings, true);
                r.ptr(None)?;
                r.st.part.settings = outer;
                if r.p > end {
                    return Err(bad("settings object past the end of its block"));
                }
                Ok(())
            })?;
            if read.is_ok() {
                objects = objects
                    .checked_add(1)
                    .ok_or_else(|| bad("relation manager object count overflow"))?;
                continue;
            }
        }
        r.p = at
            .checked_add(1)
            .ok_or_else(|| bad("relation manager cursor overflow"))?;
    }
    r.p = end;
    if declared_end.is_none() {
        stored_part_tail(r)?;
    }
    Ok(V::from(objects))
}

/// Whether a parameter object's scalar header starts at `body`: six zero
/// bytes and the bytes `00 40`, then the null object identifier `ff ff ff ff`.
/// A `moNodeName_c` object written in place can come before the header; if
/// not, zero or two zero bytes come before it.
fn parameter_header_at(r: &Reader<'_>, body: usize) -> bool {
    let header_at = |at: usize| {
        r.zeros(at, 6)
            && at.checked_add(6).is_some_and(|p| r.eq(p, &[0, 0x40]))
            && at.checked_add(8).is_some_and(|p| r.eq(p, &[0xff; 4]))
    };
    match in_place_name_end(r, body) {
        Some(end) => header_at(end),
        None => [0_usize, 2]
            .into_iter()
            .any(|lead| body.checked_add(lead).is_some_and(header_at)),
    }
}

/// The end of a `moNodeName_c` object written in place at `at`: its class
/// tag or class declaration, then its `CString`.
fn in_place_name_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    isclass(r, at, &["moNodeName_c"])
        .ok()?
        .then(|| r.cstring_end(r.body_at(at).ok()?))?
}

const STORED_PART_NAME_REACH: usize = 32;
const STORED_PART_FACES: usize = 4096;
const STORED_PART_VALUES_REACH: usize = 256;
const STORED_PART_MANAGER_REACH: usize = 64;

fn stored_part_tail(r: &mut Reader<'_>) -> Res<()> {
    r.ptr(Some(&["moUnitsTable_c"]))?;
    r.ptr(Some(&["suObList"]))?;
    while isclass(r, r.p, VIEWS)? {
        r.ptr(Some(VIEWS))?;
    }
    r.u8()?;
    r.expect_bytes(
        &[50, 0, 0, 0, 108, 0, 0, 0],
        "stored part u32 50 and u32 108",
    )?;
    r.ptr(Some(&["moFeatColorTab_c"]))?;
    r.ptr(Some(&["moSketchBlockMgr_c"]))?;
    let run = (0..STORED_PART_MANAGER_REACH)
        .find(|&z| {
            r.zeros(r.p, z)
                && r.p
                    .checked_add(z)
                    .is_some_and(|at| isclass(r, at, MANAGERS).unwrap_or(false))
        })
        .ok_or_else(|| bad(format!("stored part: no manager after +{}", r.p)))?;
    r.skip(run);
    if isclass(r, r.p, &["moCThreadRefMgr_c"])? {
        r.ptr(Some(&["moCThreadRefMgr_c"]))?;
    }
    r.ptr(Some(&["moPrtExplViewManager_c"]))?;
    r.expect_zeros(8, "stored part view manager zero bytes")?;
    r.expect_bytes(&[0xff; 8], "stored part view manager ff bytes")?;
    r.skip(26);
    r.u32()?;
    r.expect_zeros(8, "stored part end zero bytes")?;
    r.st.part.root = None;
    // The form-tool instance's fields after its definition: zero bytes, the
    // configuration name, a little-endian u32, the external object of the definition's
    // file and values up to the next object.
    let name_reach =
        r.p.checked_add(STORED_PART_NAME_REACH)
            .ok_or_else(|| bad("stored part name reach overflow"))?;
    let name = r
        .find(&STRING_MARKER, r.p, name_reach)
        .filter(|&at| at.checked_sub(r.p).is_some_and(|len| r.zeros(r.p, len)))
        .ok_or_else(|| bad(format!("stored part: no configuration name after +{}", r.p)))?;
    r.p = name;
    r.cstring()?;
    r.u32()?;
    r.ptr(Some(&["moExtObject_c"]))?;
    skip_to_object(r)?;
    // The instance's faces, values between them, and its `moCompFeature_c`.
    let mut faces = 0_usize;
    while !isclass(r, r.p, &["moCompFeature_c"])? {
        if faces == STORED_PART_FACES {
            return Err(bad(format!("stored part: faces at +{}", r.p)));
        }
        r.ptr(None)?;
        faces = faces
            .checked_add(1)
            .ok_or_else(|| bad("stored part face count overflow"))?;
        skip_to_object(r)?;
    }
    r.ptr(Some(&["moCompFeature_c"]))?;
    // Its bodies: u32 `1` and a compressed body, after u16 `0` from the second.
    loop {
        let lead = if r.eq(r.p, &[1, 0, 0, 0])
            && r.p
                .checked_add(4)
                .is_some_and(|at| isblob(r, at).unwrap_or(false))
        {
            4
        } else if r.zeros(r.p, 2)
            && r.p.checked_add(2).is_some_and(|at| r.eq(at, &[1, 0, 0, 0]))
            && r.p
                .checked_add(6)
                .is_some_and(|at| isblob(r, at).unwrap_or(false))
        {
            6
        } else {
            break;
        };
        r.skip(lead);
        super::sketch::blob(r)?;
    }
    skip_to_object(r)
}

fn skip_to_object(r: &mut Reader<'_>) -> Res<()> {
    let reach =
        r.p.checked_add(STORED_PART_VALUES_REACH)
            .ok_or_else(|| bad("stored part values reach overflow"))?;
    let next = (r.p..reach)
        .find(|&q| objat(r, q))
        .ok_or_else(|| bad(format!("stored part: no object after +{}", r.p)))?;
    r.jump(next)?;
    Ok(())
}

pub(crate) fn envfolder(r: &mut Reader<'_>) -> Res<V> {
    feature(r, "moEnvFolder_c")
}

/// A light: a feature, three f64, twenty bytes, a `CString`, twelve bytes,
/// f64, u32, f64, u32; a directional light adds three f64 and eight bytes.
pub(crate) fn light(r: &mut Reader<'_>, class: &str) -> Res<V> {
    let head = feature(r, class)?;
    light_body(r, class == "moDirectionLight_c")?;
    Ok(head)
}

fn light_body(r: &mut Reader<'_>, directional: bool) -> Res<()> {
    f64s(r, 3)?;
    r.skip(20);
    r.cstring()?;
    r.skip(12);
    r.f64()?;
    r.u32()?;
    r.f64()?;
    r.u32()?;
    if directional {
        f64s(r, 3)?;
        r.skip(8);
    }
    Ok(())
}

/// `moView_c` and `moAnnotationView_c`: a `CString`, a flag byte, nine f64
/// when set, 119 bytes (115 before 15000); a view then writes a u16, an
/// annotation view 50 bytes.
pub(crate) fn view(r: &mut Reader<'_>, class: &str) -> Res<V> {
    let name = r.cstring()?;
    if r.u8()? != 0 {
        f64s(r, 9)?;
    }
    r.skip(if version(r)? >= VIEW_LONG_SINCE {
        119
    } else {
        115
    });
    if class == "moAnnotationView_c" {
        r.skip(if version(r)? >= ANNOTATION_VIEW_LONG_TAIL_SINCE {
            ANNOTATION_VIEW_TAIL
        } else {
            ANNOTATION_VIEW_SHORT_TAIL
        });
    } else {
        r.u16()?;
    }
    Ok(V::Str(name))
}

fn manager_declaration(r: &Reader<'_>, from: usize) -> Option<usize> {
    let mut at = from;
    loop {
        at = r.find(DECLARATION, at, r.len())?;
        if declaration_at(r.b, at)
            .filter(Declaration::is_distinct)
            .is_some_and(|decl| MANAGERS.contains(&decl.name))
        {
            return Some(at);
        }
        at = at.checked_add(DECLARATION.len())?;
    }
}

/// `moFeatColorTab_c`: a u32 count, that many entries (a visual-properties
/// body and a u32 key) and 14 bytes.
pub(crate) fn featcolortab(r: &mut Reader<'_>) -> Res<V> {
    let n = count(r, "feature colour")?;
    for _ in 0..n {
        visual_body(r)?;
        r.u32()?;
    }
    r.skip(FEATURE_COLOUR_TAIL);
    Ok(V::from(n))
}

/// `moSketchBlockMgr_c`: a feature, twelve more bytes of its identifier, u32,
/// an object pointer, a counted list of block entries, a u32, a `suObList`, u32, u32, a counted identifier
/// list, 30 bytes (26 before 12000; or a u16, a u32, a counted u32 list and 20 bytes), a `moPMarkRecord_c` (a null pointer and the record in
/// place, or a pointer), a `suObList`, a u32 and two `CString` values.
pub(crate) fn sketchblockmgr(r: &mut Reader<'_>) -> Res<V> {
    let head = feature(r, "moSketchBlockMgr_c")?;
    r.skip(12);
    r.u32()?;
    r.ptr(None)?;
    let blocks = count(r, "sketch block")?;
    for _ in 0..blocks {
        r.u32()?;
        match r.u32()? {
            1 => r.skip(SKETCH_BLOCK_IDENTIFIER),
            2 => {
                r.u32()?;
                r.expect_zeros(12, "sketch block definition zero bytes")?;
                r.skip(SKETCH_BLOCK_IDENTIFIER);
            }
            kind => return Err(bad(format!("sketch block kind {kind}"))),
        }
    }
    r.u32()?;
    r.ptr(Some(&["suObList"]))?;
    r.u32()?;
    r.u32()?;
    let k = count(r, "sketch block identifier")?;
    let skip = entries(k)?
        .checked_mul(4)
        .ok_or_else(|| bad("sketch block identifier skip overflow"))?;
    r.skip(skip);
    if version(r)? < SKETCH_BLOCK_LONG_GAP_SINCE {
        r.skip(SKETCH_BLOCK_SHORT_GAP);
    } else if r
        .p
        .checked_add(SKETCH_BLOCK_GAP)
        .is_some_and(|at| mark_record_at(r, at))
    {
        r.skip(SKETCH_BLOCK_GAP);
    } else {
        r.u16()?;
        r.u32()?;
        let words = count(r, "sketch block word")?;
        let skip = entries(words)?
            .checked_mul(4)
            .ok_or_else(|| bad("sketch block word skip overflow"))?;
        r.skip(skip);
        r.skip(SKETCH_BLOCK_GAP_TAIL);
    }
    if let Some(z) = (2..=SKETCH_BLOCK_NULL_MARK).find(|&z| {
        r.zeros(r.p, z)
            && r.p
                .checked_add(z)
                .is_some_and(|at| isclass(r, at, &["suObList"]).unwrap_or(false))
    }) {
        // No mark record: zero bytes up to the list.
        r.skip(z);
    } else if r.zeros(r.p, 2) {
        r.skip(2);
        pmarkrecord(r)?;
    } else {
        r.ptr(Some(&["moPMarkRecord_c"]))?;
    }
    r.ptr(Some(&["suObList"]))?;
    r.u32()?;
    r.cstring()?;
    r.cstring()?;
    Ok(head)
}

const SKETCH_BLOCK_NULL_MARK: usize = 64;

/// Whether a `moPMarkRecord_c` starts at `at`: a null pointer and the record
/// in place (its kind from 1), or an object.
fn mark_record_at(r: &Reader<'_>, at: usize) -> bool {
    (r.zeros(at, 2)
        && at
            .checked_add(2)
            .is_some_and(|p| r.pu32(p).is_ok_and(|x| (1..=MARK_KIND).contains(&x))))
        || objat(r, at)
}

/// `moPMarkRecord_c`: u32 X, a further u32 when X is 2 or more, a counted
/// list of six-byte entries, u32 f, a feature in place when f is 1, a u16
/// and 30 bytes.
pub(crate) fn pmarkrecord(r: &mut Reader<'_>) -> Res<V> {
    let x_at = r.p;
    let x = r.u32()?;
    if x == 0 || x > MARK_KIND {
        return Err(bad(format!("mark record kind {x}")));
    }
    let zero_form = r.zeros(r.p, 4)
        && r.p
            .checked_add(4)
            .is_some_and(|at| r.pu32(at).is_ok_and(|w| w > MARK_ENTRIES))
        && r.p.checked_add(8).is_some_and(|at| r.zeros(at, 8));
    let range_form = r.pu32(r.p).is_ok_and(|f| f > 1)
        && r.p
            .checked_add(4)
            .is_some_and(|at| r.pu32(at).is_ok_and(|one| one <= 1))
        && r.p
            .checked_add(8)
            .is_some_and(|at| r.pu32(at).ok() == r.pu32(r.p).ok())
        && r.p.checked_add(12).is_some_and(|at| r.zeros(at, 16));
    if x >= 2 && (zero_form || range_form) {
        // The feature stream's mark record forms: flag `0` and twelve bytes that open with a word,
        // or a range (a flag, u32 `0` or `1`, the flag again and sixteen zero bytes).
        r.p = x_at;
        return super::feature::pmark(r);
    }
    if x >= 2 {
        r.u32()?;
    }
    let n = count(r, "mark record entry")?;
    for _ in 0..n {
        super::feature::short_or_long_ref(r)?;
        r.u32()?;
    }
    let f = r.u32()?;
    if f == 1 {
        feature(r, "moPMarkRecord_c")?;
    }
    r.u16()?;
    r.skip(30);
    Ok(V::from(x))
}

/// `moCThreadRefMgr_c`: 15, 19 or 23 zero bytes, u32, u32 b, u32 n; or
/// thread records in place of the zero bytes.
pub(crate) fn threadrefmgr(r: &mut Reader<'_>) -> Res<V> {
    let v = version(r)?;
    let zeros = if v >= THREAD_23_SINCE {
        23
    } else if v >= THREAD_19_SINCE {
        19
    } else {
        15
    };
    let (b, n) = if r.zeros(r.p, zeros) {
        r.skip(zeros);
        r.u32()?;
        (r.u32()?, r.u32()?)
    } else {
        (r.u32()?, r.u32()?)
    };
    if r.p
        .checked_add(4)
        .is_some_and(|at| isclass(r, at, &["moDervPartCTRefEntHolder_c"]).unwrap_or(false))
    {
        // A derived part's holders of its source threads' entities: a u32 count and the holders.
        let holders = r.u32()?;
        for _ in 0..holders {
            r.ptr(Some(&["moDervPartCTRefEntHolder_c"]))?;
        }
    }
    if b != 0 || n != 0 {
        let Some(end) = r.find(EXPLODED_VIEW_DECLARATION, r.p, r.len()) else {
            return Err(bad(format!("thread reference manager: {b} {n} records")));
        };
        r.p = end;
    }
    Ok(V::from(n))
}

const THREAD_HOLDER_ZEROS: usize = 8;

/// `moDervPartCTRefEntHolder_c`: a u32, the identity hops of a source thread entity
/// (`moDerivedSurfIdRep_c` objects), eight zero bytes and two u32.
pub(crate) fn thread_holder(r: &mut Reader<'_>) -> Res<V> {
    let entity = r.u32()?;
    let mut hops = Vec::new();
    while isclass(r, r.p, &["moDerivedSurfIdRep_c"])? {
        hops.push(V::from(r.ptr(None)?));
    }
    r.expect_zeros(THREAD_HOLDER_ZEROS, "thread holder zero bytes")?;
    let words = vec![V::from(r.u32()?), V::from(r.u32()?)];
    Ok(V::map([
        ("entity", V::from(entity)),
        ("hops", V::List(hops)),
        ("words", V::List(words)),
    ]))
}

const ASSEMBLY_TIMINGS_BYTES: usize = 14;

pub(crate) fn assembly_timings(r: &mut Reader<'_>) -> Res<V> {
    let bytes = r.slice(r.p, ASSEMBLY_TIMINGS_BYTES).to_vec();
    if bytes.len() != ASSEMBLY_TIMINGS_BYTES {
        return Err(bad("assembly timings body"));
    }
    r.skip(ASSEMBLY_TIMINGS_BYTES);
    Ok(V::Bytes(bytes))
}

pub(crate) fn explviewmanager(r: &mut Reader<'_>) -> Res<V> {
    let class = r.last_class().map_or_else(String::new, |c| c.to_string());
    feature(r, &class)
}

/// `moRelation_c`: the line text, six bytes, the assigned side, a u32, the
/// unit name and zero bytes.
pub(crate) fn relation(r: &mut Reader<'_>) -> Res<V> {
    let text = r.cstring()?;
    r.skip(6);
    r.ptr(Some(&["moRelEquationSide_c"]))?;
    let unit_reach =
        r.p.checked_add(RELATION_UNIT_GAP)
            .ok_or_else(|| bad("relation unit reach overflow"))?;
    let Some(unit) = r.find(&STRING_MARKER, r.p, unit_reach) else {
        return Err(bad("relation: no unit name"));
    };
    r.p = unit;
    r.cstring()?;
    while r.p.checked_add(1).is_some_and(|next| next < r.len()) && r.zeros(r.p, 2) {
        r.skip(2);
    }
    Ok(V::Str(text))
}

/// `moRelEquationSide_c`: a u16 token count, the tokens, the side's text,
/// eight bytes, a reference to the relation and the next side or null.
pub(crate) fn equationside(r: &mut Reader<'_>) -> Res<V> {
    let n = r.u16()?;
    for _ in 0..n {
        token(r)?;
    }
    let text = r.cstring()?;
    r.skip(8);
    r.ptr(None)?;
    r.ptr(Some(&["moRelEquationSide_c"]))?;
    Ok(V::Str(text))
}

/// One token: an operator, value or comment object; or a dimension or
/// global-variable reference, a value string for a variable, the name and
/// four u32.
fn token(r: &mut Reader<'_>) -> Res<()> {
    if objat(r, r.p) {
        let held = r.ptr(Some(TOKEN_CLASSES))?;
        if held
            .class()
            .is_some_and(|class| WORD_TOKEN_CLASSES.contains(&class))
        {
            return Ok(());
        }
    }
    // A variable's value string stands before its name.
    if cadmpeg_core::mfc_string::text_range(r.b, r.p)
        .is_some_and(|value| r.eq(value.end, &STRING_MARKER))
    {
        r.cstring()?;
    }
    wordtoken(r)?;
    Ok(())
}

/// `moRelOperator_c`, `moRelValue_c` and `moRelComment_c`: a counted string
/// and four u32.
pub(crate) fn wordtoken(r: &mut Reader<'_>) -> Res<V> {
    let (range, _, end) = crate::equation::token_body_at(r.b, r.p).ok_or_else(|| {
        if r.p >= r.len()
            || r.eq(r.p, &STRING_MARKER)
            || cadmpeg_core::mfc_string::text_range(r.b, r.p).is_some()
        {
            Stop::End(r.p)
        } else {
            bad(format!("relation word token at +{}", r.p))
        }
    })?;
    let text = r.retained_utf16(range, "retain SLDPRT relation token")?;
    r.p = end;
    Ok(V::Str(text))
}

/// `moRelDimension_c`: four zero bytes, the `moDimRefWrapper_c` and the
/// dimension's handle objects.
pub(crate) fn reldimension(r: &mut Reader<'_>) -> Res<V> {
    r.expect_zeros(4, "relation dimension zero bytes")?;
    let wrapper = r.ptr(Some(&["moDimRefWrapper_c"]))?;
    let Some(name) = quoted_name(r, r.p) else {
        return Err(bad("relation dimension: no name token"));
    };
    while r.p < name && !r.eq(r.p, &STRING_MARKER) {
        let saved = r.snapshot();
        match r.ptr(None) {
            Ok(_) => {}
            Err(Stop::Unknown(class)) if class.is_empty() => {
                r.restore(saved);
                break;
            }
            // Keeps the classes and objects counted so far: a later tag can name them.
            Err(Stop::Bad(_) | Stop::Unknown(_))
                if r.p > name || r.find(DECLARATION, r.p, name).is_none() =>
            {
                break
            }
            Err(stop) => return Err(stop),
        }
    }
    r.p = name;
    Ok(V::from(wrapper))
}

pub(crate) fn dimrefwrapper(r: &mut Reader<'_>) -> Res<V> {
    Ok(V::from(r.f64()?))
}

pub(crate) fn relglobalvar(r: &mut Reader<'_>) -> Res<V> {
    r.u16()?;
    let wrapper = r.ptr(Some(&["moGlobalVarRefWrapper_c"]))?;
    while !r.eq(r.p, &STRING_MARKER) {
        r.ptr(None)?;
    }
    Ok(V::from(wrapper))
}

pub(crate) fn relsharedparam(r: &mut Reader<'_>) -> Res<V> {
    let wrapper = r.ptr(Some(&["moParameterRefWrapper_c"]))?;
    while !r.eq(r.p, &STRING_MARKER) {
        r.ptr(None)?;
    }
    r.cstring()?;
    let Some(name) = quoted_name(r, r.p) else {
        return Err(bad("shared parameter: no name token"));
    };
    r.p = name;
    Ok(V::from(wrapper))
}

pub(crate) fn compglobalvar(r: &mut Reader<'_>) -> Res<V> {
    let component = r.ptr(Some(&["moUnitComponent_c"]))?;
    let reach =
        r.p.checked_add(GLOBAL_VAR_GAP)
            .ok_or_else(|| bad("global variable reach overflow"))?;
    let Some(name) = r.find(&STRING_MARKER, r.p, reach) else {
        return Err(bad("global variable: no name"));
    };
    r.p = name;
    Ok(V::from(component))
}

fn quoted_name(r: &Reader<'_>, from: usize) -> Option<usize> {
    let reach = from.checked_add(NAME_TOKEN_REACH)?;
    let mut at = from;
    loop {
        at = r.find(&STRING_MARKER, at, reach)?;
        let text = text_range(r.b, at);
        if text.is_some_and(|text| {
            !text.is_empty() && r.eq(text.start, &[b'"', 0]) && r.eq(text.end, &[1, 0, 0, 0])
        }) {
            return Some(at);
        }
        at = at.checked_add(3)?;
    }
}

/// `moLogs_c`: a u16 count and that many `moStamp_c` objects, a u32 index and the logged item's
/// name.
pub(crate) fn logs(r: &mut Reader<'_>) -> Res<V> {
    let n = r.u16()?;
    let stamps = (0..n)
        .map(|_| r.ptr(Some(&["moStamp_c"])).map(V::from))
        .collect::<Res<Vec<_>>>()?;
    let index = r.u32()?;
    let name = r.cstring()?;
    Ok(V::map([
        ("stamps", V::List(stamps)),
        ("index", V::from(index)),
        ("name", V::Str(name)),
    ]))
}

pub(crate) fn stamp(r: &mut Reader<'_>) -> Res<V> {
    let kind = r.u16()?;
    let word = r.u32()?;
    let time = r.u32()?;
    let action = r.cstring()?;
    Ok(V::map([
        ("kind", V::from(u32::from(kind))),
        ("word", V::from(word)),
        ("time", V::from(time)),
        ("action", V::Str(action)),
    ]))
}

pub(crate) fn string_array(r: &mut Reader<'_>) -> Res<V> {
    let n = r.u16()?;
    let strings = (0..n)
        .map(|_| r.cstring().map(V::Str))
        .collect::<Res<Vec<_>>>()?;
    Ok(V::List(strings))
}

/// `moHeader_c`: a u32, two `su_CStringArray` objects and the list of `moLogs_c` objects.
pub(crate) fn header(r: &mut Reader<'_>) -> Res<V> {
    let word = r.u32()?;
    let names = r.ptr(Some(&["su_CStringArray"]))?;
    let others = r.ptr(Some(&["su_CStringArray"]))?;
    let logs = r.ptr(Some(&["suObList"]))?;
    Ok(V::map([
        ("word", V::from(word)),
        ("names", V::from(names)),
        ("others", V::from(others)),
        ("logs", V::from(logs)),
    ]))
}

const ROOT_CLASS_TAG: u16 = 0x8001;

pub(crate) fn form_tool(r: &mut Reader<'_>) -> Res<V> {
    if r.u16()? != ROOT_CLASS_TAG {
        return Err(bad("form tool root class tag"));
    }
    let root = r.counter;
    r.bump_counter()?;
    let prev_root = r.st.part.root;
    let prev_header = r.st.part.header;
    r.st.part.root = Some(root);
    r.st.part.header = true;
    let result = (|| {
        let word = r.u32()?;
        let header = r.ptr(Some(&["moHeader_c"]))?;
        Ok(V::map([
            ("root", V::from(root)),
            ("word", V::from(word)),
            ("header", V::from(header)),
        ]))
    })();
    if result.is_err() {
        r.st.part.root = prev_root;
        r.st.part.header = prev_header;
    }
    result
}

const FAVORITE_ITEMS: u16 = 4096;

/// `moFavoriteFolder_c`: the folder, then u32 `0` and u32 `1`, or u32 `1`
/// alone before an object, or nothing when the next object starts at once.
/// A compound-file part's folder writes a u16 count, zero included, and that
/// many item objects.
pub(crate) fn favfolder(r: &mut Reader<'_>, _c: &str) -> Res<V> {
    let n = feature(r, "moFavoriteFolder_c")?;
    if objat(r, r.p) {
        return Ok(n);
    }
    if r.eq(r.p, &[1, 0, 0, 0]) && r.p.checked_add(4).is_some_and(|at| objat(r, at)) {
        r.skip(4);
        return Ok(n);
    }
    let k = r.pu16(r.p)?;
    let fewest = u16::from(
        super::feature::ver_or(r, 99999) >= super::feature::FIRST_BLOCK_CONTAINER_VERSION,
    );
    if (fewest..=FAVORITE_ITEMS).contains(&k) && r.p.checked_add(2).is_some_and(|at| objat(r, at)) {
        // A u16 count and that many item objects, as in a history folder.
        skip_counted_ptrs(r, FAVORITE_ITEMS, "item count")?;
        return Ok(n);
    }
    r.expect_zeros(4, "")?;
    r.expect_bytes(&[1, 0, 0, 0], "")?;
    Ok(n)
}

/// `moSelectionSetData_c`: a history item's head (u16 `0`, four u32 and a
/// `CString`), i32 `-1`, the set's name, a u16 count and that many
/// `moSelectionItemData_c` objects.
pub(crate) fn selset(r: &mut Reader<'_>) -> Res<V> {
    r.expect_bytes(&[0, 0], "selection set u16 0")?;
    for _ in 0..4 {
        r.u32()?;
    }
    r.cstring()?;
    r.expect_bytes(&[0xff; 4], "selection set -1")?;
    let name = r.cstring()?;
    skip_counted_ptrs(r, FAVORITE_ITEMS, "selection set item count")?;
    Ok(V::from(name))
}

pub(crate) fn selfolder(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moSelectionSetFolder_c")?;
    let k = r.pu16(r.p)?;
    if (1..=FAVORITE_ITEMS).contains(&k) && r.p.checked_add(2).is_some_and(|at| objat(r, at)) {
        // A u16 count and that many selection sets.
        skip_counted_ptrs(r, FAVORITE_ITEMS, "selection set count")?;
        return Ok(n);
    }
    r.expect_bytes(&[0, 0], "")?;
    r.expect_bytes(&[1, 0, 0, 0], "")?;
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::{visual_body, wordtoken};
    use crate::carchive::reader::{Reader, Stop};
    use crate::test_support::carchive::read_with;

    #[test]
    fn visual_body_decodes_unpaired_surrogate_lossily() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&0x1122_3344_u32.to_le_bytes()); // colour
        bytes.extend_from_slice(&[0; 8]); // two u32 words
        bytes.extend_from_slice(&[0xff, 0xfe, 0xff, 0x00]); // leading CString
        bytes.extend_from_slice(&[0xff, 0xfe, 0xff, 0x02, b'A', 0x00, 0x00, 0xd8]);
        bytes.extend_from_slice(&[0; 48]); // six f64
        bytes.extend_from_slice(&[0; 24]); // flag 0 + 20 bytes
        bytes.extend_from_slice(&[0xff, 0xfe, 0xff, 0x00]);
        bytes.extend_from_slice(&[0; 12]); // u32 0, u32 0, v < 12000 u32 0
        bytes.extend_from_slice(&[0xff, 0xfe, 0xff, 0x00]);
        bytes.extend_from_slice(&[0; 8]); // two u32
        bytes.extend_from_slice(&[0xff, 0xfe, 0xff, 0x00]);
        bytes.extend_from_slice(&[0; 20]);
        read_with(&bytes, Some(10_000), |r| {
            let value = visual_body(r).expect("lossy visual material");
            assert_eq!(value.get("material").as_str(), Some("A\u{fffd}"));
        });
    }

    #[test]
    fn visual_body_returns_end_on_cut_or_missing_string() {
        for bytes in [
            &[][..],
            &[0; 12][..],
            &[
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xfe, 0xff, 0x02, b'A', 0x00,
            ][..],
            &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xfe, 0xff, 0x00][..],
            &[
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xfe, 0xff, 0x00, 0xff, 0xfe, 0xff, 0x02,
                b'A', 0x00,
            ][..],
        ] {
            read_with(bytes, Some(10_000), |r| {
                assert_eq!(visual_body(r), Err(Stop::End(0)), "{bytes:?}");
            });
        }
    }

    #[test]
    fn the_document_font_is_the_first_string_with_the_slots_of_a_format() {
        use crate::carchive::reader::{DocumentText, TextSize};

        let name = |text: &str| {
            let mut bytes = vec![0xff, 0xfe, 0xff, u8::try_from(text.len()).unwrap()];
            bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
            bytes
        };
        let slots = |height: f64, points: u32| {
            let mut bytes = height.to_le_bytes().to_vec();
            bytes.extend(u64::from(points).to_le_bytes());
            for value in [0.0, 0.001, 1.0, 0.0, 0.0, 1.0_f64] {
                bytes.extend(value.to_le_bytes());
            }
            bytes
        };
        for (height, points, size) in [
            (0.0035, 0, TextSize::CapHeight(0.0035)),
            (-1.0, 12, TextSize::Points(12)),
        ] {
            let mut bytes = [name("unit"), vec![0; 90], name("Font A")].concat();
            bytes.extend(slots(height, points));
            bytes.extend(name("Font B"));
            bytes.extend(slots(0.001, 0));
            read_with(&bytes, None, |r| {
                let font = "Font A".to_owned();
                let found = super::document_text(r, bytes.len()).unwrap();
                assert_eq!(found, Some(DocumentText { font, size }));
                assert_eq!(r.p, 0);
                assert_eq!(super::document_text(r, 80).unwrap(), None);
            });
        }
    }

    #[test]
    fn reldimension_keeps_the_class_that_a_failed_pointer_declared() {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut bytes = vec![0; 4];
        crate::declaration::push_declaration(&mut bytes, 1, "moDimRefWrapper_c").unwrap();
        bytes.extend(1.0_f64.to_le_bytes());
        crate::declaration::push_declaration(&mut bytes, 1, "moNoSuchClass_c").unwrap();
        bytes.extend([0xff, 0xfe, 0xff, 2, b'"', 0, b'D', 0, 1, 0, 0, 0]);
        let later = bytes.len();
        bytes.extend(0x8003_u16.to_le_bytes());
        let mut r = Reader::new(
            &ctx,
            &bytes,
            0,
            std::collections::HashMap::default(),
            1,
            None,
        );
        super::reldimension(&mut r).unwrap();
        r.p = later;
        assert!(matches!(r.ptr(None), Err(Stop::Unknown(class)) if &*class == "moNoSuchClass_c"));
    }

    #[test]
    fn wordtoken_decodes_unpaired_surrogate_lossily() {
        let mut bytes = vec![0xff, 0xfe, 0xff, 0x02, b'A', 0x00, 0x00, 0xd8];
        bytes.extend_from_slice(&[0; 16]);
        read_with(&bytes, None, |r| {
            let value = wordtoken(r).expect("lossy relation token");
            assert_eq!(value.as_str(), Some("A\u{fffd}"));
        });
    }

    #[test]
    fn wordtoken_returns_end_on_cut_or_missing_string() {
        for bytes in [
            &[][..],
            &[0xff, 0xfe, 0xff, 0x02, b'A', 0x00][..],
            &[0xff, 0xfe, 0xff, 0x01, b'A', 0x00, 0x00, 0x00][..],
        ] {
            read_with(bytes, None, |r| {
                assert_eq!(wordtoken(r), Err(Stop::End(0)), "{bytes:?}");
            });
        }
    }
}
