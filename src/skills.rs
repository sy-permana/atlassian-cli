use std::{
    env,
    fs,
    io::{self, IsTerminal, Read, Write},
    path::{Component, Path, PathBuf},
};

use clap::{Args, Subcommand};
use directories::BaseDirs;
use serde_json::{Value, json};

use crate::output::{Failure, Outcome};

const SKILL: &str = include_str!("../skills/atl/SKILL.md");
const OPERATION: &str = "skills.install";

#[derive(Debug, Subcommand)]
pub enum SkillsCommand {
    /// Install the bundled atl skill for coding agents, offline and user-wide
    #[command(after_help = "Without agent flags, choose with arrows and Space, then Enter; Esc/q cancels. Requires terminal stdin and stderr. Flags can be combined. Existing different content requires --force. Skill/configuration symlinks and non-directory ancestors are rejected; trusted home aliases and OS ancestors above home or an explicit configuration root are allowed. No credentials, network access, or downloads are used.")]
    Install(InstallArgs),
}

#[derive(Debug, Default, Args)]
pub struct InstallArgs {
    /// Install for Claude Code
    #[arg(long)]
    pub claude_code: bool,
    /// Install for Codex
    #[arg(long)]
    pub codex: bool,
    /// Install for Antigravity
    #[arg(long, visible_alias = "agy")]
    pub antigravity: bool,
    /// Install for Oh My Pi
    #[arg(long)]
    pub omp: bool,
    /// Install for Pi
    #[arg(long)]
    pub pi: bool,
    /// Install for OpenCode
    #[arg(long)]
    pub opencode: bool,
    /// Install for all six agents
    #[arg(long)]
    pub all: bool,
    /// Replace differing regular SKILL.md files; never replace symlinks
    #[arg(long)]
    pub force: bool,
}

#[derive(Clone, Copy)]
enum Agent {
    ClaudeCode,
    Codex,
    Antigravity,
    Omp,
    Pi,
    OpenCode,
}

impl Agent {
    const ALL: [Self; 6] = [Self::ClaudeCode, Self::Codex, Self::Antigravity, Self::Omp, Self::Pi, Self::OpenCode];

    fn name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
            Self::Omp => "omp",
            Self::Pi => "pi",
            Self::OpenCode => "opencode",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::Antigravity => "Antigravity (agy)",
            Self::Omp => "Oh My Pi (OMP)",
            Self::Pi => "Pi",
            Self::OpenCode => "OpenCode",
        }
    }

    fn selected(self, args: &InstallArgs) -> bool {
        args.all || match self {
            Self::ClaudeCode => args.claude_code,
            Self::Codex => args.codex,
            Self::Antigravity => args.antigravity,
            Self::Omp => args.omp,
            Self::Pi => args.pi,
            Self::OpenCode => args.opencode,
        }
    }

    fn path(self, home: &Path) -> PathBuf {
        let root = match self {
            Self::ClaudeCode => env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from)
                .unwrap_or_else(|| home.join(".claude")).join("skills"),
            Self::Codex => home.join(".agents/skills"),
            Self::Antigravity => home.join(".gemini/config/skills"),
            Self::Omp => home.join(".omp/agent/skills"),
            Self::Pi => env::var_os("PI_CODING_AGENT_DIR").map(PathBuf::from)
                .unwrap_or_else(|| home.join(".pi/agent")).join("skills"),
            Self::OpenCode => env::var_os("XDG_CONFIG_HOME").map(PathBuf::from)
                .unwrap_or_else(|| home.join(".config")).join("opencode/skills"),
        };
        root.join("atl/SKILL.md")
    }

    fn override_root(self) -> Option<PathBuf> {
        let variable = match self {
            Self::ClaudeCode => "CLAUDE_CONFIG_DIR",
            Self::Pi => "PI_CODING_AGENT_DIR",
            Self::OpenCode => "XDG_CONFIG_HOME",
            _ => return None,
        };
        env::var_os(variable).map(PathBuf::from)
    }
}

struct Destination {
    agent: Agent,
    path: PathBuf,
    anchor: PathBuf,
    trusted_home: bool,
}

impl Destination {
    fn observation(&self, status: &str) -> Value {
        json!({"agent":self.agent.name(), "path":self.path, "status":status})
    }
}

fn invalid_path() -> Failure {
    Failure::new("invalid_arguments", "Home and selected configuration directories must be absolute UTF-8 paths without control characters or '..'. Check HOME/USERPROFILE, CLAUDE_CONFIG_DIR, PI_CODING_AGENT_DIR, or XDG_CONFIG_HOME for the selected agent.", 2)
}

fn validate_path(path: &Path) -> Result<(), Failure> {
    let text = path.to_str().ok_or_else(invalid_path)?;
    if !path.is_absolute() || text.chars().any(char::is_control)
        || path.components().any(|part| matches!(part, Component::ParentDir))
    {
        return Err(invalid_path());
    }
    Ok(())
}

fn home() -> Result<PathBuf, Failure> {
    let home = env::var_os("HOME").or_else(|| env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .or_else(|| BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf()))
        .ok_or_else(invalid_path)?;
    validate_path(&home)?;
    Ok(home)
}

fn io_failure() -> Failure {
    Failure::new("io", "Could not install the skill. Check the reported destination and directory permissions. Completed installations and any partially created directories are not rolled back.", 1)
}

fn unsafe_path() -> Failure {
    Failure::new("unsafe_path", "Refusing a symlink, non-directory ancestor, or non-regular SKILL.md. Use real directories and a regular file; --force does not bypass this check.", 2)
}

fn metadata(path: &Path) -> Result<Option<fs::Metadata>, Failure> {
    match fs::symlink_metadata(path) {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(io_failure()),
    }
}

// Home is a trusted user-selected anchor: aliases above it (and for home
// itself) are allowed. Explicit override roots must themselves be real
// directories. Descendant configuration/skill directories may not be symlinks.
fn check_directories(destination: &Destination) -> Result<(), Failure> {
    let directory = destination.path.parent().ok_or_else(unsafe_path)?;
    let mut current = destination.anchor.clone();
    let relative = directory.strip_prefix(&destination.anchor).map_err(|_| unsafe_path())?;
    for component in std::iter::once(None).chain(relative.components().map(Some)) {
        if let Some(component) = component {
            current.push(component.as_os_str());
        }
        if let Some(existing) = metadata(&current)? {
            if existing.file_type().is_symlink()
                && current == destination.anchor && destination.trusted_home
            {
                if !fs::metadata(&current).map_err(|_| io_failure())?.is_dir() {
                    return Err(unsafe_path());
                }
            } else if !existing.is_dir() || existing.file_type().is_symlink() {
                return Err(unsafe_path());
            }
        }
    }
    Ok(())
}

fn inspect(destination: &Destination, force: bool) -> Result<&'static str, Failure> {
    check_directories(destination)?;
    let Some(existing) = metadata(&destination.path)? else { return Ok("installed") };
    if !existing.is_file() || existing.file_type().is_symlink() {
        return Err(unsafe_path());
    }
    if same_contents(&destination.path, existing.len())? {
        return Ok("unchanged");
    }
    if !force {
        return Err(Failure::new("conflict", "A selected SKILL.md has different content. Use --force to replace regular files intentionally. See installations for any completed changes.", 2));
    }
    Ok("updated")
}

fn data(cancelled: bool, installations: Vec<Value>) -> Value {
    json!({"scope":"user", "cancelled":cancelled, "installations":installations})
}

fn failed(failure: Failure, installations: Vec<Value>, destination: Option<&Destination>, partial: bool) -> Outcome {
    let mut observations = data(false, installations);
    observations["partial"] = json!(partial);
    if let Some(destination) = destination {
        observations["failed"] = json!({"agent":destination.agent.name(), "path":destination.path});
    }
    Outcome::failure(Some(OPERATION), failure, Some(observations))
}

fn same_contents(path: &Path, length: u64) -> Result<bool, Failure> {
    if length != SKILL.len() as u64 {
        return Ok(false);
    }
    let mut file = fs::File::open(path).map_err(|_| io_failure())?;
    let mut buffer = [0_u8; 4096];
    for expected in SKILL.as_bytes().chunks(buffer.len()) {
        let actual = &mut buffer[..expected.len()];
        file.read_exact(actual).map_err(|_| io_failure())?;
        if actual != expected {
            return Ok(false);
        }
    }
    // Detect a concurrent append rather than reporting a differing file unchanged.
    file.read(&mut buffer[..1]).map(|count| count == 0).map_err(|_| io_failure())
}

pub fn run(command: SkillsCommand) -> Outcome {
    let SkillsCommand::Install(args) = command;
    let interactive = !Agent::ALL.iter().any(|agent| agent.selected(&args));
    if interactive && (!io::stdin().is_terminal() || !io::stderr().is_terminal()) {
        return failed(Failure::new("invalid_arguments", "Interactive skill selection requires terminal stdin and stderr. Pass one or more of --claude-code, --codex, --antigravity (or --agy), --omp, --pi, --opencode, or --all.", 2), Vec::new(), None, false);
    }
    let home = match home() {
        Ok(home) => home,
        Err(error) => return failed(error, Vec::new(), None, false),
    };
    let destinations: Vec<Destination> = Agent::ALL.into_iter()
        .filter(|agent| interactive || agent.selected(&args))
        .map(|agent| {
            let override_root = agent.override_root();
            Destination {
                agent, path: agent.path(&home),
                trusted_home: override_root.is_none(),
                anchor: override_root.unwrap_or_else(|| home.clone()),
            }
        }).collect();
    let destinations = if interactive {
        // Debug path formatting escapes controls and non-UTF-8 bytes. Only
        // selected overrides are validated, so an unrelated bad override does
        // not prevent choosing another agent.
        let labels: Vec<String> = destinations.iter()
            .map(|destination| format!("{} — {:?}", destination.agent.label(), destination.path)).collect();
        let selection = match dialoguer::MultiSelect::new()
            .with_prompt("Install atl skill (arrows: move, Space: select, Enter: install, Esc/q: cancel)")
            .items(&labels).interact_opt()
        {
            Ok(Some(selection)) if !selection.is_empty() => selection,
            Ok(_) => return Outcome::success(OPERATION, data(true, Vec::new())),
            Err(_) => return failed(Failure::new("io", "Could not read skill selection from the terminal; no files were changed.", 1), Vec::new(), None, false),
        };
        destinations.into_iter().enumerate()
            .filter_map(|(index, destination)| selection.contains(&index).then_some(destination)).collect()
    } else {
        destinations
    };

    // Complete preflight for every selected target before creating any directory
    // or temporary file. Recheck each destination again immediately before use.
    for destination in &destinations {
        if let Err(error) = validate_path(&destination.path) {
            return failed(error, Vec::new(), None, false);
        }
        if let Err(error) = inspect(destination, args.force) {
            return failed(error, Vec::new(), Some(destination), false);
        }
    }
    let mut installations = Vec::with_capacity(destinations.len());
    let mut partial = false;
    for destination in &destinations {
        let status = match inspect(destination, args.force) {
            Ok(status) => status,
            Err(error) => return failed(error, installations, Some(destination), partial),
        };
        if status != "unchanged" {
            // A failure from this point may leave created directories behind,
            // even when the final skill file was never persisted.
            partial = true;
            if let Err(error) = install(destination, args.force) {
                return failed(error, installations, Some(destination), partial);
            }
        }
        installations.push(destination.observation(status));
    }
    Outcome::success(OPERATION, data(false, installations))
}

fn install(destination: &Destination, force: bool) -> Result<(), Failure> {
    let directory = destination.path.parent().ok_or_else(unsafe_path)?;
    check_directories(destination)?;
    // Create one component at a time and inspect it after creation. Only the
    // trusted home anchor and ancestors above the anchor may be aliases.
    let mut current = PathBuf::new();
    for component in directory.components() {
        current.push(component.as_os_str());
        if metadata(&current)?.is_none() {
            match fs::create_dir(&current) {
                Ok(()) => (),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
                Err(_) => return Err(io_failure()),
            }
        }
        let existing = fs::symlink_metadata(&current).map_err(|_| io_failure())?;
        let trusted_alias = !current.starts_with(&destination.anchor)
            || (current == destination.anchor && destination.trusted_home);
        if !(existing.is_dir() || (trusted_alias && existing.file_type().is_symlink()
            && fs::metadata(&current).map_err(|_| io_failure())?.is_dir()))
        {
            return Err(unsafe_path());
        }
    }
    let mut temporary = tempfile::NamedTempFile::new_in(directory).map_err(|_| io_failure())?;
    temporary.write_all(SKILL.as_bytes()).map_err(|_| io_failure())?;
    temporary.as_file().sync_all().map_err(|_| io_failure())?;
    check_directories(destination)?;
    if let Some(existing) = metadata(&destination.path)? {
        if !existing.is_file() || existing.file_type().is_symlink() {
            return Err(unsafe_path());
        }
    }
    if force {
        temporary.persist(&destination.path).map_err(|_| io_failure())?;
    } else {
        temporary.persist_noclobber(&destination.path).map_err(|error| {
            if error.error.kind() == io::ErrorKind::AlreadyExists {
                Failure::new("conflict", "A selected destination appeared during installation and was not overwritten. Review the reported installations before retrying.", 2)
            } else {
                io_failure()
            }
        })?;
    }
    Ok(())
}
