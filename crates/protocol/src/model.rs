use crate::Fault;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CommandSpec {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Readiness {
    #[default]
    Alive,
    Http {
        /// Omit the port to discover a listener belonging to the managed process tree.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        port: Option<u16>,
        #[serde(default = "slash")]
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<u16>,
        #[serde(default)]
        https: bool,
    },
}
fn slash() -> String {
    "/".into()
}
fn dot() -> PathBuf {
    ".".into()
}
fn timeout() -> u64 {
    60
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Service {
    pub name: String,
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default = "dot")]
    pub cwd: PathBuf,
    /// Values are references such as env:HOME or keychain:database, never literals.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub ready: Readiness,
    #[serde(default = "timeout")]
    pub timeout_secs: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<CommandSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub macos: Option<CommandSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub windows: Option<CommandSpec>,
}

impl Service {
    pub fn command(&self) -> CommandSpec {
        let local = if cfg!(windows) {
            &self.windows
        } else {
            &self.macos
        };
        local.clone().unwrap_or_else(|| CommandSpec {
            program: self.program.clone(),
            args: self.args.clone(),
        })
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub name: String,
    pub services: Vec<Service>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Project {
    pub project_id: String,
    pub path: PathBuf,
    pub identity: String,
    pub name: String,
    pub stacks: Vec<String>,
    pub description: String,
    pub note: String,
    pub ai_summary: String,
    pub proposed_summary: String,
    pub tags: Vec<String>,
    pub cover: Option<PathBuf>,
    pub modified_at: u64,
    pub last_opened: Option<u64>,
    pub favorite: bool,
    pub archived: bool,
    pub ignored: bool,
    pub missing: bool,
    /// Explicitly registered by the desktop or MCP. Refresh this folder only,
    /// even if it isn't a scan root or is nested in a grouped workspace.
    pub standalone: bool,
    pub manual_profiles: bool,
    pub profiles: Vec<Profile>,
    pub hints: Vec<String>,
}

impl Project {
    pub fn summary(&self) -> &str {
        [&self.note, &self.ai_summary, &self.description]
            .into_iter()
            .find(|s| !s.trim().is_empty())
            .map(String::as_str)
            .unwrap_or("")
    }
    pub fn matches(&self, query: &str) -> bool {
        let haystack = format!(
            "{} {} {} {} {} {} {}",
            self.name,
            self.path.display(),
            self.note,
            self.ai_summary,
            self.description,
            self.stacks.join(" "),
            self.tags.join(" ")
        )
        .to_lowercase();
        query
            .split_whitespace()
            .all(|s| haystack.contains(&s.to_lowercase()))
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Patch {
    pub note: Option<String>,
    pub tags: Option<Vec<String>>,
    pub favorite: Option<bool>,
    pub archived: Option<bool>,
    pub ignored: Option<bool>,
    pub accept_summary: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Review {
    pub fingerprint: String,
    pub approved: bool,
    pub services: Vec<PlanStep>,
    pub inputs: Vec<PathBuf>,
    pub missing: Vec<String>,
    pub source: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlanStep {
    pub name: String,
    pub cwd: PathBuf,
    pub command: CommandSpec,
    pub scripts: Vec<String>,
    pub depends_on: Vec<String>,
    pub ready: Readiness,
    pub stop: Option<CommandSpec>,
    pub env: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    #[default]
    Stopped,
    Waiting,
    Starting,
    Ready,
    Partial,
    Failed,
    Stopping,
    External,
}

impl State {
    pub fn active(self) -> bool {
        matches!(
            self,
            Self::Starting | Self::Ready | Self::Partial | Self::Stopping | Self::Waiting
        )
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Stopped => "已停止",
            Self::Waiting => "等待依赖",
            Self::Starting => "启动中",
            Self::Ready => "就绪",
            Self::Partial => "部分运行",
            Self::Failed => "失败",
            Self::Stopping => "停止中",
            Self::External => "外部运行",
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Instance {
    pub name: String,
    pub state: State,
    pub url: Option<String>,
    pub error: Option<Fault>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Run {
    pub run_id: String,
    pub operation_id: String,
    pub project_id: String,
    pub profile: String,
    pub state: State,
    pub reused: bool,
    pub started_at: u64,
    pub services: Vec<Instance>,
    pub url: Option<String>,
    pub error: Option<Fault>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Permissions {
    pub register: bool,
    pub control: bool,
    pub logs: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Grant {
    pub grant_id: String,
    pub name: String,
    pub roots: Vec<PathBuf>,
    pub permissions: Permissions,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Audit {
    pub at: u64,
    pub source: String,
    pub project: String,
    pub action: String,
    pub result: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Scan {
    pub running: bool,
    pub examined: usize,
    pub found: usize,
    pub skipped: Vec<String>,
    pub finished_at: Option<u64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Snapshot {
    pub revision: u64,
    pub roots: Vec<PathBuf>,
    pub projects: Vec<Project>,
    pub runs: Vec<Run>,
    pub scan: Scan,
    pub mcp_enabled: bool,
    pub grants: Vec<Grant>,
    pub audit: Vec<Audit>,
    pub runtimes: BTreeMap<String, Option<PathBuf>>,
}
