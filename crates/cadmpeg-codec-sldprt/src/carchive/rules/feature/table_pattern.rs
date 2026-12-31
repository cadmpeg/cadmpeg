// SPDX-License-Identifier: Apache-2.0
//! Table-driven pattern (`moTablePattern_c`), its coordinate-system carriers
//! (`moCoordSys_c`, `moCoordSysRef_w`, `moCompCoordSys_c`), row dimensions
//! (`moAllRangeDim_c`), and skipped instance items (`moTablePatternItemId_c`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::frame::frame;
use super::super::sketch::three_sentinel_head_at;
use super::{feature, objat, PATTERN_INSTANCE_LIMIT, UCS};
use crate::brep::feature_source::FeatureSourceId;
use crate::carchive::reader::{
    bad, Ptr, Reader, Res, TablePatternData, TablePatternSkipped, TableReference, WalkedEntity, V,
};
use crate::layout::three_sentinel_box_block as sentinel_box;

/// Leading zero bytes of a numerical `moCoordSys_c` body before its first `u32 1`.
const COORDSYS_HEAD_ZEROS_1: usize = 34;
/// Zero bytes between the first and second `u32 1` of a numerical `moCoordSys_c` body.
const COORDSYS_HEAD_ZEROS_2: usize = 16;
/// Zero bytes after the second `u32 1` of a numerical `moCoordSys_c` body before its origin.
const COORDSYS_HEAD_ZEROS_3: usize = 54;

fn finite_triple(r: &mut Reader<'_>, what: &str) -> Res<[f64; 3]> {
    let values = [r.f64()?, r.f64()?, r.f64()?];
    if !values.into_iter().all(f64::is_finite) {
        return Err(bad(what));
    }
    Ok(values)
}

fn triple_bits(values: [f64; 3]) -> [u64; 3] {
    values.map(|v| (v + 0.0).to_bits())
}

/// `moCoordSys_c` (numerical form, sldprt.md §2.3).
pub(crate) fn coordsys(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moCoordSys_c")?;
    r.expect_zeros(COORDSYS_HEAD_ZEROS_1, "coordsys head zeros 1")?;
    r.expect_bytes(&1_u32.to_le_bytes(), "coordsys head u32 1")?;
    r.expect_zeros(COORDSYS_HEAD_ZEROS_2, "coordsys head zeros 2")?;
    r.expect_bytes(&1_u32.to_le_bytes(), "coordsys head second u32 1")?;
    r.expect_zeros(COORDSYS_HEAD_ZEROS_3, "coordsys head zeros 3")?;
    let origin = finite_triple(r, "coordsys origin")?;
    r.expect_bytes(&4_u32.to_le_bytes(), "coordsys form word 4")?;
    r.expect_zeros(12, "coordsys axis zeros")?;
    r.expect_bytes(&1_u16.to_le_bytes(), "coordsys x ordinal 1")?;
    r.expect_bytes(&2_u16.to_le_bytes(), "coordsys y ordinal 2")?;
    r.expect_zeros(7, "coordsys pre-repeat zeros")?;
    let repeated = finite_triple(r, "coordsys repeated origin")?;
    if triple_bits(origin) != triple_bits(repeated) {
        return Err(bad("coordsys origin mismatch"));
    }
    let translation_flag = r.u32()?;
    let rotation_flag = r.u32()?;
    if translation_flag > 1 || rotation_flag > 1 {
        return Err(bad("coordsys transform flags"));
    }
    let angles = finite_triple(r, "coordsys rotation angles")?;
    Ok(V::map([
        ("n", n),
        ("origin", V::List(origin.into_iter().map(V::from).collect())),
        ("angles", V::List(angles.into_iter().map(V::from).collect())),
    ]))
}

/// `moCoordSysRef_w`: wraps one `moCompCoordSys_c`.
pub(crate) fn coordsysref(r: &mut Reader<'_>) -> Res<V> {
    Ok(V::from(r.ptr(Some(&["moCompCoordSys_c"]))?))
}

/// `moCompCoordSys_c`: component reference to a `moCoordSys_c` feature (sldprt.md §2.3).
pub(crate) fn compcoordsys(r: &mut Reader<'_>) -> Res<V> {
    let component = r.obj(Some(UCS))?;
    let fid = r.u32()?;
    let ts = r.u32()?;
    r.expect_zeros(2, "compcoordsys prefix u16 0")?;
    for _ in 0..9 {
        if !r.f64()?.is_finite() {
            return Err(bad("compcoordsys matrix entry"));
        }
    }
    r.expect_bytes(&[1, 0, 0, 0, 0, 0, 0, 0], "compcoordsys flag")?;
    finite_triple(r, "compcoordsys translation")?;
    if r.f64()? != 1.0 {
        return Err(bad("compcoordsys scale"));
    }
    r.expect_zeros(8, "compcoordsys post-scale zeros")?;
    r.expect_bytes(&[1, 0, 0, 0, 0, 0, 0, 0], "compcoordsys handle head")?;
    let oid = r.u32()?;
    r.expect_zeros(12, "compcoordsys handle zeros")?;
    if !three_sentinel_head_at(r, r.p) {
        return Err(bad(format!("compcoordsys handle block at +{}", r.p)));
    }
    let version_at =
        r.p.checked_add(sentinel_box::VERSION)
            .ok_or_else(|| bad("compcoordsys handle version"))?;
    let version = r.pu32(version_at)?;
    r.skip(sentinel_box::BOX);
    r.expect_bytes(&[0xff; 4], "compcoordsys handle -1")?;
    let transform = frame(r, "coordinate system component frame")?;
    r.expect_bytes(&[0], "compcoordsys closing zero")?;
    Ok(V::map([
        ("component", V::from(component)),
        ("fid", V::from(fid)),
        ("ts", V::from(ts)),
        ("oid", V::from(oid)),
        ("version", V::from(version)),
        ("frame", V::List(transform)),
    ]))
}

/// `moTablePatternItemId_c`: one-based row index of a skipped table-driven pattern instance.
pub(crate) fn table_pattern_item(r: &mut Reader<'_>) -> Res<V> {
    let index = r.u32()?;
    Ok(V::map([("index", V::from(index))]))
}

/// `moAllRangeDim_c`: wraps one display dimension (or length parameter) carrying a
/// signed coordinate value in metres, followed by a trailing zero byte when the inner
/// handle did not already consume it.
pub(crate) fn all_range_dim(r: &mut Reader<'_>) -> Res<V> {
    let param_from = r.parameters.len();
    let inner = r.ptr(None)?;
    if !objat(r, r.p) && r.zeros(r.p, 1) {
        r.skip(1);
    }
    let valid_inner = inner.obj_class().is_some_and(|class| {
        matches!(
            class,
            "moDisplayDistanceDim_c" | "moDisplayDim_c" | "moLengthParameter_c"
        )
    });
    let length = valid_inner
        .then(|| match &r.parameters[param_from..] {
            [param] if &*param.class == "moLengthParameter_c" && param.value.is_finite() => {
                Some(param.value)
            }
            _ => None,
        })
        .flatten();
    let mut out = V::map([("inner", V::from(inner))]);
    if let Some(value) = length {
        out.set("length", V::from(value));
    }
    Ok(out)
}

fn row_cell_length(entry: &V) -> Option<f64> {
    let V::Ptr(dim) = entry else {
        return None;
    };
    if dim.obj_class() != Some("moAllRangeDim_c") {
        return None;
    }
    let value = dim.value()?.get("length").as_f64()?;
    value.is_finite().then_some(value)
}

fn coord_sys_feature_id(reference: &Ptr) -> Option<u32> {
    let V::Ptr(component) = reference.value()? else {
        return None;
    };
    let fid = component.value()?.get("fid").as_int()?;
    u32::try_from(fid)
        .ok()
        .filter(|&id| FeatureSourceId::try_from(id).is_ok())
}

fn skipped_table_rows(skipped_items: Option<&Ptr>, row_count: u16) -> TablePatternSkipped {
    let Some(items) = skipped_items else {
        return TablePatternSkipped::Rows(Vec::new());
    };
    let Some(V::List(entries)) = items.value() else {
        return TablePatternSkipped::Unread;
    };
    if entries.len() > usize::from(row_count) {
        return TablePatternSkipped::Unread;
    }
    let max_row = u32::from(row_count);
    let mut rows = Vec::new();
    for entry in entries {
        let V::Ptr(item) = entry else {
            return TablePatternSkipped::Unread;
        };
        if item.obj_class() != Some("moTablePatternItemId_c") {
            return TablePatternSkipped::Unread;
        }
        let Some(index) = item
            .value()
            .and_then(|value| value.get("index").as_int())
            .and_then(|raw| u32::try_from(raw).ok())
            .filter(|&row| (1..=max_row).contains(&row))
        else {
            return TablePatternSkipped::Unread;
        };
        rows.push(index);
    }
    rows.sort_unstable();
    if rows.windows(2).any(|pair| pair[0] == pair[1]) {
        return TablePatternSkipped::Unread;
    }
    TablePatternSkipped::Rows(rows)
}

/// Read the fields of a `moTablePattern_c` behind its flagged fourth-list zero run (sldprt.md §2.3).
pub(super) fn table_pattern_fields(
    reader: &mut Reader<'_>,
    count: V,
    skipped_items: Option<&Ptr>,
) -> Res<V> {
    let csys = reader.ptr(Some(&["moCoordSysRef_w"]))?;
    let coordinate_system = coord_sys_feature_id(&csys);
    let start = reader.p;
    let objects = reader.trace.len();
    let pointer = reader.ptr(None)?;
    let end = reader.p;
    let reference = if pointer.is_null() {
        TableReference::Centroid
    } else if pointer.obj_class() == Some("moPointRef_w")
        && !reader.trace[objects..]
            .iter()
            .any(|object| &*object.class == "moContextChainComponent_c")
    {
        match reader.entity_in(start..end) {
            Some(WalkedEntity::SketchPoint {
                sketch,
                slot: Some(slot),
                ..
            }) => TableReference::SketchPoint { sketch, slot },
            _ => TableReference::Unread,
        }
    } else {
        TableReference::Unread
    };
    reader.expect_bytes(&1_u32.to_le_bytes(), "table pattern flag u32 1")?;
    let row_count = reader.u16()?;
    if u32::from(row_count) > PATTERN_INSTANCE_LIMIT {
        return Err(bad("table pattern row count"));
    }
    let skipped_instances = skipped_table_rows(skipped_items, row_count);
    let mut points = Vec::new();
    for _ in 0..row_count {
        let param_from = reader.parameters.len();
        let row = reader.ptr(Some(&["suObArray"]))?;
        let Some(V::List(entries)) = row.value() else {
            return Err(bad("table pattern row list"));
        };
        let [x_entry, y_entry] = entries.as_slice() else {
            return Err(bad("table pattern row dimensions"));
        };
        let (Some(x), Some(y)) = (row_cell_length(x_entry), row_cell_length(y_entry)) else {
            return Err(bad("table pattern row coordinate parameters"));
        };
        if reader.parameters.len().checked_sub(param_from) != Some(2) {
            return Err(bad("table pattern row coordinate parameters"));
        }
        points.push([x, y]);
    }
    let reference_point = finite_triple(reader, "table pattern reference point")?;
    reader.expect_zeros(4, "table pattern tail u32 0")?;
    let reference = match reference {
        TableReference::SketchPoint { .. }
            if super::super::endspec::held_point(reader, start..end) != Some(reference_point) =>
        {
            TableReference::Unread
        }
        other => other,
    };
    reader.note_table_pattern(TablePatternData {
        points,
        coordinate_system,
        reference_point,
        reference,
        skipped_instances,
    });
    Ok(count)
}
