//! `<Stitches/>`: progress as sashiko, one stitch per day (or session) of the
//! requirement, sewn from the top. The cloth is exactly `target` stitches.

use std::fmt::Write as _;

use leptos::prelude::*;

/// Which stitches of a line are shifted by one, repeated down (or across) the
/// cloth. This is what makes the pattern.
const SHIFT: [u32; 6] = [0, 1, 1, 0, 1, 0];
/// Grid unit, in SVG user units. A stitch is one unit long, less a gap at each end.
const UNIT: f32 = 13.0;
const GAP: f32 = 2.2;
/// Beyond this a stitch is too small to see.
const MAX: u32 = 1200;

/// Columns: wide enough to look like cloth, narrow enough that small targets
/// aren't a strip. A multiple of the pattern's 6.
fn columns(target: u32) -> u32 {
    match target {
        0..=100 => 12,
        101..=500 => 24,
        _ => 36,
    }
}

/// SVG paths for the sewn and unsewn stitches, and the cloth's height.
/// Row by row: the horizontal line at the top of each row, then the vertical
/// stitches in it. Each row holds `cols` stitches.
fn paths(done: u32, target: u32) -> (String, String, f32) {
    let cols = columns(target);
    let (mut sewn, mut open) = (String::new(), String::new());
    let mut n = 0;
    let mut row = 0;
    let mut height = 0.0_f32;
    while n < target {
        let shift = SHIFT[(row % 6) as usize];
        let across = (0..cols / 2).map(|k| (2 * k + shift, true));
        let down = (0..cols)
            .filter(|c| SHIFT[(c % 6) as usize] == row % 2)
            .map(|c| (c, false));
        for (col, horizontal) in across.chain(down) {
            if n == target {
                break;
            }
            let (x, y) = (col as f32 * UNIT, row as f32 * UNIT);
            let len = UNIT - 2.0 * GAP;
            let path = if n < done { &mut sewn } else { &mut open };
            _ = if horizontal {
                write!(path, "M{:.1} {y:.1}h{len:.1}", x + GAP)
            } else {
                write!(path, "M{x:.1} {:.1}v{len:.1}", y + GAP)
            };
            height = height.max(if horizontal { y } else { y + UNIT });
            n += 1;
        }
        row += 1;
    }
    (sewn, open, height)
}

/// Nothing without a usable target.
#[component]
pub fn Stitches(done: u32, target: Option<u32>, unit: &'static str) -> impl IntoView {
    let target = target.filter(|t| (1..=MAX).contains(t))?;
    let (sewn, open, height) = paths(done, target);
    let width = columns(target) as f32 * UNIT;
    Some(view! {
        <svg
            class="stitches"
            role="img"
            aria-label=format!("{} of {target} {unit} sewn", done.min(target))
            viewBox=format!("-2 -2 {} {}", width + 4.0, height + 4.0)
        >
            <path class="open" d=open></path>
            <path class="sewn" d=sewn></path>
        </svg>
    })
}
