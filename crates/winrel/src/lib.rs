//! Handle-relative directory operations on Windows: create, rename and remove
//! a single named entry relative to an already-open directory handle, never
//! by path. These exist because cap-primitives (under cap-std) builds full
//! paths for exactly these operations by stripping the extended prefix from
//! the handle's final path, which produces an invalid `\UNC\…` path for
//! network-share roots — so confined writes under a share cannot use them.
//! Everything here is keyed on the parent handle, so a pathname swap raced
//! against the call cannot redirect the operation outside that directory.
//!
//! This crate is the workspace's one quarantined `unsafe` surface: the
//! workspace lints forbid `unsafe_code`, so it opts back to `deny` in its
//! manifest and allows it only for the three entry points below. Callers pass
//! raw handles obtained from their own directory/file handles and keep those
//! owners alive for the call; names are single path components chosen by the
//! caller (the engine passes names from an authorized, confined path).

#![allow(unsafe_code)]

use std::ffi::{OsStr, c_void};
use std::io;

/// A raw Windows handle (`HANDLE`), as obtained from `AsRawHandle`.
pub type RawHandle = *mut c_void;

/// Create the directory `name` inside the folder behind `parent`.
///
/// # Errors
/// The OS error when the creation fails (already exists, not permitted, …).
#[cfg(windows)]
pub fn create_dir_relative(parent: RawHandle, name: &OsStr) -> io::Result<()> {
    imp::create_dir_relative(parent, name)
}

/// Move the open file `file` to `new_name` inside the folder behind `parent`,
/// replacing an existing entry of that name there.
///
/// # Errors
/// The OS error when the rename fails.
#[cfg(windows)]
pub fn rename_relative(file: RawHandle, parent: RawHandle, new_name: &OsStr) -> io::Result<()> {
    imp::rename_relative(file, parent, new_name)
}

/// Remove the (empty) directory `name` inside the folder behind `parent` by
/// opening it relative to `parent` with delete-on-close semantics.
///
/// # Errors
/// The OS error when the removal fails (not empty, not present, …).
#[cfg(windows)]
pub fn remove_dir_relative(parent: RawHandle, name: &OsStr) -> io::Result<()> {
    imp::remove_dir_relative(parent, name)
}

#[cfg(all(windows, test))]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::os::windows::io::AsRawHandle;

    fn open_dir(path: &std::path::Path) -> std::fs::File {
        // FILE_FLAG_BACKUP_SEMANTICS: opening a directory at all needs it.
        let mut opts = std::fs::OpenOptions::new();
        opts.read(true).custom_flags(0x0200_0000);
        opts.open(path).unwrap()
    }

    #[test]
    fn relative_mkdir_rename_and_remove_dir() {
        let base = std::env::temp_dir().join(format!("figcraft-winrel-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let parent = open_dir(&base);

        create_dir_relative(parent.as_raw_handle(), OsStr::new("sub")).expect("relative mkdir");
        assert!(base.join("sub").is_dir(), "mkdir created the folder");

        std::fs::write(base.join("sub/f.txt"), b"x").unwrap();
        let mut sub_opts = std::fs::OpenOptions::new();
        sub_opts.read(true).custom_flags(0x0200_0000).access_mode(0x0001_0000 | 0x8000_0000);
        let sub = sub_opts.open(base.join("sub")).unwrap();
        let mut opts = std::fs::OpenOptions::new();
        // DELETE (0x0001_0000) | GENERIC_READ (0x8000_0000): rename by handle needs DELETE.
        opts.access_mode(0x0001_0000 | 0x8000_0000);
        let f = opts.open(base.join("sub/f.txt")).unwrap();
        rename_relative(f.as_raw_handle(), sub.as_raw_handle(), OsStr::new("g.txt")).expect("relative rename");
        assert!(base.join("sub/g.txt").is_file(), "rename moved the file inside the same folder");
        drop(f);

        std::fs::remove_file(base.join("sub/g.txt")).unwrap();
        remove_dir_relative(parent.as_raw_handle(), OsStr::new("sub")).expect("relative rmdir");
        // Delete-on-close completes when the last handle to the folder drops.
        drop(sub);
        assert!(!base.join("sub").exists(), "rmdir removed the folder");

        drop(parent);
        let _ = std::fs::remove_dir_all(&base);
    }
}

#[cfg(not(windows))]
pub fn create_dir_relative(_parent: RawHandle, _name: &OsStr) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "handle-relative directory creation is Windows-only"))
}

#[cfg(not(windows))]
pub fn rename_relative(_file: RawHandle, _parent: RawHandle, _new_name: &OsStr) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "handle-relative rename is Windows-only"))
}

#[cfg(not(windows))]
pub fn remove_dir_relative(_parent: RawHandle, _name: &OsStr) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "handle-relative directory removal is Windows-only"))
}

#[cfg(windows)]
mod imp {
    use super::RawHandle;
    use std::ffi::{OsStr, c_void};
    use std::io;
    use std::mem;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
    use windows_sys::Wdk::Storage::FileSystem::{
        FILE_CREATE, FILE_DELETE_ON_CLOSE, FILE_DIRECTORY_FILE, FILE_OPEN, FILE_SYNCHRONOUS_IO_NONALERT, NtCreateFile, NtSetInformationFile,
    };
    use windows_sys::Win32::Foundation::{
        CloseHandle, HANDLE, INVALID_HANDLE_VALUE, OBJ_CASE_INSENSITIVE, RtlNtStatusToDosError, STATUS_SUCCESS, UNICODE_STRING,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileRenameInfo, SYNCHRONIZE, SetFileInformationByHandle,
    };
    use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

    fn wide_name(name: &OsStr) -> io::Result<Vec<u16>> {
        let wide: Vec<u16> = name.encode_wide().collect();
        u16::try_from(wide.len() * mem::size_of::<u16>()).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "folder name too long"))?;
        Ok(wide)
    }

    fn nt_error(status: i32) -> io::Error {
        // SAFETY: RtlNtStatusToDosError is a pure NTSTATUS -> Win32 code mapping.
        let code = unsafe { RtlNtStatusToDosError(status) };
        io::Error::from_raw_os_error(code as i32)
    }

    pub(super) fn create_dir_relative(parent: RawHandle, name: &OsStr) -> io::Result<()> {
        let wide = wide_name(name)?;
        let byte_len = (wide.len() * mem::size_of::<u16>()) as u16;
        let mut uname = UNICODE_STRING { Length: byte_len, MaximumLength: byte_len, Buffer: wide.as_ptr() as *mut u16 };
        let mut attrs: OBJECT_ATTRIBUTES = unsafe { mem::zeroed() };
        attrs.Length = mem::size_of::<OBJECT_ATTRIBUTES>() as u32;
        attrs.RootDirectory = parent as HANDLE;
        attrs.ObjectName = &mut uname;
        attrs.Attributes = OBJ_CASE_INSENSITIVE as u32;
        let mut iosb: IO_STATUS_BLOCK = unsafe { mem::zeroed() };
        let mut handle: HANDLE = INVALID_HANDLE_VALUE;
        // SAFETY: the parent handle and the name buffer outlive the call (the
        // caller owns the parent directory and `wide` lives until it returns);
        // ObjectAttributes/IoStatusBlock point at the stack values above.
        let status = unsafe {
            NtCreateFile(
                &mut handle,
                FILE_READ_ATTRIBUTES | SYNCHRONIZE,
                &attrs,
                &mut iosb,
                std::ptr::null_mut(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                FILE_CREATE,
                FILE_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT,
                std::ptr::null_mut(),
                0,
            )
        };
        if status != STATUS_SUCCESS {
            return Err(nt_error(status));
        }
        // SAFETY: a successful NtCreateFile returned a valid handle we own.
        unsafe {
            CloseHandle(handle);
        }
        Ok(())
    }

    pub(super) fn rename_relative(file: RawHandle, parent: RawHandle, new_name: &OsStr) -> io::Result<()> {
        let wide: Vec<u16> = new_name.encode_wide().collect();
        // FILE_RENAME_INFO by hand: BOOLEAN ReplaceIfExists, padding,
        // HANDLE RootDirectory, ULONG FileNameLength, WCHAR FileName[].
        let mut buf = vec![0u8; 20 + wide.len() * mem::size_of::<u16>()];
        buf[0] = 1; // ReplaceIfExists = TRUE
        // SAFETY: the offsets are the documented FILE_RENAME_INFO layout and
        // the buffer is sized for the name; both handles are owned by callers.
        unsafe {
            std::ptr::write(buf.as_mut_ptr().add(8) as *mut HANDLE, parent as HANDLE);
            std::ptr::write(buf.as_mut_ptr().add(16) as *mut u32, (wide.len() * mem::size_of::<u16>()) as u32);
            std::ptr::copy_nonoverlapping(wide.as_ptr(), buf.as_mut_ptr().add(20) as *mut u16, wide.len());
            let mut iosb: IO_STATUS_BLOCK = mem::zeroed();
            // NT FileRenameInformation is class 10 in the NT namespace
            // (FileRenameInfo=3 is the FILE_INFO_BY_HANDLE_CLASS value, which
            // only SetFileInformationByHandle translates).
            let status = NtSetInformationFile(file as HANDLE, &mut iosb, buf.as_ptr().cast(), buf.len() as u32, 10);
            if status != STATUS_SUCCESS {
                return Err(nt_error(status));
            }
        }
        Ok(())
    }

    pub(super) fn remove_dir_relative(parent: RawHandle, name: &OsStr) -> io::Result<()> {
        let wide = wide_name(name)?;
        let byte_len = (wide.len() * mem::size_of::<u16>()) as u16;
        let mut uname = UNICODE_STRING { Length: byte_len, MaximumLength: byte_len, Buffer: wide.as_ptr() as *mut u16 };
        let mut attrs: OBJECT_ATTRIBUTES = unsafe { mem::zeroed() };
        attrs.Length = mem::size_of::<OBJECT_ATTRIBUTES>() as u32;
        attrs.RootDirectory = parent as HANDLE;
        attrs.ObjectName = &mut uname;
        attrs.Attributes = OBJ_CASE_INSENSITIVE as u32;
        let mut iosb: IO_STATUS_BLOCK = unsafe { mem::zeroed() };
        let mut handle: HANDLE = INVALID_HANDLE_VALUE;
        // SAFETY: as in create_dir_relative; FILE_DELETE_ON_CLOSE marks the
        // directory for deletion when the handle we then close is released.
        let status = unsafe {
            NtCreateFile(
                &mut handle,
                DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
                &attrs,
                &mut iosb,
                std::ptr::null_mut(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                FILE_OPEN,
                FILE_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT | FILE_DELETE_ON_CLOSE,
                std::ptr::null_mut(),
                0,
            )
        };
        if status != STATUS_SUCCESS {
            return Err(nt_error(status));
        }
        // SAFETY: a successful NtCreateFile returned a valid handle we own;
        // closing it performs the marked deletion.
        unsafe {
            CloseHandle(handle);
        }
        Ok(())
    }
}
