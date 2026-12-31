// SPDX-License-Identifier: Apache-2.0
//! The one type table of the generated Design segment.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::ids::design_segment;
use cadmpeg_f3d_native::native::F3dNative;
use cadmpeg_f3d_native::records::entity_header::SegmentType;
use cadmpeg_f3d_native::records::identity::ReferenceRun;
use cadmpeg_f3d_native::records::references::DesignClassTag;
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveGeometry;

use super::presentation::dynamic_class_tag;

/// Join the type tables of the segments of `native` into one, and let the
/// class tag of each written record select its type in it. A class tag counts
/// the rows of the table of its own segment (f3d.md §3.1).
pub(super) fn unite(native: &mut F3dNative) -> Result<(), CodecError> {
    let segment = |id: &str| design_segment(id).unwrap_or_default().to_owned();
    let mut tables = Vec::<(String, Vec<SegmentType>)>::new();
    for row in &native.design_types {
        let segment = segment(row.id());
        match tables.iter_mut().find(|(held, _)| *held == segment) {
            Some((_, rows)) => rows.push(row.clone()),
            None => tables.push((segment, vec![row.clone()])),
        }
    }
    if tables.len() < 2 {
        return Ok(());
    }
    let mut united = Vec::<SegmentType>::new();
    let mut tags = HashMap::new();
    for (segment, mut rows) in tables {
        rows.sort_by_key(|row| row.byte_offset);
        let mut table = Vec::new();
        for row in rows {
            let same = united.iter().position(|held| {
                held.is_registered_as((row.type_guid.as_str(), row.version, &row.module))
                    && held.base_type_guid.value() == row.base_type_guid.value()
            });
            let ordinal = same.unwrap_or(united.len());
            match same {
                Some(at) => {
                    let mut seen = HashSet::new();
                    let entities = (united[at].entities.values())
                        .chain(row.entities.values())
                        .copied()
                        .filter(|entity| seen.insert(*entity))
                        .collect();
                    united[at].set_entities(ReferenceRun::unlocated(entities));
                }
                None => united.push(row),
            }
            table.push(dynamic_class_tag(ordinal)?);
        }
        tags.insert(segment, table);
    }
    native.design_types = united;
    let retag = |id: &str, tag: &mut DesignClassTag| {
        let table = tags.get(&segment(id));
        if let Some(united) = table
            .zip(tag.dynamic_ordinal())
            .and_then(|(rows, row)| rows.get(row))
        {
            tag.clone_from(united);
        }
    };
    macro_rules! retag {
        ($($arena:ident),*) => {
            $(for row in &mut native.$arena {
                retag(&row.id, &mut row.class_tag);
            })*
        };
    }
    retag!(
        design_record_headers,
        design_entity_headers,
        design_parameters,
        lost_edge_references,
        sketch_points,
        sketch_curve_identities,
        sketch_relations,
        sketch_texts
    );
    for row in &mut native.lost_edge_references {
        retag(&row.id, &mut row.next_class_tag);
    }
    for row in &mut native.sketch_texts {
        let mut stored = row.raw_bytes.to_vec();
        if row.class_tag.as_bytes().len() == 3
            && cadmpeg_core::bytes::overwrite(&mut stored, 4, row.class_tag.as_bytes()).is_ok()
        {
            row.raw_bytes = stored.into();
        }
    }
    for row in &mut native.sketch_curve_identities {
        if let Some(SketchCurveGeometry::Nurbs {
            subtype_class_tag, ..
        }) = &mut row.geometry
        {
            retag(&row.id, subtype_class_tag);
        }
    }
    Ok(())
}
