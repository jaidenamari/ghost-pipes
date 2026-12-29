use std::io::Write;
use std::process::ExitCode;

use clap::Parser;
use gp::{Cli, Command, DoctorReport, GateReport, LinkReport};
use serde::Serialize;

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(err) => {
            // Clap's own usage exit code is 2, which here means "policy failed"; --help stays 0.
            let _ = err.print();
            return ExitCode::from(u8::from(err.use_stderr()));
        }
    };
    let result = match &cli.command {
        Command::Gate(args) => {
            gp::run_gate(args).and_then(|r| show(r.ok, &r, args.json, gate_text))
        }
        Command::Link(args) => {
            gp::run_link(args).and_then(|r| show(r.ok, &r, args.json, link_text))
        }
        Command::Doctor(args) => {
            gp::run_doctor(args).and_then(|r| show(r.ok, &r, args.json, doctor_text))
        }
    };
    result.unwrap_or_else(|err| {
        eprintln!("error: {err}");
        ExitCode::from(1)
    })
}

fn show<R: Serialize>(
    ok: bool,
    report: &R,
    json: bool,
    text: fn(&R) -> Vec<String>,
) -> Result<ExitCode, String> {
    let body = if json {
        serde_json::to_string_pretty(report).map_err(|err| err.to_string())?
    } else {
        text(report).join("\n")
    };
    writeln!(std::io::stdout(), "{body}").map_err(|err| format!("stdout: {err}"))?;
    Ok(ExitCode::from(if ok { 0 } else { 2 }))
}

fn verdict(ok: bool) -> &'static str {
    if ok { "ok" } else { "FAIL" }
}

fn gate_text(r: &GateReport) -> Vec<String> {
    let (verdict, files, deslop) = (verdict(r.ok), r.changed_files, &r.deslop_status);
    let (added, deleted) = (r.added_lines, r.deleted_lines);
    let head = format!("{verdict} gate: {files} files +{added} -{deleted}, deslop {deslop}");
    let violations = r.violations.iter().map(|v| {
        let path = v.path.as_deref().unwrap_or("-");
        format!("  {:?} {path}: {}", v.kind, v.message)
    });
    std::iter::once(head).chain(violations).collect()
}

fn link_text(r: &LinkReport) -> Vec<String> {
    let head = format!(
        "{} link: {} links to {}",
        verdict(r.ok),
        r.linked,
        r.skills_dir
    );
    std::iter::once(head)
        .chain(r.errors.iter().map(|err| format!("  {err}")))
        .collect()
}

fn doctor_text(r: &DoctorReport) -> Vec<String> {
    let line = |c: &gp::DoctorCheck| format!("{:4} {}: {}", verdict(c.ok), c.name, c.detail);
    r.checks.iter().map(line).collect()
}
