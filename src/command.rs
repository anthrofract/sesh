use crate::error::UserError;
use anyhow::{Context, Result, bail};
use std::{
    fmt::Write,
    io::{self, Read},
    process::{Command, Output, Stdio},
    sync::mpsc::{self, RecvTimeoutError, Sender},
    thread,
    time::{Duration, Instant},
};

enum Progress {
    Started(String),
    Output(String),
    Finished(bool),
}

pub struct Entry {
    pub command: String,
    pub output: String,
    pub success: Option<bool>,
}

/// Mutations use the action's runner. Read-only calls always go through `query` or `output`.
#[derive(Default)]
pub struct Runner(Option<Sender<Progress>>);

impl Runner {
    pub fn is_reporting(&self) -> bool {
        self.0.is_some()
    }

    /// Run an action on a worker, redrawing at each command start and on each tick
    pub fn with_progress<T: Send>(
        action: impl FnOnce(&Runner) -> Result<T> + Send,
        tick: Duration,
        mut draw: impl FnMut(&[Entry]) -> Result<()>,
    ) -> (Vec<Entry>, Result<T>) {
        let mut entries = Vec::new();
        let result = thread::scope(|scope| {
            let (tx, rx) = mpsc::channel();
            let worker = scope.spawn(move || action(&Runner(Some(tx))));
            let mut next_draw = Instant::now() + tick;
            loop {
                match rx.recv_timeout(next_draw.saturating_duration_since(Instant::now())) {
                    Ok(Progress::Started(command)) => {
                        entries.push(Entry {
                            command,
                            output: String::new(),
                            success: None,
                        });
                    }
                    Ok(Progress::Output(chunk)) => {
                        entries
                            .last_mut()
                            .expect("command started")
                            .output
                            .push_str(&chunk);
                        if Instant::now() < next_draw {
                            continue;
                        }
                    }
                    Ok(Progress::Finished(success)) => {
                        entries.last_mut().expect("command started").success = Some(success);
                        continue;
                    }
                    Err(RecvTimeoutError::Timeout) => (),
                    Err(RecvTimeoutError::Disconnected) => break,
                }
                if !entries.is_empty() {
                    draw(&entries)?;
                }
                next_draw = Instant::now() + tick;
            }
            worker.join().expect("action worker panicked")
        });
        (entries, result)
    }

    pub fn run(&self, command: &mut Command) -> Result<String> {
        let Some(tx) = &self.0 else {
            return query(command);
        };

        let _ = tx.send(Progress::Started(header(command)));
        let result = stream(command, tx)
            .with_context(|| format!("failed to run {}", program(command)))
            .and_then(|output| {
                if !output.status.success() && output.stderr.trim_ascii().is_empty() {
                    let _ = tx.send(Progress::Output(format!("{}\n", output.status)));
                }
                checked_stdout(command, output)
            });
        // A nonzero exit already produced stderr or an exit status. Setup, I/O and
        // decoding failures have no such diagnostic in the transcript.
        if let Err(error) = &result
            && !error.is::<UserError>()
        {
            let _ = tx.send(Progress::Output(format!("{error:#}\n")));
        }
        let _ = tx.send(Progress::Finished(result.is_ok()));
        result
    }
}

pub fn query(command: &mut Command) -> Result<String> {
    let output = output(command)?;
    checked_stdout(command, output)
}

pub(crate) fn checked_stdout(command: &Command, output: Output) -> Result<String> {
    if !output.status.success() {
        bail!(UserError(format!(
            "{}: {}",
            program(command),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    String::from_utf8(output.stdout)
        .with_context(|| format!("{} printed invalid UTF-8", program(command)))
}

/// Silently runs `command` whatever its exit status.
pub fn output(command: &mut Command) -> Result<Output> {
    command
        .output()
        .with_context(|| format!("failed to run {}", program(command)))
}

fn stream(command: &mut Command, tx: &Sender<Progress>) -> io::Result<Output> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let (stdout, stderr) = thread::scope(|scope| {
        let stderr = scope.spawn(|| read_pipe(stderr, tx));
        let stdout = read_pipe(stdout, tx);
        (stdout, stderr.join().expect("stderr reader panicked"))
    });
    Ok(Output {
        status: child.wait()?,
        stdout: stdout?,
        stderr: stderr?,
    })
}

fn read_pipe(mut pipe: impl Read, tx: &Sender<Progress>) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut sent = 0;
    let mut buf = [0; 8192];
    loop {
        let n = match pipe.read(&mut buf) {
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        bytes.extend_from_slice(&buf[..n]);

        // Keep the original bytes for callers, but send only new text. A partial
        // character at the end of a read belongs to the next update.
        let mut text = String::with_capacity(bytes.len() - sent);
        for chunk in bytes[sent..].utf8_chunks() {
            text.push_str(chunk.valid());
            sent += chunk.valid().len();
            let invalid = chunk.invalid();
            if invalid.is_empty() {
                continue;
            }
            if n != 0
                && sent + invalid.len() == bytes.len()
                && str::from_utf8(invalid).is_err_and(|e| e.error_len().is_none())
            {
                break;
            }
            text.push(char::REPLACEMENT_CHARACTER);
            sent += invalid.len();
        }
        if !text.is_empty() {
            let _ = tx.send(Progress::Output(text));
        }
        if n == 0 {
            return Ok(bytes);
        }
    }
}

fn header(command: &Command) -> String {
    let mut line = String::new();
    let hide_color =
        command.get_program() == "jj" && command.get_args().take(2).eq(["--color", "always"]);
    let args = command.get_args().skip(if hide_color { 2 } else { 0 });
    for value in std::iter::once(command.get_program()).chain(args) {
        if !line.is_empty() {
            line.push(' ');
        }
        let raw = value.to_string_lossy();
        let arg = crate::multiplexer::display_arg(&raw);
        if !arg.is_empty()
            && arg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_./:@=+,%".contains(&b))
        {
            line.push_str(&arg);
        } else if !arg.contains('\'') && !arg.chars().any(char::is_control) {
            write!(line, "'{arg}'").unwrap();
        } else {
            write!(line, "{arg:?}").unwrap();
        }
    }
    line
}

fn program(command: &Command) -> String {
    command.get_program().to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn streams_partial_lines_and_keeps_split_characters_intact() {
        let (tx, rx) = mpsc::channel();
        let input = b"one \xe2"
            .as_slice()
            .chain(b"\x82\xac two\xff\xe2".as_slice());
        let bytes = read_pipe(input, &tx).unwrap();
        assert_eq!(bytes, b"one \xe2\x82\xac two\xff\xe2");
        let updates: Vec<_> = rx
            .try_iter()
            .map(|event| match event {
                Progress::Output(text) => text,
                _ => panic!("unexpected event"),
            })
            .collect();
        assert_eq!(updates, ["one ", "€ two�", "�"]);
    }

    #[test]
    fn header_hides_only_the_leading_jj_color_option() {
        let mut command = Command::new("jj");
        command.args([
            "--color", "always", "git", "clone", "--", "--color", "always",
        ]);
        assert_eq!(header(&command), "jj git clone -- --color always");
    }

    #[test]
    fn header_preserves_argument_boundaries_and_escapes_controls() {
        let command = &mut Command::new("jj");
        command.args(["-R", "two words", "", "line\n\x1b[1m"]);
        assert_eq!(header(command), r#"jj -R 'two words' '' "line\n\u{1b}[1m""#);
    }
}
