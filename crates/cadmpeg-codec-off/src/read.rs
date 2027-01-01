// SPDX-License-Identifier: Apache-2.0
//! OFF, ASCII.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;

use crate::dialect::registry_ids::OFF_ASCII;
use cadmpeg_mesh::{malformed, point, Mesh, MeshLossCode, ReadFile};

fn header(word: &str) -> bool {
    word.strip_suffix("OFF").is_some_and(|prefix| {
        prefix.len() <= 4
            && prefix
                .chars()
                .all(|letter| matches!(letter, 'S' | 'T' | 'C' | 'N'))
    })
}

pub(crate) fn confidence(start: &[u8]) -> Confidence {
    let word = start
        .split(u8::is_ascii_whitespace)
        .next()
        .and_then(|word| std::str::from_utf8(word).ok());
    if word.is_some_and(header) {
        Confidence::High
    } else {
        Confidence::No
    }
}

pub(crate) fn read(bytes: &[u8]) -> Result<ReadFile, CodecError> {
    let text = String::from_utf8_lossy(bytes);
    let mut lines = text
        .lines()
        .map(|line| line.split('#').next().unwrap_or_default().trim())
        .filter(|line| !line.is_empty());
    let first = lines
        .next()
        .ok_or_else(|| CodecError::WrongFormat("the OFF file is empty".to_owned()))?;
    let mut words = first.split_ascii_whitespace();
    let mut word = words.next().unwrap_or_default();
    let mut counts: Vec<&str> = words.collect();
    if !header(word) {
        return Err(CodecError::WrongFormat(
            "the file does not start with an OFF header".to_owned(),
        ));
    }
    word = word.strip_suffix("OFF").unwrap_or_default();
    if counts.contains(&"BINARY") {
        return Err(CodecError::NotImplemented(
            "binary OFF is not read".to_owned(),
        ));
    }
    if counts.is_empty() {
        counts = lines
            .next()
            .map(|line| line.split_ascii_whitespace().collect())
            .unwrap_or_default();
    }
    let count = |at: usize| -> Result<usize, CodecError> {
        counts
            .get(at)
            .and_then(|text| text.parse().ok())
            .ok_or_else(|| malformed("the OFF header states no counts"))
    };
    let (vertices, faces) = (count(0)?, count(1)?);
    let mut mesh = Mesh::default();
    let texture_first = word.starts_with("ST") && word.len() > 2;
    for _ in 0..vertices {
        let line = lines
            .next()
            .ok_or_else(|| malformed("the OFF file ends inside its vertices"))?;
        let position = point(&mut line.split_ascii_whitespace())
            .ok_or_else(|| malformed("an OFF vertex states no three numbers"))?;
        mesh.push_vertex(position)?;
    }
    for _ in 0..faces {
        let line = lines
            .next()
            .ok_or_else(|| malformed("the OFF file ends inside its faces"))?;
        let mut tokens = line.split_ascii_whitespace();
        let size: usize = tokens
            .next()
            .and_then(|token| token.parse().ok())
            .ok_or_else(|| malformed("an OFF face states no vertex count"))?;
        let ring: Vec<u32> = tokens
            .take(size)
            .map(str::parse)
            .collect::<Result<_, _>>()
            .map_err(malformed)?;
        if ring.len() != size {
            return Err(malformed("an OFF face states too few vertices"));
        }
        if size >= 3 {
            mesh.push_polygon(&ring);
        }
    }
    let mut file = ReadFile::new(OFF_ASCII);
    file.assume_millimetres("OFF");
    if texture_first {
        file.losses.push(
            MeshLossCode::SourceMaterialOmitted
                .note("the texture coordinates of the OFF vertices are not transferred"),
        );
    }
    file.meshes.push(mesh);
    Ok(file)
}
