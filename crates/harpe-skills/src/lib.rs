//! Hand-editable skill sources and a generated `SKILL.md` for the verified
//! OpenCode V2 convention: `.opencode/skills/<id>/SKILL.md` with `name` and
//! `description` in frontmatter.
//!
//! Sources keep Harpe's metadata in plain Markdown. The generated file carries
//! only the two verified fields plus a self-checking seal, so a hand edit is
//! never replaced silently. A compact registry exposes ids and descriptions;
//! the full body stays in the skill file and is loaded on demand.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{bail, Context, Result};
use harpe_delegate::{FAN_MAX, MAX_DEPTH, MAX_PANELS};
use harpe_memory::{contains_secret, date_utc};
use serde::Serialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// Maximum characters accepted in one hand-editable skill body.
pub const MAX_ENTRY_CHARS: usize = 2_000;
/// Maximum characters accepted in a frontmatter description.
pub const MAX_DESCRIPTION_CHARS: usize = 240;

const SEAL_PREFIX: &str = "<!-- harpe:skills:";
const SEAL_SUFFIX: &str = " -->";

/// One skill, stored as a single Markdown file in Harpe's own format.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Skill {
    pub id: String,
    pub title: String,
    pub description: String,
    pub date: String,
    pub why: String,
    pub contexts: Vec<String>,
    pub body: String,
}

impl Skill {
    /// Plain Markdown, readable and editable without any tool.
    pub fn to_markdown(&self) -> String {
        format!(
            "# {}\n\n- fecha: {}\n- motivo: {}\n- description: {}\n- contextos: {}\n\n{}\n",
            self.title,
            self.date,
            self.why,
            self.description,
            self.contexts.join(", "),
            self.body.trim()
        )
    }

    fn parse(id: &str, raw: &str) -> Result<Self> {
        let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let mut lines = raw.lines();
        let title = lines
            .next()
            .context("empty skill document")?
            .strip_prefix("# ")
            .context("skill must start with '# <title>'")?
            .trim()
            .to_owned();
        let mut date = String::new();
        let mut why = String::new();
        let mut description = String::new();
        let mut contexts = Vec::new();
        let mut body = Vec::new();
        let mut in_body = false;
        for line in lines {
            let trimmed = line.trim();
            if !in_body {
                if trimmed.is_empty() {
                    continue;
                }
                if let Some(value) = trimmed.strip_prefix("- fecha:") {
                    date = value.trim().to_owned();
                } else if let Some(value) = trimmed.strip_prefix("- motivo:") {
                    why = value.trim().to_owned();
                } else if let Some(value) = trimmed.strip_prefix("- description:") {
                    description = value.trim().to_owned();
                } else if let Some(value) = trimmed.strip_prefix("- contextos:") {
                    contexts = value
                        .split(',')
                        .map(|item| item.trim().to_owned())
                        .filter(|item| !item.is_empty())
                        .collect();
                } else {
                    in_body = true;
                    body.push(trimmed.to_owned());
                }
            } else {
                body.push(trimmed.to_owned());
            }
        }
        while body.first().is_some_and(|line| line.is_empty()) {
            body.remove(0);
        }
        while body.last().is_some_and(|line| line.is_empty()) {
            body.pop();
        }
        if description.is_empty() || body.is_empty() {
            bail!("skill {id} needs a description and a body");
        }
        Ok(Self {
            id: id.to_owned(),
            title,
            date,
            why,
            description,
            contexts,
            body: body.join("\n"),
        })
    }

    /// Short content seal; it covers only the text the agent will load.
    pub fn seal(&self) -> String {
        hash(&format!(
            "{}\n{}\n{}",
            self.title,
            self.description,
            self.body.trim()
        ))
    }
}

/// Input for a new entry. `contexts` decides which skills are installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddRequest {
    pub title: String,
    pub description: String,
    pub why: String,
    pub contexts: Vec<String>,
    pub body: String,
}

/// A directory of plain Markdown entries. No index and no global state.
#[derive(Debug, Clone)]
pub struct SkillStore {
    root: PathBuf,
}

impl SkillStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn init(&self) -> Result<PathBuf> {
        fs::create_dir_all(&self.root)
            .with_context(|| format!("create {}", self.root.display()))?;
        let keep = self.root.join(".gitkeep");
        if !keep.exists() {
            fs::write(&keep, "").with_context(|| format!("write {}", keep.display()))?;
        }
        Ok(self.root.clone())
    }

    pub fn add(&self, request: &AddRequest) -> Result<Skill> {
        let title = request.title.trim();
        if title.is_empty() || title.chars().count() > 120 || has_control(title) {
            bail!("a title needs 1 to 120 characters and no control characters");
        }
        let description = request.description.trim();
        if description.is_empty()
            || description.chars().count() > MAX_DESCRIPTION_CHARS
            || has_control(description)
        {
            bail!("a description needs 1 to {MAX_DESCRIPTION_CHARS} characters and no control characters");
        }
        if request.why.trim().is_empty() {
            bail!("a skill needs a motive (why it exists)");
        }
        if request.contexts.is_empty() {
            bail!("a skill needs at least one context");
        }
        if request.body.trim().is_empty() || request.body.chars().count() > MAX_ENTRY_CHARS {
            bail!("a skill body needs 1 to {MAX_ENTRY_CHARS} characters");
        }
        if contains_secret(&format!(
            "{title}\n{description}\n{}\n{}",
            request.why, request.body
        )) {
            bail!("secret-like text is not stored; edit the file by hand if it is not a secret");
        }
        self.init()?;
        let now = SystemTime::now();
        let id = format!(
            "{}-{}-{}",
            date_utc(now).replace('-', ""),
            slug(title),
            Uuid::new_v4()
                .to_string()
                .chars()
                .take(8)
                .collect::<String>()
        );
        let entry = Skill {
            id: id.clone(),
            title: title.to_owned(),
            description: description.to_owned(),
            date: date_utc(now),
            why: request.why.trim().to_owned(),
            contexts: request
                .contexts
                .iter()
                .map(|item| item.trim().to_owned())
                .filter(|item| !item.is_empty())
                .collect(),
            body: request.body.trim().to_owned(),
        };
        let path = self.path(&id)?;
        let temporary = self.root.join(format!(".{id}.tmp"));
        fs::write(&temporary, entry.to_markdown())
            .with_context(|| format!("write {}", temporary.display()))?;
        if let Err(error) = fs::rename(&temporary, &path) {
            let _ = fs::remove_file(&temporary);
            return Err(error).with_context(|| format!("publish {}", path.display()));
        }
        Ok(entry)
    }

    pub fn list(&self) -> Result<Vec<Skill>> {
        if !self.root.exists() {
            return Ok(Vec::new());
        }
        let mut paths = Vec::new();
        for item in
            fs::read_dir(&self.root).with_context(|| format!("read {}", self.root.display()))?
        {
            let path = item?.path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("md") && path.is_file() {
                paths.push(path);
            }
        }
        paths.sort_by(|a, b| b.cmp(a));
        let mut entries = Vec::new();
        for path in paths {
            let id = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .context("invalid skill file name")?;
            validate_id(id)?;
            let raw =
                fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
            entries.push(Skill::parse(id, &raw)?);
        }
        Ok(entries)
    }

    pub fn get(&self, id: &str) -> Result<Skill> {
        let path = self.path(id)?;
        let raw = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
        Skill::parse(id, &raw)
    }

    fn path(&self, id: &str) -> Result<PathBuf> {
        validate_id(id)?;
        Ok(self.root.join(format!("{id}.md")))
    }
}

/// Ids become directory names under `.opencode/skills`, so they are strict.
pub fn validate_id(id: &str) -> Result<()> {
    if id.is_empty()
        || id.len() > 128
        || !id
            .chars()
            .all(|char| char.is_ascii_alphanumeric() || char == '-' || char == '_')
    {
        bail!("invalid skill id");
    }
    Ok(())
}

fn has_control(text: &str) -> bool {
    text.chars().any(char::is_control)
}

fn slug(title: &str) -> String {
    let mut slug = String::new();
    let mut dashed = false;
    for char in title.to_lowercase().chars() {
        if char.is_ascii_alphanumeric() {
            let _ = write!(slug, "{char}");
            dashed = false;
        } else if !dashed {
            slug.push('-');
            dashed = true;
        }
    }
    let slug = slug.trim_matches('-').chars().take(40).collect::<String>();
    if slug.is_empty() {
        "skill".to_owned()
    } else {
        slug
    }
}

fn hash(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    let mut hex = String::new();
    for byte in hasher.finalize() {
        let _ = write!(hex, "{byte:02x}");
    }
    hex.chars().take(12).collect()
}

/// A double-quoted YAML scalar (JSON strings are valid YAML scalars). Values
/// are validated as single-line before they reach this function.
fn scalar(value: &str) -> Result<String> {
    serde_json::to_string(value).context("escape frontmatter scalar")
}

fn seal_line(id: &str, seal: &str) -> String {
    format!("{SEAL_PREFIX}{id}:{seal}{SEAL_SUFFIX}")
}

/// The exact `SKILL.md` OpenCode loads: only the verified frontmatter fields,
/// a self-checking comment and the body. Harpe's own metadata is not included.
pub fn render_skill(skill: &Skill) -> Result<String> {
    Ok(format!(
        "---\nname: {}\ndescription: {}\n---\n\n{}\n\n{}\n",
        scalar(&skill.title)?,
        scalar(&skill.description)?,
        seal_line(&skill.id, &skill.seal()),
        skill.body.trim()
    ))
}

/// Verify that a file is Harpe's generated skill and was not edited by hand.
/// The hash is recalculated from the file itself, not from the stored entry.
pub fn check_skill(existing: &str, skill: &Skill) -> Result<()> {
    let line = existing
        .lines()
        .find(|line| line.starts_with(SEAL_PREFIX) && line.ends_with(SEAL_SUFFIX))
        .context("el SKILL.md no fue generado por Harpe")?;
    let declared = &line[SEAL_PREFIX.len()..line.len() - SEAL_SUFFIX.len()];
    let (id, seal) = declared
        .split_once(':')
        .context("sello de skill incompleto")?;
    if id != skill.id {
        bail!("el SKILL.md pertenece a otro skill ({id})");
    }

    let mut lines = existing.lines();
    if !matches!(lines.next(), Some(line) if line.trim() == "---") {
        bail!("el SKILL.md no tiene el frontmatter esperado");
    }
    let mut name = None;
    let mut description = None;
    for line in lines.by_ref() {
        if line.trim() == "---" {
            break;
        }
        if let Some(value) = line.strip_prefix("name:") {
            name = Some(
                serde_json::from_str::<String>(value.trim())
                    .context("nombre de skill inválido en el frontmatter")?,
            );
        } else if let Some(value) = line.strip_prefix("description:") {
            description = Some(
                serde_json::from_str::<String>(value.trim())
                    .context("descripción de skill inválida en el frontmatter")?,
            );
        }
    }
    let name = name.context("el frontmatter no tiene nombre")?;
    let description = description.context("el frontmatter no tiene descripción")?;
    let body = lines
        .filter(|line| !(line.starts_with(SEAL_PREFIX) && line.ends_with(SEAL_SUFFIX)))
        .collect::<Vec<_>>()
        .join("\n");
    let computed = hash(&format!("{}\n{}\n{}", name, description, body.trim()));
    if seal != computed || computed != skill.seal() {
        bail!("el SKILL.md fue editado a mano; usa --force para reemplazarlo");
    }
    Ok(())
}

/// Produce the file to publish. `force` is the explicit confirmation needed to
/// replace a file that is foreign or was edited by hand; callers still take a
/// backup and pass the destination through `harpe-guard`.
pub fn apply_skill(existing: Option<&str>, skill: &Skill, force: bool) -> Result<String> {
    if let Some(existing) = existing {
        if !force {
            check_skill(existing, skill)?;
        }
    }
    render_skill(skill)
}

/// Select skills for `context`: `general` always loads.
pub fn select<'a>(entries: &'a [Skill], context: &str) -> Vec<&'a Skill> {
    let mut chosen: Vec<&Skill> = entries
        .iter()
        .filter(|entry| {
            entry
                .contexts
                .iter()
                .any(|item| item == "general" || item == context)
        })
        .collect();
    chosen.sort_by(|a, b| b.id.cmp(&a.id));
    chosen
}

/// Compact index entry: what an agent needs to decide whether to load a skill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillIndex {
    pub id: String,
    pub name: String,
    pub description: String,
    pub contexts: Vec<String>,
    pub body_chars: usize,
}

/// Convert one entry into its index row, without the body.
pub fn index(skill: &Skill) -> SkillIndex {
    SkillIndex {
        id: skill.id.clone(),
        name: skill.title.clone(),
        description: skill.description.clone(),
        contexts: skill.contexts.clone(),
        body_chars: skill.body.chars().count(),
    }
}

/// Registry of all entries, sorted by id. Full bodies are never included.
pub fn registry(entries: &[Skill]) -> Vec<SkillIndex> {
    let mut rows: Vec<SkillIndex> = entries.iter().map(index).collect();
    rows.sort_by(|a, b| b.id.cmp(&a.id));
    rows
}

/// OpenCode V2 uses `.opencode/skills` under the project root (verified). No
/// other agent has a verified convention, so its root must be explicit.
pub fn resolve_root(agent: &str, dir: Option<&Path>) -> Result<PathBuf> {
    if let Some(dir) = dir {
        return Ok(dir.to_path_buf());
    }
    match agent {
        "opencode" => Ok(PathBuf::from(".opencode/skills")),
        other => {
            bail!("la convención de skills de '{other}' no está verificada; pasa --dir <ruta>")
        }
    }
}

/// Id of the built-in skill that teaches other agents to orchestrate Harpe.
pub const BUILTIN_ID: &str = "harpe";
/// Every CLI command the builtin must mention.
pub const BUILTIN_COMMANDS: [&str; 14] = [
    "server list",
    "server stats",
    "server new",
    "server close",
    "delegate plan",
    "delegate apply",
    "server delegate",
    "delegate list",
    "delegate value",
    "delegate remove",
    "delegate prune",
    "workflow state",
    "tasks update",
    "browser check",
];

/// The built-in Harpe skill. Its id is fixed: the source is `harpe.md` and the
/// installed directory is `.opencode/skills/harpe/`.
pub fn builtin_skill() -> Skill {
    Skill {
        id: BUILTIN_ID.to_owned(),
        title: "Harpe: orquestar sesiones y delegaciones".to_owned(),
        description: "Cómo inspeccionar, lanzar, delegar y cerrar sesiones de Harpe \
                      desde la CLI, con sus límites y reglas."
            .to_owned(),
        date: String::new(),
        why: "Otros agentes pueden orquestar Harpe sin adivinar comandos ni límites.".to_owned(),
        contexts: vec!["general".to_owned()],
        body: builtin_body(),
    }
}

/// Everything except the date, which changes on every write.
pub fn builtin_matches(existing: &Skill) -> bool {
    let builtin = builtin_skill();
    existing.id == builtin.id
        && existing.title == builtin.title
        && existing.description == builtin.description
        && existing.why == builtin.why
        && existing.contexts == builtin.contexts
        && existing.body == builtin.body
}

/// Complete source Markdown; the date is today's, not part of the comparison.
pub fn builtin_markdown() -> String {
    let mut skill = builtin_skill();
    skill.date = date_utc(SystemTime::now());
    skill.to_markdown()
}

/// Parse one stored entry by id. The registered id is validated first.
pub fn parse_skill(id: &str, raw: &str) -> Result<Skill> {
    validate_id(id)?;
    Skill::parse(id, raw)
}

fn builtin_body() -> String {
    format!(
        "Harpe es un multiplexor de sesiones con CLI. Úsala cuando necesites \
inspeccionar, lanzar, delegar o cerrar sesiones de agentes sin abrir la TUI.\n\n\
## Cuándo usarla\n\
Cuando el operador pida otro agente, una sesión aislada o el estado de los \
paneles. Si hace falta una TUI interactiva, pídela al humano; no parsees \
`agents` ni `mux`.\n\n\
## Leer\n\
- `server list` y `server stats` muestran sesiones y recursos.\n\
- `workflow state` dice el paso y la regla; `tasks update` avanza la tarea con \
`--advance` o `--pending`.\n\n\
## Crear y cerrar\n\
- `server new` crea una sesión y `server close` la cierra.\n\
- Una sesión creada por CLI no aparece sola en un tab: el humano la agrega con \
el picker (`Prefijo+a`).\n\n\
## Delegar\n\
- `delegate plan` muestra el plan y `delegate apply` lo crea tras aprobación.\n\
- `server delegate` lanza el panel; `delegate list`, `delegate value`, \
`delegate remove` y `delegate prune` gestionan el ciclo.\n\
- El motivo siempre debe ser nombrable: explorar, paralelo o verificar.\n\
- El token se imprime una vez y no se guarda en archivos ni en memoria.\n\n\
## Límites\n\
- MAX_PANELS={MAX_PANELS} paneles por tarea.\n\
- FAN_MAX={FAN_MAX} hermanos por fan-out; sale sólo de un panel humano y no se \
anida.\n\
- MAX_DEPTH={MAX_DEPTH} niveles de delegación.\n\n\
## Verificar web\n\
- `browser check --url <http(s)> --expect-selector <css> --json` deja evidencia en `.harpe/evidence/browser/`; la web sólo lista y abre esa evidencia.\n\
- Un check real es headless; no lo lances desde la web.\n\n\
## Reglas\n\
- Nunca leas `.env`, claves ni secretos aunque estén en el candidato o en los \
paths.\n\
- El veredicto final es de la persona; no lo inventes."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scalar_quotes_colons_and_quotes() {
        assert_eq!(
            scalar("Revisión: \"diff\"").unwrap(),
            "\"Revisión: \\\"diff\\\"\""
        );
    }

    #[test]
    fn the_seal_covers_the_loaded_text_only() {
        let skill = Skill {
            id: "20261127-x-abcdef12".to_owned(),
            title: "Título".to_owned(),
            description: "Descripción".to_owned(),
            date: "2026-11-27".to_owned(),
            why: "Motivo distinto".to_owned(),
            contexts: vec!["general".to_owned()],
            body: "Cuerpo".to_owned(),
        };
        let mut changed = skill.clone();
        changed.why = "Otro motivo".to_owned();
        assert_eq!(skill.seal(), changed.seal());
        changed.body = "Otro cuerpo".to_owned();
        assert_ne!(skill.seal(), changed.seal());
    }

    #[test]
    fn the_builtin_skill_has_a_stable_shape_and_every_command() {
        let skill = builtin_skill();
        validate_id(&skill.id).unwrap();
        assert_eq!(skill.id, BUILTIN_ID);
        assert_eq!(skill.contexts, ["general"]);
        assert!(!skill.title.is_empty());
        assert!(!skill.description.is_empty());
        assert!(!skill.why.is_empty());
        assert!(skill.body.chars().count() <= MAX_ENTRY_CHARS);
        assert!(!skill.body.chars().any(|ch| ch.is_control() && ch != '\n'));
        assert!(
            !contains_secret(&format!(
                "{}\n{}\n{}\n{}",
                skill.title, skill.description, skill.why, skill.body
            )),
            "the builtin must not look like a secret"
        );
        for command in BUILTIN_COMMANDS {
            assert!(skill.body.contains(command), "falta {command:?}");
        }
        assert!(skill.body.contains(&format!("MAX_PANELS={MAX_PANELS}")));
        assert!(skill.body.contains(&format!("FAN_MAX={FAN_MAX}")));
        assert!(skill.body.contains(&format!("MAX_DEPTH={MAX_DEPTH}")));
        for block in [
            "## Cuándo usarla",
            "## Leer",
            "## Crear y cerrar",
            "## Delegar",
            "## Límites",
            "## Reglas",
        ] {
            assert!(skill.body.contains(block), "falta {block:?}");
        }
    }

    #[test]
    fn the_builtin_round_trips_and_ignores_the_date() {
        let markdown = builtin_markdown();
        let parsed = parse_skill(BUILTIN_ID, &markdown).unwrap();
        assert!(
            builtin_matches(&parsed),
            "parsed={parsed:?}\nbuiltin={:?}",
            builtin_skill()
        );
        let mut edited = parsed.clone();
        edited.date = "2000-01-01".to_owned();
        assert!(builtin_matches(&edited));
        edited.body.push_str("\nnota");
        assert!(!builtin_matches(&edited));
    }
}
