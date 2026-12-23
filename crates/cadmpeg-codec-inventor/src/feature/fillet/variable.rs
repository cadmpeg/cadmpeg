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
use cadmpeg_ir::scalar::{NonNegativeLength, PositiveLength};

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
    };
    let stored = if crate::pmdc::class_offsets::stores_class_offsets(source.save_version_major()) {
        15
    } else {
        16
    };
    if slots.len() < stored {
        return Err(NativeReason::Slots);
    }
    for slot in [0, 10] {
        if slots[slot].index() != 0 {
            return Err(NativeReason::Slot(slot));
        }
    }
    if !matches!(
        get(slots[11]).map(|p| &p.kind),
        Some(PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::Fillet,
            type_value: 2,
            value: 0
        })
    ) {
        return Err(NativeReason::Law);
    }
    if !super::explicit_selection_controls(source, false, get) {
        return Err(NativeReason::VariableControls);
    }
    let Some(PmDcFeaturePropertyKind::References {
        family: PmDcFeatureReferenceFamily::VariableFilletSets,
        items,
    }) = get(slots[1]).map(|p| &p.kind)
    else {
        return Err(NativeReason::VariableSets);
    };
    let mut sets = Vec::new();
    for reference in items.references() {
        let Some(PmDcFeaturePropertyKind::VariableFilletSet {
            edges,
            stations,
            control,
        }) = get(*reference).map(|p| &p.kind)
        else {
            return Err(NativeReason::VariableSet);
        };
        if !matches!(
            get(*control).map(|p| &p.kind),
            Some(PmDcFeaturePropertyKind::Boolean { value: false, .. })
        ) {
            return Err(NativeReason::VariableControl);
        }
        let collection = get(*edges).ok_or(NativeReason::Edges)?;
        let counts = crate::feature::edge_selection::count_items(collection, &get)
            .ok_or(NativeReason::Edges)?;
        let PmDcFeaturePropertyKind::References { items: edges, .. } = &collection.kind else {
            return Err(NativeReason::Edges);
        };
        let [edge] = edges.references() else {
            return Err(NativeReason::ChainOrder);
        };
        if counts.listed == 0 {
            return Err(NativeReason::VariableEmptyEdge);
        }
        if !matches!(
            get(*edge).map(|p| &p.kind),
            Some(PmDcFeaturePropertyKind::EdgeItem { index_references, .. })
                if index_references.values().len() == 1
        ) {
            return Err(NativeReason::ChainOrder);
        }
        let Some(PmDcFeaturePropertyKind::FilletStations { items, extra }) =
            get(*stations).map(|p| &p.kind)
        else {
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
            let Some(PmDcFeaturePropertyKind::FilletStation {
                point,
                radius,
                edge: selected,
            }) = get(*reference).map(|p| &p.kind)
            else {
                return Err(NativeReason::StationCount);
            };
            if selected != edge {
                return Err(NativeReason::StationEdge);
            }
            let Some(PmDcFeaturePropertyKind::WorkPoint { origin, .. }) =
                get(*point).map(|p| &p.kind)
            else {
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
            .and_then(|v| NonNegativeLength::new(v.get()))
            .ok_or(NativeReason::StationRadius)?;
            let parameter = index
                .parameters
                .get(&(
                    source.identity.segment_token.as_str(),
                    radius.record_ordinal().ok_or(NativeReason::StationRadius)?,
                ))
                .and_then(Option::as_ref)
                .ok_or(NativeReason::StationRadius)?;
            stations.push((point, value, parameter.id()));
        }
        let radius = stations
            .iter()
            .find_map(|(_, value, _)| PositiveLength::new(value.get()))
            .ok_or(NativeReason::StationRadius)?;
        sets.push(FilletSet {
            // The stations compare with the stored input edge, which a
            // generated name does not carry.
            edges: EdgeRead::Native(collection.id()),
            radius,
            stations,
        });
    }
    if sets.is_empty() {
        return Err(NativeReason::VariableSets);
    }
    Ok(sets)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::ParameterValue;
    use crate::feature::fillet::tests::{label, parameter, project_inventory_fixture};
    use crate::feature::tests::{
        reference, reference_list, test_feature, test_feature_at, test_projection_index,
        test_property,
    };
    use crate::feature::{project_fillet, PmDcFeatureProperty};
    use crate::pmdc::{PmDcListMetadata, PmDcReferenceList, PmDcU32List};
    use crate::test_support::test_fixtures::{content_at, parse};
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy, ResourceDimension};
    use cadmpeg_ir::scalar::{FiniteReal, Length};

    const SLOTS: [(usize, u32); 7] = [(1, 2), (11, 1), (2, 12), (3, 12), (4, 12), (5, 13), (8, 13)];

    fn boolean(ordinal: u32, value: bool) -> PmDcFeatureProperty {
        test_property(
            ordinal,
            PmDcFeaturePropertyKind::Boolean {
                name: String::new(),
                name_value: 0,
                value,
            },
        )
    }

    fn station(ordinal: u32, point: u32, radius: u32, edge: u32) -> PmDcFeatureProperty {
        test_property(
            ordinal,
            PmDcFeaturePropertyKind::FilletStation {
                point: reference(point),
                radius: reference(radius),
                edge: reference(edge),
            },
        )
    }

    fn work_point(ordinal: u32, z: f64) -> PmDcFeatureProperty {
        let real = |value| FiniteReal::new(value).expect("finite");
        test_property(
            ordinal,
            PmDcFeaturePropertyKind::WorkPoint {
                entity_flags: 0,
                values: Vec::new(),
                origin: [real(0.0), real(0.0), real(z)],
                references: [reference_list(&[]), reference_list(&[])],
            },
        )
    }

    fn edge_collection(items: &[u32]) -> PmDcFeatureProperty {
        test_property(
            4,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::EdgeCollection,
                items: reference_list(items),
            },
        )
    }

    fn edge_item(selectors: Vec<u32>) -> PmDcFeatureProperty {
        let metadata = (!selectors.is_empty()).then_some(PmDcListMetadata::U32([
            u32::try_from(selectors.len()).expect("selector count"),
            0,
        ]));
        test_property(
            7,
            PmDcFeaturePropertyKind::EdgeItem {
                index_references: PmDcU32List::new(2, metadata, selectors).expect("index list"),
                index_reference_value: -1,
                value: 0,
            },
        )
    }

    fn properties() -> Vec<PmDcFeatureProperty> {
        vec![
            test_property(
                1,
                PmDcFeaturePropertyKind::Enumeration {
                    family: PmDcFeatureEnumFamily::Fillet,
                    type_value: 2,
                    value: 0,
                },
            ),
            test_property(
                2,
                PmDcFeaturePropertyKind::References {
                    family: PmDcFeatureReferenceFamily::VariableFilletSets,
                    items: reference_list(&[4]),
                },
            ),
            test_property(
                3,
                PmDcFeaturePropertyKind::VariableFilletSet {
                    edges: reference(5),
                    stations: reference(6),
                    control: reference(7),
                },
            ),
            edge_collection(&[8]),
            test_property(
                5,
                PmDcFeaturePropertyKind::FilletStations {
                    items: PmDcReferenceList::new(
                        2,
                        Some(PmDcListMetadata::U32([2, 16])),
                        vec![reference(9), reference(10)],
                    )
                    .expect("station list"),
                    extra: reference_list(&[]),
                },
            ),
            boolean(6, false),
            edge_item(vec![9]),
            station(8, 11, 51, 8),
            station(9, 12, 52, 8),
            work_point(10, 0.0),
            work_point(11, 2.0),
            boolean(12, true),
            boolean(13, false),
            test_property(
                14,
                PmDcFeaturePropertyKind::References {
                    family: PmDcFeatureReferenceFamily::ObjectCollection,
                    items: reference_list(&[16]),
                },
            ),
            test_property(
                15,
                PmDcFeaturePropertyKind::SurfaceBody {
                    body: reference(30),
                },
            ),
        ]
    }

    fn replace(properties: &mut [PmDcFeatureProperty], replacement: PmDcFeatureProperty) {
        let target = properties
            .iter_mut()
            .find(|p| p.identity.record_ordinal == replacement.identity.record_ordinal)
            .expect("replaced record");
        *target = replacement;
    }

    fn read_with(
        source: &PmDcFeature,
        properties: &[PmDcFeatureProperty],
        radii: [f64; 2],
    ) -> Result<Vec<FilletSet>, NativeReason> {
        let [(first, first_value), (second, second_value)] =
            [(50, radii[0]), (51, radii[1])].map(|(ordinal, value)| {
                parameter(
                    ordinal,
                    ParameterValue::Length(Length::new(value).expect("length")),
                )
            });
        let raw = [first, second];
        let neutral = [first_value, second_value];
        let index = test_projection_index(properties, &raw, &neutral, &[], &[], &[], &[], &[]);
        read(source, &index)
    }

    #[test]
    fn a_zero_radius_station_keeps_the_variable_fillet() {
        let source = test_feature(100, 16, &SLOTS);
        for radii in [[2.5, 0.0], [0.0, 2.5]] {
            let sets = read_with(&source, &properties(), radii).expect("variable sets");
            assert_eq!(sets[0].radius.get(), 2.5);
            assert_eq!(
                sets[0]
                    .stations
                    .iter()
                    .map(|(point, radius, _)| (point.as_raw().z, radius.get()))
                    .collect::<Vec<_>>(),
                vec![(0.0, radii[0]), (20.0, radii[1])]
            );
        }
        assert_eq!(
            read_with(&source, &properties(), [0.0, 0.0]).err(),
            Some(NativeReason::StationRadius)
        );
    }

    #[test]
    fn a_fifteen_slot_record_keeps_the_variable_fillet() {
        let source = test_feature_at(13, 100, 15, &SLOTS);
        assert!(read_with(&source, &properties(), [2.5, 3.0]).is_ok());
        let source = test_feature(100, 15, &SLOTS);
        assert_eq!(
            read_with(&source, &properties(), [2.5, 3.0]).err(),
            Some(NativeReason::Slots)
        );
    }

    #[test]
    fn each_variable_operand_refusal_names_its_cause() {
        let source = test_feature(100, 16, &SLOTS);
        let refusal = |replacement| {
            let mut records = properties();
            replace(&mut records, replacement);
            read_with(&source, &records, [2.5, 3.0]).err()
        };
        assert_eq!(
            refusal(boolean(6, true)),
            Some(NativeReason::VariableControl)
        );
        assert_eq!(
            refusal(station(9, 12, 52, 7)),
            Some(NativeReason::StationEdge)
        );
        assert_eq!(
            refusal(edge_item(Vec::new())),
            Some(NativeReason::VariableEmptyEdge)
        );
        assert_eq!(
            refusal(edge_collection(&[8, 8])),
            Some(NativeReason::ChainOrder)
        );
        assert_eq!(
            refusal(edge_item(vec![9, 10])),
            Some(NativeReason::ChainOrder)
        );
        for slot in [0, 10] {
            let mut slots = SLOTS.to_vec();
            slots.push((slot, 1));
            assert_eq!(
                read_with(&test_feature(100, 16, &slots), &properties(), [2.5, 3.0]).err(),
                Some(NativeReason::Slot(slot))
            );
        }
    }

    #[test]
    fn variable_fillet_projection_charges_its_feature() {
        let mut slots = SLOTS.to_vec();
        slots.push((15, 14));
        let source = test_feature(100, 16, &slots);
        let records = properties();
        let [(first, first_value), (second, second_value)] = [50, 51].map(|ordinal| {
            parameter(
                ordinal,
                ParameterValue::Length(Length::new(2.5).expect("length")),
            )
        });
        let raw = [first, second];
        let neutral = [first_value, second_value];
        let index = test_projection_index(&records, &raw, &neutral, &[], &[], &[], &[], &[]);
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        // The result topology takes the only entity.
        policy.limits.max_entities = 1;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        assert!(matches!(
            project_fillet(&ctx, &source, &label(false), &index),
            Some(Err(CodecError::ResourceLimit(limit)))
                if limit.dimension == ResourceDimension::Entities
        ));
    }

    #[test]
    fn a_variable_fillet_with_no_result_names_the_result() {
        let inventory = crate::feature::FeatureInventory {
            features: vec![test_feature(100, 16, &SLOTS)],
            properties: properties(),
            labels: vec![label(false)],
            ..Default::default()
        };
        let (raw, neutral): (Vec<_>, Vec<_>) = [50, 51]
            .map(|ordinal| {
                parameter(
                    ordinal,
                    ParameterValue::Length(Length::new(2.5).expect("length")),
                )
            })
            .into_iter()
            .unzip();
        let projected = project_inventory_fixture(inventory, raw, &neutral);
        let [loss] = projected.edge_treatment_losses.as_slice() else {
            panic!("one fillet refusal loss")
        };
        assert_eq!(loss.message, NativeReason::Result.note().message);
    }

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
