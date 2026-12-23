use std::io;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tungstenite::Message;

use super::ending::ended;
use super::incoming::{Incoming, text};
use super::{COMMAND_TIMEOUT, Event, Link, command, until};
use crate::error::{Error, ErrorKind, Result};

/// Setting the socket's read timeout is a system call, and a burst of messages is read well within
/// this.
const ARMED_WITHIN: Duration = Duration::from_millis(1);

impl Link {
    /// A write that fails may have sent part of its frame, so the link is poisoned.
    pub(super) fn write_within(
        &mut self,
        method: &str,
        params: Value,
        (session, grace): (Option<&str>, Option<Duration>),
    ) -> Result<u64> {
        self.healthy()?;
        let left = self
            .deadline
            .map(|end| end.saturating_duration_since(Instant::now()));
        if grace.is_none() && left.is_some_and(|left| left.is_zero()) {
            let what = self.doing.as_deref().unwrap_or(method);
            let message = format!("{what}: the deadline passed first");
            return Err(Error::new(ErrorKind::Timeout, message));
        }
        let limit = left.map_or(COMMAND_TIMEOUT, |left| left.min(COMMAND_TIMEOUT));
        let limit = grace.unwrap_or(limit).max(Duration::from_millis(1));
        self.arm_write(limit);
        self.next_id += 1;
        let id = self.next_id;
        let failed =
            |error: &dyn std::fmt::Display| Error::new(ErrorKind::Connection, error.to_string());
        let text = command(id, method, params, session).map_err(|error| failed(&error))?;
        let sent = self.socket.send(Message::text(text));
        sent.map_err(|error| {
            self.poison();
            failed(&error)
        })?;
        Ok(id)
    }

    fn late(&self, what: &str) -> Error {
        let message = self.doing.as_ref().map_or_else(
            || what.to_owned(),
            |doing| format!("{doing}: it took too long"),
        );
        Error::maybe_ran(ErrorKind::Timeout, message)
    }

    pub(super) fn next(&mut self, deadline: Instant, what: &str) -> Result<Incoming> {
        self.healthy()?;
        let deadline = self.deadline.map_or(deadline, |end| end.min(deadline));
        until(|| {
            let left = deadline
                .checked_duration_since(Instant::now())
                .filter(|left| !left.is_zero())
                .ok_or_else(|| self.late(what))?;
            self.arm(left)?;
            self.read()
        })
    }

    pub(super) fn read(&mut self) -> Result<Option<Incoming>> {
        let incoming = match self.socket.read() {
            Ok(Message::Text(text)) => Incoming::parse(&text),
            Ok(Message::Binary(_) | Message::Ping(_) | Message::Pong(_) | Message::Frame(_)) => {
                Incoming::Other
            }
            Ok(Message::Close(_)) => {
                self.poison();
                let closed = Error::maybe_ran(ErrorKind::Connection, "the browser closed it");
                return Err(closed);
            }
            Err(tungstenite::Error::Io(error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) =>
            {
                return Ok(None);
            }
            Err(tungstenite::Error::Capacity(error)) => {
                self.poison();
                let message = format!("a DevTools message past this connection's cap: {error}");
                return Err(Error::maybe_ran(ErrorKind::TooLarge, message));
            }
            Err(error) => {
                self.poison();
                return Err(Error::maybe_ran(ErrorKind::Connection, error.to_string()));
            }
        };
        let incoming = self.take_closed(incoming);
        let Incoming::Event(event) = &incoming else {
            return Ok(Some(incoming));
        };
        if self.handled(event) || self.dismissed(event) {
            return Ok(Some(Incoming::Other));
        }
        if let Some(guarded) = self.guarded.as_deref()
            && ended(event, guarded)
        {
            let what = format!(
                "{}: the tab's renderer crashed or the tab closed",
                event.method
            );
            return Err(Error::maybe_ran(ErrorKind::Crashed, what));
        }
        if event.method == "Target.detachedFromTarget" {
            let gone = event.params.get("sessionId").and_then(Value::as_str);
            self.sessions
                .retain(|_, session| Some(session.as_str()) != gone);
            self.worlds
                .retain(|(session, _), _| Some(session.as_str()) != gone);
        }
        if event.method == "Page.frameNavigated"
            && let (Some(session), Some(frame)) = (
                event.session.as_deref(),
                event.params.pointer("/frame/id").and_then(Value::as_str),
            )
        {
            self.worlds.remove(&(session.to_owned(), frame.to_owned()));
        }
        Ok(Some(incoming))
    }

    /// A dialog holds its page's scripts until someone answers it, and nobody is there to.
    fn dismissed(&mut self, event: &Event) -> bool {
        if event.method != "Page.javascriptDialogOpening" {
            return false;
        }
        let accept = text(&event.params, "/type") == Some("beforeunload");
        let session = event.session.as_deref();
        let answer = json!({"accept": accept});
        self.send("Page.handleJavaScriptDialog", answer, session)
            .is_ok()
    }

    /// The next bytes may sit in the middle of a message.
    fn poison(&mut self) {
        self.poisoned = true;
        self.socket
            .get_ref()
            .shutdown(std::net::Shutdown::Both)
            .ok();
    }

    fn healthy(&self) -> Result<()> {
        if self.poisoned {
            let message = "the DevTools connection failed earlier: open a new one";
            return Err(Error::maybe_ran(ErrorKind::Connection, message));
        }
        Ok(())
    }

    fn arm(&mut self, wait: Duration) -> Result<()> {
        if self
            .armed
            .is_some_and(|armed| armed.abs_diff(wait) <= ARMED_WITHIN)
        {
            return Ok(());
        }
        let set = self.socket.get_mut().set_read_timeout(Some(wait));
        set.map_err(|error| Error::maybe_ran(ErrorKind::Connection, error.to_string()))?;
        self.armed = Some(wait);
        Ok(())
    }

    fn arm_write(&mut self, wait: Duration) {
        if self
            .write_armed
            .is_some_and(|armed| armed.abs_diff(wait) <= ARMED_WITHIN)
        {
            return;
        }
        if self.socket.get_ref().set_write_timeout(Some(wait)).is_ok() {
            self.write_armed = Some(wait);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};

    use serde_json::json;

    use crate::cdp::Connection;
    use crate::error::ErrorKind;

    #[test]
    fn a_message_past_the_cap_is_too_large_and_every_later_call_fails_at_once() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (done, wait) = mpsc::channel::<()>();
        thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            socket.read().ok();
            let big = format!(
                "{{\"id\":1,\"result\":{{\"x\":\"{}\"}}}}",
                "x".repeat(1 << 17)
            );
            socket.send(tungstenite::Message::text(big)).ok();
            socket
                .send(tungstenite::Message::text(r#"{"id":2,"result":{}}"#))
                .ok();
            wait.recv().ok();
        });
        let until = Instant::now() + Duration::from_secs(5);
        let address = format!("ws://127.0.0.1:{port}/");
        let mut connection = Connection::open_capped(&address, until, 1 << 16).unwrap();
        let first = connection.call("Browser.getVersion", json!({}), None);
        assert_eq!(
            first.err().map(|failure| failure.code),
            Some(ErrorKind::TooLarge)
        );
        let started = Instant::now();
        let next = connection.call("Browser.getVersion", json!({}), None);
        assert_eq!(
            next.err().map(|failure| failure.code),
            Some(ErrorKind::Connection)
        );
        assert!(started.elapsed() < Duration::from_millis(100));
        drop(done);
    }

    /// The kernel may take the whole last message just as the time ends. Then nothing is half sent,
    /// and the connection stays usable.
    #[test]
    fn a_write_to_a_browser_that_stops_reading_fails_by_the_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (resume, paused) = mpsc::channel::<()>();
        thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            paused.recv().ok();
            std::iter::from_fn(|| socket.read().ok()).for_each(drop);
        });
        let address = format!("ws://127.0.0.1:{port}/");
        let soon = Instant::now() + Duration::from_secs(5);
        let mut connection = Connection::open_until(&address, soon).unwrap();
        let _spending = connection.spending(Instant::now() + Duration::from_millis(500));
        let started = Instant::now();
        let big = json!({"expression": "x".repeat(1 << 20)});
        let mut sent = Ok(0);
        while sent.is_ok() && started.elapsed() < Duration::from_secs(10) {
            sent = connection.send("Runtime.evaluate", big.clone(), None);
        }
        let took = started.elapsed();
        let refused = sent.err().map(|failure| failure.code);
        assert!(refused.is_some(), "the writes never blocked");
        assert!(took < Duration::from_secs(2), "{took:?}");
        resume.send(()).ok();
        let after = connection.cleanup("Browser.getVersion", json!({}), None);
        let half_sent = refused == Some(ErrorKind::Connection);
        assert_eq!(after.is_err(), half_sent, "{refused:?}, then {after:?}");
    }
}
