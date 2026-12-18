//! Use an explicit per-user DACL. A default Windows pipe may grant read access to Everyone.
use std::{
    fs, io,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::Path,
    ptr::null_mut,
};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, LocalFree},
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            GetNamedSecurityInfoW, SE_FILE_OBJECT,
        },
        *,
    },
    Storage::FileSystem::{CreateDirectoryW, FILE_ATTRIBUTE_REPARSE_POINT},
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

struct Descriptor(PSECURITY_DESCRIPTOR);
impl Drop for Descriptor {
    fn drop(&mut self) {
        unsafe {
            LocalFree(self.0);
        }
    }
}

fn descriptor() -> io::Result<Descriptor> {
    // TOKEN_USER and its SID fit in this aligned buffer (SECURITY_MAX_SID_SIZE = 68).
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut buf = [0u64; 64];
        let mut size = 0;
        let ok = GetTokenInformation(
            token,
            TokenUser,
            buf.as_mut_ptr().cast(),
            size_of_val(&buf) as u32,
            &mut size,
        );
        let error = io::Error::last_os_error();
        CloseHandle(token);
        if ok == 0 {
            return Err(error);
        }
        let sid = (*(buf.as_ptr().cast::<TOKEN_USER>())).User.Sid;
        let mut text = null_mut();
        if ConvertSidToStringSidW(sid, &mut text) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut len = 0;
        while *text.add(len) != 0 {
            len += 1
        }
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        let acl: Vec<_> = format!("O:{sid}D:P(A;OICI;GA;;;{sid})\0")
            .encode_utf16()
            .collect();
        let mut sd = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            acl.as_ptr(),
            1,
            &mut sd,
            null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Descriptor(sd))
    }
}

/// Supply the ACL at creation time. Never write a DACL onto an existing
/// directory, especially one chosen via PROJECT_PEEK_HOME.
pub fn private_dir(path: &Path) -> io::Result<()> {
    let denied = || {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "请选择仅当前用户可读写的独立数据目录，或指定新的目录 {}",
                path.display()
            ),
        )
    };
    let parent = path.parent().ok_or_else(denied)?;
    fs::create_dir_all(parent)?;
    let sd = descriptor()?;
    let name: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let attrs = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: 0,
    };
    if unsafe { CreateDirectoryW(name.as_ptr(), &attrs) } == 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(ERROR_ALREADY_EXISTS as i32) {
            return Err(error);
        }
    }
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(denied());
    }
    // Both SID pointers and the ACE are borrowed from the respective kernel
    // security descriptors. Keep their backing allocations alive until compared.
    unsafe {
        let (mut owner, mut acl, mut actual) = (null_mut(), null_mut(), null_mut());
        let err = GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut acl,
            null_mut(),
            &mut actual,
        );
        if err != 0 {
            return Err(io::Error::from_raw_os_error(err as i32));
        }
        let actual = Descriptor(actual);
        let (mut expected, mut defaulted, mut control, mut revision) = (null_mut(), 0, 0, 0);
        let mut ace = null_mut();
        if owner.is_null()
            || acl.is_null()
            || (*acl).AceCount != 1
            || GetSecurityDescriptorOwner(sd.0, &mut expected, &mut defaulted) == 0
            || expected.is_null()
            || EqualSid(expected, owner) == 0
            || GetSecurityDescriptorControl(actual.0, &mut control, &mut revision) == 0
            || control & SE_DACL_PROTECTED == 0
            || GetAce(acl, 0, &mut ace) == 0
        {
            return Err(denied());
        }
        let ace = ace.cast::<ACCESS_ALLOWED_ACE>();
        let inherit = (OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE) as u8;
        if (*ace).Header.AceType != 0 // ACCESS_ALLOWED_ACE_TYPE
            || (*ace).Header.AceFlags & inherit != inherit
            || EqualSid(expected, (&raw mut (*ace).SidStart).cast()) == 0
        {
            return Err(denied());
        }
    }
    Ok(())
}

pub fn bind(path: &Path, first: bool) -> io::Result<NamedPipeServer> {
    let sd = descriptor()?;
    let mut attrs = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: 0,
    };
    // The kernel copies the descriptor before this call returns.
    unsafe {
        ServerOptions::new()
            .reject_remote_clients(true)
            .first_pipe_instance(first)
            .create_with_security_attributes_raw(
                path,
                (&mut attrs as *mut SECURITY_ATTRIBUTES).cast(),
            )
    }
}
