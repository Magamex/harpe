//! Saved commands: hand-editable `commands.json`, validated and rendered on the
//! server. The CLI is the only writer; the web page only reads the list and
//! sends an id with variables through the same PTY input path as a keystroke,
//! so there is no shell string built on the client.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

pub const SCHEMA: &str = "harpe-commands/v1";
pub const FILE_NAME: &str = "commands.json";
pub const MAX_COMMANDS: usize = 50;
pub const MAX_ID: usize = 32;
pub const MAX_NAME: usize = 40;
pub const MAX_COMMAND: usize = 500;
pub const MAX_DESCRIPTION: usize = 120;
pub const MAX_VARIABLES: usize = 8;
pub const MAX_VARIABLE_NAME: usize = 16;
pub const MAX_RENDER_CHARS: usize = 4 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Doc {
    pub schema: String,
    pub commands: Vec<CommandDef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandDef {
    pub id: String,
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub variables: Vec<Variable>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Variable {
    pub name: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub default: String,
}

impl Doc {
    pub fn empty() -> Self {
        Self {
            schema: SCHEMA.to_owned(),
            commands: Vec::new(),
        }
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.chars().count() <= MAX_ID
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn valid_variable(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= MAX_VARIABLE_NAME
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn has_control(text: &str) -> bool {
    text.chars().any(char::is_control)
}

/// Placeholders in `command`: every `{` must open a declared `{name}`, and every
/// declared variable must be used. Literal braces are not invented.
fn check_placeholders(command: &CommandDef) -> Result<()> {
    let declared: Vec<&str> = command.variables.iter().map(|v| v.name.as_str()).collect();
    let mut used = Vec::new();
    let mut rest = command.command.as_str();
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            bail!("un `{{` sin cerrar en el comando");
        };
        let name = &after[..close];
        if !valid_variable(name) || !declared.contains(&name) {
            bail!("placeholder no declarado: {{{name}}}");
        }
        used.push(name.to_owned());
        rest = &after[close + 1..];
    }
    for variable in &command.variables {
        if !used.contains(&variable.name) {
            bail!("la variable {} no se usa en el comando", variable.name);
        }
    }
    Ok(())
}

impl CommandDef {
    fn validate(&self) -> Result<()> {
        if !valid_id(&self.id) {
            bail!("id inválido: usa [a-z0-9-]{{1..={MAX_ID}}}");
        }
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > MAX_NAME {
            bail!("el nombre debe tener 1..={MAX_NAME} caracteres");
        }
        if self.command.trim().is_empty() || self.command.chars().count() > MAX_COMMAND {
            bail!("el comando debe tener 1..={MAX_COMMAND} caracteres");
        }
        if has_control(&self.command) {
            bail!("el comando no puede tener caracteres de control");
        }
        if self.description.chars().count() > MAX_DESCRIPTION {
            bail!("la descripción supera {MAX_DESCRIPTION} caracteres");
        }
        if self.variables.len() > MAX_VARIABLES {
            bail!("más de {MAX_VARIABLES} variables");
        }
        let mut names = Vec::new();
        for variable in &self.variables {
            if !valid_variable(&variable.name) {
                bail!("variable inválida: {}", variable.name);
            }
            if names.contains(&variable.name) {
                bail!("variable duplicada: {}", variable.name);
            }
            if has_control(&variable.default) {
                bail!("el default de {} tiene control", variable.name);
            }
            names.push(variable.name.clone());
        }
        for text in [&self.id, &self.name, &self.command, &self.description] {
            if harpe_memory::contains_secret_anywhere(text) {
                bail!("el comando parece contener un secreto");
            }
        }
        for variable in &self.variables {
            if harpe_memory::contains_secret_anywhere(&variable.name)
                || harpe_memory::contains_secret_anywhere(&variable.default)
            {
                bail!("el comando parece contener un secreto");
            }
        }
        check_placeholders(self)
    }
}

/// Validate a whole document. The list is bounded and ids are unique.
pub fn validate(doc: &Doc) -> Result<()> {
    if doc.schema != SCHEMA {
        bail!("schema inválido: esperaba {SCHEMA}");
    }
    if doc.commands.len() > MAX_COMMANDS {
        bail!("más de {MAX_COMMANDS} comandos");
    }
    let mut ids = Vec::new();
    for command in &doc.commands {
        command.validate()?;
        if ids.contains(&command.id) {
            bail!("id duplicado: {}", command.id);
        }
        ids.push(command.id.clone());
    }
    Ok(())
}

/// Read the file. Missing is an empty list, never an error; a broken file is a
/// bounded reason the web can show while still serving the page.
pub fn load(dir: &Path) -> Result<Doc> {
    let path = dir.join(FILE_NAME);
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Doc::empty()),
        Err(error) => return Err(error).with_context(|| "no se pudo leer commands.json"),
    };
    Doc::parse_text(&raw).map_err(anyhow::Error::msg)
}

impl Doc {
    /// Parse and validate without touching the filesystem; `/config` uses the
    /// same rules as `load`.
    pub fn parse_text(raw: &str) -> Result<Doc, String> {
        let doc: Doc = serde_json::from_str(raw).map_err(|error| error.to_string())?;
        validate(&doc).map_err(|error| format!("{error:#}"))?;
        Ok(doc)
    }
}

/// Substitute `{name}` with the value or default. Required values must be
/// non-empty; control characters are rejected; the result is bounded.
pub fn render(command: &CommandDef, vars: &HashMap<String, String>) -> Result<String> {
    command.validate()?;
    let mut out = String::new();
    let mut rest = command.command.as_str();
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            bail!("un `{{` sin cerrar en el comando");
        };
        out.push_str(&rest[..open]);
        let name = &after[..close];
        let variable = command
            .variables
            .iter()
            .find(|variable| variable.name == name)
            .with_context(|| format!("placeholder no declarado: {{{name}}}"))?;
        let value = vars
            .get(name)
            .cloned()
            .unwrap_or_else(|| variable.default.clone());
        if variable.required && value.trim().is_empty() {
            bail!("falta la variable {name}");
        }
        if has_control(&value) {
            bail!("el valor de {name} tiene caracteres de control");
        }
        out.push_str(&value);
        rest = &after[close + 1..];
    }
    if rest.contains('{') {
        bail!("un `{{` sin cerrar en el comando");
    }
    out.push_str(rest);
    if out.chars().count() > MAX_RENDER_CHARS {
        bail!("el comando renderizado supera {MAX_RENDER_CHARS} caracteres");
    }
    Ok(out)
}

/// Relative path of the file inside `repo`, for CLI output.
pub fn relative_path(repo: &Path, dir: &Path) -> PathBuf {
    dir.join(FILE_NAME)
        .strip_prefix(repo)
        .map(Path::to_path_buf)
        .unwrap_or_else(|_| dir.join(FILE_NAME))
}

/// Write the document through the guard, with a single backup and atomic
/// publish. The only callers are the CLI subcommands.
pub fn write(repo: &Path, dir: &Path, doc: &Doc) -> Result<PathBuf> {
    validate(doc)?;
    let target = dir.join(FILE_NAME);
    harpe_guard::require_safe(repo, &target, false)?;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let _ = harpe_guard::backup(&target)?;
    let temporary = dir.join(format!(".{FILE_NAME}.harpe-tmp"));
    let body = format!("{}\n", serde_json::to_string_pretty(doc)?);
    fs::write(&temporary, body).with_context(|| format!("write {}", temporary.display()))?;
    if let Err(error) = fs::rename(&temporary, &target) {
        let _ = fs::remove_file(&temporary);
        return Err(error).with_context(|| format!("publish {}", target.display()));
    }
    Ok(relative_path(repo, dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(id: &str, text: &str) -> CommandDef {
        CommandDef {
            id: id.to_owned(),
            name: "Correr tests".to_owned(),
            command: text.to_owned(),
            description: "suite".to_owned(),
            variables: vec![Variable {
                name: "filtro".to_owned(),
                required: false,
                default: String::new(),
            }],
        }
    }

    #[test]
    fn validate_rejects_bad_ids_limits_and_unused_variables() {
        assert!(command("tests", "cargo test {filtro}").validate().is_ok());
        assert!(command("Tests", "x {filtro}").validate().is_err());
        assert!(command("tests", "x").validate().is_err(), "unused variable");
        assert!(command("tests", "x {otro}").validate().is_err());
        assert!(command("tests", "{{filtro}").validate().is_err());
        let mut long = command("tests", "x {filtro}");
        long.name = "x".repeat(41);
        assert!(long.validate().is_err());
    }

    #[test]
    fn render_uses_defaults_and_requires_required_values() {
        let mut cmd = command("tests", "cargo test {filtro}");
        cmd.variables[0].required = true;
        assert!(render(&cmd, &HashMap::new()).is_err());
        let vars = HashMap::from([("filtro".to_owned(), "web".to_owned())]);
        assert_eq!(render(&cmd, &vars).unwrap(), "cargo test web");
        cmd.variables[0].required = false;
        cmd.variables[0].default = "all".to_owned();
        assert_eq!(render(&cmd, &HashMap::new()).unwrap(), "cargo test all");
        let bad = HashMap::from([("filtro".to_owned(), "a\nb".to_owned())]);
        assert!(render(&cmd, &bad).is_err());
    }
}
