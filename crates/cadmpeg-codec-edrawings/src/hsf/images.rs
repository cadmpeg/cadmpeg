// SPDX-License-Identifier: Apache-2.0
//! The embedded images of a model stream by name (§3.11).

use std::collections::HashMap;

use cadmpeg_core::collections::{insert_first, FirstStated};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::{image_media_type_from_bytes, Asset, AssetId};

use super::tree::{latin1, RecordKind, SegmentId, SegmentTree, Span};
use super::walk::{Image, Record};

/// Embeds an HSF image record as an asset with the media type detected from its
/// bytes (`image/jpeg` or `image/png`), or `fallback_media_type` when the bytes
/// match neither. Returns the embedded asset and the detected media type.
pub(super) fn image_asset(
    ctx: &DecodeContext<'_>,
    operation: &'static str,
    id: AssetId,
    image: &Image<'_>,
    fallback_media_type: Option<&'static str>,
) -> Result<Option<(Asset, Option<&'static str>)>, CodecError> {
    let detected = image_media_type_from_bytes(image.data)
        .filter(|mime| matches!(*mime, "image/jpeg" | "image/png"));
    let Some(media_type) = detected.or(fallback_media_type) else {
        return Ok(None);
    };
    let name = latin1(image.name);
    let Some(asset) = Asset::embed(
        ctx,
        operation,
        id,
        Some(name.as_str()).filter(|name| !name.trim().is_empty()),
        Some(media_type),
        image.data,
    )?
    else {
        return Ok(None);
    };
    Ok(Some((asset, detected)))
}

#[derive(Debug, Clone, Copy)]
pub(super) struct ParsedImage<'a> {
    pub(super) offset: usize,
    pub(super) image: Image<'a>,
    /// The reopened segment that holds the image, or `None` for an image in
    /// the segment tree.
    pub(super) reopened_id: Option<u32>,
}

impl PartialEq for ParsedImage<'_> {
    fn eq(&self, other: &Self) -> bool {
        let payload = |image: &Self| (image.image.compression, image.image.data, image.image.alpha);
        payload(self) == payload(other)
    }
}

/// The first image of each name, in one segment and in the whole stream.
#[derive(Default)]
pub(super) struct ImageTable<'a> {
    stream: HashMap<String, FirstStated<ParsedImage<'a>>>,
    segments: HashMap<SegmentId, HashMap<String, FirstStated<ParsedImage<'a>>>>,
}

impl<'a> ImageTable<'a> {
    pub(super) fn insert(&mut self, tree: &SegmentTree<'a>, segment: SegmentId, span: Span) {
        if let Some((name, image)) = parse_image(tree, span, None) {
            let segment = self.segments.entry(segment).or_default();
            insert_first(segment, name.clone(), image);
            insert_first(&mut self.stream, name, image);
        }
    }

    pub(super) fn insert_reopened(&mut self, tree: &SegmentTree<'a>) {
        for object in tree.reopened.values() {
            for record in &object.records {
                if let RecordKind::Image(span) = record.kind {
                    if let Some((name, image)) = parse_image(tree, span, Some(object.id)) {
                        insert_first(&mut self.stream, name, image);
                    }
                }
            }
        }
    }

    pub(super) fn in_segment(
        &self,
        segment: SegmentId,
        name: &str,
    ) -> Option<&FirstStated<ParsedImage<'a>>> {
        self.segments.get(&segment)?.get(name)
    }

    pub(super) fn in_stream(&self, name: &str) -> Option<&FirstStated<ParsedImage<'a>>> {
        self.stream.get(name)
    }
}

fn parse_image<'a>(
    tree: &SegmentTree<'a>,
    span: Span,
    reopened_id: Option<u32>,
) -> Option<(String, ParsedImage<'a>)> {
    let Some(Record::Image(image)) = tree.parse_record(span) else {
        return None;
    };
    let parsed = ParsedImage {
        offset: span.start,
        image,
        reopened_id,
    };
    Some((latin1(image.name), parsed))
}
