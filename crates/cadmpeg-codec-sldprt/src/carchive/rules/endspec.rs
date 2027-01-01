//! The end specification blocks: an extrusion end up to a body (its handle block) and up to a
//! face (its face reference block).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::reader::{
    bad, ForeignEntity, ForeignVertex, Ptr, Reader, Res, WalkedEndSpec, WalkedEndTarget,
    WalkedEntity, WalkedStart, V,
};
use super::feature::extrusion_block::EXTRUSION_OVERLAP_VERSION;
use super::feature::{
    f64s, flag_run_end, is76, isblob, isclass, isver, list, objat, object_after_zeros,
    skip_counted_ptrs, two_handle_at, ver_or, M12345, SURFACE_BODY_HANDLE_REACH, TWO_HANDLE_RUN,
};
use super::refs::{handle_only, handle_only_at, handle_run, handle_run_end, refblock};
use super::sketch;
use crate::carchive::start_blocks::{START_SURFACE, START_VERTEX};
use crate::layout::from_end_spec_stamped_start as from_end;
use crate::layout::up_to_surface_short_tail as surface_tail_short;
use crate::sole::sole;
use cadmpeg_core::mfc_string::MARKER as STRING_MARKER;

/// An up-to-body end's handle block after its body selector: eight zero
/// bytes, an identifier, u32 `0`, i32 `-1`, u32 `0`, three i32 `-12345`, u32
/// `0`, the version, twelve zero bytes, i32 `-1` and two u32.
pub(crate) fn up_to_body_handle(r: &mut Reader<'_>) -> Res<()> {
    let Some(two_run) = r.p.checked_add(UP_TO_BODY_HANDLE_RUN) else {
        return Ok(());
    };
    if r.zeros(r.p, 8)
        && r.p.checked_add(16).is_some_and(|at| r.ffs(at, 4))
        && r.eq(two_run, &M12345[..8])
        && two_run
            .checked_add(8)
            .is_some_and(|at| !r.eq(at, &M12345[8..]) && r.zeros(at, 4))
        && two_run.checked_add(12).is_some_and(|at| isver(r, at))
        && two_run.checked_add(16).is_some_and(|at| r.zeros(at, 8))
        && (two_run.checked_add(32).is_some_and(|at| objat(r, at))
            || (two_run.checked_add(32).is_some_and(|at| r.zeros(at, 4))
                && two_run.checked_add(36).is_some_and(|at| objat(r, at))))
    {
        // Two i32 `-12345` in place of three, eight zero bytes after the version and two u32
        // before the next object or the owner's closing word.
        r.p = two_run
            .checked_add(32)
            .ok_or_else(|| bad("up-to-body handle offset"))?;
        return Ok(());
    }
    if !(r.zeros(r.p, 8) && r.eq(two_run, &M12345)) {
        return Ok(());
    }
    r.skip(8);
    r.u32()?;
    r.expect_zeros(4, "up-to-body handle u32 0")?;
    r.expect_bytes(&[0xff; 4], "up-to-body handle -1")?;
    r.expect_zeros(4, "up-to-body handle u32 0 before the run")?;
    handle_run(r)?;
    if r.p.checked_sub(4).is_none_or(|at| !r.ffs(at, 4)) {
        if r.p.checked_add(8).is_some_and(|at| r.zeros(at, 2))
            && r.p.checked_add(10).is_some_and(|at| objat(r, at))
        {
            // No closing i32 `-1`: two u32 and u16 `0` before the next object.
            r.skip(10);
            return Ok(());
        }
        // An identifier and u32 `0` in place of the closing i32 `-1` and two u32, then the next
        // object or the owner's closing word.
        if !(r.p.checked_add(4).is_some_and(|at| r.zeros(at, 4))
            && (r.p.checked_add(8).is_some_and(|at| objat(r, at))
                || r.p.checked_add(12).is_some_and(|at| objat(r, at))))
        {
            return Err(bad(format!("up-to-body handle end at +{}", r.p)));
        }
    }
    r.u32()?;
    r.u32()?;
    Ok(())
}

/// The bytes from an up-to-body handle block to its i32 `-12345` run.
const UP_TO_BODY_HANDLE_RUN: usize = 24;

/// Whether an up-to-face block starts here: u16 `0`, two bytes `1` and a
/// zero byte before the face reference.
pub(crate) fn uptoface_at(reader: &Reader<'_>) -> bool {
    uptoface_lead(reader).is_some()
}

/// The bytes before an up-to-face block's face reference: `00 00 01 01 00`,
/// optionally after `00 00 01` or a flag byte `01`.
pub(crate) fn uptoface_lead(reader: &Reader<'_>) -> Option<usize> {
    if reader.eq(reader.p, &UPTOFACE_SHORT_LEAD)
        && reader
            .p
            .checked_add(UPTOFACE_SHORT_LEAD.len())
            .is_some_and(|at| objat(reader, at))
    {
        return Some(UPTOFACE_SHORT_LEAD.len());
    }
    [0_usize, UPTOFACE_FLAG.len(), UPTOFACE_PREFIX.len()]
        .into_iter()
        .find_map(|prefix| {
            let lead = prefix.checked_add(UPTOFACE_LEAD.len())?;
            (reader
                .p
                .checked_add(prefix)
                .is_some_and(|at| reader.eq(at, &UPTOFACE_LEAD))
                && match prefix {
                    0 => true,
                    1 => reader.eq(reader.p, &UPTOFACE_FLAG),
                    _ => reader.eq(reader.p, &UPTOFACE_PREFIX),
                }
                && reader
                    .p
                    .checked_add(lead)
                    .is_some_and(|at| objat(reader, at)))
            .then_some(lead)
        })
}

const UPTOFACE_OFFSET_REACH: usize = 128;

const UPTOFACE_SHORT_LEAD: [u8; 3] = [1, 1, 0];

pub(crate) const UPTOFACE_LEAD: [u8; 5] = [0, 0, 1, 1, 0];

const UPTOFACE_PREFIX: [u8; 3] = [0, 0, 1];

const UPTOFACE_FLAG: [u8; 1] = [1];

fn surface_target_end(r: &Reader<'_>) -> Option<usize> {
    super::feature::next_without_ff(r, r.p, UPTOFACE_OFFSET_REACH, |r, q| {
        isclass(r, q, super::feature::dimension::DISPLAY).unwrap_or(false)
            || isclass(r, q, &["moFromEndSpec_c"]).unwrap_or(false)
    })
}

/// The face that a sweep takes as its section: the face reference, its reference block, four f64,
/// u32 `0` and two u32.
pub(crate) fn face_section(reader: &mut Reader<'_>) -> Res<Ptr> {
    let face = reader.ptr(Some(&[FACE_REFERENCE]))?;
    refblock(reader)?;
    for _ in 0..4 {
        reader.f64()?;
    }
    reader.expect_zeros(4, "sweep section face u32 0")?;
    reader.u32()?;
    reader.u32()?;
    Ok(face)
}

/// An extrusion direction's up-to-face block: the face reference, its
/// reference block, four f64, u32 `0`, two u32 and a 71-byte tail.
pub(crate) fn uptoface(reader: &mut Reader<'_>) -> Res<()> {
    let lead = uptoface_lead(reader).unwrap_or(UPTOFACE_LEAD.len());
    reader.skip(lead);
    let target = super::with_flag(
        reader,
        |st| st.sk.uptoface_target(),
        |st, v| st.sk.set_uptoface_target(v),
        true,
        |r| r.ptr(None),
    )?;
    if target.obj_class() == Some("moPlaneRef_w") && reader.zeros(reader.p, 4) {
        // A plane target: its handle block and box stand in the plane, and
        // u32 `0` comes before the tail.
        reader.skip(4);
        return uptoface_tail(reader);
    }
    refblock(reader)?;
    if target.obj_class() == Some("moConstSurfRef_w") {
        if let Some(q) = surface_target_end(reader) {
            // A surface body target: words without `ff` bytes up to the display objects or the
            // from-end specification.
            reader.p = q;
            return Ok(());
        }
    }
    if reader.zeros(reader.p, 2)
        && reader
            .p
            .checked_add(2)
            .is_some_and(|at| reader.pf64(at).is_ok_and(|v| v.abs() == 1.0))
    {
        reader.skip(2); // a u16 0 can stand before the four gaps
    }
    for _ in 0..4 {
        reader.f64()?;
    }
    if reader.eq(reader.p, &[1, 0, 0, 0])
        && reader
            .p
            .checked_add(4)
            .is_some_and(|at| isblob(reader, at).unwrap_or(false))
    {
        reader.skip(4);
        super::sketch::blob(reader)?;
        reader.expect_zeros(2, "up-to-face u16 0 after the body")?;
    } else {
        reader.expect_zeros(4, "up-to-face u32 0")?;
    }
    reader.u32()?;
    reader.u32()?;
    if !reader.eq(reader.p, &[1, 0, 0]) {
        if let Some(end) = flag_run_end(reader, reader.p) {
            // A run of zero and flag bytes up to the next object.
            reader.p = end;
            return Ok(());
        }
    }
    uptoface_tail(reader)
}

/// An up-to-face block's 71-byte tail: `01 00 00`, its values, u32 `0` or
/// `1` at +59 and eight zero bytes.
/// The bytes of an up-to-face block's tail.
pub(crate) const UPTOFACE_TAIL: usize = 71;

/// Whether an up-to-face block's tail stands at `at`: `01 00 00`, u32 `0` or `1` at +59 and eight
/// zero bytes.
pub(crate) fn uptoface_tail_at(reader: &Reader<'_>, at: usize) -> bool {
    reader.eq(at, &[1, 0, 0])
        && at
            .checked_add(59)
            .is_some_and(|p| reader.pu32(p).is_ok_and(|w| w <= 1))
        && at.checked_add(63).is_some_and(|p| reader.zeros(p, 8))
}

pub(crate) fn uptoface_tail(reader: &mut Reader<'_>) -> Res<()> {
    if reader.eq(reader.p, &UPTOFACE_SHORT_LEAD)
        && reader
            .p
            .checked_add(UPTOFACE_SHORT_LEAD.len())
            .is_some_and(|at| objat(reader, at))
    {
        return uptoface(reader);
    }
    let t = reader.slice(reader.p, UPTOFACE_TAIL);
    let sub = |a: usize, b: usize| t.get(a.min(t.len())..b.min(t.len())).unwrap_or(&[]);
    if sub(0, 3) != [1, 0, 0]
        || !(sub(59, 63) == [1, 0, 0, 0] || sub(59, 63) == [0, 0, 0, 0])
        || sub(63, 71) != [0; 8]
    {
        if reader
            .pf64(reader.p)
            .is_ok_and(|v| v.is_finite() && v != 0.0 && v.abs() < 1.0e3)
        {
            if let Some(start) = reader.p.checked_add(8) {
                if let Some(q) =
                    super::feature::next_without_ff(reader, start, UPTOFACE_OFFSET_REACH - 8, objat)
                {
                    // An offset (f64) and words without `ff` bytes up to the next object.
                    reader.jump(q)?;
                    return Ok(());
                }
            }
        }
        return Err(bad(format!("up-to-face block tail at +{}", reader.p)));
    }
    reader.skip(UPTOFACE_TAIL);
    Ok(())
}

const UP_TO_BODY_REACH: usize = 160;

/// An up-to-surface end whose target is a body: a little-endian u32, u32,
/// byte `1`, a little-endian u16 count and that many bodies, then a handle
/// block and a box of four f64 and u32 `0`.
pub(crate) fn up_to_body(r: &mut Reader<'_>) -> Res<V> {
    r.skip(9);
    let n = skip_counted_ptrs(r, u16::MAX, "up-to-body count")?;
    let reach =
        r.p.checked_add(UP_TO_BODY_REACH)
            .ok_or_else(|| bad("up-to-body reach"))?;
    let two = (r.p..reach).find(|&q| two_handle_at(r, q));
    let three = r
        .find(&M12345, r.p, reach)
        .filter(|&run| two.is_none_or(|q| run < q));
    match (three, two) {
        (Some(run), _) => {
            r.p = run
                .checked_add(12)
                .ok_or_else(|| bad("up-to-body run offset"))?;
            r.expect_zeros(4, "up-to-body u32 0")?;
            r.u32()?;
            r.expect_zeros(12, "up-to-body 12 zero")?;
            if !r.ffs(r.p, 4) && r.p.checked_add(4).is_some_and(|at| r.zeros(at, 4)) {
                // An identifier and u32 `0` in place of the i32 `-1`.
                r.u32()?;
                r.skip(4);
            } else {
                r.expect_bytes(&[0xff; 4], "up-to-body -1")?;
            }
        }
        (None, Some(run)) => {
            r.p = run
                .checked_add(TWO_HANDLE_RUN)
                .ok_or_else(|| bad("up-to-body two-handle offset"))?;
            r.u32()?;
            r.expect_zeros(8, "up-to-body 8 zero after the version")?;
        }
        (None, None) => {
            let Some(gap) = (r.p..reach).find(|&q| {
                r.eq(q, &[0, 0, 1, 0])
                    && q.checked_add(4).is_some_and(|at| {
                        isclass(r, at, &["moContextChainComponent_c"]).unwrap_or(false)
                    })
            }) else {
                return Err(bad("up-to-body handle block"));
            };
            // An in-context body: values up to the support sequence (u16 `0`, u16 `1`, a context
            // component and the face geometry).
            let words_len = gap
                .checked_sub(r.p)
                .ok_or_else(|| bad("up-to-body words length"))?;
            let words = r.slice(r.p, words_len).to_vec();
            r.jump(gap)?;
            let support = sketch::support(r, 1)?;
            return Ok(list(vec![
                V::from("up-to-body"),
                V::from(n),
                V::Bytes(words),
                support,
            ]));
        }
    }
    let bx = f64s(r, 4)?;
    r.expect_zeros(4, "up-to-body box u32 0")?;
    Ok(list(vec![V::from("up-to-body"), V::from(n), list(bx)]))
}

/// The zero bytes after the f64 of an up-to-body block whose u32 is `0`.
pub(crate) const UP_TO_BODY_SHORT_ZEROS: usize = 60;

const DIRECTION_PLANE_TAIL: usize = 14;

const SURFACE_LEAD: [u8; 5] = [0, 0, 0, 0, 1];
/// A 76-byte block of the extrusion's kind. The plain block opens
/// `00 00 01 00 00 01 00 00`. A drafted block has a nonzero byte at +1 and
/// `01 00 00 01 00 00` at +2. `is76` is wider than this lead, so the
/// short-tail fallback must not use it.
fn extrusion_block_lead(r: &Reader<'_>, at: usize) -> bool {
    const PLAIN: [u8; 8] = [0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00];
    const DRAFTED: [u8; 6] = [0x01, 0x00, 0x00, 0x01, 0x00, 0x00];
    r.eq(at, &PLAIN)
        || (at
            .checked_add(1)
            .is_some_and(|p| r.slice(p, 1).first().is_some_and(|&byte| byte != 0))
            && at.checked_add(2).is_some_and(|p| r.eq(p, &DRAFTED)))
}

pub(crate) fn endspec(r: &mut Reader<'_>) -> Res<V> {
    let mut place = Place::at(r)?;
    let value = endspec_body(r, &mut place)?;
    let Place {
        header,
        kind_at,
        marks,
        direction,
    } = place;
    let target = end_target(r, marks, &value);
    let end = r.p;
    r.end_specs.push(WalkedEndSpec {
        header,
        kind_at,
        end,
        target,
        marks,
        references: None,
        direction,
    });
    Ok(value)
}

struct Place {
    header: usize,
    kind_at: usize,
    marks: [usize; 3],
    direction: Option<[f64; 3]>,
}

impl Place {
    fn at(r: &Reader<'_>) -> Res<Self> {
        Ok(Self {
            header: r.p,
            kind_at: r
                .p
                .checked_add(16)
                .ok_or_else(|| bad("endspec kind offset"))?,
            marks: [r.trace.len(), r.face_refs.len(), r.contexts.len()],
            direction: None,
        })
    }
}

fn end_target(
    r: &Reader<'_>,
    [objects, faces, contexts]: [usize; 3],
    value: &V,
) -> Option<WalkedEndTarget> {
    let V::List(fields) = value else {
        return None;
    };
    let class = match fields.first()? {
        V::Str(form) if form == "up-to-surface" => {
            // The surface can be a face, or a whole surface body.
            let read = r.trace.get(objects..)?;
            let mut read = read.iter().map(|object| &*object.class);
            read.find(|class| [FACE_REFERENCE, SURFACE_REFERENCE].contains(class))?
        }
        V::Str(form) if form == "up-to-vertex" => {
            let V::Str(class) = fields.get(1)? else {
                return None;
            };
            class
        }
        _ => return None,
    };
    target_of(r, [objects, faces, contexts], class)
}

const FACE_REFERENCE: &str = "moSingleFaceRef_w";
const SURFACE_REFERENCE: &str = "moConstSurfRef_w";
const POINT_REFERENCE: &str = "moPointRef_w";
const END_POINT_REFERENCE: &str = "moEndPointRef_w";

fn target_of(
    r: &Reader<'_>,
    [objects, faces, contexts]: [usize; 3],
    class: &str,
) -> Option<WalkedEndTarget> {
    let objects = r.trace.get(objects..)?;
    let first = objects.iter().position(|object| &*object.class == class)?;
    let at = objects[first].at;
    let first_next = first.checked_add(1)?;
    let next = objects
        .get(first_next..)?
        .iter()
        .position(|object| END_REFERENCES.contains(&&*object.class))
        .map_or(Some(objects.len()), |next| first_next.checked_add(next))?;
    let end = objects.get(next).map_or(r.p, |object| object.at);
    let foreign = objects
        .get(first..next)?
        .iter()
        .any(|object| &*object.class == "moContextChainComponent_c")
        .then(|| {
            let place = |own| {
                let mut contexts = r.contexts.iter().skip(contexts);
                contexts
                    .find(|context| context.at > at && context.own == own)
                    .map(|context| context.path.clone())
            };
            ForeignEntity {
                target: place(false),
                own: place(true),
            }
        });
    if class == "moPlaneRef_w" {
        return match r.entity_in(at..end)? {
            WalkedEntity::Datum(feature) if foreign.is_none() => {
                Some(WalkedEndTarget::Plane(feature))
            }
            _ => None,
        };
    }
    if matches!(class, "moSolidRef_w" | SURFACE_REFERENCE) {
        let body = r.entity_in(at..end).filter(|body| {
            let named = matches!(body, WalkedEntity::Body(Some(_)) | WalkedEntity::BodyBy(_));
            named && foreign.is_none()
        })?;
        return Some(WalkedEndTarget::Body(Box::new(body)));
    }
    if class != FACE_REFERENCE {
        let entity = foreign
            .is_none()
            .then(|| r.entity_in(at..end))
            .flatten()
            .and_then(|entity| match entity {
                WalkedEntity::Vertex(_) | WalkedEntity::Corner(_) => Some(entity),
                edge if class == END_POINT_REFERENCE && edge.is_edge() => {
                    Some(WalkedEntity::End(Box::new(edge)))
                }
                WalkedEntity::SketchPoint { sketch, slot, .. } => Some(WalkedEntity::SketchPoint {
                    sketch,
                    slot,
                    held: held_point(r, at..end),
                }),
                _ => None,
            });
        let foreign = foreign.and_then(|place| {
            Some(ForeignVertex {
                class: class.to_owned(),
                lists: r
                    .edge_ref_in(at..end)
                    .or_else(|| r.lists_in(at..end))
                    .filter(|lists| !lists.is_empty())?,
                place,
            })
        });
        return Some(WalkedEndTarget::Vertex {
            at,
            entity,
            foreign,
        });
    }
    let face = sole(
        r.face_refs
            .get(faces..)?
            .iter()
            .filter(|face| (at..end).contains(&face.start)),
    )?;
    let list = face
        .hops
        .first()
        .and_then(crate::carchive::reader::WalkedFaceHop::list);
    Some(WalkedEndTarget::Face {
        marker: face.marker,
        list,
        foreign,
    })
}

/// The three f64 that a point reference in `span` stores after the handle block of its sketch
/// entity: three i32 `-12345`, u32 `0`, the version, twelve zero bytes, i32 `-1` and the values.
pub(super) fn held_point(r: &Reader<'_>, span: std::ops::Range<usize>) -> Option<[f64; 3]> {
    let run = r.find(&M12345, span.start, span.end)?;
    let values = handle_run_end(r, run)?;
    if !r.ffs(values.checked_sub(4)?, 4) || values.checked_add(POINT_BYTES)? > span.end {
        return None;
    }
    let value = |at: usize| {
        let off = at.checked_mul(8).and_then(|n| values.checked_add(n))?;
        r.pf64(off).ok().filter(|value| value.is_finite())
    };
    Some([value(0)?, value(1)?, value(2)?])
}

/// The bytes before a directed end's header: a little-endian u16 `3`.
const DIRECTED_LEAD: [u8; 2] = [3, 0];
const DIRECTED_PLANE_REST: usize = 16;
/// The zero bytes that can stand before that u16 after the direction's line.
const DIRECTED_LINE_ZEROS: usize = 8;
/// The bytes that can stand before that u16 in place of the zero bytes: a flag at +1.
const DIRECTED_LINE_FLAGGED: [u8; 6] = [0, 1, 0, 0, 0, 0];
const END_TYPE_LAST: u32 = 9;

/// Whether an end spec's header and its two end types stand at `at`: u16 `0`, the direction
/// count, the Boolean word and the reversal word, each `0` or `1`, and u16 `0`.
fn header_at(r: &Reader<'_>, at: usize) -> bool {
    let word = |offset: usize, last: u32| {
        at.checked_add(offset)
            .is_some_and(|p| r.pu32(p).is_ok_and(|word| word <= last))
    };
    r.zeros(at, 2)
        && word(2, 1)
        && word(6, 1)
        && word(10, 1)
        && at.checked_add(14).is_some_and(|p| r.zeros(p, 2))
        && word(16, END_TYPE_LAST)
        && word(20, END_TYPE_LAST)
}

fn directed_header(r: &Reader<'_>, at: usize) -> Option<usize> {
    std::iter::once(DIRECTED_PLANE_REST)
        .chain(0..=r.zero_run(at, DIRECTED_LINE_ZEROS))
        .chain(
            r.eq(at, &DIRECTED_LINE_FLAGGED)
                .then_some(DIRECTED_LINE_FLAGGED.len()),
        )
        .filter_map(|lead| at.checked_add(lead))
        .find(|&lead| {
            r.eq(lead, &DIRECTED_LEAD)
                && lead
                    .checked_add(DIRECTED_LEAD.len())
                    .is_some_and(|p| header_at(r, p))
        })
        .and_then(|lead| lead.checked_add(DIRECTED_LEAD.len()))
}

fn direction(r: &mut Reader<'_>) -> Res<()> {
    r.end_direction = None;
    super::with_flag(
        r,
        |st| st.sk.end_direction(),
        |st, v| st.sk.set_end_direction(v),
        true,
        |r| r.ptr(Some(&["moDirectionSpec_c"])),
    )?;
    if handle_only_at(r) {
        handle_only(r)?;
        let plane = sketch::box_plane(r)?;
        r.end_direction = sketch::frame_vector(&plane);
        r.expect_zeros(DIRECTION_PLANE_TAIL, "direction plane zero bytes")?;
    }
    if let Some(header) = directed_header(r, r.p) {
        r.p = header;
        return Ok(());
    }
    // Words, the handle block of the reference's edge, the line's range, point and direction. A
    // reference to a sketch line reads its handle block itself, and the first four bytes of the
    // range.
    let lines = [sketch::line_after_handle(r), sketch::line_behind(r)];
    for (line, end) in lines.into_iter().flatten() {
        if let Some(header) = directed_header(r, end) {
            r.p = header;
            r.end_direction = Some(line);
            break;
        }
    }
    Ok(())
}

fn endspec_body(r: &mut Reader<'_>, place: &mut Place) -> Res<V> {
    let directed = isclass(r, r.p, &["moDirectionSpec_c"])?;
    if directed {
        direction(r)?;
    }
    *place = Place::at(r)?;
    if directed {
        place.direction = r.end_direction.take();
    }
    r.skip(16);
    let typ = r.u32()?;
    let second = r.u32()?;
    if matches!(typ, 0 | 5 | 6 | 7 | 9) {
        return Ok(list(vec![V::from("blind-ish"), V::from(typ)]));
    }
    if matches!(typ, 1 | 2) {
        // The display object of the end's depth dimension stands in place of the two bytes.
        if !isclass(r, r.p, super::feature::dimension::DISPLAY)? {
            r.skip(2);
            if is76(r, r.p) && r.p.checked_add(76).is_some_and(|at| is76(r, at)) {
                r.skip(76);
            }
        }
        return Ok(list(vec![V::from("depth"), V::from(typ)]));
    }
    if typ == 4 && r.zeros(r.p, 2) && r.p.checked_add(2).is_some_and(|at| objat(r, at)) {
        // No surface: two zero bytes before the next object.
        r.skip(2);
        return Ok(list(vec![V::from("up-to-surface"), V::from(typ)]));
    }
    if typ == 4 && r.eq(r.p, &SURFACE_LEAD) {
        r.skip(SURFACE_LEAD.len());
        let n = r.u16()?;
        for _ in 0..n {
            r.ptr(None)?;
            if let Some(run) =
                r.p.checked_add(SURFACE_BODY_HANDLE_REACH)
                    .and_then(|reach| r.find(&M12345, r.p, reach))
                    .filter(|&run| {
                        run.checked_add(12).is_some_and(|at| r.zeros(at, 4))
                            && run.checked_add(16).is_some_and(|at| isver(r, at))
                            && run.checked_add(20).is_some_and(|at| r.zeros(at, 12))
                            && run.checked_add(36).is_some_and(|at| r.zeros(at, 4))
                            && run.checked_add(40).is_some_and(|at| r.eq(at, &[1, 1, 0]))
                    })
            {
                // The face's handle block, then the target body in its up-to-body form (an
                // identifier, u32 `0`, byte `1` and the bodies) in place of the face's box.
                r.p = run
                    .checked_add(32)
                    .ok_or_else(|| bad("up-to-surface run offset"))?;
                return up_to_body(r);
            }
            if !objat(r, r.p) {
                sketch::support(r, 1)?;
            }
        }
        let at = r.p;
        if second_end(r, place.header, second)? == Some(TO_VERTEX) {
            // The surface's two identifiers, then the vertex of the second direction.
            if let Some(vertex) = at.checked_add(SURFACE_IDENTIFIERS) {
                if isclass(r, vertex, &[POINT_REFERENCE])? {
                    r.p = vertex;
                    r.ptr(None)?;
                    vertex_handle(r)?;
                    ends_tail(r)?;
                    return Ok(list(vec![V::from("up-to-surface"), V::from(n)]));
                }
            }
        }
        let lead = at
            .checked_add(surface_tail_short::LEAD)
            .is_some_and(|p| r.eq(p, &surface_tail_short::LEAD_VALUE));
        let short_lead = lead && ver_or(r, 0) == EXTRUSION_OVERLAP_VERSION;
        if (short_lead || (lead && sketch::before_handle_gap(r)))
            && at
                .checked_add(surface_tail_short::SURFACE_OFFSET)
                .is_some_and(|p| r.pf64(p).is_ok_and(f64::is_finite))
            && at
                .checked_add(surface_tail_short::ZEROS)
                .is_some_and(|p| r.zeros(p, surface_tail_short::FLAG - surface_tail_short::ZEROS))
            && at
                .checked_add(surface_tail_short::FLAG)
                .is_some_and(|p| matches!(r.pu32(p), Ok(0 | 1)))
            && at
                .checked_add(surface_tail_short::TRAILING_ZEROS)
                .is_some_and(|p| {
                    r.zeros(
                        p,
                        surface_tail_short::LEN - surface_tail_short::TRAILING_ZEROS,
                    )
                })
            && at
                .checked_add(surface_tail_short::LEN)
                .is_some_and(|p| isclass(r, p, &["moFromEndSpec_c"]).unwrap_or(false))
        {
            // The target's two identifiers and the 67-byte remainder of the extrusion's block,
            // up to the from-end specification.
            r.skip(surface_tail_short::LEN);
            return Ok(list(vec![V::from("up-to-surface"), V::from(n)]));
        }
        let mut found = false;
        for l in [5_usize, 3] {
            // After the short tail's lead, the later tail stands only before a 76-byte block of
            // the extrusion's kind, or before the next object.
            if r.p
                .checked_add(l)
                .and_then(|p| p.checked_add(4))
                .is_some_and(|p| r.eq(p, &[0x00, 0x01, 0x00, 0x00]))
                && (!short_lead
                    || r.p
                        .checked_add(l)
                        .is_some_and(|p| extrusion_block_lead(r, p) || objat(r, p)))
            {
                r.skip(l);
                found = true;
                break;
            }
        }
        if short_lead && !found {
            return Err(bad(format!("up-to-surface short tail at +{at}")));
        }
        if !found && r.p.checked_add(8).is_some_and(|p| r.eq(p, &[1, 1, 0])) {
            return up_to_body(r);
        }
        if let Some(lead) = [2_usize, 4].into_iter().find(|&lead| {
            !found
                && r.zeros(r.p, lead)
                && r.p
                    .checked_add(lead)
                    .and_then(|p| p.checked_add(8))
                    .is_some_and(|p| r.eq(p, &[1, 1, 0]))
        }) {
            // u16 `0` or u32 `0` before the target body's identifier.
            r.skip(lead);
            return up_to_body(r);
        }
        if !found {
            if let Some(next) = object_after_zeros(r, r.p, UP_TO_SURFACE_ZEROS) {
                // Zero bytes up to the next object in place of the tail.
                r.p = next;
                return Ok(list(vec![V::from("up-to-surface"), V::from(n)]));
            }
            return Err(bad(format!("up-to-surface tail at +{}", r.p)));
        }
        return Ok(list(vec![V::from("up-to-surface"), V::from(n)]));
    }
    let vertex_lead = if r.zeros(r.p, 4) {
        Some(4_usize)
    } else {
        // u16 `0` before the vertex.
        (r.zeros(r.p, 2) && r.p.checked_add(2).is_some_and(|p| objat(r, p))).then_some(2_usize)
    };
    if let (3, Some(lead)) = (typ, vertex_lead) {
        r.skip(lead);
        let rf = r.ptr(None)?;
        let class = rf.obj_class().map(str::to_owned);
        vertex_handle(r)?;
        if second_end(r, place.header, second)? == Some(TO_VERTEX) {
            second_vertex(r)?;
        } else if tail_before_from_end(r, r.p) {
            r.skip(UPTOFACE_TAIL);
        }
        while isclass(r, r.p, &["moPointRef_w"])? {
            r.ptr(None)?;
        }
        return Ok(list(vec![V::from("up-to-vertex"), V::from(class)]));
    }
    Err(bad(format!("endspec type {typ} at +{}", r.p)))
}

/// Reads the handle block of an up-to-vertex end's point and the point again, where they follow
/// the point's reference.
fn vertex_handle(r: &mut Reader<'_>) -> Res<()> {
    let lead: usize = if r.eq(r.p, &[0, 0, 1, 0, 0, 0]) { 2 } else { 0 };
    if r.p
        .checked_add(lead)
        .is_some_and(|p| r.eq(p, &[1, 0, 0, 0, 0, 0, 0, 0]))
        && r.p
            .checked_add(lead)
            .and_then(|p| p.checked_add(24))
            .is_some_and(|p| r.eq(p, &M12345))
    {
        // The point's handle block and the point again.
        let point =
            r.p.checked_sub(POINT_BYTES)
                .map(|at| r.slice(at, POINT_BYTES));
        r.skip(
            lead.checked_add(8)
                .ok_or_else(|| bad("up-to-vertex skip"))?,
        );
        r.ptr(None)?;
        r.expect_zeros(14, "up-to-vertex handle zero bytes")?;
        r.expect_bytes(&M12345, "up-to-vertex handle -12345")?;
        r.expect_zeros(4, "up-to-vertex handle u32 0")?;
        r.u32()?;
        match up_to_vertex_handle_tail(r.slice(r.p, 12 + POINT_BYTES), point.as_slice()) {
            Some(tail) => r.skip(tail),
            None => r.expect_zeros(10, "up-to-vertex handle tail")?,
        }
        f64s(r, 3)?;
    }
    Ok(())
}

/// The end type of an end up to a vertex.
const TO_VERTEX: u32 = 3;

/// The end type of the second direction, of an end specification whose fields start at `header`
/// and whose second end type is `second`; `None` when it has one direction.
fn second_end(r: &Reader<'_>, header: usize, second: u32) -> Res<Option<u32>> {
    let count_at = header
        .checked_add(2)
        .ok_or_else(|| bad("endspec direction count offset"))?;
    Ok((r.pu32(count_at)? == 0).then_some(second))
}

/// The bytes of the two u32 identifiers after the surface of an up-to-surface end.
const SURFACE_IDENTIFIERS: usize = 8;

/// The bytes that end the target of a first direction before the reference of the second.
const FIRST_TARGET_END: [u8; 3] = [1, 0, 0];

/// Reads the vertex of a second direction after that of the first: the bytes `01 00 00`, which a
/// sketch point reads itself, a point reference with its handle block and point, and the tail
/// before the from-end specification.
fn second_vertex(r: &mut Reader<'_>) -> Res<()> {
    if let Some(next) = r.p.checked_add(FIRST_TARGET_END.len()) {
        if r.eq(r.p, &FIRST_TARGET_END) && isclass(r, next, &[POINT_REFERENCE])? {
            r.p = next;
        }
    }
    if !isclass(r, r.p, &[POINT_REFERENCE])? {
        return Ok(());
    }
    r.ptr(None)?;
    // The owner reads another form of the handle block and its values.
    r.attempt(|r| {
        vertex_handle(r)?;
        ends_tail(r)
    })?
    .or(Ok(()))
}

/// The bytes from the f64 offset of an up-to-face block's tail to its u32.
const UPTOFACE_TAIL_ZEROS: usize = 48;

/// Whether the tail of an up-to-face block stands at `at` with its f64 offset and zero bytes, and
/// a from-end specification follows it.
pub(crate) fn tail_before_from_end(r: &Reader<'_>, at: usize) -> bool {
    const OFFSET_AT: usize = 3;
    const ZEROS_AT: usize = OFFSET_AT + 8;
    uptoface_tail_at(r, at)
        && at
            .checked_add(OFFSET_AT)
            .is_some_and(|p| r.pf64(p).is_ok_and(f64::is_finite))
        && at
            .checked_add(ZEROS_AT)
            .is_some_and(|p| r.zeros(p, UPTOFACE_TAIL_ZEROS))
        && at
            .checked_add(UPTOFACE_TAIL)
            .is_some_and(|p| isclass(r, p, &["moFromEndSpec_c"]).unwrap_or(false))
}

/// Reads the tail that ends the targets of two directions, whose first three bytes a sketch point
/// can have read.
fn ends_tail(r: &mut Reader<'_>) -> Res<()> {
    let start = [Some(r.p), r.p.checked_sub(FIRST_TARGET_END.len())]
        .into_iter()
        .flatten()
        .find(|&at| tail_before_from_end(r, at))
        .ok_or_else(|| bad(format!("second end tail at +{}", r.p)))?;
    r.p = start
        .checked_add(UPTOFACE_TAIL)
        .ok_or_else(|| bad("second end tail"))?;
    Ok(())
}

/// The bytes of a point: three f64.
pub(crate) const POINT_BYTES: usize = 24;

/// The length of the tail that ends an up-to-vertex point's handle block,
/// read from `tail`, the bytes after the version: twelve zero bytes and
/// i32 `-1` (16); twelve zero bytes before a point equal to one of `points`,
/// the copies of the point that can precede the block (12); or ten zero
/// bytes (10).
pub(crate) fn up_to_vertex_handle_tail(tail: &[u8], points: &[&[u8]]) -> Option<usize> {
    let zeros = |n: usize| {
        tail.get(..n)
            .is_some_and(|bytes| bytes.iter().all(|&byte| byte == 0))
    };
    if zeros(12) && tail.get(12..16) == Some(&[0xff; 4]) {
        Some(16)
    } else if zeros(12)
        && tail
            .get(12..12 + POINT_BYTES)
            .is_some_and(|point| points.contains(&point))
    {
        Some(12)
    } else {
        zeros(10).then_some(10)
    }
}

const UP_TO_SURFACE_ZEROS: usize = 64;

/// The bytes of an offset start's fields after its dimension: a u32, twelve
/// zero bytes, the f64 offset and a u32, without the version word.
const FROMEND_OFFSET_FIELDS: usize = 28;

const FROMEND_OFFSET_SHORT: usize = 24;

pub(crate) fn fromendspec(r: &mut Reader<'_>) -> Res<V> {
    if let Some(marks) = r.end_specs.last().map(|spec| spec.marks) {
        let references = end_references(r, marks);
        if let Some(spec) = r.end_specs.last_mut() {
            spec.references = references;
        }
    }
    let kind_at = r.p;
    let marks = [r.trace.len(), r.face_refs.len(), r.contexts.len()];
    let value = fromendspec_body(r)?;
    r.start_types.push((kind_at, r.pu32(kind_at)?));
    keep_start(r, kind_at, marks)?;
    Ok(value)
}

const END_REFERENCES: &[&str] = &[
    FACE_REFERENCE,
    POINT_REFERENCE,
    END_POINT_REFERENCE,
    "moPlaneRef_w",
    "moSolidRef_w",
    "moConstSurfRef_w",
];

fn end_references(
    r: &Reader<'_>,
    [objects, faces, contexts]: [usize; 3],
) -> Option<Vec<Option<WalkedEndTarget>>> {
    let read = r.trace.get(objects..)?;
    if read.iter().any(|object| &*object.class == "sgSketch") {
        return None;
    }
    let references = read
        .iter()
        .enumerate()
        .filter(|(_, object)| END_REFERENCES.contains(&&*object.class));
    Some(
        references
            .map(|(index, object)| {
                let start = objects.checked_add(index)?;
                target_of(r, [start, faces, contexts], &object.class)
            })
            .collect(),
    )
}

fn keep_start(r: &mut Reader<'_>, kind_at: usize, marks: [usize; 3]) -> Res<()> {
    let target = match r.pu32(kind_at)? {
        START_SURFACE => {
            target_of(r, marks, FACE_REFERENCE).or_else(|| match r.entity_from(kind_at)? {
                WalkedEntity::Datum(feature) => Some(WalkedEndTarget::Plane(feature)),
                _ => None,
            })
        }
        START_VERTEX => target_of(r, marks, POINT_REFERENCE).filter(|target| {
            matches!(
                target,
                WalkedEndTarget::Vertex {
                    entity: Some(_),
                    ..
                }
            )
        }),
        _ => None,
    };
    if let Some(target) = target {
        let end = r.p;
        r.starts.push(WalkedStart {
            kind_at,
            end,
            target,
        });
    }
    Ok(())
}

fn fromendspec_body(r: &mut Reader<'_>) -> Res<V> {
    if !r.zeros(r.p, 4) && r.p.checked_add(4).is_some_and(|at| objat(r, at)) {
        let t = r.u32()?;
        let outer = r.st.end_target;
        r.st.end_target = true;
        let target = r.ptr(None);
        r.st.end_target = outer;
        let _d = target?;
        if t == 5 {
            let fields = if r.ver.is_none_or(|v| v >= 16000) {
                const { FROMEND_OFFSET_FIELDS + 4 }
            } else {
                FROMEND_OFFSET_FIELDS
            };
            if r.p.checked_add(fields).is_none_or(|at| !objat(r, at))
                && r.zeros(r.p, 4)
                && r.p
                    .checked_add(4)
                    .and_then(|at| at.checked_add(fields))
                    .is_some_and(|at| objat(r, at))
            {
                r.skip(4);
            }
            if r.p.checked_add(4).is_some_and(|at| r.eq(at, &[1, 0, 0, 0]))
                && r.p.checked_add(8).is_some_and(|at| r.zeros(at, 16))
                && r.p
                    .checked_add(FROMEND_OFFSET_SHORT)
                    .is_some_and(|at| objat(r, at))
            {
                // The short form: a u32, u32 `1`, eight zero bytes and the
                // f64 offset, with no closing u32.
                r.u32()?;
                r.skip(12);
                return Ok(V::from(r.f64()?));
            }
            r.u32()?;
            r.expect_zeros(12, "fromend offset 12 zero")?;
        } else if t == 1
            && r.p
                .checked_add(fromend_tail(r))
                .is_some_and(|at| objat(r, at))
        {
            // The target's box ends at the offset fields.
        } else if let Some(fields) = (t == 1 && objat(r, r.p))
            .then(|| r.p.checked_sub(fromend_tail(r)))
            .flatten()
            .filter(|&fields| {
                let tail = fromend_tail(r);
                tail.checked_sub(4).is_some_and(|prefix| {
                    r.zeros(fields, prefix)
                        && fields
                            .checked_add(prefix)
                            .is_some_and(|at| r.pu32(at).is_ok_and(|word| word <= 1))
                })
            })
        {
            // The target's zero bytes ran to the next object: the offset fields (the last u32 `0`
            // or `1`) are their last bytes.
            r.p = fields;
        } else if let (1, Some(run)) = (t, plane_tail_run(r)) {
            // A plane target in its mirror form: zero bytes, then the tail
            // fields, all zero, up to the next object.
            r.skip(
                run.checked_sub(fromend_tail(r))
                    .ok_or_else(|| bad("fromend plane tail"))?,
            );
        } else if t == 1 && r.zeros(r.p, 10) {
            refblock(r)?;
            f64s(r, 4)?;
            r.expect_zeros(4, "fromend face u32 0")?;
            r.u32()?;
            r.u32()?;
            let tail: usize = if ver_or(r, 99999) >= 16000 { 16 } else { 12 };
            let later =
                r.p.checked_add(20)
                    .and_then(|p| p.checked_add(tail))
                    .ok_or_else(|| bad("fromend tail offset"))?;
            let z = if r.zeros(r.p, 16)
                && r.p
                    .checked_add(16)
                    .and_then(|p| p.checked_add(tail))
                    .is_some_and(|at| objat(r, at))
                && (!objat(r, later) || r.eq(later, &STRING_MARKER))
            {
                16
            } else {
                20
            };
            r.expect_zeros(z, "fromend zeros")?;
        } else if t == 1
            && r.eq(r.p, &[0, 0, 1, 0])
            && r.p
                .checked_add(4)
                .is_some_and(|at| isclass(r, at, &["moContextChainComponent_c"]).unwrap_or(false))
        {
            sketch::support(r, 1)?;
            r.expect_bytes(&[0, 0], "fromend context u16 0")?;
            r.u32()?;
            r.u32()?;
            r.expect_zeros(16, "fromend context zeros")?;
        } else if t == 2 {
            if r.eq(r.p, &[0, 0, 1, 0]) {
                // A reference block before the point, as in the face form,
                // and 20 zero bytes after it.
                refblock(r)?;
                // Two values and 20 zero bytes, or the vertex's three coordinates and 16 zero bytes.
                let coordinates = r.p.checked_add(16).is_some_and(|at| !r.zeros(at, 8))
                    && r.p.checked_add(24).is_some_and(|at| r.zeros(at, 16));
                f64s(r, if coordinates { 3 } else { 2 })?;
                r.expect_zeros(if coordinates { 16 } else { 20 }, "fromend vertex zeros")?;
            } else {
                if r.zeros(r.p, 4) && r.p.checked_add(20).is_some_and(|at| r.zeros(at, 16)) {
                    r.skip(4);
                }
                f64s(r, 2)?;
                r.expect_zeros(16, "fromend vertex zeros")?;
            }
        } else {
            return Err(bad(format!("fromend form {t} at +{}", r.p)));
        }
    } else if r.zeros(r.p, 4)
        && r.p.checked_add(4).is_some_and(|at| r.eq(at, &[1, 0, 0, 0]))
        && r.p.checked_add(8).is_some_and(|at| r.zeros(at, 12))
    {
        // u32 `1` in the zero block.
        r.skip(20);
    } else {
        // The start-type word `0` is followed by a 16-byte stamp, all zero in some files.
        let start_at =
            r.p.checked_add(from_end::START_TYPE)
                .ok_or_else(|| bad("fromend start type offset"))?;
        if r.pu32(start_at)? != from_end::START_TYPE_VALUE {
            return Err(bad("fromend start type zero"));
        }
        r.skip(from_end::LEN);
    }
    if r.ver.is_none_or(|v| v >= 16000) {
        r.u32()?;
    }
    let off = r.f64()?;
    r.u32()?;
    if isclass(r, r.p, &["moFR_c"])? {
        // The target's identity, then its handle block and values up to the display objects.
        let at = r.p;
        let identity = r.ptr(Some(&["moFR_c"]))?;
        let reach =
            r.p.checked_add(FROMEND_TARGET_REACH)
                .ok_or_else(|| bad("fromend target reach"))?;
        let Some(q) = (r.p..reach)
            .find(|&q| isclass(r, q, super::feature::dimension::DISPLAY).unwrap_or(false))
            .filter(|&q| {
                let run = r.find(&M12345[..8], r.p, q);
                let Some(words_len) = q.checked_sub(r.p) else {
                    return false;
                };
                let words = r.slice(r.p, words_len);
                run.map_or(!words.contains(&0xff), |run| {
                    let Some(pre_len) = run.checked_sub(r.p) else {
                        return false;
                    };
                    let Some(after) = run.checked_add(8) else {
                        return false;
                    };
                    let Some(post_len) = q.checked_sub(after) else {
                        return false;
                    };
                    !r.slice(r.p, pre_len).contains(&0xff)
                        && !r.slice(after, post_len).contains(&0xff)
                })
            })
        else {
            return Err(bad(format!("fromend target at +{at}")));
        };
        let values_len = q
            .checked_sub(r.p)
            .ok_or_else(|| bad("fromend target values length"))?;
        let values = r.slice(r.p, values_len).to_vec();
        r.jump(q)?;
        return Ok(V::map([
            ("offset", V::from(off)),
            ("identity", V::from(identity)),
            ("values", V::Bytes(values)),
        ]));
    }
    Ok(V::from(off))
}

const FROMEND_TARGET_REACH: usize = 256;

/// The bytes of an end condition's offset fields: u32 `0` from `swVersion`
/// 16000, the f64 offset and a u32.
fn fromend_tail(r: &Reader<'_>) -> usize {
    if r.ver.is_none_or(|v| v >= 16000) {
        16
    } else {
        12
    }
}

fn plane_tail_run(r: &Reader<'_>) -> Option<usize> {
    let z = r.zero_run(r.p, FROMEND_PLANE_REACH);
    (z >= FROMEND_PLANE_RUN && r.p.checked_add(z).is_some_and(|at| objat(r, at))).then_some(z)
}

const FROMEND_PLANE_RUN: usize = 32;
const FROMEND_PLANE_REACH: usize = 64;

const OFFSET_END_LEAD: [u8; 6] = [1, 0, 0, 1, 0, 0];
const OFFSET_END_REACH: usize = 160;

pub(crate) fn offset_end_block(r: &Reader<'_>) -> Option<usize> {
    let values = r.p.checked_add(OFFSET_END_LEAD.len())?;
    if !r.eq(r.p, &OFFSET_END_LEAD) || !r.pf64(values).is_ok_and(f64::is_finite) {
        return None;
    }
    let start = values.checked_add(8)?;
    let reach = r.p.checked_add(OFFSET_END_REACH)?.checked_sub(start)?;
    super::feature::next_without_ff(r, start, reach, objat)
}

const REVOLVE_AXIS_LEAD: usize = 128;

/// A revolve axis reference's zero bytes and axis tail (`u32 1`, u32 `0`, its handle block and
/// values), read when they follow the reference; whether they did.
pub(crate) fn revolve_axis_tail(r: &mut Reader<'_>) -> Res<bool> {
    let Some(z) = (0..REVOLVE_AXIS_LEAD).find(|&z| {
        r.zeros(r.p, z)
            && r.p
                .checked_add(z)
                .is_some_and(|at| r.eq(at, &[1, 0, 0, 0, 0, 0, 0, 0]))
    }) else {
        return Ok(false);
    };
    r.skip(z);
    super::feature::axis::axistail(r)?;
    Ok(true)
}

pub(crate) fn id_list_box_end(r: &Reader<'_>, values: &[V]) -> Res<Option<V>> {
    if !objat(r, r.p) {
        return Ok(None);
    }
    let more = isclass(r, r.p, &["moPerBodyChooserData_c"])?;
    Ok(Some(V::map([
        ("v", V::List(values.to_vec())),
        ("more", V::Bool(more)),
    ])))
}

#[cfg(test)]
mod tests {
    use super::{end_references, end_target, endspec, face_section};
    use crate::carchive::reader::{Stop, Trace, WalkedEndTarget, WalkedEntity, V};
    use crate::test_support::carchive::{declaration, read_with, read_with_classes};
    use cadmpeg_test_support::bytes::push_fields;
    use std::collections::HashMap;

    const TWO_DIRECTIONS: &str = "00*16";
    const ONE_DIRECTION: &str = "00*2 u32:1 00*10";
    /// The from-end specification that follows the end, and ten bytes in all.
    const NEXT: &str = "02 80 11*8";
    const TAIL: &str = "01 00 00 f64:0.25 00*48 u32:1 00*8";

    /// An up-to-surface end that opens with a direction on a line: the reference, the handle block
    /// of its line, the line's range, point and unit direction, the bytes `rest` and u16 `3`.
    fn line_directed(rest: &str) -> (Vec<u8>, usize) {
        let mut bytes = declaration("moDirectionSpec_c");
        push_fields(
            &mut bytes,
            "01 00*6 00*22 01 00*8 00*17 i32:-12345 i32:-12345 i32:-12345 00*4 u32:17000 00*12 \
             ff*4 f64:0 f64:0.7 f64:0.3 f64:0.1 f64:-0.2 f64:-1 f64:0 f64:0",
        );
        push_fields(&mut bytes, rest);
        push_fields(&mut bytes, "u16:3");
        let header = bytes.len();
        push_fields(&mut bytes, "00*2 u32:1 00*4 u32:1 00*2 u32:1 00*4 00*10");
        (bytes, header)
    }

    #[test]
    fn a_directed_end_reads_its_header_with_and_without_the_flag_after_its_line() {
        for (rest, direction) in [
            ("00*6", Some([-1.0, 0.0, 0.0])),
            ("00 01 00*4", Some([-1.0, 0.0, 0.0])),
            ("00 02 00*4", None),
            ("01 00*5", None),
        ] {
            let (bytes, header) = line_directed(rest);
            let spec = read_with(&bytes, Some(17000), |reader| {
                // A rest of neither form reads as a plain end or stops.
                let read = endspec(reader).is_ok();
                reader.end_specs.pop().filter(|_| read)
            });
            let read = spec.as_ref().and_then(|spec| spec.direction);
            assert_eq!(read, direction, "{rest}");
            if direction.is_some() {
                assert_eq!(spec.map(|spec| spec.header), Some(header), "{rest}");
            }
        }
    }

    /// A point reference, its handle block and its point.
    fn vertex(x: f64) -> String {
        format!(
            "01 80 00*2 00 00 01 00*7 05 00 00*14 i32:-12345 i32:-12345 i32:-12345 00*4 \
             u32:17000 00*12 ff*4 f64:{x} f64:0.5 f64:0.75"
        )
    }

    /// An up-to-surface end's lead and one face reference, up to its handle block.
    const SURFACE: &str = "00*4 01 u16:1 03 80 00*2 00*10 u32:9 00*4 ff*4 00*4";

    /// The bytes left after the end, and the targets of its directions.
    fn read_end(
        version: u32,
        fields: &[&str],
    ) -> Result<(usize, Vec<Option<WalkedEndTarget>>), Stop> {
        let mut bytes = Vec::new();
        for text in fields {
            push_fields(&mut bytes, text);
        }
        let classes = HashMap::from([
            (1, "moPointRef_w".into()),
            (2, "moFromEndSpec_c".into()),
            (3, "moSingleFaceRef_w".into()),
        ]);
        read_with_classes(&bytes, classes, 9, Some(version), |reader| {
            reader.objs.insert(5, "sgPointHandle".into());
            endspec(reader)?;
            let targets = end_references(reader, [0; 3]).expect("no sketch");
            Ok((bytes.len() - reader.p, targets))
        })
    }

    fn vertices(targets: &[Option<WalkedEndTarget>]) -> usize {
        let vertex = |target: &&Option<WalkedEndTarget>| {
            matches!(target, Some(WalkedEndTarget::Vertex { .. }))
        };
        targets.iter().filter(vertex).count()
    }

    #[test]
    fn two_directions_can_each_end_at_a_vertex() {
        let types = "u32:3 u32:3 00*4";
        let (first, second) = (vertex(0.125), vertex(0.375));
        let both = |tail: &str| {
            let fields = [
                TWO_DIRECTIONS,
                types,
                &first,
                "01 00 00",
                &second,
                tail,
                NEXT,
            ];
            read_end(17_000, &fields).expect("the end")
        };
        let (left, targets) = both(TAIL);
        assert_eq!((left, targets.len(), vertices(&targets)), (10, 2, 2));
        // A nonzero byte among the 48: the extrusion keeps the second handle block and the tail.
        let (left, _) = both("01 00 00 f64:0.25 00*47 07 u32:1 00*8");
        assert_eq!(left, 10 + 71 + 26 + 36 + 24);
        // One direction ends at its vertex.
        let one = [ONE_DIRECTION, "u32:3 u32:0 00*4", &first, NEXT];
        let (left, targets) = read_end(17_000, &one).expect("the end");
        assert_eq!((left, targets.len()), (10, 1));
        // The offset's tail can follow that vertex.
        for (tail, rest) in [(TAIL, 0), ("01 00 00 f64:0.25 00*48 u32:2 00*8", 71)] {
            let one = [ONE_DIRECTION, "u32:3 u32:0 00*4", &first, tail, NEXT];
            let (left, targets) = read_end(17_000, &one).expect("the end");
            assert_eq!((left, targets.len(), vertices(&targets)), (10 + rest, 1, 1));
        }
    }

    /// The line of the direction, then at most eight zero bytes and u16 `3` before the header.
    #[test]
    fn an_end_takes_the_direction_of_the_line_before_its_header() {
        let read = |zeros: usize| {
            let line = format!(
                "04 80 00*4 00*2 i32:-12345 i32:-12345 i32:-12345 00*4 u32:17000 00*12 ff*4 \
                 f64:0.5 f64:1 f64:2 f64:3 f64:0.25 f64:0 f64:1 f64:0 00*{zeros} 03 00"
            );
            let mut bytes = Vec::new();
            for text in [&line, ONE_DIRECTION, "u32:0 u32:0", NEXT] {
                push_fields(&mut bytes, text);
            }
            let classes = HashMap::from([
                (2, "moFromEndSpec_c".into()),
                (4, "moDirectionSpec_c".into()),
            ]);
            read_with_classes(&bytes, classes, 9, Some(17_000), |reader| {
                endspec(reader)?;
                let direction = reader.end_specs.last().and_then(|end| end.direction);
                Ok::<_, Stop>((bytes.len() - reader.p, direction))
            })
        };
        assert_eq!(read(0), Ok((10, Some([0.0, 1.0, 0.0]))));
        assert_eq!(read(6), Ok((10, Some([0.0, 1.0, 0.0]))));
        assert!(matches!(read(9), Err(Stop::Bad(_))));
    }

    #[test]
    fn a_second_direction_can_end_at_a_vertex_after_a_surface() {
        let block = "i32:-12345 i32:-12345 i32:-12345 00*4 u32:17000 00*12 \
                     f64:-1 f64:1 f64:1 f64:-1 00*4 u32:78 u32:98";
        let second = vertex(0.375);
        let read = |header: &str, tail: &str| {
            let types = "u32:4 u32:3";
            let fields = [header, types, SURFACE, block, &second, tail, NEXT];
            read_end(17_000, &fields)
        };
        let (left, targets) = read(TWO_DIRECTIONS, TAIL).expect("the end");
        assert_eq!((left, targets.len(), vertices(&targets)), (10, 2, 1));
        for (header, tail) in [
            (ONE_DIRECTION, TAIL),
            (TWO_DIRECTIONS, "01 00 00 f64:0.25 00*48 u32:2 00*8"),
        ] {
            assert!(matches!(read(header, tail), Err(Stop::Bad(_))));
        }
    }

    /// The box follows the version at once before `swVersion` 9000.
    #[test]
    fn an_early_surface_end_has_no_bytes_between_version_and_box() {
        let read = |version: u32, gap: &str, zeros: usize| {
            let block = format!(
                "i32:-12345 i32:-12345 00*4 u32:{version} {gap} f64:-1 f64:1 f64:1 f64:-1 00*4 \
                 u32:120 u32:98 01 00 00 f64:0.25 00*{zeros} u32:1 00*4"
            );
            let fields = [ONE_DIRECTION, "u32:4 u32:0", SURFACE, &block, NEXT];
            read_end(version, &fields).map(|(left, _)| left)
        };
        assert_eq!(read(7000, "", 48), Ok(10));
        assert_eq!(read(9000, "00*8", 48), Ok(10));
        assert!(matches!(read(12_000, "", 48), Err(Stop::Bad(_))));
        // Another count of zero bytes is not this tail.
        assert_ne!(read(7000, "", 47), Ok(10));
    }

    #[test]
    fn an_end_up_to_a_surface_takes_the_body_of_a_surface_reference() {
        let body = WalkedEntity::Body(Some(vec![77, 7, 3, 0, 1]));
        for (class, known) in [("moConstSurfRef_w", true), ("moLineRef_w", false)] {
            read_with(&[0; 40], None, |reader| {
                reader.trace.push(Trace {
                    class: class.into(),
                    at: 10,
                    body: 12,
                });
                reader.entity_reads = vec![(20, Some(body.clone()))];
                reader.p = 30;
                let form = V::List(vec![V::from("up-to-surface")]);
                let target = end_target(reader, [0; 3], &form);
                let expected = WalkedEndTarget::Body(Box::new(body.clone()));
                assert_eq!(target, known.then_some(expected));
            });
        }
    }

    /// A face's handle block, its box of four f64, u32 `0` and two u32 stand between the face and
    /// the u16 `1` before the sweep's contact.
    #[test]
    fn a_sweep_section_on_a_face_ends_after_its_two_identifiers() {
        let end = |zero: &str| {
            let mut bytes = Vec::new();
            push_fields(
                &mut bytes,
                &format!(
                    "01 80 05 00 00*10 u32:101 00*4 ff*4 00*4 i32:-12345 i32:-12345 i32:-12345 \
                     00*4 u32:17000 00*12 ff*4 f64:-1 f64:1 f64:1 f64:-1 {zero} u32:7 u32:8 01 00"
                ),
            );
            let classes = HashMap::from([(1, "moSingleFaceRef_w".into())]);
            read_with_classes(&bytes, classes, 9, Some(17_000), |reader| {
                reader.objs.insert(5, "moCompFace_c".into());
                face_section(reader).map(|_| bytes.len() - reader.p)
            })
        };
        assert_eq!(end("00*4"), Ok(2));
        assert!(matches!(end("u32:1"), Err(Stop::Bad(_))));
    }
}
