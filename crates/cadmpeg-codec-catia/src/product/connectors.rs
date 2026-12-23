// SPDX-License-Identifier: Apache-2.0
//! The geometry that the connector proxies of a product name
//! (`docs/formats/catia.md` §3.7.8).

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;

use cadmpeg_ir::units::FinitePoint3;

use crate::families::named_carrier::{named_carriers, NamedCarrier};
use crate::layout::connector_geometry_row_header as row_header;
use crate::layout::connector_proxy_point as proxy_point;
use crate::layout::token::NAMED_STREAM_BLOCK;
use crate::native::named_records::NamedRecords;
use crate::wire::bytes::f64_point;
use crate::wire::proxy::{self, ProxyForm};
use crate::wire::records::SourceExtent;

/// The catalog entry that names the class of the proxies.
const PROXY_CLASS: &str = "CATAsmCstProxy";
/// The bytes of a row beside its cells when the cell count has two bytes.
const ROW_FIXED: usize = row_header::LEN + 2 + ROW_CARRIER.len() + 4;
/// The bytes between the cells of a row and the carrier name.
const ROW_CARRIER: [u8; 6] = [0, 0, 1, 0, 4, 0];

/// The element that one proxy stands for.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Proxy {
    /// 1 or -1 where the outward normal of the picked face is the stored
    /// normal or its opposite, 0 for an element without a side.
    pub(super) side: i32,
    /// The identity of the picked element in the component document.
    pub(super) element: Option<Vec<u8>>,
    /// A point on the picked element in the coordinates of the component.
    pub(super) point: FinitePoint3,
    /// In the coordinates of the component. `None` where the carrier is not a
    /// plane, a line, or a point that this decode reads.
    pub(super) carrier: Option<NamedCarrier>,
}

/// The proxies of a document and the carriers of its geometry table.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Proxies {
    /// By entity identity. An identity that two graphs give to different
    /// proxies has `None`.
    stored: HashMap<u32, Option<Proxy>>,
    /// The carrier that the row of each proxy identity names.
    carriers: HashMap<u32, NamedCarrier>,
}

/// What a proxy identity gives.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Linked<'p> {
    Proxy(&'p Proxy),
    /// The document stores the row of the proxy without the proxy.
    Row(NamedCarrier),
}

impl Proxies {
    pub(super) fn get(&self, entity_id: u32) -> Option<Linked<'_>> {
        match self.stored.get(&entity_id) {
            Some(proxy) => proxy.as_ref().map(Linked::Proxy),
            None => self.carriers.get(&entity_id).copied().map(Linked::Row),
        }
    }
}

/// The proxies and the geometry rows that the document stores.
pub(super) fn read(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    named: &NamedRecords<'_>,
) -> Result<Proxies, CodecError> {
    let mut proxies = Proxies::default();
    for graph in named
        .graphs()
        .iter()
        .filter(|graph| graph.names(PROXY_CLASS))
    {
        let records = named.records(graph);
        ctx.charge_entities(
            u64_from_index(records.len()),
            "read CATIA connector proxies",
        )?;
        for record in records {
            let Some(proxy) = record.entity.inline_body().and_then(proxy) else {
                continue;
            };
            proxies
                .stored
                .entry(record.entity.entity_id)
                .and_modify(|stored| *stored = stored.take().filter(|stored| *stored == proxy))
                .or_insert(Some(proxy));
        }
    }
    let Some((segment, rows)) = table(data) else {
        return Ok(proxies);
    };
    let names = rows.values().copied().collect::<HashSet<_>>();
    let carriers = named_carriers(data, &segment, &names);
    ctx.charge_entities(u64_from_index(rows.len()), "read CATIA connector geometry")?;
    proxies.carriers = rows
        .iter()
        .filter_map(|(entity_id, name)| Some((*entity_id, *carriers.get(name)?)))
        .collect();
    for (entity_id, proxy) in &mut proxies.stored {
        if let Some(proxy) = proxy {
            proxy.carrier = proxies.carriers.get(entity_id).copied();
        }
    }
    Ok(proxies)
}

/// The proxy of an inline body, without its carrier.
fn proxy(body: &[u8]) -> Option<Proxy> {
    let raw = proxy::read(body, ProxyForm::COMPACT)?;
    let side =
        View::i32_le_at(raw.point, proxy_point::SIDE).filter(|side| matches!(side, -1..=1))?;
    let stored = if raw.point_form.big_endian {
        f64_be_point(raw.point, proxy_point::POINT)?
    } else {
        f64_point(raw.point, proxy_point::POINT)?
    };
    Some(Proxy {
        side,
        element: raw.element.map(<[u8]>::to_vec),
        point: stored,
        carrier: None,
    })
}

fn f64_be_point(bytes: &[u8], at: usize) -> Option<FinitePoint3> {
    FinitePoint3::new(cadmpeg_ir::math::Point3::new(
        View::f64_be_at(bytes, at)?,
        View::f64_be_at(bytes, at.checked_add(8)?)?,
        View::f64_be_at(bytes, at.checked_add(16)?)?,
    ))
}

/// The segment that stores the carriers of the geometry table, and the
/// carrier name of each proxy by its entity identity.
fn table(data: &[u8]) -> Option<(SourceExtent, HashMap<u32, u32>)> {
    let mut read_to = 0;
    for start in memchr::memmem::find_iter(data, &row_header::OPENING_VALUE) {
        if start < read_to {
            continue;
        }
        let Some(count) = start
            .checked_sub(4)
            .and_then(|at| View::u32_le_at(data, at))
            .and_then(|count| usize::try_from(count).ok())
        else {
            continue;
        };
        let mut rows = Vec::new();
        let mut at = start;
        while rows.len() < count {
            let Some((proxy, name, end)) = row(data, at) else {
                break;
            };
            rows.push((proxy, name));
            at = end;
        }
        if !rows.is_empty() && rows.len() == count {
            let opening = memchr::memmem::rfind(data.get(..start)?, &NAMED_STREAM_BLOCK)?;
            let segment = SourceExtent::within(data, opening, start)?;
            return Some((segment, rows.into_iter().collect()));
        }
        read_to = at;
    }
    None
}

/// The proxy, the carrier name, and the end of the table row at `at`.
fn row(data: &[u8], at: usize) -> Option<(u32, u32, usize)> {
    let row = data.get(at..)?;
    let holds = |at: usize, bytes: &[u8]| row.get(at..at + bytes.len()) == Some(bytes);
    let framed = holds(0, &row_header::OPENING_VALUE)
        && holds(row_header::BODY, &row_header::BODY_VALUE)
        && holds(row_header::PROXY_MARKER, &row_header::PROXY_MARKER_VALUE)
        && holds(row_header::CELL_LIST, &row_header::CELL_LIST_VALUE);
    framed.then_some(())?;
    let length = usize::try_from(View::u32_le_at(row, row_header::BODY_LENGTH)?).ok()?;
    let length = row_header::BODY.checked_add(length)?;
    let proxy = View::u32_le_at(row, row_header::PROXY)?;
    let mut cells = View::over_retained(row.get(row_header::LEN..length)?);
    let cell_bytes = usize::from(cells.u16_le()?).checked_mul(4)?;
    match length.checked_sub(cell_bytes.checked_add(ROW_FIXED)?)? {
        0 => {}
        4 | 8 => (cells.u16_le()? == 0).then_some(())?,
        _ => return None,
    }
    cells.skip(cell_bytes)?;
    (cells.take(ROW_CARRIER.len())? == ROW_CARRIER).then_some(())?;
    Some((proxy, cells.u32_le()?, at.checked_add(length)?))
}

#[cfg(test)]
mod tests;
