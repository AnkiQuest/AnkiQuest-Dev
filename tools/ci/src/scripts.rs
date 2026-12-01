//! Runs a repository's shell code (`scripts` in the configuration) with
//! stand-ins for the commands that would reach the network or publish.

use std::env;
use std::fs;
use std::path::Path;
use std::process::Command;

use crate::checks;
use crate::config::{Case, Code, Outcome, Script};
use crate::files;

/// The folder of the stand-ins, in each case's own folder.
const COMMANDS: &str = ".commands";

/// Where a step's outputs go, and what the code printed.
const OUTPUT: &str = "github-output";
const LOG: &str = "log";

/// A step's shell code, and how each of its lines is indented.
const RUN: &str = r"(?m)^ {8}run: \|
((?: {10}.*
|
)+)";
const INDENT: &str = "          ";

/// Between two pieces of code: the first must have succeeded. `set -e`
/// alone lets a failed `a && b` pass.
const NEXT: &str = "\n[ $? -eq 0 ] || exit 1\n";

/// Runs every case and lists all that fail.
pub fn run(root: &Path, scripts: &[Script]) -> Result<(), String> {
    let mut problems = Vec::new();
    for script in scripts {
        let code: Result<Vec<_>, _> = script.run.iter().map(|code| read(root, code)).collect();
        let code = code
            .map_err(|e| format!("{}: {e}", script.name))?
            .join(NEXT);
        for case in &script.cases {
            if let Err(error) = one(script, &code, case) {
                problems.push(format!("{}: {}: {error}", script.name, case.name));
            }
        }
    }
    match problems.is_empty() {
        true => Ok(()),
        false => Err(problems.join("\n")),
    }
}

/// The shell code at `code`.
fn read(root: &Path, code: &Code) -> Result<String, String> {
    let (file, step, section) = match code {
        Code::Text { text } => return Ok(text.clone()),
        Code::File {
            file,
            step,
            section,
        } => (file, step, section),
    };
    let text = files::text(&root.join(file))?;
    let mut found = text.as_str();
    if let Some(step) = step {
        let step = checks::step(found, step)?;
        found = checks::group(step, RUN)?;
    }
    if let Some(section) = section {
        found = checks::group(found, section)?;
    }
    let lines = found
        .lines()
        .map(|line| line.strip_prefix(INDENT).unwrap_or(line));
    Ok(lines.collect::<Vec<_>>().join(
        "
",
    ))
}

fn one(script: &Script, code: &str, case: &Case) -> Result<(), String> {
    let folder = tempfile::tempdir().map_err(|e| e.to_string())?;
    let folder = folder.path();
    for (name, body) in &script.commands {
        let path = format!("{COMMANDS}/{name}");
        let body = format!("#!/bin/sh\n{body}");
        files::write(folder, &path, body.as_bytes())?;
        executable(&folder.join(path))?;
    }
    files::write(folder, OUTPUT, b"")?;
    if bash(folder, &script.setup, case)? != Outcome::Succeeds {
        return Err(format!("setup failed:\n{}", log(folder)));
    }

    // A missing command is a broken test, not the failure a case asks for.
    let result = bash(folder, code, case)?;
    let log = log(folder);
    let missing = [": not found", "command not found"];
    if result != case.result || missing.iter().any(|text| log.contains(text)) {
        return Err(format!("{result:?}:\n{log}"));
    }
    checks::run(folder, &case.checks)
}

/// Runs `code` the way GitHub runs a step.
fn bash(folder: &Path, code: &str, case: &Case) -> Result<Outcome, String> {
    let mut path = vec![folder.join(COMMANDS)];
    path.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
    let log = fs::File::create(folder.join(LOG)).map_err(|e| e.to_string())?;
    let errors = log.try_clone().map_err(|e| e.to_string())?;
    let status = Command::new("bash")
        .args(["--noprofile", "--norc", "-euo", "pipefail", "-c", code])
        .current_dir(folder)
        .envs(&case.env)
        // No token: nothing here may reach GitHub.
        .env_remove("GH_TOKEN")
        .env("PATH", env::join_paths(path).map_err(|e| e.to_string())?)
        .env("GITHUB_OUTPUT", folder.join(OUTPUT))
        .stdout(log)
        .stderr(errors)
        .status()
        .map_err(|e| format!("bash: {e}"))?;
    Ok(match status.success() {
        true => Outcome::Succeeds,
        false => Outcome::Fails,
    })
}

fn log(folder: &Path) -> String {
    files::text(&folder.join(LOG)).unwrap_or_default()
}

#[cfg(unix)]
fn executable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())
}

#[cfg(not(unix))]
fn executable(_: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::config;

    const WORKFLOW: &str = "\
jobs:
  a:
    steps:
      - name: Publish
        run: |
          gh release create \"$TAG\"

          echo \"done=true\" >> \"$GITHUB_OUTPUT\"
";

    fn result(command: &str, result: &str, checks: &str) -> Result<(), String> {
        let root = tempfile::tempdir().unwrap();
        files::write(root.path(), "ci.yml", WORKFLOW.as_bytes()).unwrap();
        let config = config::parse(&format!(
            "
scripts:
  - name: s
    run: [{{file: ci.yml, step: Publish}}]
    commands: {{gh: '{command}'}}
    setup: mkdir out
    cases: [{{name: c, env: {{TAG: quest-25}}, result: {result}, checks: [{checks}]}}]
"
        ));
        run(root.path(), &config.unwrap().scripts)
    }

    #[test]
    fn a_step_runs_with_stand_ins_and_its_files_are_checked() {
        let record = "echo \"$@\" > out/args";
        let output = "{name: o, files: [github-output], contains: [done=true]}";
        let args = |text| format!("{{name: k, files: [out/args], contains: ['{text}']}}");
        let checks = format!("{}, {output}", args("release create quest-25"));
        assert_eq!(result(record, "succeeds", &checks), Ok(()));
        let error = result(record, "succeeds", &args("quest-26")).unwrap_err();
        assert!(error.starts_with("s: c: k: out/args: lacks"), "{error}");
    }

    #[test]
    fn each_piece_of_code_must_succeed() {
        let result = |first: &str| {
            let run_both = format!("[{{text: '{first}'}}, {{text: 'true'}}]");
            let cases = "[{name: c, result: fails}]";
            let text = format!("scripts: [{{name: s, run: {run_both}, cases: {cases}}}]");
            run(".".as_ref(), &config::parse(&text).unwrap().scripts)
        };
        assert_eq!(result("false && true"), Ok(()));
        assert!(result("true && true").is_err());
    }

    #[test]
    fn a_wrong_result_fails() {
        assert_eq!(result("exit 3", "fails", ""), Ok(()));
        assert!(result("exit 3", "succeeds", "").is_err());
        assert!(result("exit 0", "fails", "").is_err());
        assert!(result("no-such-command", "fails", "").is_err());
    }
}
