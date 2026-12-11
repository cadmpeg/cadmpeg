//! Feature rules: the named-object header, the feature-object block and body
//! head, folders, reference planes and their data, components, profiles,
//! parameters, dimensions, bodies, fillets, sheet metal, patterns and
//! geometry records.

use cadmpeg_core::decode::View;

use super::super::reader::{bad, MarkOwner, ParameterRecord, Ptr, Reader, Res, Stop, V};
use super::{ctx, sketch};
use crate::layout::axis_tail_version_15000_prefix as tail_prefix;
use crate::layout::bend_block_trailer as bend_trailer;
use crate::layout::bend_flange_block_lead as flange_lead;
use crate::layout::bend_table_axes_end as table_axes_end;
use crate::layout::bend_table_axes_lead as table_axes_lead;
use crate::layout::bend_table_axis as table_axis;
use crate::layout::bend_table_values_lead as table_values;
use crate::layout::bend_table_values_tail as table_tail;
use crate::layout::byref_end_point_handle as end_handle;
use crate::layout::byref_end_point_handle_tail as end_handle_tail;
use crate::layout::corner_relief_tail as relief_tail;
use crate::layout::cut_list_folder_tail as cut_tail;
use crate::layout::cut_list_sort_head as sort_head;
use crate::layout::detail_cabinet_link_tail as cabinet_link;
use crate::layout::detail_folder_item_tail as folder_item_tail;
use crate::layout::display_object_lead as display_lead;
use crate::layout::extrusion_drafted_compact_tail as compact_drafted_tail;
use crate::layout::extrusion_drafted_short_tail as drafted_tail;
use crate::layout::flange_edge_data_lead as edge_lead;
use crate::layout::flange_edge_zeros as edge_zeros;
use crate::layout::flat_pattern_tail_block as flat_tail;
use crate::layout::from_end_spec_stamped_start as from_end;
use crate::layout::linear_edge_geometry as edge_geometry;
use crate::layout::plane_geometry_handle_short as short_handle;
use crate::layout::profile_block_after_instance_prefix as profile_instance;
use crate::layout::reference_dimension_prefix as ref_dim_prefix;
use crate::layout::revolution_line_reference_record_tail as record_tail;
use crate::layout::revolution_turn_block as turn;
use crate::layout::sheet_metal_flag_words as sheet_flags;
use crate::layout::sketch_dimension_parameter_trailer as trailer;
use crate::layout::sketch_dimension_parameter_trailer_before_10000 as trailer_before_10000;
use crate::layout::spatial_dim_handle_head as spatial_head;
use crate::layout::ui_bend_trailer as ui_trailer;
use crate::layout::weldment_feature_own_bytes as weldment_own;

mod blend;
mod hole_data;

const FFFEFF: [u8; 3] = [0xff, 0xfe, 0xff];

/// Version preference for the named-object header (DR-1245).
const NAMED_STRING_VERSION: u32 = 10000;

/// Preferred block tail length from version 10000.
const BLOCK_END: usize = 64;

/// Preferred block tail length below version 10000.
const BLOCK_END_BEFORE_NAMED_STRING: usize = 60;

/// The display-dimension classes.
const DISPLAY: &[&str] = &[
    "moDisplayDistanceDim_c",
    "moDisplayRadialDim_c",
    "moDisplayAngularDim_c",
    "moDisplayDiameterDim_c",
    "moDisplayRevolveDim_c",
    "moDisplayCircularPattCntDim_c",
    "moDisplayLinearPattCntDim_c",
    "moDisplayScalarDim_c",
    "moDisplayDim_c",
];

/// `UCS`: the unit-component classes.
pub(crate) const UCS: &[&str] = &[
    "moUnitComponent_c",
    "moContextChainComponent_c",
    "moContextUnitComponent_c",
];

/// `EXTRUDE`: classes whose block carries 37 fixed bytes instead of 35.
pub(crate) const EXTRUDE: &[&str] = &[
    "moSMBaseFlange_c",
    "moExtruThin_c",
    "moExtrusion_c",
    "moICE_c",
    "moRevolution_c",
    "moRevCut_c",
    "moHelix_c",
    "moSweepCut_c",
    "moCut_c",
];

/// `CONSTRAINTPLN`.
pub(crate) const CONSTRAINTPLN: &[&str] = &[
    "moConstraintCoincPlaneRefplaneData_c",
    "moConstraintMidPlaneRefplaneData_c",
    "moConstraintCoincLinePerpPlaneRefplaneData_c",
    "moConstraintCoincTwoLinesRefplaneData_c",
    "moConstraintCoincCurveRefplaneData_c",
    "moConstraintCoincLineParallelPlaneRefplaneData_c",
    "moConstraintCoincLineAtAnglePlaneRefplaneData_c",
    "moConstraintCoincTwoPointsPerpPlnRefplaneData_c",
    "moConstraintCoincLinePerpLineRefplaneData_c",
    "moConstraintPerpPlnTanOneCylinderRefplaneData_c",
    "moConstraintTanCylAtAnglePlaneRefplaneData_c",
    "moConstraintCoincLineTanOneCylinderRefplaneData_c",
    "moConstraintCoincPointPerpTwoPlnsRefplaneData_c",
];

/// `REFPLN`.
pub(crate) const REFPLN: &[&str] = &["moPerLinePtRefPlnData_c", "moFacePtRefPlnData_c"];

/// `PLNDATA` = the four plane-data classes + `CONSTRAINTPLN` + `REFPLN`.
pub(crate) const PLNDATA: &[&str] = &[
    "moDefaultRefPlnData_c",
    "moFaceRefPlnData_c",
    "moAbsoluteRefPlnData_c",
    "moFixedRefPlnData_c",
    "moConstraintCoincPlaneRefplaneData_c",
    "moConstraintMidPlaneRefplaneData_c",
    "moConstraintCoincLinePerpPlaneRefplaneData_c",
    "moConstraintCoincTwoLinesRefplaneData_c",
    "moConstraintCoincCurveRefplaneData_c",
    "moConstraintCoincLineParallelPlaneRefplaneData_c",
    "moConstraintCoincLineAtAnglePlaneRefplaneData_c",
    "moConstraintCoincTwoPointsPerpPlnRefplaneData_c",
    "moConstraintCoincLinePerpLineRefplaneData_c",
    "moConstraintPerpPlnTanOneCylinderRefplaneData_c",
    "moConstraintTanCylAtAnglePlaneRefplaneData_c",
    "moConstraintCoincLineTanOneCylinderRefplaneData_c",
    "moConstraintCoincPointPerpTwoPlnsRefplaneData_c",
    "moPerLinePtRefPlnData_c",
    "moFacePtRefPlnData_c",
];

/// Three i32 -12345.
pub(crate) const M12345: [u8; 12] = [
    0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff,
];

/// How far an axis tail's direction may lie from unit length.
const EPS_AXIS_TAIL_UNIT: f64 = 1e-9;

/// The shared rule state.
#[derive(Debug, Clone)]
pub(crate) struct CoreState {
    /// `FEATDIM`: a stack, `[False]` at the start.
    pub(crate) featdim: Vec<bool>,
    /// `OFFDIM`: a stack, `[False]` (0 here) at the start; 2 or 4 when set.
    pub(crate) offdim: Vec<u8>,
    /// `SKBOX[0]`.
    pub(crate) skbox: bool,
}

impl Default for CoreState {
    fn default() -> Self {
        Self {
            featdim: vec![false],
            offdim: vec![0],
            skbox: false,
        }
    }
}

/// `new`: swVersion >= 11000, or assumed when unknown.
pub(crate) fn new(r: &Reader<'_>) -> bool {
    r.ver.is_none_or(|v| v >= 11000)
}

/// Whether the file declares a `swVersion` below [`NAMED_STRING_VERSION`]. A
/// stream of no declared version reads as the later layout.
pub(crate) fn before_named_string(r: &Reader<'_>) -> bool {
    ver_or(r, u32::MAX) < NAMED_STRING_VERSION
}

/// `ver`.
pub(crate) fn ver(r: &Reader<'_>) -> Option<u32> {
    r.ver
}

/// `(ver() or default)`: a version of 0 or none reads as `default`.
pub(crate) fn ver_or(r: &Reader<'_>, default: u32) -> u32 {
    match r.ver {
        Some(v) if v != 0 => v,
        _ => default,
    }
}

/// `moNodeName_c`.
pub(crate) fn nodename(r: &mut Reader<'_>) -> Res<V> {
    Ok(V::Str(r.cstring()?))
}

/// `named`: the named-object header.
pub(crate) fn named(r: &mut Reader<'_>) -> Res<V> {
    let nm = r.ptr(Some(&["moNodeName_c"]))?;
    r.u32()?;
    let fam = r.u16()?;
    let _boolean = r.u8()?;
    let _schema = r.u8()?;
    let oid = r.u32()?;
    r.u32()?;
    let has_string = r.eq(r.p, &FFFEFF);
    if has_string == before_named_string(r) {
        r.layout_assumptions.push(format!(
            "named-object header: assume CString present={has_string} from the record bytes"
        ));
    }
    if has_string {
        r.cstring()?;
    }
    let name = match nm {
        Ptr::Obj { value, .. } => value,
        other => V::from(other),
    };
    if let (V::Str(text), Some(&(_, at))) = (&name, r.open.last()) {
        r.names.insert(at, text.clone());
    }
    Ok(V::map([
        ("name", name),
        ("fam", V::from(fam)),
        ("oid", V::from(oid)),
    ]))
}

/// `tailat`: the end of the block's +55 string when the block tail's
/// marks follow it.
pub(crate) fn tailat(r: &Reader<'_>, s: usize) -> Res<Option<usize>> {
    if !r.eq(s, &[0xff, 0xfe, 0xff]) {
        return Ok(None);
    }
    let n = usize::from(r.byte(s + 3)?);
    let e = s + 4 + 2 * n;
    Ok((r.eq(e, &[0x00, 0xff, 0xff, 0x00, 0x00]) && r.eq(e + 54, &[0x02, 0x00])).then_some(e))
}

fn fixed(c: &str) -> usize {
    if EXTRUDE.contains(&c) {
        37
    } else {
        35
    }
}

/// `backlink`: an end-tag folder's link starts at `q` at once: a
/// back-reference (to its opening folder) and eight zero bytes, with no
/// block-tail u32 or folder u32 0 before it (a part that declares `swVersion` 17000).
pub(crate) fn backlink(r: &Reader<'_>, q: usize) -> bool {
    q + 10 <= r.len() && r.pu16(q).is_ok_and(|w| 0 < w && w < 0x8000) && r.zeros(q + 2, 8)
}

/// The lengths of a zero run in front of a block's fixed bytes that the listed lengths do not cover.
const LONG_HEAD_ZEROS: std::ops::RangeInclusive<usize> = 17..=32;

/// The length of the zero run at the reader's position when it is one of [`LONG_HEAD_ZEROS`], the
/// block's fixed bytes follow it and the tail's string and marks follow them, and no other length in
/// the range does.
fn long_head_zeros(reader: &Reader<'_>, class: &str) -> Res<Option<usize>> {
    let mut found = None;
    let mut count = 0_usize;
    for zeros_ in LONG_HEAD_ZEROS {
        if reader.zeros(reader.p, zeros_)
            && tailat(reader, reader.p + zeros_ + fixed(class))?.is_some()
        {
            found = Some(zeros_);
            count += 1;
        }
    }
    Ok(if count == 1 { found } else { None })
}

fn profile_instance_head_zeros(
    reader: &Reader<'_>,
    class: &str,
    count: u16,
    kids: &[Ptr],
) -> Res<Option<usize>> {
    if class == "moProfileFeature_c"
        && count == 1
        && kids.len() == 1
        && kids[0].obj_class() == Some("moSketchBlockInst_c")
        && reader.zeros(reader.p, profile_instance::LEN)
        && tailat(reader, reader.p + profile_instance::LEN + fixed(class))?.is_some()
    {
        for zeros_ in LONG_HEAD_ZEROS {
            if reader.zeros(reader.p, zeros_)
                && tailat(reader, reader.p + zeros_ + fixed(class))?.is_some()
            {
                return Err(bad("ambiguous profile instance block prefix"));
            }
        }
        Ok(Some(profile_instance::LEN))
    } else {
        Ok(None)
    }
}

/// The counted inputs of a feature-object block.
pub(crate) fn block_inputs(reader: &mut Reader<'_>, class: &str) -> Res<(u16, Vec<Ptr>)> {
    reader.expect_zeros(4, &format!("{class} head zeros"))?;
    let _w4 = reader.u16()?;
    let count = reader.u16()?;
    let mut kids: Vec<Ptr> = Vec::new();
    for cursor in 0..count {
        if class == "moHem_c" && cursor != 0 {
            // The second child of a hem is the first of the hem's own fields, which `hem` frames.
            break;
        }
        if cursor != 0
            && reader.zeros(reader.p, 12)
            && tailat(reader, reader.p + 12 + fixed(class))?.is_some()
            && !objat(reader, reader.p)
        {
            break;
        }
        let kid = reader.ptr(None)?;
        let plane = kid.obj_class() == Some("moRefPlane_c");
        kids.push(kid);
        if plane && isclass(reader, reader.p, PLNDATA)? {
            reader.ptr(None)?;
        }
    }
    if let Some((_, at)) = reader
        .open
        .last()
        .filter(|(class, _)| matches!(class.as_ref(), "moRevolution_c" | "moRevCut_c"))
    {
        let mut profiles = kids
            .iter()
            .filter(|kid| kid.class() == Some("moProfileFeature_c"));
        if let (Some(kid), None) = (profiles.next(), profiles.next()) {
            let profile = match kid {
                Ptr::Ref { index, .. } => reader
                    .positions
                    .get(index)
                    .and_then(|at| reader.names.get(at))
                    .cloned(),
                Ptr::Obj { value, .. } => value.get("name").as_str().map(str::to_owned),
                Ptr::Null => None,
            };
            if let (Some(owner), Some(profile)) = (reader.names.get(at), profile) {
                reader.profile_inputs.push((owner.clone(), profile));
            }
        }
    }
    Ok((count, kids))
}

/// The feature-object block and its children.
pub(crate) fn block(reader: &mut Reader<'_>, class: &str, endtag: bool) -> Res<V> {
    let (count, mut kids) = block_inputs(reader, class)?;
    if class == "moHem_c" {
        // A hem's block has no head zeros, fixed bytes or tail of its own after its children.
        return Ok(V::from(kids));
    }
    while count != 0
        && isclass(
            reader,
            reader.p,
            &[
                "moFoldUpDownSketchXformData_c",
                "moFoldUpDownFeatXformData_c",
            ],
        )?
    {
        kids.push(reader.ptr(None)?);
    }
    if class == "moEdgeFlange_c" {
        // A sheet-metal flange's display object follows its counted children, then a block whose fields are open
        // (EV-23); the block is framed by the next named object, as the bend's first form is.
        while isclass(reader, reader.p, DISPLAY)? {
            kids.push(reader.ptr(None)?);
        }
        if kids
            .last()
            .and_then(Ptr::value)
            .is_some_and(|value| value.get("framed").truthy())
        {
            return Ok(V::from(kids));
        }
        let mut cursor = reader.p;
        let end = loop {
            if cursor >= reader.p + 400 || cursor + 8 >= reader.len() {
                return Err(bad("flange tail: no next object"));
            }
            if reader.eq(cursor, &[0xff, 0xfe, 0xff]) {
                let first_ = reader.pu16(cursor - 4)?;
                let cc = reader.pu16(cursor - 2)?;
                if first_ & 0x8000 != 0
                    && cc & 0x8000 != 0
                    && reader
                        .known
                        .get(&u32::from(cc & 0x7fff))
                        .is_some_and(|s| &**s == "moNodeName_c")
                {
                    break cursor - 4;
                }
            }
            cursor += 1;
        };
        reader.jump(end)?;
        return Ok(V::from(kids));
    }
    while count != 0
        && class == "moSketchBlockInst_c"
        && isclass(reader, reader.p, &["moDetailFolder_c"])?
    {
        kids.push(reader.ptr(None)?);
    }
    let mut word = reader.pu16(reader.p)?;
    if count != 0
        && reader.eq(reader.p, &[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])
        && tailat(reader, reader.p + 16 + fixed(class))?.is_some()
    {
        reader.skip(4);
        word = 0;
    }
    if count != 0 && word != 0 && word & 0x8000 == 0 {
        ftrlink(reader, &format!("{class} children"))?;
    }
    let mut found = None;
    for zeros_ in [12_usize, 14, 10, 16, 8, 2] {
        if reader.zeros(reader.p, zeros_)
            && tailat(reader, reader.p + zeros_ + fixed(class))?.is_some()
        {
            found = Some(zeros_);
            break;
        }
    }
    let zeros_ = match found {
        Some(zeros_) => zeros_,
        None => {
            if (reader.zeros(reader.p, 8)
                && (1..16).contains(&reader.pu32(reader.p + 8)?)
                && tailat(reader, reader.p + 12 + fixed(class))?.is_some())
                || (class == "moSketchBlockInst_c" && count != 0 && {
                    let mut found_ = None;
                    for q in reader.p..reader.p + 2000 {
                        if reader.zeros(q, 12) && tailat(reader, q + 47)?.is_some() {
                            found_ = Some(q);
                            break;
                        }
                    }
                    if let Some(found_) = found_ {
                        reader.p = found_;
                        true
                    } else {
                        false
                    }
                })
            {
                12
            } else if reader.eq(reader.p, &[0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0])
                && tailat(reader, reader.p + 12 + 35)?.is_some()
            {
                if EXTRUDE.contains(&class) {
                    10
                } else {
                    12
                }
            } else if let Some(short) = profile_instance_head_zeros(reader, class, count, &kids)? {
                short
            } else if let Some(long) = long_head_zeros(reader, class)? {
                long
            } else {
                return Err(bad(format!("{class} head zeros 2")));
            }
        }
    };
    reader.skip(zeros_);
    reader.skip(fixed(class));
    let Some(kind) = tailat(reader, reader.p)? else {
        return Err(bad(format!("{class}: block +55 string and tail")));
    };
    let preferred = if before_named_string(reader) {
        BLOCK_END_BEFORE_NAMED_STRING
    } else if new(reader) {
        BLOCK_END + 4
    } else {
        BLOCK_END
    };
    let mut selected = None;
    for length in [preferred, 60, 64, 68] {
        reader.p = kind + length;
        let supports = if class == "moDetailCabinet_c" {
            let snapshot = reader.snapshot();
            let valid = cabinettail(reader, V::None).is_ok();
            reader.restore(snapshot);
            valid
        } else {
            objat(reader, reader.p)
                || ownnext(reader, class)
                || (endtag && backlink(reader, reader.p))
        };
        if supports {
            selected = Some(length);
            break;
        }
    }
    if selected.is_none()
        && class == "moDetailFolder_c"
        && reader
            .pu16(kind + BLOCK_END + folder_item_tail::ONE)
            .is_ok_and(|word| word == folder_item_tail::ONE_VALUE)
        && objat(reader, kind + BLOCK_END + folder_item_tail::LEN)
    {
        selected = Some(BLOCK_END + folder_item_tail::LEN);
    }
    let length = selected.unwrap_or(preferred);
    if length != preferred || selected.is_none() {
        reader.layout_assumptions.push(format!(
            "{class}: assume feature block tail length {length}"
        ));
    }
    reader.p = kind + length;
    Ok(V::from(kids))
}

/// `OWNB`.
fn ownb(c: &str) -> Option<&'static [u8]> {
    match c {
        "moHistoryFolder_c" => Some(&[0, 0]),
        "moSelectionSetFolder_c" => Some(&[0, 0, 1, 0, 0, 0]),
        "moLiveSectionFolder_c" => Some(&[1, 0, 0, 0]),
        _ => None,
    }
}

/// `ownnext`.
pub(crate) fn ownnext(r: &Reader<'_>, c: &str) -> bool {
    ownb(c).is_some_and(|o| r.eq(r.p, o) && objat(r, r.p + o.len()))
}

/// `feature`: the named header and the block.
pub(crate) fn feature(r: &mut Reader<'_>, c: &str) -> Res<V> {
    let mut n = named(r)?;
    let et = n
        .get("name")
        .as_str()
        .is_some_and(|name| name.ends_with("___EndTag___"));
    let kids = block(r, c, et)?;
    n.set("kids", kids);
    if et && backlink(r, r.p) {
        return Ok(n);
    }
    if new(r) && c.ends_with("Folder_c") && !objat(r, r.p) && !ownnext(r, c) {
        if r.eq(r.p, &[1, 0, 0, 0]) && objat(r, r.p + 4) && c == "moFavoriteFolder_c" {
        } else if r.u32()? != 0 {
            return Err(bad(format!("{c}: folder u32 0")));
        }
    }
    Ok(n)
}

/// `___EndTag___` in UTF-16LE.
const ENDTAG: &[u8] = &[
    b'_', 0, b'_', 0, b'_', 0, b'E', 0, b'n', 0, b'd', 0, b'T', 0, b'a', 0, b'g', 0, b'_', 0, b'_',
    0, b'_', 0,
];

/// `endtag_next`.
pub(crate) fn endtag_next(r: &Reader<'_>) -> Res<bool> {
    let w = r.pu16(r.p)?;
    let c: String = if w == 0xffff {
        let n = usize::from(r.pu16(r.p + 4)?);
        r.slice(r.p + 6, n).iter().map(|&b| char::from(b)).collect()
    } else if w & 0x8000 != 0 {
        r.known
            .get(&u32::from(w & 0x7fff))
            .map_or_else(String::new, ToString::to_string)
    } else {
        return Ok(false);
    };
    let window = r.slice(r.p, 120);
    Ok(c.ends_with("FtrFolder_c") && window.windows(ENDTAG.len()).any(|x| x == ENDTAG))
}

/// `bodyhead`: the feature body head.
pub(crate) fn bodyhead(reader: &mut Reader<'_>, class: &str) -> Res<V> {
    reader.expect_zeros(6, &format!("{class} head"))?;
    let head_ = reader.u16()?;
    reader.expect_bytes(&[0, 0], "")?;
    let count_ = reader.u16()?;
    let inputs = if class == "moBaseBody_c" {
        let mut inputs = reader.object_list_storage(u32::from(count_))?;
        for input in &mut inputs {
            *input = V::from(reader.ptr(None)?);
        }
        Some(inputs)
    } else {
        for _ in 0..count_ {
            reader.ptr(None)?;
        }
        None
    };
    let flag = reader.u32()?;
    if flag != 0 && flag != 1 {
        return Err(bad(format!("{class} head f")));
    }
    if flag != 0 {
        let found = reader.u16()?;
        for _ in 0..found {
            reader.ptr(None)?;
        }
    }
    if head_ != 0 {
        reader.expect_bytes(&[0, 0], "")?;
    }
    let mask = reader.u32()?;
    let mut big_m = reader.u32_list_storage(mask)?;
    for value in &mut big_m {
        *value = V::from(reader.u32()?);
    }
    let kind = reader.u32()?;
    let groups = reader.u32()?;
    if !matches!(kind, 0 | 2 | 3) || !matches!(groups, 0 | 1) {
        return Err(bad(format!("{class} head t={kind} g={groups}")));
    }
    if groups != 0 {
        let found = reader.u16()?;
        let mut bodies = Vec::new();
        for i in 0..found {
            if i != 0 {
                let ns = reader.pu32(reader.p)?;
                let ns = usize::try_from(ns)
                    .map_err(|_| bad("body selector count exceeds address space"))?;
                let len = 4 + 4 * ns + 12;
                if 0 < ns
                    && ns <= 16
                    && reader.zeros(reader.p + len - 8, 8)
                    && objat(reader, reader.p + len)
                {
                    reader.skip(len);
                }
            }
            bodies.push(reader.ptr(None)?);
        }
        let mut head = V::map([
            ("h", V::from(head_)),
            ("n", V::from(count_)),
            ("f", V::from(flag)),
            ("m", V::from(mask)),
            ("t", V::from(kind)),
            ("g", V::from(groups)),
            ("bodies", V::from(bodies)),
        ]);
        if let Some(inputs) = inputs {
            head.set("N", V::from(inputs));
            head.set("M", V::from(big_m));
        }
        return Ok(head);
    }
    let entry = reader.u32()?;
    let x_value = reader.u16()?;
    let mut padding = V::None;
    if x_value == 0 {
        reader.expect_bytes(&[1, 0], "")?;
        let count = if reader.compact_base_body && class == "moBaseBody_c" {
            use crate::layout::feature_body_head_compact_end as end;
            end::LAST_ONE - end::DATA
        } else if !reader.eq(reader.p + 18, &[1, 0, 0, 0])
            && reader.zeros(reader.p, 14)
            && reader.eq(reader.p + 14, &[1, 0, 0, 0])
        {
            14
        } else {
            18
        };
        if class == "moBaseBody_c" {
            padding = V::Bytes(reader.read_bytes(count)?);
        } else {
            reader.skip(count);
        }
        reader.expect_bytes(&[1, 0, 0, 0], "")?;
    }
    let mut head = V::map([
        ("h", V::from(head_)),
        ("n", V::from(count_)),
        ("f", V::from(flag)),
        ("m", V::from(mask)),
        ("t", V::from(kind)),
        ("g", V::from(groups)),
        ("e", V::from(entry)),
        ("x", V::from(x_value)),
        ("M", V::List(big_m)),
    ]);
    if let Some(inputs) = inputs {
        head.set("N", V::from(inputs));
        head.set("XData", padding);
    }
    Ok(head)
}

/// `isver`: a u32 that looks like a `SolidWorks` version.
pub(crate) fn isver(r: &Reader<'_>, p: usize) -> bool {
    if p + 4 > r.len() {
        return false;
    }
    r.pu32(p)
        .is_ok_and(|x| (9000..=40000).contains(&x) && x % 100 == 0)
}

/// The lowest version a handle block's version u32 holds.
const HANDLE_BLOCK_VERSION_MIN: u32 = 4400;

/// `is_handle_block_version`: the version u32 of a handle block, which a file
/// of any `swVersion` writes as the version of the data it holds, from
/// [`HANDLE_BLOCK_VERSION_MIN`] up.
pub(crate) fn is_handle_block_version(r: &Reader<'_>, p: usize) -> bool {
    if p + 4 > r.len() {
        return false;
    }
    r.pu32(p)
        .is_ok_and(|x| (HANDLE_BLOCK_VERSION_MIN..=40000).contains(&x) && x % 100 == 0)
}

/// The end of a `moContourChooser_c` list: two zero bytes, or none when an
/// object follows at once (parts of `swVersion` 10000; EV-49).
pub(crate) fn chooser_end(r: &mut Reader<'_>, what: &str) -> Res<()> {
    if r.zeros(r.p, 2) || !objat(r, r.p) {
        r.expect_zeros(2, what)?;
    }
    Ok(())
}

/// `objat`: an object (a declaration or a known class's tag) at `q`.
pub(crate) fn objat(r: &Reader<'_>, q: usize) -> bool {
    if q + 2 > r.len() {
        return false;
    }
    let Ok(w) = r.pu16(q) else {
        return false;
    };
    (w == 0xffff && r.eq(q + 2, &[1, 0]))
        || (w & 0x8000 != 0 && w != 0xffff && r.known.contains_key(&u32::from(w & 0x7fff)))
}

/// `axistail`.
pub(crate) fn axistail(r: &mut Reader<'_>) -> Res<V> {
    if (r.p >= tail_prefix::LEN
        && r.pu32(r.p - tail_prefix::LEN + tail_prefix::VERSION)
            .is_ok_and(|version| version == tail_prefix::VERSION_VALUE)
        && r.eq(
            r.p - tail_prefix::LEN + tail_prefix::ZEROS,
            &tail_prefix::ZEROS_VALUE,
        )
        && unit_direction_at(r, r.p + record_tail::DIRECTION)
        && r.eq(r.p + record_tail::ZERO, &record_tail::ZERO_VALUE))
        || framed_axis_tail(r)
    {
        let mut ax = Vec::new();
        for _ in 0..7 {
            ax.push(V::from(r.f64()?));
        }
        r.expect_bytes(&record_tail::ZERO_VALUE, "axis u8 0")?;
        return Ok(V::List(ax));
    }
    if r.p >= 8 && r.ffs(r.p - 8, 4) && r.zeros(r.p - 4, 8) && !r.zeros(r.p + 4, 8) {
        r.skip(4);
        let mut ax = Vec::new();
        for _ in 0..7 {
            ax.push(V::from(r.f64()?));
        }
        r.expect_bytes(&[0], "axis u8 0")?;
        return Ok(V::List(ax));
    }
    let mut z = 0;
    while r.byte(r.p + z)? == 0 {
        z += 1;
    }
    r.skip(z);
    r.expect_bytes(&[1, 0, 0, 0, 0, 0, 0, 0], "axis 1 0")?;
    r.u32()?;
    r.expect_zeros(12, "axis 12 zero")?;
    let mut m = M12345.to_vec();
    m.extend_from_slice(&[0; 4]);
    r.expect_bytes(&m, "axis -12345")?;
    r.u32()?;
    if r.ffs(r.p + 12, 4) {
        let mut x = vec![0; 12];
        x.extend_from_slice(&[0xff; 4]);
        x.extend_from_slice(&[0; 8]);
        r.expect_bytes(&x, "axis -1")?;
    } else {
        r.expect_zeros(20, "axis 20 zero")?;
    }
    let mut ax = Vec::new();
    for _ in 0..7 {
        ax.push(V::from(r.f64()?));
    }
    r.expect_bytes(&[0], "axis u8 0")?;
    Ok(V::List(ax))
}

fn framed_axis_tail(r: &Reader<'_>) -> bool {
    let zeros = tail_prefix::ZEROS_VALUE.len();
    r.p.checked_sub(zeros).is_some_and(|at| r.zeros(at, zeros))
        && r.pf64(r.p + record_tail::SCALAR)
            .is_ok_and(|value| value.is_finite() && value > 0.0)
        && (0..3).all(|index| {
            r.pf64(r.p + record_tail::POINT + 8 * index)
                .is_ok_and(f64::is_finite)
        })
        && unit_direction_at(r, r.p + record_tail::DIRECTION)
        && r.eq(r.p + record_tail::ZERO, &record_tail::ZERO_VALUE)
        && (objat(r, r.p + record_tail::LEN)
            || (r
                .open
                .last()
                .is_some_and(|(class, _)| &**class == "moCirPattern_c")
                && r.byte(r.p + record_tail::LEN).is_ok_and(|flag| flag <= 1)
                && isclass(r, r.p + record_tail::LEN + 1, DISPLAY).unwrap_or(false)))
}

/// Whether the three f64 at `at` are a unit direction.
fn unit_direction_at(r: &Reader<'_>, at: usize) -> bool {
    let mut square = 0.0;
    for index in 0..3 {
        let Ok(value) = r.pf64(at + 8 * index) else {
            return false;
        };
        square += value * value;
    }
    (square - 1.0).abs() <= EPS_AXIS_TAIL_UNIT
}

/// `refblock`: a reference's handle block.
pub(crate) fn refblock(r: &mut Reader<'_>) -> Res<()> {
    if r.eq(r.p, &[0, 0, 1, 0]) && isclass(r, r.p + 4, &["moContextChainComponent_c"])? {
        r.skip(4);
        r.ptr(None)?;
        if r.zeros(r.p, 12) && !r.ffs(r.p + 12, 4) {
            r.skip(12);
        } else {
            let mut x = vec![0; 12];
            x.extend_from_slice(&[0xff; 4]);
            r.expect_bytes(&x, "ref block context -1")?;
        }
        return Ok(());
    }
    let mut z = 0;
    while r.byte(r.p + z)? == 0 {
        z += 1;
    }
    if r.eq(r.p + z, &[1, 0, 0, 0]) && r.eq(r.p + z + 24, &M12345) {
        r.skip(z + 8);
        r.u32()?;
        r.expect_zeros(12, "ref block 12 zero")?;
    } else if r.zeros(r.p, 10) && r.zeros(r.p + 14, 12) && r.eq(r.p + 26, &M12345) {
        r.skip(10);
        r.u32()?;
        r.skip(12);
    } else {
        r.expect_zeros(10, "ref block 10 zero")?;
        r.u32()?;
        r.expect_bytes(
            &[0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0],
            "ref block 0 -1 0",
        )?;
    }
    let mut m = M12345.to_vec();
    m.extend_from_slice(&[0; 4]);
    r.expect_bytes(&m, "ref block -12345")?;
    r.u32()?;
    if r.ffs(r.p + 12, 4) {
        let mut x = vec![0; 12];
        x.extend_from_slice(&[0xff; 4]);
        r.expect_bytes(&x, "ref block -1")?;
    } else {
        // The twelve bytes are zero when no i32 -1 stands before them.
        r.expect_zeros(12, "ref block 12 zero (no -1)")?;
    }
    Ok(())
}

/// `refgeo`.
pub(crate) fn refgeo(r: &mut Reader<'_>, kind: &str) -> Res<()> {
    refblock(r)?;
    if kind == "moCylinderRef_w" {
        for _ in 0..11 {
            r.f64()?;
        }
        r.expect_bytes(&[0, 0], "cylinder u16 0")?;
    } else if kind == "moSurfaceRef_w" {
        for _ in 0..4 {
            r.f64()?;
        }
        r.u32()?;
        for _ in 0..9 {
            r.f64()?;
        }
    } else {
        return Err(bad(format!("thread reference {kind}")));
    }
    Ok(())
}

/// `is76`.
pub(crate) fn is76(r: &Reader<'_>, q: usize) -> bool {
    let t = r.slice(q, 76);
    t.len() == 76
        && t[0] == 0
        && t[4..8] == [0x00, 0x01, 0x00, 0x00]
        && (t[64..68] == [1, 0, 0, 0] || t[64..68] == [0, 0, 0, 0])
        && t[68..76] == [0; 8]
}

/// `isclass`: the object at `q` is of one of `names`.
pub(crate) fn isclass(reader: &Reader<'_>, at: usize, names: &[&str]) -> Res<bool> {
    let word = reader.pu16(at)?;
    if word == 0xffff {
        let count = usize::from(reader.pu16(at + 4)?);
        let class: String = reader
            .slice(at + 6, count)
            .iter()
            .map(|&b| char::from(b))
            .collect();
        return Ok(names.contains(&class.as_str()));
    }
    Ok(word & 0x8000 != 0
        && reader
            .known
            .get(&u32::from(word & 0x7fff))
            .is_some_and(|class| names.contains(&&**class)))
}

/// `ftrlink`.
pub(crate) fn ftrlink(r: &mut Reader<'_>, c: &str) -> Res<V> {
    r.ptr(None)?;
    r.expect_zeros(8, &format!("{c} 8 zero"))?;
    let mut run = Vec::new();
    loop {
        let v = r.pu32(r.p)?;
        if v <= 2 && run.len() < 16 {
            run.push(V::from(v));
            r.skip(4);
        } else {
            break;
        }
    }
    r.ptr(None)?;
    Ok(V::List(run))
}

/// `units`.
pub(crate) fn units(r: &mut Reader<'_>) -> Res<()> {
    r.u16()?;
    loop {
        r.obj(Some(&[
            "moPerBodyChooserData_c",
            "moPerBodyChooserDataWithFileName_c",
        ]))?;
        let bb = r.obj(Some(&["moBBoxCenterData_c"]))?;
        if !bb.value().is_some_and(|v| v.get("more").truthy()) {
            break;
        }
    }
    Ok(())
}

/// `GEO_END.search(r.b, start, end)`: the match's start and end.
fn geo_end(r: &Reader<'_>, start: usize, end: usize) -> Option<(usize, usize)> {
    let end = end.min(r.len());
    let head = [0, 0, 0, 0, 0, 0, 0xf0, 0x3f];
    let tail = |at: usize| {
        let Some(&kind) = r.b.get(at) else {
            return false;
        };
        at + 12 <= end
            && matches!(kind, 2..=4)
            && r.b[at + 1..at + 12] == [0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]
    };
    for s in start..end {
        if s + 8 > end || r.b[s..s + 8] != head {
            continue;
        }
        // `(?:\x00|\x00\x00\x00)`: one zero byte first, then three.
        if s + 9 <= end && r.b[s + 8] == 0 && tail(s + 9) {
            return Some((s, s + 9 + 12));
        }
        if s + 11 <= end && r.b[s + 8..s + 11] == [0, 0, 0] && tail(s + 11) {
            return Some((s, s + 11 + 12));
        }
    }
    None
}

/// `geo_frame`.
pub(crate) fn geo_frame(r: &mut Reader<'_>, limit: usize) -> Res<()> {
    let Some((m_start, m_end)) = geo_end(r, r.p, r.p + limit) else {
        return Err(bad("face geometry: no trailer"));
    };
    if r.find(&[0xff, 0xff, 0x01, 0x00], r.p, m_start).is_some() {
        return Err(bad("face geometry: object inside the run"));
    }
    r.p = m_end;
    r.u32()?;
    if isclass(r, r.p + 2, &["moContourChooser_c"])? {
        r.u16()?;
        r.ptr(None)?;
        let k = r.u16()?;
        for _ in 0..k {
            r.ptr(None)?;
        }
        chooser_end(r, "geometry chooser zero")?;
        return Ok(());
    }
    let w = r.pu16(r.p + 2)?;
    if r.pu16(r.p)? != 0 && (w == 0xffff || w & 0x8000 != 0) {
        for _ in 0..2 {
            let k = r.u16()?;
            for _ in 0..k {
                r.ptr(None)?;
            }
        }
        r.expect_bytes(&[0, 0], "geometry trailer 2 zero")?;
    } else {
        r.u32()?;
        let w = r.pu16(r.p + 2)?;
        if r.pu16(r.p)? != 0 && (w == 0xffff || w & 0x8000 != 0) {
            for _ in 0..2 {
                let k = r.u16()?;
                for _ in 0..k {
                    r.ptr(None)?;
                }
            }
            // Parts of `swVersion` 10000 end the lists at the next object (EV-54).
            if !objat(r, r.p) {
                r.expect_bytes(&[0, 0, 0, 0], "geometry trailer 4 zero")?;
            }
        } else {
            let zz = [8_usize, 4]
                .into_iter()
                .find(|&z| r.zeros(r.p, z) && (r.p + z == r.len() || objat(r, r.p + z)));
            if let Some(zz) = zz {
                r.skip(zz);
            } else {
                r.expect_zeros(6, "geometry trailer 6 zero")?;
            }
        }
    }
    Ok(())
}

/// `BOX`: f64 -1, 1, 1, -1.
const BOX: [u8; 32] = {
    let mut out = [0; 32];
    let values = [
        (-1.0_f64).to_le_bytes(),
        1.0_f64.to_le_bytes(),
        1.0_f64.to_le_bytes(),
        (-1.0_f64).to_le_bytes(),
    ];
    let mut i = 0;
    while i < 4 {
        let mut j = 0;
        while j < 8 {
            out[i * 8 + j] = values[i][j];
            j += 1;
        }
        i += 1;
    }
    out
};

/// `oldgeo`: reads the older face-plane form, or nothing and `false`.
pub(crate) fn oldgeo(reader: &mut Reader<'_>) -> Res<bool> {
    let at = reader.p + 12;
    let Some(stop) = reader.find(&M12345[..8], at, at + 40) else {
        return Ok(false);
    };
    let Some(found) = reader.find(&BOX, stop, stop + 100) else {
        return Ok(false);
    };
    let start = stop + 8;
    let between = if found > start {
        reader.slice(start, found - start)
    } else {
        &[]
    };
    let zeros = between
        .iter()
        .fold(0_usize, |count, &byte| count + usize::from(byte == 0));
    if between.len() >= 12 && zeros < between.len() - 12 {
        return Ok(false);
    }
    let mut pos = found + 32 + 48;
    let fl = reader.byte(pos)?;
    if fl > 1 {
        return Ok(false);
    }
    pos += 1 + 8 * if fl != 0 { 12 } else { 3 };
    if reader.pf64(pos)? != 1.0 {
        return Ok(false);
    }
    pos += 8;
    let mut zeros_ = 0;
    while reader.byte(pos + zeros_)? == 0 && zeros_ < 64 {
        zeros_ += 1;
    }
    if !objat(reader, pos + zeros_) && !reader.eq(pos + zeros_, &[0, 0]) {
        return Ok(false);
    }
    reader.p = pos + zeros_;
    Ok(true)
}

/// `GEO_END.search(r.b, start, end) is not None` (the search core's
/// `geo_frame` makes).
fn geo_end_found(r: &Reader<'_>, start: usize, end: usize) -> bool {
    let end = end.min(r.len());
    let b = r.b;
    let head = [0, 0, 0, 0, 0, 0, 0xf0, 0x3f];
    let tail = |at: usize| {
        let Some(&kind) = b.get(at) else {
            return false;
        };
        at + 12 <= end
            && matches!(kind, 2..=4)
            && b[at + 1..at + 12] == [0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]
    };
    (start..end).any(|s| {
        s + 8 <= end
            && b[s..s + 8] == head
            && ((s + 9 <= end && b[s + 8] == 0 && tail(s + 9))
                || (s + 11 <= end && b[s + 8..s + 11] == [0, 0, 0] && tail(s + 11)))
    })
}

/// `x[1]` of a pointer tuple: an object's class, a reference's index; a null
/// pointer has none.
fn item1(r: &Reader<'_>, p: &Ptr) -> Res<V> {
    match p {
        Ptr::Obj { class, .. } => Ok(V::from(&**class)),
        Ptr::Ref { index, .. } => Ok(V::from(*index)),
        Ptr::Null => Err(Stop::End(r.p)),
    }
}

/// `nonefolder`.
pub(crate) fn nonefolder(r: &mut Reader<'_>, c: &str) -> Res<V> {
    let mut n = feature(r, c)?;
    if n.get("name")
        .as_str()
        .is_some_and(|name| name.ends_with("___EndTag___"))
    {
        // An end-tag folder's link is one pointer, back to its opening folder.
        let open = r.ptr(None)?;
        n.set("open", V::from(open));
        return Ok(n);
    }
    let mut z0 = 0;
    while c == "moDetailFolder_c" && z0 < 64 && r.p + z0 < r.len() && r.byte(r.p + z0)? == 0 {
        z0 += 1;
    }
    if c == "moDetailFolder_c" && z0 >= 24 && r.byte(r.p + z0)? == 1 && !objat(r, r.p) {
        r.skip(z0);
        let fl = r.u8()?;
        for _ in 0..if fl != 0 { 12 } else { 3 } {
            r.f64()?;
        }
        if r.f64()? != 1.0 {
            return Err(bad("detail folder view scale"));
        }
        let mut z = 0;
        while r.p + z < r.len() && r.byte(r.p + z)? == 0 && z < 200 {
            z += 1;
        }
        if !objat(r, r.p + z) {
            return Err(bad("detail folder view end"));
        }
        r.skip(z);
    }
    if endtag_next(r)? {
        ftrlink(r, c)?;
    }
    Ok(n)
}

/// The zero bytes a body folder writes after its block, in a file whose
/// `swVersion` is [`NAMED_STRING_VERSION`] or above.
const FOLDER_ZEROS: usize = 12;

/// The zero bytes a body folder writes after its block, in a file whose
/// `swVersion` is below [`NAMED_STRING_VERSION`].
const FOLDER_ZEROS_BEFORE_NAMED_STRING: usize = 10;

/// The zero bytes a body folder writes after its block.
fn folder_zeros(r: &Reader<'_>) -> usize {
    if before_named_string(r) {
        FOLDER_ZEROS_BEFORE_NAMED_STRING
    } else {
        FOLDER_ZEROS
    }
}

/// The folder's zero block: zero bytes, or, in a file whose `swVersion` is below
/// [`NAMED_STRING_VERSION`], a u16 flag `1` and zero bytes.
fn folder_zero_block(r: &mut Reader<'_>) -> Res<()> {
    let zeros = folder_zeros(r);
    if !r.zeros(r.p, zeros)
        && before_named_string(r)
        && r.pu16(r.p)? == FOLDER_FLAG
        && r.zeros(r.p + 2, zeros - 2)
    {
        r.skip(zeros);
        return Ok(());
    }
    r.expect_zeros(zeros, "folder zero bytes")
}

/// The flag a body folder writes in the first u16 of its zero block, in a file whose `swVersion` is
/// below [`NAMED_STRING_VERSION`].
const FOLDER_FLAG: u16 = 1;

/// `moSurfaceBodyFolder_c`, `moFeatSurfaceBodyFolder_c`,
/// `moFeatSolidBodyFolder_c`.
pub(crate) fn zero12(r: &mut Reader<'_>, _c: Option<&str>) -> Res<V> {
    let n = feature(r, "moSurfaceBodyFolder_c")?;
    folder_zero_block(r)?;
    Ok(n)
}

/// `moWeldmentFeature_c`: the feature, then u32 `0` and u32 `1`, and the next object
/// or the stream end.
pub(crate) fn weldment(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moWeldmentFeature_c")?;
    let at = r.p;
    let end = at + weldment_own::LEN;
    if !(r.eq(
        at + weldment_own::ZERO,
        &weldment_own::ZERO_VALUE.to_le_bytes(),
    ) && r.eq(
        at + weldment_own::ONE,
        &weldment_own::ONE_VALUE.to_le_bytes(),
    ) && (end == r.len() || objat(r, end)))
    {
        return Err(bad("weldment feature: u32 0, u32 1 and the next object"));
    }
    r.p = end;
    Ok(n)
}

/// `moSolidBodyFolder_c`.
pub(crate) fn solidfolder(r: &mut Reader<'_>) -> Res<V> {
    let mut n = feature(r, "moSolidBodyFolder_c")?;
    if let Some(word) = cut_list_sort_head(r) {
        r.skip(sort_head::LEN);
        r.ptr(None)?;
        n.set("sort_word", V::from(word));
        return Ok(n);
    }
    folder_zero_block(r)?;
    let w = r.pu16(r.p)?;
    if w != 0 && w & 0x8000 == 0 {
        r.u16()?;
    }
    Ok(n)
}

/// The word of the cut-list sort head at the reader's position, when the head and its
/// `moCutListSortOptions_c` stand there.
fn cut_list_sort_head(r: &Reader<'_>) -> Option<u32> {
    let word = r
        .pu32(r.p + sort_head::WORD)
        .ok()
        .filter(|word| *word <= 1)?;
    let sort = r.p + sort_head::LEN;
    (r.eq(r.p + sort_head::ZEROS, &sort_head::ZEROS_VALUE)
        && matches!(isclass(r, sort, &["moCutListSortOptions_c"]), Ok(true)))
    .then_some(word)
}

/// `moInkMarkupFolder_c`.
pub(crate) fn inkfolder(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moInkMarkupFolder_c")?;
    let w = r.pu16(r.p)?;
    if w != 0 && w & 0x8000 == 0 {
        r.u16()?;
    }
    Ok(n)
}

/// `moMaterialFolder_c`: the folder, a Unicode `CString` and a u32, or
/// nothing when the next object starts at once.
pub(crate) fn matfolder(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moMaterialFolder_c")?;
    if objat(r, r.p) {
        return Ok(n);
    }
    r.cstring()?;
    r.u32()?;
    Ok(n)
}

/// `moDetailCabinet_c`.
pub(crate) fn detailcabinet(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moDetailCabinet_c")?;
    let q = r.p;
    let snapshot = r.snapshot();
    match cabinettail(r, n.clone()) {
        Err(Stop::Bad(message)) => {
            if !new(r) {
                return Err(Stop::Bad(message));
            }
            // The block's tail without its u32 (a part that declares
            // `swVersion` 17000): the cabinet's own fields start 4 bytes
            // earlier, and the rest of the stream follows the layout before
            // 11000.
            r.restore(snapshot);
            r.p = q
                .checked_sub(4)
                .ok_or_else(|| bad("detail cabinet tail before the block"))?;
            let v = cabinettail(r, n)?;
            r.ver = Some(10000);
            Ok(v)
        }
        other => other,
    }
}

/// `cabinettail`: the detail cabinet's own fields after its block.
fn cabinettail(r: &mut Reader<'_>, n: V) -> Res<V> {
    let k = r.u16()?;
    let option = match k {
        0 => None,
        1 => Some(r.u16()?),
        _ => return Err(bad("detail cabinet u16")),
    };
    let values = [r.f64()?, r.f64()?];
    let first = if ver_or(r, 99999) < 12000 { 6 } else { 10 };
    for z in [first, 2] {
        if r.zeros(r.p, z) && (z != 2 || objat(r, r.p + 2)) {
            r.skip(z);
            return Ok(n);
        }
    }
    if r.eq(r.p + cabinet_link::ZEROS, &cabinet_link::ZEROS_VALUE)
        && r.pu16(r.p + cabinet_link::WORD)
            .is_ok_and(|word| word != 0 && word & 0x8000 == 0)
        && objat(r, r.p + cabinet_link::LEN)
    {
        if ver_or(r, 10000) >= NAMED_STRING_VERSION {
            r.cabinet_tails.push(super::super::reader::CabinetTail {
                name: n.get("name").as_str().map(str::to_owned),
                selector: k,
                option,
                values,
                word: r.pu16(r.p + cabinet_link::WORD)?,
            });
        }
        r.skip(cabinet_link::LEN);
        return Ok(n);
    }
    if r.pu16(r.p)
        .is_ok_and(|word| word != 0 && word & 0x8000 == 0)
        && objat(r, r.p + 2)
    {
        let word = r.u16()?;
        r.cabinet_tails.push(super::super::reader::CabinetTail {
            name: n.get("name").as_str().map(str::to_owned),
            selector: k,
            option,
            values,
            word,
        });
        r.layout_assumptions
            .push("detail cabinet: assume link word directly after two f64".into());
        return Ok(n);
    }
    Err(bad("detail cabinet zero bytes"))
}

/// `moRefPlane_c`, `moRefAxis_c` (both called with `c` = `moRefPlane_c`).
pub(crate) fn refplane(r: &mut Reader<'_>, c: &str) -> Res<V> {
    let n = feature(r, c)?;
    bodyhead(r, c)?;
    r.expect_zeros(6, "")?;
    r.u32()?;
    r.expect_zeros(44, "")?;
    r.f64()?;
    r.f64()?;
    r.f64()?;
    r.u32()?;
    let z = if matches!(ver(r), Some(v) if v < 13000) {
        6
    } else {
        10
    };
    r.expect_zeros(z, "")?;
    Ok(n)
}

/// The tail of a plane by references whose last reference is a `moCompReferenceCurve_c`: four zero bytes, u32 `1` and
/// six zero bytes, before the next object.
const BYREF_CURVE_TAIL: [u8; 14] = [0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];

/// The plane-data classes (`PLNDATA`).
pub(crate) fn refplndata(r: &mut Reader<'_>) -> Res<V> {
    let mut pt = Vec::new();
    for _ in 0..6 {
        pt.push(V::from(r.f64()?));
    }
    let fl = r.u8()?;
    if fl > 1 {
        return Err(bad("refplndata flag"));
    }
    let m = if fl != 0 {
        let mut m = Vec::new();
        for _ in 0..9 {
            m.push(V::from(r.f64()?));
        }
        V::List(m)
    } else {
        V::None
    };
    for _ in 0..4 {
        r.f64()?;
    }
    r.u8()?;
    let mut bx = Vec::new();
    for _ in 0..4 {
        bx.push(V::from(r.f64()?));
    }
    r.skip(6);
    r.u32()?;
    r.u32()?;
    r.u8()?;
    let last = r.last_class();
    let last = last.as_deref();
    let face = last == Some("moFaceRefPlnData_c");
    let absolute = matches!(last, Some("moAbsoluteRefPlnData_c" | "moFixedRefPlnData_c"));
    let constraint = last.is_some_and(|c| CONSTRAINTPLN.contains(&c));
    let byref = last.is_some_and(|c| REFPLN.contains(&c));
    if !(face || absolute || constraint || byref) {
        for _ in 0..3 {
            r.f64()?;
        }
    }
    let kind = r.u32()?;
    let accepted = kind == 1 || (face && kind == 5) || constraint || (byref && kind < 16);
    if !accepted {
        return Err(bad("refplndata u32 1"));
    }
    r.skip(if ver_or(r, 99999) < 12000 { 6 } else { 12 });
    if constraint {
        let refs = r.ptr(Some(&["moConstraintRefplaneInterfaceData_c"]))?;
        return Ok(V::map([
            ("pt", V::List(pt)),
            ("M", m),
            ("box", V::List(bx)),
            ("kind", V::from(kind)),
            ("refs", V::from(refs)),
        ]));
    }
    if byref {
        r.st.sk.set_byref(true);
        let refs = byref_refs(r);
        r.st.sk.set_byref(false);
        let refs = refs?;
        let done = V::map([
            ("pt", V::List(pt)),
            ("M", m),
            ("box", V::List(bx)),
            (
                "refs",
                V::from(u32::try_from(refs).map_err(|_| bad("reference count exceeds u32"))?),
            ),
        ]);
        if r.eq(r.p, &[0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0]) && objat(r, r.p + 12) {
            r.skip(12);
            return Ok(done);
        }
        if r.eq(r.p, &BYREF_CURVE_TAIL) && objat(r, r.p + BYREF_CURVE_TAIL.len()) {
            r.skip(BYREF_CURVE_TAIL.len());
            return Ok(done);
        }
        if !(r.zeros(r.p, 4) && objat(r, r.p + 75)) {
            return Err(bad("plane by references: tail"));
        }
        r.skip(4);
        for _ in 0..7 {
            r.f64()?;
        }
        r.skip(15);
        return Ok(done);
    }
    let reference = if face { V::from(r.ptr(None)?) } else { V::None };
    let mut zz = 0;
    while zz < 8 && r.byte(r.p + zz)? == 0 {
        zz += 1;
    }
    if face && r.eq(r.p, &[0, 0, 1, 0]) && isclass(r, r.p + 4, &["moContextChainComponent_c"])? {
        r.skip(4);
        r.ptr(Some(&["moContextChainComponent_c"]))?;
        geo_frame(r, 700)?;
    } else if face
        && r.eq(r.p + zz, &[1, 0, 0, 0])
        && (zz >= 2 || r.slice(r.p, 48).windows(8).any(|x| x == &M12345[..8]))
    {
        if geo_end_found(r, r.p, r.p + 700) {
            geo_frame(r, 700)?;
        } else {
            oldgeo(r)?;
        }
    }
    Ok(V::map([
        ("pt", V::List(pt)),
        ("M", m),
        ("box", V::List(bx)),
        ("ref", reference),
    ]))
}

/// The i32 `-1` that the tail of a handle block after a vertex reference can start with.
const END_HANDLE_MINUS_ONE: [u8; 4] = [0xff; 4];

/// The length of the handle block that stands at `at` between a vertex reference of a plane by references and the
/// object of the next reference: the block, its optional i32 `-1`, its zero bytes and its f64. `None` when no such
/// block stands there or no object follows it.
fn end_point_handle_len(r: &Reader<'_>, at: usize) -> Res<Option<usize>> {
    let tail = at + end_handle::LEN;
    if tail + end_handle_tail::LEN > r.len() {
        return Ok(None);
    }
    let first_gap = end_handle::IDENTIFIER + 4;
    let last_gap = end_handle::VERSION + 4;
    let shaped = r.zeros(at, 2)
        && r.pu32(at + end_handle::FIRST_ONE)? == 1
        && r.pu32(at + end_handle::SECOND_ZERO)? == 0
        && r.zeros(at + first_gap, end_handle::FIRST_SENTINEL - first_gap)
        && r.eq(at + end_handle::FIRST_SENTINEL, &M12345)
        && r.pu32(at + end_handle::THIRD_ZERO)? == 0
        && is_handle_block_version(r, at + end_handle::VERSION)
        && r.zeros(at + last_gap, end_handle::LEN - last_gap);
    if !shaped {
        return Ok(None);
    }
    let zeros_at = if r.eq(tail, &END_HANDLE_MINUS_ONE) {
        tail + END_HANDLE_MINUS_ONE.len()
    } else {
        tail
    };
    let end = zeros_at + end_handle_tail::LEN;
    Ok(
        (end <= r.len() && r.zeros(zeros_at, end_handle_tail::VALUE) && objat(r, end))
            .then_some(end - at),
    )
}

/// The references of a plane by references (inside `BYREF`).
fn byref_refs(r: &mut Reader<'_>) -> Res<usize> {
    let mut refs = 1;
    r.ptr(None)?;
    loop {
        if r.zeros(r.p, 4) && r.zeros(r.p + 28, 4) && objat(r, r.p + 32) {
            r.skip(4);
            for _ in 0..3 {
                r.f64()?;
            }
            r.skip(4);
        }
        if let Some(len) = end_point_handle_len(r, r.p)? {
            r.skip(len);
        }
        if !objat(r, r.p) {
            break;
        }
        r.ptr(None)?;
        refs += 1;
    }
    Ok(refs)
}

/// `moUnitComponent_c`.
pub(crate) fn unitcomponent(r: &mut Reader<'_>) -> Res<V> {
    if r.u16()? != 2 {
        return Err(bad("unit component u16 2"));
    }
    let flags = r.u16()?;
    r.skip(39);
    if ver_or(r, 99999) < 11000 {
        // Before 11000: no 16 ff bytes .
        return Ok(V::from(flags));
    }
    r.expect_bytes(&[0xff; 16], "unit component ff")?;
    let v = ver_or(r, 99999);
    r.skip(if v < 12000 {
        8
    } else if v < 13000 {
        16
    } else {
        20
    });
    if isver(r, r.p) {
        r.skip(4);
    }
    Ok(V::from(flags))
}

/// `moCompFeature_c`, `moCompSheetmetalFeat_c`.
pub(crate) fn compfeature(r: &mut Reader<'_>) -> Res<V> {
    let c = r.ptr(Some(UCS))?;
    if c.is_null() {
        return Err(bad("component null"));
    }
    let fid = r.u32()?;
    let ts = r.u32()?;
    Ok(V::map([("fid", V::from(fid)), ("ts", V::from(ts))]))
}

/// `moCompFace_c`.
pub(crate) fn compface(r: &mut Reader<'_>) -> Res<V> {
    r.obj(Some(UCS))?;
    r.u8()?;
    if r.eq(r.p, &FFFEFF) {
        r.cstring()?;
    }
    Ok(V::from(r.ptr(None)?))
}

/// `moCompEdge_c`, `moCompLoop_c`, `moCompVertex_c`, `moCompSilhEdge_c`,
/// `moCompSilhVertex_c`.
pub(crate) fn compedge(r: &mut Reader<'_>) -> Res<V> {
    let me = r.last_class();
    r.obj(Some(UCS))?;
    r.u8()?;
    if r.eq(r.p, &FFFEFF) {
        r.cstring()?;
    }
    let e = r.ptr(None)?;
    if matches!(
        me.as_deref(),
        Some("moCompSilhEdge_c" | "moCompSilhVertex_c")
    ) {
        while isclass(r, r.p, &["moFaceRef_c"])? {
            r.ptr(None)?;
        }
    }
    let w = if r.p + 64 <= r.len() {
        r.pu16(r.p + 62)?
    } else {
        0
    };
    if r.zeros(r.p, 62) && (w == 0xffff || w & 0x8000 != 0) {
        r.skip(62);
    }
    Ok(V::from(e))
}

/// `moHistoryFeatItemData_c` and `moHistoryCompItemData_c`, which write the
/// same fields: the pointer is to a `moCompFeature_c` or to a
/// `moChainComponent_c`. Files below [`NAMED_STRING_VERSION`] can omit the string.
pub(crate) fn histitem(r: &mut Reader<'_>) -> Res<V> {
    r.expect_bytes(&[0, 0], "")?;
    r.u32()?;
    r.u32()?;
    r.u32()?;
    r.u32()?;
    if !before_named_string(r) || r.eq(r.p, &FFFEFF) {
        r.cstring()?;
    }
    Ok(V::from(r.ptr(None)?))
}

/// `moHistoryFolder_c`.
pub(crate) fn histfolder(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moHistoryFolder_c")?;
    let k = r.u16()?;
    for _ in 0..k {
        r.obj(Some(&[
            "moHistoryFeatItemData_c",
            "moHistoryCompItemData_c",
        ]))?;
    }
    Ok(n)
}

/// `moFavoriteFolder_c`: the folder, then u32 `0` and u32 `1`, or u32 `1`
/// alone before an object, or nothing when the next object starts at once.
pub(crate) fn favfolder(r: &mut Reader<'_>, _c: &str) -> Res<V> {
    let n = feature(r, "moFavoriteFolder_c")?;
    if objat(r, r.p) {
        return Ok(n);
    }
    if r.eq(r.p, &[1, 0, 0, 0]) && objat(r, r.p + 4) {
        r.skip(4);
        return Ok(n);
    }
    r.expect_zeros(4, "")?;
    r.expect_bytes(&[1, 0, 0, 0], "")?;
    Ok(n)
}

/// `moSelectionSetFolder_c`.
pub(crate) fn selfolder(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moSelectionSetFolder_c")?;
    r.expect_bytes(&[0, 0], "")?;
    r.expect_bytes(&[1, 0, 0, 0], "")?;
    Ok(n)
}

/// `moLiveSectionFolder_c`: the folder and little-endian u32 `1`.
pub(crate) fn livesectionfolder(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moLiveSectionFolder_c")?;
    r.expect_bytes(&[1, 0, 0, 0], "")?;
    Ok(n)
}

/// `moOriginProfileFeature_c`, `moProfileFeature_c`, `mo3DProfileFeature_c`, `moSketchBlockDef_c`.
pub(crate) fn profile(r: &mut Reader<'_>, c: &str) -> Res<V> {
    let cls = r
        .last_class()
        .map_or_else(|| c.to_owned(), |c| c.to_string());
    let mut n = feature(r, c)?;
    if r.zeros(r.p, 6) && !r.zeros(r.p + 6, 4) && isclass(r, r.p + 12, &["moContourChooser_c"])? {
        r.skip(6);
        r.u32()?;
        r.ptr(None)?;
        r.ptr(Some(&["moContourChooser_c"]))?;
        return Ok(n);
    }
    r.expect_zeros(10, "")?;
    let sk = r.ptr(Some(&["sgSketch"]))?;
    if cls == "moSketchBlockDef_c" {
        sketch::planeframe(r, false)?;
        if r.zeros(r.p + 20, 8) && objat(r, r.p + 28) && !r.zeros(r.p, 16) {
            let guid = super::super::reader::hex(r.slice(r.p, 16));
            n.set("guid", V::from(guid));
            r.skip(28);
        }
        return Ok(n);
    }
    if sk.is_ref() && (r.eq(r.p, &[1, 0, 0, 0, 1, 0, 0, 0]) || r.zeros(r.p, 8)) {
        r.skip(8);
        while isclass(r, r.p, &["moSketchChain_c"])? {
            r.ptr(None)?;
        }
        sketch::sktail(r)?;
    } else if sk.is_ref() {
        counted_profile_tail(r)?;
    }
    Ok(n)
}

fn counted_profile_tail(r: &mut Reader<'_>) -> Res<bool> {
    let Ok(count) = r.pu32(r.p) else {
        return Ok(false);
    };
    if !(2..=4096).contains(&count)
        || r.pu32(r.p + std::mem::size_of::<u32>()).ok() != Some(count)
        || !isclass(
            r,
            r.p + 2 * std::mem::size_of::<u32>(),
            &["moSketchChain_c"],
        )
        .unwrap_or(false)
    {
        return Ok(false);
    }
    let snapshot = r.snapshot();
    let result = (|| -> Res<()> {
        r.u32()?;
        r.u32()?;
        for _ in 0..count {
            if !r.ptr(Some(&["moSketchChain_c"]))?.is_obj() {
                return Err(bad("profile chain object"));
            }
        }
        if isclass(r, r.p, &["moSketchChain_c"])? {
            return Err(bad("profile chain count"));
        }
        sketch::sktail(r)?;
        Ok(())
    })();
    match result {
        Ok(()) => {
            r.layout_assumptions.push(
                "referenced sketch: assume the equal leading words count the following sketch chains"
                    .to_owned(),
            );
            Ok(true)
        }
        Err(Stop::Refused(limit)) => Err(Stop::Refused(limit)),
        Err(_) => {
            r.restore(snapshot);
            Ok(false)
        }
    }
}

/// The most bytes from the four strings of a placement block to the first string of its short form.
const PLACEMENT_SHORT_MAX: usize = 200;

/// `moLengthParameter_c`, `moAngleParameter_c`, `moScalerParameter_c`
/// (`integer` false) and, through `intparameter`, `moIntegerParameter_c`.
pub(crate) fn parameter(r: &mut Reader<'_>, integer: bool) -> Res<V> {
    let entry = r.trace.last().cloned();
    let pc = entry
        .as_ref()
        .map_or_else(String::new, |t| t.class.to_string());
    let n = named(r)?;
    r.expect_bytes(&[0, 0], "")?;
    let value_at = r.p;
    let val = if integer {
        V::from(r.u32()?)
    } else {
        V::from(r.f64()?)
    };
    let name = n.get("name").clone();
    let featdim = r.st.core.featdim.last().copied().unwrap_or(false);
    if featdim {
        let oid = if r.byte(r.p)? == 0 && isclass(r, r.p + 1, &["moDimTolerance_c"])? {
            r.skip(1);
            r.ptr(None)?;
            None
        } else {
            let q = r.p;
            r.skip(23);
            if r.slice(q, 23).len() < 7 {
                return Err(Stop::End(r.p));
            }
            Some(r.pu32(q + 3)?)
        };
        let Some(j) = r.find(&FFFEFF, r.p, r.p + 2000) else {
            return Err(bad("feature dim placement: no string"));
        };
        // The prefix holds numbers only: a word in it that looks like a class tag opens no object.
        r.skip(j - r.p);
        for _ in 0..4 {
            r.cstring()?;
        }
        let mut l = if pc == "moScalerParameter_c" || pc == "moIntegerParameter_c" {
            234
        } else {
            262
        };
        if !r.eq(r.p + l, &FFFEFF) && r.eq(r.p + 262, &FFFEFF) {
            l = 262;
        }
        r.skip(l);
        r.cstring()?;
        r.skip(40);
        r.cstring()?;
        record(r, entry.as_ref(), &name, &val, value_at, oid);
        return Ok(V::map([
            ("name", name),
            ("value", val),
            ("oid", oid.map_or(V::None, V::from)),
        ]));
    }
    let x = usize::from(ver_or(r, 0) >= 18000);
    r.expect_bytes(&[0], "parameter u8 0")?;
    r.ptr(Some(&["moDimTolerance_c"]))?;
    let q = r.p;
    r.skip(32 + x);
    let tlen = r.slice(q, 32 + x).len();
    if tlen < 4 {
        return Err(Stop::End(r.p));
    }
    let oid = r.pu32(q)?;
    // Before 10000 the trailer holds two fewer zero bytes before its measure word and two more
    // after the role, so the count and role stand two bytes earlier.
    let (count_at, role_at) = if before_named_string(r) {
        (
            trailer_before_10000::OPERAND_COUNT,
            trailer_before_10000::WORD,
        )
    } else {
        (trailer::OPERAND_COUNT + x, trailer::WORD + x)
    };
    if tlen < count_at + U16_LEN {
        return Err(Stop::End(r.p));
    }
    let cnt = r.pu16(q + count_at)?;
    if tlen < role_at + U32_LEN {
        return Err(Stop::End(r.p));
    }
    let role = r.pu32(q + role_at)?;
    let off = r.st.core.offdim.last().copied().unwrap_or(0);
    let mut ops = Vec::new();
    if off != 0 {
        for _ in 0..cnt {
            ops.push(if off == 4 {
                V::from(r.u32()?)
            } else {
                V::from(r.u16()?)
            });
        }
    } else {
        let mut ptrs: Vec<Ptr> = Vec::new();
        for _ in 0..cnt {
            let snapshot = (ptrs.len() >= 2).then(|| r.snapshot());
            let x = r.ptr(None)?;
            if ptrs.len() >= 2
                && x.is_ref()
                && !x.ref_class().unwrap_or("").ends_with("Handle")
                && ptrs
                    .iter()
                    .all(|o| o.obj_class().is_some_and(|c| c.ends_with("Handle")))
            {
                if let Some(snapshot) = snapshot {
                    r.restore(snapshot);
                }
                break;
            }
            ptrs.push(x);
        }
        ops = ptrs.into_iter().map(V::from).collect();
    }
    record(r, entry.as_ref(), &name, &val, value_at, Some(oid));
    Ok(V::map([
        ("name", name),
        ("value", val),
        ("oid", V::from(oid)),
        ("role", V::from(role)),
        ("ops", V::List(ops)),
    ]))
}

/// Record a parameter object the rule read.
fn record(
    r: &mut Reader<'_>,
    entry: Option<&super::super::reader::Trace>,
    name: &V,
    val: &V,
    value_at: usize,
    object_id: Option<u32>,
) {
    if let Some(t) = entry {
        r.parameters.push(ParameterRecord {
            class: t.class.clone(),
            name: name.clone(),
            value: val.as_f64().unwrap_or(f64::NAN),
            at: t.at,
            value_at,
            object_id,
        });
    }
}

/// `moIntegerParameter_c`.
pub(crate) fn intparameter(r: &mut Reader<'_>) -> Res<V> {
    parameter(r, true)
}

/// `moScale_c`.
pub(crate) fn scale(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moScale_c")?;
    let hd = bodyhead(r, "moScale_c")?;
    if hd.get("x").as_int() == Some(1) {
        units(r)?;
    }
    r.ptr(Some(&["moPMarkRecord_c"]))?;
    r.u32()?;
    let mut k = Vec::new();
    for _ in 0..3 {
        k.push(V::from(r.f64()?));
    }
    r.expect_zeros(6, "scale 6 zero")?;
    scaled_bodies(r)?;
    Ok(V::map([("n", n), ("factors", V::List(k))]))
}

/// The bytes of a `moScale_c` after its six zero bytes: the scaled bodies,
/// the identifier list and, when the stream continues, i32 `-1` and twelve
/// zero bytes.
fn scaled_bodies(r: &mut Reader<'_>) -> Res<()> {
    let bodies = r.u16()?;
    if bodies > 1 {
        return Err(bad(format!("scale body count {bodies}")));
    }
    for _ in 0..bodies {
        r.ptr(None)?;
    }
    let count = r.u32()?;
    for _ in 0..count {
        r.u32()?;
    }
    if r.p == r.len() {
        return Ok(());
    }
    r.expect_bytes(&[0xff; 4], "scale -1")?;
    r.expect_zeros(12, "scale 12 zero")
}

/// A body head's `g == 1` continuation: u32 count and that many body ids,
/// then X, two u32, e and the u16 `x`, which it returns.
fn body_ids(r: &mut Reader<'_>) -> Res<u16> {
    let k = r.u32()?;
    if k > 4096 {
        return Err(bad("body id count"));
    }
    for _ in 0..k {
        r.u32()?;
    }
    r.u32()?;
    r.u32()?;
    r.u32()?;
    r.u32()?;
    r.u16()
}

/// `moSweepThread_c`.
pub(crate) fn sweepthread(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moSweepThread_c")?;
    let hd = bodyhead(r, "moSweepThread_c")?;
    units_after_head(r, &hd)?;
    r.ptr(Some(&["moPMarkRecord_c"]))?;
    r.cstring()?;
    r.u32()?;
    r.cstring()?;
    r.u32()?;
    r.cstring()?;
    r.cstring()?;
    r.expect_zeros(36, "thread 36 zero")?;
    r.u32()?;
    let pitch = r.f64()?;
    let size = r.cstring()?;
    let lib = r.cstring()?;
    r.ptr(None)?;
    r.expect_zeros(62, "thread 62 zero")?;
    r.expect_bytes(&[1, 0, 0, 0, 0, 0, 0, 0], "thread 1 0")?;
    r.u32()?;
    r.expect_zeros(12, "thread 12 zero")?;
    let mut m = M12345.to_vec();
    m.extend_from_slice(&[0; 4]);
    r.expect_bytes(&m, "thread -12345")?;
    r.u32()?;
    let mut z12ff = vec![0; 12];
    z12ff.extend_from_slice(&[0xff; 4]);
    r.expect_bytes(&z12ff, "thread 12 zero -1")?;
    r.f64()?;
    r.f64()?;
    let mut ffb = vec![0];
    ffb.extend_from_slice(&[0xff; 8]);
    ffb.extend_from_slice(&[0; 6]);
    r.expect_bytes(&ffb, "thread ff block")?;
    for _ in 0..7 {
        r.f64()?;
    }
    r.expect_bytes(&[1, 0, 0, 0, 0, 0, 0, 0], "thread 1 0 b")?;
    let face = r.ptr(None)?;
    if face.obj_class() == Some("moSingleFaceRef_w") {
        r.expect_zeros(10, "thread face 10 zero")?;
        r.u32()?;
        r.expect_bytes(
            &[0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0],
            "thread face 0 -1 0",
        )?;
        r.expect_bytes(&m, "thread face -12345")?;
        r.u32()?;
        r.expect_bytes(&z12ff, "thread face -1")?;
        for _ in 0..4 {
            r.f64()?;
        }
        r.expect_zeros(4, "thread face u32 0")?;
        r.u32()?;
        r.u32()?;
    } else if !face.is_null() {
        return Err(bad("thread face form"));
    }
    let mut one_one = vec![1, 0, 0, 0, 1, 0, 0, 0];
    one_one.extend_from_slice(&[0; 26]);
    if !r.eq(r.p + 40, &one_one) && objat(r, r.p + 74) {
        r.skip(74);
    } else {
        r.skip(40);
        r.expect_bytes(&one_one, "thread 1 1 26 zero")?;
    }
    while objat(r, r.p) {
        let x = r.ptr(None)?;
        // `objat` admits only objects here, so `x[1]` is a class name.
        let Some(class) = x.obj_class().map(str::to_owned) else {
            return Err(bad("thread object is not an object"));
        };
        if class.ends_with("Ref_w") {
            refgeo(r, &class)?;
        }
    }
    Ok(V::map([
        ("n", n),
        ("size", V::from(size)),
        ("pitch", V::from(pitch)),
        ("lib", V::from(lib)),
    ]))
}

/// `moRevEndSpec_c`.
pub(crate) fn revendspec(r: &mut Reader<'_>) -> Res<V> {
    let t = r.u32()?;
    if !r.zeros(r.p, 8) || !r.zeros(r.p + 12, 12) {
        return Err(bad("rev end 24 zero"));
    }
    r.pu32(r.p + 8)?;
    r.skip(24);
    r.f64()?;
    r.f64()?;
    r.expect_zeros(8, "rev end 8 zero")?;
    Ok(V::from(t))
}

/// `moSketchBlockInst_c`.
pub(crate) fn blockinst(r: &mut Reader<'_>) -> Res<V> {
    let c = r.last_class().ok_or(Stop::End(r.p))?;
    let n = feature(r, &c)?;
    r.expect_bytes(&[0, 0], "block instance u16 0")?;
    r.skip(16);
    r.expect_bytes(&[0, 0, 1, 0], "block instance 0 1")?;
    r.ptr(Some(&["moAbsolutePoint_c"]))?;
    r.skip(160);
    Ok(n)
}

/// A body head's `g == 1` continuation (with the u16 1, 18 bytes and u32 1
/// when `x` is 0), then the units when `x` is 1 (`sweepthread`,
/// `featpattern`).
fn units_after_head(r: &mut Reader<'_>, hd: &V) -> Res<()> {
    let mut hx = hd.get("x").as_int();
    if hd.get("g").as_int() == Some(1) {
        let x = body_ids(r)?;
        hx = Some(i64::from(x));
        if x == 0 {
            r.expect_bytes(&[1, 0], "")?;
            r.skip(18);
            r.expect_bytes(&[1, 0, 0, 0], "")?;
        }
    }
    if hx == Some(1) {
        units(r)?;
    }
    Ok(())
}

/// `moLPattern_c`, `moCirPattern_c`, `moMirrorPattern_c`, with the parameter
/// objects the pattern holds noted with its seed list.
pub(crate) fn featpattern(reader: &mut Reader<'_>) -> Res<V> {
    let from = reader.parameters.len();
    let lists = reader.pattern_seeds.len();
    let circular = reader
        .last_class()
        .is_some_and(|class| &*class == "moCirPattern_c");
    let opened = reader.counter;
    match featpattern_body(reader) {
        Ok(value) => {
            reader.note_pattern_parameters(from, opened);
            Ok(value)
        }
        Err(stop) => {
            let owner = reader.open.last().map(|(_, at)| *at);
            let body = reader
                .pattern_seeds
                .iter()
                .skip(lists)
                .any(|list| Some(list.at) == owner && list.body_sources.is_some());
            if circular && !body {
                reader.pattern_seeds.truncate(lists);
            } else if body {
                reader.note_pattern_parameters(from, opened);
            }
            Err(stop)
        }
    }
}

/// The body of [`featpattern`].
fn featpattern_body(reader: &mut Reader<'_>) -> Res<V> {
    let class = reader.last_class().ok_or(Stop::End(reader.p))?;
    let class = &*class;
    let mut count = feature(reader, class)?;
    let hd = bodyhead(reader, class)?;
    units_after_head(reader, &hd)?;
    reader.ptr(Some(&["moPMarkRecord_c"]))?;
    if class != "moCirPattern_c" {
        if let Some(&(_, at)) = reader.open.last() {
            reader
                .pattern_seeds
                .push(crate::carchive::reader::PatternSeedList {
                    at,
                    seeds: Vec::new(),
                    parameters: Vec::new(),
                    axis: None,
                    body_sources: None,
                    axis_reference: None,
                    other_sources: false,
                });
        }
    }
    let seeds = reader.ptr(Some(&["suObList"]))?;
    reader.note_pattern_seeds(&seeds);
    reader.ptr(Some(&["suObList"]))?;
    if !reader.eq(reader.p, &[1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0])
        && !reader.eq(reader.p, &[1, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0])
    {
        return Err(bad("pattern head"));
    }
    reader.skip(11);
    let bodies_at = reader.p;
    let bodies = reader.ptr(Some(&["suObList"]))?;
    let body_count = pattern_body_count(&bodies);
    let body_block = match (class, body_count) {
        ("moCirPattern_c", Some(count)) => pattern_body_block(reader, count)?,
        _ => None,
    };
    let block = if let Some(block) = body_block {
        if matches!(seeds.value(), Some(V::List(entries)) if entries.is_empty()) {
            if let Some(count) = body_count {
                reader.note_pattern_body_sources(bodies_at, count);
                reader.layout_assumptions.push(
                    "circular pattern: assume the framed body list supplies the body seeds"
                        .to_owned(),
                );
            }
        }
        block
    } else {
        pattern_block(reader, class)
    };
    reader.skip(block.length);
    reader.ptr(Some(&["suObList"]))?;
    if block.flagged {
        reader.expect_zeros(11, "pattern zero run")?;
        reader.expect_bytes(&[1], "pattern flag byte")?;
        if class == "moMirrorPattern_c" {
            reader.expect_zeros(2, "pattern zero run after flag")?;
        }
    } else {
        reader.expect_zeros(
            if class == "moMirrorPattern_c" { 13 } else { 11 },
            "pattern zero run",
        )?;
    }
    display_objects(reader)?;
    if class == "moLPattern_c" {
        reader.u32()?;
        reader.expect_bytes(&[0, 0], "lpattern u16 0")?;
        let d1 = reader.ptr(None)?;
        item1(reader, &d1)?;
        axistail(reader)?;
        let d2 = reader.ptr(None)?;
        if d2.is_obj() {
            axistail(reader)?;
        }
        let mut x_value = vec![0; 13];
        x_value.extend_from_slice(&[1, 0, 0, 0, 1, 0, 0, 0]);
        x_value.extend_from_slice(&[0; 12]);
        if block.flagged && reader.zeros(reader.p, x_value.len()) {
            // The later form writes the two u32 words as zero.
            reader.skip(x_value.len());
        } else {
            reader.expect_bytes(&x_value, "lpattern 1 1")?;
        }
        display_objects(reader)?;
        let mut zeros_ = 0;
        while reader.p + zeros_ < reader.len() && reader.byte(reader.p + zeros_)? == 0 {
            zeros_ += 1;
        }
        if reader.p + zeros_ == reader.len()
            || zeros_ == 9
            || (zeros_ == 13 && objat(reader, reader.p + 13))
        {
            reader.skip(zeros_);
            return Ok(count);
        }
        return Err(bad(format!("lpattern end {zeros_}")));
    }
    if class == "moCirPattern_c" {
        reader.expect_bytes(&[0, 0], "cirpattern u16 0")?;
        let axis_at = reader.p;
        let ax = reader.ptr(None)?;
        item1(reader, &ax)?;
        let tail = axistail(reader)?;
        let flag = reader.u8()?;
        if flag > 1 {
            return Err(bad("cirpattern flag byte"));
        }
        reader.note_pattern_axis(&tail, flag);
        if !ax.is_null() {
            reader.note_pattern_axis_reference(axis_at);
        }
        if block.flagged && reader.eq(reader.p, &[0]) && isclass(reader, reader.p + 1, DISPLAY)? {
            // The later form writes one zero byte before the display objects.
            reader.skip(1);
        }
        display_objects(reader)?;
        let body_end = match block.body_ids.as_deref() {
            Some(ids) => pattern_body_end(reader, ids)?,
            None => None,
        };
        if let Some(value) = body_end {
            count.set("body_end", value);
        } else {
            reader.expect_bytes(
                &[1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
                "cirpattern end",
            )?;
        }
        if !objat(reader, reader.p) && reader.p < reader.len() && reader.zeros(reader.p, 8) {
            reader.skip(8);
            for _ in 0..5 {
                reader.f64()?;
            }
        } else if reader.p + 52 == reader.len() {
            reader.skip(52);
        }
        return Ok(count);
    }
    if class == "moMirrorPattern_c" {
        reader.st.sk.set_mirror(true);
        let pl = reader.ptr(Some(&["moCompRefPlane_c"]));
        reader.st.sk.set_mirror(false);
        pl?;
        return Ok(count);
    }
    Err(bad("pattern form not read (EV-17)"))
}

/// The fixed block of a feature pattern, between its third and fourth
/// `suObList`.
struct PatternBlock {
    /// Its length in bytes.
    length: usize,
    /// Whether the pattern writes the later form: a block of 197 bytes for a
    /// mirror pattern (192 in the earlier form), 233 for a circular pattern
    /// (228) and 233 for a linear pattern (192), and a flag byte `01` after the
    /// eleven zero bytes that follow the fourth `suObList`.
    flagged: bool,
    body_ids: Option<Vec<V>>,
}

fn pattern_body_count(list: &Ptr) -> Option<usize> {
    let V::List(entries) = list.value()? else {
        return None;
    };
    if entries.is_empty() {
        return None;
    }
    entries
        .iter()
        .all(|entry| {
            let V::Ptr(pointer) = entry else {
                return false;
            };
            let class = match &**pointer {
                Ptr::Obj { class, .. }
                | Ptr::Ref {
                    class: Some(class), ..
                } => &**class,
                _ => return false,
            };
            matches!(class, "moCompSolidBody_c" | "moCompSurfaceBody_c")
        })
        .then_some(entries.len())
}

fn pattern_body_ids(reader: &mut Reader<'_>) -> Res<Vec<V>> {
    let count = reader.u32()?;
    if count > 64 {
        return Err(bad("pattern body identifier count"));
    }
    let ids = u32s(reader, count)?;
    reader.expect_bytes(&[0xff; 4], "pattern body identifier sentinel")?;
    reader.expect_zeros(8, "pattern body identifier zeros")?;
    Ok(ids)
}

fn pattern_body_block(reader: &mut Reader<'_>, body_count: usize) -> Res<Option<PatternBlock>> {
    let saved = reader.snapshot();
    let result = (|| -> Res<PatternBlock> {
        let first = pattern_body_ids(reader)?;
        reader.expect_bytes(&[1], "pattern body helper flag")?;
        if !isclass(reader, reader.p, &["moMatrixIndexHelper_c"])? {
            return Err(bad("pattern body matrix helper"));
        }
        reader.ptr(Some(&["moMatrixIndexHelper_c"]))?;
        let second = pattern_body_ids(reader)?;
        reader.u8()?;
        let mut block = pattern_block(reader, "moCirPattern_c");
        if !isclass(reader, reader.p + block.length, &["suObList"])? {
            return Err(bad("pattern body block boundary"));
        }
        if first == second && first.len() == body_count {
            block.body_ids = Some(first);
        }
        Ok(block)
    })();
    match result {
        Ok(block) => Ok(Some(block)),
        Err(Stop::Refused(limit)) => Err(Stop::Refused(limit)),
        Err(_) => {
            reader.restore(saved);
            Ok(None)
        }
    }
}

fn pattern_body_end(reader: &mut Reader<'_>, expected_ids: &[V]) -> Res<Option<V>> {
    if expected_ids.is_empty() || expected_ids.len() > 64 {
        return Ok(None);
    }
    let saved = reader.snapshot();
    let result = (|| -> Res<V> {
        reader.expect_bytes(&[1, 0, 0, 0, 0, 1, 0, 0], "circular body end marker")?;
        let count = reader.u32()?;
        if count > 4096 {
            return Err(bad("circular body end row count"));
        }
        let mut view = View::over_retained(reader.b);
        view.seek(reader.p).ok_or(Stop::End(reader.p))?;
        let count = view
            .counted(u64::from(count), 8 + 4 * expected_ids.len())
            .ok_or_else(|| bad("circular body end row extent"))?
            .get();
        let mut entries = Vec::new();
        for _ in 0..count {
            let key = reader.u32()?;
            let width = reader.u32()?;
            if usize::try_from(width).ok() != Some(expected_ids.len()) {
                return Err(bad("circular body end row width"));
            }
            entries.push(V::map([
                ("key", V::from(key)),
                ("values", V::List(u32s(reader, width)?)),
            ]));
        }
        let count = reader.u32()?;
        if usize::try_from(count).ok() != Some(expected_ids.len()) {
            return Err(bad("circular body end identifier count"));
        }
        let ids = u32s(reader, count)?;
        if ids.as_slice() != expected_ids {
            return Err(bad("circular body end identifiers"));
        }
        let name_at = reader.p + 4;
        if !objat(reader, reader.p)
            || named_object_start(reader, name_at, false)? != Some(reader.p)
            || !named_object_has_id(reader, name_at)
        {
            return Err(bad("circular body end named-object boundary"));
        }
        Ok(V::map([
            ("entries", V::List(entries)),
            ("body_ids", V::List(ids)),
        ]))
    })();
    match result {
        Ok(value) => {
            reader.layout_assumptions.push(
                "circular pattern: assume the matching counted end map belongs to its body identifiers".to_owned(),
            );
            Ok(Some(value))
        }
        Err(Stop::Refused(limit)) => Err(Stop::Refused(limit)),
        Err(_) => {
            reader.restore(saved);
            Ok(None)
        }
    }
}

/// The block of the pattern `class` whose third `suObList` has just been
/// read: the first length of the class's two forms at which the fourth
/// `suObList` follows.
fn pattern_block(reader: &Reader<'_>, class: &str) -> PatternBlock {
    let (earlier, later) = match class {
        "moCirPattern_c" => (228, 233),
        "moLPattern_c" => (192, 233),
        _ => (192, 197),
    };
    for length in [earlier, later] {
        if isclass(reader, reader.p + length, &["suObList"]).unwrap_or(false) {
            return PatternBlock {
                length,
                flagged: length == later,
                body_ids: None,
            };
        }
    }
    PatternBlock {
        length: earlier,
        flagged: false,
        body_ids: None,
    }
}

/// `while isclass(r, r.p, DISPLAY): objs.append(r.ptr()[1])`.
fn display_objects(r: &mut Reader<'_>) -> Res<()> {
    while isclass(r, r.p, DISPLAY)? {
        let p = r.ptr(None)?;
        item1(r, &p)?;
    }
    Ok(())
}

/// `moInkMarkupView_c`.
pub(crate) fn inkview(r: &mut Reader<'_>) -> Res<V> {
    let mut n = feature(r, "moInkMarkupView_c")?;
    if r.p >= 4 && r.eq(r.p - 4, &FFFEFF) {
        let k = r.byte(r.p - 1)?;
        r.skip(2 * usize::from(k));
    }
    let fl = r.u8()?;
    if fl > 1 {
        return Err(bad("ink view flag"));
    }
    for _ in 0..if fl != 0 { 12 } else { 3 } {
        r.f64()?;
    }
    r.skip(101);
    if isclass(r, r.p, &["moDetailFolder_c"])? {
        r.ptr(None)?;
        r.skip(104);
        r.u32()?;
        let author = r.cstring()?;
        r.u32()?;
        n.set("author", V::from(author));
    }
    Ok(n)
}

/// `moFtrFolder_c` and the folder classes registered with it.
pub(crate) fn ftrfolder(r: &mut Reader<'_>, _c: &str) -> Res<V> {
    let mut n = feature(r, "moFtrFolder_c")?;
    if n.get("name")
        .as_str()
        .is_some_and(|name| name.ends_with("___EndTag___"))
    {
        let open = r.ptr(None)?;
        n.set("open", V::from(open));
        return Ok(n);
    }
    ftrlink(r, "moFtrFolder_c")?;
    Ok(n)
}

/// `moPerBodyChooserData_c`, `moPerBodyChooserDataWithFileName_c`.
pub(crate) fn perbody(r: &mut Reader<'_>) -> Res<V> {
    let n = r.u16()?;
    let mut refs = Vec::new();
    for _ in 0..n {
        let word = r.pu16(r.p)?;
        let index = u32::from(word & 0x7fff);
        if word & 0x8000 != 0
            && word != 0xffff
            && !r.known.contains_key(&index)
            && super::refs::identity_reference_at(r, r.p + 2)
        {
            r.known.insert(index, "moFaceRef_c".into());
            r.layout_assumptions.push(
                "per-body chooser: assume moFaceRef_c for an unheld class tag from the face-reference field and identity-reference header"
                    .to_owned(),
            );
        }
        refs.push(r.ptr(None)?);
    }
    r.expect_bytes(&[0, 0, 1, 0], "body chooser 0 1")?;
    Ok(V::from(refs))
}

/// `moBBoxCenterData_c`.
pub(crate) fn bbox(r: &mut Reader<'_>) -> Res<V> {
    if r.u32()? != 1 {
        return Err(bad("bbox u32 1"));
    }
    let mut v = Vec::new();
    for _ in 0..4 {
        v.push(V::from(r.f64()?));
    }
    if r.st.core.skbox {
        r.u32()?;
        let bid = r.u16()?;
        let c = r.u16()?;
        r.expect_zeros(14, "sketch box 14 zero")?;
        let x = r.u32()?;
        if 1 < c && c < 16 && r.zeros(r.p, 2 * usize::from(c - 1)) {
            r.skip(2 * usize::from(c - 1));
        }
        return Ok(V::map([
            ("v", V::List(v)),
            ("id", V::from(bid)),
            ("x", V::from(x)),
        ]));
    }
    r.u32()?;
    r.u32()?;
    let n = r.pu16(r.p)?;
    if 0 < n && n <= 64 && (100_000..100_064).contains(&r.pu32(r.p + 2)?) {
        r.skip(2);
        for _ in 0..n {
            r.u32()?;
        }
        r.expect_zeros(4, "bbox ids u32 0")?;
    } else {
        let fl = r.u32()?;
        if r.eq(r.p, &[0, 0]) && r.eq(r.p + 2, &FFFEFF) {
            r.skip(2);
            r.cstring()?;
            r.expect_zeros(4, "bbox guid u32 0")?;
        }
        if fl != 0 {
            r.u32()?;
        }
        r.u16()?;
        if objat(r, r.p) {
            return Ok(V::map([
                ("v", V::List(v)),
                ("id", V::None),
                ("more", V::Bool(true)),
            ]));
        }
    }
    let bid = r.u16()?;
    let more = r.u16()?;
    r.u32()?;
    if more != 0 {
        r.u16()?;
    }
    let mut tail_last = None;
    for l in [6_usize, 8, 20, 10] {
        let w = r.pu16(r.p + l)?;
        if l == 6 {
            if r.pu32(r.p)? <= 1 && (w == 0xffff || w & 0x8000 != 0) {
                if isclass(r, r.p + 6, &["moCompSolidBody_c"])? {
                    r.u32()?;
                    let bodies = bbox_bodies(r)?;
                    r.native_body_lists.push(bodies);
                } else {
                    r.skip(6);
                }
                tail_last = Some(0);
                break;
            }
            continue;
        }
        if l == 10 {
            if r.slice(r.p, 10).iter().all(|&x| x <= 1) && (w == 0xffff || w & 0x8000 != 0) {
                r.skip(10);
                tail_last = Some(0);
                break;
            }
            continue;
        }
        let mut vals = Vec::new();
        for i in 0..l / 4 {
            vals.push(r.pu32(r.p + 4 * i)?);
        }
        if l == 8 && vals.iter().all(|&x| x <= 1) && zrun_to(r, r.p + 8, "suObList")? >= 40 {
            r.skip(8);
            tail_last = vals.last().copied();
            break;
        }
        // Before an extrusion's zero block in place of its mark record.
        if l == 20 && vals.iter().all(|&x| x <= 1) && zrun_to(r, r.p + 20, "moEndSpec_c")? >= 40 {
            r.skip(20);
            tail_last = vals.last().copied();
            break;
        }
        if vals.iter().all(|&x| x <= 1 || x == 0x10001) && (w == 0xffff || w & 0x8000 != 0) {
            r.skip(l);
            tail_last = vals.last().copied();
            break;
        }
    }
    let Some(tail_last) = tail_last else {
        return Err(bad("bbox tail"));
    };
    Ok(V::map([
        ("v", V::List(v)),
        ("id", V::from(bid)),
        ("more", V::Bool(more != 0 && tail_last == 0x10001)),
    ]))
}

fn bbox_bodies(r: &mut Reader<'_>) -> Res<V> {
    let count = r.u16()?;
    if count == 0 || count > 64 {
        return Err(bad("bbox body count"));
    }
    let mut bodies = Vec::new();
    for _ in 0..count {
        bodies.push(r.ptr(Some(&["moCompSolidBody_c"]))?);
    }
    let count = r.u32()?;
    if count > 4096 {
        return Err(bad("bbox body id count"));
    }
    let ids = u32s(r, count)?;
    let words = u32s(r, 4)?;
    Ok(V::map([
        ("bodies", V::from(bodies)),
        ("ids", list(ids)),
        ("words", list(words)),
    ]))
}

/// `zrun_to`: the length of the zero run at `q` when an object of
/// class `cls` follows it, else 0.
pub(crate) fn zrun_to(r: &Reader<'_>, q: usize, cls: &str) -> Res<usize> {
    let mut z = 0;
    while q + z < r.len() && r.byte(q + z)? == 0 && z < 4096 {
        z += 1;
    }
    Ok(if isclass(r, q + z, &[cls])? { z } else { 0 })
}

/// `is76` over a byte string: its first 76 bytes.
fn is76_bytes(t: &[u8]) -> bool {
    t.len() >= 76
        && t[0] == 0
        && t[4..8] == [0x00, 0x01, 0x00, 0x00]
        && (t[64..68] == [1, 0, 0, 0] || t[64..68] == [0, 0, 0, 0])
        && t[68..76] == [0; 8]
}

const REVOLVES: &[&str] = &["moRevolution_c", "moRevCut_c", "moRevolutionThin_c"];

/// Whether the bytes at `at` are a revolve's turn block with a `suObList`
/// after it.
fn is_turn_block(reader: &Reader<'_>, at: usize) -> Res<bool> {
    if at
        .checked_add(turn::LEN + 2)
        .is_none_or(|end| end > reader.len())
    {
        return Ok(false);
    }
    Ok(reader.eq(at + turn::LEAD, &turn::LEAD_VALUE)
        && matches!(reader.byte(at + turn::REVERSE)?, 0 | 1)
        && reader.eq(at + turn::PAD, &turn::PAD_VALUE)
        && matches!(reader.pu32(at + turn::WORD)?, 0 | 1)
        && isclass(reader, at + turn::LEN, &["suObList"])?)
}

/// The turn block of a revolve that writes zero bytes in place of its
/// `moPMarkRecord_c`: the first turn block at `at + 31` or later whose bytes
/// before it are zero.
fn turn_block_after_zeros(reader: &Reader<'_>, at: usize) -> Res<Option<usize>> {
    const MIN_ZEROS: usize = 31;
    let mut zeros = 0;
    while at + zeros < reader.len() && reader.byte(at + zeros)? == 0 && zeros < 4096 {
        zeros += 1;
    }
    for block in at + MIN_ZEROS..=at + zeros {
        if is_turn_block(reader, block)? {
            return Ok(Some(block));
        }
    }
    Ok(None)
}

/// The u32 `0` (in files of `swVersion` 16000 and above), the seven f64 and the zero byte that end
/// a revolve's axis reference. An axis reference that holds a `moCompRefAxis_c` has read them in its
/// jump to the next object, so the reader already stands at the `moRevEndSpec_c` and nothing is left
/// to read.
fn revolve_axis_tail(reader: &mut Reader<'_>) -> Res<()> {
    if isclass(reader, reader.p, &["moRevEndSpec_c"])? {
        return Ok(());
    }
    if ver_or(reader, 99999) >= 16000 {
        reader.expect_zeros(4, "revolve u32 0")?;
    }
    for _ in 0..7 {
        reader.f64()?;
    }
    reader.expect_bytes(&[0], "revolve u8 0")
}

/// The byte counts a base flange writes between its `moCompSheetmetalFeat_c` and the next object.
const BASE_FLANGE_TAILS: &[usize] = &[71, 74, 75, 77, 79];

/// The extrusion family (`moExtrusion_c`, `moRevolution_c`, `moSweepCut_c`,
/// `moSMBaseFlange_c`, ...).
pub(crate) fn extrusion(reader: &mut Reader<'_>, class: &str) -> Res<V> {
    let cls = reader
        .last_class()
        .map_or_else(|| class.to_owned(), |class| class.to_string());
    let cls = cls.as_str();
    let count = feature(reader, "moExtrusion_c")?;
    let hd = bodyhead(reader, "moExtrusion_c")?;
    let mut hx = hd.get("x").as_int();
    if hd.get("g").as_int() == Some(1) {
        hx = Some(i64::from(body_ids(reader)?));
    }
    if hx == Some(1) {
        units(reader)?;
    }
    let zero_mark = if REVOLVES.contains(&cls) {
        turn_block_after_zeros(reader, reader.p)?
    } else {
        None
    };
    if let Some(block) = zero_mark {
        reader.p = block;
    } else if !REVOLVES.contains(&cls) && zrun_to(reader, reader.p, "moEndSpec_c")? >= 40 {
        // Zero bytes in place of the mark record (64; extruded cuts).
        let z = zrun_to(reader, reader.p, "moEndSpec_c")?;
        reader.skip(z);
    } else {
        reader.ptr(Some(&["moPMarkRecord_c"]))?;
    }
    if cls == "moSMBaseFlange_c" {
        let mut dims = 0_u32;
        while isclass(reader, reader.p, DISPLAY)? {
            reader.ptr(None)?;
            dims += 1;
        }
        let mut found = None;
        for q in reader.p..reader.p + 40 {
            if isclass(reader, q, &["moCompSheetmetalFeat_c"])? {
                found = Some(q);
                break;
            }
        }
        let Some(found) = found else {
            return Err(bad("base flange: no sheet metal component"));
        };
        reader.jump(found)?;
        reader.ptr(None)?;
        let entry = (reader.p..reader.p + 200).find(|&q| q >= reader.len() || objat(reader, q));
        let Some(entry) = entry else {
            return Err(bad("base flange tail None"));
        };
        let tail = if entry == 0 {
            0
        } else {
            reader.slice(reader.p, entry - reader.p).len()
        };
        if !BASE_FLANGE_TAILS.contains(&tail) {
            return Err(bad(format!("base flange tail {tail}")));
        }
        reader.p = entry;
        return Ok(V::map([("n", count), ("dims", V::from(dims))]));
    }
    if (cls == "moSweepCut_c" || cls == "moSweep_c")
        && reader.eq(reader.p, &[1, 0])
        && isclass(reader, reader.p + 2, &["moGeneralCurveRef_w"])?
    {
        reader.skip(2);
        let path = reader.ptr(None)?;
        reader.expect_bytes(&[1, 0], "sweep u16 1")?;
        reader.ptr(Some(&["moWireContact_c"]))?;
        reader.ptr(Some(&["moGeneralCurveRef_w"]))?;
        reader.skip(105);
        let guide = reader.ptr(None)?;
        reader.skip(17);
        return Ok(V::map([
            ("n", count),
            ("path", V::from(path)),
            ("guide", V::from(guide)),
        ]));
    }
    if REVOLVES.contains(&cls) {
        if is_turn_block(reader, reader.p)? {
            reader.skip(turn::LEN);
        } else {
            reader.expect_zeros(9, "revolve 9 zero")?;
        }
        reader.ptr(Some(&["suObList"]))?;
        reader.u32()?;
        reader.u32()?;
        reader.ptr(None)?;
        revolve_axis_tail(reader)?;
        reader.ptr(Some(&["moRevEndSpec_c"]))?;
    } else {
        reader.ptr(Some(&["moEndSpec_c"]))?;
    }
    let mut dims = 0_u32;
    loop {
        let word = reader.pu16(reader.p)?;
        let nm: String = if word == 0xffff {
            let found = usize::from(reader.pu16(reader.p + 4)?);
            reader
                .slice(reader.p + 6, found)
                .iter()
                .map(|&b| char::from(b))
                .collect()
        } else if word & 0x8000 != 0 {
            reader
                .known
                .get(&u32::from(word & 0x7fff))
                .map_or_else(String::new, ToString::to_string)
        } else {
            String::new()
        };
        if !nm.starts_with("moDisplay") {
            break;
        }
        reader.ptr(None)?;
        dims += 1;
    }
    if REVOLVES.contains(&cls) {
        let mut z = if ver_or(reader, 99999) >= 18000 { 7 } else { 6 };
        if z == 6
            && reader.zeros(reader.p, 7)
            && objat(reader, reader.p + 7)
            && !objat(reader, reader.p + 6)
        {
            z = 7;
        }
        reader.expect_zeros(z, "revolve zero bytes")?;
        return Ok(V::map([("n", count), ("dims", V::from(dims))]));
    }
    if let Some(start) = face_block_start(reader)? {
        reader.p = start;
        reader.skip(5);
        reader.ptr(None)?;
        refblock(reader)?;
        if reader.zeros(reader.p, 2) && reader.pf64(reader.p + 2)?.abs() == 1.0 {
            reader.skip(2); // a u16 0 can stand before the four gaps
        }
        for _ in 0..4 {
            reader.f64()?;
        }
        reader.expect_zeros(4, "up-to-face u32 0")?;
        reader.u32()?;
        reader.u32()?;
        let t = reader.slice(reader.p, 71);
        let sub = |a: usize, b: usize| t.get(a.min(t.len())..b.min(t.len())).unwrap_or(&[]);
        if sub(0, 3) != [1, 0, 0]
            || !(sub(59, 63) == [1, 0, 0, 0] || sub(59, 63) == [0, 0, 0, 0])
            || sub(63, 71) != [0; 8]
        {
            return Err(bad("up-to-face block tail"));
        }
        reader.skip(71);
    } else if reader.eq(reader.p, &[0])
        && reader.eq(reader.p + 4, &[0, 1, 0, 0])
        && objat(reader, reader.p + 40)
    {
        drafted_block(reader)?;
    } else if block_after_zero_word(reader) {
        // Four zero bytes precede the 76-byte block in `swVersion` 20000.
        reader.skip(4);
        reader.skip(76);
    } else if !is76(reader, reader.p) {
        let mut joined = reader.slice(reader.p, 4).to_vec();
        joined.extend_from_slice(reader.slice(reader.p + 6, 74));
        if reader.eq(reader.p + 4, &[0, 0]) && is76_bytes(&joined) && objat(reader, reader.p + 78) {
            reader.skip(78);
        } else if drafted_block_behind(reader)?
            || short_block_behind(reader)
            || block74_at(reader)
            || vertex_block_at(reader)?
        {
            // The reader stands inside the block's first bytes.
        } else {
            return Err(bad("extrusion 76-byte block"));
        }
    } else {
        reader.skip(76);
    }
    reader.ptr(Some(&["moFromEndSpec_c"]))?;
    if reader.p >= reader.len() {
        return Ok(V::map([("n", count), ("dims", V::from(dims))]));
    }
    reader.ptr(None)?;
    if reader.p < reader.len() {
        reader.ptr(None)?;
    }
    Ok(V::map([("n", count), ("dims", V::from(dims))]))
}

/// Whether four zero bytes, then the 76-byte block of an extrusion and an object, follow at the reader,
/// with no block at the reader itself.
fn block_after_zero_word(reader: &Reader<'_>) -> bool {
    !is76(reader, reader.p)
        && reader.zeros(reader.p, 4)
        && is76(reader, reader.p + 4)
        && objat(reader, reader.p + 80)
}

/// Length of the short extrusion block of older files.
const SHORT_BLOCK: usize = 72;
/// Bytes that a drafted extrusion's block leads with before the reader's position, in files that
/// write two zero bytes more than the favourite handle's tail accounts for.
const DRAFTED_BLOCK_LEAD: usize = 2;
/// i32 `-12345`, little-endian.
const MINUS_12345: [u8; 4] = (-12345i32).to_le_bytes();
/// Where the vertex of an up-to-vertex extrusion's block stands.
const VERTEX_POINT: usize = 58;
/// Length of the extrusion block that lacks the 76-byte block's first two zero bytes.
const BLOCK74: usize = 74;
/// Bytes that a short extrusion block leads with before the reader's position.
const SHORT_BLOCK_LEAD: usize = 4;
/// The distances from the reader back to the start of a short extrusion block: the lead of the
/// older files, then none.
const SHORT_BLOCK_LEADS: [usize; 2] = [SHORT_BLOCK_LEAD, 0];

fn drafted_tail_len(reader: &Reader<'_>) -> Res<Option<usize>> {
    if ver_or(reader, 99999) == 10000
        && reader.zeros(
            reader.p + compact_drafted_tail::LEADING_ZEROS,
            compact_drafted_tail::FLAG,
        )
        && reader.pu32(reader.p + compact_drafted_tail::FLAG)? == compact_drafted_tail::FLAG_VALUE
        && reader.zeros(
            reader.p + compact_drafted_tail::TRAILING_ZEROS,
            compact_drafted_tail::LEN - compact_drafted_tail::TRAILING_ZEROS,
        )
        && objat(reader, reader.p + compact_drafted_tail::LEN)
        && isclass(
            reader,
            reader.p + compact_drafted_tail::LEN,
            &["moFromEndSpec_c"],
        )?
    {
        return Ok(Some(compact_drafted_tail::LEN));
    }
    let t = reader.slice(reader.p, 34);
    let sub = |a: usize, b: usize| t.get(a.min(t.len())..b.min(t.len())).unwrap_or(&[]);
    let head = sub(drafted_tail::LEADING_ZEROS, drafted_tail::FLAG) == [0; 22]
        && (sub(drafted_tail::FLAG, drafted_tail::TRAILING_ZEROS) == [1, 0, 0, 0]
            || sub(drafted_tail::FLAG, drafted_tail::TRAILING_ZEROS) == [0, 0, 0, 0]);
    if head && sub(26, 34) == [0; 8] {
        return Ok(Some(34));
    }
    Ok((head
        && ver_or(reader, 99999) == EXTRUSION_OVERLAP_VERSION
        && reader.pu32(reader.p + drafted_tail::FLAG)? == drafted_tail::FLAG_VALUE
        && sub(drafted_tail::TRAILING_ZEROS, drafted_tail::LEN) == [0; 4]
        && objat(reader, reader.p + drafted_tail::LEN)
        && isclass(reader, reader.p + drafted_tail::LEN, &["moFromEndSpec_c"])?)
    .then_some(drafted_tail::LEN))
}

fn drafted_block(reader: &mut Reader<'_>) -> Res<()> {
    reader.skip(40);
    reader.ptr(None)?;
    if isclass(reader, reader.p, DISPLAY)? {
        reader.ptr(Some(DISPLAY))?;
    }
    let Some(tail) = drafted_tail_len(reader)? else {
        return Err(bad("drafted extrusion block tail"));
    };
    reader.skip(tail);
    Ok(())
}

const EXTRUSION_OVERLAP_VERSION: u32 = 9000;

fn face_block_start(reader: &Reader<'_>) -> Res<Option<usize>> {
    if reader.eq(reader.p, &[0, 0, 1, 1, 0]) && objat(reader, reader.p + 5) {
        return Ok(Some(reader.p));
    }
    let Some(start) = reader.p.checked_sub(SHORT_BLOCK_LEAD) else {
        return Ok(None);
    };
    Ok((ver_or(reader, 99999) == EXTRUSION_OVERLAP_VERSION
        && reader.eq(start, &[0, 0, 1, 1, 0])
        && objat(reader, start + 5)
        && isclass(reader, start + 5, &["moSingleFaceRef_w"])?)
    .then_some(start))
}

fn drafted_block_start(reader: &Reader<'_>) -> Res<Option<usize>> {
    let mut found = None;
    for lead in [DRAFTED_BLOCK_LEAD, SHORT_BLOCK_LEAD] {
        let Some(start) = reader.p.checked_sub(lead) else {
            continue;
        };
        if lead == SHORT_BLOCK_LEAD
            && (ver_or(reader, 99999) != EXTRUSION_OVERLAP_VERSION
                || !reader.eq(start, &[0, 0, 1, 0])
                || !objat(reader, start + 40)
                || !isclass(reader, start + 40, &["moDisplayAngularDim_c"])?)
        {
            continue;
        }
        if reader.zeros(start, DRAFTED_BLOCK_LEAD)
            && reader.eq(start + 4, &[0, 1, 0, 0])
            && objat(reader, start + 40)
            && found.replace(start).is_some()
        {
            return Err(bad("ambiguous drafted extrusion block start"));
        }
    }
    Ok(found)
}

fn drafted_block_behind(reader: &mut Reader<'_>) -> Res<bool> {
    let Some(start) = drafted_block_start(reader)? else {
        return Ok(false);
    };
    reader.p = start;
    drafted_block(reader)?;
    Ok(true)
}

/// A 72-byte extrusion block that starts [`SHORT_BLOCK_LEAD`] bytes behind the reader or at the
/// reader and ends at an object: u32 `0x10000`, `00 01 00 00`, zero bytes, u32 `1` or `0` at +64
/// and four zero bytes. Moves the reader behind it and returns whether it was there.
fn short_block_behind(reader: &mut Reader<'_>) -> bool {
    for lead in SHORT_BLOCK_LEADS {
        let Some(start) = reader.p.checked_sub(lead) else {
            continue;
        };
        if short_block_at(reader, start) {
            reader.p = start + SHORT_BLOCK;
            return true;
        }
    }
    false
}

/// A 74-byte extrusion block at the reader that ends at an object: the 76-byte block without its
/// first two zero bytes. Moves the reader behind it and returns whether it was there.
fn block74_at(reader: &mut Reader<'_>) -> bool {
    let mut joined = vec![0, 0];
    joined.extend_from_slice(reader.slice(reader.p, BLOCK74));
    if is76_bytes(&joined) && objat(reader, reader.p + BLOCK74) {
        reader.p += BLOCK74;
        return true;
    }
    false
}

/// The block of an extrusion that ends at a vertex, at the reader: `00 00 01 00 00`, five zero
/// bytes, a little-endian u16, fourteen zero bytes, three i32 `-12345`, u32 `0`, a little-endian
/// u32 identifier, twelve zero bytes, the vertex as three f64, then the 74-byte block and an
/// object. Moves the reader behind it and returns whether it was there.
fn vertex_block_at(reader: &mut Reader<'_>) -> Res<bool> {
    let at = reader.p;
    if !(reader.eq(at, &[0, 0, 1, 0, 0])
        && reader.zeros(at + 5, 5)
        && reader.zeros(at + 12, 14)
        && (0..3).all(|i| reader.eq(at + 26 + 4 * i, &MINUS_12345))
        && reader.zeros(at + 38, 4)
        && reader.zeros(at + 46, 12))
    {
        return Ok(false);
    }
    let mut point = [0.0; 3];
    for (i, value) in point.iter_mut().enumerate() {
        *value = reader.pf64(at + VERTEX_POINT + 8 * i)?;
    }
    if !point.iter().all(|value| value.is_finite()) {
        return Ok(false);
    }
    let saved = reader.p;
    reader.p = at + VERTEX_POINT + 24;
    if block74_at(reader) {
        return Ok(true);
    }
    reader.p = saved;
    Ok(false)
}

/// Whether a 72-byte extrusion block that ends at an object starts at `start`.
fn short_block_at(reader: &Reader<'_>, start: usize) -> bool {
    reader.eq(start, &[0, 0, 1, 0])
        && reader.eq(start + 4, &[0, 1, 0, 0])
        && reader.zeros(start + 8, 56)
        && (reader.eq(start + 64, &[1, 0, 0, 0]) || reader.zeros(start + 64, 4))
        && reader.zeros(start + 68, 4)
        && objat(reader, start + SHORT_BLOCK)
}

/// `moCompSolidBody_c`, `moCompSurfaceBody_c`.
pub(crate) fn compsolid(r: &mut Reader<'_>) -> Res<V> {
    r.obj(Some(UCS))?;
    Ok(V::from(r.ptr(None)?))
}

/// `moPMarkRecord_c`, noted with the named object that holds it.
pub(crate) fn pmark(r: &mut Reader<'_>) -> Res<V> {
    let at = r.p;
    let owner = r.holder_name();
    let value = pmark_record(r)?;
    r.marks.push(MarkOwner {
        at,
        end: r.p,
        owner,
    });
    Ok(value)
}

/// The body of a `moPMarkRecord_c`.
fn pmark_record(r: &mut Reader<'_>) -> Res<V> {
    let big_x = r.u32()?;
    let f = r.u32()?;
    if f == 1 {
        let n = r.u32()?;
        let entries =
            usize::try_from(n).map_err(|_| bad("pmark entry count exceeds address space"))?;
        r.skip(6 * entries);
        r.expect_zeros(8, "pmark 8 zero")?;
        r.u32()?;
        r.u32()?;
        r.u32()?;
        r.expect_zeros(16, "pmark 16 zero")?;
        return Ok(V::List(vec![V::from("list"), V::from(big_x), V::from(n)]));
    }
    if f == 0 {
        return pmark_zero(r, big_x);
    }
    let one = r.u32()?;
    let b = r.u32()?;
    if one != 1 || !r.zeros(r.p, 16) {
        return Err(bad(format!("pmark flag {f}")));
    }
    r.expect_zeros(16, "pmark range 16 zero")?;
    r.u32()?;
    if r.zeros(r.p, 30) {
        r.skip(30);
    } else {
        let mut z = 0;
        while z < 30 && r.byte(r.p + z)? == 0 {
            z += 1;
        }
        z -= z % 2;
        let nh = if z >= 8 { r.pu32(r.p + z)? } else { 0 };
        if !(0 < nh && nh <= 64 && objat(r, r.p + z + 4)) {
            r.expect_zeros(30, "pmark range 30 zero")?;
        }
        r.skip(z);
    }
    let mut hops = 0_u32;
    let mut refs = 0_u32;
    // A part of `swVersion` 10000 can write the face list at once, with no hop and reference counts (EV-53).
    let counted = !isclass(r, r.p, &["suObList"])?;
    if counted {
        let k = r.u32()?;
        for _ in 0..k {
            r.ptr(None)?;
            hops += 1;
            if r.eq(r.p, &[0, 0, 0xff, 0xfe, 0xff]) {
                r.skip(2);
                r.cstring()?;
            }
        }
        let k = r.u16()?;
        for _ in 0..k {
            r.ptr(None)?;
            refs += 1;
        }
    }
    let n2 = if r.p + 20 <= r.len() {
        r.pu32(r.p + 16)?
    } else {
        0
    };
    if hops != 0 && r.zeros(r.p, 16) && 0 < n2 && n2 <= 64 && objat(r, r.p + 20) {
        r.skip(16);
        let k = r.u32()?;
        for _ in 0..k {
            r.ptr(None)?;
            hops += 1;
        }
        let k = r.u16()?;
        for _ in 0..k {
            r.ptr(None)?;
            refs += 1;
        }
    }
    if isclass(r, r.p, &["suObList"])? {
        r.ptr(None)?;
    } else if ver_or(r, 99999) >= 13000 {
        r.expect_zeros(6, "pmark range 6 zero")?;
    }
    Ok(V::List(vec![
        V::from("range"),
        V::from(big_x),
        V::from(f),
        V::from(b),
        V::from(hops),
        V::from(refs),
    ]))
}

/// `moPMarkRecord_c`'s zero form (flag 0).
fn pmark_zero(r: &mut Reader<'_>, big_x: u32) -> Res<V> {
    let z12 = r.slice(r.p, 12);
    if z12.len() < 12 || z12[4..] != [0; 8] {
        return Err(bad("pmark 32 zero"));
    }
    r.skip(12);
    for _ in 0..2 {
        let c1 = r.u32()?;
        if c1 > 64 {
            return Err(bad("pmark 32 zero"));
        }
        for _ in 0..c1 {
            r.u32()?;
            r.u32()?;
        }
        r.expect_zeros(4, "pmark list end 0")?;
    }
    r.expect_zeros(4, "pmark lists u32 0")?;
    let pid = r.u32()?;
    let w2 = r.pu16(r.p + 4)?;
    if r.pu16(r.p)? & 0x8000 == 0
        && r.pu32(r.p)? < 1_000_000
        && w2 & 0x8000 != 0
        && !r.ffs(r.p + 8, 4)
        && objat(r, r.p + 4)
    {
        r.u32()?;
    }
    let obj_kind: &str = if r.pu16(r.p)? & 0x8000 != 0 {
        let mut obj = r.ptr(None)?;
        r.u16()?;
        while r.eq(r.p, &FFFEFF)
            && r.pu16(r.p + 4 + 2 * usize::from(r.byte(r.p + 3)?))? & 0x8000 != 0
        {
            r.cstring()?;
            obj = r.ptr(None)?;
            r.u16()?;
        }
        if r.eq(r.p, &FFFEFF) {
            r.cstring()?;
        }
        obj.kind()
    } else {
        let n = r.u32()?;
        if n > 4096 {
            return Err(bad("pmark entry count"));
        }
        let width = if n != 0 && r.ffs(r.p + 4, 4) { 6 } else { 2 };
        for _ in 0..n {
            for _ in 0..width {
                r.u32()?;
            }
        }
        if n != 0 {
            r.expect_zeros(4, "pmark list u32 0")?;
        }
        "n"
    };
    let g = r.u32()?;
    if g == 0 {
        r.expect_zeros(14, "pmark 14 zero")?;
        return Ok(V::List(vec![
            V::from("zero"),
            V::from(big_x),
            V::from(pid),
            V::from(obj_kind),
        ]));
    }
    if (1..=16).contains(&g) {
        let mut guid = String::new();
        for _ in 0..g {
            r.u32()?;
            guid = r.cstring()?;
        }
        let mut z = 0;
        while z < 16 && r.byte(r.p + z)? == 0 {
            z += 1;
        }
        if z < 12 {
            return Err(bad("pmark guid zeros"));
        }
        r.skip(14);
        return Ok(V::List(vec![
            V::from("guid"),
            V::from(big_x),
            V::from(guid),
            V::None,
        ]));
    }
    Err(bad(format!("pmark g {g}")))
}

/// The lead of a fillet's end block: u32 `6` and a zero u16.
const FILLET_END_LEAD: [u8; 6] = [6, 0, 0, 0, 0, 0];
/// The offsets of the five u32 words of a fillet's end block.
const FILLET_END_WORDS: [usize; 5] = [6, 10, 14, 18, 22];
/// The first word of a fillet's end block.
const FILLET_END_FIRST_WORD: u32 = 0x5230;
/// The largest word of a fillet's end block.
const FILLET_END_WORD_MAX: u32 = 0xffff;
/// The length of a fillet's end block before its zero bytes.
const FILLET_END_HEAD: usize = 26;
/// The zero bytes that end a fillet's end block, at most.
const FILLET_END_ZEROS: usize = 14;
/// The fewest zero bytes that end a fillet's end block.
const FILLET_END_ZEROS_LEAST: usize = 13;

/// The length of the fillet end block at the reader: the lead, five words below 65536 of which
/// the first is [`FILLET_END_FIRST_WORD`], and 13 or 14 zero bytes, all of them when 14 stand.
fn fillet_end_len(r: &Reader<'_>) -> Option<usize> {
    let word = |at: usize| r.pu32(r.p + at).ok();
    if !r.eq(r.p, &FILLET_END_LEAD) || word(FILLET_END_WORDS[0]) != Some(FILLET_END_FIRST_WORD) {
        return None;
    }
    if !FILLET_END_WORDS
        .iter()
        .all(|&at| word(at).is_some_and(|value| value <= FILLET_END_WORD_MAX))
    {
        return None;
    }
    let zeros = r.p + FILLET_END_HEAD;
    if r.zeros(zeros, FILLET_END_ZEROS) {
        Some(FILLET_END_HEAD + FILLET_END_ZEROS)
    } else if r.zeros(zeros, FILLET_END_ZEROS_LEAST) {
        Some(FILLET_END_HEAD + FILLET_END_ZEROS_LEAST)
    } else {
        None
    }
}

const PMARK: &[&str] = &["moPMarkRecord_c"];
const SUOBLIST: &[&str] = &["suObList"];
const EF: &[&str] = &["moCompEdge_c", "moCompFace_c"];
const BLOB_MARK: [u8; 4] = [0x23, 0x1d, 0xd5, 0x71];

fn list(values: Vec<V>) -> V {
    V::List(values)
}

/// `b'\xff' * f + bytes(t)`.
fn zff_zero(f: usize, t: usize) -> Vec<u8> {
    let mut out = vec![0; 0];
    out.extend(std::iter::repeat_n(0xff, f));
    out.extend(std::iter::repeat_n(0, t));
    out
}

/// `bytes`.
fn zff_twelve(f: usize, t: usize) -> Vec<u8> {
    let mut out = vec![0; 12];
    out.extend(std::iter::repeat_n(0xff, f));
    out.extend(std::iter::repeat_n(0, t));
    out
}

fn ptrs(r: &mut Reader<'_>, n: usize) -> Res<Vec<Ptr>> {
    let mut out = Vec::new();
    for _ in 0..n {
        out.push(r.ptr(None)?);
    }
    Ok(out)
}

fn f64s(r: &mut Reader<'_>, n: usize) -> Res<Vec<V>> {
    let mut out = Vec::new();
    for _ in 0..n {
        out.push(V::from(r.f64()?));
    }
    Ok(out)
}

fn u32s(r: &mut Reader<'_>, n: u32) -> Res<Vec<V>> {
    let mut out = Vec::new();
    for _ in 0..n {
        out.push(V::from(r.u32()?));
    }
    Ok(out)
}

/// The display objects at the read position (`while isclass(r,r.p,DISPLAY)`).
fn displays(r: &mut Reader<'_>, dims: &mut Vec<Ptr>) -> Res<()> {
    while isclass(r, r.p, DISPLAY)? {
        dims.push(r.ptr(None)?);
    }
    Ok(())
}

/// The display dimensions that follow a sketch's tail object: each is a display object, and a favourite handle can
/// follow it. Returns how many display objects were read.
pub(crate) fn tail_displays(r: &mut Reader<'_>) -> Res<usize> {
    let mut count = 0;
    while isclass(r, r.p, DISPLAY)? {
        r.ptr(None)?;
        if isclass(r, r.p, &["moFavoriteHandle_c"])? {
            r.ptr(None)?;
        }
        count += 1;
    }
    Ok(count)
}

/// `hd.get('x') == 1`.
fn hd_x_is_1(hd: &V) -> bool {
    hd.get("x").as_int() == Some(1)
}

fn len_v(n: usize) -> Res<V> {
    let n = i64::try_from(n).map_err(|_| bad("count exceeds i64"))?;
    Ok(V::Int(n))
}

/// `moEndSpec_c`.
pub(crate) fn endspec(r: &mut Reader<'_>) -> Res<V> {
    r.skip(16);
    let typ = r.u32()?;
    let _v = r.u32()?;
    if matches!(typ, 0 | 5 | 6 | 9) {
        return Ok(list(vec![V::from("blind-ish"), V::from(typ)]));
    }
    if matches!(typ, 1 | 2) {
        r.skip(2);
        if is76(r, r.p) && is76(r, r.p + 76) {
            r.skip(76);
        }
        return Ok(list(vec![V::from("depth"), V::from(typ)]));
    }
    if typ == 4 && r.eq(r.p, &[0, 0, 0, 0, 1]) {
        r.skip(5);
        let n = r.u16()?;
        for _ in 0..n {
            r.ptr(None)?;
            sketch::support(r, 1)?;
        }
        let mut found = false;
        for l in [5_usize, 3] {
            if r.eq(r.p + l + 4, &[0x00, 0x01, 0x00, 0x00]) {
                r.skip(l);
                found = true;
                break;
            }
        }
        if !found {
            return Err(bad("up-to-surface tail"));
        }
        return Ok(list(vec![V::from("up-to-surface"), V::from(n)]));
    }
    if typ == 3 && r.zeros(r.p, 4) {
        r.skip(4);
        let rf = r.ptr(None)?;
        let class = rf.obj_class().map(str::to_owned);
        return Ok(list(vec![V::from("up-to-vertex"), V::from(class)]));
    }
    Err(bad(format!("endspec type {typ}")))
}

/// `moFromEndSpec_c`.
pub(crate) fn fromendspec(r: &mut Reader<'_>) -> Res<V> {
    if !r.zeros(r.p, 4) && objat(r, r.p + 4) {
        let t = r.u32()?;
        let _d = r.ptr(None)?;
        if t == 5 {
            r.u32()?;
            r.expect_zeros(12, "fromend offset 12 zero")?;
        } else if t == 1 && r.zeros(r.p, 10) {
            refblock(r)?;
            f64s(r, 4)?;
            r.expect_zeros(4, "fromend face u32 0")?;
            r.u32()?;
            r.u32()?;
            let tail = if ver_or(r, 99999) >= 16000 { 16 } else { 12 };
            let z = if r.zeros(r.p, 16) && objat(r, r.p + 16 + tail) && !objat(r, r.p + 20 + tail) {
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
        } else {
            return Err(bad("fromend form"));
        }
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
    Ok(V::from(off))
}

/// The bytes a display dimension writes before its identifier count.
const DISPLAY_HEAD: usize = 151;

/// The first `swVersion` whose display dimension writes [`DISPLAY_GAP`] bytes between its identifiers and its
/// string.
const DISPLAY_GAP_VERSION: u32 = 11000;

/// The first `swVersion` whose display dimension writes [`DISPLAY_GAP_LATE`] bytes between its identifiers and
/// its string.
const DISPLAY_GAP_LATE_VERSION: u32 = 14000;

/// The bytes a display dimension writes between its identifiers and its string, in a file whose `swVersion` is
/// below [`DISPLAY_GAP_VERSION`].
const DISPLAY_GAP_BEFORE_11000: usize = 105;

/// The bytes a display dimension writes between its identifiers and its string, in a file whose `swVersion` is
/// [`DISPLAY_GAP_VERSION`] or above and below [`DISPLAY_GAP_LATE_VERSION`].
const DISPLAY_GAP: usize = 109;

/// The bytes a display dimension writes between its identifiers and its string, in a file whose `swVersion` is
/// [`DISPLAY_GAP_LATE_VERSION`] or above.
const DISPLAY_GAP_LATE: usize = 261;

/// The display-dimension classes (`displaydim`).
pub(crate) fn displaydim(r: &mut Reader<'_>) -> Res<V> {
    r.favflag = None;
    r.skip(DISPLAY_HEAD);
    let k = r.u32()?;
    if k > 4096 {
        return Err(bad("display id count"));
    }
    let ids = u32s(r, k)?;
    let version = ver_or(r, 99999);
    r.skip(if version < DISPLAY_GAP_VERSION {
        DISPLAY_GAP_BEFORE_11000
    } else if version < DISPLAY_GAP_LATE_VERSION {
        DISPLAY_GAP
    } else {
        DISPLAY_GAP_LATE
    });
    if r.eq(r.p, &FFFEFF) {
        r.cstring()?;
    } else {
        return Err(bad("display dim: no string (pre-14000 form)"));
    }
    r.skip(132);
    r.ptr(None)?;
    r.ptr(None)?;
    if let Some(fp) = r.favflag.take() {
        if r.depth == 1 {
            // A top-level display dimension carries the view block after its handle.
            if !(r.pu32(fp)? == 0 && r.pu32(fp + 4)? == 8) {
                return Err(bad("display dim view prefix"));
            }
            let mut found = None;
            let mut j = fp;
            while j < fp + 600 && j + 4 < r.len() {
                let w = r.pu16(j)?;
                if w & 0x8000 != 0
                    && r.known
                        .get(&u32::from(w & 0x7fff))
                        .is_some_and(|c| DISPLAY.contains(&&**c))
                {
                    found = Some(j);
                    break;
                }
                j += 2;
            }
            let Some(j) = found else {
                return Err(bad("display dim view: no next display"));
            };
            r.jump(j)?;
        }
    } else if r.depth == 1 {
        // A top-level display dimension's placement data before the next object: an empty CString, u32 values and
        // zero bytes; the next object is the first class tag with a rule in the 64 bytes that follow. Numeric
        // placement data (f64 and u32 values, no CString) ends at the next display object within 128 bytes.
        let end = (r.p + 64).min(r.len());
        let has_marker = r.b[r.p.min(end)..end]
            .windows(3)
            .any(|w| w == [0xff, 0xfe, 0xff]);
        if has_marker {
            let mut j = r.p;
            while j < r.p + 64 && j + 4 < r.len() {
                let w = r.pu16(j)?;
                if w & 0x8000 != 0 {
                    if let Some(c) = r.known.get(&u32::from(w & 0x7fff)) {
                        if &**c != "moNodeName_c" && super::rule(c).is_some() {
                            r.jump(j)?;
                            break;
                        }
                    }
                }
                j += 1;
            }
        } else {
            let mut j = r.p;
            while j < r.p + 128 && j + 4 < r.len() {
                let w = r.pu16(j)?;
                if w & 0x8000 != 0
                    && r.known
                        .get(&u32::from(w & 0x7fff))
                        .is_some_and(|c| DISPLAY.contains(&&**c))
                {
                    r.jump(j)?;
                    break;
                }
                j += 1;
            }
        }
    }
    Ok(list(ids))
}

/// The first `swVersion` whose dimension handle writes sixteen `ff` bytes after its first 42 bytes.
const DIM_HANDLE_FF_VERSION: u32 = 11000;

/// The zero bytes that a dimension handle writes after its first 42 bytes in a file whose `swVersion` is below
/// [`DIM_HANDLE_FF_VERSION`], in place of the sixteen `ff` bytes and the bytes that follow them.
const DIM_HANDLE_ZEROS_BEFORE_11000: usize = 14;

/// `dimhandle_prefix`.
fn dimhandle_prefix(r: &mut Reader<'_>) -> Res<()> {
    r.skip(42);
    if ver_or(r, 99999) < DIM_HANDLE_FF_VERSION {
        r.expect_zeros(DIM_HANDLE_ZEROS_BEFORE_11000, "dim handle zero")?;
    } else {
        r.expect_bytes(&[0xff; 16], "dim handle ff")?;
        r.skip(20);
        if isver(r, r.p) {
            r.skip(4);
        }
        return dimhandle_tail(r);
    }
    dimhandle_sentinel(r)
}

fn dimhandle_tail(r: &mut Reader<'_>) -> Res<()> {
    r.skip(if ver_or(r, 99999) < 12000 {
        2
    } else if ver_or(r, 99999) < 13000 {
        10
    } else {
        14
    });
    dimhandle_sentinel(r)
}

fn dimhandle_sentinel(r: &mut Reader<'_>) -> Res<()> {
    r.expect_bytes(&[0x00, 0xff, 0xff, 0xff, 0xff], "dim handle -1")?;
    r.expect_zeros(6, "dim handle 6 zero")?;
    Ok(())
}

/// The class of the dimension handle that a spatial sketch writes for its dimensions.
pub(crate) const SPATIAL_DIM_HANDLE: &str = "moSkDimHandleValG2_c";

/// The u16 that precedes each operand object of a spatial dimension handle.
const SPATIAL_OPERAND_MARK: u16 = 13;

/// The operand objects of a spatial dimension handle.
const SPATIAL_OPERANDS: usize = 2;

/// The lengths of the block between the last operand of a spatial dimension handle and its first `CString`.
const SPATIAL_BLOCK_LENS: [usize; 2] = [16, 18];

/// Whether the bytes after a dimension handle's prefix have a spatial head and operand mark.
fn spatial_form(r: &Reader<'_>) -> bool {
    if r.eq(r.p + 12, &FFFEFF)
        || !matches!(r.pu32(r.p + spatial_head::FLAG), Ok(0 | 1))
        || !r.zeros(
            r.p + spatial_head::ZEROS,
            spatial_head::LEN - spatial_head::ZEROS,
        )
    {
        return false;
    }
    let at = r.p + spatial_head::LEN;
    matches!(r.pu16(at), Ok(SPATIAL_OPERAND_MARK))
        || (matches!(r.pu32(at), Ok(1)) && matches!(r.pu16(at + 4), Ok(SPATIAL_OPERAND_MARK)))
}

/// The part of a spatial dimension handle between its prefix and its first `CString`: the identifier, flag, zero bytes, an
/// optional u32 `1`, and the two operands, each a u16 `13` and an object pointer to a `moCompSketchEntHandle_c`, then a
/// block of 16 or 18 bytes.
fn spatial_operands(r: &mut Reader<'_>) -> Res<()> {
    r.u16()?;
    if !matches!(r.u32()?, 0 | 1) {
        return Err(bad("spatial dim handle flag"));
    }
    r.expect_zeros(
        spatial_head::LEN - spatial_head::ZEROS,
        "spatial dim handle zero",
    )?;
    if r.pu16(r.p)? != SPATIAL_OPERAND_MARK {
        r.expect_bytes(&1_u32.to_le_bytes(), "spatial dim handle 1")?;
    }
    for _ in 0..SPATIAL_OPERANDS {
        r.expect_bytes(
            &SPATIAL_OPERAND_MARK.to_le_bytes(),
            "spatial dim handle mark",
        )?;
        r.ptr(Some(&["moCompSketchEntHandle_c"]))?;
    }
    let lens: Vec<usize> = SPATIAL_BLOCK_LENS
        .into_iter()
        .filter(|len| r.eq(r.p + *len, &FFFEFF))
        .collect();
    if let [len] = lens.as_slice() {
        r.skip(*len);
        Ok(())
    } else {
        Err(bad("spatial dim handle block"))
    }
}

/// The sketch dimension handles (`skdimhandle`).
pub(crate) fn skdimhandle(r: &mut Reader<'_>) -> Res<V> {
    let c = r.last_class();
    dimhandle_prefix(r)?;
    if c.as_deref() == Some(SPATIAL_DIM_HANDLE) && spatial_form(r) {
        spatial_operands(r)?;
    } else {
        r.skip(12);
    }
    let mut strs = Vec::new();
    for _ in 0..4 {
        strs.push(V::from(r.cstring()?));
    }
    let count = c.as_deref().is_some_and(|c| {
        c == "moSkDimHandleLinearPattCnt_c" || c == "moSkDimHandleCircularPattCnt_c"
    });
    r.skip(if count { 282 } else { 310 });
    Ok(list(strs))
}

/// The placement block a back-referenced dimension carries: four
/// `CString`s, 234 or 262 bytes, a `CString`, 40 bytes, a `CString`.
fn placement(r: &mut Reader<'_>) -> Res<()> {
    for _ in 0..4 {
        r.cstring()?;
    }
    if !r.eq(r.p + 234, &FFFEFF) && !r.eq(r.p + 262, &FFFEFF) {
        let Some(at) = r.find(&FFFEFF, r.p, r.p + PLACEMENT_SHORT_MAX) else {
            return Err(bad("feature dim placement: no short block"));
        };
        let end = cstring_end(r, at)
            .and_then(|first| cstring_end(r, first))
            .and_then(|second| second.checked_add(12))
            .and_then(|tail| cstring_end(r, tail));
        if end.is_none_or(|end| end > r.len()) {
            return Err(bad("feature dim placement: short block strings"));
        }
        r.p = at;
        r.cstring()?;
        r.cstring()?;
        r.skip(12);
        r.cstring()?;
        return Ok(());
    }
    let short = r.eq(r.p + 234, &FFFEFF) && !r.eq(r.p + 262, &FFFEFF);
    r.skip(if short { 234 } else { 262 });
    r.cstring()?;
    r.skip(40);
    r.cstring()?;
    Ok(())
}

/// `moFeatureDimHandle_c`.
pub(crate) fn featdimhandle(r: &mut Reader<'_>) -> Res<V> {
    if ver_or(r, 0) >= DIM_HANDLE_FF_VERSION && isclass(r, r.p, &["moUnitComponent_c"])? {
        if let Some(value) = component_dimension_handle(r)? {
            return Ok(value);
        }
    }
    dimhandle_prefix(r)?;
    feature_dimension_value(r)
}

fn feature_dimension_value(r: &mut Reader<'_>) -> Res<V> {
    let d = r.ptr(None)?;
    if d.is_ref() && r.eq(r.p + 6, &FFFEFF) {
        r.skip(6);
        placement(r)?;
    }
    Ok(V::from(d))
}

fn component_dimension_handle(r: &mut Reader<'_>) -> Res<Option<V>> {
    let saved = r.snapshot();
    let result = (|| -> Res<V> {
        r.ptr(Some(&["moUnitComponent_c"]))?;
        dimhandle_tail(r)?;
        let pointer = r.ptr(None)?;
        if !pointer.is_ref() {
            return Err(bad("component dimension back-reference"));
        }
        r.skip(6);
        let mut end = r.p;
        for _ in 0..4 {
            end = cstring_end(r, end).ok_or_else(|| bad("component dimension strings"))?;
        }
        if !r.eq(end + 234, &FFFEFF) && !r.eq(end + 262, &FFFEFF) {
            return Err(bad("component dimension placement frame"));
        }
        placement(r)?;
        if !isclass(r, r.p, &["moFavoriteHandle_c"])? {
            return Err(bad("component dimension favourite boundary"));
        }
        Ok(V::from(pointer))
    })();
    match result {
        Ok(value) => {
            r.layout_assumptions.push(
                "feature dimension handle: assume the opening unit-component tag names an object"
                    .to_owned(),
            );
            Ok(Some(value))
        }
        Err(Stop::Refused(limit)) => Err(Stop::Refused(limit)),
        Err(_) => {
            r.restore(saved);
            Ok(None)
        }
    }
}

const REF_DIM_ZEROS: usize = ref_dim_prefix::FRAME_FLAG - ref_dim_prefix::ZEROS;

/// The first `swVersion` with an extra zero byte before the reference dimension frame flag.
const REF_DIM_EXTRA_ZERO_VERSION: u32 = 19000;

/// The zero bytes at the end of a `moRefDim2E_c` object.
const REF_DIM_END_ZEROS: usize = 9;

/// The little-endian bytes of the f64 `1`.
const F64_ONE: [u8; 8] = [0, 0, 0, 0, 0, 0, 0xf0, 0x3f];

/// `moRefDimHandle_c`: the dimension handle's prefix and a `moRefDim2E_c` object that the handle opens in place.
pub(crate) fn refdimhandle(r: &mut Reader<'_>) -> Res<V> {
    dimhandle_prefix(r)?;
    let dimension = r.ptr(Some(&["moRefDim2E_c"]))?;
    Ok(V::from(dimension))
}

pub(crate) fn refdim2e(r: &mut Reader<'_>) -> Res<V> {
    r.expect_bytes(&2_u32.to_le_bytes(), "reference dimension 2")?;
    let first = r.u32()?;
    let second = r.u32()?;
    let zeros = if ver_or(r, 0) >= REF_DIM_EXTRA_ZERO_VERSION {
        REF_DIM_ZEROS + 1
    } else {
        REF_DIM_ZEROS
    };
    r.expect_zeros(zeros, "reference dimension zero")?;
    let flag = r.u8()?;
    if flag > 1 {
        return Err(bad("reference dimension frame flag"));
    }
    let frame = f64s(r, if flag == 0 { 3 } else { 12 })?;
    r.expect_bytes(&F64_ONE, "reference dimension 1.0")?;
    r.expect_bytes(&[0, 1], "reference dimension flag")?;
    let direction = f64s(r, 3)?;
    r.expect_bytes(&[0], "reference dimension direction zero")?;
    r.expect_bytes(&[1], "reference dimension last flag")?;
    r.expect_zeros(REF_DIM_END_ZEROS, "reference dimension end zero")?;
    Ok(V::map([
        ("a", V::from(first)),
        ("b", V::from(second)),
        ("frame_flag", V::from(flag)),
        ("frame", list(frame)),
        ("direction", list(direction)),
    ]))
}

/// The feature dimensions (`ppdd`).
pub(crate) fn ppdd(r: &mut Reader<'_>) -> Res<V> {
    r.u32()?;
    r.st.core.featdim.push(true);
    let p = r.ptr(None);
    r.st.core.featdim.pop();
    let p = p?;
    if p.is_ref() {
        let Some(j) = r.find(&FFFEFF, r.p, r.p + 1200) else {
            return Err(bad("feature dim (back-reference): no placement"));
        };
        r.skip(j - r.p);
        placement(r)?;
    }
    Ok(V::from(p))
}

/// `favblock`: the length of a dimension's view block at `p`.
fn favblock(reader: &Reader<'_>, pos: usize) -> Option<usize> {
    let second = reader.b;
    if pos + 122 > second.len()
        || !(reader.zeros(pos, 4) || reader.eq(pos, &[1, 0, 0, 0]))
        || !reader.zeros(pos + 76, 8)
        || second[pos + 84] > 1
    {
        return None;
    }
    let count = if second[pos + 84] != 0 { 12 } else { 3 };
    let at = pos + 85 + 8 * count;
    if at + 13 > second.len()
        || reader.pf64(at).ok()? != 1.0
        || !reader.eq(at + 8, &[0, 1, 0, 0, 0])
    {
        return None;
    }
    Some(at + 13 - pos)
}

/// The first `swVersion` whose favourite handle writes a `CString` after its last 40 bytes.
const FAVOURITE_LAST_STRING_VERSION: u32 = 11000;

/// The flag bit of a favourite handle's word that announces the handle's view block.
const FAV_VIEW_BLOCK: u32 = 0x1_0000;

/// The distance from the end of a favourite handle's flag word to a display object that follows it directly, when the
/// handle's view block is not written.
const FAV_NEAR_DISPLAY: usize = 30;

/// The bytes a favourite handle writes after its third `CString`, before its flag word.
const FAV_BLOCK: usize = 40;

/// The bytes a favourite handle in the short form writes after its third `CString`, before its flag word, in a file
/// whose `swVersion` is below [`NAMED_STRING_VERSION`].
const FAV_SHORT_BLOCK: usize = 36;

/// The bytes between the string that the flag `0x80` announces and the next field, in a favourite handle in the short
/// form.
const FAV_SHORT_STRING_GAP: usize = 8;

const FAV_VIEW_STRING_GAP: usize = crate::layout::favourite_view_string_tail::LEN;

/// Whether the favourite handle being read has the short form: a file whose `swVersion` is below
/// [`NAMED_STRING_VERSION`] writes the handle of a sketch dimension's display in it, and writes any other handle in it
/// when the u32 that stands where the long form's block ends is not zero (that u32 is the flag word, or the class tag
/// of an object that follows the handle at once).
fn short_favourite(r: &Reader<'_>) -> bool {
    before_named_string(r)
        && (r.open.iter().any(|(class, _)| &**class == "sgSketch")
            || r.pu32(r.p + FAV_SHORT_BLOCK).is_ok_and(|word| word != 0))
}

/// `moFavoriteHandle_c`.
pub(crate) fn favhandle(r: &mut Reader<'_>) -> Res<V> {
    r.skip(206);
    let mut s = Vec::new();
    for _ in 0..4 {
        s.push(V::from(r.cstring()?));
    }
    r.skip(92);
    s.push(V::from(r.cstring()?));
    s.push(V::from(r.cstring()?));
    r.skip(12);
    s.push(V::from(r.cstring()?));
    let short_form = short_favourite(r);
    r.skip(if short_form {
        FAV_SHORT_BLOCK
    } else {
        FAV_BLOCK
    });
    if ver_or(r, 99999) >= FAVOURITE_LAST_STRING_VERSION {
        s.push(V::from(r.cstring()?));
    }
    if r.trace.len() > 1 && r.trace[r.trace.len() - 2].class.ends_with("PattCnt_c") {
        return Ok(list(s));
    }
    if objat(r, r.p) {
        return Ok(list(s));
    }
    if r.eq(r.p, &[0, 0]) && objat(r, r.p + 2) {
        r.skip(2);
        return Ok(list(s));
    }
    for l in [54_usize, 52, 50] {
        if r.zeros(r.p, l) && is76(r, r.p + l) {
            r.skip(l);
            return Ok(list(s));
        }
    }
    let fl = r.u32()?;
    if fl == 0 && r.p + 8 <= r.len() && r.pu32(r.p)? == 8 && r.pu32(r.p + 4)? == 0x0100_0000 {
        // A view block follows; a top-level display dimension consumes it (`displaydim`).
        r.favflag = Some(r.p - 4);
    }
    if (fl == 0 && objat(r, r.p)) || isclass(r, r.p, DISPLAY)? {
        return Ok(list(s));
    }
    if fl & FAV_VIEW_BLOCK != 0 && display_object_at(r, r.p + FAV_NEAR_DISPLAY)? {
        r.skip(FAV_NEAR_DISPLAY);
        return Ok(list(s));
    }
    if fl & 0x10080 == 0 && r.zeros(r.p, 6) && r.eq(r.p + 6, &FFFEFF) {
        let q = r.p;
        r.skip(6);
        s.push(V::from(r.cstring()?));
        if objat(r, r.p + 28) {
            r.skip(28);
            return Ok(list(s));
        }
        r.p = q;
    }
    let l = if ver_or(r, 99999) < 15000 && fl & 0x10080 == 0 {
        46
    } else {
        50
    };
    let short = if fl & 0x10080 == 0 && !objat(r, r.p + l) {
        [28_usize, 30].into_iter().find(|&k| objat(r, r.p + k))
    } else {
        None
    };
    // Files of `swVersion` 20000 write four more zero bytes before the next object.
    let later = (ver_or(r, 0) >= 20000
        && fl & 0x10080 == 0
        && !objat(r, r.p + l)
        && r.zeros(r.p + l, 4)
        && objat(r, r.p + l + 4))
    .then_some(l + 4);
    r.skip(short.or(later).unwrap_or(l));
    if fl & 0x10000 != 0 {
        r.skip(35);
        if fl & 1 != 0 && r.eq(r.p, &[0, 0, 0, 0, 0xff, 0xfe, 0xff]) {
            r.skip(4);
            s.push(V::from(r.cstring()?));
        }
    }
    if fl & 0x80 != 0 {
        r.skip(52);
        s.push(V::from(r.cstring()?));
        let mut l = if ver_or(r, 0) >= 16000 || r.ver.is_none() {
            18
        } else if (13000..14000).contains(&ver_or(r, 0)) {
            if r.zeros(r.p, 14) && !objat(r, r.p + 12) && objat(r, r.p + 14) {
                14
            } else {
                12
            }
        } else {
            14
        };
        if short_form {
            l = FAV_SHORT_STRING_GAP;
        } else if ver_or(r, 99999) < 12000 {
            for l2 in [12_usize, 13, 14] {
                if r.zeros(r.p, l2) && objat(r, r.p + l2) {
                    l = l2;
                    break;
                }
            }
        }
        if matches!(r.ver, Some(10000 | 11000))
            && fl & 0x8800 == 0x8800
            && r.zeros(r.p, FAV_VIEW_STRING_GAP)
            && favblock(r, r.p + l).is_none()
            && favblock(r, r.p + FAV_VIEW_STRING_GAP).is_some()
        {
            l = FAV_VIEW_STRING_GAP;
        }
        r.skip(l);
    }
    if fl & 0x8800 == 0x8800 {
        let Some(n) = favblock(r, r.p) else {
            return Err(bad("favourite handle view block"));
        };
        r.skip(n);
    }
    Ok(list(s))
}

/// `moBaseBody_c`: the feature, its body head, its `moPMarkRecord_c` and,
/// when present, a `CString`, a u32 and the name. The next object follows
/// directly.
pub(crate) fn basebody(r: &mut Reader<'_>) -> Res<V> {
    let (owner, mut properties) = basebody_head(r)?;
    let result = basebody_tail(r, &mut properties);
    if let Some(name) = owner {
        r.base_bodies.push(super::super::reader::BaseBody {
            lane: String::new(),
            name,
            properties,
            assumed: false,
            tail_unread: result.is_err(),
        });
    }
    result
}

pub(crate) fn basebody_head(
    r: &mut Reader<'_>,
) -> Res<(Option<String>, std::collections::BTreeMap<String, String>)> {
    feature(r, "moBaseBody_c")?;
    let owner = r.open.last().and_then(|(_, at)| r.names.get(at)).cloned();
    Ok((owner, basebody_head_fields(r)?))
}

pub(crate) fn basebody_head_fields(
    r: &mut Reader<'_>,
) -> Res<std::collections::BTreeMap<String, String>> {
    let head = bodyhead(r, "moBaseBody_c")?;
    let mut properties = std::collections::BTreeMap::new();
    for key in ["h", "n", "f", "m", "t", "g", "e", "x"] {
        if let Some(value) = head.get(key).as_int() {
            properties.insert(format!("BaseBodyHead_{key}"), value.to_string());
        }
    }
    if let V::Bytes(bytes) = head.get("XData") {
        properties.insert("BaseBodyHead_XData".into(), r.hex_bytes(bytes)?);
    }
    if let V::List(inputs) = head.get("N") {
        for (index, input) in inputs.iter().enumerate() {
            let reference = match input {
                V::Ptr(pointer) => match &**pointer {
                    Ptr::Null => Some(0),
                    Ptr::Ref { index, .. } => Some(*index),
                    Ptr::Obj { .. } => None,
                },
                _ => None,
            };
            if let Some(reference) = reference {
                properties.insert(format!("BaseBodyHead_N_Ref_{index}"), reference.to_string());
            }
            if let V::Ptr(pointer) = input {
                if let Ptr::Obj { class, value } = &**pointer {
                    if &**class == "moAtom_c" {
                        properties.insert(
                            format!("BaseBodyHead_N_Atom_Class_{index}"),
                            class.to_string(),
                        );
                        for key in ["header", "data"] {
                            if let V::Bytes(bytes) = value.get(key) {
                                properties.insert(
                                    format!("BaseBodyHead_N_Atom_{key}_{index}"),
                                    r.hex_bytes(bytes)?,
                                );
                            }
                        }
                    }
                }
            }
        }
    }
    if let V::List(values) = head.get("M") {
        for (index, value) in values.iter().enumerate() {
            if let Some(value) = value.as_int() {
                properties.insert(format!("BaseBodyHead_M_{index}"), value.to_string());
            }
        }
    }
    Ok(properties)
}

pub(crate) fn atom(r: &mut Reader<'_>) -> Res<V> {
    use crate::layout::{atom_compact_null_header as compact, atom_data};

    let header = if r.compact_base_body {
        let bytes = r.read_bytes(compact::LEN)?;
        if View::u16_le_at(&bytes, compact::NAME_TAG) != Some(0) {
            return Err(bad("compact atom name pointer is not null"));
        }
        bytes
    } else {
        let at = r.p;
        named(r)?;
        r.copy_bytes(at, r.p - at)?
    };
    let data = r.read_bytes(atom_data::LEN)?;
    Ok(V::map([
        ("header", V::Bytes(header)),
        ("data", V::Bytes(data)),
    ]))
}

pub(crate) fn basebody_tail(
    r: &mut Reader<'_>,
    properties: &mut std::collections::BTreeMap<String, String>,
) -> Res<V> {
    r.ptr(Some(PMARK))?;
    let mut nm = V::None;
    if r.eq(r.p, &FFFEFF) {
        properties.insert("BaseBodyTrailerText".into(), r.cstring()?);
        properties.insert("BaseBodyTrailerWord".into(), r.u32()?.to_string());
        let name = r.cstring()?;
        properties.insert("BaseBodyTrailerName".into(), name.clone());
        nm = V::from(name);
    }
    Ok(V::map([("name", nm)]))
}

/// The zero bytes before a fillet's or chamfer's lists.
fn lists_lead(r: &mut Reader<'_>) -> Res<()> {
    let mut z = 0;
    while z < 16 && r.byte(r.p + z)? == 0 {
        z += 1;
    }
    if 0 < z && z < 16 && isclass(r, r.p + z, SUOBLIST)? {
        r.skip(z);
    }
    Ok(())
}

/// `Fillet_c`.
pub(crate) fn fillet(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "Fillet_c")?;
    r.skip(58);
    r.ptr(Some(PMARK))?;
    lists_lead(r)?;
    let mut lists: Vec<Ptr> = Vec::new();
    loop {
        let w = r.pu16(r.p)?;
        let is_list = (w & 0x8000 != 0
            && w != 0xffff
            && r.known
                .get(&u32::from(w & 0x7fff))
                .is_some_and(|c| &**c == "suObList"))
            || (w == 0xffff && r.eq(r.p + 6, b"suObList"));
        if !is_list {
            if !lists.is_empty() && isclass(r, r.p, &["moCompFace_c"])? {
                lists.push(r.ptr(None)?);
                if r.eq(r.p, &[0, 0]) && isclass(r, r.p + 2, SUOBLIST)? {
                    r.skip(2);
                }
                continue;
            }
            break;
        }
        lists.push(r.ptr(None)?);
    }
    r.u32()?;
    r.u32()?;
    r.ptr(Some(SUOBLIST))?;
    r.expect_bytes(&[0, 0], "fillet u16 0")?;
    r.ptr(Some(SUOBLIST))?;
    loop {
        let w = r.pu16(r.p)?;
        if w < 256 && isclass(r, r.p + 2, EF)? {
            r.skip(2);
            continue;
        }
        if r.zeros(r.p, 62) && r.pu16(r.p + 62)? < 256 && isclass(r, r.p + 64, EF)? {
            r.skip(62);
            continue;
        }
        if isclass(r, r.p, EF)? {
            r.ptr(None)?;
            continue;
        }
        break;
    }
    let mut z = 0;
    while r.byte(r.p + z)? == 0 {
        z += 1;
    }
    if !r.ffs(r.p + z, 8) {
        return Err(bad("fillet ff block"));
    }
    r.skip(z + 8);
    if r.zeros(r.p, 4) && !r.zeros(r.p + 4, 4) {
        r.skip(8);
    } else {
        r.expect_zeros(8, "fillet 8 zero")?;
    }
    let k = r.u32()?;
    if k > 4096 {
        return Err(bad("fillet entry count"));
    }
    for _ in 0..k {
        r.u32()?;
        r.u32()?;
        r.f64()?;
        r.ptr(Some(EF))?;
        if r.zeros(r.p, 62) {
            r.skip(62);
        }
    }
    let Some(end) = fillet_end_len(r) else {
        return Err(bad("fillet end block"));
    };
    r.skip(end);
    Ok(n)
}

/// The most bytes from the end of a shell's mark record to the next named object.
const SHELL_TAIL_MAX: usize = 1200;

/// The most bytes from the end of a shell's thickness to its second placement block and from there to its
/// second face list.
const SHELL_LIST_MAX: usize = 400;

/// The most non-zero bytes between the second placement block of a shell and its second face list.
const SHELL_LIST_NONZERO_MAX: usize = 8;

/// The start of the first named object at or after `from` and before `from + limit`: a class tag, the name
/// object's class tag and a Unicode `CString`.
fn next_named_head(reader: &Reader<'_>, from: usize, limit: usize) -> Option<usize> {
    let end = from.checked_add(limit)?;
    (from.max(4)..end).find_map(|cursor| {
        if cursor + 8 >= reader.len() || !reader.eq(cursor, &[0xff, 0xfe, 0xff]) {
            return None;
        }
        let first = reader.pu16(cursor - 4).ok()?;
        let class = reader.pu16(cursor - 2).ok()?;
        (first & 0x8000 != 0
            && class & 0x8000 != 0
            && reader
                .known
                .get(&u32::from(class & 0x7fff))
                .is_some_and(|name| &**name == "moNodeName_c"))
        .then_some(cursor - 4)
    })
}

/// `moShell_c`: the feature, the 58 bytes and the mark record of a fillet (its `suObList` of faces included),
/// then a block whose fields are open (EV-53) and the thickness, a `moLengthParameter_c` shown as a feature
/// dimension. The block is framed by the thickness, the next named object.
pub(crate) fn shell(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moShell_c")?;
    r.skip(58);
    r.ptr(Some(PMARK))?;
    let Some(thickness) = next_named_head(r, r.p, SHELL_TAIL_MAX) else {
        return Err(bad("shell tail: no thickness"));
    };
    r.p = thickness;
    if !isclass(r, r.p, &["moLengthParameter_c"])? {
        return Err(bad("shell tail: thickness class"));
    }
    r.st.core.featdim.push(true);
    let parameter = r.ptr(None);
    r.st.core.featdim.pop();
    parameter?;
    let Some(second) = r.find(&FFFEFF, r.p, r.p + SHELL_LIST_MAX) else {
        return Err(bad("shell tail: no second placement block"));
    };
    r.p = second;
    placement(r)?;
    let Some(list) = (r.p..r.p + SHELL_LIST_MAX).find(|&at| {
        r.slice(r.p, at - r.p).iter().filter(|&&b| b != 0).count() <= SHELL_LIST_NONZERO_MAX
            && matches!(isclass(r, at, SUOBLIST), Ok(true))
    }) else {
        return Err(bad("shell tail: no second face list"));
    };
    r.p = list;
    r.ptr(Some(SUOBLIST))?;
    r.expect_bytes(&[0, 0], "shell list zero")?;
    Ok(n)
}

/// `Chamfer_c`.
pub(crate) fn chamfer(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "Fillet_c")?;
    r.skip(58);
    r.ptr(Some(PMARK))?;
    lists_lead(r)?;
    while isclass(r, r.p, SUOBLIST)? {
        r.ptr(None)?;
    }
    let mut dims = Vec::new();
    displays(r, &mut dims)?;
    if isclass(r, r.p, EF)? {
        let snapshot = r.snapshot();
        r.ptr(None)?;
        if !(r.eq(r.p, &[0, 0]) && isclass(r, r.p + 2, SUOBLIST)?) {
            r.restore(snapshot);
        }
    }
    if r.eq(r.p, &[0, 0]) && isclass(r, r.p + 2, SUOBLIST)? {
        r.skip(2);
        r.ptr(None)?;
        displays(r, &mut dims)?;
    }
    let pre = if r.eq(r.p, &[0, 0])
        && r.byte(r.p + 2)? <= 1
        && r.eq(r.p + 3, &[0x0a, 0x01])
        && objat(r, r.p + 5)
    {
        Some(5)
    } else if isclass(r, r.p, EF)? {
        Some(0)
    } else {
        None
    };
    if let Some(pre) = pre {
        r.skip(pre);
        r.ptr(None)?;
        r.expect_zeros(66, "chamfer 66 zero")?;
        r.expect_bytes(&[1, 0, 0, 0], "chamfer u32 1")?;
        if !r.eq(r.p, &[6, 0, 0, 0, 0, 0]) || !r.zeros(r.p + 26, 14) {
            return Err(bad("chamfer end block"));
        }
        r.skip(40);
        if r.zeros(r.p, 6) && objat(r, r.p + 6) {
            r.skip(6);
            return Ok(n);
        }
        r.expect_bytes(&[1, 0, 0, 0, 0, 1], "chamfer 1 0 1")?;
        if r.zeros(r.p, 4) && objat(r, r.p + 4) {
            r.skip(4);
        }
        return Ok(n);
    }
    Err(bad("chamfer form not read (EV-17)"))
}

/// The zero bytes that an `edgeRadiusObject_c` writes after its edge, before its byte `1`, in a file whose `swVersion`
/// is below [`NAMED_STRING_VERSION`]. A later file writes 66.
const RADIUS_ZEROS_BEFORE_10000: usize = 62;

/// `edgeRadiusObject_c`.
pub(crate) fn edgeradius(r: &mut Reader<'_>) -> Res<V> {
    let d = r.ptr(None)?;
    r.ptr(None)?;
    if r.zeros(r.p, 66) {
        r.skip(66);
    } else if before_named_string(r)
        && r.zeros(r.p, RADIUS_ZEROS_BEFORE_10000)
        && r.byte(r.p + RADIUS_ZEROS_BEFORE_10000)
            .is_ok_and(|byte| byte == 1)
    {
        r.skip(RADIUS_ZEROS_BEFORE_10000);
    } else {
        if !(r.byte(r.p)? == 0 && r.zeros(r.p + 5, 64)) {
            return Err(bad("radius 66 zero"));
        }
        r.skip(69);
    }
    if objat(r, r.p) && isclass(r, r.p, &["edgeRadiusObject_c"])? {
        return Ok(V::map([("dim", V::from(d)), ("n", V::Int(0))]));
    }
    if r.u8()? > 1 {
        return Err(bad("radius byte 1"));
    }
    r.ptr(Some(SUOBLIST))?;
    r.skip(58);
    let n = r.u32()?;
    for _ in 0..n {
        r.ptr(None)?;
    }
    Ok(V::map([("dim", V::from(d)), ("n", V::from(n))]))
}

/// `moSavedExtBody_c`.
pub(crate) fn savedext(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moSavedExtBody_c")?;
    bodyhead(r, "moSavedExtBody_c")?;
    r.ptr(Some(PMARK))?;
    r.expect_zeros(16, "saved body 16 zero")?;
    r.ptr(Some(&["moSolidRef_w"]))?;
    let k = r.u32()?;
    if k > 4096 {
        return Err(bad("saved body ids"));
    }
    u32s(r, k)?;
    r.expect_bytes(&zff_zero(4, 4), "saved body -1 0")?;
    r.u32()?;
    r.u32()?;
    r.u32()?;
    r.u32()?;
    ctx::xform(r)?;
    r.expect_zeros(10, "saved body 10 zero")?;
    u32s(r, 4)?;
    if isver(r, r.p) {
        r.skip(4);
    }
    r.expect_bytes(&zff_twelve(4, 4), "saved body -1")?;
    let count = r.u32()?;
    let mut bodies = 0_i64;
    for _ in 0..count {
        sketch::blob(r)?;
        bodies += 1;
    }
    if r.eq(r.p, &[1, 0]) {
        r.skip(2);
        r.ptr(None)?;
        f64s(r, 9)?;
        r.u32()?;
        f64s(r, 3)?;
        r.u32()?;
        if r.f64()? != 1.0 {
            return Err(bad("saved body scale"));
        }
        r.expect_zeros(55, "saved body 55 zero")?;
        let cfg = r.cstring()?;
        r.expect_zeros(4, "saved body 4 zero")?;
        // `r.b[r.p:] == bytes(4)`: exactly four zero bytes remain.
        if r.p <= r.len() && r.len() - r.p == 4 && r.zeros(r.p, 4) {
            r.skip(4);
        }
        return Ok(V::map([
            ("n", n),
            ("bodies", V::Int(bodies)),
            ("cfg", V::from(cfg)),
        ]));
    }
    Ok(V::map([("n", n), ("bodies", V::Int(bodies))]))
}

/// `moBlend_c`: a loft.
pub(crate) fn blend(r: &mut Reader<'_>) -> Res<V> {
    blend::read(r)
}

/// `moSolidRef_w`.
pub(crate) fn solidref(r: &mut Reader<'_>) -> Res<V> {
    Ok(V::from(r.ptr(None)?))
}

/// `moContextUnitComponent_c`.
pub(crate) fn ctxunit(r: &mut Reader<'_>) -> Res<V> {
    if r.u16()? != 2 {
        return Err(bad("context unit u16 2"));
    }
    r.u16()?;
    r.u32()?;
    let cfg = r.cstring()?;
    r.skip(44);
    r.expect_bytes(&[0xff; 16], "context unit ff")?;
    r.skip(20);
    if isver(r, r.p) {
        r.skip(4);
    }
    Ok(V::from(cfg))
}

/// `moThinSpec_c`.
pub(crate) fn thinspec(r: &mut Reader<'_>) -> Res<V> {
    r.ptr(None)?;
    r.ptr(None)?;
    r.u32()?;
    let th = r.f64()?;
    r.f64()?;
    r.skip(8);
    r.ptr(None)?;
    for z in [12_usize, 8, 10] {
        if r.zeros(r.p, z) && (z == 12 || objat(r, r.p + z)) {
            r.skip(z);
            return Ok(V::from(th));
        }
    }
    Err(bad("thin 12 zero"))
}

/// `moMBimport_c`.
pub(crate) fn mbimport(r: &mut Reader<'_>) -> Res<V> {
    feature(r, "moBaseBody_c")?;
    bodyhead(r, "moBaseBody_c")?;
    r.ptr(Some(PMARK))?;
    let name = r.cstring()?;
    let path = r.cstring()?;
    r.u32()?;
    let k = r.u32()?;
    let mut maps = 0_usize;
    for _ in 0..k {
        r.u32()?;
        r.ptr(Some(&["mbBodyImportIDMaps_c"]))?;
        maps += 1;
    }
    r.u32()?;
    r.u16()?;
    r.u16()?;
    r.expect_bytes(&[0, 0], "mbimport u16 0")?;
    let ft = r.u64()?;
    let fmt = r.cstring()?;
    let schema = r.cstring()?;
    r.expect_zeros(4, "mbimport u32 0")?;
    r.u32()?;
    r.expect_zeros(4, "mbimport u32 0 b")?;
    Ok(V::map([
        ("name", V::from(name)),
        ("path", V::from(path)),
        ("maps", len_v(maps)?),
        ("format", V::from(fmt)),
        ("schema", V::from(schema)),
        (
            "filetime",
            V::Int(i64::try_from(ft).map_err(|_| bad("FILETIME exceeds i64"))?),
        ),
    ]))
}

/// `mbBodyImportIDMaps_c`.
pub(crate) fn idmaps(reader: &mut Reader<'_>) -> Res<V> {
    let count = reader.u32()?;
    let mut out = Vec::new();
    for _ in 0..count {
        let span = reader.cstring()?;
        let first = reader.u32()?;
        let second = reader.u32()?;
        out.push(list(vec![V::from(span), V::from(first), V::from(second)]));
    }
    Ok(list(out))
}

/// The zero bytes a `moDimTolerance_c` writes after its last f64 triple, in a file whose `swVersion` is
/// [`NAMED_STRING_VERSION`] or above.
const TOLERANCE_ZEROS: usize = 6;

/// The zero bytes a `moDimTolerance_c` writes after its last f64 triple, in a file whose `swVersion` is
/// below [`NAMED_STRING_VERSION`].
const TOLERANCE_ZEROS_BEFORE_10000: usize = 2;

/// `moDimTolerance_c`.
pub(crate) fn dimtol(r: &mut Reader<'_>) -> Res<V> {
    let kind = r.u32()?;
    r.u32()?;
    let lo = r.f64()?;
    let hi = r.f64()?;
    r.u8()?;
    f64s(r, 3)?;
    r.cstring()?;
    r.cstring()?;
    r.u8()?;
    r.u32()?;
    r.u8()?;
    f64s(r, 3)?;
    let zeros = if before_named_string(r) {
        TOLERANCE_ZEROS_BEFORE_10000
    } else {
        TOLERANCE_ZEROS
    };
    r.expect_zeros(zeros, "tolerance zero bytes")?;
    if r.eq(r.p, &FFFEFF) {
        for _ in 0..3 {
            r.cstring()?;
        }
        r.expect_zeros(4, "tolerance u32 0")?;
    }
    Ok(V::map([
        ("kind", V::from(kind)),
        ("limits", list(vec![V::from(lo), V::from(hi)])),
    ]))
}

/// `moConstraintRefplaneInterfaceData_c`.
pub(crate) fn planeiface(r: &mut Reader<'_>) -> Res<V> {
    Ok(V::from(ptrs(r, 3)?))
}

/// The constraint-plane geometry classes (`planegeom`).
pub(crate) fn planegeom(r: &mut Reader<'_>) -> Res<V> {
    r.st.sk.set_mirror(true);
    let rf = r.ptr(None);
    r.st.sk.set_mirror(false);
    let rf = rf?;
    if !rf.is_null() && objat(r, r.p) {
        // A line reference whose slot ends at once: the next geometry object follows.
        return Ok(V::map([("ref", V::from(rf)), ("v", V::None)]));
    }
    let one0 = [1, 0, 0, 0, 0, 0, 0, 0];
    let mut z0 = 0;
    while z0 < 8 && r.byte(r.p + z0)? == 0 {
        z0 += 1;
    }
    if !r.eq(r.p + z0, &one0) {
        z0 = 0;
    }
    if rf.is_obj() && r.eq(r.p + z0, &one0) {
        r.skip(z0);
        r.skip(8);
        r.u32()?;
        let mut z = 0;
        while r.byte(r.p + z)? == 0 && z < 32 {
            z += 1;
        }
        r.skip(z);
        if r.eq(r.p, &M12345) {
            let mut m = M12345.to_vec();
            m.extend_from_slice(&[0; 4]);
            r.expect_bytes(&m, "plane geom -12345")?;
            r.u32()?;
            r.expect_bytes(&zff_twelve(4, 0), "plane geom -1")?;
        } else {
            // The shorter handle block: two i32 `-12345`, u32 `0`, the version word and eight zero bytes.
            let at = r.p;
            let shaped = r.eq(at, &M12345[..8])
                && r.zeros(at + short_handle::ZERO, 4)
                && r.zeros(
                    at + short_handle::VERSION + 4,
                    short_handle::LEN - short_handle::VERSION - 4,
                );
            if !shaped {
                return Err(bad("plane geom -12345"));
            }
            r.skip(short_handle::LEN);
        }
        f64s(r, 4)?;
        f64s(r, 6)?;
        let fl = r.u8()?;
        if fl > 1 {
            return Err(bad("plane geom flag"));
        }
        f64s(r, if fl != 0 { 12 } else { 3 })?;
        if r.f64()? != 1.0 {
            return Err(bad("plane geom scale"));
        }
        r.expect_zeros(21, "plane geom 21 zero")?;
    }
    if !rf.is_null() {
        r.expect_zeros(4, "plane geom u32 0")?;
    }
    let a = r.f64()?;
    let b = r.f64()?;
    r.expect_zeros(24, "plane geom 24 zero")?;
    if r.eq(r.p, &[0]) && objat(r, r.p + 1) && !objat(r, r.p) {
        r.skip(1);
    }
    Ok(V::map([
        ("ref", V::from(rf)),
        ("v", list(vec![V::from(a), V::from(b)])),
    ]))
}

/// `faceRadiusObject_c`.
pub(crate) fn faceradius(r: &mut Reader<'_>) -> Res<V> {
    let d = r.ptr(None)?;
    r.ptr(None)?;
    r.expect_bytes(&[0, 0, 1], "face radius 0 1")?;
    r.ptr(Some(SUOBLIST))?;
    r.skip(58);
    let n = r.u32()?;
    if n > 4096 {
        return Err(bad("face radius count"));
    }
    for _ in 0..n {
        r.ptr(None)?;
        r.ptr(None)?;
        r.ptr(None)?;
    }
    Ok(V::map([("dim", V::from(d)), ("n", V::from(n))]))
}

/// `isblob`: a compressed body's two lengths at `q` (`B == A - 5`).
fn isblob(r: &Reader<'_>, q: usize) -> Res<bool> {
    Ok(r.byte(q)? == 0
        && r.byte(q + 5)? == 0
        && i64::from(r.pu32(q + 6)?) == i64::from(r.pu32(q + 1)?) - 5)
}

/// The values of the u32 word that follows the block after a helix's u32 `6`.
const HELIX_FLAG_WORDS: [u32; 2] = [0, 1];

/// The bytes that open the table of range records a helix can carry in front of its display objects: a byte `1` and
/// u32 `2`.
const HELIX_TABLE_MARK: [u8; 5] = [1, 2, 0, 0, 0];

/// The head of a range record of that table: u32 `8`, u32 `16` and u32 `1`.
const HELIX_RECORD_HEAD: [u8; 12] = [8, 0, 0, 0, 16, 0, 0, 0, 1, 0, 0, 0];

/// The longest run of zero bytes that a helix writes before its display objects.
const HELIX_ZERO_RUN: usize = 200;

/// The u32 word that follows the 18-byte block of a helix: `0` or `1`.
fn helix_flag(reader: &mut Reader<'_>) -> Res<u32> {
    let word = reader.u32()?;
    if HELIX_FLAG_WORDS.contains(&word) {
        Ok(word)
    } else {
        Err(bad("helix u32 0 or 1"))
    }
}

/// Skips the zero bytes at the read position, up to [`HELIX_ZERO_RUN`].
fn skip_helix_zeros(reader: &mut Reader<'_>) -> Res<()> {
    let mut zeros = 0;
    while reader.byte(reader.p + zeros)? == 0 && zeros < HELIX_ZERO_RUN {
        zeros += 1;
    }
    reader.skip(zeros);
    Ok(())
}

/// The table of range records in front of a helix's display objects: [`HELIX_TABLE_MARK`] and records. A record is
/// [`HELIX_RECORD_HEAD`], a u32 count of `1` or `2` and that many f64. Returns the number of records, `0` where the
/// table is absent.
fn helix_table(reader: &mut Reader<'_>) -> Res<usize> {
    if !reader.eq(reader.p, &HELIX_TABLE_MARK)
        || !reader.eq(reader.p + HELIX_TABLE_MARK.len(), &HELIX_RECORD_HEAD)
    {
        return Ok(0);
    }
    reader.skip(HELIX_TABLE_MARK.len());
    let mut records = 0;
    while reader.eq(reader.p, &HELIX_RECORD_HEAD) {
        reader.skip(HELIX_RECORD_HEAD.len());
        let count = reader.u32()?;
        if !matches!(count, 1 | 2) {
            return Err(bad("helix table record"));
        }
        for _ in 0..count {
            reader.f64()?;
        }
        records += 1;
    }
    Ok(records)
}

/// `moHelix_c`.
pub(crate) fn helix(reader: &mut Reader<'_>) -> Res<V> {
    let count = feature(reader, "moHelix_c")?;
    reader.expect_bytes(&[0, 0], "helix u16 0")?;
    let found = reader.u16()?;
    ptrs(reader, usize::from(found))?;
    let mut length = 142;
    for found in std::iter::once(142_usize).chain((136..160).step_by(2)) {
        if isblob(reader, reader.p + found)? && reader.eq(reader.p + found + 10, &BLOB_MARK) {
            length = found;
            break;
        }
    }
    reader.skip(length);
    sketch::blob(reader)?;
    reader.expect_bytes(&[6, 0, 0, 0], "helix u32 6")?;
    reader.skip(18);
    let flag = helix_flag(reader)?;
    let value = f64s(reader, 5)?;
    skip_helix_zeros(reader)?;
    let records = helix_table(reader)?;
    if records != 0 {
        skip_helix_zeros(reader)?;
    }
    let mut dims = Vec::new();
    displays(reader, &mut dims)?;
    reader.expect_bytes(&[0], "helix u8 0")?;
    Ok(V::map([
        ("n", count),
        ("values", list(value)),
        ("flag", V::from(flag)),
        ("table", len_v(records)?),
        ("dims", len_v(dims.len())?),
    ]))
}

/// `moCutListFolder_c`.
pub(crate) fn cutlist(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moFtrFolder_c")?;
    let zeros = folder_zeros(r);
    r.expect_zeros(zeros, "cut list zero bytes")?;
    let bodies = r.ptr(Some(SUOBLIST))?;
    let mut items = Vec::new();
    loop {
        if at_cut_list_tail(r) {
            break;
        }
        let mut k = None;
        for q in r.p..r.p + 80 {
            if isclass(r, q, &["moCompFeature_c", "moCompSolidBody_c"])? {
                k = Some(q);
                break;
            }
        }
        let Some(k) = k else {
            if items.len() > 64 || !cut_item_properties(r)? {
                return Err(bad("cut list item"));
            }
            items.push(r.ptr(None)?);
            continue;
        };
        if !cut_item_lead(r, k)? || items.len() > 64 {
            return Err(bad("cut list item"));
        }
        r.jump(k)?;
        items.push(r.ptr(None)?);
    }
    let tail_word = r.pu32(r.p + cut_tail::WORD)?;
    r.skip(cut_tail::LEN);
    Ok(V::map([
        ("n", n),
        ("bodies", V::from(bodies)),
        ("items", V::from(items)),
        ("tail_word", V::from(tail_word)),
    ]))
}

/// The most identifiers a cut-list item's lead holds.
// resource-cap: MAX_CUT_ITEM_IDS = 1
const MAX_CUT_ITEM_IDS: u32 = 64;

/// The byte length of a u16.
const U16_LEN: usize = 2;

/// The byte length of a u32.
const U32_LEN: usize = 4;

/// The three u32 words after the identifiers of a cut-list item's lead.
const CUT_ITEM_TRIPLE_LEN: usize = 12;

/// Whether the bytes from the reader's position to the component of a cut-list item at `end` are the item's lead:
/// bytes that hold an i32 `-1`, or zero bytes, a u32 count *n*, *n* u32 identifiers, three u32 words, u32 `1` and
/// zero bytes. The three words are i32 `-1` and two u32 `0` in the lead's null form.
fn cut_item_lead(r: &Reader<'_>, end: usize) -> Res<bool> {
    if r.slice(r.p, end - r.p).windows(4).any(|w| w == [0xff; 4]) {
        return Ok(true);
    }
    let mut at = r.p;
    while at < end && r.byte(at)? == 0 {
        at += 1;
    }
    if at >= end {
        return Ok(false);
    }
    let count = r.pu32(at)?;
    if count == 0 || count > MAX_CUT_ITEM_IDS {
        return Ok(false);
    }
    let count = usize::try_from(count).map_err(|_| bad("cut list item count exceeds usize"))?;
    let one = at + U32_LEN + count * U32_LEN + CUT_ITEM_TRIPLE_LEN;
    let after = one + U32_LEN;
    Ok(after <= end && r.pu32(one)? == 1 && r.zeros(after, end - after))
}

/// The most properties a cut-list item's property list holds.
// resource-cap: MAX_CUT_ITEM_PROPERTIES = 2
const MAX_CUT_ITEM_PROPERTIES: u32 = 256;

/// The most zero bytes between a cut-list item's lead and its property count.
// resource-cap: MAX_CUT_ITEM_LEAD_ZEROS = 4
const MAX_CUT_ITEM_LEAD_ZEROS: usize = 64;

/// The `CString` values a cut-list property writes before its eight-byte word: name, type name and expression.
const CUT_PROPERTY_LEADING_STRINGS: usize = 3;

/// The u32 words a cut-list property writes after its value.
const CUT_PROPERTY_TRAILING_WORDS: usize = 3;

/// Reads the lead and the property list of a cut-list item that holds a property list and leaves the reader at the
/// item's component. The lead is as [`cut_item_lead`] reads it; zero bytes follow, then a u32 property count and,
/// for each property, three `CString` values (name, type name, expression), an eight-byte word, a `CString` value
/// and three u32 words. `false` when the bytes are not such a lead. A component that does not follow the list is
/// refused.
fn cut_item_properties(r: &mut Reader<'_>) -> Res<bool> {
    let mut at = r.p;
    while at < r.len() && r.byte(at)? == 0 {
        at += 1;
    }
    if at + U32_LEN > r.len() {
        return Ok(false);
    }
    let count = r.pu32(at)?;
    if count == 0 || count > MAX_CUT_ITEM_IDS {
        return Ok(false);
    }
    let count = usize::try_from(count).map_err(|_| bad("cut list item count exceeds usize"))?;
    let one = at + U32_LEN + count * U32_LEN + CUT_ITEM_TRIPLE_LEN;
    if one + U32_LEN > r.len() || r.pu32(one)? != 1 {
        return Ok(false);
    }
    let zeros_from = one + U32_LEN;
    let mut words = zeros_from;
    while words < zeros_from + MAX_CUT_ITEM_LEAD_ZEROS && words < r.len() && r.byte(words)? == 0 {
        words += 1;
    }
    if words + U32_LEN + FFFEFF.len() > r.len() {
        return Ok(false);
    }
    let properties = r.pu32(words)?;
    if properties == 0 || properties > MAX_CUT_ITEM_PROPERTIES || !r.eq(words + U32_LEN, &FFFEFF) {
        return Ok(false);
    }
    r.p = words + U32_LEN;
    for _ in 0..properties {
        for _ in 0..CUT_PROPERTY_LEADING_STRINGS {
            r.cstring()?;
        }
        r.u64()?;
        r.cstring()?;
        for _ in 0..CUT_PROPERTY_TRAILING_WORDS {
            r.u32()?;
        }
    }
    if !isclass(r, r.p, &["moCompFeature_c", "moCompSolidBody_c"])? {
        return Err(bad("cut list item component"));
    }
    Ok(true)
}

/// Whether the bytes at the reader's position are a cut-list folder's tail.
fn at_cut_list_tail(r: &Reader<'_>) -> bool {
    let at = |offset| r.p + offset;
    r.eq(at(cut_tail::ONE), &cut_tail::ONE_VALUE.to_le_bytes())
        && r.eq(
            at(cut_tail::MINUS_ONE),
            &cut_tail::MINUS_ONE_VALUE.to_le_bytes(),
        )
        && matches!(r.pu32(at(cut_tail::WORD)), Ok(2 | 3))
        && r.eq(at(cut_tail::ZEROS), &cut_tail::ZEROS_VALUE)
        && matches!(r.pu32(at(cut_tail::FLAG_AFTER_ZEROS)), Ok(0 | 1))
        && r.eq(
            at(cut_tail::ONE_LAST),
            &cut_tail::ONE_LAST_VALUE.to_le_bytes(),
        )
}

/// `moCutListSortOptions_c`.
pub(crate) fn cutlistsort(reader: &mut Reader<'_>) -> Res<V> {
    let first = reader.u32()?;
    let second = reader.u16()?;
    let class = reader.u16()?;
    // The last u16 is absent when the next object follows the class word at once.
    let distance = if objat(reader, reader.p) {
        None
    } else {
        Some(reader.u16()?)
    };
    Ok(list(vec![
        V::from(first),
        V::from(second),
        V::from(class),
        V::from(distance),
    ]))
}

/// The position of the first display object within `window` bytes of the reader's position.
fn display_within(r: &Reader<'_>, window: usize) -> Res<Option<usize>> {
    for q in r.p..r.p + window {
        if isclass(r, q, DISPLAY)? {
            return Ok(Some(q));
        }
    }
    Ok(None)
}

/// `upto` inside `sheetmetal`: bytes to the next display object, then
/// the display objects there.
fn upto(r: &mut Reader<'_>, lim: usize) -> Res<()> {
    let Some(k) = display_within(r, lim)? else {
        return Err(bad("sheet metal: no display object"));
    };
    r.jump(k)?;
    let mut d = Vec::new();
    displays(r, &mut d)?;
    Ok(())
}

/// Whether a group of a sheet-metal feature that a display object ends is left out: no display object lies within
/// `window` bytes of the reader's position and the next object follows there at once.
fn group_absent(r: &Reader<'_>, window: usize) -> Res<bool> {
    Ok(display_within(r, window)?.is_none() && objat(r, r.p))
}

/// The most groups of bytes, each followed by a display object, that end a sheet-metal feature. The first group is
/// always present.
const SHEET_METAL_END_GROUPS: usize = 2;

/// The flag word (`0` or `1`) and the u32 `0` after a sheet-metal feature's display objects.
fn sheet_metal_flags(r: &mut Reader<'_>) -> Res<()> {
    let flag = r.pu32(r.p + sheet_flags::FLAG)?;
    if flag > 1 || r.pu32(r.p + sheet_flags::ZERO)? != sheet_flags::ZERO_VALUE {
        return Err(bad("sheet metal flag words"));
    }
    r.skip(sheet_flags::LEN);
    Ok(())
}

/// `moTemplateSheetMetal_c`, `moSheetMetal_c`.
pub(crate) fn sheetmetal(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moTemplateSheetMetal_c")?;
    upto(r, 400)?;
    let Some(j) = r.find(&FFFEFF, r.p, r.p + 64) else {
        return Err(bad("sheet metal: no bend table"));
    };
    r.p = j;
    let table = r.cstring()?;
    let allowance = [r.u8()?, r.u8()?, r.u8()?, r.u8()?, r.u8()?];
    let mut d2 = Vec::new();
    displays(r, &mut d2)?;
    sheet_metal_flags(r)?;
    for _ in 0..4 {
        r.cstring()?;
    }
    for group in 0..SHEET_METAL_END_GROUPS {
        // A feature of three dimensions after the thickness writes one group, and the next object follows its
        // display object at once.
        if group > 0 && group_absent(r, 120)? {
            break;
        }
        upto(r, 120)?;
    }
    if let Some(name) = n.get("name").as_str() {
        r.sheet_allowances.push((name.to_owned(), allowance));
    }
    Ok(V::map([
        ("n", n),
        ("table", V::from(table)),
        ("allowance", V::Bytes(allowance.to_vec())),
    ]))
}

/// `moEdgeFlange_c`: the feature; its block's trailing block is framed by the next named object.
pub(crate) fn edgeflange(r: &mut Reader<'_>) -> Res<V> {
    feature(r, "moEdgeFlange_c")
}

/// `moSurfaceAxisData_c`.
pub(crate) fn surfaxis(r: &mut Reader<'_>) -> Res<V> {
    let v = f64s(r, 14)?;
    let rf = r.ptr(None)?;
    if rf.obj_class() == Some("moCylinderRef_w") {
        refgeo(r, "moCylinderRef_w")?;
    } else {
        return Err(bad(format!(
            "surface axis: reference {} {}",
            rf.kind(),
            rf.class().unwrap_or("")
        )));
    }
    Ok(list(v))
}

/// `moMirrorSolid_c`.
pub(crate) fn mirrorsolid(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moMirrorSolid_c")?;
    bodyhead(r, "moMirrorSolid_c")?;
    r.ptr(Some(PMARK))?;
    if !r.eq(r.p, &[0, 0, 1, 0, 0, 0, 1, 0, 0, 0]) || !r.eq(r.p + 34, &1.0_f64.to_le_bytes()) {
        return Err(bad("mirror body block"));
    }
    r.skip(60);
    let nb = r.u16()?;
    if nb > 64 {
        return Err(bad("mirror body count"));
    }
    for _ in 0..nb {
        r.ptr(None)?;
        let c = r.u32()?;
        if c > 64 {
            return Err(bad("mirror body id count"));
        }
        u32s(r, c)?;
        r.expect_bytes(&[0xff; 4], "mirror body -1")?;
        r.u32()?;
        r.u32()?;
    }
    r.expect_zeros(4, "mirror body u32 0")?;
    r.st.sk.set_mirror(true);
    let plane = r.ptr(None);
    r.st.sk.set_mirror(false);
    plane?;
    r.expect_zeros(4, "mirror body plane u32 0")?;
    r.ptr(Some(&["moMatrixIndexHelper_c"]))?;
    let c = r.u32()?;
    if c > 64 {
        return Err(bad("mirror body tail count"));
    }
    u32s(r, c)?;
    let mut tail = zff_zero(4, 8);
    tail.extend_from_slice(&[2, 0, 0, 0]);
    tail.extend_from_slice(&[0; 6]);
    tail.extend_from_slice(&[1, 1]);
    tail.extend_from_slice(&[0; 13]);
    r.expect_bytes(&tail, "mirror body tail")?;
    Ok(V::map([("n", n), ("bodies", V::from(nb))]))
}

/// `suUIntArray`.
pub(crate) fn uintarray(r: &mut Reader<'_>) -> Res<V> {
    let n = r.u32()?;
    if n > 65536 {
        return Err(bad("uint array count"));
    }
    Ok(list(u32s(r, n)?))
}

/// `moMatrixIndexHelper_c`.
pub(crate) fn matrixhelper(r: &mut Reader<'_>) -> Res<V> {
    let a = r.u16()?;
    let arr = r.ptr(Some(&["suUIntArray"]))?;
    let b = r.u32()?;
    let k = r.u16()?;
    if k > 64 {
        return Err(bad("matrix helper count"));
    }
    let objs = ptrs(r, usize::from(k))?;
    Ok(list(vec![
        V::from(a),
        V::from(arr),
        V::from(b),
        V::from(objs),
    ]))
}

/// `moHoleWzd_c`.
pub(crate) fn holewzd(reader: &mut Reader<'_>) -> Res<V> {
    let count_ = feature(reader, "moHoleWzd_c")?;
    let hd = bodyhead(reader, "moHoleWzd_c")?;
    if hd_x_is_1(&hd) {
        units(reader)?;
    }
    let word = reader.pu16(reader.p)?;
    if 0 < word && word < 64 && isclass(reader, reader.p + 2, &["moCompSolidBody_c"])? {
        let k = reader.u16()?;
        ptrs(reader, usize::from(k))?;
        let k = reader.u32()?;
        if k > 4096 {
            return Err(bad("hole body ids"));
        }
        u32s(reader, k)?;
        u32s(reader, 4)?;
    }
    reader.ptr(Some(PMARK))?;
    let data_header = hole_data::read_header(reader)?;
    reader.cstring()?;
    reader.cstring()?;
    reader.u32()?;
    reader.u32()?;
    reader.u32()?;
    let std = reader.cstring()?;
    let ftype = reader.cstring()?;
    let size = reader.cstring()?;
    f64s(reader, 5)?;
    reader.cstring()?;
    reader.u32()?;
    reader.u32()?;
    let desc = reader.cstring()?;
    reader.cstring()?;
    reader.u32()?;
    reader.u32()?;
    reader.cstring()?;
    reader.expect_zeros(4, "hole list u32 0")?;
    let n2 = reader.u32()?;
    if n2 > 4096 {
        return Err(bad("hole instance count"));
    }
    let mut inst = Vec::new();
    for _ in 0..n2 {
        let cursor = reader.u32()?;
        let x_value = reader.f64()?;
        inst.push(list(vec![V::from(cursor), V::from(x_value)]));
    }
    reader.expect_zeros(52, "hole 52 zero")?;
    reader.cstring()?;
    reader.expect_zeros(12, "hole 12 zero")?;
    let catalog_data = hole_data::read_catalog_tail(reader)?;
    reader.cstring()?;
    reader.cstring()?;
    reader.expect_zeros(4, "hole u32 0")?;
    reader.f64()?;
    if (reader.eq(reader.p, &[1, 0, 0, 0]) || reader.zeros(reader.p, 4))
        && reader.zeros(reader.p + 4, 12)
    {
        // 14000: the u32 before the zeros.
        reader.skip(4);
        reader.expect_zeros(12, "hole end 12 zero 14000")?;
    } else {
        reader.expect_zeros(12, "hole end 12 zero")?;
        reader.u32()?;
    }
    hole_data::finish(reader)?;
    Ok(V::map([
        ("n", count_),
        ("standard", V::from(std)),
        ("type", V::from(ftype)),
        ("size", V::from(size)),
        ("description", V::from(desc)),
        ("diameter", V::from(data_header.diameter)),
        ("header_native", V::Bytes(data_header.native.to_vec())),
        ("catalog_native", V::Bytes(catalog_data.to_vec())),
        ("instances", list(inst)),
    ]))
}

/// `moMoldSrfBodyFolder_c`.
pub(crate) fn moldfolder(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moMoldSrfBodyFolder_c")?;
    r.expect_zeros(12, "mold folder 12 zero")?;
    r.u32()?;
    Ok(n)
}

/// `moRefSurface_c`.
pub(crate) fn refsurface(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moRefSurface_c")?;
    let k = r.u16()?;
    if k > 4096 {
        return Err(bad("ref surface count"));
    }
    ptrs(r, usize::from(k))?;
    let k2 = r.u16()?;
    if k2 > 4096 {
        return Err(bad("ref surface edge count"));
    }
    ptrs(r, usize::from(k2))?;
    r.skip(62);
    r.ptr(Some(PMARK))?;
    if !r.zeros(r.p, 14) || !r.zeros(r.p + 18, 10) || !r.zeros(r.p + 36, 8) {
        return Err(bad("ref surface tail"));
    }
    r.skip(44);
    Ok(V::map([
        ("n", n),
        ("faces", V::from(k)),
        ("edges", V::from(k2)),
    ]))
}

/// The lengths of a bend's block, from its head to the end of its trailer.
const BEND_BLOCK_LENGTHS: [usize; 2] = [215, 287];

/// The values of the second word of the head of a bend's block: the head is u32 `0`, u32 `8` or `9` and u32
/// `0x01000000`.
const BEND_BLOCK_WORDS: [u8; 2] = [8, 9];

/// How far from the end of a bend's display objects its block trailer, or its next named object in the earlier form,
/// can lie.
const BEND_WINDOW: usize = 400;

/// How far from the last display object of a bend's later form its next named object can lie.
const BEND_TAIL_WINDOW: usize = 1024;

/// The offset of the two u32 identifiers in the block tail of the flange's feature-object block, from the end of the
/// block's +55 string.
const BEND_TAIL_IDS: usize = 46;

/// The bytes of the two identifiers.
const BEND_TAIL_IDS_LEN: usize = 8;

/// The bytes between the end of the flange's feature-object block and the first display object that follows a bend's
/// block in the later form: 142, or 130 in a hem's bend. The first gap is the one that is read when no display object
/// stands at either.
const BEND_FLANGE_GAPS: [usize; 2] = [142, 130];

/// How far from the position where a flange display object of a bend's later form ends, as its favourite handle's rule
/// reads it, the next display object's class can lie: the handle's view data follows its fields.
const BEND_DISPLAY_GAP: usize = 400;

/// The largest value of the word in a bend's block trailer.
const BEND_TRAILER_WORD_MAX: u32 = 1;

/// The axes of a bend table: the thickness, the radius and the angle.
const BEND_TABLE_AXES: usize = 3;

/// The width of an f64 value.
const F64_WIDTH: usize = 8;

/// The four empty `CString` values that follow the values of a bend table.
const BEND_TABLE_STRINGS: [u8; 16] = [
    0xff, 0xfe, 0xff, 0x00, 0xff, 0xfe, 0xff, 0x00, 0xff, 0xfe, 0xff, 0x00, 0xff, 0xfe, 0xff, 0x00,
];

/// The zero bytes between the empty `CString` values of a bend table and its `moCompFeature_c` object.
const BEND_TABLE_ZEROS: usize = 24;

/// The classes of the object that follows the values of a bend table.
const BEND_TABLE_COMPONENT: &[&str] = &["moCompFeature_c", "moCompSheetmetalFeat_c"];

/// The first `swVersion` whose edge objects of a flange end in u32 `0`.
const FLANGE_EDGE_WORD_VERSION: u32 = 18000;

/// The class of the edge objects of a flange.
const FLANGE_EDGE_CLASS: &str = "moMultiEdgeFlangeDataPerEdge_c";

/// The bytes of a display object's lead after its sixteen zero bytes: two `ff` bytes, u16 `0`, u8 `3` and four `ff`
/// bytes.
const DISPLAY_LEAD_MARKS: [u8; display_lead::LEN - display_lead::MARKS] =
    [0xff, 0xff, 0x00, 0x00, 0x03, 0xff, 0xff, 0xff, 0xff];

/// The bytes that must lie after the start of a probed display object, as in the search for a display object.
const DISPLAY_PROBE: usize = 8;

/// The longest class name that a class declaration read ahead can hold.
const LONGEST_DECLARED_NAME: usize = 64;

/// The bytes between the end of a named object's name `CString` and its u32 object identifier.
const NAME_TO_OBJECT_ID: usize = 8;

/// Whether a bend's block trailer starts at `at`.
fn bend_trailer_at(reader: &Reader<'_>, at: usize) -> bool {
    reader.eq(
        at + bend_trailer::SCALE,
        &bend_trailer::SCALE_VALUE.to_le_bytes(),
    ) && reader.eq(at + bend_trailer::FLAG, &[bend_trailer::FLAG_VALUE])
        && reader.ffs(
            at + bend_trailer::MINUS_ONES,
            bend_trailer::ONE_FIRST - bend_trailer::MINUS_ONES,
        )
        && reader.eq(
            at + bend_trailer::ONE_FIRST,
            &bend_trailer::ONE_FIRST_VALUE.to_le_bytes(),
        )
        && reader.eq(
            at + bend_trailer::ONE_SECOND,
            &bend_trailer::ONE_SECOND_VALUE.to_le_bytes(),
        )
        && reader.zeros(
            at + bend_trailer::ZEROS,
            bend_trailer::WORD - bend_trailer::ZEROS,
        )
        && reader
            .pu32(at + bend_trailer::WORD)
            .is_ok_and(|word| word <= BEND_TRAILER_WORD_MAX)
        && reader.ffs(
            at + bend_trailer::END_MARKS,
            bend_trailer::LEN - bend_trailer::END_MARKS,
        )
}

/// The end of the block trailer that starts within [`BEND_WINDOW`] bytes of `from`.
fn bend_trailer_end(reader: &Reader<'_>, from: usize) -> Option<usize> {
    (from..from + BEND_WINDOW)
        .find(|&at| bend_trailer_at(reader, at))
        .map(|at| at + bend_trailer::LEN)
}

/// Whether the head of a bend's block starts at `at`.
fn bend_block_headed(reader: &Reader<'_>, at: usize) -> bool {
    BEND_BLOCK_WORDS
        .iter()
        .any(|&word| reader.eq(at, &[0, 0, 0, 0, word, 0, 0, 0, 0, 0, 0, 1]))
}

/// The end of the flange's feature-object block in the later form of a bend: the block's trailer lies within the
/// window and its head lies 215 or 287 bytes before the trailer's end; the flange's feature-object block follows (zero
/// bytes, a fixed run and the block tail) and ends [`BLOCK_END`] bytes after its +55 string.
fn bend_flange_block_end(reader: &Reader<'_>, from: usize) -> Res<Option<usize>> {
    let Some(trailer_end) = bend_trailer_end(reader, from) else {
        return Ok(None);
    };
    let headed = BEND_BLOCK_LENGTHS.iter().any(|&len| {
        trailer_end
            .checked_sub(len)
            .is_some_and(|at| bend_block_headed(reader, at))
    });
    let lead_zeros = flange_lead::BODY - flange_lead::ZEROS;
    if !headed || !reader.zeros(trailer_end + flange_lead::ZEROS, lead_zeros) {
        return Ok(None);
    }
    let Some(string_end) = tailat(reader, trailer_end + flange_lead::LEN)? else {
        return Ok(None);
    };
    Ok(Some(string_end + BLOCK_END))
}

/// Where the first display object begins after the flange's feature-object block that ends at `block_end`: at one of
/// [`BEND_FLANGE_GAPS`] bytes after it.
fn bend_displays_start(reader: &Reader<'_>, block_end: usize) -> Res<usize> {
    for gap in BEND_FLANGE_GAPS {
        if display_object_within(reader, block_end + gap)? {
            return Ok(block_end + gap);
        }
    }
    Ok(block_end + BEND_FLANGE_GAPS[0])
}

/// The end of the flange's feature-object block and the start of the first display object after a bend's block in the
/// later form ([`bend_flange_block_end`], [`bend_displays_start`]).
fn bend_displays_at(reader: &Reader<'_>, from: usize) -> Res<Option<(usize, usize)>> {
    let Some(block_end) = bend_flange_block_end(reader, from)? else {
        return Ok(None);
    };
    Ok(Some((block_end, bend_displays_start(reader, block_end)?)))
}

/// The start of the class declaration (`ff ff`, a u16, the u16 name length and the name) that ends at `end`.
fn declared_class_start(reader: &Reader<'_>, end: usize) -> Res<Option<usize>> {
    for len in 1..=LONGEST_DECLARED_NAME {
        let Some(start) = end.checked_sub(len + 6) else {
            break;
        };
        if reader.pu16(start)? == 0xffff
            && usize::from(reader.pu16(start + 4)?) == len
            && reader
                .slice(start + 6, len)
                .iter()
                .all(|&byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            return Ok(Some(start));
        }
    }
    Ok(None)
}

/// The start of the named object whose name `CString` starts at `cursor`: the object's class tag, the tag of
/// `moNodeName_c`, then the `CString`. With `declared`, the class can also be a class declaration.
fn named_object_start(reader: &Reader<'_>, cursor: usize, declared: bool) -> Res<Option<usize>> {
    if !reader.eq(cursor, &FFFEFF) {
        return Ok(None);
    }
    let (Some(first_at), Some(node_at)) = (cursor.checked_sub(4), cursor.checked_sub(2)) else {
        return Ok(None);
    };
    let node = reader.pu16(node_at)?;
    if node & 0x8000 == 0
        || reader
            .known
            .get(&u32::from(node & 0x7fff))
            .is_none_or(|class| &**class != "moNodeName_c")
    {
        return Ok(None);
    }
    if reader.pu16(first_at)? & 0x8000 != 0 {
        return Ok(Some(first_at));
    }
    if declared {
        return declared_class_start(reader, node_at);
    }
    Ok(None)
}

/// Whether the named object whose name `CString` starts at `cursor` has an object identifier other than
/// `0xffffffff`, the identifier of a dimension's parameter object.
fn named_object_has_id(reader: &Reader<'_>, cursor: usize) -> bool {
    let Ok(length) = reader.byte(cursor + 3) else {
        return false;
    };
    length != 0xff
        && reader
            .pu32(cursor + 4 + 2 * usize::from(length) + NAME_TO_OBJECT_ID)
            .is_ok_and(|id| id != u32::MAX)
}

/// The start of the first named object in the `window` bytes from `from`. With `declared`, a class declaration can open
/// the object and its identifier must not be the one of a parameter object.
fn next_named_object(
    reader: &Reader<'_>,
    from: usize,
    window: usize,
    declared: bool,
) -> Res<Option<usize>> {
    let mut cursor = from;
    while cursor < from + window && cursor + 8 < reader.len() {
        if let Some(start) = named_object_start(reader, cursor, declared)? {
            if !declared || named_object_has_id(reader, cursor) {
                return Ok(Some(start));
            }
        }
        cursor += 1;
    }
    Ok(None)
}

/// Whether a display object's class (a class tag or a class declaration) starts at `at` and its lead follows the class:
/// sixteen zero bytes and the marks of [`DISPLAY_LEAD_MARKS`].
fn display_object_at(reader: &Reader<'_>, at: usize) -> Res<bool> {
    if !isclass(reader, at, DISPLAY)? {
        return Ok(false);
    }
    let lead = if reader.pu16(at)? == 0xffff {
        at + 6 + usize::from(reader.pu16(at + 4)?)
    } else {
        at + 2
    };
    Ok(reader.zeros(
        lead + display_lead::ZEROS,
        display_lead::MARKS - display_lead::ZEROS,
    ) && reader.eq(lead + display_lead::MARKS, &DISPLAY_LEAD_MARKS))
}

/// The start of the first display object within the `window` bytes from `from`.
fn next_display_object(reader: &Reader<'_>, from: usize, window: usize) -> Res<Option<usize>> {
    let mut cursor = from;
    while cursor < from + window && cursor + 8 < reader.len() {
        if display_object_at(reader, cursor)? {
            return Ok(Some(cursor));
        }
        cursor += 1;
    }
    Ok(None)
}

/// The end of the `CString` that starts at `at`, or `None` where none starts there.
fn cstring_end(reader: &Reader<'_>, at: usize) -> Option<usize> {
    if !reader.eq(at, &FFFEFF) {
        return None;
    }
    let length_at = at + FFFEFF.len();
    let short = reader.byte(length_at).ok()?;
    let (start, units) = if short == 0xff {
        (
            length_at + 1 + U16_LEN,
            usize::from(reader.pu16(length_at + 1).ok()?),
        )
    } else {
        (length_at + 1, usize::from(short))
    };
    start.checked_add(units.checked_mul(U16_LEN)?)
}

/// Whether a display object starts at `at`, where `at` can lie at the end of the stream.
fn display_object_within(reader: &Reader<'_>, at: usize) -> Res<bool> {
    if at + DISPLAY_PROBE >= reader.len() {
        return Ok(false);
    }
    display_object_at(reader, at)
}

/// The first part of a bend table that starts at `at`: u16 `0`, u8 `1`, three axes, the `CString` of the bend table
/// file's path, u32 `3` and u8 `1`. Returns the end of the part and the number of the values of the table's second
/// part, one for each combination of one value of each axis.
fn bend_table_axes(reader: &Reader<'_>, at: usize) -> Option<(usize, usize)> {
    if !(reader.eq(
        at + table_axes_lead::ZERO,
        &table_axes_lead::ZERO_VALUE.to_le_bytes(),
    ) && reader.eq(at + table_axes_lead::ONE, &[table_axes_lead::ONE_VALUE]))
    {
        return None;
    }
    let mut cursor = at + table_axes_lead::LEN;
    let mut cells = 1_usize;
    for _ in 0..BEND_TABLE_AXES {
        if !(reader.eq(
            cursor + table_axis::ELEMENT_SIZE,
            &table_axis::ELEMENT_SIZE_VALUE.to_le_bytes(),
        ) && reader.eq(
            cursor + table_axis::KIND,
            &table_axis::KIND_VALUE.to_le_bytes(),
        ) && reader.eq(
            cursor + table_axis::ONE,
            &table_axis::ONE_VALUE.to_le_bytes(),
        )) {
            return None;
        }
        let count = usize::try_from(reader.pu32(cursor + table_axis::COUNT).ok()?).ok()?;
        cells = cells.checked_mul(count)?;
        cursor = cursor
            .checked_add(table_axis::LEN)?
            .checked_add(count.checked_mul(F64_WIDTH)?)?;
        if cursor >= reader.len() {
            return None;
        }
    }
    let end = cstring_end(reader, cursor)?;
    (reader.eq(
        end + table_axes_end::AXIS_COUNT,
        &table_axes_end::AXIS_COUNT_VALUE.to_le_bytes(),
    ) && reader.eq(end + table_axes_end::ONE, &[table_axes_end::ONE_VALUE]))
    .then_some((end + table_axes_end::LEN, cells))
}

/// Reads the second part of a bend table at the reader, where the table's first part stated `cells` values: u32 `1`,
/// u32 `0`, the values, four empty `CString` values, 24 zero bytes, a `moCompFeature_c` object and an 18-byte tail.
/// Returns `false` and reads nothing where the bytes at the reader are not that part.
fn bend_table_values(reader: &mut Reader<'_>, cells: usize) -> Res<bool> {
    let at = reader.p;
    if !(reader.eq(
        at + table_values::ONE,
        &table_values::ONE_VALUE.to_le_bytes(),
    ) && reader.eq(
        at + table_values::ZERO,
        &table_values::ZERO_VALUE.to_le_bytes(),
    )) {
        return Ok(false);
    }
    let Some(strings_at) = cells
        .checked_mul(F64_WIDTH)
        .and_then(|values| at.checked_add(table_values::LEN)?.checked_add(values))
        .filter(|&strings_at| strings_at < reader.len())
    else {
        return Ok(false);
    };
    let component_at = strings_at + BEND_TABLE_STRINGS.len() + BEND_TABLE_ZEROS;
    if !reader.eq(strings_at, &BEND_TABLE_STRINGS)
        || !reader.zeros(strings_at + BEND_TABLE_STRINGS.len(), BEND_TABLE_ZEROS)
        || component_at + DISPLAY_PROBE >= reader.len()
        || !isclass(reader, component_at, BEND_TABLE_COMPONENT)?
    {
        return Ok(false);
    }
    reader.skip(component_at - at);
    reader.ptr(Some(BEND_TABLE_COMPONENT))?;
    let tail = reader.p;
    if !(reader.zeros(tail, table_tail::ONE_FIRST)
        && reader.eq(
            tail + table_tail::ONE_FIRST,
            &table_tail::ONE_FIRST_VALUE.to_le_bytes(),
        )
        && reader.eq(
            tail + table_tail::ONE_SECOND,
            &table_tail::ONE_SECOND_VALUE.to_le_bytes(),
        ))
    {
        return Err(bad("bend table tail"));
    }
    reader.skip(table_tail::LEN);
    Ok(true)
}

/// Reads the edge data of a flange at the reader: 18 zero bytes, a u16 count of edges and that many
/// `moMultiEdgeFlangeDataPerEdge_c` objects. Returns `true` where a display object follows the last edge object at
/// once. Returns `false` and reads nothing where the bytes at the reader are not edge data or no display object
/// follows it.
fn flange_edge_data(reader: &mut Reader<'_>) -> Res<bool> {
    let at = reader.p;
    if !reader.zeros(at, edge_lead::COUNT) {
        return Ok(false);
    }
    let Ok(count) = reader.pu16(at + edge_lead::COUNT) else {
        return Ok(false);
    };
    if count == 0
        || at + edge_lead::LEN + DISPLAY_PROBE >= reader.len()
        || !isclass(reader, at + edge_lead::LEN, &[FLANGE_EDGE_CLASS])?
    {
        return Ok(false);
    }
    let snapshot = reader.snapshot();
    reader.skip(edge_lead::LEN);
    for _ in 0..count {
        if reader.ptr(Some(&[FLANGE_EDGE_CLASS])).is_err() {
            reader.restore(snapshot);
            return Ok(false);
        }
    }
    if display_object_within(reader, reader.p)? {
        Ok(true)
    } else {
        reader.restore(snapshot);
        Ok(false)
    }
}

/// `moMultiEdgeFlangeDataPerEdge_c`: a u16 back-reference, a `moCompEdge_c` object, 66 zero bytes, a
/// `moLinearEdgeGeom_c` object and, in a file of [`FLANGE_EDGE_WORD_VERSION`] or later, u32 `0`. The pointer to the
/// geometry is null in some objects; the bytes that follow such an object are open (DR-1178).
pub(crate) fn flange_edge(reader: &mut Reader<'_>) -> Res<V> {
    if !reader.ptr(None)?.is_ref() {
        return Err(bad("flange edge: no back-reference"));
    }
    reader.ptr(Some(&["moCompEdge_c"]))?;
    reader.expect_zeros(edge_zeros::LEN, "flange edge zeros")?;
    let geometry = reader.ptr(Some(&["moLinearEdgeGeom_c"]))?;
    if ver_or(reader, 0) >= FLANGE_EDGE_WORD_VERSION {
        reader.expect_zeros(U32_LEN, "flange edge end word")?;
    }
    Ok(V::from(geometry))
}

/// `moLinearEdgeGeom_c`: u32 `0` and fifteen f64 values, whose fields are open (DR-1178).
pub(crate) fn linear_edge_geometry(reader: &mut Reader<'_>) -> Res<V> {
    reader.expect_bytes(
        &edge_geometry::ZERO_VALUE.to_le_bytes(),
        "linear edge geometry zero",
    )?;
    reader.skip(edge_geometry::LEN - U32_LEN);
    if reader.p > reader.len() {
        return Err(Stop::End(reader.p));
    }
    Ok(V::None)
}

/// Reads the display objects of the flange that follow a bend's block. A display object at this depth leaves its
/// favourite handle's view data unread, so the position after one display object is not the next display object's
/// class. A bend table that the flange's radius uses lies among the display objects in two parts
/// ([`bend_table_axes`], [`bend_table_values`]), and the flange's edge data can lie before the last display objects
/// ([`flange_edge_data`]); each ends where a display object begins. The class of any other next display object is
/// the first display object within [`BEND_DISPLAY_GAP`] bytes, unless a named object lies first. A hem's edge data
/// lies between the flange's display objects and the last ones: where no named object lies within
/// [`BEND_TAIL_WINDOW`] bytes, the first display object within that distance is the next one.
fn flange_displays(reader: &mut Reader<'_>, dims: &mut Vec<Ptr>) -> Res<()> {
    let mut table_cells = None;
    loop {
        displays(reader, dims)?;
        if let Some((end, cells)) = bend_table_axes(reader, reader.p) {
            if display_object_within(reader, end)? {
                table_cells = Some(cells);
                reader.p = end;
                continue;
            }
        }
        if let Some(cells) = table_cells {
            if bend_table_values(reader, cells)? {
                table_cells = None;
                continue;
            }
        }
        if flange_edge_data(reader)? {
            continue;
        }
        let Some(next) = next_display_object(reader, reader.p, BEND_DISPLAY_GAP)? else {
            // A hem's edge data lies between its flange's display objects and the last ones: no named object lies
            // within the window, and the next display object lies further than [`BEND_DISPLAY_GAP`] bytes away.
            if next_named_object(reader, reader.p, BEND_TAIL_WINDOW, true)?.is_some() {
                return Ok(());
            }
            let Some(far) = next_display_object(reader, reader.p, BEND_TAIL_WINDOW)? else {
                return Ok(());
            };
            reader.jump(far)?;
            continue;
        };
        if next_named_object(reader, reader.p, BEND_DISPLAY_GAP, true)?.is_some_and(|at| at < next)
        {
            return Ok(());
        }
        reader.jump(next)?;
    }
}

/// The later form of a bend's tail, read from the end of the bend's display objects: the block's trailer, the
/// flange's feature-object block and display objects. Returns the start of the next named object.
fn bend_later_tail(reader: &mut Reader<'_>, dims: &mut Vec<Ptr>) -> Res<usize> {
    let Some((block_end, displays_at)) = bend_displays_at(reader, reader.p)? else {
        return Err(bad("bend tail: no next object"));
    };
    // The bytes of the span hold class declarations and objects that take map indices, except the two u32 identifiers at
    // the end of the flange block's tail: their bytes can read as a class tag and a small word.
    let ids_at = block_end - BLOCK_END + BEND_TAIL_IDS;
    reader.jump(ids_at)?;
    reader.skip(BEND_TAIL_IDS_LEN);
    reader.jump(displays_at)?;
    flange_displays(reader, dims)?;
    next_named_object(reader, reader.p, BEND_TAIL_WINDOW, true)?
        .ok_or_else(|| bad("bend tail: no next object"))
}

/// `moOneBend_c`: the feature, 122 bytes, its displays, a `moCompFeature_c`, 33 bytes, its `moCompEdge_c` and its
/// displays, then a block whose fields are open (EV-23). A block that opens `00 00 80 00 08 00 00 00` is 608 bytes
/// and ends at the next object; any other block is framed by the next named object: a class tag, the name object's
/// class tag and a Unicode `CString`. When no named object lies within 400 bytes, a later form is read: the block's
/// trailer, the flange's feature-object block, the flange's display objects (the next one lies within
/// [`BEND_DISPLAY_GAP`] bytes of the end of a display object), and the next named object, which can open with a class
/// declaration. The returned value then states `framed`, so that the flange does not look for its own
/// next object.
pub(crate) fn onebend(reader: &mut Reader<'_>) -> Res<V> {
    let count = feature(reader, "moOneBend_c")?;
    reader.skip(122);
    let mut dims = Vec::new();
    displays(reader, &mut dims)?;
    let cf = reader.ptr(Some(&["moCompFeature_c"]))?;
    reader.skip(33);
    reader.ptr(Some(&["moCompEdge_c"]))?;
    displays(reader, &mut dims)?;
    if reader.p + 8 <= reader.len()
        && reader.eq(reader.p, &[0x00, 0x00, 0x80, 0x00, 0x08, 0x00, 0x00, 0x00])
    {
        reader.skip(608);
        return Ok(V::map([("n", count), ("cf", V::from(cf))]));
    }
    if let Some(end) = next_named_object(reader, reader.p, BEND_WINDOW, false)? {
        reader.jump(end)?;
        return Ok(V::map([("n", count), ("cf", V::from(cf))]));
    }
    let end = bend_later_tail(reader, &mut dims)?;
    reader.jump(end)?;
    Ok(V::map([
        ("n", count),
        ("cf", V::from(cf)),
        ("framed", V::from(true)),
    ]))
}

/// The largest value of the u16 word after the class tag in a corner relief's tail: below it the word is a small
/// number, so the class tag opens an object that takes a map index.
const RELIEF_OBJECT_WORD_FLOOR: u16 = 0x1000;

/// How far from the end of a corner relief's display objects its next named object can lie.
const RELIEF_WINDOW: usize = 6144;

/// How far from the end of a break corner's display objects its next named object can lie.
const BREAK_CORNER_WINDOW: usize = 12288;

/// `moCornerRelief_c`: the feature, whose block has no children, the 126 bytes of its tail, the radius's display
/// objects and, up to the next named object, the relief's own objects (a `moCompFeature_c` and objects that class
/// declarations open), whose fields are open (DR-1185). The next named object frames them, as it frames a bend's
/// later form, and the bytes between give their class declarations and objects their map indices.
pub(crate) fn corner_relief(reader: &mut Reader<'_>) -> Res<V> {
    corner_feature(reader, "moCornerRelief_c", "corner relief", RELIEF_WINDOW)
}

/// `moBreakCornerFeat_c`: the feature, whose block has no children, the 126 bytes of a corner relief's tail, the size's
/// display objects and, up to the next named object, the break corner's own objects (parameter objects, `moCompEdge_c`
/// objects with their edge references, and objects that class declarations open), whose fields are open (DR-1190). The
/// next named object frames them, and the bytes between give their class declarations and objects their map indices.
pub(crate) fn break_corner(reader: &mut Reader<'_>) -> Res<V> {
    corner_feature(
        reader,
        "moBreakCornerFeat_c",
        "break corner",
        BREAK_CORNER_WINDOW,
    )
}

/// A sheet-metal corner feature of class `class`, called `label` in refusals: the feature, the tail of
/// [`corner_feature_tail`], the display objects and the objects that the next named object within `window` bytes of the
/// display objects frames.
fn corner_feature(reader: &mut Reader<'_>, class: &str, label: &str, window: usize) -> Res<V> {
    let head = feature(reader, class)?;
    corner_feature_tail(reader, label)?;
    let mut dims = Vec::new();
    displays(reader, &mut dims)?;
    let end = next_named_object(reader, reader.p, window, true)?
        .ok_or_else(|| bad(format!("{label}: no next object")))?;
    reader.jump(end)?;
    Ok(head)
}

/// Reads the 126 bytes that follow the feature of a corner relief or a break corner: zero bytes, a word, zero bytes,
/// u32 `1`, zero bytes, u32 `1`, the class tag of an object that takes a map index with its 16 bytes, and zero bytes.
/// A display object follows. The bytes of the object's fields are open (DR-1179).
fn corner_feature_tail(reader: &mut Reader<'_>, label: &str) -> Res<()> {
    let at = reader.p;
    let fixed = reader.zeros(
        at + relief_tail::ZEROS_LEAD,
        relief_tail::WORD - relief_tail::ZEROS_LEAD,
    ) && reader.zeros(
        at + relief_tail::ZEROS_FIRST,
        relief_tail::ONE_FIRST - relief_tail::ZEROS_FIRST,
    ) && reader.eq(
        at + relief_tail::ONE_FIRST,
        &relief_tail::ONE_FIRST_VALUE.to_le_bytes(),
    ) && reader.zeros(
        at + relief_tail::ZEROS_SECOND,
        relief_tail::ONE_SECOND - relief_tail::ZEROS_SECOND,
    ) && reader.eq(
        at + relief_tail::ONE_SECOND,
        &relief_tail::ONE_SECOND_VALUE.to_le_bytes(),
    ) && reader.eq(
        at + relief_tail::OBJECT_ONE,
        &relief_tail::OBJECT_ONE_VALUE.to_le_bytes(),
    ) && reader.zeros(
        at + relief_tail::ZEROS_END,
        relief_tail::LEN - relief_tail::ZEROS_END,
    ) && objat(reader, at + relief_tail::CLASS_TAG)
        && reader
            .pu16(at + relief_tail::CLASS_TAG + U16_LEN)
            .is_ok_and(|word| word < RELIEF_OBJECT_WORD_FLOOR);
    if !fixed {
        return Err(bad(format!("{label} tail")));
    }
    if !display_object_at(reader, at + relief_tail::LEN)? {
        return Err(bad(format!("{label}: no display object")));
    }
    reader.skip(relief_tail::CLASS_TAG);
    reader.take_tagged_object()?;
    reader.skip(relief_tail::LEN - relief_tail::CLASS_TAG - U16_LEN);
    Ok(())
}

/// How far from the end of a hem's first child its next named object can lie.
const HEM_WINDOW: usize = 512;

/// `moHem_c`: the feature, whose block holds a child count of `2` and the first child, a profile feature that ends with
/// its in-place plane. The second child and the hem's own fields follow, with fields that are open (DR-1180). The next
/// named object frames them, as it frames a bend's later form, and the bytes between give their class declarations and
/// objects their map indices.
pub(crate) fn hem(reader: &mut Reader<'_>) -> Res<V> {
    let head = feature(reader, "moHem_c")?;
    let end = next_named_object(reader, reader.p, HEM_WINDOW, true)?
        .ok_or_else(|| bad("hem: no next object"))?;
    reader.jump(end)?;
    Ok(head)
}

/// The 269 bytes of a `moTemplateFlatPattern_c` after its `moCompFeature_c`: 237 bytes, u32 `4` four times, i32 `-1`,
/// u32 `0`, a count of `1` or more and an identifier. The count is not read further. Returns the position after
/// the block.
fn template_flat_block_end(r: &Reader<'_>) -> Res<usize> {
    let mut want = Vec::new();
    for v in [4_u32, 4, 4, 4] {
        want.extend_from_slice(&v.to_le_bytes());
    }
    want.extend_from_slice(&[0xff; 4]);
    want.extend_from_slice(&[0; 4]);
    let at = r.p + TEMPLATE_FLAT_FIXED;
    if !r.eq(at, &want) || r.pu32(at + want.len())? == 0 {
        return Err(bad("flat pattern 269 bytes"));
    }
    Ok(r.p + TEMPLATE_FLAT_BLOCK)
}

/// The bytes of a `moTemplateFlatPattern_c` block before its u32 `4` run.
const TEMPLATE_FLAT_FIXED: usize = 237;

/// The size of a `moTemplateFlatPattern_c` block after its `moCompFeature_c`.
const TEMPLATE_FLAT_BLOCK: usize = 269;

/// The u32 `4` run of the block that ends a `moFlatPattern_c`.
const FLAT_TAIL_RUN: [u8; 16] = [4, 0, 0, 0, 4, 0, 0, 0, 4, 0, 0, 0, 4, 0, 0, 0];

/// The identifier of the block that ends a `moFlatPattern_c` and starts at `at`, or `None` where the bytes at `at` are
/// not that block: values (128 bytes), the u32 `4` run, the identifier, u32 `0`, a flag of `0` or `1`, the identifier of
/// the previous body (i32 `-1` when the flag is `0`), i32 `-1` and u32 `0`.
fn flat_tail_id(r: &Reader<'_>, at: usize) -> Res<Option<u32>> {
    if at + flat_tail::LEN > r.len()
        || !r.eq(at + flat_tail::RUN, &FLAT_TAIL_RUN)
        || r.pu32(at + flat_tail::ZERO)? != 0
        || r.pu32(at + flat_tail::END_ZERO)? != 0
        || r.pu32(at + flat_tail::MINUS_ONE)? != u32::MAX
    {
        return Ok(None);
    }
    let flag = r.pu32(at + flat_tail::FLAG)?;
    let previous = r.pu32(at + flat_tail::PREVIOUS)?;
    let id = r.pu32(at + flat_tail::ID)?;
    let flag_fits = flag == 1 || (flag == 0 && previous == u32::MAX);
    Ok((id != 0 && flag_fits).then_some(id))
}

/// Reads the block that ends a `moFlatPattern_c` followed by more objects, and the identifier of the next body when a
/// `moPerBodySheetMetalDataNew_c` follows it. Returns `false` and reads nothing where the bytes at the reader are not
/// that block.
fn flat_tail_block(r: &mut Reader<'_>) -> Res<bool> {
    if flat_tail_id(r, r.p)?.is_none() {
        return Ok(false);
    }
    r.skip(flat_tail::LEN);
    if r.p + 6 <= r.len() && isclass(r, r.p + 4, &["moPerBodySheetMetalDataNew_c"])? {
        r.skip(4);
    }
    Ok(true)
}

/// `moTemplateFlatPattern_c`, `moFlatPattern_c`.
pub(crate) fn flatpattern(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moTemplateFlatPattern_c")?;
    r.skip(122);
    r.expect_bytes(&[0, 0], "flat pattern null")?;
    let cf = r.ptr(Some(&["moCompFeature_c"]))?;
    if r.trace
        .last()
        .is_some_and(|t| &*t.class == "moFlatPattern_c")
        || isclass(r, r.p + 17, &["moCompSheetmetalFeat_c"])?
    {
        r.skip(17);
        r.ptr(Some(&["moCompSheetmetalFeat_c"]))?;
        let mut k = None;
        for q in r.p..r.p + 200 {
            if isclass(r, q, &["moCompFace_c"])? {
                k = Some(q);
                break;
            }
        }
        let Some(k) = k else {
            return Err(bad("flat pattern: no fixed face"));
        };
        r.jump(k)?;
        r.ptr(None)?;
        r.expect_bytes(&[0, 0], "flat pattern u16 0")?;
        r.ptr(Some(&["moCompFace_c"]))?;
        r.skip(66);
        r.ptr(Some(&["moCompFeature_c"]))?;
        let rest = r
            .len()
            .checked_sub(r.p)
            .ok_or_else(|| bad("flat pattern position past end"))?;
        if rest > 400 || objat(r, r.p) {
            // Objects follow: the flat pattern of a sheet-metal body that is not the last one.
            if !flat_tail_block(r)? {
                return Err(bad(format!("flat pattern tail {rest}")));
            }
            return Ok(V::map([("n", n)]));
        }
        r.p = r.len();
        return Ok(V::map([("n", n)]));
    }
    let end = template_flat_block_end(r)?;
    r.jump(end)?;
    r.ptr(Some(&["moPerBodySheetMetalDataNew_c"]))?;
    Ok(V::map([("n", n), ("cf", V::from(cf))]))
}

/// `moPerBodySheetMetalDataNew_c`: a u16 count, that many u32 identifiers of the earlier bodies, the body's identifier
/// and a u32.
pub(crate) fn perbodysm(r: &mut Reader<'_>) -> Res<V> {
    let k = r.u16()?;
    let objs = u32s(r, u32::from(k))?;
    let a = r.u32()?;
    let b = r.u32()?;
    Ok(list(vec![V::from(objs), V::from(a), V::from(b)]))
}

/// The class of the bend-line records a `moUiBend_c` holds.
const BEND_LINE_CLASS: &str = "moBendSketchLineData_c";

/// The first `swVersion` whose bend-line records write a u32 `1` after their i32 `-1`.
const BEND_LINE_FLAG_VERSION: u32 = 18000;

/// `moUiBend_c`: the feature, whose block has no children, a 130-byte trailer and then a `moBendSketchLineData_c`
/// object or, where the bend has no line data, four zero bytes. The next child of the flat pattern's block follows.
pub(crate) fn uibend(r: &mut Reader<'_>) -> Res<V> {
    feature(r, "moUiBend_c")?;
    let at = r.p;
    let zero_gaps = [
        (0, ui_trailer::FIRST_ONE),
        (ui_trailer::FIRST_ONE + 4, ui_trailer::SECOND_ONE),
        (ui_trailer::SECOND_ONE + 4, ui_trailer::WORD),
        (ui_trailer::WORD + 4, ui_trailer::REFERENCE),
    ];
    let shaped = at + ui_trailer::LEN <= r.len()
        && zero_gaps
            .iter()
            .all(|&(from, to)| r.zeros(at + from, to - from))
        && r.pu32(at + ui_trailer::FIRST_ONE)? == 1
        && r.pu32(at + ui_trailer::SECOND_ONE)? == 1
        && r.pu32(at + ui_trailer::END_ZERO)? == 0;
    if !shaped {
        return Err(bad("bend trailer"));
    }
    let reference = r.pu32(at + ui_trailer::REFERENCE)?;
    r.skip(ui_trailer::LEN);
    let lines = if r.zeros(r.p, 4) {
        r.skip(4);
        V::None
    } else {
        V::from(r.ptr(Some(&[BEND_LINE_CLASS]))?)
    };
    Ok(V::map([("ref", V::from(reference)), ("lines", lines)]))
}

/// `moBendSketchLineData_c`: a u32 value, i32 `-1` and, from `swVersion` 18000, u32 `1`. An object that a
/// `moBendSketchLineData_c` holds ends there; any other writes a u16 count and that many nested objects.
pub(crate) fn bendsketchline(r: &mut Reader<'_>) -> Res<V> {
    let nested = r
        .open
        .iter()
        .rev()
        .nth(1)
        .is_some_and(|(class, _)| &**class == BEND_LINE_CLASS);
    let value = r.u32()?;
    if r.u32()? != u32::MAX {
        return Err(bad("bend line data -1"));
    }
    if ver_or(r, 0) >= BEND_LINE_FLAG_VERSION && r.u32()? != 1 {
        return Err(bad("bend line data u32 1"));
    }
    if nested {
        return Ok(V::map([("value", V::from(value))]));
    }
    let count = r.u16()?;
    let mut lines = Vec::new();
    for _ in 0..count {
        lines.push(r.ptr(Some(&[BEND_LINE_CLASS]))?);
    }
    Ok(V::map([
        ("value", V::from(value)),
        ("lines", V::from(lines)),
    ]))
}

/// `moFoldUpDownSketchXformData_c`.
pub(crate) fn foldsketchxform(r: &mut Reader<'_>) -> Res<V> {
    r.expect_zeros(16, "fold sketch xform 16 zero")?;
    Ok(V::None)
}

/// `moFoldUpDownFeatXformData_c`.
pub(crate) fn foldfeatxform(r: &mut Reader<'_>) -> Res<V> {
    r.expect_zeros(8, "fold feature xform 8 zero")?;
    Ok(V::None)
}

/// `moMirrorStock_c` (probe).
pub(crate) fn mirrorstock(r: &mut Reader<'_>) -> Res<V> {
    feature(r, "moMirrorStock_c")?;
    let hd = bodyhead(r, "moMirrorStock_c")?;
    if hd_x_is_1(&hd) {
        units(r)?;
    }
    r.ptr(Some(PMARK))?;
    r.expect_zeros(16, "mirror stock 16 zero")?;
    r.ptr(Some(&["moBodyRef_w"]))?;
    Err(bad("mirror stock (probe)"))
}

/// `moBodyRef_w` (probe).
pub(crate) fn bodyref(r: &mut Reader<'_>) -> Res<V> {
    Ok(V::from(r.ptr(Some(&["moCompBody_c"]))?))
}

/// `moCompBody_c` (probe).
pub(crate) fn compbody(r: &mut Reader<'_>) -> Res<V> {
    r.obj(Some(UCS))?;
    let q = r.p;
    let mut k = None;
    for p in r.p..r.p + 600 {
        if r.byte(p)? == 0
            && r.byte(p + 5)? == 0
            && i64::from(r.pu32(p + 6)?) == i64::from(r.pu32(p + 1)?) - 5
            && r.eq(p + 10, &BLOB_MARK)
        {
            k = Some(p);
            break;
        }
    }
    let Some(k) = k else {
        return Err(bad("component body: no compressed body"));
    };
    r.jump(k)?;
    sketch::blob(r)?;
    Ok(V::map([("gap", len_v(k - q)?)]))
}

/// `moNativeConfigurationTableFeature_c`.
pub(crate) fn cfgtable(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moNativeConfigurationTableFeature_c")?;
    r.cstring()?;
    r.expect_bytes(&zff_twelve(4, 0), "configuration table -1")?;
    Ok(n)
}

/// `moMacroFeature_c` (probe).
pub(crate) fn macrofeature(r: &mut Reader<'_>) -> Res<V> {
    feature(r, "moMacroFeature_c")?;
    Err(bad("macro feature (probe)"))
}

/// `moAbsolutePoint_c`.
pub(crate) fn abspoint(r: &mut Reader<'_>) -> Res<V> {
    Ok(list(f64s(r, 3)?))
}

/// `moCombineBodies_c`.
pub(crate) fn combine(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moCombineBodies_c")?;
    let hd = bodyhead(r, "moCombineBodies_c")?;
    if hd_x_is_1(&hd) {
        units(r)?;
    }
    r.ptr(Some(PMARK))?;
    r.ptr(None)?;
    let k = r.u32()?;
    if k > 4096 {
        return Err(bad("combine id count"));
    }
    u32s(r, k)?;
    let op = r.u32()?;
    r.expect_zeros(8, "combine 8 zero")?;
    let nt = r.u16()?;
    ptrs(r, usize::from(nt))?;
    let k2 = r.u32()?;
    if k2 > 4096 {
        return Err(bad("combine id count 2"));
    }
    u32s(r, k2)?;
    r.u32()?;
    let Some(j) = r.find(&M12345, r.p, r.p + 80) else {
        return Err(bad("combine handle block"));
    };
    r.p = j + 12;
    r.expect_zeros(4, "combine u32 0")?;
    r.u32()?;
    r.expect_bytes(&zff_twelve(4, 8), "combine -1")?;
    let mut done = false;
    for l in [4_usize, 5] {
        let head = r.eq(r.p, &[1, 0, 0, 0]) || r.zeros(r.p, 4);
        // `r.b[r.p+4:r.p+L]==bytes(L-4)`: an empty slice always matches.
        let pad = l == 4 || r.zeros(r.p + 4, l - 4);
        if head && pad && (r.p + l == r.len() || objat(r, r.p + l)) {
            r.skip(l);
            done = true;
            break;
        }
    }
    if !done {
        return Err(bad("combine end"));
    }
    Ok(V::map([
        ("n", n),
        ("op", V::from(op)),
        ("tools", V::from(nt)),
    ]))
}

/// `moSketchBitmapData_c`.
pub(crate) fn bitmapdata(r: &mut Reader<'_>) -> Res<V> {
    let v = f64s(r, 6)?;
    let w = r.u32()?;
    let h = r.u32()?;
    r.expect_zeros(4, "bitmap u32 0")?;
    let nm = r.cstring()?;
    r.expect_bytes(&[1, 0, 0, 0], "bitmap u32 1")?;
    Ok(V::map([
        ("v", list(v)),
        ("w", V::from(w)),
        ("h", V::from(h)),
        ("name", V::from(nm)),
    ]))
}

/// `moSketchBitmap_c` (probe).
pub(crate) fn sketchbitmap(r: &mut Reader<'_>) -> Res<V> {
    feature(r, "moSketchBitmap_c")?;
    r.ptr(Some(&["moSketchBitmapData_c"]))?;
    while objat(r, r.p) {
        r.ptr(None)?;
    }
    Err(bad("sketch bitmap (probe)"))
}

/// `moRefPoint_c`.
pub(crate) fn refpoint(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moRefPoint_c")?;
    r.skip(112);
    let pt = f64s(r, 3)?;
    let typ = r.u32()?;
    r.expect_zeros(10, "reference point 10 zero")?;
    r.ptr(None)?;
    Ok(V::map([("n", n), ("pt", list(pt)), ("type", V::from(typ))]))
}

/// `moFaceCenterRefPointData_c`.
pub(crate) fn facecenterpt(r: &mut Reader<'_>) -> Res<V> {
    r.ptr(None)?;
    refblock(r)?;
    let bx = f64s(r, 4)?;
    let k = (r.p..r.p + 40).find(|&p| objat(r, p));
    let Some(k) = k else {
        return Err(bad("face centre point end"));
    };
    r.jump(k)?;
    Ok(list(bx))
}

/// `moMoveFace_c`.
pub(crate) fn moveface(reader: &mut Reader<'_>) -> Res<V> {
    let count = feature(reader, "moMoveFace_c")?;
    let hd = bodyhead(reader, "moMoveFace_c")?;
    if hd_x_is_1(&hd) {
        units(reader)?;
    }
    reader.ptr(Some(PMARK))?;
    let first = reader.f64()?;
    let second = reader.f64()?;
    reader.skip(14);
    let found = reader.u16()?;
    for _ in 0..found {
        reader.ptr(Some(&["moCompFace_c"]))?;
        if reader.eq(reader.p, &[0, 0]) && isclass(reader, reader.p + 2, &["moCompFace_c"])? {
            reader.skip(2);
        }
    }
    reader.expect_zeros(4, "move face u32 0")?;
    reader.ptr(Some(SUOBLIST))?;
    let mut dims = Vec::new();
    displays(reader, &mut dims)?;
    let mut found = (reader.p..reader.p + 600).find(|&q| objat(reader, q));
    if found.is_none()
        && reader
            .len()
            .checked_sub(reader.p)
            .is_none_or(|rest| rest <= 600)
    {
        found = Some(reader.len());
    }
    let Some(found) = found else {
        return Err(bad("move face end"));
    };
    reader.p = found;
    Ok(V::map([
        ("n", count),
        ("v", list(vec![V::from(first), V::from(second)])),
    ]))
}

/// `moLineAxisData_c`.
pub(crate) fn lineaxis(r: &mut Reader<'_>) -> Res<V> {
    let v = f64s(r, 14)?;
    r.ptr(None)?;
    axistail(r)?;
    Ok(list(v))
}

#[cfg(test)]
mod tests;
