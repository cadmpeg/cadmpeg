// SPDX-License-Identifier: Apache-2.0
//! Variable edge-fillet sets and their station operands.

use super::super::{
    content_header, length_reference, parse_references, property, reference_list, resolve_property,
    FilletSet, PmDcFeature, PmDcFeatureEnumFamily, PmDcFeaturePropertyKind,
    PmDcFeaturePropertyPayload, PmDcFeatureReferenceFamily, ProjectionIndex,
};
use super::NativeReason;
use crate::feature::operation::operands::EdgeRead;
use crate::pmdc::Cursor;
use cadmpeg_core::{
    decode::{DecodeContext, View},
    CodecError,
};
use cadmpeg_ir::scalar::PositiveLength;

pub(in crate::feature) fn parse_sets(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    parse_references(
        source,
        version,
        PmDcFeatureReferenceFamily::VariableFilletSets,
    )
}

pub(in crate::feature) fn parse_set(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let edges = cursor.reference("variable fillet edges")?;
    let stations = cursor.reference("variable fillet stations")?;
    let control = cursor.reference("variable fillet control")?;
    cursor.finish("variable fillet set")?;
    Ok(property(
        version,
        header,
        PmDcFeaturePropertyKind::VariableFilletSet {
            edges,
            stations,
            control,
        },
    ))
}

pub(in crate::feature) fn parse_station(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let point = cursor.reference("fillet station point")?;
    let radius = cursor.reference("fillet station radius")?;
    let edge = cursor.reference("fillet station edge")?;
    cursor.finish("fillet station")?;
    Ok(property(
        version,
        header,
        PmDcFeaturePropertyKind::FilletStation {
            point,
            radius,
            edge,
        },
    ))
}

pub(in crate::feature) fn parse_stations(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let items = reference_list(&mut cursor, 2, "fillet stations")?;
    let extra = reference_list(&mut cursor, 2, "fillet secondary stations")?;
    cursor.finish("fillet stations")?;
    Ok(property(
        version,
        header,
        PmDcFeaturePropertyKind::FilletStations { items, extra },
    ))
}

pub(in crate::feature) fn read(
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
) -> Result<Vec<FilletSet>, NativeReason> {
    let slots = source.properties.references();
    let get = |r: crate::pmdc::PmDcReference| {
        resolve_property(source.identity.segment_token.as_str(), r.index(), index)
            .ok_or(NativeReason::Set)
    };
    if slots.len() < 16 || slots[0].index() != 0 || slots[10].index() != 0 {
        return Err(NativeReason::Slots);
    }
    if !matches!(
        get(slots[11])?.kind,
        PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::Fillet,
            type_value: 2,
            value: 0
        }
    ) {
        return Err(NativeReason::Law);
    }
    if !super::explicit_selection_controls(source, false, |r| get(r).ok()) {
        return Err(NativeReason::Option);
    }
    let PmDcFeaturePropertyKind::References {
        family: PmDcFeatureReferenceFamily::VariableFilletSets,
        items,
    } = &get(slots[1])?.kind
    else {
        return Err(NativeReason::Sets);
    };
    let mut sets = Vec::new();
    for reference in items.references() {
        let PmDcFeaturePropertyKind::VariableFilletSet {
            edges,
            stations,
            control,
        } = &get(*reference)?.kind
        else {
            return Err(NativeReason::Set);
        };
        if !matches!(
            get(*control)?.kind,
            PmDcFeaturePropertyKind::Boolean { value: false, .. }
        ) {
            return Err(NativeReason::Continuity);
        }
        let collection = get(*edges)?;
        let PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::EdgeCollection,
            items: edges,
        } = &collection.kind
        else {
            return Err(NativeReason::Edges);
        };
        let [edge] = edges.references() else {
            return Err(NativeReason::ChainOrder);
        };
        let PmDcFeaturePropertyKind::FilletStations { items, extra } = &get(*stations)?.kind else {
            return Err(NativeReason::StationCount);
        };
        if items.references().len() < 2 || !extra.references().is_empty() {
            return Err(NativeReason::StationCount);
        }
        if !matches!(items.metadata(), Some(crate::pmdc::PmDcListMetadata::U32([count, 16])) if usize::try_from(*count).ok() == Some(items.references().len()))
        {
            return Err(NativeReason::StationCount);
        }
        let mut stations = Vec::new();
        for reference in items.references() {
            let PmDcFeaturePropertyKind::FilletStation {
                point,
                radius,
                edge: selected,
            } = &get(*reference)?.kind
            else {
                return Err(NativeReason::StationCount);
            };
            if selected != edge {
                return Err(NativeReason::ChainOrder);
            }
            let PmDcFeaturePropertyKind::WorkPoint { origin, .. } = &get(*point)?.kind else {
                return Err(NativeReason::StationPoint);
            };
            let point = cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
                origin[0].get() * 10.0,
                origin[1].get() * 10.0,
                origin[2].get() * 10.0,
            ))
            .ok_or(NativeReason::StationPoint)?;
            let value = length_reference(
                source.identity.segment_token.as_str(),
                radius.index(),
                index,
            )
            .and_then(|v| PositiveLength::new(v.get()))
            .ok_or(NativeReason::Radius)?;
            let parameter = index
                .parameters
                .get(&(
                    source.identity.segment_token.as_str(),
                    radius.record_ordinal().ok_or(NativeReason::Radius)?,
                ))
                .and_then(Option::as_ref)
                .ok_or(NativeReason::Radius)?;
            stations.push((point, value, parameter.id()));
        }
        sets.push(FilletSet {
            // The stations compare with the stored input edge, which a
            // generated name does not carry.
            edges: EdgeRead::Native(collection.id()),
            radius: stations[0].1,
            stations,
        });
    }
    if sets.is_empty() {
        return Err(NativeReason::Sets);
    }
    Ok(sets)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::test_fixtures::{content_at, parse};

    #[test]
    fn variable_station_has_three_bounded_references() {
        let mut bytes = content_at(0, 30, &[-1, -1]);
        for reference in [0x8000_0002u32, 0x8000_0003, 0x8000_0004] {
            bytes.extend_from_slice(&reference.to_le_bytes());
        }
        parse(&bytes, |ctx, view| {
            let station = parse_station(ctx, view, 30).unwrap();
            assert!(
                matches!(station.kind, PmDcFeaturePropertyKind::FilletStation { point, radius, edge }
                if point.index() == 2 && radius.index() == 3 && edge.index() == 4)
            );
        });
        for end in 0..bytes.len() {
            parse(&bytes[..end], |ctx, view| {
                assert!(parse_station(ctx, view, 30).is_err());
            });
        }
        bytes.push(0);
        parse(&bytes, |ctx, view| {
            assert!(parse_station(ctx, view, 30).is_err());
        });
    }
}
