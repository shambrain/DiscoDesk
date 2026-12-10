//! Windows named-pipe transport.
//!
//! # Security
//!
//! The **default** DACL for a Windows named pipe grants read access to
//! `Everyone`. That is unacceptable for DiscoDesk, so the pipe is always
//! created with an explicit security descriptor built from this SDDL string:
//!
//! ```text
//! D:P(A;;GA;;;OW)(A;;GA;;;SY)
//! ```
//!
//! * `D:P` — a protected DACL: the descriptor's own DACL is authoritative and
//!   is not merged with the parent's.
//! * `(A;;GA;;;OW)` — generic all to `OWNER RIGHTS`, i.e. the principal that
//!   created the pipe.
//! * `(A;;GA;;;SY)` — generic all to `LOCAL SYSTEM`.
//!
//! There is deliberately **no** `WD` (`Everyone`), `BU` (`BUILTIN\Users`) or
//! `AN` (`Anonymous`) ACE, so no other principal can open the pipe.
//!
//! `PIPE_REJECT_REMOTE_CLIENTS` is set so that a client on another machine
//! cannot connect even if the ACL were somehow permissive.
//!
//! The pipe name is derived from the current user's SID so that two users on
//! the same machine never collide, and a per-process suffix is appended so
//! that two engine instances owned by the same user do not collide either.
//!
//! # Threading
//!
//! `HANDLE` is a raw pointer, so the streams here are not automatically
//! `Send`. Both [`WindowsListener`] and [`WindowsStream`] carry an explicit
//! `unsafe impl Send`; the invariant that makes it sound is documented at each
//! impl.

use std::ffi::c_void;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL,
    INVALID_HANDLE_VALUE, LocalFree, WIN32_ERROR,
};
use windows::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertSidToStringSidW,
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
    SE_FILE_OBJECT,
};
use windows::Win32::Security::{
    DACL_SECURITY_INFORMATION, GetTokenInformation, PROTECTED_DACL_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_MODE,
    OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, NAMED_PIPE_MODE, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, WaitNamedPipeW,
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId, OpenProcessToken};
use windows::core::{PCWSTR, PWSTR};

use crate::error::{IpcError, IpcResult};
use crate::frame::{self, FRAME_HEADER_BYTES, Frame};
use crate::transport::{Listener, Transport};

/// The SDDL used for every DiscoDesk named pipe.
///
/// Owned by the engine process that creates the pipe. The creator becomes the
/// owner of the object, and `OWNER RIGHTS` resolves to that owner.
pub const PIPE_SDDL: &str = "D:P(A;;GA;;;OW)(A;;GA;;;SY)";

/// The prefix of every DiscoDesk named pipe.
pub const PIPE_PREFIX: &str = r"\\.\pipe\discodesk-engine";

/// The size of the pipe's OS-level buffers. Large enough for a maximum frame,
/// small enough to bound the kernel memory a client can pin.
const PIPE_BUFFER_BYTES: u32 = 64 * 1024;

/// The maximum number of simultaneously existing instances of one pipe name.
///
/// Two is the smallest bound that lets the accept loop work: one instance that
/// is currently connected and being served, plus one pending instance that the
/// next client can attach to. It is deliberately **not**
/// `PIPE_UNLIMITED_INSTANCES`, so a peer cannot make the engine pin unbounded
/// kernel pipe memory.
const PIPE_MAX_INSTANCES: u32 = 2;

/// The pipe mode: byte-typed, byte read mode, blocking, local clients only.
///
/// `NAMED_PIPE_MODE` is a newtype over `u32`; the flags are combined through
/// the raw values so that the intent is explicit and so this stays a `const`.
const fn pipe_mode() -> NAMED_PIPE_MODE {
    NAMED_PIPE_MODE(
        PIPE_TYPE_BYTE.0 | PIPE_READMODE_BYTE.0 | PIPE_WAIT.0 | PIPE_REJECT_REMOTE_CLIENTS.0,
    )
}

/// The access mask a client asks for when opening the pipe.
///
/// `CreateFileW` takes a plain `u32` for `dwDesiredAccess` in this version of
/// the `windows` crate, so the `FILE_ACCESS_RIGHTS` flags are combined here.
const fn client_access() -> u32 {
    FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0
}

/// Extracts the Win32 error code from a `windows::core::Error`.
///
/// Win32 failures reach Rust as `HRESULT`s of the shape `0x8007_0000 | code`
/// (the `HRESULT_FROM_WIN32` encoding). Anything from another facility has no
/// Win32 meaning here, so it maps to `None`.
fn win32_error_code(error: &windows::core::Error) -> Option<u32> {
    let raw = error.code().0 as u32;
    if raw & 0xFFFF_0000 == 0x8007_0000 {
        Some(raw & 0xFFFF)
    } else {
        None
    }
}

/// Whether `error` is the given Win32 error.
fn is_win32_error(error: &windows::core::Error, expected: WIN32_ERROR) -> bool {
    win32_error_code(error) == Some(expected.0)
}

/// An owned Windows HANDLE that is closed exactly once.
#[derive(Debug)]
struct OwnedHandle(HANDLE);

impl OwnedHandle {
    /// Takes ownership of `handle`, rejecting the two "no handle" sentinels.
    ///
    /// `CreateNamedPipeW` reports failure as `INVALID_HANDLE_VALUE` (`-1`)
    /// while other Win32 APIs use `NULL`, so both are checked explicitly
    /// instead of relying on `HANDLE::is_invalid`, which only tests for null.
    fn new(handle: HANDLE) -> Option<Self> {
        if handle.0.is_null() || handle == INVALID_HANDLE_VALUE {
            None
        } else {
            Some(Self(handle))
        }
    }

    /// An empty slot that owns no live handle.
    ///
    /// Used by the accept loop while a connected instance is being moved out
    /// of the listener. `Drop` still calls `CloseHandle`, which simply fails
    /// on a sentinel value; the failure is ignored.
    fn empty() -> Self {
        Self(INVALID_HANDLE_VALUE)
    }

    /// Whether this slot holds a live handle.
    fn is_empty(&self) -> bool {
        self.0.0.is_null() || self.0 == INVALID_HANDLE_VALUE
    }

    /// The raw handle.
    fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a handle this type owns exclusively and it is
        // dropped exactly once, because `OwnedHandle` is not `Copy` and the
        // handle is never handed out by value. Closing a sentinel value fails
        // harmlessly and the result is deliberately ignored.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// A security descriptor allocated by
/// [`ConvertStringSecurityDescriptorToSecurityDescriptorW`], together with the
/// `SECURITY_ATTRIBUTES` wrapper `CreateNamedPipeW` requires.
///
/// The API allocates the descriptor with `LocalAlloc`, so it must be released
/// with `LocalFree`. This type does that exactly once.
struct OwnedSecurityDescriptor {
    /// The `LocalAlloc`-ed descriptor block.
    descriptor: PSECURITY_DESCRIPTOR,
    /// The attributes structure handed to `CreateNamedPipeW`.
    ///
    /// Its `lpSecurityDescriptor` points at the heap block above, **not** at
    /// this struct, so the pointer stays valid if `Self` is moved.
    attributes: SECURITY_ATTRIBUTES,
}

impl OwnedSecurityDescriptor {
    /// Builds a descriptor and its attributes from an SDDL string.
    ///
    /// The returned value owns its own allocation and releases it in `Drop`.
    fn from_sddl(sddl: &str) -> IpcResult<Self> {
        let wide = to_wide(sddl);

        let mut descriptor = PSECURITY_DESCRIPTOR(std::ptr::null_mut());

        // SAFETY:
        // * `wide` is a valid NUL-terminated UTF-16 string that outlives the
        //   call, and `PCWSTR` borrows it for the duration of the call only.
        // * `descriptor` is a valid out-pointer that is only read after this
        //   call reports success.
        // * On failure the function does not write to `descriptor`, and the
        //   error branch returns without freeing anything.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(wide.as_ptr()),
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )
        }
        .map_err(|err| {
            IpcError::Platform(format!(
                "could not build the pipe security descriptor: {err}"
            ))
        })?;

        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: false.into(),
        };

        Ok(Self {
            descriptor,
            attributes,
        })
    }

    /// The pointer handed to `CreateNamedPipeW`'s `lpSecurityAttributes`.
    ///
    /// The returned pointer is valid for as long as `&self` is borrowed and
    /// `self` is not moved, which is the case for every call site here.
    fn as_attributes_ptr(&self) -> *const SECURITY_ATTRIBUTES {
        &self.attributes
    }
}

impl Drop for OwnedSecurityDescriptor {
    fn drop(&mut self) {
        // SAFETY: `self.descriptor` was produced by
        // `ConvertStringSecurityDescriptorToSecurityDescriptorW`, which
        // allocates with `LocalAlloc`. `LocalFree` is the matching deallocator
        // and is called exactly once because this type is not `Copy`.
        let _ = unsafe { LocalFree(Some(HLOCAL(self.descriptor.0.cast::<c_void>()))) };
    }
}

/// Converts a Rust string into a NUL-terminated UTF-16 buffer.
fn to_wide(value: &str) -> Vec<u16> {
    let mut wide: Vec<u16> = value.encode_utf16().collect();
    wide.push(0);
    wide
}

/// Strips every character that is not alphanumeric or a hyphen.
///
/// Pipe names live in a path-like namespace, so any component taken from
/// caller-controlled data is sanitised before it is interpolated. A backslash
/// in a suffix could otherwise redirect the endpoint at a different pipe.
fn sanitize_component(value: &str) -> String {
    value
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect()
}

/// Returns the SID string of the current process token's user.
///
/// This is the authoritative source for "who am I" on Windows. The SID is
/// read from the process token rather than guessed from a name, so it is
/// correct for domain, local and Azure AD accounts alike.
///
/// The SID is used to derive a per-user endpoint name, so that two accounts
/// on one machine never share an IPC endpoint.
pub fn current_user_sid() -> IpcResult<String> {
    let mut token = HANDLE::default();

    // SAFETY:
    // * `GetCurrentProcess` returns a pseudo-handle for the calling process
    //   that is always valid and must not be closed. It is consumed
    //   immediately by `OpenProcessToken` and never stored.
    // * `token` is a valid out-pointer for a `HANDLE` and is only read after
    //   the call reports success.
    unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).map_err(|err| {
            IpcError::Platform(format!("could not open the process token: {err}"))
        })?;
    }

    let token = OwnedHandle::new(token)
        .ok_or_else(|| IpcError::Platform("the process token handle was invalid".to_owned()))?;

    let mut needed = 0_u32;

    // Sizing call: a null buffer asks the API for the required size. This call
    // is expected to fail with `ERROR_INSUFFICIENT_BUFFER`; only `needed` is
    // used afterwards.
    //
    // SAFETY: `token.raw()` is a valid open token handle, `None` is the
    // documented way to pass a null buffer, and `needed` is a valid
    // out-pointer for the required size.
    let _ = unsafe { GetTokenInformation(token.raw(), TokenUser, None, 0, &mut needed) };

    if needed == 0 {
        return Err(IpcError::Platform(
            "the process token carries no user information".to_owned(),
        ));
    }

    let mut buffer = vec![0_u8; needed as usize];

    // SAFETY:
    // * `buffer` is a writable allocation of exactly `needed` bytes and is not
    //   reallocated or moved while the API writes into it.
    // * `needed` is the size the API itself requested for `TokenUser`.
    // * `needed` is a valid out-pointer.
    unsafe {
        GetTokenInformation(
            token.raw(),
            TokenUser,
            Some(buffer.as_mut_ptr().cast::<c_void>()),
            needed,
            &mut needed,
        )
    }
    .map_err(|err| IpcError::Platform(format!("could not read the token user: {err}")))?;

    // The `TOKEN_USER` structure is at the start of the buffer.
    //
    // SAFETY: the API wrote a `TOKEN_USER` into `buffer`, whose layout is a
    // single `SID_AND_ATTRIBUTES` whose `Sid` points into the same allocation.
    // `buffer` is alive, is not moved and is not mutated for as long as `sid`
    // is used, which is only the immediately following call.
    // The `TOKEN_USER` structure is at the start of the buffer.
    let sid = {
        // SAFETY: the API wrote a `TOKEN_USER` into `buffer`, whose layout is a
        // single `SID_AND_ATTRIBUTES` whose `Sid` points into the same
        // allocation. `buffer` is alive, is not moved and is not mutated for as
        // long as `sid` is used, which is only the immediately following call.
        let token_user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
        token_user.User.Sid
    };

    // SAFETY: `sid` was just read from `buffer` and points at a valid SID
    // inside it; `buffer` outlives this call.
    unsafe { sid_to_string(sid) }
}

/// Converts a SID into its `S-1-…` string form.
///
/// # Safety
///
/// `sid` must point at a valid SID structure that outlives the call.
unsafe fn sid_to_string(sid: PSID) -> IpcResult<String> {
    let mut raw = PWSTR(std::ptr::null_mut());

    // SAFETY:
    // * `sid` points at a live SID owned by the caller's token buffer.
    // * `raw` is a valid out-pointer that is only read after success.
    // * On success the API allocates with `LocalAlloc`, which `LocalFree`
    //   releases below.
    unsafe { ConvertSidToStringSidW(sid, &mut raw) }
        .map_err(|err| IpcError::Platform(format!("could not stringify the user SID: {err}")))?;

    // SAFETY: `raw.0` is a valid NUL-terminated wide string allocated by the
    // API above. The length is computed by scanning to the terminator, so the
    // slice never runs past the allocation.
    let text = unsafe {
        let mut len = 0_usize;
        while *raw.0.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(raw.0, len))
    };

    // SAFETY: `raw.0` was allocated by `LocalAlloc` inside
    // `ConvertSidToStringSidW`; `LocalFree` is the matching deallocator and is
    // called exactly once, after the string has been copied into `text`.
    let _ = unsafe { LocalFree(Some(HLOCAL(raw.0.cast::<c_void>()))) };

    Ok(text)
}

/// Builds the pipe name for the current user and a per-process suffix.
///
/// The user SID part guarantees that two users on one machine never share an
/// endpoint. The suffix guarantees that two engine processes owned by the
/// same user do not collide either. Both variable components are sanitised, so
/// the result can never escape the `\\.\pipe\discodesk-engine-` prefix.
#[must_use]
pub fn pipe_name(suffix: &str) -> String {
    let sid = current_user_sid().unwrap_or_else(|_| String::from("unknown"));
    format!(
        "{PIPE_PREFIX}-{}-{}",
        sanitize_component(&sid),
        sanitize_component(suffix)
    )
}

/// A listener that accepts named-pipe connections.
#[derive(Debug)]
pub struct WindowsListener {
    path: String,
    handle: OwnedHandle,
}

// SAFETY: `WindowsListener` owns its pipe handle through `OwnedHandle`, which
// closes it exactly once in `Drop`. The handle is never duplicated and is never
// handed out by value: every operation on the listener takes `&mut self`, so at
// most one thread can use it at a time. A `HANDLE` is process-global and may be
// used from any thread, so moving the whole listener between threads is sound.
unsafe impl Send for WindowsListener {}

impl WindowsListener {
    /// Creates a named pipe and prepares to accept clients.
    ///
    /// The pipe is created with [`PIPE_SDDL`] so that only the owner and
    /// `LOCAL SYSTEM` can connect, and with `PIPE_REJECT_REMOTE_CLIENTS` so
    /// that no remote client can connect at all.
    pub fn bind(path: &str) -> IpcResult<Self> {
        let handle = create_pipe_instance(path)?;
        Ok(Self {
            path: path.to_owned(),
            handle,
        })
    }

    /// Creates a pending pipe instance so that a client can connect while any
    /// previously accepted client is still being served.
    fn create_pending_instance(&mut self) -> IpcResult<()> {
        self.handle = create_pipe_instance(&self.path)?;
        Ok(())
    }

    /// Blocks until a client is attached to the pending instance.
    fn wait_for_client(&self) -> IpcResult<()> {
        // The pipe was created with `PIPE_WAIT`, so `ConnectNamedPipe` blocks.
        //
        // SAFETY: `self.handle.raw()` is a live pipe instance handle owned
        // exclusively by this listener, and `None` selects the synchronous
        // form, so no `OVERLAPPED` lifetime is involved.
        let result = unsafe { ConnectNamedPipe(self.handle.raw(), None) };

        match result {
            Ok(()) => Ok(()),
            // A client connected in the window between `CreateNamedPipeW` and
            // `ConnectNamedPipe`. The instance is usable, so this is success.
            Err(err) if is_win32_error(&err, ERROR_PIPE_CONNECTED) => Ok(()),
            Err(err) => Err(IpcError::Platform(format!(
                "could not accept a pipe client: {err}"
            ))),
        }
    }
}

/// Creates one pending instance of the named pipe at `path`.
///
/// The instance always carries the explicit [`PIPE_SDDL`] descriptor; there is
/// no code path that creates a pipe with the permissive default DACL.
fn create_pipe_instance(path: &str) -> IpcResult<OwnedHandle> {
    let descriptor = OwnedSecurityDescriptor::from_sddl(PIPE_SDDL)?;
    let wide_path = to_wide(path);

    // SAFETY:
    // * `wide_path` is a valid NUL-terminated UTF-16 string that outlives the
    //   call; `PCWSTR` borrows it only for the duration of the call.
    // * `descriptor` is a live security descriptor and `descriptor` itself is
    //   not moved between here and the call, so `as_attributes_ptr` stays
    //   valid for the whole call.
    // * `CreateNamedPipeW` returns a bare `HANDLE`: failure is
    //   `INVALID_HANDLE_VALUE`, which `OwnedHandle::new` rejects, and a
    //   success handle is closed exactly once by `OwnedHandle::drop`.
    let handle = unsafe {
        CreateNamedPipeW(
            PCWSTR(wide_path.as_ptr()),
            PIPE_ACCESS_DUPLEX,
            pipe_mode(),
            PIPE_MAX_INSTANCES,
            PIPE_BUFFER_BYTES,
            PIPE_BUFFER_BYTES,
            0,
            Some(descriptor.as_attributes_ptr()),
        )
    };

    OwnedHandle::new(handle).ok_or_else(|| {
        IpcError::EndpointUnavailable(format!(
            "could not create the named pipe {path}; it may already be in use"
        ))
    })
}

impl Listener for WindowsListener {
    fn accept(&mut self) -> IpcResult<Box<dyn Transport>> {
        // The slot is normally refilled by the previous `accept`. If that
        // refill failed — because the instance limit was still reached, for
        // example — the slot holds a sentinel and is retried here rather than
        // discarding a client that has already been accepted.
        if self.handle.is_empty() {
            self.create_pending_instance()?;
        }

        self.wait_for_client()?;

        // The pending instance is now connected: move it out and hand it to the
        // caller, leaving an empty slot behind.
        let connected = std::mem::replace(&mut self.handle, OwnedHandle::empty());

        // Best effort refill for the next client. A failure is not reported
        // here: doing so would drop the client that was just accepted, and the
        // empty slot is retried at the top of the next `accept` instead.
        let _ = self.create_pending_instance();

        Ok(Box::new(WindowsStream {
            handle: connected,
            path: self.path.clone(),
        }))
    }

    fn endpoint_path(&self) -> &str {
        &self.path
    }
}

/// A connected named-pipe stream.
#[derive(Debug)]
pub struct WindowsStream {
    handle: OwnedHandle,
    path: String,
}

// SAFETY: `WindowsStream` owns its pipe handle through `OwnedHandle`, which
// closes it exactly once in `Drop`. The handle is never duplicated and is never
// handed out by value: reads and writes take `&mut self`, so at most one thread
// can use it at a time. A `HANDLE` is process-global and may be used from any
// thread, so moving the whole stream between threads is sound.
unsafe impl Send for WindowsStream {}

impl WindowsStream {
    /// Opens an existing named pipe as a client.
    pub fn connect(path: &str) -> IpcResult<Self> {
        let handle = open_pipe_client(path)?;
        Ok(Self {
            handle,
            path: path.to_owned(),
        })
    }

    /// The raw handle.
    fn raw(&self) -> HANDLE {
        self.handle.raw()
    }
}

/// How long [`open_pipe_client`] waits for a pipe instance to appear.
const PIPE_CONNECT_WAIT_MILLIS: u32 = 5_000;

/// Opens the pipe at `path` for reading and writing.
///
/// A named-pipe instance is created by the server, so there is an inherent
/// window in which a client can try to connect before the instance exists.
/// `WaitNamedPipeW` is the Win32-native way to wait for that instance instead
/// of failing the connect outright. Without it, a client that starts while
/// the engine is still binding its endpoint sees a spurious
/// `ERROR_FILE_NOT_FOUND`.
fn open_pipe_client(path: &str) -> IpcResult<OwnedHandle> {
    let wide_path = to_wide(path);

    // Wait for the server to create the instance.
    //
    // SAFETY:
    // * `wide_path` is a valid NUL-terminated UTF-16 string that outlives the
    //   call; `PCWSTR` borrows it only for the duration of the call.
    // * `WaitNamedPipeW` does not take ownership of the string.
    unsafe {
        let _ = WaitNamedPipeW(PCWSTR(wide_path.as_ptr()), PIPE_CONNECT_WAIT_MILLIS);
    }

    // SAFETY:
    // * `wide_path` is a valid NUL-terminated UTF-16 string that outlives the
    //   call; `PCWSTR` borrows it only for the duration of the call.
    // * No security attributes and no template handle are passed, so no
    //   additional lifetime is involved.
    // * The returned handle is validated and then closed exactly once by
    //   `OwnedHandle::drop`.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(wide_path.as_ptr()),
            client_access(),
            FILE_SHARE_MODE(0),
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    };

    let handle = match handle {
        Ok(handle) => handle,
        Err(err) => {
            // The instance may have appeared between the wait expiring and
            // the open attempt. Wait once more and retry before giving up.
            if !is_win32_error(&err, ERROR_FILE_NOT_FOUND) {
                return Err(IpcError::EndpointUnavailable(format!(
                    "could not open the named pipe {path}: {err}"
                )));
            }

            // SAFETY: identical invariants to the first wait.
            unsafe {
                let _ = WaitNamedPipeW(PCWSTR(wide_path.as_ptr()), PIPE_CONNECT_WAIT_MILLIS);
            }

            // SAFETY: identical invariants to the first open.
            unsafe {
                CreateFileW(
                    PCWSTR(wide_path.as_ptr()),
                    client_access(),
                    FILE_SHARE_MODE(0),
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    None,
                )
            }
            .map_err(|retry_err| {
                IpcError::EndpointUnavailable(format!(
                    "could not open the named pipe {path}: {retry_err}"
                ))
            })?
        }
    };

    OwnedHandle::new(handle).ok_or_else(|| {
        IpcError::EndpointUnavailable(format!("the named pipe {path} returned an invalid handle"))
    })
}

/// Reads exactly `buffer.len()` bytes, mapping a closed peer to `PeerClosed`.
fn read_exact(handle: HANDLE, buffer: &mut [u8]) -> IpcResult<()> {
    let mut read_total = 0_usize;

    while read_total < buffer.len() {
        let mut bytes_read = 0_u32;

        // SAFETY:
        // * `handle` is a live pipe handle owned by the caller, which holds
        //   `&mut self` for the duration of the read, so no other thread can
        //   use it concurrently.
        // * `buffer[read_total..]` is a valid, exclusively borrowed region of
        //   at least one byte (the loop condition guarantees it), and the
        //   binding derives the byte count from that same slice, so the length
        //   passed to the API can never exceed the allocation.
        // * `bytes_read` is a valid out-pointer that is only read after the
        //   call reports success.
        // * `None` selects the synchronous form, so no `OVERLAPPED` lifetime
        //   is involved.
        let result = unsafe {
            ReadFile(
                handle,
                Some(&mut buffer[read_total..]),
                Some(&mut bytes_read),
                None,
            )
        };

        if let Err(err) = result {
            // On a named pipe a disconnected peer surfaces as a failed read
            // rather than as a zero-byte read, so it has to be recognised
            // explicitly to report `PeerClosed` instead of a generic I/O error.
            if is_win32_error(&err, ERROR_BROKEN_PIPE) {
                return Err(incomplete_read(read_total, buffer.len()));
            }
            return Err(IpcError::Io(std::io::Error::other(err.to_string())));
        }

        let read = bytes_read as usize;

        if read == 0 {
            return Err(incomplete_read(read_total, buffer.len()));
        }

        read_total += read;
    }

    Ok(())
}

/// The error for a read that ended before the buffer was filled.
fn incomplete_read(read_total: usize, expected: usize) -> IpcError {
    if read_total == 0 {
        IpcError::PeerClosed
    } else {
        IpcError::TruncatedFrame {
            read: read_total,
            expected,
        }
    }
}

/// Writes exactly `buffer.len()` bytes.
fn write_exact(handle: HANDLE, buffer: &[u8]) -> IpcResult<()> {
    let mut written_total = 0_usize;

    while written_total < buffer.len() {
        let mut bytes_written = 0_u32;

        // SAFETY:
        // * `handle` is a live pipe handle owned by the caller, which holds
        //   `&mut self` for the duration of the write, so no other thread can
        //   use it concurrently.
        // * `buffer[written_total..]` is a valid, immutably borrowed region of
        //   at least one byte, and the binding derives the byte count from
        //   that same slice, so the length can never exceed the buffer.
        // * `bytes_written` is a valid out-pointer that is only read after the
        //   call reports success.
        // * `None` selects the synchronous form, so no `OVERLAPPED` lifetime
        //   is involved.
        let result = unsafe {
            WriteFile(
                handle,
                Some(&buffer[written_total..]),
                Some(&mut bytes_written),
                None,
            )
        };

        if let Err(err) = result {
            if is_win32_error(&err, ERROR_BROKEN_PIPE) {
                return Err(IpcError::PeerClosed);
            }
            return Err(IpcError::Io(std::io::Error::other(err.to_string())));
        }

        let written = bytes_written as usize;

        if written == 0 {
            return Err(IpcError::Io(std::io::Error::other(
                "the named pipe accepted no bytes".to_owned(),
            )));
        }

        written_total += written;
    }

    Ok(())
}

impl Transport for WindowsStream {
    fn send_frame(&mut self, frame: &Frame) -> IpcResult<()> {
        let encoded = frame::encode(frame.version, &frame.payload)?;
        write_exact(self.raw(), &encoded)?;
        Ok(())
    }

    fn recv_frame(&mut self) -> IpcResult<Frame> {
        let mut header = [0_u8; FRAME_HEADER_BYTES];
        read_exact(self.raw(), &mut header)?;

        // The header is validated — magic, version and the size limit — before
        // any payload buffer is allocated, so a hostile peer cannot make this
        // side allocate more than `MAX_FRAME_BYTES`.
        let version = crate::protocol::PROTOCOL_VERSION;
        let payload_len = frame::peek_payload_len(&header, version)?;

        let mut payload = vec![0_u8; payload_len];
        if payload_len > 0 {
            read_exact(self.raw(), &mut payload)?;
        }

        Ok(Frame { version, payload })
    }

    fn endpoint_path(&self) -> &str {
        &self.path
    }
}

impl Drop for WindowsStream {
    fn drop(&mut self) {
        // The handle is closed by `OwnedHandle::drop`, which is enough to end
        // the connection.
        //
        // `DisconnectNamedPipe` is deliberately NOT called here. Disconnecting
        // severs the connection immediately and discards any data still
        // buffered in the pipe that the peer has not read yet. A server that
        // writes a reply and then drops its transport would therefore race
        // the client and the client could lose the reply
        // (`ERROR_BROKEN_PIPE`). Closing the handle lets the peer drain the
        // buffer first, and the read then reports `ERROR_BROKEN_PIPE` or a
        // clean end of stream only after the data is gone.
    }
}

/// Reads back the effective SDDL of a named pipe.
///
/// Used by the test suite to prove that the created pipe does not grant
/// access to `Everyone`, `BUILTIN\Users` or `ANONYMOUS`.
///
/// Opening a named pipe attaches a client to it, so this **consumes one pipe
/// instance**. It is a diagnostic helper: call it on a pipe created for the
/// purpose, not on an instance a listener is about to `accept`.
pub fn describe_pipe_security(path: &str) -> IpcResult<String> {
    let handle = open_pipe_client(path)?;

    let mut descriptor = PSECURITY_DESCRIPTOR(std::ptr::null_mut());

    // SAFETY:
    // * `handle.raw()` is a live handle opened by this process, which owns the
    //   pipe and therefore may read its security descriptor.
    // * `descriptor` is a valid out-pointer and is only read after the call
    //   reports `ERROR_SUCCESS`.
    // * On success the API allocates the descriptor with `LocalAlloc`, which
    //   `LocalFree` releases below exactly once.
    let status = unsafe {
        GetSecurityInfo(
            handle.raw(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            None,
            None,
            None,
            None,
            Some(&mut descriptor),
        )
    };

    if status != WIN32_ERROR(0) {
        return Err(IpcError::Platform(format!(
            "could not read the pipe security descriptor: {status:?}"
        )));
    }

    let mut raw = PWSTR(std::ptr::null_mut());

    // SAFETY:
    // * `descriptor` is a live descriptor returned by the successful call
    //   above and is still owned by this function.
    // * `raw` receives a `LocalAlloc`-ed NUL-terminated wide string that is
    //   read below and freed with `LocalFree` exactly once.
    unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor,
            SDDL_REVISION_1,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            &mut raw,
            None,
        )
    }
    .map_err(|err| {
        IpcError::Platform(format!(
            "could not render the pipe security descriptor: {err}"
        ))
    })?;

    // SAFETY: `raw.0` is a NUL-terminated wide string allocated by the API
    // above; the length is found by scanning to the terminator, so the slice
    // never runs past the allocation.
    let text = unsafe {
        let mut len = 0_usize;
        while *raw.0.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(raw.0, len))
    };

    // SAFETY: the descriptor and the string were both allocated with
    // `LocalAlloc` inside the API calls above; `LocalFree` is the matching
    // deallocator for each, and each is freed exactly once, after `text` has
    // been copied out of the string.
    unsafe {
        let _ = LocalFree(Some(HLOCAL(descriptor.0.cast::<c_void>())));
        let _ = LocalFree(Some(HLOCAL(raw.0.cast::<c_void>())));
    }

    Ok(text)
}

/// The endpoint path the engine uses for the current user and process.
///
/// The suffix is derived from the process id so that two engine instances do
/// not collide.
#[must_use]
pub fn default_endpoint_path() -> String {
    // SAFETY: `GetCurrentProcessId` takes no arguments, reads only the calling
    // process's own id and cannot fail. It touches no shared state, so calling
    // it from any thread is sound.
    let pid = unsafe { GetCurrentProcessId() };
    pipe_name(&format!("{pid}"))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    /// A pipe path that is unique per test, so the parallel test threads never
    /// contend for the same pipe name.
    fn unique_test_pipe() -> String {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        // SAFETY: `GetCurrentProcessId` takes no arguments and cannot fail.
        let pid = unsafe { GetCurrentProcessId() };
        pipe_name(&format!("test-{pid}-{n}"))
    }

    #[test]
    fn sddl_has_no_world_or_group_aces() {
        // The default named-pipe DACL grants read access to Everyone. The
        // explicit descriptor must not contain WD, BU or AN.
        assert!(!PIPE_SDDL.contains(";;;WD)"), "Everyone ACE present");
        assert!(!PIPE_SDDL.contains(";;;BU)"), "BUILTIN\\Users ACE present");
        assert!(!PIPE_SDDL.contains(";;;AN)"), "Anonymous ACE present");
        assert!(PIPE_SDDL.starts_with("D:P"), "the DACL must be protected");
    }

    #[test]
    fn pipe_name_contains_the_user_sid_and_the_suffix() {
        let name = pipe_name("12345");
        assert!(name.starts_with(PIPE_PREFIX));
        assert!(name.ends_with("-12345"));
        // Only the caller-supplied part is checked: `PIPE_PREFIX` is itself a
        // `\\.\pipe\...` path and therefore legitimately contains backslashes.
        // What must never happen is a backslash in a variable component, which
        // would let a suffix escape the prefix and name a different pipe.
        let variable = &name[PIPE_PREFIX.len()..];
        assert!(
            !variable.contains('\\'),
            "the variable part of the pipe name must not contain a backslash: {variable}"
        );
    }

    #[test]
    fn a_backslash_in_the_suffix_cannot_escape_the_prefix() {
        let name = pipe_name(r"..\evil");
        assert!(name.starts_with(PIPE_PREFIX));
        let variable = &name[PIPE_PREFIX.len()..];
        assert!(
            !variable.contains('\\') && !variable.contains('.'),
            "path separators and dots must be stripped from the suffix: {variable}"
        );
    }

    #[test]
    fn pipe_name_is_stable_within_a_process() {
        assert_eq!(pipe_name("a"), pipe_name("a"));
        assert_ne!(pipe_name("a"), pipe_name("b"));
    }

    #[test]
    fn default_endpoint_path_is_per_process() {
        let path = default_endpoint_path();
        assert!(path.starts_with(PIPE_PREFIX));
        assert!(path.contains('-'));
    }

    #[test]
    fn security_descriptor_can_be_built() {
        let descriptor = OwnedSecurityDescriptor::from_sddl(PIPE_SDDL);
        assert!(descriptor.is_ok(), "the SDDL string should be accepted");
    }

    #[test]
    fn an_invalid_sddl_is_rejected() {
        assert!(OwnedSecurityDescriptor::from_sddl("not an sddl").is_err());
    }

    #[test]
    fn the_built_descriptor_exposes_valid_security_attributes() {
        let descriptor = OwnedSecurityDescriptor::from_sddl(PIPE_SDDL)
            .expect("the SDDL string should be accepted");
        assert!(!descriptor.descriptor.0.is_null(), "descriptor is null");
        assert_eq!(
            descriptor.attributes.nLength as usize,
            size_of::<SECURITY_ATTRIBUTES>(),
            "nLength must be the size of SECURITY_ATTRIBUTES"
        );
        assert_eq!(
            descriptor.attributes.lpSecurityDescriptor, descriptor.descriptor.0,
            "the attributes must point at the owned descriptor"
        );
        assert!(
            !descriptor.as_attributes_ptr().is_null(),
            "the attributes pointer must not be null"
        );
    }

    /// The security-critical read-back test: it asks the OS what ACL the pipe
    /// actually ended up with, rather than trusting the SDDL constant.
    #[test]
    fn the_created_pipe_grants_access_only_to_its_owner_and_system() {
        let path = unique_test_pipe();
        let listener = WindowsListener::bind(&path).expect("the test pipe should be created");

        let sddl = describe_pipe_security(&path).expect("the pipe security should be readable");

        assert!(
            sddl.starts_with("D:P"),
            "the live DACL must be protected, got {sddl}"
        );
        assert!(!sddl.contains(";;;WD)"), "Everyone ACE present: {sddl}");
        assert!(
            !sddl.contains(";;;BU)"),
            "BUILTIN\\Users ACE present: {sddl}"
        );
        assert!(!sddl.contains(";;;AN)"), "Anonymous ACE present: {sddl}");
        assert!(sddl.contains(";;;SY)"), "LOCAL SYSTEM ACE missing: {sddl}");
        assert!(sddl.contains(";;;OW)"), "OWNER RIGHTS ACE missing: {sddl}");

        drop(listener);
    }

    #[test]
    fn frames_round_trip_over_two_sequential_clients() {
        // Two clients in sequence also prove that the listener refills its
        // pending instance, which requires `PIPE_MAX_INSTANCES` to allow one
        // served instance plus one pending instance.
        let path = unique_test_pipe();
        let mut listener = WindowsListener::bind(&path).expect("the test pipe should be created");

        let server = std::thread::spawn(move || {
            for expected in [b"one".to_vec(), b"two".to_vec()] {
                let mut transport = listener.accept().expect("accept should succeed");
                let frame = transport.recv_frame().expect("recv should succeed");
                assert_eq!(frame.payload, expected);
                assert_eq!(frame.version, crate::protocol::PROTOCOL_VERSION);
                transport.send_frame(&frame).expect("send should succeed");
            }
        });

        for payload in [b"one".to_vec(), b"two".to_vec()] {
            let mut client = WindowsStream::connect(&path).expect("connect should succeed");
            client
                .send_frame(&Frame {
                    version: crate::protocol::PROTOCOL_VERSION,
                    payload: payload.clone(),
                })
                .expect("client send should succeed");
            let echoed = client.recv_frame().expect("client recv should succeed");
            assert_eq!(echoed.payload, payload);
        }

        server.join().expect("the server thread should not panic");
    }

    #[test]
    fn recv_frame_rejects_a_version_mismatch() {
        let path = unique_test_pipe();
        let mut listener = WindowsListener::bind(&path).expect("the test pipe should be created");

        let server = std::thread::spawn(move || {
            let mut transport = listener.accept().expect("accept should succeed");
            let result = transport.recv_frame();
            assert!(
                matches!(result, Err(IpcError::ProtocolVersionMismatch { .. })),
                "a foreign version must be rejected, got {result:?}"
            );
        });

        let mut client = WindowsStream::connect(&path).expect("connect should succeed");
        client
            .send_frame(&Frame {
                version: crate::protocol::PROTOCOL_VERSION + 1,
                payload: b"hostile".to_vec(),
            })
            .expect("client send should succeed");

        server.join().expect("the server thread should not panic");
    }
}
