//! JSON-lines protocol over a Unix socket between the CLI and the running daemon.

use crate::clean::CleanResult;
use crate::config::socket_path;
use crate::git::GitSnapshot;
use crate::model::Snapshot;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    Ping,
    Snapshot,
    Rescan {
        wait: bool,
    },
    Clean {
        ids: Vec<String>,
    },
    /// Repository states; `fresh` asks git about all of them again first.
    Git {
        fresh: bool,
    },
    Quit,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Response {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<Snapshot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cleaned: Option<Vec<CleanResult>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git: Option<GitSnapshot>,
}

impl Response {
    pub fn ok() -> Self {
        Response { ok: true, ..Default::default() }
    }
    pub fn err(e: impl ToString) -> Self {
        Response { ok: false, error: Some(e.to_string()), ..Default::default() }
    }
}

pub fn request(req: &Request, timeout: Duration) -> Result<Response> {
    let mut s = UnixStream::connect(socket_path()).context("daemon is not running")?;
    s.set_read_timeout(Some(timeout))?;
    s.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut line = serde_json::to_string(req)?;
    line.push('\n');
    s.write_all(line.as_bytes())?;
    let mut r = BufReader::new(s);
    let mut out = String::new();
    r.read_line(&mut out)?;
    let resp: Response = serde_json::from_str(&out).context("bad daemon response")?;
    if !resp.ok {
        anyhow::bail!(resp.error.unwrap_or_else(|| "daemon error".into()));
    }
    Ok(resp)
}

pub fn daemon_running() -> Option<u32> {
    request(&Request::Ping, Duration::from_secs(2)).ok().and_then(|r| r.pid)
}
