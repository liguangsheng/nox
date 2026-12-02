use std::{
    env,
    io::{self, BufReader, Write},
    process::{Command, Stdio},
};

use nox_core::JsonValue;

use crate::{
    lsp::{json_escape, read_message, write_message},
    JsonParser,
};

pub fn run_stdio() -> io::Result<()> {
    let mut input = BufReader::new(io::stdin().lock());
    let mut output = io::stdout().lock();
    let mut session = Session::default();
    while let Some(message) = read_message(&mut input)? {
        let Ok(JsonValue::Object(request)) = JsonParser::new(&message).parse() else {
            continue;
        };
        let Some(JsonValue::String(command)) = request.get("command") else {
            continue;
        };
        let seq = match request.get("seq") {
            Some(JsonValue::Number(value)) => *value as u64,
            _ => 0,
        };
        let arguments = match request.get("arguments") {
            Some(JsonValue::Object(fields)) => Some(fields),
            _ => None,
        };
        let mut respond = |session: &mut Session, success: bool, fields: &str| {
            session.send(&mut output, &format!(r#""type":"response","request_seq":{seq},"command":"{}","success":{success}{fields}"#, json_escape(command)))
        };
        match command.as_str() {
            "initialize" => {
                respond(
                    &mut session,
                    true,
                    r#", "body":{"supportsConfigurationDoneRequest":true,"supportsConditionalBreakpoints":false,"supportsSteppingGranularity":false}"#,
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
                    session.launch(&mut output, &program)?;
                }
            }
            "threads" => respond(&mut session, true, r#", "body":{"threads":[]}"#)?,
            "disconnect" => {
                respond(&mut session, true, "")?;
                break;
            }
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
}

impl Session {
    fn send(&mut self, output: &mut impl Write, fields: &str) -> io::Result<()> {
        self.seq += 1;
        write_message(output, &format!(r#"{{"seq":{},{fields}}}"#, self.seq))
    }

    fn launch(&mut self, output: &mut impl Write, program: &str) -> io::Result<()> {
        // The child owns its stdio; script output never goes onto the protocol stream directly.
        let result = env::current_exe().and_then(|bin| {
            Command::new(bin)
                .args(["run", program])
                .stdin(Stdio::null())
                .output()
        });
        let exit_code = match result {
            Ok(result) => {
                self.output(output, "stdout", &String::from_utf8_lossy(&result.stdout))?;
                self.output(output, "stderr", &String::from_utf8_lossy(&result.stderr))?;
                result.status.code().unwrap_or(1)
            }
            Err(err) => {
                self.output(output, "stderr", &format!("Failed to launch Nox: {err}\n"))?;
                1
            }
        };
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
