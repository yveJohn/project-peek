use project_peek_protocol::{Fault, Result};
use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Component, Path, PathBuf},
};

pub fn link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.is_symlink()
}

pub fn real_dir(input: &Path) -> Result<PathBuf> {
    if !input.is_absolute() {
        return Err(Fault::invalid("请选择绝对目录"));
    }
    let path = dunce::canonicalize(input).map_err(|_| {
        Fault::new(
            "PATH_MISSING",
            "无法访问所选目录",
            "检查目录权限，或在项目详情中重新定位",
        )
    })?;
    if !path.is_dir() || path.to_str().is_none() {
        return Err(Fault::invalid("需要有效的项目目录"));
    }
    Ok(path)
}

pub fn identity(path: &Path) -> String {
    let mut hash = DefaultHasher::new();
    if let Ok(h) = same_file::Handle::from_path(path) {
        h.hash(&mut hash);
        return format!("fs:{:016x}", hash.finish());
    }
    format!("path:{}", path.to_string_lossy())
}

/// Validate both at registration and immediately before a privileged action. A root
/// that has itself been replaced by a link cannot delegate its original permission.
pub fn authorized(roots: &[PathBuf], input: &Path) -> Result<PathBuf> {
    let real = real_dir(input).map_err(|_| Fault::outside())?;
    roots
        .iter()
        .any(|r| real.starts_with(r) && real_dir(r).is_ok_and(|current| current == *r))
        .then_some(real)
        .ok_or_else(Fault::outside)
}

pub fn work_dir(root: &Path, relative: &Path) -> Result<PathBuf> {
    if relative.as_os_str().is_empty()
        || relative
            .components()
            .any(|p| !matches!(p, Component::CurDir | Component::Normal(_)))
    {
        return Err(Fault::outside());
    }
    let cwd = real_dir(&root.join(relative))?;
    if !cwd.starts_with(root) {
        return Err(Fault::outside());
    }
    Ok(cwd)
}

pub fn skipped(name: &str) -> bool {
    matches!(
        name,
        ".git"
            | ".svn"
            | ".hg"
            | "node_modules"
            | "bower_components"
            | "vendor"
            | "target"
            | "dist"
            | "build"
            | "out"
            | ".venv"
            | "venv"
            | "__pycache__"
            | ".pytest_cache"
            | ".mypy_cache"
            | ".ruff_cache"
            | ".playwright-cli"
            | ".parcel-cache"
            | ".svelte-kit"
            | ".vite"
            | ".tox"
            | ".pnpm"
            | ".cache"
            | ".cargo"
            | ".tools"
            | ".local"
            | ".rustup"
            | ".turbo"
            | ".next"
            | ".nuxt"
            | ".gradle"
            | ".idea"
            | ".vscode"
            | ".pnpm-store"
            | ".yarn"
            | ".DS_Store"
            | ".Trash"
            | ".Trashes"
            | ".Spotlight-V100"
            | ".fseventsd"
            | ".TemporaryItems"
            | "System Volume Information"
            | "$RECYCLE.BIN"
            | "Windows"
            | "Program Files"
            | "Program Files (x86)"
            | "System"
            | "Library"
            | "Applications"
    )
}
