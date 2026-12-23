//! The process's relay workers, shared fairly among its contexts: each holds at most an even
//! share, and a context with no tunnel can always start one, past the process's cap.

use std::sync::atomic::AtomicUsize;

use super::relay::{MAX_TUNNELS, MAX_WORKERS};

/// The relays of this process, one per context with a proxy or a guard.
pub(crate) static RELAYS: AtomicUsize = AtomicUsize::new(0);

/// The fewest tunnels a relay may hold however many relays share [`MAX_WORKERS`].
const LEAST_TUNNELS: u64 = 8;

/// The tunnels one relay may hold now: an even share of [`MAX_WORKERS`] among the relays
/// running, between [`LEAST_TUNNELS`] and [`MAX_TUNNELS`], so no context starves the others.
pub(crate) fn share(relays: usize) -> u64 {
    let relays = u64::try_from(relays.max(1)).unwrap_or(u64::MAX);
    (MAX_WORKERS / relays).clamp(LEAST_TUNNELS, MAX_TUNNELS)
}

/// Where a tunnel's worker counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Seat {
    /// Among the process's [`MAX_WORKERS`].
    Shared,
    /// Past them: the only tunnel of a context that holds none, so every context can always
    /// reach its pages. There are at most as many as contexts.
    First,
}

/// The seat for a new tunnel of a context that held `open` tunnels, when the process had a
/// worker `free`, or `None` when it must wait for one of its own tunnels to end.
pub(crate) const fn seat(open: u64, free: bool) -> Option<Seat> {
    match (free, open) {
        (true, _) => Some(Seat::Shared),
        (false, 0) => Some(Seat::First),
        (false, _) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{Seat, seat};

    #[test]
    fn a_context_without_a_tunnel_gets_one_though_every_worker_is_taken() {
        assert_eq!(seat(0, false), Some(Seat::First));
        assert_eq!(seat(3, false), None);
        assert_eq!(seat(3, true), Some(Seat::Shared));
        assert_eq!(seat(0, true), Some(Seat::Shared));
    }
}
