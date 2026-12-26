//! Each listener owns a context. OpenSSL retains its own reference to that
//! context in each session, so streams can outlive the original listener.
use super::Handle;
use std::ffi::c_void;
use std::net::TcpStream;
use std::os::fd::AsRawFd;
use std::ptr::NonNull;

unsafe extern "C" {
    fn oxid_tls_identity(path: *const u8, length: i32, context: *mut *mut c_void) -> i32;
    fn oxid_tls_free_identity(context: *mut c_void);
    fn oxid_tls_session(context: *mut c_void, fd: i32) -> *mut c_void;
    fn oxid_tls_free_session(session: *mut c_void);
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
        Ok(Session { handle, stream })
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: the successful load transferred one reference to this object.
        unsafe { oxid_tls_free_identity(self.0.as_ptr()) }
    }
}

pub(in super::super) struct Session {
    handle: NonNull<c_void>,
    stream: TcpStream,
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: this is the last session owner and the socket is still live.
        unsafe { oxid_tls_free_session(self.handle.as_ptr()) }
    }
}

impl Session {
    pub(in super::super) fn wait(&self, ms: i32) -> Result<(), i32> {
        if ms < 0 {
            return Err(libc::EINVAL);
        }
        // SAFETY: sessions are never shared between threads or reentered.
        if unsafe { oxid_tls_pending(self.handle.as_ptr()) } > 0 {
            return Ok(());
        }
        Handle(self.stream.as_raw_fd() as usize).wait(ms)
    }

    pub(in super::super) fn read(&self, bytes: &mut [u8]) -> Result<usize, i32> {
        let length = i32::try_from(bytes.len()).map_err(|_| libc::EINVAL)?;
        // SAFETY: the exclusive slice is valid for length bytes during this call.
        let result = unsafe { oxid_tls_read(self.handle.as_ptr(), bytes.as_mut_ptr(), length) };
        usize::try_from(result).map_err(|_| -result)
    }

    pub(in super::super) fn write(&self, bytes: &[u8]) -> Result<usize, i32> {
        let length = i32::try_from(bytes.len()).map_err(|_| libc::EINVAL)?;
        // SAFETY: the slice is readable for length bytes during this call.
        let result = unsafe { oxid_tls_write(self.handle.as_ptr(), bytes.as_ptr(), length) };
        usize::try_from(result).map_err(|_| -result)
    }
}
