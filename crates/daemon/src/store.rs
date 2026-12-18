//! All SQL runs in the daemon. Each project row keeps its profiles and user edits
//! together; the separate trust table is never exported in snapshots.
use project_peek_core as core;
use project_peek_protocol::*;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};
use tokio_util::sync::CancellationToken;

pub fn storage(error: impl std::fmt::Display) -> Fault {
    eprintln!("storage: {error}");
    Fault::new(
        "STORAGE_ERROR",
        "无法读写本地数据",
        "检查用户目录权限、磁盘空间和数据库版本",
    )
}

fn encode<T: Serialize + ?Sized>(t: &T) -> Result<String> {
    serde_json::to_string(t).map_err(storage)
}
fn decode<T: DeserializeOwned>(s: String) -> Result<T> {
    serde_json::from_str(&s).map_err(storage)
}

pub struct Store {
    db: Connection,
    pub scan: Scan,
    pub rescan: bool,
    pub controls: HashMap<String, CancellationToken>,
    pub closing: bool,
}

impl Store {
    pub fn open(home: &Path) -> Result<Self> {
        let db = Connection::open(home.join("peek.sqlite3")).map_err(storage)?;
        let version: u32 = db
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(storage)?;
        if version > 1 {
            return Err(storage("数据库来自更新版本"));
        }
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;
            BEGIN IMMEDIATE;
            CREATE TABLE IF NOT EXISTS projects(
                id TEXT PRIMARY KEY, path TEXT NOT NULL UNIQUE, identity TEXT NOT NULL, payload TEXT NOT NULL);
            CREATE INDEX IF NOT EXISTS fs_id ON projects(identity);
            CREATE TABLE IF NOT EXISTS settings(id TEXT PRIMARY KEY, payload TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS trust(project TEXT REFERENCES projects(id) ON DELETE CASCADE,
                profile TEXT, fingerprint TEXT NOT NULL,PRIMARY KEY(project,profile));
            CREATE TABLE IF NOT EXISTS grants(id TEXT PRIMARY KEY,secret_hash TEXT UNIQUE NOT NULL,payload TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS runs(id TEXT PRIMARY KEY, project TEXT, profile TEXT, payload TEXT NOT NULL);
            CREATE INDEX IF NOT EXISTS project_runs ON runs(project,profile);
            CREATE TABLE IF NOT EXISTS audit(payload TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS listeners(run_id TEXT PRIMARY KEY,payload TEXT NOT NULL);
            PRAGMA user_version = 1; COMMIT;").map_err(storage)?;
        let mut state = Self {
            db,
            scan: Scan::default(),
            rescan: false,
            controls: HashMap::new(),
            closing: false,
        };
        state.scan = state.setting("scan")?;
        state.scan.running = false;
        Ok(state)
    }
    fn rows<T: DeserializeOwned>(&self, sql: &str) -> Result<Vec<T>> {
        let mut stmt = self.db.prepare_cached(sql).map_err(storage)?;
        stmt.query_map([], |r| r.get(0))
            .map_err(storage)?
            .map(|s| decode(s.map_err(storage)?))
            .collect()
    }
    fn fetch<T: DeserializeOwned>(&self, sql: &str, id: &str) -> Result<Option<T>> {
        self.db
            .query_row(sql, [id], |r| r.get(0))
            .optional()
            .map_err(storage)?
            .map(decode)
            .transpose()
    }
    pub fn setting<T: DeserializeOwned + Default>(&self, name: &str) -> Result<T> {
        Ok(self
            .fetch("SELECT payload FROM settings WHERE id=?1", name)?
            .unwrap_or_default())
    }
    pub fn set<T: Serialize + ?Sized>(&self, name: &str, value: &T) -> Result<()> {
        self.db
            .execute(
                "INSERT OR REPLACE INTO settings VALUES (?1,?2)",
                params![name, encode(value)?],
            )
            .map_err(storage)?;
        Ok(())
    }
    pub fn roots(&self) -> Result<Vec<PathBuf>> {
        self.setting("roots")
    }
    pub fn standalone_paths(&self) -> Result<Vec<PathBuf>> {
        self.rows(
            "SELECT json_quote(path) FROM projects
             WHERE json_extract(payload,'$.standalone') AND NOT json_extract(payload,'$.ignored')
             ORDER BY rowid",
        )
    }
    pub fn snapshot(&self) -> Result<Snapshot> {
        Ok(Snapshot {
            roots: self.roots()?,
            projects: self.projects()?,
            runs: self.runs()?,
            scan: self.scan.clone(),
            mcp_enabled: self.setting("mcp")?,
            grants: self.rows("SELECT payload FROM grants ORDER BY rowid DESC")?,
            audit: self.rows("SELECT payload FROM audit ORDER BY rowid DESC LIMIT 80")?,
            ..Snapshot::default()
        })
    }
    pub fn projects(&self) -> Result<Vec<Project>> {
        self.rows("SELECT payload FROM projects ORDER BY rowid")
    }
    pub fn project(&self, id: &str) -> Result<Project> {
        self.fetch("SELECT payload FROM projects WHERE id=?1", id)?
            .ok_or_else(Fault::missing)
    }
    pub fn save_project(&self, p: &Project) -> Result<()> {
        self.db.execute("INSERT INTO projects(id,path,identity,payload) VALUES(?1,?2,?3,?4)
            ON CONFLICT(id) DO UPDATE SET path=excluded.path,identity=excluded.identity,payload=excluded.payload",
            params![p.project_id,p.path.to_string_lossy(),p.identity,encode(p)?]).map_err(storage)?;
        Ok(())
    }
    fn merge(&self, mut incoming: Project, summary: Option<&str>, ai: bool) -> Result<Project> {
        let path = incoming.path.to_string_lossy().into_owned();
        let by_path: Option<Project> =
            self.fetch("SELECT payload FROM projects WHERE path=?1", &path)?;
        let existing = if by_path.is_some() {
            by_path
        } else {
            // Inodes can be reused after a deletion. Never implicitly relocate an old record.
            self.fetch::<Project>(
                "SELECT payload FROM projects WHERE identity=?1",
                &incoming.identity,
            )?
            .filter(|old| old.path.is_dir() && core::identity(&old.path) == incoming.identity)
        };
        if let Some(mut p) = existing {
            if ai && p.ignored {
                return Err(Fault::denied());
            }
            if p.identity != incoming.identity {
                self.clear_trust(&p.project_id)?;
            }
            p.identity = incoming.identity;
            p.name = incoming.name;
            p.stacks = incoming.stacks;
            p.description = incoming.description;
            p.modified_at = incoming.modified_at;
            p.missing = false;
            p.standalone |= incoming.standalone;
            p.hints = incoming.hints;
            if !p.manual_profiles {
                p.profiles = incoming.profiles;
            }
            incoming = p;
        }
        if let Some(summary) = summary.map(str::trim).filter(|s| !s.is_empty())
            && incoming.ai_summary != summary
        {
            incoming.proposed_summary = core::Redactor::default()
                .line(summary)
                .chars()
                .take(500)
                .collect();
        }
        self.save_project(&incoming)?;
        Ok(incoming)
    }
    pub fn register(&self, mut p: Project, summary: Option<&str>, ai: bool) -> Result<Project> {
        p.standalone = true;
        self.merge(p, summary, ai)
    }
    pub fn merge_scan(&mut self, projects: Vec<Project>, scan: &Scan) -> Result<bool> {
        let transaction = self.db.unchecked_transaction().map_err(storage)?;
        let rewatch = self.projects()?.iter().any(|p| {
            p.standalone && p.missing && projects.iter().any(|incoming| p.path == incoming.path)
        });
        let mut seen = HashSet::new();
        for p in projects {
            seen.insert(self.merge(p, None, false)?.project_id);
        }
        for mut old in self.projects()? {
            if !seen.contains(&old.project_id) {
                let invalid = !core::real_dir(&old.path).is_ok_and(|real| real == old.path);
                if old.missing != invalid {
                    self.clear_trust(&old.project_id)?;
                    old.missing = invalid;
                    self.save_project(&old)?;
                }
            }
        }
        self.set("scan", scan)?;
        transaction.commit().map_err(storage)?;
        self.scan = scan.clone();
        Ok(rewatch)
    }
    pub fn relocate(&self, id: &str, mut new: Project) -> Result<Project> {
        if self.active_for(id)? {
            return Err(Fault::invalid("请先停止当前项目"));
        }
        let old = self.project(id)?;
        let tx = self.db.unchecked_transaction().map_err(storage)?;
        if let Some(other) = self.fetch::<Project>(
            "SELECT payload FROM projects WHERE path=?1",
            &new.path.to_string_lossy(),
        )? && other.project_id != id
        {
            // A watcher may discover a move before the user chooses Relocate.
            // Only fold a pristine duplicate of the very same filesystem object.
            let in_use: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM runs WHERE project=?1)
                     OR EXISTS(SELECT 1 FROM trust WHERE project=?1)
                     OR EXISTS(SELECT 1 FROM audit WHERE json_extract(payload, '$.project')=?1)",
                    [&other.project_id],
                    |r| r.get(0),
                )
                .map_err(storage)?;
            if in_use
                || old.path.is_dir()
                || other.identity != new.identity
                || old.identity != new.identity
                || other.archived
                || other.ignored
                || other.favorite
                || other.manual_profiles
                || other.cover.is_some()
                || other.last_opened.is_some()
                || !other.note.is_empty()
                || !other.tags.is_empty()
                || !other.ai_summary.is_empty()
                || !other.proposed_summary.is_empty()
            {
                return Err(Fault::invalid(
                    "新目录已有独立项目记录，已保留两份数据。请选择原项目移动后的目录",
                ));
            }
            tx.execute("DELETE FROM projects WHERE id=?1", [&other.project_id])
                .map_err(storage)?;
        }
        new.project_id = id.into();
        new.standalone = true;
        new.ai_summary = old.ai_summary;
        new.proposed_summary = old.proposed_summary;
        new.note = old.note;
        new.favorite = old.favorite;
        new.archived = old.archived;
        new.cover = old.cover;
        new.last_opened = old.last_opened;
        new.tags = old.tags;
        if old.manual_profiles {
            new.manual_profiles = true;
            new.profiles = old.profiles;
        }
        self.clear_trust(id)?;
        self.save_project(&new)?;
        tx.commit().map_err(storage)?;
        Ok(new)
    }
    pub fn edit(&self, id: &str, patch: Patch) -> Result<Project> {
        let mut p = self.project(id)?;
        if let Some(note) = patch.note {
            p.note = note.chars().take(8192).collect()
        }
        if let Some(tags) = patch.tags {
            p.tags = tags
                .into_iter()
                .filter(|s| !s.is_empty())
                .take(30)
                .map(|s| s.chars().take(80).collect())
                .collect()
        }
        if let Some(favorite) = patch.favorite {
            p.favorite = favorite
        }
        if let Some(archived) = patch.archived {
            p.archived = archived
        }
        if let Some(ignored) = patch.ignored {
            if ignored && self.active_for(id)? {
                return Err(Fault::invalid("请先停止托管服务再移出列表"));
            }
            p.ignored = ignored;
            if ignored {
                self.clear_trust(id)?
            }
        }
        if let Some(accept) = patch.accept_summary {
            if accept && !p.proposed_summary.is_empty() {
                p.ai_summary = p.proposed_summary.clone()
            }
            p.proposed_summary.clear();
        }
        self.save_project(&p)?;
        Ok(p)
    }
    pub fn approved(&self, project: &str, profile: &str, fingerprint: &str) -> Result<bool> {
        self.db.query_row("SELECT EXISTS(SELECT 1 FROM trust WHERE project=?1 AND profile=?2 AND fingerprint=?3)",
            params![project,profile,fingerprint],|r|r.get(0)).map_err(storage)
    }
    pub fn allow(&self, project: &str, profile: &str, fingerprint: &str) -> Result<()> {
        self.db
            .execute(
                "INSERT OR REPLACE INTO trust VALUES (?1,?2,?3)",
                params![project, profile, fingerprint],
            )
            .map_err(storage)?;
        Ok(())
    }
    pub fn untrust(&self, id: &str, profile: &str) -> Result<()> {
        self.db
            .execute(
                "DELETE FROM trust WHERE project=?1 AND profile=?2",
                params![id, profile],
            )
            .map_err(storage)?;
        Ok(())
    }
    pub fn clear_trust(&self, id: &str) -> Result<()> {
        self.db
            .execute("DELETE FROM trust WHERE project=?1", [id])
            .map_err(storage)?;
        Ok(())
    }
    pub fn grant(&self, token: &str) -> Result<Grant> {
        if !self.setting::<bool>("mcp")? {
            return Err(Fault::denied());
        }
        self.fetch(
            "SELECT payload FROM grants WHERE secret_hash=?1",
            &digest(token),
        )?
        .ok_or_else(Fault::denied)
    }
    pub fn valid_grant(&self, id: &str) -> Result<bool> {
        Ok(self.setting::<bool>("mcp")?
            && self
                .db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM grants WHERE id=?1)",
                    [id],
                    |r| r.get(0),
                )
                .map_err(storage)?)
    }
    pub fn issue(&self, grant: &Grant, secret: &str) -> Result<()> {
        self.db
            .execute(
                "INSERT INTO grants VALUES (?1,?2,?3)",
                params![grant.grant_id, digest(secret), encode(grant)?],
            )
            .map_err(storage)?;
        Ok(())
    }
    pub fn revoke(&self, id: &str) -> Result<()> {
        self.db
            .execute("DELETE FROM grants WHERE id=?1", [id])
            .map_err(storage)?;
        Ok(())
    }
    pub fn audit(&self, item: Audit) -> Result<()> {
        self.db
            .execute("INSERT INTO audit VALUES (?1)", [encode(&item)?])
            .map_err(storage)?;
        self.db
            .execute(
                "DELETE FROM audit WHERE rowid <= (SELECT MAX(rowid) FROM audit)-2000",
                [],
            )
            .map_err(storage)?;
        Ok(())
    }
    pub fn runs(&self) -> Result<Vec<Run>> {
        self.rows("SELECT payload FROM runs WHERE rowid IN (SELECT MAX(rowid) FROM runs GROUP BY project,profile) ORDER BY rowid DESC")
    }
    pub fn active_for(&self, id: &str) -> Result<bool> {
        Ok(self
            .runs()?
            .iter()
            .any(|r| r.project_id == id && (r.state.active() || r.state == State::External)))
    }
    pub fn run(&self, id: &str) -> Result<Run> {
        self.fetch("SELECT payload FROM runs WHERE id=?1", id)?
            .ok_or_else(Fault::missing)
    }
    pub fn last_run(&self, id: &str, profile: Option<&str>) -> Result<Option<Run>> {
        self.db.query_row("SELECT payload FROM runs WHERE project=?1 AND (?2 IS NULL OR profile=?2) ORDER BY rowid DESC LIMIT 1",
            params![id,profile],|r|r.get(0)).optional().map_err(storage)?.map(decode).transpose()
    }
    pub fn save_run(&self, run: &Run) -> Result<()> {
        self.db.execute("INSERT INTO runs VALUES (?1,?2,?3,?4) ON CONFLICT(id) DO UPDATE SET payload=excluded.payload",
            params![run.run_id,run.project_id,run.profile,encode(run)?]).map_err(storage)?;
        Ok(())
    }
    pub fn listener<T: DeserializeOwned>(&self, id: &str) -> Result<Option<T>> {
        self.fetch("SELECT payload FROM listeners WHERE run_id=?1", id)
    }
    pub fn save_listener(&self, id: &str, identity: &impl Serialize) -> Result<()> {
        self.db
            .execute(
                "INSERT OR REPLACE INTO listeners VALUES (?1,?2)",
                params![id, encode(identity)?],
            )
            .map_err(storage)?;
        Ok(())
    }
}
