//! What a pool's browsers block: images, fonts and media, on top of what the caller asked for.

use crate::browser::Launch;
use crate::net::block::Blocked;

/// What a read rarely needs and a page spends most of its bytes on.
const HEAVY: [Blocked; 3] = [Blocked::Images, Blocked::Fonts, Blocked::Media];

pub(crate) fn without_heavy(mut launch: Launch) -> Launch {
    let missing = HEAVY
        .into_iter()
        .filter(|kind| !launch.block.contains(kind));
    let missing: Vec<Blocked> = missing.collect();
    launch.block.extend(missing);
    launch
}
