//! The end specification blocks: an extrusion end up to a body (its handle block) and up to a
//! face (its face reference block).

use super::super::reader::{
    bad, ForeignEntity, ForeignVertex, Reader, Res, WalkedEndSpec, WalkedEndTarget, WalkedEntity,
    WalkedStart, V,
};
use super::feature::extrusion_block::EXTRUSION_OVERLAP_VERSION;
use super::feature::{
    f64s, flag_run_end, is76, isblob, isclass, isver, list, objat, two_handle_at, ver_or, FFFEFF,
    M12345, SURFACE_BODY_HANDLE_REACH, TWO_HANDLE_RUN,
};
use super::refs::refblock;
use super::sketch;
use crate::layout::from_end_spec_stamped_start as from_end;
use crate::layout::up_to_surface_short_tail as surface_tail_short;
use crate::resolved_features::extrusion_start::{START_SURFACE, START_VERTEX};

/// An up-to-body end's handle block after its body selector: eight zero
/// bytes, an identifier, u32 `0`, i32 `-1`, u32 `0`, three i32 `-12345`, u32
/// `0`, the version, twelve zero bytes, i32 `-1` and two u32.
pub(crate) fn up_to_body_handle(r: &mut Reader<'_>) -> Res<()> {
    let two_run = r.p + UP_TO_BODY_HANDLE_RUN;
    if r.zeros(r.p, 8)
        && r.ffs(r.p + 16, 4)
        && r.eq(two_run, &M12345[..8])
        && !r.eq(two_run + 8, &M12345[8..])
        && r.zeros(two_run + 8, 4)
        && isver(r, two_run + 12)
        && r.zeros(two_run + 16, 8)
        && (objat(r, two_run + 32) || (r.zeros(two_run + 32, 4) && objat(r, two_run + 36)))
    {
        // Two i32 `-12345` in place of three, eight zero bytes after the version and two u32
        // before the next object or the owner's closing word.
        r.p = two_run + 32;
        return Ok(());
    }
    if !(r.zeros(r.p, 8) && r.eq(r.p + UP_TO_BODY_HANDLE_RUN, &M12345)) {
        return Ok(());
    }
    r.skip(8);
    r.u32()?;
    r.expect_zeros(4, "up-to-body handle u32 0")?;
    r.expect_bytes(&[0xff; 4], "up-to-body handle -1")?;
    r.expect_zeros(4, "up-to-body handle u32 0 before the run")?;
    r.skip(M12345.len());
    r.expect_zeros(4, "up-to-body handle u32 0 after the run")?;
    r.u32()?;
    r.expect_zeros(12, "up-to-body handle zero bytes")?;
    if !r.ffs(r.p, 4) && r.zeros(r.p + 8, 2) && objat(r, r.p + 10) {
        // No closing i32 `-1`: two u32 and u16 `0` before the next object.
        r.u32()?;
        r.u32()?;
        r.skip(2);
        return Ok(());
    }
    if !r.ffs(r.p, 4) && r.zeros(r.p + 4, 8) && objat(r, r.p + 12) {
        // An identifier and u32 `0` in place of the closing i32 `-1` and two u32, then the
        // owner's closing word.
        r.u32()?;
        r.u32()?;
        return Ok(());
    }
    if !r.ffs(r.p, 4) && r.zeros(r.p + 4, 4) && (objat(r, r.p + 8) || objat(r, r.p + 12)) {
        // An identifier and u32 `0` in place of the closing i32 `-1` and two u32, then the next
        // object or the owner's closing word.
        r.u32()?;
        r.u32()?;
        return Ok(());
    }
    r.expect_bytes(&[0xff; 4], "up-to-body handle closing -1")?;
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
        && objat(reader, reader.p + UPTOFACE_SHORT_LEAD.len())
    {
        return Some(UPTOFACE_SHORT_LEAD.len());
    }
    [0, UPTOFACE_FLAG.len(), UPTOFACE_PREFIX.len()]
        .into_iter()
        .find(|&prefix| {
            let lead = prefix + UPTOFACE_LEAD.len();
            reader.eq(reader.p + prefix, &UPTOFACE_LEAD)
                && match prefix {
                    0 => true,
                    1 => reader.eq(reader.p, &UPTOFACE_FLAG),
                    _ => reader.eq(reader.p, &UPTOFACE_PREFIX),
                }
                && objat(reader, reader.p + lead)
        })
        .map(|prefix| prefix + UPTOFACE_LEAD.len())
}

/// How far an up-to-face block's offset and words can run before the next object.
const UPTOFACE_OFFSET_REACH: usize = 128;

/// The short lead of an up-to-face block: the last three bytes of `UPTOFACE_LEAD`.
const UPTOFACE_SHORT_LEAD: [u8; 3] = [1, 1, 0];

/// The bytes before an up-to-face block's face reference.
pub(crate) const UPTOFACE_LEAD: [u8; 5] = [0, 0, 1, 1, 0];

/// The bytes that can precede that lead.
const UPTOFACE_PREFIX: [u8; 3] = [0, 0, 1];

/// A flag byte that can precede that lead instead.
const UPTOFACE_FLAG: [u8; 1] = [1];

/// Where the words after an up-to-face block's surface body target end: at the end's display
/// objects or its from-end specification, with no `ff` byte before them.
fn surface_target_end(r: &Reader<'_>) -> Option<usize> {
    (r.p..r.p + UPTOFACE_OFFSET_REACH)
        .find(|&q| {
            isclass(r, q, super::feature::dimension::DISPLAY).unwrap_or(false)
                || isclass(r, q, &["moFromEndSpec_c"]).unwrap_or(false)
        })
        .filter(|&q| !r.slice(r.p, q - r.p).contains(&0xff))
}

/// An extrusion direction's up-to-face block: the face reference, its
/// reference block, four f64, u32 `0`, two u32 and a 71-byte tail.
pub(crate) fn uptoface(reader: &mut Reader<'_>) -> Res<()> {
    let lead = uptoface_lead(reader).unwrap_or(UPTOFACE_LEAD.len());
    reader.skip(lead);
    let outer = reader.st.sk.uptoface_target();
    reader.st.sk.set_uptoface_target(true);
    let target = reader.ptr(None);
    reader.st.sk.set_uptoface_target(outer);
    let target = target?;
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
    if reader.zeros(reader.p, 2) && reader.pf64(reader.p + 2)?.abs() == 1.0 {
        reader.skip(2); // a u16 0 can stand before the four gaps
    }
    for _ in 0..4 {
        reader.f64()?;
    }
    if reader.eq(reader.p, &[1, 0, 0, 0]) && isblob(reader, reader.p + 4)? {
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
        && reader.pu32(at + 59).is_ok_and(|w| w <= 1)
        && reader.zeros(at + 63, 8)
}

pub(crate) fn uptoface_tail(reader: &mut Reader<'_>) -> Res<()> {
    if reader.eq(reader.p, &UPTOFACE_SHORT_LEAD)
        && objat(reader, reader.p + UPTOFACE_SHORT_LEAD.len())
    {
        // No tail: a further up-to-face block follows with the short lead.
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
            if let Some(q) = (reader.p + 8..reader.p + UPTOFACE_OFFSET_REACH).find(|&q| {
                objat(reader, q) && !reader.slice(reader.p + 8, q - reader.p - 8).contains(&0xff)
            }) {
                // An offset (f64) and words without `ff` bytes up to the next object.
                reader.p = q;
                return Ok(());
            }
        }
        return Err(bad(format!("up-to-face block tail at +{}", reader.p)));
    }
    reader.skip(UPTOFACE_TAIL);
    Ok(())
}

/// The most bytes from an up-to-body end's bodies to its handle block.
const UP_TO_BODY_REACH: usize = 160;

/// An up-to-surface end whose target is a body: a little-endian u32, u32,
/// byte `1`, a little-endian u16 count and that many bodies, then a handle
/// block and a box of four f64 and u32 `0`.
pub(crate) fn up_to_body(r: &mut Reader<'_>) -> Res<V> {
    r.skip(9);
    let n = r.u16()?;
    for _ in 0..n {
        r.ptr(None)?;
    }
    let two = (r.p..r.p + UP_TO_BODY_REACH).find(|&q| two_handle_at(r, q));
    let three = r
        .find(&M12345, r.p, r.p + UP_TO_BODY_REACH)
        .filter(|&run| two.is_none_or(|q| run < q));
    match (three, two) {
        (Some(run), _) => {
            r.p = run + 12;
            r.expect_zeros(4, "up-to-body u32 0")?;
            r.u32()?;
            r.expect_zeros(12, "up-to-body 12 zero")?;
            if !r.ffs(r.p, 4) && r.zeros(r.p + 4, 4) {
                // An identifier and u32 `0` in place of the i32 `-1`.
                r.u32()?;
                r.skip(4);
            } else {
                r.expect_bytes(&[0xff; 4], "up-to-body -1")?;
            }
        }
        (None, Some(run)) => {
            r.p = run + TWO_HANDLE_RUN;
            r.u32()?;
            r.expect_zeros(8, "up-to-body 8 zero after the version")?;
        }
        (None, None) => {
            let Some(gap) = (r.p..r.p + UP_TO_BODY_REACH).find(|&q| {
                r.eq(q, &[0, 0, 1, 0])
                    && isclass(r, q + 4, &["moContextChainComponent_c"]).unwrap_or(false)
            }) else {
                return Err(bad("up-to-body handle block"));
            };
            // An in-context body: values up to the support sequence (u16 `0`, u16 `1`, a context
            // component and the face geometry).
            let words = r.slice(r.p, gap - r.p).to_vec();
            r.p = gap;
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

/// The zero bytes after the box-form plane of an end specification's
/// direction reference.
const DIRECTION_PLANE_TAIL: usize = 14;

/// The bytes before an up-to-surface end's face count.
const SURFACE_LEAD: [u8; 5] = [0, 0, 0, 0, 1];
/// A 76-byte block of the extrusion's kind. The plain block opens
/// `00 00 01 00 00 01 00 00`. A drafted block has a nonzero byte at +1 and
/// `01 00 00 01 00 00` at +2. `is76` is wider than this lead, so the
/// short-tail fallback must not use it.
fn extrusion_block_lead(r: &Reader<'_>, at: usize) -> bool {
    const PLAIN: [u8; 8] = [0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00];
    const DRAFTED: [u8; 6] = [0x01, 0x00, 0x00, 0x01, 0x00, 0x00];
    r.eq(at, &PLAIN)
        || (r.slice(at + 1, 1).first().is_some_and(|&byte| byte != 0) && r.eq(at + 2, &DRAFTED))
}

/// `moEndSpec_c`.
pub(crate) fn endspec(r: &mut Reader<'_>) -> Res<V> {
    let mut place = Place::at(r);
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

/// Where the fields of an end spec stand, after the reference of its direction.
struct Place {
    header: usize,
    kind_at: usize,
    /// The objects, the face references and the context components read before its target.
    marks: [usize; 3],
    /// The unit vector of the face or line that the direction names.
    direction: Option<[f64; 3]>,
}

impl Place {
    fn at(r: &Reader<'_>) -> Self {
        Self {
            header: r.p,
            kind_at: r.p + 16,
            marks: [r.trace.len(), r.face_refs.len(), r.contexts.len()],
            direction: None,
        }
    }
}

/// What the end that `value` summarises ends at: the objects read from `objects` on and the face
/// references from `faces` and the context components from `contexts` on are its own.
fn end_target(
    r: &Reader<'_>,
    [objects, faces, contexts]: [usize; 3],
    value: &V,
) -> Option<WalkedEndTarget> {
    let V::List(fields) = value else {
        return None;
    };
    let class = match fields.first()? {
        V::Str(form) if form == "up-to-surface" => FACE_REFERENCE,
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

/// The class of a reference to one face.
const FACE_REFERENCE: &str = "moSingleFaceRef_w";
/// The class of a reference to a point.
const POINT_REFERENCE: &str = "moPointRef_w";

/// The target that the first object of the class `class` refers to, among the objects read from
/// `objects` on, with the face references from `faces` and the context components from `contexts`
/// on.
fn target_of(
    r: &Reader<'_>,
    [objects, faces, contexts]: [usize; 3],
    class: &str,
) -> Option<WalkedEndTarget> {
    let objects = r.trace.get(objects..)?;
    let first = objects.iter().position(|object| &*object.class == class)?;
    let at = objects[first].at;
    let next = objects[first + 1..]
        .iter()
        .position(|object| END_REFERENCES.contains(&&*object.class))
        .map_or(objects.len(), |next| first + 1 + next);
    let end = objects.get(next).map_or(r.p, |object| object.at);
    let foreign = objects[first..next]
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
    if matches!(class, "moSolidRef_w" | "moConstSurfRef_w") {
        return match r.entity_in(at..end)? {
            WalkedEntity::Body(list) if foreign.is_none() => list.map(WalkedEndTarget::Body),
            _ => None,
        };
    }
    if class != FACE_REFERENCE {
        let entity = foreign
            .is_none()
            .then(|| r.entity_in(at..end))
            .flatten()
            .and_then(|entity| match entity {
                WalkedEntity::Vertex(_) => Some(entity),
                WalkedEntity::SketchPoint { sketch, .. } => Some(WalkedEntity::SketchPoint {
                    sketch,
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
    let mut faces = r
        .face_refs
        .get(faces..)?
        .iter()
        .filter(|face| (at..end).contains(&face.start));
    let face = faces.next()?;
    if faces.next().is_some() {
        return None;
    }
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
fn held_point(r: &Reader<'_>, span: std::ops::Range<usize>) -> Option<[f64; 3]> {
    let run = r.find(&M12345, span.start, span.end)?;
    let tail = run + M12345.len();
    let values = tail + HELD_POINT_LEAD;
    if !r.zeros(tail, 4)
        || !r.zeros(tail + 8, 12)
        || !r.eq(values - 4, &[0xff; 4])
        || values + POINT_BYTES > span.end
    {
        return None;
    }
    let value = |at: usize| {
        r.pf64(values + 8 * at)
            .ok()
            .filter(|value| value.is_finite())
    };
    Some([value(0)?, value(1)?, value(2)?])
}

/// The bytes from the run of i32 `-12345` to those three f64.
const HELD_POINT_LEAD: usize = 24;

/// The bytes before a directed end's header: a little-endian u16 `3`.
const DIRECTED_LEAD: [u8; 2] = [3, 0];
/// The bytes of the direction's plane that can stand before that u16.
const DIRECTED_PLANE_REST: usize = 16;
/// The zero bytes that can stand before that u16 after the direction's line.
const DIRECTED_LINE_ZEROS: usize = 8;
/// The last end type of an end spec.
const END_TYPE_LAST: u32 = 9;

/// Whether an end spec's header and its two end types stand at `at`: u16 `0`, the direction
/// count, the Boolean word and the reversal word, each `0` or `1`, and u16 `0`.
fn header_at(r: &Reader<'_>, at: usize) -> bool {
    let word = |offset: usize, last: u32| r.pu32(at + offset).is_ok_and(|word| word <= last);
    r.zeros(at, 2)
        && word(2, 1)
        && word(6, 1)
        && word(10, 1)
        && r.zeros(at + 14, 2)
        && word(16, END_TYPE_LAST)
        && word(20, END_TYPE_LAST)
}

/// Where the header of an end spec with a direction stands, from `at` on.
fn directed_header(r: &Reader<'_>, at: usize) -> Option<usize> {
    std::iter::once(DIRECTED_PLANE_REST)
        .chain((0..=DIRECTED_LINE_ZEROS).take_while(|&zeros| r.zeros(at, zeros)))
        .map(|lead| at + lead)
        .find(|&lead| r.eq(lead, &DIRECTED_LEAD) && header_at(r, lead + DIRECTED_LEAD.len()))
        .map(|lead| lead + DIRECTED_LEAD.len())
}

/// Reads the reference of the end's direction, up to the end's header.
fn direction(r: &mut Reader<'_>) -> Res<()> {
    r.end_direction = None;
    r.st.sk.set_end_direction(true);
    let direction = r.ptr(Some(&["moDirectionSpec_c"]));
    r.st.sk.set_end_direction(false);
    direction?;
    if r.eq(r.p, &[0, 0, 1, 0, 0, 0, 0, 0, 0, 0]) && r.eq(r.p + 26, &M12345) {
        r.skip(10);
        r.ptr(None)?;
        r.expect_zeros(14, "direction handle zero bytes")?;
        r.skip(M12345.len());
        r.expect_zeros(4, "direction handle u32 0")?;
        r.u32()?;
        r.expect_zeros(12, "direction handle tail")?;
        r.expect_bytes(&[0xff; 4], "direction handle -1")?;
        let plane = sketch::box_plane(r)?;
        r.end_direction = sketch::frame_vector(&plane);
        r.expect_zeros(DIRECTION_PLANE_TAIL, "direction plane zero bytes")?;
    }
    if let Some(header) = directed_header(r, r.p) {
        r.p = header;
        return Ok(());
    }
    if let Some((line, end)) = sketch::line_after_handle(r) {
        // Words, the handle block of the reference's edge, the line's range, point and direction.
        if let Some(header) = directed_header(r, end) {
            r.p = header;
            r.end_direction = Some(line);
        }
    }
    Ok(())
}

/// The body; `place` takes where the header and the end type stand.
fn endspec_body(r: &mut Reader<'_>, place: &mut Place) -> Res<V> {
    let directed = isclass(r, r.p, &["moDirectionSpec_c"])?;
    if directed {
        direction(r)?;
    }
    *place = Place::at(r);
    if directed {
        place.direction = r.end_direction.take();
    }
    r.skip(16);
    let typ = r.u32()?;
    let _v = r.u32()?;
    if matches!(typ, 0 | 5 | 6 | 7 | 9) {
        return Ok(list(vec![V::from("blind-ish"), V::from(typ)]));
    }
    if matches!(typ, 1 | 2) {
        // The display object of the end's depth dimension stands in place of the two bytes.
        if !isclass(r, r.p, super::feature::dimension::DISPLAY)? {
            r.skip(2);
            if is76(r, r.p) && is76(r, r.p + 76) {
                r.skip(76);
            }
        }
        return Ok(list(vec![V::from("depth"), V::from(typ)]));
    }
    if typ == 4 && r.zeros(r.p, 2) && objat(r, r.p + 2) {
        // No surface: two zero bytes before the next object.
        r.skip(2);
        return Ok(list(vec![V::from("up-to-surface"), V::from(typ)]));
    }
    if typ == 4 && r.eq(r.p, &SURFACE_LEAD) {
        r.skip(SURFACE_LEAD.len());
        let n = r.u16()?;
        for _ in 0..n {
            r.ptr(None)?;
            if let Some(run) = r
                .find(&M12345, r.p, r.p + SURFACE_BODY_HANDLE_REACH)
                .filter(|&run| {
                    r.zeros(run + 12, 4)
                        && isver(r, run + 16)
                        && r.zeros(run + 20, 12)
                        && r.zeros(run + 36, 4)
                        && r.eq(run + 40, &[1, 1, 0])
                })
            {
                // The face's handle block, then the target body in its up-to-body form (an
                // identifier, u32 `0`, byte `1` and the bodies) in place of the face's box.
                r.p = run + 32;
                return up_to_body(r);
            }
            if !objat(r, r.p) {
                // A plane reference reads its own geometry; the next object follows it.
                sketch::support(r, 1)?;
            }
        }
        let at = r.p;
        let short_lead = ver_or(r, 0) == EXTRUSION_OVERLAP_VERSION
            && r.eq(
                at + surface_tail_short::LEAD,
                &surface_tail_short::LEAD_VALUE,
            );
        if short_lead
            && r.pf64(at + surface_tail_short::SURFACE_OFFSET)
                .is_ok_and(f64::is_finite)
            && r.zeros(
                at + surface_tail_short::ZEROS,
                surface_tail_short::FLAG - surface_tail_short::ZEROS,
            )
            && matches!(r.pu32(at + surface_tail_short::FLAG), Ok(0 | 1))
            && r.zeros(
                at + surface_tail_short::TRAILING_ZEROS,
                surface_tail_short::LEN - surface_tail_short::TRAILING_ZEROS,
            )
            && isclass(r, at + surface_tail_short::LEN, &["moFromEndSpec_c"])?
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
            if r.eq(r.p + l + 4, &[0x00, 0x01, 0x00, 0x00])
                && (!short_lead || extrusion_block_lead(r, r.p + l) || objat(r, r.p + l))
            {
                r.skip(l);
                found = true;
                break;
            }
        }
        if short_lead && !found {
            return Err(bad(format!("up-to-surface short tail at +{at}")));
        }
        if !found && r.eq(r.p + 8, &[1, 1, 0]) {
            return up_to_body(r);
        }
        if let Some(lead) = [2_usize, 4]
            .into_iter()
            .find(|&lead| !found && r.zeros(r.p, lead) && r.eq(r.p + lead + 8, &[1, 1, 0]))
        {
            // u16 `0` or u32 `0` before the target body's identifier.
            r.skip(lead);
            return up_to_body(r);
        }
        if !found {
            if let Some(z) =
                (0..=UP_TO_SURFACE_ZEROS).find(|&z| r.zeros(r.p, z) && objat(r, r.p + z))
            {
                // Zero bytes up to the next object in place of the tail.
                r.skip(z);
                return Ok(list(vec![V::from("up-to-surface"), V::from(n)]));
            }
            return Err(bad(format!("up-to-surface tail at +{}", r.p)));
        }
        return Ok(list(vec![V::from("up-to-surface"), V::from(n)]));
    }
    let vertex_lead = if r.zeros(r.p, 4) {
        Some(4)
    } else {
        // u16 `0` before the vertex.
        (r.zeros(r.p, 2) && objat(r, r.p + 2)).then_some(2)
    };
    if let (3, Some(lead)) = (typ, vertex_lead) {
        r.skip(lead);
        let rf = r.ptr(None)?;
        let class = rf.obj_class().map(str::to_owned);
        let lead = if r.eq(r.p, &[0, 0, 1, 0, 0, 0]) { 2 } else { 0 };
        if r.eq(r.p + lead, &[1, 0, 0, 0, 0, 0, 0, 0]) && r.eq(r.p + lead + 24, &M12345) {
            // The point's handle block and the point again.
            let point =
                r.p.checked_sub(POINT_BYTES)
                    .map(|at| r.slice(at, POINT_BYTES));
            r.skip(lead + 8);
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
        while isclass(r, r.p, &["moPointRef_w"])? {
            r.ptr(None)?;
        }
        return Ok(list(vec![V::from("up-to-vertex"), V::from(class)]));
    }
    Err(bad(format!("endspec type {typ} at +{}", r.p)))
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

/// The most zero bytes an up-to-surface end writes in place of its tail.
const UP_TO_SURFACE_ZEROS: usize = 64;

/// The bytes of an offset start's fields after its dimension: a u32, twelve
/// zero bytes, the f64 offset and a u32, without the version word.
const FROMEND_OFFSET_FIELDS: usize = 28;

/// The bytes of the short offset start after its dimension.
const FROMEND_OFFSET_SHORT: usize = 24;

/// `moFromEndSpec_c`.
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

/// The classes of the references that an end names its target with.
const END_REFERENCES: &[&str] = &[
    FACE_REFERENCE,
    POINT_REFERENCE,
    "moEndPointRef_w",
    "moPlaneRef_w",
    "moSolidRef_w",
    "moConstSurfRef_w",
];

/// What each reference of the end whose targets start at `marks` names, up to the reader's
/// position. `None` where a sketch stands between them, which another feature owns.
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
            .map(|(index, object)| target_of(r, [objects + index, faces, contexts], &object.class))
            .collect(),
    )
}

/// Keeps the start whose type word stands at `kind_at` where it names one face, plane or vertex; `marks` are
/// those of [`target_of`].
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
    if !r.zeros(r.p, 4) && objat(r, r.p + 4) {
        let t = r.u32()?;
        let outer = r.st.end_target;
        r.st.end_target = true;
        let target = r.ptr(None);
        r.st.end_target = outer;
        let _d = target?;
        if t == 5 {
            let fields = FROMEND_OFFSET_FIELDS
                + if r.ver.is_none_or(|v| v >= 16000) {
                    4
                } else {
                    0
                };
            if !objat(r, r.p + fields) && r.zeros(r.p, 4) && objat(r, r.p + 4 + fields) {
                r.skip(4);
            }
            if r.eq(r.p + 4, &[1, 0, 0, 0])
                && r.zeros(r.p + 8, 16)
                && objat(r, r.p + FROMEND_OFFSET_SHORT)
            {
                // The short form: a u32, u32 `1`, eight zero bytes and the
                // f64 offset, with no closing u32.
                r.u32()?;
                r.skip(12);
                return Ok(V::from(r.f64()?));
            }
            r.u32()?;
            r.expect_zeros(12, "fromend offset 12 zero")?;
        } else if t == 1 && objat(r, r.p + fromend_tail(r)) {
            // The target's box ends at the offset fields.
        } else if let Some(fields) = (t == 1 && objat(r, r.p))
            .then(|| r.p.checked_sub(fromend_tail(r)))
            .flatten()
            .filter(|&fields| {
                let tail = fromend_tail(r);
                r.zeros(fields, tail - 4) && r.pu32(fields + tail - 4).is_ok_and(|word| word <= 1)
            })
        {
            // The target's zero bytes ran to the next object: the offset fields (the last u32 `0`
            // or `1`) are their last bytes.
            r.p = fields;
        } else if let (1, Some(run)) = (t, plane_tail_run(r)) {
            // A plane target in its mirror form: zero bytes, then the tail
            // fields, all zero, up to the next object.
            r.skip(run - fromend_tail(r));
        } else if t == 1 && r.zeros(r.p, 10) {
            refblock(r)?;
            f64s(r, 4)?;
            r.expect_zeros(4, "fromend face u32 0")?;
            r.u32()?;
            r.u32()?;
            let tail = if ver_or(r, 99999) >= 16000 { 16 } else { 12 };
            let later = r.p + 20 + tail;
            let z = if r.zeros(r.p, 16)
                && objat(r, r.p + 16 + tail)
                && (!objat(r, later) || r.eq(later, &FFFEFF))
            {
                16
            } else {
                20
            };
            r.expect_zeros(z, "fromend zeros")?;
        } else if t == 1
            && r.eq(r.p, &[0, 0, 1, 0])
            && isclass(r, r.p + 4, &["moContextChainComponent_c"])?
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
                let coordinates = !r.zeros(r.p + 16, 8) && r.zeros(r.p + 24, 16);
                f64s(r, if coordinates { 3 } else { 2 })?;
                r.expect_zeros(if coordinates { 16 } else { 20 }, "fromend vertex zeros")?;
            } else {
                if r.zeros(r.p, 4) && r.zeros(r.p + 20, 16) {
                    r.skip(4);
                }
                f64s(r, 2)?;
                r.expect_zeros(16, "fromend vertex zeros")?;
            }
        } else {
            return Err(bad(format!("fromend form {t} at +{}", r.p)));
        }
    } else if r.zeros(r.p, 4) && r.eq(r.p + 4, &[1, 0, 0, 0]) && r.zeros(r.p + 8, 12) {
        // u32 `1` in the zero block.
        r.skip(20);
    } else {
        // The start-type word `0` is followed by a 16-byte stamp, all zero in some files.
        if r.pu32(r.p + from_end::START_TYPE)? != from_end::START_TYPE_VALUE {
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
        let Some(q) = (r.p..r.p + FROMEND_TARGET_REACH)
            .find(|&q| isclass(r, q, super::feature::dimension::DISPLAY).unwrap_or(false))
            .filter(|&q| {
                let run = r.find(&M12345[..8], r.p, q);
                let words = r.slice(r.p, q - r.p);
                run.map_or(!words.contains(&0xff), |run| {
                    !r.slice(r.p, run - r.p).contains(&0xff)
                        && !r.slice(run + 8, q - run - 8).contains(&0xff)
                })
            })
        else {
            return Err(bad(format!("fromend target at +{at}")));
        };
        let values = r.slice(r.p, q - r.p).to_vec();
        r.p = q;
        return Ok(V::map([
            ("offset", V::from(off)),
            ("identity", V::from(identity)),
            ("values", V::Bytes(values)),
        ]));
    }
    Ok(V::from(off))
}

/// How far a from-end target's handle block and values run before the display objects.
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

/// The zero bytes from the read position to the next object, when they are
/// at least `FROMEND_PLANE_RUN` long and end at an object.
fn plane_tail_run(r: &Reader<'_>) -> Option<usize> {
    let mut z = 0;
    while z < FROMEND_PLANE_REACH && r.zeros(r.p + z, 1) {
        z += 1;
    }
    (z >= FROMEND_PLANE_RUN && objat(r, r.p + z)).then_some(z)
}

/// The fewest zero bytes after a plane target of an end condition.
const FROMEND_PLANE_RUN: usize = 32;
/// The most zero bytes after a plane target of an end condition.
const FROMEND_PLANE_REACH: usize = 64;

/// The opening bytes of an extrusion end block that holds an offset.
const OFFSET_END_LEAD: [u8; 6] = [1, 0, 0, 1, 0, 0];
/// How far that block's words run before the next object.
const OFFSET_END_REACH: usize = 160;

/// The end of an extrusion end block that holds an offset, when one starts here.
pub(crate) fn offset_end_block(r: &Reader<'_>) -> Option<usize> {
    let values = r.p + OFFSET_END_LEAD.len();
    if !r.eq(r.p, &OFFSET_END_LEAD) || !r.pf64(values).is_ok_and(f64::is_finite) {
        return None;
    }
    (values + 8..r.p + OFFSET_END_REACH)
        .find(|&q| objat(r, q))
        .filter(|&q| !r.slice(values + 8, q - values - 8).contains(&0xff))
}

/// The most zero bytes between a revolve's axis reference and its axis tail.
const REVOLVE_AXIS_LEAD: usize = 128;

/// A revolve axis reference's zero bytes and axis tail (`u32 1`, u32 `0`, its handle block and
/// values), read when they follow the reference; whether they did.
pub(crate) fn revolve_axis_tail(r: &mut Reader<'_>) -> Res<bool> {
    let Some(z) = (0..REVOLVE_AXIS_LEAD)
        .find(|&z| r.zeros(r.p, z) && r.eq(r.p + z, &[1, 0, 0, 0, 0, 0, 0, 0]))
    else {
        return Ok(false);
    };
    r.skip(z);
    super::feature::axis::axistail(r)?;
    Ok(true)
}

/// A box whose identifier list the next object follows at once: the box's values, and whether
/// that object is a further unit's chooser.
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
mod tests;
