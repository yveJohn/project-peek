//! Bounded log channels and per-project, per-service rotation. Do not buffer
//! unbounded lines, and never write the unredacted stream to disk.
use crate::store::storage;
use project_peek_core::Redactor;
use project_peek_protocol::{Fault, Result, Run, digest};
use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader},
    sync::mpsc,
};

const HALF: u64 = 5 * 1024 * 1024;
const MAX_LINE: u64 = 32 * 1024;
const MAX_TAIL: usize = 4 * 1024 * 1024;

#[derive(Clone)]
pub struct Logs {
    dir: PathBuf,
    lock: Arc<Mutex<()>>,
}

impl Logs {
    pub fn new(dir: PathBuf) -> Result<Self> {
        project_peek_protocol::private_dir(&dir).map_err(storage)?;
        Ok(Self {
            dir,
            lock: Arc::default(),
        })
    }
    fn path(&self, run: &Run, service: &str) -> Result<PathBuf> {
        if !run.services.iter().any(|s| s.name == service) {
            return Err(Fault::missing());
        }
        Ok(self.dir.join(format!(
            "{}.log",
            digest(format!("{}:{service}", run.project_id))
        )))
    }
    pub fn stream(
        &self,
        run: &Run,
        service: &str,
        redactor: Redactor,
    ) -> Result<mpsc::Sender<String>> {
        let path = self.path(run, service)?;
        let id = run.run_id.clone();
        let lock = self.lock.clone();
        let (tx, mut rx) = mpsc::channel::<String>(256);
        tokio::task::spawn_blocking(move || {
            while let Some(mut line) = rx.blocking_recv() {
                let mut batch = String::new();
                loop {
                    batch.push_str(&id);
                    batch.push('\t');
                    batch.push_str(&redactor.line(&line));
                    batch.push('\n');
                    if batch.len() >= 128 * 1024 {
                        break;
                    }
                    if let Ok(next) = rx.try_recv() {
                        line = next
                    } else {
                        break;
                    }
                }
                let _guard = lock.lock().expect("log lock");
                if let Err(e) = append(&path, &batch, HALF) {
                    eprintln!("log write: {e}");
                }
            }
        });
        Ok(tx)
    }
    pub fn tail(&self, run: &Run, service: &str, count: usize) -> Result<Vec<String>> {
        let path = self.path(run, service)?;
        let _guard = self.lock.lock().map_err(storage)?;
        let mut result = vec![];
        let mut size = 0;
        let prefix = format!("{}\t", run.run_id);
        for file in [path.clone(), path.with_extension("previous")] {
            if !file.exists() {
                continue;
            }
            let mut f = fs::File::open(file).map_err(storage)?;
            let mut end = f.metadata().map_err(storage)?.len();
            let mut pending = Vec::new();
            while end > 0 {
                let start = end.saturating_sub(65536);
                f.seek(SeekFrom::Start(start)).map_err(storage)?;
                let mut buf = vec![0; (end - start) as usize];
                f.read_exact(&mut buf).map_err(storage)?;
                buf.append(&mut pending);
                let cut = if start == 0 {
                    0
                } else {
                    buf.iter()
                        .position(|&c| c == b'\n')
                        .map_or(buf.len(), |i| i + 1)
                };
                for line in String::from_utf8_lossy(&buf[cut..]).lines().rev() {
                    if let Some(line) = line.strip_prefix(&prefix) {
                        size += line.len();
                        if size > MAX_TAIL || result.len() == count {
                            result.reverse();
                            return Ok(result);
                        }
                        result.push(line.to_owned());
                    }
                }
                pending = buf[..cut].to_vec();
                end = start;
            }
        }
        result.reverse();
        Ok(result)
    }
    pub fn clear(&self, run: &Run, service: &str) -> Result<()> {
        let path = self.path(run, service)?;
        let _guard = self.lock.lock().map_err(storage)?;
        let prefix = format!("{}\t", run.run_id);
        for file in [path.clone(), path.with_extension("previous")] {
            if !file.exists() {
                continue;
            }
            let rows = fs::read_to_string(&file).map_err(storage)?;
            let other = rows
                .split_inclusive('\n')
                .filter(|s| !s.starts_with(&prefix))
                .collect::<String>();
            fs::write(file, other).map_err(storage)?;
        }
        Ok(())
    }
}
fn append(path: &Path, batch: &str, half: u64) -> std::io::Result<()> {
    if let Ok(meta) = path.metadata()
        && meta.len() + batch.len() as u64 > half
    {
        fs::rename(path, path.with_extension("previous"))?;
    }
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(batch.as_bytes())
}

pub async fn capture(pipe: impl AsyncRead + Unpin, tx: mpsc::Sender<String>) {
    let mut reader = BufReader::new(pipe);
    let mut bytes = Vec::new();
    let mut too_long = false;
    loop {
        bytes.clear();
        match (&mut reader)
            .take(MAX_LINE)
            .read_until(b'\n', &mut bytes)
            .await
        {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let was_long = too_long;
                too_long = n as u64 == MAX_LINE && !bytes.ends_with(b"\n");
                if was_long {
                    continue;
                }
                let text = if too_long {
                    "[过长日志行已省略]".to_string()
                } else {
                    String::from_utf8_lossy(&bytes)
                        .trim_end_matches(['\r', '\n'])
                        .to_owned()
                };
                if tx.send(text).await.is_err() {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use project_peek_protocol::Instance;
    #[test]
    fn rotation_and_run_filter_bound_scope() {
        let home = tempfile::tempdir().unwrap();
        let log = Logs::new(home.path().join("logs")).unwrap();
        let mut run = Run {
            run_id: "r1".into(),
            services: vec![Instance {
                name: "web".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let path = log.path(&run, "web").unwrap();
        append(&path, "r1\tone\nr1\ttwo\n", 18).unwrap();
        append(&path, "r2\ttest\nr1\tthree\n", 18).unwrap();
        assert_eq!(log.tail(&run, "web", 2).unwrap(), ["two", "three"]);
        log.clear(&run, "web").unwrap();
        assert!(log.tail(&run, "web", 5).unwrap().is_empty());
        run.run_id = "r2".into();
        assert_eq!(log.tail(&run, "web", 5).unwrap(), ["test"]);
        assert!(log.path(&run, "../x").is_err());
    }
}
