// SPDX-License-Identifier: Apache-2.0
//! Container inspection for standalone Open CASCADE `BRep` files.

use std::collections::BTreeMap;

use cadmpeg_brep::{detect_header, parse_bytes, BrepForm};
use cadmpeg_core::container::{
    ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel, VerbatimSize,
};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::CodecError;
use cadmpeg_ir::{ContainerKind, ContainerSummary};

use crate::dialect::classify;

pub(crate) fn inspect(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let bytes = root.window();
    let Some(header) = detect_header(bytes) else {
        return Err(CodecError::WrongFormat(
            "not an Open CASCADE BRep file".to_owned(),
        ));
    };
    let dialect = classify(header);
    let kind = match header.form {
        BrepForm::Text => ContainerKind::Stream,
        BrepForm::Binary => ContainerKind::Binary,
    };
    let form_label = match header.form {
        BrepForm::Text => "text",
        BrepForm::Binary => "binary",
    };

    let payload = parse_bytes(bytes)?;
    let mut entries = Vec::new();
    let mut notes = vec![format!(
        "Open CASCADE BRep ({form_label}, topology version {})",
        header.topology_version
    )];

    if let Some(set) = payload.shape_set() {
        let counts = set.section_counts();
        let mut attrs = BTreeMap::new();
        attrs.insert("form".to_owned(), form_label.to_owned());
        attrs.insert(
            "topology_version".to_owned(),
            header.topology_version.to_string(),
        );
        attrs.insert("locations".to_owned(), counts.locations.to_string());
        attrs.insert("curve2ds".to_owned(), counts.curve2ds.to_string());
        attrs.insert("curves".to_owned(), counts.curves.to_string());
        attrs.insert("polygons3d".to_owned(), counts.polygons3d.to_string());
        attrs.insert(
            "polygons_on_triangulations".to_owned(),
            counts.polygons_on_triangulations.to_string(),
        );
        attrs.insert("surfaces".to_owned(), counts.surfaces.to_string());
        attrs.insert(
            "triangulations".to_owned(),
            counts.triangulations.to_string(),
        );
        attrs.insert("tshapes".to_owned(), counts.tshapes.to_string());
        attrs.insert("roots".to_owned(), counts.roots.to_string());

        let families = set.family_counts(ctx, "BRep family census")?;
        if !families.curves_2d.is_empty() {
            attrs.insert(
                "curve2d_families".to_owned(),
                format_counts(&families.curves_2d),
            );
        }
        if !families.curves_3d.is_empty() {
            attrs.insert(
                "curve3d_families".to_owned(),
                format_counts(&families.curves_3d),
            );
        }
        if !families.surfaces.is_empty() {
            attrs.insert(
                "surface_families".to_owned(),
                format_counts(&families.surfaces),
            );
        }
        if !families.topology.is_empty() {
            attrs.insert(
                "topology_families".to_owned(),
                format_counts(&families.topology),
            );
        }

        notes.push(format!(
            "tables: {} locations, {} curve2ds, {} curves, {} surfaces, {} triangulations, {} tshapes, {} roots",
            counts.locations,
            counts.curve2ds,
            counts.curves,
            counts.surfaces,
            counts.triangulations,
            counts.tshapes,
            counts.roots
        ));

        entries.push(ContainerEntry {
            name: "shape".to_owned(),
            role: ContainerRole::Brep,
            storage: EntryStorage::Verbatim {
                label: VerbatimLabel::Stored,
                size: VerbatimSize::Exact(cadmpeg_core::decode::u64_from_index(bytes.len())),
            },
            attributes: attrs,
        });
    }

    Ok(ContainerSummary::classified(
        DialectLayers::of(dialect),
        kind,
        entries,
        Vec::new(),
        notes,
    ))
}

fn format_counts(counts: &BTreeMap<String, u64>) -> String {
    counts
        .iter()
        .map(|(family, count)| format!("{family}={count}"))
        .collect::<Vec<_>>()
        .join(",")
}
