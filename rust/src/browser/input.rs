//! How a hand moves the mouse and holds a key or a button.

use std::f64::consts::PI;
use std::time::Duration;

use crate::browser::identity::random_seed;

/// A move no longer than this gets no path.
const JUMP: f64 = 100.0;
const STEP: f64 = 40.0;
/// How far a path bends to a side at most, as a part of its length.
const BOW: f64 = 0.1;
/// The mouse enters a new page somewhere along its top.
const ENTRY: f64 = 600.0;

/// How the mouse and the keys act.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Input {
    /// The mouse moves along a bent path, and keys and buttons stay down for 40 to 60 ms.
    #[default]
    Human,
    /// As fast as the browser takes it.
    Fast,
}

pub(crate) type Point = (f64, f64);

pub(super) fn entry() -> Point {
    (between(0.0, ENTRY), 0.0)
}

pub(super) fn hold() -> Duration {
    Duration::from_secs_f64(between(0.040, 0.060))
}

pub(super) fn step() -> Duration {
    Duration::from_secs_f64(between(0.004, 0.008))
}

/// The points between two places, on a bent path that is slow at both ends.
pub(super) fn path(from: Point, to: Point) -> impl Iterator<Item = Point> {
    let (across, down) = (to.0 - from.0, to.1 - from.1);
    let distance = across.hypot(down);
    let steps = if distance > JUMP {
        (distance / STEP).ceil()
    } else {
        0.0
    };
    let bow = between(-BOW, BOW);
    (1_u32..)
        .map(f64::from)
        .take_while(move |step| *step < steps)
        .map(move |step| {
            let turn = PI * step / steps;
            let (along, aside) = ((1.0 - turn.cos()) / 2.0, bow * turn.sin());
            (
                down.mul_add(-aside, across.mul_add(along, from.0)).round(),
                across.mul_add(aside, down.mul_add(along, from.1)).round(),
            )
        })
}

fn between(least: f64, most: f64) -> f64 {
    let [a, b, c, d, ..] = random_seed().to_le_bytes();
    let part = f64::from(u32::from_le_bytes([a, b, c, d])) / f64::from(u32::MAX);
    (most - least).mul_add(part, least)
}

#[cfg(test)]
mod tests {
    use super::path;

    #[test]
    fn only_a_long_move_has_a_path_and_it_never_jumps() {
        assert_eq!(path((0.0, 0.0), (60.0, 80.0)).count(), 0);
        let (from, to) = ((300.0, 0.0), (900.0, 600.0));
        let mut last = from;
        for point in path(from, to).chain([to]) {
            let jump = (point.0 - last.0).hypot(point.1 - last.1);
            assert!(jump < 80.0, "{last:?} to {point:?}");
            last = point;
        }
        assert!(path(from, to).count() > 15);
    }
}
