// SPDX-License-Identifier: Apache-2.0
//! Construction surface operations.

use crate::extents::{measure_slot, named, slot, MM_PER_M};
use crate::features::{feature_id, Kind, Listed};
use crate::layout::construction_offset_slots;
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, Object, TypeTable};
use cadmpeg_core::decode::View;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::{Offset, OffsetResult, OffsetSet};
use cadmpeg_ir::design::options::SheetOutput;
use cadmpeg_ir::design::selection::NativeSelections;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Length;
use std::collections::BTreeMap;

fn function_end(bytes: &[u8]) -> Option<usize> {
    let name = b"JMOffsetSurfaceAssocFunc\0";
    let mut ends = bytes
        .windows(name.len())
        .enumerate()
        .filter_map(|(at, value)| {
            (value == name
                && at
                    .checked_sub(4)
                    .and_then(|start| View::u32_le_at(bytes, start))
                    .and_then(|count| usize::try_from(count).ok())
                    == Some(name.len()))
            .then_some(at + name.len())
        });
    let end = ends.next()?;
    ends.next().is_none().then_some(end)
}

fn read_offset(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<(FeatureOperation, bool), String> {
    let distance = measure_slot(
        cluster,
        types,
        object,
        end,
        construction_offset_slots::DISTANCE,
        "surface offset distance",
    )?;
    let distance = Some(Dimension::Literal(
        Length::new(distance * MM_PER_M).ok_or("the offset distance is out of range")?,
    ));
    let source = slot(object, end, construction_offset_slots::SOURCE)?;
    let (_, source_class) = named(cluster, types, source, "offset source")?;
    if !matches!(source_class, "CLSID_JMPart" | "CLSID_JMConstruction") {
        return Err("the offset source has an unsupported class".into());
    }
    let proxy = slot(object, end, construction_offset_slots::FACES)?;
    let (proxy_object, proxy_class) = named(cluster, types, proxy, "offset faces")?;
    if proxy_class != "CLSID_JMTopologyProxy" {
        return Err("the offset faces object is not a topology proxy".into());
    }
    let native = Some(
        NativeSelections::try_from(vec![format!(
            "solidedge:feature:{source:#x}/proxy:{proxy:#x}"
        )])
        .map_err(|_| "the offset selection is invalid")?,
    );
    let (mut faces, complete) = crate::proxy::face_selection(&proxy_object);
    faces.native = native;
    let operation = FeatureOperation::Offset(Box::new(Offset {
        sets: vec![OffsetSet { faces, distance }],
        result: OffsetResult::Copy(SheetOutput {
            solid: None,
            boolean: None,
        }),
        join: None,
        face_meeting: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    Ok((operation, complete))
}

pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    for entry in listed.iter().filter(
        |entry| matches!(&entry.kind, Kind::Other(class) if class == "CLSID_JMConstruction"),
    ) {
        let Some(object) = cluster.object(entry.object) else {
            continue;
        };
        let Some(end) = function_end(object.bytes) else {
            continue;
        };
        let Some(feature) = ir
            .design
            .features
            .iter_mut()
            .find(|feature| feature.id == feature_id(entry.object))
        else {
            continue;
        };
        feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
        let complete = match read_offset(cluster, types, &object, end) {
            Ok((operation, complete)) => {
                feature.definition.operation = operation;
                complete
            }
            Err(reason) => {
                losses.push(
                    SolidEdgeLossCode::FeatureConstructionOffsetUnread
                        .note(format!("feature object {:#x}: {reason}", entry.object)),
                );
                continue;
            }
        };
        let unresolved = if complete {
            feature.unstated = None;
            "the output closure is"
        } else {
            losses.push(SolidEdgeLossCode::FeatureSelectionUnread.note(format!(
                "feature object {:#x}: the faces that the offset selects are not all read: a record states no plane, cylinder or spline surface, or the record count differs from the stored count",
                entry.object
            )));
            "face membership and output closure are"
        };
        losses.push(SolidEdgeLossCode::FeatureConstructionOffsetAssumed.note(format!("feature object {:#x}: the counted offset-surface function is read as a copy offset; the dimension is read along the selected surface normals; {unresolved} not resolved", entry.object)));
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::psm::SpaceMap;
    use crate::test_support::{cluster_and_map, type_table, Object as Stored};

    fn objects(source_class: u16) -> Vec<Stored> {
        let mut body = vec![0; 128];
        body[40..44].copy_from_slice(&2_u32.to_le_bytes());
        body[68..72].copy_from_slice(&3_u32.to_le_bytes());
        body[124..128].copy_from_slice(&4_u32.to_le_bytes());
        let mut dimension = vec![0; 182];
        dimension[116..120].copy_from_slice(&1_u32.to_le_bytes());
        dimension[120..124].copy_from_slice(&2_u32.to_le_bytes());
        dimension[170..174].copy_from_slice(&2_u32.to_le_bytes());
        dimension[174..182].copy_from_slice(&0.025_f64.to_le_bytes());
        vec![
            Stored {
                id: 1,
                form: 0,
                flags: 0,
                body,
            },
            Stored {
                id: 2,
                form: source_class,
                flags: 0,
                body: vec![],
            },
            Stored {
                id: 3,
                form: 2,
                flags: 0,
                body: vec![],
            },
            Stored {
                id: 4,
                form: 3,
                flags: 0,
                body: dimension,
            },
        ]
    }
    fn read(objects: &[Stored]) -> Result<FeatureOperation, String> {
        let (bytes, map) = cluster_and_map(objects);
        let map = SpaceMap::parse(&map).unwrap();
        let cluster = Cluster::parse(&bytes, &map).unwrap();
        let types = TypeTable::parse(&type_table(
            &[
                "CLSID_JMConstruction",
                "CLSID_JMPart",
                "CLSID_JMTopologyProxy",
                "CLSID_JDim",
            ],
            &[],
        ))
        .unwrap();
        read_offset(&cluster, &types, &cluster.object(1).unwrap(), 8)
            .map(|(operation, _)| operation)
    }
    #[test]
    fn offset_accepts_part_and_construction_sources() {
        for class in [0, 1] {
            let FeatureOperation::Offset(offset) = read(&objects(class)).unwrap() else {
                panic!("offset")
            };
            assert_eq!(
                offset.sets[0].distance,
                Some(Dimension::Literal(Length::new(25.0).unwrap()))
            );
            assert!(offset.sets[0].faces.native.is_some());
        }
    }
    #[test]
    fn offset_rejects_wrong_classes_and_truncated_slots() {
        for (target, wrong) in [(1, 2), (2, 1), (3, 1)] {
            let mut data = objects(1);
            data[target].form = wrong;
            assert!(read(&data).is_err());
        }
        for slot in [40, 68, 124] {
            let mut data = objects(1);
            data[0].body.truncate(slot + 3);
            assert!(read(&data).is_err());
        }
        let mut data = objects(1);
        data[3].body.truncate(181);
        assert!(read(&data).is_err());
        let mut data = objects(1);
        data[3].body[174..182].copy_from_slice(&f64::NAN.to_le_bytes());
        assert!(read(&data).is_err());
    }

    #[test]
    fn offset_function_requires_count_and_unique_name() {
        let name = b"JMOffsetSurfaceAssocFunc\0";
        let mut bytes = 25_u32.to_le_bytes().to_vec();
        bytes.extend_from_slice(name);
        assert_eq!(function_end(&bytes), Some(bytes.len()));
        bytes[0] = 0;
        assert_eq!(function_end(&bytes), None);
        bytes[0] = 25;
        bytes.extend_from_within(..);
        assert_eq!(function_end(&bytes), None);
    }
}
