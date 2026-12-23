// SPDX-License-Identifier: Apache-2.0
//! The points, lines, planes, and axis systems that the results of a naming
//! report tag (`docs/formats/catia.md` §7.7, Tagged groups).

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::index::FastBuildHasher;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use super::b5::graph::{one_face_on_each_plane, AXIS_SYSTEM_CARRIERS};
use super::chart_curve::{lane_values, ChartCurve};
use super::e5;
use super::named_carrier::{CarrierClass, NamedCarrier};
use crate::container::{logical_record_streams, ContainerScan};
use crate::naming_report::NamingReport;
use crate::wire::bytes::{
    allocation_reference, compact_int, f64_le, f64_point, AllocationReferenceEncoding as Encoding,
};
use crate::wire::records::stated_journal_records;
use crate::wire::tokens::object_ref;

/// The arc ordinals of a station with a four-byte ordinal.
const WIDE_ORDINALS: std::ops::Range<u32> = 1..1 << 20;

/// The geometry of one group.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum StoredElement {
    Point(FinitePoint3),
    /// The two ends of a line, in stored order.
    Line([FinitePoint3; 2]),
    Plane(PlaneSurface),
    AxisSystem {
        origin: FinitePoint3,
        /// The X, Y, and Z axes.
        axes: [UnitVector3; 3],
    },
}

/// The distinct elements that the results of `reports` tag, by the entity of
/// the result. A result without exactly one tag has no element.
pub(crate) fn read(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    reports: &[NamingReport],
) -> Result<BTreeMap<u32, Vec<StoredElement>>, CodecError> {
    let tagged = reports
        .iter()
        .flat_map(|report| &report.results)
        .filter_map(|result| match result.tags.as_slice() {
            &[tag] => Some((result.entity, tag)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let mut elements = BTreeMap::new();
    if tagged.is_empty() {
        return Ok(elements);
    }
    let streams = logical_record_streams(ctx, scan)?;
    let mut journals = false;
    for store in streams.iter().filter_map(|stream| Store::journal(stream)) {
        journals = true;
        store.admit(&tagged, &mut elements);
    }
    if !journals {
        if let Some(stream) = &scan.e5_records {
            Store::e5(stream.bytes(&scan.data)).admit(&tagged, &mut elements);
        }
    }
    Ok(elements)
}

/// The class of a record on the way from a group to its geometry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Group,
    /// The vertices of a point group. The same E5 class is also the incidence
    /// of a vertex on a surface.
    PointSet,
    Wire,
    Sheet,
    Vertex,
    Edge,
    Face,
    /// The incidences of a vertex.
    Roster,
    PointIncidence,
    SurfaceIncidence,
    CurveIncidence,
    /// Curves that correspond to each other.
    CurveMap,
    Plane,
    Line,
    /// A line in the chart of a surface.
    ChartLine,
    /// A circle in the chart of a surface.
    ChartCircle,
}

impl Class {
    fn journal(class: u8) -> Option<Self> {
        Some(match class {
            0x5b => Self::Group,
            0x64 => Self::PointSet,
            0x5c => Self::Wire,
            0x61 => Self::Sheet,
            0x5d => Self::Vertex,
            0x5e => Self::Edge,
            0x5f => Self::Face,
            0x05 => Self::Roster,
            0x02 => Self::PointIncidence,
            0x04 => Self::SurfaceIncidence,
            0x06 => Self::CurveIncidence,
            0x24 | 0x25 => Self::CurveMap,
            0x27 => Self::Plane,
            0x0e => Self::Line,
            0x18 => Self::ChartLine,
            0x19 => Self::ChartCircle,
            _ => return None,
        })
    }

    fn e5(class: u8) -> Option<Self> {
        Some(match class {
            0xf4 => Self::Group,
            0x0c => Self::PointSet,
            0xf6 => Self::Wire,
            0x08 => Self::Sheet,
            0xfe => Self::Vertex,
            0xff => Self::Edge,
            0x00 => Self::Face,
            0x0d => Self::Roster,
            0x0a | 0x0b => Self::PointIncidence,
            0x0e => Self::CurveIncidence,
            0xc0 => Self::CurveMap,
            0xc8 => Self::Plane,
            0x64 => Self::Line,
            0x96 => Self::ChartLine,
            0x97 => Self::ChartCircle,
            _ => return None,
        })
    }
}

/// How the records of a store name each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    /// By allocation address.
    Addressed,
    /// By object identity, in an object stream.
    Object,
    /// By record identity, in an E5 stream.
    E5,
}

struct Record<'s> {
    name: Option<u32>,
    class: Option<Class>,
    payload: &'s [u8],
}

/// The name that a reference states. A selector states none.
#[derive(Clone, Copy)]
struct Link(Option<u32>);

/// Where a curve incidence lies on one of its curves.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Station {
    Unstated,
    /// The lower or the upper end of the parameter range.
    End(usize),
    At(f64),
}

impl Station {
    fn on(self, range: [f64; 2]) -> Option<f64> {
        match self {
            Self::Unstated => None,
            Self::End(end) => range.get(end).copied(),
            Self::At(at) => Some(at),
        }
    }

    /// The stations on the `count` curves of an incidence, from the bytes
    /// after its references (§6.3).
    fn read(count: usize, tail: &[u8]) -> Option<Vec<Self>> {
        match tail {
            [0x84] if count == 2 => return Some(vec![Self::Unstated, Self::End(1)]),
            [0x88] if count == 2 => return Some(vec![Self::Unstated, Self::End(0)]),
            [0x80, lane @ ..] if count >= 2 => {
                let stored = 8 * (count - 1);
                if matches!(lane.len().checked_sub(stored), Some(0 | 1)) {
                    return Some(
                        std::iter::once(Self::Unstated)
                            .chain(lane_values(&lane[..stored])?.into_iter().map(Self::At))
                            .collect(),
                    );
                }
            }
            _ => {}
        }
        let lane = match tail.split_first() {
            Some((&lead, lane)) if usize::from(lead) == 0x80 + count => lane,
            _ if View::u32_le_at(tail, 0).map(usize::try_from) == Some(Ok(count))
                && tail.len() == 12 * count + 4 =>
            {
                &tail[4..]
            }
            _ if tail.len() == 12 * count => tail,
            _ => return None,
        };
        let wide = |at: &mut usize| {
            let ordinal = View::u32_le_at(lane, *at)?;
            *at += 4;
            WIDE_ORDINALS.contains(&ordinal).then_some(ordinal)
        };
        let compact = |at: &mut usize| compact_int(lane, at);
        Self::with_ordinals(count, lane, wide).or_else(|| Self::with_ordinals(count, lane, compact))
    }

    /// `count` scalars that an arc ordinal follows each. One more byte can
    /// end the lane.
    fn with_ordinals(
        count: usize,
        lane: &[u8],
        ordinal: impl Fn(&mut usize) -> Option<u32>,
    ) -> Option<Vec<Self>> {
        let mut at = 0;
        let mut stations = Vec::new();
        for _ in 0..count {
            stations.push(Self::At(f64_le(lane, at)?.get()));
            at += 8;
            ordinal(&mut at)?;
        }
        matches!(lane.len().checked_sub(at), Some(0 | 1)).then_some(stations)
    }
}

/// The model point at `uv` in the chart of `plane`.
fn lift(plane: &PlaneSurface, [u, v]: [f64; 2]) -> Option<FinitePoint3> {
    let origin = plane.origin().get();
    let across = *plane.frame().reference().as_raw();
    let up = *plane.frame().binormal().as_raw();
    FinitePoint3::new(Point3::new(
        origin.x + u * across.x + v * up.x,
        origin.y + u * across.y + v * up.y,
        origin.z + u * across.z + v * up.z,
    ))
}

/// The records of one stream by name.
struct Store<'s> {
    form: Form,
    records: Vec<Record<'s>>,
    /// The position of each name. A repeated name has none.
    positions: HashMap<u32, Option<usize>, FastBuildHasher>,
}

impl<'s> Store<'s> {
    fn new(form: Form, records: Vec<Record<'s>>) -> Self {
        let mut positions = HashMap::default();
        for (position, record) in records.iter().enumerate() {
            if let Some(name) = record.name {
                positions
                    .entry(name)
                    .and_modify(|stored| *stored = None)
                    .or_insert(Some(position));
            }
        }
        Self {
            form,
            records,
            positions,
        }
    }

    /// The records of the journal that `stream` states.
    fn journal(stream: &'s [u8]) -> Option<Self> {
        let frames = stated_journal_records(stream)?;
        let form = if frames
            .iter()
            .all(|frame| frame.token().allocation_delta().is_some())
        {
            Form::Addressed
        } else {
            Form::Object
        };
        let mut address = Some(0_i64);
        let records = frames
            .iter()
            .map(|frame| {
                let name = if form == Form::Addressed {
                    address = address
                        .zip(frame.token().allocation_delta())
                        .and_then(|(address, step)| address.checked_add(step));
                    address.and_then(|address| u32::try_from(address).ok())
                } else {
                    Some(frame.header_token())
                };
                Some(Record {
                    name,
                    class: Class::journal(frame.class()),
                    payload: stream.get(frame.payload()?)?,
                })
            })
            .collect::<Option<_>>()?;
        Some(Self::new(form, records))
    }

    fn e5(stream: &'s [u8]) -> Self {
        let records = e5::records::e5_frames(stream)
            .filter_map(|record| {
                let (name, payload) = record.read(stream)?;
                Some(Record {
                    name: Some(name),
                    class: Class::e5(record.class),
                    payload,
                })
            })
            .collect();
        Self::new(Form::E5, records)
    }

    /// Add to `elements` the element of each entity and tag of `tagged`.
    fn admit(&self, tagged: &[(u32, u32)], elements: &mut BTreeMap<u32, Vec<StoredElement>>) {
        for &(entity, tag) in tagged {
            if let Some(element) = self.element(tag) {
                let stored = elements.entry(entity).or_default();
                if !stored.contains(&element) {
                    stored.push(element);
                }
            }
        }
    }

    /// The element of the group that `tag` names. A group with another number
    /// of members than one has none.
    fn element(&self, tag: u32) -> Option<StoredElement> {
        let group = self.find(Link(Some(tag)), Class::Group)?;
        let member = self.only(group)?;
        match self.records[member].class? {
            Class::PointSet => {
                let (vertices, _) = self.references(member)?;
                self.vertex(*vertices.first()?).map(StoredElement::Point)
            }
            Class::Wire => {
                let edge = self.only(member)?;
                (self.records[edge].class? == Class::Edge).then_some(())?;
                self.ends(edge).map(StoredElement::Line)
            }
            Class::Sheet => self.sheet(group, member),
            _ => None,
        }
    }

    fn at(&self, Link(name): Link) -> Option<usize> {
        self.positions.get(&name?).copied().flatten()
    }

    fn find(&self, link: Link, class: Class) -> Option<usize> {
        self.at(link)
            .filter(|&index| self.records[index].class == Some(class))
    }

    /// The one member of the record `index`.
    fn only(&self, index: usize) -> Option<usize> {
        match self.references(index)?.0.as_slice() {
            &[member] => self.at(member),
            _ => None,
        }
    }

    /// The reference at `at` in the payload of the record `index`.
    fn link(&self, index: usize, at: &mut usize) -> Option<Link> {
        let Record { name, payload, .. } = &self.records[index];
        if self.form != Form::Addressed {
            return Some(Link(Some(object_ref(payload, at)?)));
        }
        let reference = allocation_reference(payload, at)?;
        let own = (*name)?;
        Some(Link(match reference.encoding {
            Encoding::BackwardDistance | Encoding::WidthCoded => own
                .checked_sub(reference.value)
                .filter(|_| reference.value != 0),
            Encoding::OwnedChild
            | Encoding::TaggedU8
            | Encoding::TaggedU16
            | Encoding::TaggedU24 => own
                .checked_add(reference.value)
                .and_then(|name| name.checked_add(1)),
            Encoding::Selector2 => None,
        }))
    }

    /// The references that start the payload of the record `index`, and the
    /// bytes after them. An addressed record that always has one reference
    /// stores no count.
    fn references(&self, index: usize) -> Option<(Vec<Link>, &'s [u8])> {
        let Record { class, payload, .. } = self.records[index];
        let addressed = self.form == Form::Addressed;
        let uncounted = addressed
            && matches!(
                class,
                Some(
                    Class::PointSet
                        | Class::Vertex
                        | Class::SurfaceIncidence
                        | Class::ChartLine
                        | Class::ChartCircle
                )
            );
        let (count, mut at) = match payload {
            _ if uncounted => (1, 0),
            &[0x08, count, ..] if addressed => (count, 2),
            &[lead, ..] => (lead.checked_sub(0x80)?, 1),
            [] => return None,
        };
        let links = (0..count)
            .map(|_| self.link(index, &mut at))
            .collect::<Option<_>>()?;
        Some((links, payload.get(at..)?))
    }

    fn plane(&self, link: Link) -> Option<PlaneSurface> {
        let payload = self.records[self.find(link, Class::Plane)?].payload;
        let carrier = if self.form == Form::Addressed {
            CarrierClass::Plane.consolidated(payload)
        } else {
            CarrierClass::Plane.framed(payload)
        };
        match carrier? {
            NamedCarrier::Plane(plane) => Some(plane),
            NamedCarrier::Line { .. } | NamedCarrier::Point(_) => None,
        }
    }

    /// The plane of a one-face sheet, or the axis system of a sheet with one
    /// face on each of the three planes before its group.
    fn sheet(&self, group: usize, sheet: usize) -> Option<StoredElement> {
        let faces = self
            .references(sheet)?
            .0
            .into_iter()
            .map(|face| {
                let face = self.find(face, Class::Face)?;
                self.references(face)?.0.first().copied()
            })
            .collect::<Option<Vec<_>>>()?;
        if let &[surface] = faces.as_slice() {
            return self.plane(surface).map(StoredElement::Plane);
        }
        let start = group.checked_sub(AXIS_SYSTEM_CARRIERS.len())?;
        self.records[start..group]
            .iter()
            .map(|record| record.class)
            .eq(AXIS_SYSTEM_CARRIERS.map(Class::journal))
            .then_some(())?;
        let planes = [start, start + 1, start + 2];
        one_face_on_each_plane(&planes, &faces, |&surface, &plane| {
            self.at(surface) == Some(plane)
        })
        .then_some(())?;
        let [z, x, y] = planes.map(|plane| self.plane(Link(self.records[plane].name)));
        let (z, x, y) = (z?, x?, y?);
        Some(StoredElement::AxisSystem {
            origin: z.origin(),
            axes: [x, y, z].map(|plane| *plane.frame().axis()),
        })
    }

    /// The two ends of the record `edge`, in stored order.
    fn ends(&self, edge: usize) -> Option<[FinitePoint3; 2]> {
        let links = if self.form == Form::Addressed {
            let mut at = 0;
            let mut links = Vec::new();
            while at < self.records[edge].payload.len() {
                links.push(self.link(edge, &mut at)?);
            }
            links
        } else {
            self.references(edge)?.0
        };
        let ((Form::Addressed, &[start, end, _, _, _] | &[_, start, end, _, _, _])
        | (Form::Object | Form::E5, &[_, start, end, _, _])) = (self.form, links.as_slice())
        else {
            return None;
        };
        Some([self.vertex(start)?, self.vertex(end)?])
    }

    /// The point of a vertex, from the first of its incidences that has a
    /// reading.
    fn vertex(&self, link: Link) -> Option<FinitePoint3> {
        let vertex = self.find(link, Class::Vertex)?;
        let first = self.at(*self.references(vertex)?.0.first()?)?;
        if self.records[first].class? != Class::Roster {
            return self.incidence(first);
        }
        let (incidences, _) = self.references(first)?;
        incidences
            .into_iter()
            .find_map(|incidence| self.incidence(self.at(incidence)?))
    }

    fn incidence(&self, index: usize) -> Option<FinitePoint3> {
        let Record { class, payload, .. } = self.records[index];
        match (class?, self.form) {
            (Class::PointIncidence, Form::Addressed) => {
                (payload.len() == 24).then(|| f64_point(payload, 0))?
            }
            (Class::PointIncidence, Form::Object) => match payload {
                [0x80, point @ ..] if point.len() == 24 => f64_point(point, 0),
                _ => None,
            },
            (Class::PointIncidence, Form::E5) => {
                let (_, point) = self.references(index)?;
                (point.len() == 24).then(|| f64_point(point, 0))?
            }
            (Class::SurfaceIncidence, _) | (Class::PointSet, Form::E5) => {
                let (surfaces, uv) = self.references(index)?;
                let &[u, v] = lane_values(uv)?.as_slice() else {
                    return None;
                };
                lift(&self.plane(*surfaces.first()?)?, [u, v])
            }
            (Class::CurveIncidence, _) => {
                let (curves, tail) = self.references(index)?;
                let stations = Station::read(curves.len(), tail)?;
                curves
                    .into_iter()
                    .zip(stations)
                    .find_map(|(curve, station)| self.on_curve(self.at(curve)?, station))
            }
            _ => None,
        }
    }

    /// The point at `station` of a curve. A map has the parameter of its first
    /// curve.
    fn on_curve(&self, index: usize, station: Station) -> Option<FinitePoint3> {
        let index = if self.records[index].class? == Class::CurveMap {
            self.at(*self.references(index)?.0.first()?)?
        } else {
            index
        };
        let Record { class, payload, .. } = self.records[index];
        let curve = match class? {
            Class::Line => return self.on_line(payload, station),
            Class::ChartLine | Class::ChartCircle if self.form == Form::E5 => {
                e5::graph::chart_curve(class? == Class::ChartCircle, payload)?
            }
            Class::ChartLine | Class::ChartCircle => {
                let read = match (class?, self.form) {
                    (Class::ChartLine, Form::Addressed) => ChartCurve::addressed_line,
                    (Class::ChartLine, _) => ChartCurve::object_line,
                    (_, Form::Addressed) => ChartCurve::addressed_circle,
                    (_, _) => ChartCurve::object_circle,
                };
                read(self.references(index)?.1)?
            }
            _ => return None,
        };
        let surface = *self.references(index)?.0.first()?;
        lift(&self.plane(surface)?, curve.point(station.on(curve.range)?))
    }

    fn on_line(&self, payload: &[u8], station: Station) -> Option<FinitePoint3> {
        let carrier = if self.form == Form::Addressed {
            CarrierClass::Line.consolidated(payload)
        } else {
            CarrierClass::Line.framed(payload)
        };
        let NamedCarrier::Line { origin, direction } = carrier? else {
            return None;
        };
        let range = payload.len().checked_sub(16)?;
        let range = [
            f64_le(payload, range)?.get(),
            f64_le(payload, range + 8)?.get(),
        ];
        let at = station.on(range)?;
        let (origin, along) = (origin.get(), *direction.as_raw());
        FinitePoint3::new(Point3::new(
            origin.x + at * along.x,
            origin.y + at * along.y,
            origin.z + at * along.z,
        ))
    }
}

#[cfg(test)]
mod tests;
