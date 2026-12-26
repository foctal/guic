// Copyright 2019-2023 Tauri Programme within The Commons Conservancy
// Copyright 2023-2023 CrabNebula Ltd.
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use std::{
    borrow::Cow,
    io::{BufRead, BufReader},
    process::{Command, Output, Stdio},
    thread,
};

pub trait CommandExt {
    fn output_ok(&mut self) -> std::io::Result<Output>;
    fn output_ok_info(&mut self) -> std::io::Result<Output>;
    fn output_ok_inner(&mut self, level: tracing::Level) -> std::io::Result<Output>;
}

impl CommandExt for Command {
    fn output_ok(&mut self) -> std::io::Result<Output> {
        self.output_ok_inner(tracing::Level::DEBUG)
    }

    fn output_ok_info(&mut self) -> std::io::Result<Output> {
        self.output_ok_inner(tracing::Level::INFO)
    }

    fn output_ok_inner(&mut self, level: tracing::Level) -> std::io::Result<Output> {
        // Arguments and environment overrides may contain signing credentials.
        tracing::debug!(program = ?self.get_program(), "Running command");
        self.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = self.spawn()?;
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");
        let output = thread::scope(|scope| -> std::io::Result<Output> {
            let reader = scope.spawn(move || capture(stdout, level, "stdout"));
            let stderr = capture(stderr, level, "stderr");
            let status = child.wait();
            let stdout = reader
                .join()
                .map_err(|_| std::io::Error::other("stdout reader panicked"))?;
            Ok(Output {
                status: status?,
                stdout: stdout?,
                stderr: stderr?,
            })
        })?;

        if output.status.success() {
            Ok(output)
        } else {
            Err(std::io::Error::other(format!(
                "{} failed ({})\nstdout: {}\nstderr: {}",
                self.get_program().to_string_lossy(),
                output.status,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            )))
        }
    }
}

fn capture(
    stream: impl std::io::Read,
    level: tracing::Level,
    label: &str,
) -> std::io::Result<Vec<u8>> {
    let mut reader = BufReader::new(stream);
    let mut output = Vec::new();
    loop {
        let start = output.len();
        if reader.read_until(b'\n', &mut output)? == 0 {
            return Ok(output);
        }
        let line = &output[start..];
        log(
            level,
            label,
            String::from_utf8_lossy(line.strip_suffix(b"\n").unwrap_or(line)),
        );
    }
}

#[inline]
fn log(level: tracing::Level, shell: &str, msg: Cow<'_, str>) {
    match level {
        tracing::Level::INFO => tracing::info!(shell = shell, "{msg}"),
        _ => tracing::debug!(shell = shell, "{msg}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_both_streams_and_omits_arguments_from_errors() {
        let mut command = if cfg!(windows) {
            let mut cmd = Command::new("cmd");
            cmd.args(["/D", "/C", "echo first & echo last 1>&2"]);
            cmd
        } else {
            let mut cmd = Command::new("sh");
            cmd.args(["-c", "printf first; printf last >&2"]);
            cmd
        };
        let output = command.output_ok().expect("command");
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "first");
        assert_eq!(String::from_utf8_lossy(&output.stderr).trim(), "last");
        let mut failed = if cfg!(windows) {
            let mut cmd = Command::new("cmd");
            cmd.args(["/D", "/C", "exit 1"]);
            cmd
        } else {
            let mut cmd = Command::new("sh");
            cmd.args(["-c", "exit 1"]);
            cmd
        };
        let error = failed
            .env("TEST_SECRET", "fixture-password")
            .output_ok()
            .expect_err("failure");
        assert!(!error.to_string().contains("fixture-password"));
    }
}
