//! What the tests share: a page server, pages as addresses, proxies in `proxies` and a
//! TLS server in `tls`.

pub(crate) mod proxies;
pub(crate) mod tls;

use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::Command;
use std::sync::Arc;
use std::thread;

use rustix::process::{Pid, Signal, kill_process};

use crate::browser::Launch;
use crate::process::Options;

pub(crate) fn data_url(html: &str) -> String {
    let html = html.replace('%', "%25").replace('#', "%23");
    format!("data:text/html,{html}")
}

pub(crate) fn browser_options() -> Options {
    Options {
        launch: Launch {
            chrome: Some(crate::browser::chromium::locate().unwrap()),
            ..Launch::default()
        },
        ..Options::default()
    }
}

/// A row of `ps`, which macOS has as well as Linux.
pub(crate) struct Process {
    pub pid: i32,
    pub parent: i32,
    pub group: i32,
    pub command: String,
}

/// Every process that runs, zombies left out.
pub(crate) fn processes() -> Vec<Process> {
    let columns = "pid=,ppid=,pgid=,stat=,command=";
    let listed = Command::new("ps").args(["-axww", "-o", columns]).output();
    let rows = String::from_utf8_lossy(&listed.unwrap().stdout).into_owned();
    rows.lines().filter_map(process).collect()
}

fn process(row: &str) -> Option<Process> {
    let mut fields = row.split_whitespace();
    let mut number = || fields.next()?.parse().ok();
    let (pid, parent, group) = (number()?, number()?, number()?);
    let runs = !fields.next()?.starts_with('Z');
    runs.then(|| Process {
        pid,
        parent,
        group,
        command: fields.collect::<Vec<_>>().join(" "),
    })
}

/// How many bytes this process holds resident.
pub(crate) fn resident() -> u64 {
    crate::process::kilobytes("/proc/self/status", "VmRSS:").unwrap_or_else(|| {
        let me = std::process::id().to_string();
        let shown = Command::new("ps").args(["-o", "rss=", "-p", &me]).output();
        let shown = String::from_utf8(shown.unwrap().stdout).unwrap();
        shown.trim().parse::<u64>().unwrap() << 10
    })
}

/// Kills the renderers of the browser that leads the process group `group`.
pub(crate) fn kill_renderers(group: i32) {
    let renders = |one: &Process| one.group == group && one.command.contains("--type=renderer");
    for renderer in processes().into_iter().filter(renders) {
        kill_process(Pid::from_raw(renderer.pid).unwrap(), Signal::KILL).ok();
    }
}

/// Answers each path with what `pages` makes of it and the server's own port. Chromium runs iframes from `localhost` in a process of their own, as another site than
/// 127.0.0.1.
pub(crate) fn serve(pages: impl Fn(&str, u16) -> String + Send + Sync + 'static) -> u16 {
    listen(move |stream| answer(&stream, &pages)).port()
}

/// Chromium opens some connections it never sends a request on, so each has a thread of its own.
pub(crate) fn listen(answer: impl Fn(TcpStream) + Send + Sync + 'static) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let answer = Arc::new(answer);
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let answer = Arc::clone(&answer);
            thread::spawn(move || answer(stream));
        }
    });
    address
}

fn answer(mut stream: &TcpStream, pages: &impl Fn(&str, u16) -> String) {
    let port = stream.local_addr().unwrap().port();
    let mut request = String::new();
    BufReader::new(stream).read_line(&mut request).ok();
    let page = pages(request.split(' ').nth(1).unwrap_or("/"), port);
    let status = if page.is_empty() {
        "404 Not Found"
    } else {
        "200 OK"
    };
    let (head, length) = (format!("HTTP/1.1 {status}"), page.len());
    let head = format!("{head}\r\nContent-Type: text/html\r\nConnection: close");
    let reply = if page.starts_with("HTTP/") {
        page
    } else {
        format!("{head}\r\nContent-Length: {length}\r\n\r\n{page}")
    };
    stream.write_all(reply.as_bytes()).ok();
}
