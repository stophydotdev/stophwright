//! Chromium handles a session's commands in the order they came, but answers may come back in any
//! order.

use std::time::{Duration, Instant};

use serde_json::Value;

use super::incoming::{Incoming, Outcome};
use super::{COMMAND_TIMEOUT, Connection, Link, failed, parsed};
use crate::error::{Error, Result};

const WINDOW: usize = 64;

pub(crate) type Call = (&'static str, Value);

impl Connection {
    pub(crate) fn pipeline(&mut self, calls: Vec<Call>, at: Option<&str>) -> Result<()> {
        let link = &mut *self.link.borrow_mut();
        let until = Instant::now() + COMMAND_TIMEOUT;
        let (mut calls, mut first) = (calls.into_iter().peekable(), None);
        while calls.peek().is_some() && first.is_none() {
            let sent = send(link, calls.by_ref().take(WINDOW), at)?;
            let left = until.saturating_duration_since(Instant::now());
            first = answers(link, sent, left).err();
        }
        first.map_or(Ok(()), Err)
    }
}

fn send(
    link: &mut Link,
    calls: impl Iterator<Item = Call>,
    at: Option<&str>,
) -> Result<Vec<(u64, &'static str)>> {
    let sent = calls.map(|(method, params)| Ok((link.send(method, params, at)?, method)));
    sent.collect()
}

impl Connection {
    /// Makes the same calls in every one of `sessions`, and returns the first failure once all
    /// answered.
    pub(crate) fn everywhere(&mut self, calls: &[Call], sessions: &[String]) -> Result<()> {
        let link = &mut *self.link.borrow_mut();
        let mut sent = Vec::new();
        for session in sessions {
            sent.extend(send(link, calls.iter().cloned(), Some(session))?);
        }
        answers(link, sent, COMMAND_TIMEOUT)
    }

    pub(crate) fn together_at<const N: usize>(
        &mut self,
        calls: [(&str, Value, Option<&str>); N],
    ) -> Result<[Result<Value>; N]> {
        let link = &mut *self.link.borrow_mut();
        let mut sent = [(0, ""); N];
        for (slot, (method, params, at)) in sent.iter_mut().zip(calls) {
            *slot = (link.send(method, params, at)?, method);
        }
        let mut results = std::array::from_fn(|_| None);
        collect(link, &sent, &mut results)?;
        Ok(results.map(|result| result.unwrap_or(Ok(Value::Null))))
    }
}

fn collect(
    link: &mut Link,
    sent: &[(u64, &str)],
    results: &mut [Option<Result<Value>>],
) -> Result<()> {
    let deadline = Instant::now() + COMMAND_TIMEOUT;
    while let Some(index) = results.iter().position(Option::is_none) {
        let waiting = sent.get(index).map_or("", |(_, method)| method);
        match link.next(deadline, waiting)? {
            Incoming::Answer(id, outcome) => settle(sent, results, id, outcome),
            incoming @ (Incoming::Event(_) | Incoming::Other) => link.keep_read(incoming),
        }
    }
    Ok(())
}

fn settle(sent: &[(u64, &str)], results: &mut [Option<Result<Value>>], id: u64, outcome: Outcome) {
    let Some(index) = sent.iter().position(|(sent, _)| *sent == id) else {
        return;
    };
    let method = sent.get(index).map_or("", |(_, method)| method);
    if let Some(slot) = results.get_mut(index) {
        *slot = Some(parsed(method, outcome));
    }
}

fn answers(link: &mut Link, mut pending: Vec<(u64, &'static str)>, limit: Duration) -> Result<()> {
    let deadline = Instant::now() + limit;
    let mut first = None;
    while let Some((_, waiting)) = pending.first() {
        match link.next(deadline, waiting)? {
            Incoming::Answer(id, outcome) => {
                let failure = answered(&mut pending, id, outcome);
                first = first.or(failure);
            }
            incoming @ (Incoming::Event(_) | Incoming::Other) => link.keep_read(incoming),
        }
    }
    first.map_or(Ok(()), Err)
}

fn answered(pending: &mut Vec<(u64, &'static str)>, id: u64, outcome: Outcome) -> Option<Error> {
    let index = pending.iter().position(|(sent, _)| *sent == id)?;
    let (_, method) = pending.swap_remove(index);
    outcome.err().map(|message| failed(method, message))
}
