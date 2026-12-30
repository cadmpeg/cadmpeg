// SPDX-License-Identifier: Apache-2.0
//! Cable routes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::route::{CableRoute, CableSection, CableSpan, InstalledCable, RouteAnchor};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::PositiveLength;
use serde_json::{Map, Value};

use super::fields::Fields;
use super::records::{Decoded, Records};
use super::{make, sketch};
use crate::document::{is_list, list};

fn point(value: &Value) -> Option<FinitePoint3> {
    make::point3(sketch::numbers3(Some(value))?)
}

pub(super) fn points(value: &Value) -> Option<Vec<FinitePoint3>> {
    value.as_array()?.iter().map(point).collect()
}

fn section(value: &Value) -> Option<CableSection> {
    let length = |key: &str| PositiveLength::new(value.get(key)?.as_f64()?);
    (value.get("kind")? == "ribbon").then_some(())?;
    Some(CableSection::Ribbon {
        width: length("width")?,
        thickness: length("thickness")?,
    })
}

fn installed(value: &Value) -> Option<InstalledCable> {
    let mut installed = InstalledCable::new();
    installed.anchors = points(value.get("anchors")?)?;
    installed.spans = value
        .get("spans")?
        .as_array()?
        .iter()
        .map(|span| {
            let mut read = CableSpan::new(PositiveLength::new(span.get("length_mm")?.as_f64()?)?);
            read.points = points(span.get("points")?)?;
            Some(read)
        })
        .collect::<Option<_>>()?;
    installed.directions = value
        .get("directions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|direction| match direction {
            Value::Null => Some(None),
            _ => make::unit3(sketch::numbers3(Some(direction))?).map(Some),
        })
        .collect::<Option<_>>()?;
    Some(installed)
}

fn anchor(records: &Records<'_>, record: &Value, omitted: &mut Vec<String>) -> Option<RouteAnchor> {
    let fields = &mut Fields::of(record);
    let path = fields.take("occurrence", |path| records.path(path))?;
    // The component is that of the occurrence.
    fields.skip(&["component"]);
    let mut anchor = RouteAnchor::new(
        path,
        fields.take("point", point)?,
        fields.flag("round"),
        fields.flag("slides"),
    );
    let unit = |value: &Value| make::unit3(sketch::numbers3(Some(value))?);
    anchor.bend_radius = fields.number("radius", PositiveLength::new);
    anchor.direction = fields.take("direction", unit);
    anchor.face_normal = fields.take("normal", unit);
    let stated = fields.rest();
    anchor.native_options = stated.options;
    omitted.extend(stated.omitted);
    Some(anchor)
}

fn route(records: &Records<'_>, record: &Value) -> Option<(CableRoute, Vec<String>)> {
    let fields = &mut Fields::of(record);
    let id = fields.take("id", Value::as_u64)?;
    let mut route = CableRoute::new(make::route_id(&id.to_string()), records.root.clone());
    let mut omitted = Vec::new();
    route.anchors = fields.all("anchors", |record| anchor(records, record, &mut omitted))?;
    if route.anchors.len() < 2 {
        return None;
    }
    let gaps = route.anchors.len().checked_sub(1)?;
    route.name = fields.text("name");
    route.section = fields.take("section", section);
    if route.section.is_none() {
        route.section = fields
            .number("od", PositiveLength::new)
            .map(|diameter| CableSection::Round { diameter });
    }
    route.span_lengths = fields
        .take("lengths", |lengths| {
            let lengths = lengths.as_array().filter(|lengths| lengths.len() == gaps)?;
            let length = |length: &Value| PositiveLength::new(length.as_f64()?);
            lengths.iter().map(length).collect::<Option<_>>()
        })
        .unwrap_or_default();
    let expected_anchors = gaps.checked_add(1)?;
    route.installed = fields.take("accepted", |value| {
        installed(value).filter(|installed| {
            installed.spans.len() == gaps
                && installed.anchors.len() == expected_anchors
                && [0, expected_anchors].contains(&installed.directions.len())
        })
    });
    let stated = fields.rest();
    route.native_options = stated.options;
    omitted.extend(stated.omitted);
    Some((route, omitted))
}

/// The cable routes of `document`.
pub(super) fn decode(records: &Records<'_>, document: &Map<String, Value>) -> Decoded<CableRoute> {
    const SECTION: &str = "cable_routes";
    let mut decoded = Decoded::default();
    if !is_list(document, SECTION) {
        decoded.unread(SECTION, "the section, which is no list");
    }
    for (record, index) in list(document, SECTION).iter().zip(0_usize..) {
        match route(records, record) {
            Some((route, omitted))
                if !decoded
                    .records
                    .iter()
                    .any(|(known, _): &(CableRoute, _)| known.id == route.id) =>
            {
                if !omitted.is_empty() {
                    decoded.unread_sections.insert(SECTION);
                }
                decoded.records.push((route, omitted));
            }
            _ => decoded.unread(SECTION, format!("route record {index}")),
        }
    }
    decoded
}
