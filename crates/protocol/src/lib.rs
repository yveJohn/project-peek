//! Project Peek's local contract. Only the daemon owns mutable project and run data.
mod ipc;
mod model;
pub use ipc::*;
pub use model::*;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::PathBuf;

pub const VERSION: u16 = 1;
/// Presentation only. Do not change existing data paths, keychain or MCP IDs.
pub const DISPLAY_NAME: &str = if cfg!(target_os = "macos") {
    "项目一览"
} else {
    "Project Peek"
};
pub type Result<T> = std::result::Result<T, Fault>;

pub fn id(prefix: &str) -> String {
    format!("{prefix}_{}", uuid::Uuid::new_v4().simple())
}

pub fn digest(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Fault {
    pub code: String,
    pub message: String,
    pub next_action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
}

impl Fault {
    pub fn new(code: &str, message: impl Into<String>, action: &str) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            next_action: action.into(),
            service: None,
        }
    }
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new("INVALID_INPUT", message, "检查输入内容及启动方案")
    }
    pub fn denied() -> Self {
        Self::new(
            "PERMISSION_DENIED",
            "未获授权或凭据已撤销",
            "请在桌面应用的 MCP 设置中检查权限",
        )
    }
    pub fn outside() -> Self {
        Self::new(
            "OUTSIDE_ROOT",
            "路径不在授权目录中或包含越界链接",
            "请在桌面端核对真实目录及授权范围",
        )
    }
    pub fn missing() -> Self {
        Self::new("NOT_FOUND", "找不到对应的项目或运行记录", "刷新列表后重试")
    }
    pub fn approval() -> Self {
        Self::new(
            "APPROVAL_REQUIRED",
            "方案尚未批准，或相关文件已变化",
            "在桌面应用内查看实际命令并批准方案",
        )
    }
    pub fn transport(message: impl Into<String>) -> Self {
        Self::new(
            "DAEMON_UNAVAILABLE",
            message,
            "请检查后台程序、用户目录权限和安装版本",
        )
    }
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} · {} · {}", self.code, self.message, self.next_action)
    }
}
impl std::error::Error for Fault {}

/// Deliberately closed list. Credentials issued to adapters cannot call desktop operations.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "tool", rename_all = "snake_case", deny_unknown_fields)]
pub enum Tool {
    ListProjects {
        query: Option<String>,
        cursor: Option<String>,
    },
    RegisterProject {
        path: PathBuf,
        summary: Option<String>,
    },
    GetProject {
        project_id: String,
    },
    StartProject {
        project_id: String,
        profile: String,
    },
    GetStatus {
        project_id: String,
        run_id: Option<String>,
    },
    GetLogs {
        run_id: String,
        service: String,
        lines: Option<usize>,
    },
    StopProject {
        run_id: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Ping,
    Snapshot,
    Changes {
        after: u64,
    },
    Scan {
        roots: Vec<PathBuf>,
    },
    RemoveRoot {
        path: PathBuf,
    },
    Add {
        path: PathBuf,
    },
    Edit {
        project_id: String,
        patch: Patch,
    },
    Cover {
        project_id: String,
        file: Option<PathBuf>,
    },
    Relocate {
        project_id: String,
        path: PathBuf,
    },
    SaveProfiles {
        project_id: String,
        profiles: Vec<Profile>,
    },
    Review {
        project_id: String,
        profile: String,
    },
    Approve {
        project_id: String,
        profile: String,
        fingerprint: String,
    },
    Untrust {
        project_id: String,
        profile: String,
    },
    Start {
        project_id: String,
        profile: String,
        once: Option<String>,
    },
    Visit {
        run_id: String,
    },
    Stop {
        run_id: String,
    },
    Logs {
        run_id: String,
        service: String,
        lines: usize,
    },
    ClearLogs {
        run_id: String,
        service: String,
    },
    EnableMcp {
        enabled: bool,
    },
    Grant {
        name: String,
        roots: Vec<PathBuf>,
        permissions: Permissions,
    },
    Revoke {
        grant_id: String,
    },
    Shutdown {
        stop_services: bool,
    },
    Mcp {
        call: Tool,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn adapter_cannot_supply_a_command_or_approval() {
        for payload in [
            r#"{"tool":"start_project","project_id":"p","profile":"dev","program":"echo"}"#,
            r#"{"tool":"approve","project_id":"p","profile":"dev"}"#,
            r#"{"tool":"register_project","path":"/","env":{}}"#,
        ] {
            assert!(serde_json::from_str::<Tool>(payload).is_err());
        }
    }
}
