use std::{
    io::{self, BufReader, Write},
    sync::mpsc::{self, RecvTimeoutError, SyncSender},
    time::Duration,
};

use nox_core::JsonValue;

use crate::{
    lsp::{json_escape, read_message, write_message},
    JsonParser,
};

mod process;
use process::{spawn_worker, Message, Run};

pub fn run_stdio() -> io::Result<()> {
    let (sender, messages) = mpsc::sync_channel(16);
    spawn_worker(Box::new({
        let sender = sender.clone();
        move || {
            let mut input = BufReader::new(io::stdin().lock());
            loop {
                let message = read_message(&mut input);
                let done = !matches!(&message, Ok(Some(_)));
                if sender.send(Message::Request(message)).is_err() || done {
                    break;
                }
            }
        }
    }))?;

    let mut output = io::stdout().lock();
    let mut session = Session::default();
    loop {
        let message = if session.finish_if_drained(&mut output)? {
            match messages.recv_timeout(Duration::from_millis(10)) {
                Ok(message) => message,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else {
            let Ok(message) = messages.recv() else { break };
            message
        };
        let message = match message {
            Message::Request(result) => match result? {
                Some(message) => message,
                None => break,
            },
            Message::Output(id, category, text) => {
                if session.run.as_ref().is_some_and(|run| run.matches(id)) {
                    session.output(&mut output, category, &text)?;
                }
                continue;
            }
            Message::StreamClosed(id) => {
                if let Some(run) = session.run.as_mut().filter(|run| run.matches(id)) {
                    run.stream_closed();
                }
                continue;
            }
        };
        let Ok(JsonValue::Object(request)) = JsonParser::new(&message).parse() else {
            continue;
        };
        let Some(JsonValue::String(command)) = request.get("command") else {
            continue;
        };
        let seq = request
            .get("seq")
            .and_then(|value| value.as_i64().ok())
            .filter(|&value| value >= 0)
            .unwrap_or(0);
        let arguments = match request.get("arguments") {
            Some(JsonValue::Object(fields)) => Some(fields),
            _ => None,
        };
        let mut respond = |session: &mut Session, success: bool, fields: &str| {
            session.respond(&mut output, seq, command, success, fields)
        };
        match command.as_str() {
            "initialize" => {
                respond(
                    &mut session,
                    true,
                    r#", "body":{"supportsConfigurationDoneRequest":true,"supportsTerminateRequest":true,"supportsConditionalBreakpoints":false,"supportsSteppingGranularity":false}"#,
                )?;
                session.send(&mut output, r#""type":"event","event":"initialized""#)?;
            }
            "setBreakpoints" => {
                let count = match arguments.and_then(|args| args.get("breakpoints")) {
                    Some(JsonValue::Array(items)) => items.len(),
                    _ => 0,
                };
                let entries =
                    vec![r#"{"verified":false,"message":"Breakpoints are not supported"}"#; count]
                        .join(",");
                respond(
                    &mut session,
                    true,
                    &format!(r#", "body":{{"breakpoints":[{entries}]}}"#),
                )?;
            }
            "setExceptionBreakpoints" => {
                respond(&mut session, true, r#", "body":{"breakpoints":[]}"#)?
            }
            "launch" if session.run.is_some() => respond(
                &mut session,
                false,
                r#", "message":"A Nox script is already running""#,
            )?,
            "launch" => {
                let program =
                    arguments.and_then(|args| match (args.get("noDebug"), args.get("program")) {
                        (Some(JsonValue::Bool(true)), Some(JsonValue::String(path)))
                            if !path.is_empty() =>
                        {
                            Some(path.clone())
                        }
                        _ => None,
                    });
                session.program = program;
                if session.program.is_some() {
                    respond(&mut session, true, "")?;
                } else {
                    respond(
                        &mut session,
                        false,
                        r#", "message":"Set a program and use Run Without Debugging; Nox cannot pause or step""#,
                    )?;
                }
            }
            "configurationDone" => {
                respond(&mut session, true, "")?;
                if let Some(program) = session.program.take() {
                    session.launch(&mut output, &program, &sender)?;
                }
            }
            "threads" => respond(&mut session, true, r#", "body":{"threads":[]}"#)?,
            "terminate" | "disconnect" => match session.stop() {
                Ok(code) => {
                    respond(&mut session, true, "")?;
                    if let Some(code) = code {
                        session.exited(&mut output, code)?;
                    }
                    if command == "disconnect" {
                        break;
                    }
                }
                Err(error) => respond(
                    &mut session,
                    false,
                    &format!(r#", "message":"{}""#, json_escape(&error.to_string())),
                )?,
            },
            _ => respond(
                &mut session,
                false,
                r#", "message":"Nox only supports Run Without Debugging""#,
            )?,
        }
    }
    Ok(())
}

#[derive(Default)]
struct Session {
    seq: u64,
    program: Option<String>,
    run: Option<Run>,
}

impl Session {
    #[inline(never)]
    fn respond(
        &mut self,
        output: &mut impl Write,
        seq: i64,
        command: &str,
        success: bool,
        fields: &str,
    ) -> io::Result<()> {
        self.send(output, &format!(
            r#""type":"response","request_seq":{seq},"command":"{}","success":{success}{fields}"#,
            json_escape(command),
        ))
    }

    #[inline(never)]
    fn send(&mut self, output: &mut impl Write, fields: &str) -> io::Result<()> {
        self.seq += 1;
        write_message(output, &format!(r#"{{"seq":{},{fields}}}"#, self.seq))
    }

    fn launch(
        &mut self,
        output: &mut impl Write,
        program: &str,
        sender: &SyncSender<Message>,
    ) -> io::Result<()> {
        match Run::start(program, self.seq, sender) {
            Ok(run) => self.run = Some(run),
            Err(error) => {
                self.output(
                    output,
                    "stderr",
                    &format!("Failed to launch Nox: {error}\n"),
                )?;
                self.exited(output, 1)?;
            }
        }
        Ok(())
    }

    // Both readers delivered their final frames; the child may still be closing.
    fn finish_if_drained(&mut self, output: &mut impl Write) -> io::Result<bool> {
        let Some(run) = self.run.as_mut().filter(|run| run.is_drained()) else {
            return Ok(false);
        };
        if let Some(code) = run.try_finish()? {
            self.run = None;
            self.exited(output, code)?;
            return Ok(false);
        }
        Ok(true)
    }

    fn stop(&mut self) -> io::Result<Option<i32>> {
        self.program = None;
        let code = self.run.as_mut().map(Run::stop).transpose()?;
        self.run = None;
        Ok(code)
    }

    fn exited(&mut self, output: &mut impl Write, exit_code: i32) -> io::Result<()> {
        self.send(
            output,
            &format!(r#""type":"event","event":"exited","body":{{"exitCode":{exit_code}}}"#),
        )?;
        self.send(output, r#""type":"event","event":"terminated""#)
    }

    fn output(&mut self, writer: &mut impl Write, category: &str, text: &str) -> io::Result<()> {
        if !text.is_empty() {
            self.send(writer, &format!(r#""type":"event","event":"output","body":{{"category":"{category}","output":"{}"}}"#, json_escape(text)))?;
        }
        Ok(())
    }
}
