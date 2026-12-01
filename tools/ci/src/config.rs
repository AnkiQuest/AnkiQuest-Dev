//! `.github/ankiquest-ci.yml`: what the commands need to know about the
//! repository they run in. An unknown key fails, so a typo can't turn a
//! check off.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Map, Value};
use yaml_rust2::{Yaml, YamlLoader};

use crate::files;

const FILE: &str = ".github/ankiquest-ci.yml";

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Config {
    /// Server folders and where their JSON files go.
    pub server_data: Vec<Pair>,
    /// Pinned art assets the tests read, fetched with the server's data.
    pub test_art: Option<Art>,
    /// Workflows whose concurrency is upstream's, not ours.
    pub other_concurrency: Vec<String>,
    pub checks: Vec<Check>,
    pub scripts: Vec<Script>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pair {
    pub from: String,
    pub to: String,
    /// The repository's own files in `to`, which the copy never touches.
    #[serde(default)]
    pub keep: Vec<String>,
    /// Fixture names supplied elsewhere. Existing copies in `to` are removed.
    #[serde(default)]
    pub skip: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Art {
    pub to: String,
    pub assets: Vec<String>,
}

/// What the text of some files must and must not hold.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub name: String,
    pub files: Vec<String>,
    /// Look only at the workflow step with this name.
    pub step: Option<String>,
    /// Look only at this expression's first group.
    pub section: Option<String>,
    /// Text that must be there.
    #[serde(default)]
    pub contains: Vec<String>,
    /// Expressions that must match.
    #[serde(default)]
    pub matches: Vec<String>,
    /// Expressions that must not match.
    #[serde(default)]
    pub absent: Vec<String>,
    /// Texts that must be there in this order.
    #[serde(default)]
    pub order: Vec<String>,
    /// Text that must be there for each match in other files.
    pub each: Option<Each>,
    /// Text no tracked file but `files` may hold; alone in its check.
    pub nowhere_else: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Each {
    pub files: Vec<String>,
    /// Look only at this expression's first group.
    pub section: String,
    /// Its first group is put into `text` for `{}`.
    pub pattern: String,
    pub text: String,
}

/// Shell code of the repository, run in a temporary folder with stand-ins
/// for the commands that would reach the network.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Script {
    pub name: String,
    /// Where the code is; several run one after another.
    pub run: Vec<Code>,
    /// Stand-ins by command name; each is a shell script.
    #[serde(default)]
    pub commands: BTreeMap<String, String>,
    /// Shell code that prepares the folder.
    #[serde(default)]
    pub setup: String,
    pub cases: Vec<Case>,
}

/// Shell code: `text`, or part of a file.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, untagged)]
pub enum Code {
    Text {
        text: String,
    },
    File {
        file: PathBuf,
        /// The workflow step whose `run` is the code.
        step: Option<String>,
        /// The expression whose first group is the code. Without a step or
        /// a section the code is the whole file.
        section: Option<String>,
    },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub name: String,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    pub result: Outcome,
    /// What the files it leaves must hold.
    #[serde(default)]
    pub checks: Vec<Check>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Succeeds,
    Fails,
}

/// The repository's configuration; empty without the file.
pub fn read() -> Result<Config, String> {
    let path = Path::new(FILE);
    if !path.exists() {
        return Ok(Config::default());
    }
    parse(&files::text(path)?).map_err(|e| format!("{FILE}: {e}"))
}

pub fn parse(text: &str) -> Result<Config, String> {
    serde_json::from_value(yaml(text)?).map_err(|e| e.to_string())
}

/// The one YAML document in `text`.
pub fn yaml(text: &str) -> Result<Value, String> {
    let documents = YamlLoader::load_from_str(text).map_err(|e| e.to_string())?;
    match documents.as_slice() {
        [document] => value(document),
        _ => Err("expected one YAML document".to_owned()),
    }
}

fn value(yaml: &Yaml) -> Result<Value, String> {
    Ok(match yaml {
        Yaml::Null => Value::Null,
        Yaml::Boolean(flag) => (*flag).into(),
        Yaml::Integer(number) => (*number).into(),
        Yaml::Real(text) | Yaml::String(text) => text.as_str().into(),
        Yaml::Array(items) => Value::Array(items.iter().map(value).collect::<Result<_, _>>()?),
        Yaml::Hash(entries) => {
            let mut map = Map::new();
            for (key, entry) in entries {
                let key = key.as_str().ok_or("a key is not text")?;
                map.insert(key.to_owned(), value(entry)?);
            }
            Value::Object(map)
        }
        Yaml::Alias(_) | Yaml::BadValue => return Err("unsupported YAML value".to_owned()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_misspelt_key_fails() {
        let good = "checks: [{name: n, files: [f], absent: [x]}]";
        assert_eq!(parse(good).unwrap().checks.len(), 1);
        assert!(parse(&good.replace("absent", "abscent")).is_err());
        assert!(parse("check: []").is_err());
    }
}
