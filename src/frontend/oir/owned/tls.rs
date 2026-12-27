//! Each listener owns a context. OpenSSL retains its own reference to that
//! context in each session, so streams can outlive the original listener.
use super::Handle;
use std::cell::Cell;
use std::ffi::c_void;
use std::net::TcpStream;
use std::os::fd::{AsRawFd, FromRawFd};
use std::ptr::NonNull;

unsafe extern "C" {
    fn oxid_tls_identity(path: *const u8, length: i32, context: *mut *mut c_void) -> i32;
    fn oxid_tls_free_identity(context: *mut c_void);
    fn oxid_tls_session(context: *mut c_void, fd: i32) -> *mut c_void;
    fn oxid_connect_free_session(session: *mut c_void, state: i32);
    fn oxid_tls_pending(session: *mut c_void) -> i32;
    fn oxid_tls_read(session: *mut c_void, output: *mut u8, length: i32) -> i32;
    fn oxid_tls_write(session: *mut c_void, input: *const u8, length: i32) -> i32;
}

pub(in super::super) struct Context(NonNull<c_void>);

impl Context {
    pub(super) fn load(path: &[u8]) -> Result<Self, i32> {
        let length = i32::try_from(path.len()).map_err(|_| libc::ENAMETOOLONG)?;
        let mut ctx = std::ptr::null_mut();
        // SAFETY: C copies this path during the call and initializes ctx only on success.
        let code = unsafe { oxid_tls_identity(path.as_ptr(), length, &mut ctx) };
        if code != 0 {
            return Err(code);
        }
        NonNull::new(ctx).map(Self).ok_or(libc::EIO)
    }

    pub(super) fn accept(&self, stream: TcpStream) -> std::io::Result<Session> {
        // SAFETY: SSL_set_fd borrows this descriptor. Session keeps the stream
        // alive until after the native session has been released.
        let session = unsafe { oxid_tls_session(self.0.as_ptr(), stream.as_raw_fd()) };
        let handle =
            NonNull::new(session).ok_or_else(|| std::io::Error::from_raw_os_error(libc::EIO))?;
        Ok(Session {
            handle: Cell::new(handle),
            stream,
            client: None,
        })
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: the successful load transferred one reference to this object.
        unsafe { oxid_tls_free_identity(self.0.as_ptr()) }
    }
}

pub(in super::super) struct Session {
    handle: Cell<NonNull<c_void>>,
    stream: TcpStream,
    client: Option<Cell<i32>>,
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: this is the last session owner and the socket is still live.
        unsafe {
            oxid_connect_free_session(
                self.handle.get().as_ptr(),
                self.client.as_ref().map_or(-1, Cell::get),
            )
        }
    }
}

impl Session {
    // SAFETY: This constructor takes unique ownership of the socket and
    // session returned together by a successful secure connection attempt.
    pub(super) unsafe fn client(session: *mut c_void, socket: usize, state: i32) -> Self {
        Self {
            handle: Cell::new(NonNull::new(session).expect("secure open requires a TLS handle")),
            // SAFETY: On Linux the returned socket is a newly allocated fd.
            stream: unsafe { TcpStream::from_raw_fd(socket as i32) },
            client: Some(Cell::new(state)),
        }
    }

    pub(super) fn status(&self) -> i32 {
        match self.client.as_ref().map(Cell::get) {
            None => 0,
            Some(state) if state < 0 => 11, // Name lookup or TLS handshake in progress
            Some(state) => state,
        }
    }

    pub(super) fn poll_connect(&self) -> i32 {
        let Some(state) = &self.client else { return 22 };
        let mut slot = self.handle.get().as_ptr();
        // SAFETY: The endpoint exclusively owns this handle. Polling may
        // replace a completed lookup with its live SSL session. Neither the
        // worker nor any other transfer has access to the socket or session.
        let status = unsafe {
            super::oxid_connect_poll(self.stream.as_raw_fd() as usize, &mut slot, state.as_ptr())
        };
        self.handle
            .set(NonNull::new(slot).expect("poll retains a live TLS handle"));
        status
    }

    pub(in super::super) fn wait(&self, ms: i32) -> Result<(), i32> {
        if ms < 0 {
            return Err(libc::EINVAL);
        }
        // SAFETY: sessions are never shared between threads or reentered.
        if unsafe { oxid_tls_pending(self.handle.get().as_ptr()) } > 0 {
            return Ok(());
        }
        Handle(self.stream.as_raw_fd() as usize).wait(ms)
    }

    pub(in super::super) fn read(&self, bytes: &mut [u8]) -> Result<usize, i32> {
        let length = i32::try_from(bytes.len()).map_err(|_| libc::EINVAL)?;
        // SAFETY: the exclusive slice is valid for length bytes during this call.
        let result =
            unsafe { oxid_tls_read(self.handle.get().as_ptr(), bytes.as_mut_ptr(), length) };
        usize::try_from(result).map_err(|_| -result)
    }

    pub(in super::super) fn write(&self, bytes: &[u8]) -> Result<usize, i32> {
        let length = i32::try_from(bytes.len()).map_err(|_| libc::EINVAL)?;
        // SAFETY: the slice is readable for length bytes during this call.
        let result = unsafe { oxid_tls_write(self.handle.get().as_ptr(), bytes.as_ptr(), length) };
        usize::try_from(result).map_err(|_| -result)
    }
}
