use super::{Fault, Request, Result, VERSION, digest};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

#[cfg(windows)]
#[path = "pipe.rs"]
mod pipe;
#[cfg(windows)]
use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient as ClientStream, NamedPipeServer as ServerStream,
};
#[cfg(unix)]
use tokio::net::{UnixListener, UnixStream as ClientStream, UnixStream as ServerStream};

const MAX_FRAME: usize = 32 * 1024 * 1024;

pub fn data_dir() -> io::Result<PathBuf> {
    if let Some(dir) = std::env::var_os("PROJECT_PEEK_HOME") {
        let path = PathBuf::from(dir);
        if path.is_absolute() {
            return Ok(path);
        }
        return Err(io::Error::other("PROJECT_PEEK_HOME 必须是绝对路径"));
    }
    directories::ProjectDirs::from("app", "ProjectPeek", "Project Peek")
        .map(|p| p.data_local_dir().to_owned())
        .ok_or_else(|| io::Error::other("无法定位当前用户数据目录"))
}

pub fn private_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)?;
        let meta = fs::symlink_metadata(path)?;
        // Never chmod a pre-existing directory supplied by an environment variable.
        if !meta.is_dir() || meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "请为 {} 指定仅当前用户可读写的独立目录 {}",
                    super::DISPLAY_NAME,
                    path.display()
                ),
            ));
        }
    }
    #[cfg(windows)]
    {
        pipe::private_dir(path)?;
    }
    Ok(())
}

pub fn write_private(path: &Path, content: &[u8]) -> io::Result<()> {
    use io::Write;
    let mut opts = fs::OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    f.write_all(content)?;
    f.sync_all()
}

pub fn sibling(name: &str) -> io::Result<PathBuf> {
    let path = std::env::current_exe()?.with_file_name(format!(
        "{}{}",
        name,
        std::env::consts::EXE_SUFFIX
    ));
    Ok(path)
}

pub fn credential_file(home: &Path, grant_id: &str) -> io::Result<PathBuf> {
    if !grant_id.starts_with("g_")
        || grant_id.len() != 34
        || !grant_id[2..].bytes().all(|c| c.is_ascii_hexdigit())
    {
        return Err(io::Error::other("接入编号无效"));
    }
    Ok(home.join("access").join(grant_id))
}

fn endpoint(home: &Path) -> PathBuf {
    #[cfg(unix)]
    {
        let path = home.join("peek.sock");
        if path.as_os_str().len() < 100 {
            return path;
        }
        // Darwin sockaddr_un.sun_path is limited to 104 bytes.
        PathBuf::from("/tmp")
            .join(format!(
                "peek-{}-{}",
                unsafe { libc::geteuid() },
                &digest(home.as_os_str().as_encoded_bytes())[..24]
            ))
            .join("peek.sock")
    }
    #[cfg(windows)]
    {
        PathBuf::from(format!(
            r"\\.\pipe\project-peek-{}",
            &digest(home.as_os_str().as_encoded_bytes())[..32]
        ))
    }
}

pub struct Listener {
    #[cfg(unix)]
    listener: UnixListener,
    #[cfg(windows)]
    listener: ServerStream,
    path: PathBuf,
}
impl Listener {
    /// The caller must already hold the per-user daemon lock.
    pub fn bind(home: &Path) -> io::Result<Self> {
        let path = endpoint(home);
        #[cfg(unix)]
        {
            use std::os::unix::fs::{FileTypeExt, PermissionsExt};
            private_dir(path.parent().unwrap())?;
            if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_socket()) {
                fs::remove_file(&path)?;
            }
            let listener = UnixListener::bind(&path)?;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
            Ok(Self { listener, path })
        }
        #[cfg(windows)]
        Ok(Self {
            listener: pipe::bind(&path, true)?,
            path,
        })
    }
    pub async fn accept(&mut self) -> io::Result<ServerStream> {
        #[cfg(unix)]
        {
            let (stream, _) = self.listener.accept().await?;
            check_peer(&stream)?;
            Ok(stream)
        }
        #[cfg(windows)]
        {
            self.listener.connect().await?;
            let next = pipe::bind(&self.path, false)?;
            Ok(std::mem::replace(&mut self.listener, next))
        }
    }
}
#[cfg(unix)]
impl Drop for Listener {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(unix)]
fn check_peer(stream: &ClientStream) -> io::Result<()> {
    if stream.peer_cred()?.uid() != unsafe { libc::geteuid() } {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "不是当前用户的连接",
        ));
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
pub struct Envelope {
    pub credential: String,
    pub request: Request,
}

async fn read<T: DeserializeOwned>(conn: &mut (impl AsyncRead + Unpin)) -> io::Result<T> {
    let n = conn.read_u32().await? as usize;
    if n > MAX_FRAME {
        return Err(io::Error::other("请求过大"));
    }
    let mut bytes = vec![0; n];
    conn.read_exact(&mut bytes).await?;
    serde_json::from_slice(&bytes).map_err(io::Error::other)
}
async fn send(conn: &mut (impl AsyncWrite + Unpin), msg: &impl Serialize) -> io::Result<()> {
    let bytes = serde_json::to_vec(msg)?;
    if bytes.len() > MAX_FRAME {
        return Err(io::Error::other("响应过大"));
    }
    conn.write_u32(bytes.len() as u32).await?;
    conn.write_all(&bytes).await?;
    conn.flush().await
}
pub async fn receive(stream: &mut ServerStream) -> io::Result<Envelope> {
    stream.write_u16(VERSION).await?;
    stream.flush().await?;
    if stream.read_u16().await? != VERSION {
        return Err(io::Error::other("协议版本不兼容"));
    }
    read(stream).await
}
pub async fn reply(stream: &mut ServerStream, result: Result<serde_json::Value>) -> io::Result<()> {
    send(stream, &result).await
}
async fn connect(home: &Path) -> io::Result<ClientStream> {
    #[cfg(unix)]
    {
        let s = ClientStream::connect(endpoint(home)).await?;
        check_peer(&s)?;
        Ok(s)
    }
    #[cfg(windows)]
    {
        let path = endpoint(home);
        for _ in 0..30 {
            match ClientOptions::new().open(&path) {
                Err(e) if e.raw_os_error() == Some(231) => {
                    tokio::time::sleep(Duration::from_millis(20)).await
                }
                result => return result,
            }
        }
        Err(io::Error::other("后台管道繁忙"))
    }
}

fn spawn_daemon() -> io::Result<()> {
    let mut cmd = std::process::Command::new(sibling("project-peek-daemon")?);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Separate the daemon from terminal hangups and adapter process groups.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() < 0 {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(())
                }
            });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x00000008 | 0x00000200);
    }
    let mut child = cmd.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[derive(Clone)]
pub struct Client {
    home: PathBuf,
    key_file: PathBuf,
}

impl Client {
    pub fn desktop() -> io::Result<Self> {
        let home = data_dir()?;
        Ok(Self {
            key_file: home.join("desktop.key"),
            home,
        })
    }
    pub fn adapter(grant_id: &str) -> io::Result<Self> {
        let home = data_dir()?;
        Ok(Self {
            key_file: credential_file(&home, grant_id)?,
            home,
        })
    }
    pub async fn call<T: DeserializeOwned>(&self, request: Request) -> Result<T> {
        let response = tokio::time::timeout(Duration::from_secs(35), self.exchange(request))
            .await
            .map_err(|_| Fault::transport("等待后台响应超时"))??;
        serde_json::from_value(response).map_err(|e| Fault::transport(e.to_string()))
    }
    async fn exchange(&self, request: Request) -> Result<serde_json::Value> {
        let fail = |e: io::Error| Fault::transport(e.to_string());
        let mut stream = match connect(&self.home).await {
            Ok(s) => s,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
                ) =>
            {
                spawn_daemon().map_err(fail)?;
                let mut connected = None;
                for _ in 0..100 {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    if let Ok(s) = connect(&self.home).await {
                        connected = Some(s);
                        break;
                    }
                }
                connected
                    .ok_or_else(|| Fault::transport("无法启动后台，详见数据目录中的 daemon.log"))?
            }
            Err(e) => return Err(fail(e)),
        };
        if stream.read_u16().await.map_err(fail)? != VERSION {
            return Err(Fault::new(
                "VERSION_MISMATCH",
                "后台协议与客户端版本不同",
                "退出旧后台后重新打开应用",
            ));
        }
        let credential = tokio::fs::read_to_string(&self.key_file)
            .await
            .map_err(|_| Fault::denied())?;
        stream.write_u16(VERSION).await.map_err(fail)?;
        send(
            &mut stream,
            &Envelope {
                credential,
                request,
            },
        )
        .await
        .map_err(fail)?;
        read::<Result<serde_json::Value>>(&mut stream)
            .await
            .map_err(fail)?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn credentials_are_not_paths() {
        assert!(credential_file(Path::new("/"), "../desktop.key").is_err());
        assert!(credential_file(Path::new("/"), &crate::id("g")).is_ok());
    }
    #[test]
    fn data_dir_and_credentials_are_private_across_reopens() {
        let path = std::env::temp_dir().join(crate::id("peek-private"));
        private_dir(&path).unwrap();
        private_dir(&path).unwrap();
        let file = path.join("test.key");
        write_private(&file, b"test").unwrap();
        assert!(write_private(&file, b"replace").is_err());
        assert!(private_dir(&file).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&file), 0o600);
            assert_eq!(mode(&path), 0o700);
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
            assert!(private_dir(&path).is_err());
            assert_eq!(mode(&path), 0o755);
        }
        fs::remove_file(&file).unwrap();
        fs::remove_dir(&path).unwrap();
    }
    #[tokio::test]
    async fn invalid_frame_size_is_rejected_before_allocation() {
        let payload = u32::MAX.to_be_bytes();
        assert!(read::<Envelope>(&mut payload.as_slice()).await.is_err());
    }
}
