//! Running external tools (git, docker) without ever hanging on them.

use anyhow::{Context, Result, bail};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Where tools live when `PATH` is the bare one launchd gives the login service.
const EXTRA_BIN_DIRS: &[&str] =
    &["/opt/homebrew/bin", "/usr/local/bin", "~/.cargo/bin", "~/.local/bin", "~/.bun/bin", "~/.orbstack/bin", "~/go/bin"];

pub fn which(bin: &str) -> Option<PathBuf> {
    let path = std::env::var("PATH").unwrap_or_default();
    path.split(':')
        .map(PathBuf::from)
        .chain(EXTRA_BIN_DIRS.iter().map(|d| crate::model::expand_tilde(d)))
        .map(|d| d.join(bin))
        .find(|p| p.is_file())
}

/// Run a program, return its stdout. Fails on a non-zero exit, and kills it after `timeout`.
pub fn run(bin: &Path, args: &[&str], timeout: Duration) -> Result<String> {
    let name = bin.file_name().unwrap_or_default().to_string_lossy().to_string();
    let mut child = Command::new(bin)
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("start {name}"))?;
    let drain = |mut r: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = r.read_to_end(&mut b);
            String::from_utf8_lossy(&b).to_string()
        })
    };
    let out = drain(Box::new(child.stdout.take().context("stdout")?));
    let err = drain(Box::new(child.stderr.take().context("stderr")?));
    let deadline = Instant::now() + timeout;
    let mut nap = Duration::from_millis(1);
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("{name} did not answer within {}s", timeout.as_secs());
        }
        std::thread::sleep(nap);
        nap = (nap * 2).min(Duration::from_millis(50));
    };
    if !status.success() {
        let e = err.join().unwrap_or_default();
        bail!("{name}: {}", e.lines().next().unwrap_or("failed"));
    }
    Ok(out.join().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_captures_fails_and_times_out() {
        let sh = Path::new("/bin/sh");
        assert_eq!(run(sh, &["-c", "echo hi"], Duration::from_secs(5)).unwrap(), "hi\n");
        assert!(run(sh, &["-c", "echo bad >&2; exit 3"], Duration::from_secs(5)).unwrap_err().to_string().contains("bad"));
        assert!(run(Path::new("/bin/sleep"), &["5"], Duration::from_millis(50)).unwrap_err().to_string().contains("did not answer"));
    }
}
