//! DevTools messages on the pipe, each ended by a zero byte.

use std::borrow::Cow;
use std::io::{BufRead, Read as _};

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

/// The largest message the relay holds. A page can have the browser send one of any size. The relay
/// holds it twice while it writes it anew for its client, and once until the client took it.
pub(super) const LARGEST: u64 = 128 << 20;
/// Holds the session a message is for, which Chromium writes last.
const END: usize = 256;

/// A message, with what the relay does not read left as it was written.
#[derive(Debug, Default, Deserialize, Serialize)]
pub(super) struct Message<'a> {
    /// Chromium takes no other number.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) id: Option<i32>,
    #[serde(borrow, skip_serializing_if = "Option::is_none")]
    pub(super) method: Option<Cow<'a, str>>,
    #[serde(borrow, skip_serializing_if = "Option::is_none")]
    pub(super) params: Option<&'a RawValue>,
    #[serde(borrow, skip_serializing_if = "Option::is_none")]
    pub(super) result: Option<&'a RawValue>,
    #[serde(borrow, skip_serializing_if = "Option::is_none")]
    error: Option<&'a RawValue>,
    #[serde(borrow, rename = "sessionId", skip_serializing_if = "Option::is_none")]
    pub(super) session: Option<Cow<'a, str>>,
}

#[derive(Deserialize)]
struct Named {
    #[serde(rename = "sessionId")]
    session: String,
}

impl<'a> Message<'a> {
    pub(super) fn request(method: &'a str, params: &'a str) -> Self {
        Self {
            method: Some(Cow::Borrowed(method)),
            params: serde_json::from_str(params).ok(),
            ..Self::default()
        }
    }

    pub(super) fn parse(text: &'a [u8]) -> Option<Self> {
        serde_json::from_slice(text).ok()
    }

    pub(super) fn text(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }
}

/// The session that `params` or a `result` names.
pub(super) fn named(value: Option<&RawValue>) -> Option<String> {
    let named: Named = serde_json::from_str(value?.get()).ok()?;
    Some(named.session)
}

/// The session at the `end` of a message, whose start is gone.
pub(super) fn last_session(end: &[u8]) -> Option<String> {
    let end = String::from_utf8_lossy(end);
    let (_, session) = end.rsplit_once("\"sessionId\":\"")?;
    session.strip_suffix("\"}").map(str::to_owned)
}

pub(super) enum Read {
    Whole(Vec<u8>),
    TooLarge { length: u64, end: Vec<u8> },
}

/// The next message, or `None` once the browser closed the pipe.
pub(super) fn read(from: &mut impl BufRead) -> Option<Read> {
    read_within(from, LARGEST)
}

pub(super) fn read_within(from: &mut impl BufRead, largest: u64) -> Option<Read> {
    let mut text = Vec::new();
    let mut length = 0;
    loop {
        let read = from.by_ref().take(largest).read_until(0, &mut text).ok()?;
        length += u64::try_from(read).ok()?;
        if text.pop_if(|last| *last == 0).is_some() {
            break;
        }
        if read == 0 {
            return None;
        }
        text.drain(..text.len().saturating_sub(END));
        text.shrink_to_fit();
    }
    Some(if length > largest {
        let end = text.split_off(text.len().saturating_sub(END));
        Read::TooLarge { length, end }
    } else {
        Read::Whole(text)
    })
}
