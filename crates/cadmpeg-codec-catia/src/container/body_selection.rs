// SPDX-License-Identifier: Apache-2.0
//! Groups that the visible-body lists of a part show.

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;

use super::{reconstruct_logical_stream, ContainerScan, Descriptor};
use crate::layout::visible_body_list_prefix as prefix;
use crate::wire::records::SourceExtent;

pub(crate) struct BodySelection {
    pub(crate) source: usize,
    pub(crate) allocation_ends: Vec<usize>,
}

/// Counted lists of a `CATSeeBodyCont` stream. The first list names the groups
/// that the part shows.
const LISTS: usize = 5;

/// The value count and the value bytes of the first list, when the counted
/// lists close at the end of the stream.
fn shown_list(bytes: &[u8]) -> Option<(usize, View<'_>)> {
    let mut view = View::over_retained(bytes);
    let mut shown = None;
    for _ in 0..LISTS {
        let count = View::u32_le_at(view.take(prefix::LEN)?, prefix::COUNT)?;
        view.counted(u64::from(count), 4)?;
        let count = usize::try_from(count).ok()?;
        let values = View::over_retained(view.take(count.checked_mul(4)?)?);
        shown.get_or_insert((count, values));
    }
    shown.filter(|_| view.is_empty())
}

fn slot(view: &mut View<'_>) -> Option<usize> {
    usize::try_from(view.u32_le().filter(|&slot| slot != 0)?).ok()
}

/// Read the numbers of the first list of a `CATSeeBodyCont` logical stream.
/// A list with a zero number does not resolve.
fn slots(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<Option<Vec<usize>>, CodecError> {
    let Some((count, mut view)) = shown_list(bytes) else {
        return Ok(None);
    };
    let mut values = ctx.alloc_filled(count, 0, "CATIA visible body allocation ends")?;
    for value in &mut values {
        let Some(slot) = slot(&mut view) else {
            return Ok(None);
        };
        *value = slot;
    }
    Ok(Some(values))
}

/// The one stream that a container of class `class` declares.
fn declared<'scan>(scan: &'scan ContainerScan<'_>, class: &str) -> Option<&'scan Descriptor> {
    let mut declarations = scan
        .outer_container_declarations
        .iter()
        .filter(|declaration| declaration.class_name == class);
    let declaration = declarations.next()?;
    if declarations.next().is_some() {
        return None;
    }
    let mut descriptors = scan
        .outer
        .as_ref()?
        .descriptors
        .iter()
        .filter(|descriptor| descriptor.name == declaration.stream_name);
    let descriptor = descriptors.next()?;
    descriptors.next().is_none().then_some(descriptor)
}

/// Read the numbers of the groups that the part shows.
pub(crate) fn shown(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
) -> Result<Option<Vec<usize>>, CodecError> {
    let (Some(directory), Some(selection)) =
        (scan.outer.as_ref(), declared(scan, "CATSeeBodyCont"))
    else {
        return Ok(None);
    };
    slots(
        ctx,
        &reconstruct_logical_stream(&scan.data, selection, directory.inner),
    )
}

/// Bind the shown allocation ends to the source of the declared geometry
/// container.
pub(crate) fn bind(
    scan: &ContainerScan<'_>,
    sources: &[Vec<SourceExtent>],
    allocation_ends: Option<Vec<usize>>,
) -> Result<Option<BodySelection>, CodecError> {
    let (Some(allocation_ends), Some(geometry)) = (allocation_ends, declared(scan, "CGMGeom"))
    else {
        return Ok(None);
    };
    let mut extents = Vec::new();
    for extent in &geometry.extents {
        let start = usize::try_from(extent.phys_off)
            .map_err(|_| CodecError::malformed("CATIA geometry extent exceeds usize"))?;
        let length = usize::try_from(extent.phys_len)
            .map_err(|_| CodecError::malformed("CATIA geometry length exceeds usize"))?;
        let Some(end) = start.checked_add(length) else {
            return Ok(None);
        };
        let Some(extent) = SourceExtent::within(&scan.data, start, end) else {
            return Ok(None);
        };
        extents.push(extent);
    }
    let Some(source) = sources.iter().position(|source| source == &extents) else {
        return Ok(None);
    };
    Ok(Some(BodySelection {
        source,
        allocation_ends,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(lists: [&[u32]; 5]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for list in lists {
            bytes.extend(u32::try_from(list.len()).expect("count").to_le_bytes());
            bytes.extend(list.iter().flat_map(|value| value.to_le_bytes()));
        }
        bytes
    }

    #[test]
    fn the_first_of_five_counted_lists_names_the_shown_groups() {
        let mut bytes = stream([&[7, 503], &[], &[], &[], &[]]);
        crate::test_support::with_service_context(|ctx| {
            assert_eq!(slots(ctx, &bytes).expect("decode"), Some(vec![7, 503]));
            assert_eq!(slots(ctx, &[0; 20]).expect("empty"), Some(Vec::new()));
            let filled = stream([&[7, 503], &[9], &[], &[503], &[7]]);
            assert_eq!(slots(ctx, &filled).expect("filled"), Some(vec![7, 503]));
            assert!(slots(ctx, &bytes[..bytes.len() - 1])
                .expect("truncated")
                .is_none());
            assert!(slots(ctx, &stream([&[7, 0], &[], &[], &[], &[]]))
                .expect("zero number")
                .is_none());
            assert!(slots(ctx, &[&filled[..], &[0; 4]].concat())
                .expect("sixth list")
                .is_none());
            bytes[0] = 255;
            assert!(slots(ctx, &bytes).expect("count").is_none());
        });
    }
}
