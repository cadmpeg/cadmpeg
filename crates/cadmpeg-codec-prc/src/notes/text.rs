// SPDX-License-Identifier: Apache-2.0
//! Readable text from the placed text runs of a drawing.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::drawing::DrawnText;

/// The baseline direction, up direction, and em height of a run in model
/// units, or `None` for a degenerate transform.
fn frame(run: &DrawnText) -> Option<([f64; 3], [f64; 3], f64, f64)> {
    let m = &run.matrix;
    let sx = (m[0] * m[0] + m[1] * m[1] + m[2] * m[2]).sqrt();
    let sy = (m[4] * m[4] + m[5] * m[5] + m[6] * m[6]).sqrt();
    let height = run.height.abs() * sy;
    (sx.is_finite() && sy.is_finite() && sx > 0.0 && sy > 0.0).then(|| {
        (
            [m[0] / sx, m[1] / sx, m[2] / sx],
            [m[4] / sy, m[5] / sy, m[6] / sy],
            height,
            sx,
        )
    })
}

/// How a run follows the one before it.
#[derive(PartialEq, Eq)]
enum Join {
    /// A character of the same word.
    Glyph,
    /// A further word on the same line.
    Word,
    /// A new line.
    Line,
}

fn join(previous: &DrawnText, next: &DrawnText) -> Join {
    if previous.mode != next.mode {
        return Join::Line;
    }
    let (Some((along, up, height, scale)), Some((_, _, next_height, _))) =
        (frame(previous), frame(next))
    else {
        return Join::Word;
    };
    let height = height.max(next_height);
    if height <= 0.0 {
        return Join::Word;
    }
    let step = [
        next.matrix[12] - previous.matrix[12],
        next.matrix[13] - previous.matrix[13],
        next.matrix[14] - previous.matrix[14],
    ];
    let advance = step[0] * along[0] + step[1] * along[1] + step[2] * along[2];
    let rise = step[0] * up[0] + step[1] * up[1] + step[2] * up[2];
    if rise.abs() > 0.6 * height {
        return Join::Line;
    }
    // A producer that places one character per run leaves a small gap inside a
    // number and a larger one between the cells of a frame.
    let single = |run: &DrawnText| {
        let mut characters = run.text.chars();
        match (characters.next(), characters.next()) {
            (Some(c), None) => c.is_ascii_digit() || matches!(c, '.' | ',' | '+' | '-'),
            _ => false,
        }
    };
    let gap = advance - previous.width * scale;
    if single(previous)
        && single(next)
        && previous.width > 0.0
        && (-0.1 * height..=0.45 * height).contains(&gap)
    {
        Join::Glyph
    } else {
        Join::Word
    }
}

/// The words of the runs, one list per line, in drawing order.
pub(super) fn lines(runs: &[DrawnText]) -> Vec<Vec<String>> {
    let mut lines: Vec<Vec<String>> = Vec::new();
    let mut previous: Option<&DrawnText> = None;
    for run in runs {
        if run.text.trim().is_empty() {
            continue;
        }
        let how = previous.map_or(Join::Line, |previous| join(previous, run));
        match (how, lines.last_mut()) {
            (Join::Glyph, Some(line)) => match line.last_mut() {
                Some(word) => word.push_str(&run.text),
                None => line.push(run.text.clone()),
            },
            (Join::Word, Some(line)) => line.push(run.text.clone()),
            _ => lines.push(vec![run.text.clone()]),
        }
        previous = Some(run);
    }
    lines
}

/// The lines as one text, lines separated by LF.
pub(super) fn join_lines(lines: &[Vec<String>]) -> String {
    lines
        .iter()
        .map(|words| {
            words
                .iter()
                .map(|word| word.trim())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}
