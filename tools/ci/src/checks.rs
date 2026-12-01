//! A repository's own checks on its files (`checks` in the configuration).

use std::path::Path;
use std::process::Command;

use regex::Regex;

use crate::config::{Check, Each};
use crate::files;

/// Runs every check and lists all that fail.
pub fn run(root: &Path, checks: &[Check]) -> Result<(), String> {
    let mut problems = Vec::new();
    for check in checks {
        let found = all(root, check).unwrap_or_else(|error| vec![error]);
        let found = found.into_iter();
        problems.extend(found.map(|error| format!("{}: {error}", check.name)));
    }
    match problems.is_empty() {
        true => Ok(()),
        false => Err(problems.join("\n")),
    }
}

/// The problems in each of the check's files.
fn all(root: &Path, check: &Check) -> Result<Vec<String>, String> {
    if let Some(text) = &check.nowhere_else {
        return elsewhere(root, text, &check.files);
    }
    let mut problems = Vec::new();
    for file in &check.files {
        let text = files::text(&root.join(file))?;
        let found = one(root, &text, check).unwrap_or_else(|error| vec![error]);
        problems.extend(found.into_iter().map(|error| format!("{file}: {error}")));
    }
    Ok(problems)
}

/// What `text` lacks or must not hold.
fn one(root: &Path, text: &str, check: &Check) -> Result<Vec<String>, String> {
    let mut text = text;
    if let Some(name) = &check.step {
        text = step(text, name)?;
    }
    if let Some(section) = &check.section {
        text = group(text, section)?;
    }

    let mut found = Vec::new();
    let mut wanted = check.contains.clone();
    if let Some(each) = &check.each {
        wanted.extend(expected(root, each)?);
    }
    for part in wanted.iter().filter(|part| !text.contains(part.as_str())) {
        found.push(format!("lacks {part:?}"));
    }
    for pattern in &check.matches {
        if !regex(pattern)?.is_match(text) {
            found.push(format!("does not match {pattern}"));
        }
    }
    for pattern in &check.absent {
        if let Some(bad) = regex(pattern)?.find(text) {
            found.push(format!("must not have {:?}", bad.as_str()));
        }
    }
    let mut rest = text;
    for part in &check.order {
        match rest.split_once(part.as_str()) {
            Some((_, after)) => rest = after,
            None => found.push(format!("lacks {part:?} in its place")),
        }
    }
    Ok(found)
}

/// The texts `each` asks for; none would make the check pass on nothing.
fn expected(root: &Path, each: &Each) -> Result<Vec<String>, String> {
    let pattern = regex(&each.pattern)?;
    let mut all = Vec::new();
    for file in &each.files {
        let text = files::text(&root.join(file))?;
        let section = group(&text, &each.section).map_err(|e| format!("{file}: {e}"))?;
        let matches = pattern
            .captures_iter(section)
            .filter_map(|found| found.get(1));
        let before = all.len();
        all.extend(matches.map(|found| each.text.replace("{}", found.as_str())));
        if all.len() == before {
            return Err(format!("{file}: nothing matches {}", each.pattern));
        }
    }
    Ok(all)
}

/// The tracked files, apart from `allowed`, that hold `text`.
fn elsewhere(root: &Path, text: &str, allowed: &[String]) -> Result<Vec<String>, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["grep", "-z", "-l", "-a", "-F", "-e", text])
        .output()
        .map_err(|e| format!("git: {e}"))?;

    // git grep answers 1 when nothing matches.
    if output.status.code().is_none_or(|code| code > 1) {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    let found = String::from_utf8_lossy(&output.stdout);
    let found = found.split_terminator('\0');
    let other = found.filter(|file| !allowed.iter().any(|a| a == file));
    Ok(other
        .map(|file| format!("{file}: must not have {text:?}"))
        .collect())
}

/// The text of the workflow step called `name`.
pub fn step<'a>(text: &'a str, name: &str) -> Result<&'a str, String> {
    let start = format!("      - name: {name}\n");
    let mut parts = text.split(start.as_str());
    let (_, Some(body), None) = (parts.next(), parts.next(), parts.next()) else {
        return Err(format!("expected one step {name:?}"));
    };
    // It ends where the next step or job, or a comment on one, begins.
    let end = regex(r"(?m)^ {0,6}[^\s]")?.find(body);
    Ok(&body[..end.map_or(body.len(), |next| next.start())])
}

/// The first group of `pattern` in `text`.
pub fn group<'a>(text: &'a str, pattern: &str) -> Result<&'a str, String> {
    let captures = regex(pattern)?.captures(text);
    let found = captures.and_then(|captures| captures.get(1));
    Ok(found
        .ok_or_else(|| format!("no section {pattern}"))?
        .as_str())
}

fn regex(pattern: &str) -> Result<Regex, String> {
    Regex::new(pattern).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config;

    const WORKFLOW: &str = "\
jobs:
  a:
    steps:
      - name: Sign
        run: |
          sign --key release

          verify
      # Publishing comes last.
      - name: Publish
        run: publish
  b:
    steps: []
";

    const RECIPE: &[u8] = b"props:\n  - a=1\n  - sign\nrest:\n";

    fn result(check: &str) -> Result<(), String> {
        let root = tempfile::tempdir().unwrap();
        files::write(root.path(), "ci.yml", WORKFLOW.as_bytes()).unwrap();
        files::write(root.path(), "recipe.yml", RECIPE).unwrap();
        let config = config::parse(&format!("checks: [{{name: n, files: [ci.yml], {check}}}]"));
        run(root.path(), &config.unwrap().checks)
    }

    #[test]
    fn each_kind_of_check_passes_and_fails() {
        for (good, bad) in [
            ("contains: [release]", "contains: [test key]"),
            ("matches: ['key \\w+']", "matches: ['key \\d']"),
            ("absent: ['--lineage']", "absent: ['--key']"),
            ("order: [Sign, Publish]", "order: [Publish, Sign]"),
            (
                "step: Sign, contains: [verify]",
                "step: Sign, contains: [publish]",
            ),
            ("step: Sign, absent: [last]", "step: Package"),
            (
                "step: Publish, absent: ['b:']",
                "step: Publish, absent: [run]",
            ),
            ("section: 'run: (p.*)'", "section: '(nothing)'"),
        ] {
            assert_eq!(result(good), Ok(()), "{good}");
            assert!(result(bad).unwrap_err().starts_with("n: ci.yml: "), "{bad}");
        }
    }

    #[test]
    fn each_asks_for_every_match_and_for_one_at_least() {
        let each = |section: &str, pattern: &str| {
            let each = format!("section: '{section}', pattern: '{pattern}', text: '{{}}'");
            result(&format!("each: {{files: [recipe.yml], {each}}}"))
        };
        let props = "props:\\n((?:  - .*\\n)+)";
        assert_eq!(each(props, "- (s.*)"), Ok(()));
        assert!(each(props, "- (.*)").unwrap_err().contains("a=1"));
        assert!(
            each(props, "- (x.*)")
                .unwrap_err()
                .contains("nothing matches")
        );
        assert!(
            each("other:(.*)", "(.*)")
                .unwrap_err()
                .contains("no section")
        );
    }

    #[test]
    fn a_text_may_be_nowhere_else() {
        let root = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let status = Command::new("git")
                .arg("-C")
                .arg(root.path())
                .args(args)
                .status();
            assert!(status.unwrap().success());
        };
        git(&["init", "-q"]);
        for file in ["guard.kt", "gradle/a.toml"] {
            files::write(root.path(), file, b"io.upstream").unwrap();
        }
        let check = |allowed: &str| {
            let check = format!("{{name: n, files: [{allowed}], nowhere_else: io.upstream}}");
            let config = config::parse(&format!("checks: [{check}]")).unwrap();
            run(root.path(), &config.checks)
        };
        // An untracked file is not the repository's.
        assert_eq!(check("guard.kt"), Ok(()));
        git(&["add", "-A"]);
        assert!(check("guard.kt").unwrap_err().contains("gradle/a.toml"));
        assert_eq!(check("guard.kt, gradle/a.toml"), Ok(()));
        // The text is no expression, where "." would match anything.
        files::write(root.path(), "gradle/a.toml", b"io-upstream").unwrap();
        assert_eq!(check("guard.kt"), Ok(()));
    }
}
