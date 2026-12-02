use std::{
    env,
    io::{self, Read},
    process::{Child, Command, ExitStatus, Stdio},
    sync::mpsc::SyncSender,
    thread,
};

pub(super) struct Run {
    child: Child,
    id: u64,
    streams_left: u8,
}

pub(super) enum Message {
    Request(io::Result<Option<String>>),
    Output(u64, &'static str, String),
    StreamClosed(u64),
}

#[inline(never)]
pub(super) fn spawn_worker(task: Box<dyn FnOnce() + Send>) -> io::Result<()> {
    thread::Builder::new().spawn(task).map(drop)
}

impl Run {
    pub(super) fn start(program: &str, id: u64, sender: &SyncSender<Message>) -> io::Result<Self> {
        let mut child = Command::new(env::current_exe()?)
            .arg("run")
            .arg(program)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");
        let run = Self {
            child,
            id,
            streams_left: 2,
        };
        spawn_reader(Box::new(stdout), id, "stdout", sender.clone())?;
        spawn_reader(Box::new(stderr), id, "stderr", sender.clone())?;
        Ok(run)
    }

    pub(super) fn matches(&self, id: u64) -> bool {
        self.id == id
    }

    pub(super) fn stream_closed(&mut self) {
        self.streams_left -= 1;
    }

    pub(super) fn is_drained(&self) -> bool {
        self.streams_left == 0
    }

    pub(super) fn try_finish(&mut self) -> io::Result<Option<i32>> {
        self.child.try_wait().map(|status| status.map(exit_code))
    }

    pub(super) fn stop(&mut self) -> io::Result<i32> {
        if let Some(code) = self.try_finish()? {
            return Ok(code);
        }
        if let Err(error) = self.child.kill() {
            return self.try_finish()?.ok_or(error);
        }
        self.child.wait().map(exit_code)
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

fn exit_code(status: ExitStatus) -> i32 {
    status.code().unwrap_or(1)
}

fn spawn_reader(
    mut input: Box<dyn Read + Send>,
    id: u64,
    category: &'static str,
    sender: SyncSender<Message>,
) -> io::Result<()> {
    spawn_worker(Box::new(move || {
        // A chunk may end partway through a UTF-8 character.
        let mut buffer = [0; 8192 + 3];
        let mut carry = 0;
        loop {
            let read = match input.read(&mut buffer[carry..]) {
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => {
                    let _ = sender.send(Message::Output(
                        id,
                        "stderr",
                        format!("Failed to read Nox {category}: {error}\n"),
                    ));
                    break;
                }
            };
            let end = carry + read;
            let (text, trailing) = decode_chunk(&buffer[..end], read == 0);
            carry = trailing;
            buffer.copy_within(end - carry..end, 0);
            if !text.is_empty() && sender.send(Message::Output(id, category, text)).is_err() {
                return;
            }
            if read == 0 {
                break;
            }
        }
        let _ = sender.send(Message::StreamClosed(id));
    }))
}

fn decode_chunk(mut bytes: &[u8], eof: bool) -> (String, usize) {
    let mut text = String::new();
    loop {
        match std::str::from_utf8(bytes) {
            Ok(rest) => {
                text.push_str(rest);
                return (text, 0);
            }
            Err(error) => {
                let (valid, rest) = bytes.split_at(error.valid_up_to());
                text.push_str(std::str::from_utf8(valid).expect("valid UTF-8 prefix"));
                match error.error_len() {
                    Some(len) => {
                        text.push('\u{fffd}');
                        bytes = &rest[len..];
                    }
                    None if eof => {
                        text.push('\u{fffd}');
                        return (text, 0);
                    }
                    None => return (text, rest.len()),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::decode_chunk;

    #[test]
    fn keeps_only_unfinished_utf8_at_end_of_chunk() {
        assert_eq!(
            decode_chunk(b"a\xc2b\xe4\xb8", false),
            ("a\u{fffd}b".into(), 2)
        );
        assert_eq!(decode_chunk(b"\xe4\xb8\xad", false), ("\u{4e2d}".into(), 0));
        assert_eq!(decode_chunk(b"a\xe4\xb8", true), ("a\u{fffd}".into(), 0));
    }
}
