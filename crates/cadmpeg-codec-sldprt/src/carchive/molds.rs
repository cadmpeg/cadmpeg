// SPDX-License-Identifier: Apache-2.0
//! The operands of the mold features: a parting line, a shut-off surface, a parting surface and
//! a tooling split.

use super::reader::{Reader, Trace, WalkedEntity};
use super::references::Named;
use super::rules::feature::after_loop_edge;

/// What the object of a mold feature names.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum WalkedMold {
    PartingLine {
        edges: Named,
        direction: Option<WalkedEntity>,
        /// The draft angle, in radians.
        draft: f64,
    },
    /// The edges of each loop and the u32 after them.
    ShutOff(Vec<(Named, u32)>),
    PartingSurface {
        edges: Named,
        direction: Option<WalkedEntity>,
    },
    /// The surface bodies of the core, of the cavity and of the parting surface.
    Split([Named; 3]),
}

const EDGE: &str = "moCompEdge_c";
const DIRECTION: &str = "moDirectionSpec_c";
/// The first field of a data object is a reference to its feature: a u16 index, or `0x7fff` and
/// a u32 index.
const WIDE_INDEX: u16 = 0x7fff;

/// The mold features of the stream, each with a place in its object. `None` stands for an object
/// whose operands do not follow each other.
pub(super) fn molds(reader: &Reader<'_>) -> Vec<(usize, Option<WalkedMold>)> {
    let mut molds = Vec::new();
    let mut rest = &reader.trace[..];
    while let [object, after @ ..] = rest {
        rest = after;
        let at = object.at;
        molds.push(match &*object.class {
            "moMoldPartingLineData_c" => (at, parting_line(reader, object, after)),
            "moMoldShutOffSrfData_c" => (at, shut_off(reader, object, after)),
            "moMoldCoreCavitySolidsData_c" => (at, split(reader, object, after)),
            // The span of the feature starts at its name, which follows the tag.
            "moMoldPartingGeom_c" => {
                let surface = parting_surface(reader, after);
                (object.body, surface)
            }
            _ => continue,
        });
    }
    molds
}

fn after_owner(reader: &Reader<'_>, at: usize) -> Option<usize> {
    let wide = reader.pu16(at).ok()? == WIDE_INDEX;
    let index = if wide { size_of::<u32>() } else { 0 };
    at.checked_add(size_of::<u16>())?.checked_add(index)
}

/// The edges at `at`, a u16 count and that many components one after another, and where the last
/// one ends.
fn edges(reader: &Reader<'_>, at: usize) -> Option<(Named, usize)> {
    edges_apart(reader, at, Some)
}

/// [`edges`], where `after` gives the place that follows an edge from the end of that edge.
fn edges_apart(
    reader: &Reader<'_>,
    at: usize,
    after: impl Fn(usize) -> Option<usize>,
) -> Option<(Named, usize)> {
    let count = reader.pu16(at).ok().filter(|count| *count > 0)?;
    let mut next = at.checked_add(size_of::<u16>())?;
    let mut edges = Vec::new();
    for _ in 0..count {
        let end = *reader.ends.get(&next)?;
        edges.push(reader.component(next));
        next = after(end)?;
    }
    Some((edges, next))
}

/// What the reference of the first direction in `after` names.
fn direction(reader: &Reader<'_>, after: &[Trace]) -> Option<WalkedEntity> {
    let mut objects = after.iter();
    objects.find(|object| &*object.class == DIRECTION)?;
    let wrapper = objects.next()?;
    reader.component(wrapper.body)
}

fn parting_line(reader: &Reader<'_>, data: &Trace, after: &[Trace]) -> Option<WalkedMold> {
    let (edges, end) = edges(reader, after_owner(reader, data.body)?)?;
    let spec = after.iter().position(|object| object.at == end)?;
    let after = &after[spec..];
    if &*after[0].class != DIRECTION {
        return None;
    }
    // The draft angle and a zero u32 stand before the body.
    let body = after.iter();
    let mut body = body.filter(|object| &*object.class == "moCompAtomBody_c");
    let closing = body.next()?.at.checked_sub(size_of::<u32>())?;
    let draft = reader.pf64(closing.checked_sub(size_of::<f64>())?).ok()?;
    let is_angle = reader.zeros(closing, size_of::<u32>())
        && (0.0..std::f64::consts::FRAC_PI_2).contains(&draft);
    is_angle.then(|| WalkedMold::PartingLine {
        edges,
        direction: direction(reader, after),
        draft,
    })
}

fn shut_off(reader: &Reader<'_>, data: &Trace, after: &[Trace]) -> Option<WalkedMold> {
    let count = reader.pu16(after_owner(reader, data.body)?).ok()?;
    let mut links = after.iter();
    let mut loops = Vec::new();
    for _ in 0..count {
        let link = links.find(|object| &*object.class == "moldLoopLink_c")?;
        let (edges, word) = edges_apart(reader, link.body, |end| after_loop_edge(reader, end))?;
        loops.push((edges, reader.pu32(word).ok()?));
    }
    (!loops.is_empty()).then_some(WalkedMold::ShutOff(loops))
}

fn parting_surface(reader: &Reader<'_>, after: &[Trace]) -> Option<WalkedMold> {
    // The faces of the feature can stand before the edges, and hold components.
    let mut inside = 0;
    let first = after.iter().find(|object| {
        let whole = object.at >= inside;
        inside = inside.max(reader.ends.get(&object.at).copied().unwrap_or(0));
        whole && (&*object.class == EDGE || object.class.starts_with("moDisplay"))
    })?;
    if &*first.class != EDGE {
        return None;
    }
    let (edges, _) = edges(reader, first.at.checked_sub(size_of::<u16>())?)?;
    Some(WalkedMold::PartingSurface {
        edges,
        direction: direction(reader, after),
    })
}

fn split(reader: &Reader<'_>, data: &Trace, after: &[Trace]) -> Option<WalkedMold> {
    let at = after_owner(reader, data.body)?;
    let (core, at) = surface_bodies(reader, at, after)?;
    let (cavity, at) = surface_bodies(reader, at, after)?;
    let (parting, _) = surface_bodies(reader, at, after)?;
    Some(WalkedMold::Split([core, cavity, parting]))
}

/// The surface bodies at `at`, a u16 count and that many components, and where the list ends. The
/// identifiers of a body follow it: a u32 count, that many u32, i32 `-1` and two u32.
fn surface_bodies(reader: &Reader<'_>, at: usize, after: &[Trace]) -> Option<(Named, usize)> {
    let count = reader.pu16(at).ok()?;
    let mut next = at.checked_add(size_of::<u16>())?;
    let mut bodies = Vec::new();
    for _ in 0..count {
        let body = after.iter().find(|object| object.at == next)?;
        if &*body.class != "moCompSurfaceBody_c" {
            return None;
        }
        bodies.push(reader.component(next));
        let end = *reader.ends.get(&next)?;
        let identifiers = usize::try_from(reader.pu32(end).ok()?).ok()?;
        let close = identifiers
            .checked_mul(size_of::<u32>())?
            .checked_add(end)?
            .checked_add(size_of::<u32>())?;
        if !reader.eq(close, &[0xff; 4]) {
            return None;
        }
        next = close.checked_add(3 * size_of::<u32>())?;
    }
    Some((bodies, next))
}

#[cfg(test)]
mod tests;
