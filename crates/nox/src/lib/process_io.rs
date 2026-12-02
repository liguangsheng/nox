use std::process::Command;

pub(super) fn run(
    program: &str,
    args: &[String],
    input: &str,
    timeout_ms: i64,
    cwd: Option<&str>,
    env_pairs: &[(String, String)],
) -> Result<(i64, String, String), String> {
    let mut command = Command::new(program);
    command.args(args);
    if let Some(dir) = cwd {
        command.current_dir(dir);
    }
    for (key, value) in env_pairs {
        if value == "<unset>" {
            command.env_remove(key);
        } else {
            command.env(key, value);
        }
    }
    capture(command, input.as_bytes(), timeout_ms)
}

#[cfg(not(unix))]
fn capture(_: Command, _: &[u8], _: i64) -> Result<(i64, String, String), String> {
    Err("process_run.unsupported-platform: bounded child process I/O requires Unix".into())
}

#[cfg(unix)]
mod unix {
    use std::{
        io::{self, Read, Write},
        os::{fd::OwnedFd, unix::net::UnixStream},
        process::{Child, Command, Stdio},
        thread,
        time::{Duration, Instant},
    };

    const OUTPUT_CAP: usize = 4 * 1024 * 1024;

    pub(super) fn capture(
        mut command: Command,
        input: &[u8],
        timeout_ms: i64,
    ) -> Result<(i64, String, String), String> {
        // Only the parent's endpoints are nonblocking; the child sees normal byte streams.
        let started = Instant::now();
        let (stdin, child_stdin) = channel()?;
        let (stdout, child_stdout) = channel()?;
        let (stderr, child_stderr) = channel()?;
        let child = command
            .stdin(child_stdin)
            .stdout(child_stdout)
            .stderr(child_stderr)
            .spawn()
            .map_err(|err| format!("process_run.spawn-failed: {err}"))?;
        drop(command);
        pump(child, stdin, stdout, stderr, input, started, timeout_ms)
    }

    fn channel() -> Result<(UnixStream, Stdio), String> {
        let (parent, child) = UnixStream::pair()
            .and_then(|(parent, child)| {
                parent.set_nonblocking(true)?;
                Ok((parent, child))
            })
            .map_err(|err| {
                format!("process_run.spawn-failed: cannot create child streams: {err}")
            })?;
        Ok((parent, Stdio::from(OwnedFd::from(child))))
    }

    fn pump(
        child: Child,
        stdin: UnixStream,
        stdout: UnixStream,
        stderr: UnixStream,
        mut input: &[u8],
        started: Instant,
        timeout_ms: i64,
    ) -> Result<(i64, String, String), String> {
        let mut child = Reap(Some(child));
        let (mut stdin, mut stdout, mut stderr) = (Some(stdin), Some(stdout), Some(stderr));
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let limit = (timeout_ms > 0).then(|| Duration::from_millis(timeout_ms as u64));
        let mut status = None;
        loop {
            let mut progress = false;
            if status.is_none() {
                if limit.is_some_and(|limit| started.elapsed() >= limit) {
                    return Err(format!(
                        "process_run.timeout: process timed out after {timeout_ms}ms"
                    ));
                }
                status = child
                    .0
                    .as_mut()
                    .unwrap()
                    .try_wait()
                    .map_err(|err| format!("process_run.wait-failed: {err}"))?;
                if status.is_some() {
                    child.0.take();
                }
            }
            if input.is_empty() || status.is_some() {
                stdin.take();
            }
            if let Some(stream) = &mut stdin {
                match stream.write(input) {
                    Ok(n) => {
                        input = &input[n..];
                        progress |= n != 0;
                    }
                    Err(err) if retryable(&err) => {}
                    Err(err) if err.kind() == io::ErrorKind::BrokenPipe => {
                        stdin.take();
                    }
                    Err(err) => return Err(format!("process_run.stdin-write-failed: {err}")),
                }
            }
            progress |= drain(&mut stdout, &mut out, "stdout", status.is_some())?;
            progress |= drain(&mut stderr, &mut err, "stderr", status.is_some())?;

            if let Some(status) = status {
                if stdout.is_none() && stderr.is_none() {
                    return Ok((
                        status.code().map_or(-1, i64::from),
                        String::from_utf8_lossy(&out).into_owned(),
                        String::from_utf8_lossy(&err).into_owned(),
                    ));
                }
                if limit.is_some_and(|limit| started.elapsed() >= limit) {
                    return Err(format!(
                        "process_run.timeout: process timed out after {timeout_ms}ms"
                    ));
                }
            }
            if !progress {
                thread::sleep(Duration::from_millis(1));
            }
        }
    }

    fn drain(
        stream: &mut Option<UnixStream>,
        output: &mut Vec<u8>,
        name: &str,
        child_exited: bool,
    ) -> Result<bool, String> {
        let Some(reader) = stream else {
            return Ok(false);
        };
        let mut buf = [0; 8192];
        match reader.read(&mut buf) {
            Ok(0) => {
                stream.take();
                Ok(false)
            }
            Ok(n) if n <= OUTPUT_CAP - output.len() => {
                output.extend_from_slice(&buf[..n]);
                Ok(true)
            }
            Ok(_) => Err(format!(
                "process_run.output-cap-{name}: {name} exceeded {OUTPUT_CAP} byte cap"
            )),
            Err(err) if retryable(&err) => {
                // Once the direct child exits, a descendant retaining a stream must not hold the call open.
                if child_exited && err.kind() == io::ErrorKind::WouldBlock {
                    stream.take();
                }
                Ok(false)
            }
            Err(err) => Err(format!("process_run.output-read-failed: {name}: {err}")),
        }
    }

    fn retryable(err: &io::Error) -> bool {
        matches!(
            err.kind(),
            io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
        )
    }

    struct Reap(Option<Child>);

    impl Drop for Reap {
        fn drop(&mut self) {
            if let Some(child) = &mut self.0 {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
}

#[cfg(unix)]
use unix::capture;
