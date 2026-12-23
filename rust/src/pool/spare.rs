//! One context made ahead per browser, so a read that repeats the last one's settings finds its
//! context and tab open and only has to navigate.
//!
//! A spare is a fresh context no page was ever loaded in. A read takes it whole and closes it like
//! any other, so nothing of one read reaches the next. It lives on a connection of its own:
//! whatever ends its thread closes the connection, and Chromium disposes the context with it.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use super::PageOptions;
use super::memory::available;
use crate::browser::context::Made;
use crate::browser::stock::Stock;
use crate::browser::{Browser, Caps};
use crate::cdp::{Connection, Moved};

pub(super) const KEPT: Duration = Duration::from_secs(5);

/// How long making one may take: past it the browser is busy or hung, and a spare helps no one.
const MADE_WITHIN: Duration = Duration::from_secs(10);

/// How long a read waits for the spare another thread is making for it. Making its own would
/// take about as long, and only one read waits.
const AWAITED: Duration = Duration::from_secs(1);

pub(super) struct Spare {
    pub(super) made: Made,
    pub(super) connection: Moved,
}

/// The browser a spare is made on, and the memory it must leave free.
pub(super) struct Order {
    pub(super) ws_url: String,
    pub(super) group: i32,
    pub(super) caps: Caps,
    pub(super) stock: Stock,
    pub(super) needs: u64,
}

#[derive(Default)]
pub(crate) struct Spares {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    /// What the last read asked for, and whether the one before asked for the same.
    last: Option<(PageOptions, bool)>,
    slot: Slot,
    /// Counts the spares made, so a thread knows its own.
    made: u64,
    closed: bool,
}

#[derive(Default)]
enum Slot {
    #[default]
    Empty,
    /// A thread makes one; whether a read waits for it already.
    Making(PageOptions, bool),
    Ready(PageOptions, Box<Spare>),
}

impl Slot {
    /// `mine` says that the read that asks is the one waiting.
    fn is_making(&self, options: &PageOptions, mine: bool) -> bool {
        matches!(self, Self::Making(from, waited) if (mine || !waited) && from.makes(options))
    }

    fn take_ready(&mut self, options: &PageOptions) -> Option<Spare> {
        if !matches!(self, Self::Ready(from, _) if from.makes(options)) {
            return None;
        }
        match std::mem::take(self) {
            Self::Ready(_, spare) => Some(*spare),
            Self::Empty | Self::Making(..) => None,
        }
    }
}

impl Spares {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits up to [`AWAITED`] for a spare in the making, unless another read waits for it.
    pub(super) fn take(&self, options: &PageOptions, until: Instant) -> Option<Spare> {
        let until = until.min(Instant::now() + AWAITED);
        let mut state = self.lock();
        let again = (state.last.as_ref()).is_some_and(|(last, _)| last.makes(options));
        state.last = Some((options.clone(), again));
        let mut mine = false;
        while state.slot.is_making(options, mine) && Instant::now() < until {
            mine = true;
            state.slot = Slot::Making(options.clone(), true);
            let left = until.saturating_duration_since(Instant::now());
            let waited = self.changed.wait_timeout(state, left);
            state = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
        let taken = state.slot.take_ready(options);
        drop(state);
        self.changed.notify_all();
        taken
    }

    /// Makes the next spare when the last two reads asked for the same and none is there or on its
    /// way. One for other settings makes way.
    pub(super) fn refill(self: &Arc<Self>, order: Order) {
        let mut state = self.lock();
        let Some((options, true)) = state.last.clone() else {
            return;
        };
        let taken = match &state.slot {
            Slot::Empty => false,
            Slot::Making(..) => true,
            Slot::Ready(from, _) => from.makes(&options),
        };
        if state.closed || taken {
            return;
        }
        let old = std::mem::replace(&mut state.slot, Slot::Making(options.clone(), false));
        state.made += 1;
        let number = state.made;
        drop(state);
        drop(old);
        let spares = Arc::clone(self);
        let thread = thread::Builder::new().name("stophwright-spare".to_owned());
        let started = thread.spawn(move || spares.keep(number, &order, options));
        if started.is_err() {
            self.lock().slot = Slot::Empty;
        }
    }

    /// Lets the spare go if no read took it within [`KEPT`], so an idle pool holds none.
    fn keep(&self, number: u64, order: &Order, options: PageOptions) {
        let made = make(order, &options);
        let mut state = self.lock();
        if state.closed {
            return;
        }
        let made = made.map(|spare| Slot::Ready(options, Box::new(spare)));
        state.slot = made.unwrap_or_default();
        self.changed.notify_all();
        let waits = |kept: &mut State| kept.made == number && matches!(kept.slot, Slot::Ready(..));
        let waited = self.changed.wait_timeout_while(state, KEPT, waits);
        let (mut left, waited) = waited.unwrap_or_else(PoisonError::into_inner);
        let old = waited.timed_out().then(|| std::mem::take(&mut left.slot));
        drop(left);
        drop(old);
    }

    #[cfg(test)]
    pub(super) fn holds(&self, options: &PageOptions) -> bool {
        let making = |state: &mut State| matches!(state.slot, Slot::Making(..));
        let settled = self.changed.wait_while(self.lock(), making);
        let state = settled.unwrap_or_else(PoisonError::into_inner);
        matches!(&state.slot, Slot::Ready(from, _) if from.makes(options))
    }

    pub(super) fn close(&self) {
        let mut state = self.lock();
        state.closed = true;
        let old = std::mem::take(&mut state.slot);
        drop(state);
        self.changed.notify_all();
        drop(old);
    }
}

/// `None` when memory is short or the browser fails: the read that would have taken it makes its
/// own, and reports why it cannot.
fn make(order: &Order, options: &PageOptions) -> Option<Spare> {
    if available().is_some_and(|free| free < order.needs) {
        return None;
    }
    let until = Instant::now() + MADE_WITHIN;
    let mut connection = Connection::open_capped(&order.ws_url, until, order.caps.message).ok()?;
    connection.spend(until);
    let browser = Browser::over(
        connection.clone(),
        &order.ws_url,
        order.group,
        (order.caps, order.stock.clone()),
    );
    let context = options.open(&browser, until).ok()?;
    context.prepare().ok()?;
    let made = context.leave();
    drop(browser);
    let connection = connection.into_moved()?;
    Some(Spare { made, connection })
}
