// SPDX-License-Identifier: Apache-2.0
//! The rules of a configuration object stream (`Contents/Config-N`): the
//! `moPart_c` object and the objects it holds.

#[cfg(test)]
mod tests;

use super::super::reader::{bad, Reader, Res, Stop, V};
use super::feature::{feature, isblob, isclass, named, objat};

/// The first `swVersion` whose marker block writes a leading u32.
const MARKER_COUNTED_SINCE: u32 = 12_000;
/// The first `swVersion` whose marker block writes 82 bytes after its points.
const MARKER_LONG_SINCE: u32 = 13_000;
/// The first `swVersion` whose marker block lists eight-byte entries.
const MARKER_ENTRIES_SINCE: u32 = 19_000;
/// The bytes after the entries of a `moFeatColorTab_c`.
const FEATURE_COLOUR_TAIL: usize = 14;
/// The first `swVersion` whose visual-properties end opens with a `CString`
/// in place of a u32.
const VISUAL_END_STRING_SINCE: u32 = 12_000;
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
/// The bytes after the last `CString` of a visual-properties tail.
const VISUAL_TAIL_BYTES: usize = 20;
/// The bound of the u32 kind that opens a unit object.
const UNIT_KIND_LIMIT: u32 = 0x100;
/// The bytes after the identifiers of a `moSketchBlockMgr_c`.
const SKETCH_BLOCK_GAP: usize = 30;
/// The bytes after the counted words that can follow a `moSketchBlockMgr_c`'s
/// identifiers in place of those 30 bytes.
const SKETCH_BLOCK_GAP_TAIL: usize = 20;
/// The bytes after the identifiers of a `moSketchBlockMgr_c` before
/// `swVersion` 12000.
const SKETCH_BLOCK_SHORT_GAP: usize = 26;
/// The first `swVersion` whose `moSketchBlockMgr_c` writes 30 bytes after its
/// identifiers.
const SKETCH_BLOCK_LONG_GAP_SINCE: u32 = 12_000;
/// The identifier bytes of a `moSketchBlockMgr_c` block entry.
const SKETCH_BLOCK_IDENTIFIER: usize = 16;
/// The view classes of a part.
const VIEWS: &[&str] = &["moView_c", "moAnnotationView_c"];
/// The bytes an annotation view writes after the common view body.
const ANNOTATION_VIEW_TAIL: usize = 50;
/// The bytes an annotation view writes after the common view body before
/// `swVersion` 12000.
const ANNOTATION_VIEW_SHORT_TAIL: usize = 34;
/// The first `swVersion` whose annotation view writes 50 bytes after the
/// common view body.
const ANNOTATION_VIEW_LONG_TAIL_SINCE: u32 = 12_000;
/// The first `swVersion` whose view writes 119 bytes after its frame.
const VIEW_LONG_SINCE: u32 = 15_000;
/// The declaration of the environment folder that follows the relation manager.
const ENV_FOLDER_DECLARATION: &[u8] = b"\xff\xff\x01\x00\x0d\x00moEnvFolder_c";
/// The declaration of `moRelMgr_c`.
const RELATION_MANAGER_DECLARATION: &[u8] = b"\xff\xff\x01\x00\x0a\x00moRelMgr_c";
/// The declaration of `moPrtExplViewManager_c`.
const EXPLODED_VIEW_DECLARATION: &[u8] = b"\xff\xff\x01\x00\x16\x00moPrtExplViewManager_c";

/// The lengths of the untagged thread data before a thread reference manager
/// or an exploded-view manager.
const THREAD_DATA: [usize; 2] = [29, 27];
/// The managers that close a part.
const MANAGERS: &[&str] = &["moCThreadRefMgr_c", "moPrtExplViewManager_c"];
/// The first `swVersion` whose thread reference manager opens with 19 zero bytes.
const THREAD_19_SINCE: u32 = 15_000;
/// The first `swVersion` whose thread reference manager opens with 23 zero bytes.
const THREAD_23_SINCE: u32 = 16_000;
/// The largest mark-record kind word.
const MARK_KIND: u32 = 0xffff;
/// The most entries a configuration mark record lists.
const MARK_ENTRIES: u32 = 4096;
/// The most u32 values a version record writes before its eight bytes.
const VERSION_RECORD_WORDS: u32 = 16;
/// The bytes after a version record's u32 values.
const VERSION_RECORD_TAIL: usize = 8;
/// The most bytes between a global variable's component and its name.
const GLOBAL_VAR_GAP: usize = 80;
/// The opening of a class declaration.
const DECLARATION: &[u8] = &[0xff, 0xff, 0x01, 0x00];
/// The most bytes a dimension reference's handle objects span.
const NAME_TOKEN_REACH: usize = 262_144;
/// The most bytes between a relation's side and its unit name.
const RELATION_UNIT_GAP: usize = 12;
/// The classes a relation token can open with.
const TOKEN_CLASSES: &[&str] = &[
    "moRelDimension_c",
    "moRelGlobalVar_c",
    "moRelSharedParam_c",
    "moRelOperator_c",
    "moRelValue_c",
    "moRelComment_c",
    "moRelFunction_c",
];
/// The token classes that hold the token's string and words.
const WORD_TOKEN_CLASSES: &[&str] = &[
    "moRelOperator_c",
    "moRelValue_c",
    "moRelComment_c",
    "moRelFunction_c",
];

/// The most zero bytes before a material body record's identifiers.
const BODY_RECORD_LEAD: usize = 32;
/// The most identifiers a material body record lists.
const BODY_RECORD_IDS: u32 = 64;

/// The most bytes between a part's folders and its visual properties.
const FOLDER_TAIL_REACH: usize = 64;
/// The most entries one counted list of the part holds.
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

fn f64s(r: &mut Reader<'_>, n: usize) -> Res<Vec<V>> {
    (0..n).map(|_| r.f64().map(V::from)).collect()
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
        let folders = r.u16()?;
        for _ in 0..folders {
            r.ptr(None)?;
        }
        if !isclass(r, r.p, &["moVisualProperties_c"])? {
            if let Some(at) = (0..FOLDER_TAIL_REACH)
                .map(|k| r.p + k)
                .find(|&at| isclass(r, at, &["moVisualProperties_c"]).unwrap_or(false))
            {
                r.p = at;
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
        // The assembly block up to the relation manager.
        let Some(at) = r.find(RELATION_MANAGER_DECLARATION, r.p, r.len()) else {
            return Err(bad(format!(
                "config assembly: no relation manager after +{}",
                r.p
            )));
        };
        block = r.slice(r.p, at - r.p).to_vec();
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
            .map(|len| r.p + len)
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

/// How far an assembly configuration's end can hold bytes before its next object.
const ASSEMBLY_TAIL_REACH: usize = 512;
/// The most objects an assembly configuration's end holds before its exploded-view manager.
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
        let Some(next) = (r.p..r.p + ASSEMBLY_TAIL_REACH).find(|&q| objat(r, q)) else {
            return Err(bad(format!("config assembly: no object after +{}", r.p)));
        };
        if next > r.p {
            parts.push(V::Bytes(r.slice(r.p, next - r.p).to_vec()));
            r.p = next;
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
    let tail = r.slice(r.p, r.len() - r.p).to_vec();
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

/// A part's hatch, material, body records, atoms and version records.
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
                && r.pu32(r.p + z)
                    .is_ok_and(|n| (1..=BODY_RECORD_IDS).contains(&n))
                && r.pu32(r.p + z)
                    .ok()
                    .and_then(|n| usize::try_from(n).ok())
                    .is_some_and(|n| r.ffs(r.p + z + 4 + 4 * n, 4))
        }) {
            // Zero bytes before the body's identifiers.
            r.skip(z);
        }
        let ids = count(r, "body identifier")?;
        r.skip(4 * entries(ids)?);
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

/// The marker block: `aaaaaaaa bbbbbbbb`, then per version the points, a
/// fixed block, the next object identifier and the entries.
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
        r.skip(8 * usize::try_from(entries).map_err(|_| bad("marker entries"))?);
        r.u32()?;
    }
    r.expect_zeros(2, "marker u16 0")?;
    Ok(())
}

/// A `moVisualProperties_c` body (written in place or as the object).
/// The end of a Unicode `CString` at `at` with a one-byte length.
pub(crate) fn cstring_end(r: &Reader<'_>, at: usize) -> Res<Option<usize>> {
    if !r.eq(at, &[0xff, 0xfe, 0xff]) || at + 4 > r.len() {
        return Ok(None);
    }
    let n = r.byte(at + 3)?;
    Ok((n != 0xff).then_some(at + 4 + 2 * usize::from(n)))
}

/// Whether a visual-properties tail with its second u32 starts at `at`: a
/// `CString`, two u32, a `CString`, two u32, a `CString` and 20 bytes, then
/// an object from the version that adds the closing u32.
fn visual_tail_at(r: &Reader<'_>, at: usize, v: u32) -> Res<bool> {
    let mut q = at;
    for words in [2_usize, 2, 0] {
        let Some(end) = cstring_end(r, q)? else {
            return Ok(false);
        };
        q = end + 4 * words;
    }
    Ok(v < VISUAL_TAIL_SINCE || super::feature::objat(r, q + VISUAL_TAIL_BYTES))
}

/// The end of an extended visual-properties block at `at` that stops after
/// its five `CString` values and four bytes, where the next object follows.
fn short_visual_tail_end(r: &Reader<'_>, at: usize) -> Res<Option<usize>> {
    let mut q = at;
    for _ in 0..5 {
        let Some(end) = cstring_end(r, q)? else {
            return Ok(None);
        };
        q = end;
    }
    if super::feature::objat(r, q + 4) {
        return Ok(Some(q + 4));
    }
    Ok(fold_identities_after(r, q + 4))
}

/// The most zero bytes between a fold's visual properties and the fold's identity list.
const FOLD_IDENTITIES_LEAD: usize = 32;
/// The most identities that list counts.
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
            r.zeros(at, z)
                && r.pu16(at + z).is_ok_and(|n| {
                    (1..=FOLD_IDENTITIES).contains(&n)
                        && super::feature::objat(r, at + z + 2 + 2 * usize::from(n))
                })
        })
        .map(|z| at + z)
}

/// A visual-properties tail: a `CString`, u32 values, two `CString` values
/// and 20 bytes.
fn visual_tail(r: &mut Reader<'_>, second_word: bool) -> Res<()> {
    r.cstring()?;
    r.u32()?;
    if second_word {
        r.u32()?;
    }
    r.cstring()?;
    r.u32()?;
    r.u32()?;
    r.cstring()?;
    r.skip(VISUAL_TAIL_BYTES);
    Ok(())
}

pub(crate) fn visual_body(r: &mut Reader<'_>) -> Res<V> {
    let v = version(r)?;
    let colour = r.u32()?;
    r.u32()?;
    r.u32()?;
    r.cstring()?;
    let material = r.cstring()?;
    f64s(r, 6)?;
    if r.u32()? != 0 {
        f64s(r, 2)?;
        r.skip(88);
        r.cstring()?;
        r.skip(6);
        f64s(r, 2)?;
        r.skip(4 * if v >= VISUAL_SIX_WORDS_SINCE { 6 } else { 5 });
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
        r.skip(76);
        if visual_tail_at(r, r.p, v)? {
            visual_tail(r, true)?;
            return Ok(V::map([
                ("colour", V::from(colour)),
                ("material", V::from(material)),
            ]));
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
    if v < VISUAL_END_STRING_SINCE {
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
    r.skip(20);
    if v >= VISUAL_TAIL_SINCE && r.u32()? != 0 {
        r.skip(192);
        if let Some(end) = short_visual_tail_end(r, r.p)? {
            r.p = end;
            return Ok(V::map([
                ("colour", V::from(colour)),
                ("material", V::from(material)),
            ]));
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
    Ok(V::map([
        ("colour", V::from(colour)),
        ("material", V::from(material)),
    ]))
}

/// `moUnitsTable_c`: a u16 count and that many unit objects.
pub(crate) fn units_table(r: &mut Reader<'_>) -> Res<V> {
    let n = r.u16()?;
    for _ in 0..n {
        r.ptr(None)?;
    }
    Ok(V::from(n))
}

/// A unit object: the 66-byte base and its class's additions.
pub(crate) fn unit(r: &mut Reader<'_>) -> Res<V> {
    let class = r.last_class().ok_or_else(|| bad("unit without a class"))?;
    let kind = r.u32()?;
    r.skip(58);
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
        let saved = r.snapshot();
        let padded = appearance(r, false).and_then(|()| appearance_follows(r, left));
        if padded.is_err() {
            r.restore(saved);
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
    r.st.reference.unpadded_face = unpadded;
    let face = r.ptr(None);
    r.st.reference.unpadded_face = false;
    face?;
    r.u32()?;
    r.ptr(None)?;
    r.skip(12);
    Ok(())
}

/// Whether what follows an entry with `left` entries after it reads: the
/// next entry's flag and its visual-properties body or non-null face pointer,
/// or the list's closing u32 `0` and zero byte.
fn appearance_follows(r: &mut Reader<'_>, left: u32) -> Res<()> {
    let saved = r.snapshot();
    let follows = if left == 0 {
        r.expect_zeros(5, "part component u32 0 and zero byte")
    } else {
        match r.u32() {
            Ok(0) if r.pu16(r.p)? != 0 => Ok(()),
            Ok(0) => Err(bad("face appearance: null face")),
            Ok(1) => visual_body(r).map(|_| ()),
            Ok(_) => Err(bad("face appearance flag")),
            Err(stop) => Err(stop),
        }
    };
    r.restore(saved);
    follows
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

/// `uoModelData_c`: a u16 and a u32.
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
                r.skip(4 * entries(words)?);
                r.skip(VERSION_RECORD_TAIL);
            }
            _ => return Err(bad(format!("version record flag at +{}", r.p))),
        }
    }
    Ok(())
}

/// Where a unit object's f64 value stands after its class tag.
const UNIT_VALUE_AT: usize = 10;
/// The smallest magnitude of a unit object's non-zero value.
const UNIT_VALUE_MIN: f64 = 1.0e-12;
/// The largest magnitude of a unit object's value.
const UNIT_VALUE_MAX: f64 = 1.0e12;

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
    let mut objects = 0_u32;
    while r.p + 1 < end {
        let at = r.p;
        let word = r.pu16(at)?;
        let held = (word & 0x8000 != 0 && word != u16::MAX)
            .then(|| r.known.get(&u32::from(word & 0x7fff)).cloned())
            .flatten();
        let declared = word == u16::MAX && declared_class(r, at).is_some();
        let kind = r.pu32(at + 2).unwrap_or(0);
        let unit = held.as_deref().is_some_and(|class| {
            (class.ends_with("Units_c")
                && (1..UNIT_KIND_LIMIT).contains(&kind)
                && r.pf64(at + UNIT_VALUE_AT).is_ok_and(|v| {
                    v == 0.0 || (UNIT_VALUE_MIN..=UNIT_VALUE_MAX).contains(&v.abs())
                }))
                || (class.ends_with("Parameter_c") && parameter_header_at(r, at + 2))
        });
        if declared || unit {
            let saved = r.snapshot();
            let outer = std::mem::replace(&mut r.st.part.settings, true);
            let read = r.ptr(None);
            r.st.part.settings = outer;
            if read.is_ok() && r.p <= end {
                objects += 1;
                continue;
            }
            r.restore(saved);
            r.p = at;
        }
        r.p = at + 1;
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
    let header_at =
        |at: usize| r.zeros(at, 6) && r.eq(at + 6, &[0, 0x40]) && r.eq(at + 8, &[0xff; 4]);
    match in_place_name_end(r, body) {
        Some(end) => header_at(end),
        None => [0, 2].into_iter().any(|lead| header_at(body + lead)),
    }
}

/// The end of a `moNodeName_c` object written in place at `at`: its class
/// tag or class declaration, then its `CString`.
fn in_place_name_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    let name = if r
        .tagged_class_at(at)
        .is_some_and(|class| &**class == "moNodeName_c")
    {
        at + if r.pu16(at).ok()? == 0x7fff { 6 } else { 2 }
    } else if r.pu16(at).ok()? == u16::MAX && declared_class(r, at) == Some("moNodeName_c") {
        at + 6 + "moNodeName_c".len()
    } else {
        return None;
    };
    cstring_end(r, name).ok().flatten()
}

/// The most zero bytes after a stored form-tool part before its configuration name.
const STORED_PART_NAME_REACH: usize = 32;
/// The most faces a form-tool instance lists after its stored part.
const STORED_PART_FACES: usize = 4096;
/// The most bytes of values after a stored form-tool part's external object.
const STORED_PART_VALUES_REACH: usize = 256;
/// The most zero bytes before a stored form-tool part's managers.
const STORED_PART_MANAGER_REACH: usize = 64;

/// The end of a stored form-tool part after its relation manager: the
/// configuration part's end without its environment folder.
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
        .find(|&z| r.zeros(r.p, z) && isclass(r, r.p + z, MANAGERS).unwrap_or(false))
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
    let name = r
        .find(&[0xff, 0xfe, 0xff], r.p, r.p + STORED_PART_NAME_REACH)
        .filter(|&at| r.zeros(r.p, at - r.p))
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
        faces += 1;
        skip_to_object(r)?;
    }
    r.ptr(Some(&["moCompFeature_c"]))?;
    // Its bodies: u32 `1` and a compressed body, after u16 `0` from the second.
    loop {
        let lead = if r.eq(r.p, &[1, 0, 0, 0]) && isblob(r, r.p + 4)? {
            4
        } else if r.zeros(r.p, 2) && r.eq(r.p + 2, &[1, 0, 0, 0]) && isblob(r, r.p + 6)? {
            6
        } else {
            break;
        };
        r.skip(lead);
        super::sketch::blob(r)?;
    }
    skip_to_object(r)
}

/// Moves to the next object within [`STORED_PART_VALUES_REACH`] bytes of values.
fn skip_to_object(r: &mut Reader<'_>) -> Res<()> {
    let next = (r.p..r.p + STORED_PART_VALUES_REACH)
        .find(|&q| objat(r, q))
        .ok_or_else(|| bad(format!("stored part: no object after +{}", r.p)))?;
    r.p = next;
    Ok(())
}

/// `moEnvFolder_c`: a feature whose block lists the lights.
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

/// The first declaration of a part-tail manager class at or after `from`.
fn manager_declaration(r: &Reader<'_>, from: usize) -> Option<usize> {
    let mut at = from;
    loop {
        at = r.find(DECLARATION, at, r.len())?;
        if declared_class(r, at).is_some_and(|class| MANAGERS.contains(&class)) {
            return Some(at);
        }
        at += DECLARATION.len();
    }
}

/// The class a declaration at `at` names: `ff ff`, a u16 schema, a u16
/// length and that many name bytes.
fn declared_class<'a>(r: &Reader<'a>, at: usize) -> Option<&'a str> {
    let len = usize::from(r.pu16(at + 4).ok()?);
    let name = r.slice(at + 6, len);
    (len >= 3 && name.len() == len && name.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_'))
        .then(|| std::str::from_utf8(name).ok())
        .flatten()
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
    r.skip(4 * entries(k)?);
    if version(r)? < SKETCH_BLOCK_LONG_GAP_SINCE {
        r.skip(SKETCH_BLOCK_SHORT_GAP);
    } else if mark_record_at(r, r.p + SKETCH_BLOCK_GAP) {
        r.skip(SKETCH_BLOCK_GAP);
    } else {
        r.u16()?;
        r.u32()?;
        let words = count(r, "sketch block word")?;
        r.skip(4 * entries(words)?);
        r.skip(SKETCH_BLOCK_GAP_TAIL);
    }
    if let Some(z) = (2..=SKETCH_BLOCK_NULL_MARK)
        .find(|&z| r.zeros(r.p, z) && isclass(r, r.p + z, &["suObList"]).unwrap_or(false))
    {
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

/// The most zero bytes a sketch block manager without a mark record writes before its list.
const SKETCH_BLOCK_NULL_MARK: usize = 64;

/// Whether a `moPMarkRecord_c` starts at `at`: a null pointer and the record
/// in place (its kind from 1), or an object.
fn mark_record_at(r: &Reader<'_>, at: usize) -> bool {
    (r.zeros(at, 2) && r.pu32(at + 2).is_ok_and(|x| (1..=MARK_KIND).contains(&x))) || objat(r, at)
}

/// `moPMarkRecord_c`: u32 X, a further u32 when X is 2 or more, a counted
/// list of six-byte entries, u32 f, a feature in place when f is 1, a u16
/// and 30 bytes.
pub(crate) fn pmarkrecord(r: &mut Reader<'_>) -> Res<V> {
    let x = r.u32()?;
    if x == 0 || x > MARK_KIND {
        return Err(bad(format!("mark record kind {x}")));
    }
    let zero_form =
        r.zeros(r.p, 4) && r.pu32(r.p + 4).is_ok_and(|w| w > MARK_ENTRIES) && r.zeros(r.p + 8, 8);
    let range_form = r.pu32(r.p).is_ok_and(|f| f > 1)
        && r.pu32(r.p + 4).is_ok_and(|one| one <= 1)
        && r.pu32(r.p + 8).ok() == r.pu32(r.p).ok()
        && r.zeros(r.p + 12, 16);
    if x >= 2 && (zero_form || range_form) {
        // The feature stream's mark record forms: flag `0` and twelve bytes that open with a word,
        // or a range (a flag, u32 `0` or `1`, the flag again and sixteen zero bytes).
        r.p -= 4;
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
    if isclass(r, r.p + 4, &["moDervPartCTRefEntHolder_c"])? {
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

/// The zero bytes after the identity hops of a `moDervPartCTRefEntHolder_c`.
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

/// The bytes of a `moAssemblyTimings_c` body.
const ASSEMBLY_TIMINGS_BYTES: usize = 14;

/// `moAssemblyTimings_c`: fourteen bytes.
pub(crate) fn assembly_timings(r: &mut Reader<'_>) -> Res<V> {
    let bytes = r.slice(r.p, ASSEMBLY_TIMINGS_BYTES).to_vec();
    if bytes.len() != ASSEMBLY_TIMINGS_BYTES {
        return Err(bad("assembly timings body"));
    }
    r.skip(ASSEMBLY_TIMINGS_BYTES);
    Ok(V::Bytes(bytes))
}

/// `moPrtExplViewManager_c`, `moExplViewManager_c`: a feature.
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
    let Some(unit) = r.find(&[0xff, 0xfe, 0xff], r.p, r.p + RELATION_UNIT_GAP) else {
        return Err(bad("relation: no unit name"));
    };
    r.p = unit;
    r.cstring()?;
    while r.p + 1 < r.len() && r.zeros(r.p, 2) {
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
    r.cstring()?;
    if r.eq(r.p, &[0xff, 0xfe, 0xff]) {
        r.cstring()?;
    }
    r.skip(16);
    Ok(())
}

/// `moRelOperator_c`, `moRelValue_c` and `moRelComment_c`: a counted string
/// and four u32.
pub(crate) fn wordtoken(r: &mut Reader<'_>) -> Res<V> {
    let text = r.cstring()?;
    r.skip(16);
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
    while r.p < name && !r.eq(r.p, &[0xff, 0xfe, 0xff]) {
        let saved = r.snapshot();
        match r.ptr(None) {
            Ok(_) => {}
            Err(Stop::Unknown(class)) if class.is_empty() => {
                r.restore(saved);
                break;
            }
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

/// `moDimRefWrapper_c`: the dimension's value as f64.
pub(crate) fn dimrefwrapper(r: &mut Reader<'_>) -> Res<V> {
    Ok(V::from(r.f64()?))
}

/// `moRelGlobalVar_c`: a u16, the `moGlobalVarRefWrapper_c` and the
/// variable's objects.
pub(crate) fn relglobalvar(r: &mut Reader<'_>) -> Res<V> {
    r.u16()?;
    let wrapper = r.ptr(Some(&["moGlobalVarRefWrapper_c"]))?;
    while !r.eq(r.p, &[0xff, 0xfe, 0xff]) {
        r.ptr(None)?;
    }
    Ok(V::from(wrapper))
}

/// `moRelSharedParam_c`: the `moParameterRefWrapper_c`, the parameter's
/// objects, its name and the bytes up to its name token.
pub(crate) fn relsharedparam(r: &mut Reader<'_>) -> Res<V> {
    let wrapper = r.ptr(Some(&["moParameterRefWrapper_c"]))?;
    while !r.eq(r.p, &[0xff, 0xfe, 0xff]) {
        r.ptr(None)?;
    }
    r.cstring()?;
    let Some(name) = quoted_name(r, r.p) else {
        return Err(bad("shared parameter: no name token"));
    };
    r.p = name;
    Ok(V::from(wrapper))
}

/// `moCompGlobalVar_c`: a `moUnitComponent_c` and the bytes up to the
/// variable's name.
pub(crate) fn compglobalvar(r: &mut Reader<'_>) -> Res<V> {
    let component = r.ptr(Some(&["moUnitComponent_c"]))?;
    let Some(name) = r.find(&[0xff, 0xfe, 0xff], r.p, r.p + GLOBAL_VAR_GAP) else {
        return Err(bad("global variable: no name"));
    };
    r.p = name;
    Ok(V::from(component))
}

/// The first name token at or after `from`: a counted string that opens with
/// a double quote, followed by the lead word `1`.
fn quoted_name(r: &Reader<'_>, from: usize) -> Option<usize> {
    let mut at = from;
    loop {
        at = r.find(&[0xff, 0xfe, 0xff], at, from + NAME_TOKEN_REACH)?;
        let units = usize::from(r.byte(at + 3).ok()?);
        let end = at + 4 + 2 * units;
        if units > 0 && r.eq(at + 4, &[b'"', 0]) && r.eq(end, &[1, 0, 0, 0]) {
            return Some(at);
        }
        at += 3;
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

/// `moStamp_c`: a u16, a u32, a u32 time and the action's name.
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

/// `su_CStringArray`: a u16 count and that many strings.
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

/// The class tag of an archive's root class, which no declaration names.
const ROOT_CLASS_TAG: u16 = 0x8001;

/// `moFormTool_c`: the root object of the stored form-tool part, a u32 and
/// the `moHeader_c` object.
pub(crate) fn form_tool(r: &mut Reader<'_>) -> Res<V> {
    if r.u16()? != ROOT_CLASS_TAG {
        return Err(bad("form tool root class tag"));
    }
    let root = r.counter;
    r.bump_counter()?;
    r.st.part.root = Some(root);
    r.st.part.header = true;
    let word = r.u32()?;
    let header = r.ptr(Some(&["moHeader_c"]))?;
    Ok(V::map([
        ("root", V::from(root)),
        ("word", V::from(word)),
        ("header", V::from(header)),
    ]))
}

/// The most items a favorites folder counts.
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
    if r.eq(r.p, &[1, 0, 0, 0]) && objat(r, r.p + 4) {
        r.skip(4);
        return Ok(n);
    }
    let k = r.pu16(r.p)?;
    let fewest = u16::from(
        super::feature::ver_or(r, 99999) >= super::feature::FIRST_BLOCK_CONTAINER_VERSION,
    );
    if (fewest..=FAVORITE_ITEMS).contains(&k) && objat(r, r.p + 2) {
        // A u16 count and that many item objects, as in a history folder.
        r.skip(2);
        for _ in 0..k {
            r.ptr(None)?;
        }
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
    let k = r.u16()?;
    if k > FAVORITE_ITEMS {
        return Err(bad("selection set item count"));
    }
    for _ in 0..k {
        r.ptr(None)?;
    }
    Ok(V::from(name))
}

/// `moSelectionSetFolder_c`.
pub(crate) fn selfolder(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moSelectionSetFolder_c")?;
    let k = r.pu16(r.p)?;
    if (1..=FAVORITE_ITEMS).contains(&k) && objat(r, r.p + 2) {
        // A u16 count and that many selection sets.
        r.skip(2);
        for _ in 0..k {
            r.ptr(None)?;
        }
        return Ok(n);
    }
    r.expect_bytes(&[0, 0], "")?;
    r.expect_bytes(&[1, 0, 0, 0], "")?;
    Ok(n)
}
