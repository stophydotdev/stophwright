pub(crate) mod keys;
pub(crate) mod read;
mod socket;

pub(crate) use socket::{
    Call, Connection, Event, Handling, Inline, Link, Moved, failed, field, text,
};
