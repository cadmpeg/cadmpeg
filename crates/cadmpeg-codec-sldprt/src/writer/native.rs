// SPDX-License-Identifier: Apache-2.0
//! The native object structure of a part the writer generates: `moPart_c`
//! in `Contents/Config-0`, the default feature tree and a `moBaseBody_c`
//! stored body per body in `Contents/Config-0-ResolvedFeatures`, the
//! `swXmlContents` streams, and the fixed-form streams of a part of
//! `swVersion` 14000 (`docs/formats/sldprt.md` §2.2, §2.3, §8.2).
//!
//! Fields `sldprt.md` lays out carry the values chosen here. Byte runs it
//! gives as lengths only are written as zero bytes, which native parts do
//! not hold in most of them; `writer.native-skeleton-unlaid-runs` names them.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod archive;
mod block;
mod config;
mod detailing;
pub(super) mod extrude;
mod nodes;
pub(super) mod plan;
pub(super) mod sketch;
pub(crate) mod streams;
pub(super) mod tree;

#[cfg(test)]
mod tests;

use cadmpeg_core::CodecError;

/// The `swVersion` whose layout the skeleton follows.
const VERSION: u32 = 14000;

const CREATION_DATE: u32 = 2_024_001;

const TIME_STAMP: u32 = 1_704_067_200;

const FILETIME: (u32, u32) = (31_079_493, 1_988_739_072);

const PLANE_HALF_EXTENT: f64 = 0.05;

const NODE_NAME_CLASS: &str = "moNodeName_c";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Numbering {
    pub(super) first_body: u32,
    pub(super) first_parameter: u32,
    pub(super) notes: u32,
    pub(super) notes_end: u32,
    pub(super) markups: u32,
}

impl Numbering {
    const fn nodes(&self) -> [nodes::Node; 3] {
        nodes::numbered(self.notes, self.notes_end, self.markups)
    }

    pub(super) fn new(bodies: usize, features: &[Feature]) -> Result<Self, CodecError> {
        let after = |id: u32, count: usize| {
            u32::try_from(count)
                .ok()
                .and_then(|count| id.checked_add(count))
        };
        let parameters = features.iter().map(Feature::parameters).sum();
        let first_body = after(nodes::FIRST_USER, features.len());
        let first_parameter = first_body.and_then(|id| after(id, bodies));
        let notes = first_parameter.and_then(|id| after(id, parameters));
        let notes_end = notes.and_then(|id| id.checked_add(1));
        let markups = notes_end.and_then(|id| id.checked_add(1));
        match (first_body, first_parameter, notes, notes_end, markups) {
            (
                Some(first_body),
                Some(first_parameter),
                Some(notes),
                Some(notes_end),
                Some(markups),
            ) => Ok(Self {
                first_body,
                first_parameter,
                notes,
                notes_end,
                markups,
            }),
            _ => Err(CodecError::malformed(
                "SLDPRT native skeleton: the object count exceeds the identifier space",
            )),
        }
    }
}

pub(super) struct Facts<'a> {
    pub(super) numbering: Numbering,
    pub(super) name: &'a str,
    pub(super) active: &'a str,
    pub(super) features: &'a [Feature],
    pub(super) bodies: &'a [Body],
    pub(super) linear_resolution: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Feature {
    Sketch(sketch::Sketch),
    Extrusion(extrude::Extrusion),
}

impl Feature {
    pub(super) fn id(&self) -> u32 {
        match self {
            Self::Sketch(sketch) => sketch.feature_id,
            Self::Extrusion(extrusion) => extrusion.feature_id,
        }
    }

    fn parameters(&self) -> usize {
        match self {
            Self::Sketch(sketch) => sketch.dimensions.len(),
            Self::Extrusion(_) => 1,
        }
    }
}

pub(super) struct Body {
    pub(super) id: u32,
    pub(super) feature_id: u32,
    pub(super) name: String,
    pub(super) guid: String,
    pub(super) sheet: bool,
}

impl Body {
    pub(super) fn numbered(
        part: &str,
        numbering: &Numbering,
        index: usize,
        sheet: bool,
    ) -> Result<Self, CodecError> {
        let ordinal = u32::try_from(index).ok();
        let id = ordinal.and_then(|ordinal| config::FIRST_BODY_ID.checked_add(ordinal));
        let feature_id = ordinal.and_then(|ordinal| numbering.first_body.checked_add(ordinal));
        let (Some(id), Some(feature_id)) = (id, feature_id) else {
            return Err(CodecError::malformed(
                "SLDPRT native skeleton: the body count exceeds the identifier space",
            ));
        };
        let display_index = index
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("SLDPRT native skeleton: body index overflow"))?;
        Ok(Self {
            id,
            feature_id,
            name: format!("Imported{display_index}"),
            guid: guid(part, id),
            sheet,
        })
    }
}

fn guid(part: &str, id: u32) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(part.as_bytes());
    hasher.update(id.to_le_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&digest[..16]);
    cadmpeg_core::text::guid_text(bytes).to_ascii_uppercase()
}

pub(super) fn detailing_zero_runs() -> (usize, usize) {
    detailing::zero_runs()
}

pub(super) const OTHER_ZERO_RUNS: &str = "the twenty bytes after the part's visual properties, \
     the 64 bytes of the moAtom_c, the twelve identifier bytes of the sketch-block manager and the \
     30 bytes of its moPMarkRecord_c, the 26 bytes after the exploded-view manager, and the \
     origin sketch's 76-byte and 42-byte settings runs";

pub(super) const OMITTED_STREAMS: [&str; 22] = [
    "Header2",
    "ModelStamps",
    "Preview",
    "Contents/3DExperienceExchange2",
    "Contents/CMgr",
    "Contents/CMgrHdr2",
    "Contents/Config-0-LWDATA",
    "Contents/Config-0-ModelHeader",
    "Contents/CusProps",
    "Contents/Definition",
    "SwDocContentMgr/SwDocContentMgrInfo",
    "ThirdPtyStore/VisualStates",
    "_MO_VERSION_14000/Biography",
    "_MO_VERSION_14000/History",
    "[Content_Types].xml",
    "_rels/.rels",
    "docProps/app.xml",
    "docProps/core.xml",
    "docProps/custom.xml",
    "docProps/Config-0-Properties.xml",
    "docProps/ISolidWorksInformation.xml",
    "docProps/OpenTime.xml",
];

pub(super) type Skeleton = (Vec<(String, Vec<u8>)>, Vec<&'static str>);

pub(super) fn skeleton(facts: &Facts<'_>) -> Result<Skeleton, CodecError> {
    let (config, map, part) = config::config(facts)?;
    let resolved = tree::resolved_features(facts, map, &part)?;
    let (features, features_dropped) = streams::features(facts);
    let (keywords, keywords_dropped) = streams::keywords(facts);
    let mut dropped = Vec::new();
    if features_dropped {
        dropped.push("swXmlContents/Features");
    }
    if keywords_dropped {
        dropped.push("swXmlContents/KeyWords");
    }
    Ok((
        vec![
            ("Contents/Config-0".into(), config),
            ("Contents/Config-0-ResolvedFeatures".into(), resolved),
            ("Contents/CnfgObjs".into(), streams::configuration_objects()),
            ("Contents/OleItems".into(), [0; 4].to_vec()),
            ("Contents/eModelLic".into(), [0; 4].to_vec()),
            ("Contents/MBLinkData".into(), [0; 6].to_vec()),
            ("Contents/User Units Table".into(), Vec::new()),
            (
                "Contents/View Orientation Data".into(),
                streams::view_orientations(),
            ),
            (
                format!("_MO_VERSION_{VERSION}/AssyVisualData"),
                [0; 4].to_vec(),
            ),
            ("swXmlContents/Features".into(), features),
            ("swXmlContents/KeyWords".into(), keywords),
        ],
        dropped,
    ))
}
