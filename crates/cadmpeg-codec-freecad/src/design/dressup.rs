// SPDX-License-Identifier: Apache-2.0
//! Fillets, chamfers, thicknesses, and drafts as their properties store them.

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::{FiniteReal, InteriorAngle, NonZeroLength, PositiveLength, SlopeAngle};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use super::operand::{Links, ReadEdges, ReadFaces, ReadSelection};
use super::{
    axis_reference, bool_property, bool_selector, enumeration_selector, nonempty_link,
    plane_reference, property, scalar_named, scalar_value, DesignReferenceGraph, PropertyRecord,
    MAX_SKETCH_RECORDS,
};
use crate::layout::fillet_edge_item;

/// One fillet of one radius.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadFillet {
    pub(super) edges: ReadEdges,
    pub(super) radius: PositiveLength,
}

/// The size of a chamfer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum ReadChamferSize {
    Distance(PositiveLength),
    Distances {
        first: PositiveLength,
        second: PositiveLength,
    },
    DistanceAngle {
        distance: PositiveLength,
        angle: InteriorAngle,
    },
}

/// One chamfer of one size.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadChamfer {
    pub(super) edges: ReadEdges,
    pub(super) size: ReadChamferSize,
    /// Whether the two sides of the edge exchange their distances.
    pub(super) flip: bool,
    /// Whether the first face of each edge, in the order of its shape, goes
    /// along the edge against the edge's own direction. The first size is on
    /// that face. `None` where the shape does not show it, or where the sizes
    /// are equal.
    pub(super) against: Option<Vec<bool>>,
}

/// The `Mode` of an offset or a thickness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadOffsetMode {
    Skin,
    Pipe,
    RectoVerso,
}

/// The `Join` of an offset or a thickness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadOffsetJoin {
    Arc,
    Tangent,
    Intersection,
}

/// Which thickness the object is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ThicknessClass {
    PartDesign { reversed: bool },
    Part,
}

/// One thickness: the faces it opens and the wall it keeps.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadThickness {
    pub(super) class: ThicknessClass,
    pub(super) faces: ReadFaces,
    /// The stored value, with its sign.
    pub(super) value: NonZeroLength,
    pub(super) mode: Option<ReadOffsetMode>,
    pub(super) join: ReadOffsetJoin,
    pub(super) intersection: Option<bool>,
    pub(super) self_intersection: Option<bool>,
}

impl ReadThickness {
    /// The wall thickness, without its side.
    pub(super) fn wall(&self) -> Option<PositiveLength> {
        PositiveLength::new(self.value.get().abs())
    }

    /// Whether the wall grows away from the material.
    pub(super) fn outward(&self) -> bool {
        let positive = self.value.get() > 0.0;
        match self.class {
            ThicknessClass::PartDesign { reversed } => positive != reversed,
            ThicknessClass::Part => positive,
        }
    }
}

/// Where a draft takes its pull direction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ReadPullSource {
    /// Along the normal of the neutral plane.
    NeutralPlane,
    /// Along the line the `PullDirection` property links.
    Link(ReadSelection),
}

/// One draft of one angle about a neutral plane.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadDraft {
    pub(super) faces: ReadFaces,
    /// The `NeutralPlane` selection.
    pub(super) neutral: ReadSelection,
    /// The resolved neutral plane origin and normal, when read from the linked datum.
    pub(super) neutral_plane: Option<(FinitePoint3, UnitVector3)>,
    pub(super) pull_source: ReadPullSource,
    /// The pull direction before `Reversed`.
    pub(super) pull: Option<UnitVector3>,
    pub(super) reversed: bool,
    /// The stored angle, before `Reversed`.
    pub(super) angle: SlopeAngle,
}

/// The fillet an object of class `kind` states. `None` where an edge has its
/// own radius or a property holds no value a fillet can use.
pub(super) fn read_fillet(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
    entries: &std::collections::HashMap<&str, &[u8]>,
    links: &Links<'_>,
) -> Result<Option<ReadFillet>, CodecError> {
    if kind != "Part::Fillet" {
        let edges = required!(design_edges(ctx, kind, properties, links)?);
        let radius = required!(PositiveLength::from_assigned_real(required!(scalar_named(
            ctx, properties, "Radius"
        )?)));
        return Ok(Some(ReadFillet { edges, radius }));
    }
    let (edges, values) = required!(part_edges(ctx, properties, entries, links)?);
    let [first, _] = required!(values.first()).values;
    let radius = required!(PositiveLength::new(first));
    if !values
        .iter()
        .all(|edge| edge.values[0] == radius.get() && edge.values[1] == radius.get())
    {
        return Ok(None);
    }
    Ok(Some(ReadFillet { edges, radius }))
}

/// The chamfer an object of class `kind` states. `None` where an edge has its
/// own size or a property holds no value a chamfer can use.
pub(super) fn read_chamfer(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
    entries: &std::collections::HashMap<&str, &[u8]>,
    program_version: Option<&str>,
    links: &Links<'_>,
) -> Result<Option<ReadChamfer>, CodecError> {
    if kind != "Part::Chamfer" {
        let edges = required!(design_edges(ctx, kind, properties, links)?);
        let size = required!(chamfer_size(ctx, properties)?);
        let flip = kind == "PartDesign::Chamfer"
            && required!(bool_selector(ctx, properties, "FlipDirection", false)?);
        // A restore exchanges the two sides of a file older than version 1.
        let legacy_flip = kind == "PartDesign::Chamfer"
            && program_version.is_some_and(|version| version.starts_with('0'))
            && scalar_named(ctx, properties, "ChamferType")?
                .is_some_and(|value| value.get() == 1.0 || value.get() == 2.0);
        return Ok(Some(ReadChamfer {
            edges,
            size,
            flip: flip != legacy_flip,
            against: None,
        }));
    }
    let (edges, values) = required!(part_edges(ctx, properties, entries, links)?);
    let [first_raw, second_raw] = required!(values.first()).values;
    let first = required!(PositiveLength::new(first_raw));
    let second = required!(PositiveLength::new(second_raw));
    if !values
        .iter()
        .all(|edge| edge.values[0] == first.get() && edge.values[1] == second.get())
    {
        return Ok(None);
    }
    let size = if first == second {
        ReadChamferSize::Distance(first)
    } else {
        ReadChamferSize::Distances { first, second }
    };
    Ok(Some(ReadChamfer {
        edges,
        size,
        flip: false,
        against: None,
    }))
}

fn chamfer_size(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
) -> Result<Option<ReadChamferSize>, CodecError> {
    let mode = match property(properties, "ChamferType") {
        None => 0,
        Some(property) => match required!(scalar_value(ctx, property)?).get() {
            value if value > -1.0 && value < 1.0 => 0,
            value if (1.0..2.0).contains(&value) => 1,
            value if (2.0..3.0).contains(&value) => 2,
            _ => return Ok(None),
        },
    };
    let length = |name| -> Result<_, CodecError> {
        Ok(scalar_named(ctx, properties, name)?.and_then(PositiveLength::from_assigned_real))
    };
    let first = required!(length("Size")?);
    Ok(Some(match mode {
        0 => ReadChamferSize::Distance(first),
        1 => ReadChamferSize::Distances {
            first,
            second: required!(length("Size2")?),
        },
        _ => ReadChamferSize::DistanceAngle {
            distance: first,
            angle: required!(scalar_named(ctx, properties, "Angle")?
                .map(FiniteReal::get)
                .filter(|angle| *angle > 0.0 && *angle < 180.0)
                .and_then(|angle| InteriorAngle::new(angle.to_radians()))),
        },
    }))
}

/// The edges of a treatment that names them in `Base`.
fn design_edges(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
) -> Result<Option<ReadEdges>, CodecError> {
    let base = property(properties, "Base").map(|property| links.selection(property));
    if matches!(kind, "PartDesign::Fillet" | "PartDesign::Chamfer")
        && required!(bool_selector(ctx, properties, "UseAllEdges", false)?)
    {
        return Ok(Some(ReadEdges::All(base)));
    }
    Ok(base.map(|base| ReadEdges::Named {
        base,
        numbers: None,
        resolved: Vec::new(),
    }))
}

/// The edges of a Part treatment, which `Edges` numbers, and the sizes it
/// gives them.
pub(super) fn part_edges(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    entries: &std::collections::HashMap<&str, &[u8]>,
    links: &Links<'_>,
) -> Result<Option<(ReadEdges, Vec<PartFilletEdge>)>, CodecError> {
    let base = links.selection(required!(property(properties, "Base")));
    let edges = required!(property(properties, "Edges"));
    let values = required!(part_fillet_edge_values(ctx, edges, entries)?);
    let numbers = values.iter().map(|edge| edge.index).collect();
    Ok(Some((
        ReadEdges::Named {
            base,
            numbers: Some((edges.id.clone(), numbers)),
            resolved: Vec::new(),
        },
        values,
    )))
}

/// The thickness an object of class `kind` states. `None` where it selects
/// nothing or a property holds no value a thickness can use.
pub(super) fn read_thickness(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
) -> Result<Option<ReadThickness>, CodecError> {
    let value = required!(NonZeroLength::new(
        required!(scalar_named(ctx, properties, "Value")?).get()
    ));
    let part = kind == "Part::Thickness";
    let selection = required!(property(properties, if part { "Faces" } else { "Base" }));
    if selection.links().is_empty() {
        return Ok(None);
    }
    let mode = match property(properties, "Mode") {
        Some(_) => Some(required!(offset_mode(ctx, kind, properties)?)),
        None => None,
    };
    Ok(Some(ReadThickness {
        class: if part {
            ThicknessClass::Part
        } else {
            ThicknessClass::PartDesign {
                reversed: bool_property(ctx, properties, "Reversed")?.unwrap_or(false),
            }
        },
        faces: ReadFaces::unresolved(links.selection(selection)),
        value,
        mode,
        join: required!(offset_join(ctx, kind, properties)?),
        intersection: bool_property(ctx, properties, "Intersection")?,
        self_intersection: bool_property(ctx, properties, "SelfIntersection")?,
    }))
}

pub(super) fn offset_mode(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
) -> Result<Option<ReadOffsetMode>, CodecError> {
    Ok(
        match required!(enumeration_selector(ctx, properties, "Mode", 0)?) {
            0 => Some(ReadOffsetMode::Skin),
            1 => Some(ReadOffsetMode::Pipe),
            2 if kind != "Part::Offset2D" => Some(ReadOffsetMode::RectoVerso),
            _ => None,
        },
    )
}

pub(super) fn offset_join(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
) -> Result<Option<ReadOffsetJoin>, CodecError> {
    Ok(
        match required!(enumeration_selector(ctx, properties, "Join", 0)?) {
            0 => Some(ReadOffsetJoin::Arc),
            1 if kind == "PartDesign::Thickness" => Some(ReadOffsetJoin::Intersection),
            1 => Some(ReadOffsetJoin::Tangent),
            2 => Some(ReadOffsetJoin::Intersection),
            _ => None,
        },
    )
}

/// The draft the properties state. `None` where it selects nothing or a
/// property holds no value a draft can use.
pub(super) fn read_draft(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
    references: DesignReferenceGraph<'_>,
) -> Result<Option<ReadDraft>, CodecError> {
    let faces = required!(property(properties, "Base"));
    let neutral = required!(property(properties, "NeutralPlane"));
    let linked = property(properties, "PullDirection").filter(|property| {
        property
            .links()
            .iter()
            .any(|link| nonempty_link(link.as_ref()))
    });
    let neutral_plane = plane_reference(
        properties,
        "NeutralPlane",
        references.objects,
        references.properties_by_owner,
    );
    let (pull_source, pull) = match linked {
        Some(property) => {
            let selection = links.selection(property);
            match axis_reference(
                ctx,
                properties,
                "PullDirection",
                references,
                super::axis_line::Edges::Lines,
            )? {
                Some(axis) => (
                    ReadPullSource::Link(super::axis_line::picked(selection, axis.pick)),
                    Some(axis.direction),
                ),
                None => (ReadPullSource::Link(selection), None),
            }
        }
        None => (
            ReadPullSource::NeutralPlane,
            neutral_plane.map(|(_, direction)| direction),
        ),
    };
    let angle = required!(scalar_named(ctx, properties, "Angle")?);
    Ok(Some(ReadDraft {
        faces: ReadFaces::unresolved(links.selection(faces)),
        neutral: links.selection(neutral),
        neutral_plane: neutral_plane
            .and_then(|(origin, normal)| Some((FinitePoint3::new(origin)?, normal))),
        pull_source,
        pull,
        reversed: bool_property(ctx, properties, "Reversed")?.unwrap_or(false),
        angle: required!(SlopeAngle::new(angle.get().to_radians())),
    }))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct PartFilletEdge {
    pub(super) index: i32,
    pub(super) values: [f64; 2],
}

fn part_fillet_edge_values(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
    entries: &std::collections::HashMap<&str, &[u8]>,
) -> Result<Option<Vec<PartFilletEdge>>, CodecError> {
    let Some(entry_name) = property.side_entries().first() else {
        return Ok(None);
    };
    let Some(data) = entries.get(entry_name.as_str()).copied() else {
        return Ok(None);
    };
    let mut view = View::over_retained(data);
    let Some(count) = view.u32_le() else {
        return Ok(None);
    };
    let count_usize = usize::try_from(count)
        .map_err(|_| CodecError::malformed(format_args!("FreeCAD count {count} exceeds usize")))?;
    if count_usize > MAX_SKETCH_RECORDS {
        return Ok(None);
    }
    if view
        .counted(u64::from(count), fillet_edge_item::LEN)
        .is_none()
    {
        return Ok(None);
    }
    let mut values = ctx.alloc_filled(
        count_usize,
        PartFilletEdge {
            index: 0,
            values: [0.0; 2],
        },
        "freecad fillet edges",
    )?;
    for value in &mut values {
        let Some((index, first, second)) =
            (|| Some((view.i32_le()?, view.f64_le()?, view.f64_le()?)))()
        else {
            return Ok(None);
        };
        *value = PartFilletEdge {
            index,
            values: [first, second],
        };
    }
    Ok(view.is_empty().then_some(values))
}
