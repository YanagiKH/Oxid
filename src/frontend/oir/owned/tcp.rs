//! Nonblocking IPv4 sockets owned by the execution's resource registry.
use super::*;
use std::net::{Ipv4Addr, TcpListener, TcpStream};

#[cfg(target_os = "linux")]
#[path = "tls.rs"]
pub(super) mod tls;

#[cfg(target_os = "linux")]
type Identity = std::cell::OnceCell<tls::Context>;
#[cfg(not(target_os = "linux"))]
type Identity = ();

unsafe extern "C" {
    fn oxid_connect_open(
        bytes: *const u8,
        length: i32,
        resolve_host: i32,
        socket: *mut usize,
        state: *mut i32,
        tls: *mut *mut std::ffi::c_void,
    ) -> i32;
    fn oxid_connect_poll(socket: usize, tls: *mut std::ffi::c_void, state: *mut i32) -> i32;
    fn oxid_connect_close(socket: usize);
}

pub(super) struct Client(usize);
impl Drop for Client {
    fn drop(&mut self) {
        // SAFETY: Each successful open transfers one socket and (on Windows)
        // its Winsock reference to a single registered Client.
        unsafe { oxid_connect_close(self.0) }
    }
}

pub(super) enum Endpoint {
    Client(Client, std::cell::Cell<i32>),
    Listener(TcpListener, Identity),
    #[cfg(target_os = "linux")]
    Encrypted(std::rc::Rc<tls::Session>),
    Stream(TcpStream),
}

const _: () = {
    assert!(size_of::<Endpoint>() <= TCP_CONTROL as usize);
    assert!(std::mem::align_of::<Endpoint>() <= std::mem::align_of::<Header>());
};

// A short-lived OS handle for I/O while the language holds an exclusive
// reference. Ownership stays in the registered Endpoint.
#[derive(Clone, Copy)]
pub(super) struct Handle(usize);

fn code(error: std::io::Error) -> i32 {
    match error.kind() {
        std::io::ErrorKind::WouldBlock => 11,
        std::io::ErrorKind::Interrupted => 4,
        _ => error.raw_os_error().unwrap_or(5),
    }
}

impl Endpoint {
    fn listen(port: u16) -> std::io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        listener.set_nonblocking(true)?;
        Ok(Self::Listener(listener, Default::default()))
    }

    fn accept(listener: &TcpListener, _identity: &Identity) -> std::io::Result<Self> {
        let (socket, _) = listener.accept()?;
        socket.set_nonblocking(true)?;
        #[cfg(target_os = "macos")]
        {
            use std::os::fd::AsRawFd;
            let on: libc::c_int = 1;
            // SAFETY: The socket is live and the option points to one int.
            if unsafe {
                libc::setsockopt(
                    socket.as_raw_fd(),
                    libc::SOL_SOCKET,
                    libc::SO_NOSIGPIPE,
                    (&on as *const libc::c_int).cast(),
                    size_of::<libc::c_int>() as libc::socklen_t,
                )
            } != 0
            {
                return Err(std::io::Error::last_os_error());
            }
        }
        #[cfg(target_os = "linux")]
        if let Some(context) = _identity.get() {
            return Ok(Self::Encrypted(std::rc::Rc::new(context.accept(socket)?)));
        }
        Ok(Self::Stream(socket))
    }

    pub(super) fn access(&self) -> FileKind {
        #[cfg(unix)]
        fn raw(value: &impl std::os::fd::AsRawFd) -> Handle {
            Handle(value.as_raw_fd() as usize)
        }
        #[cfg(windows)]
        fn raw(value: &impl std::os::windows::io::AsRawSocket) -> Handle {
            Handle(value.as_raw_socket() as usize)
        }
        #[cfg(not(any(unix, windows)))]
        fn raw<T>(_: &T) -> Handle {
            Handle(0)
        }
        match self {
            Self::Client(socket, status) => match status.get() {
                0 => FileKind::Stream(Handle(socket.0)),
                code => FileKind::SocketError(code),
            },
            Self::Listener(value, _) => FileKind::Listening(raw(value)),
            #[cfg(target_os = "linux")]
            Self::Encrypted(session) => match session.status() {
                0 => FileKind::Encrypted(std::rc::Rc::clone(session)),
                code => FileKind::SocketError(code),
            },
            Self::Stream(value) => FileKind::Stream(raw(value)),
        }
    }
}

impl Heap {
    pub(super) fn connect_ipv4(
        &mut self,
        address: &[u8],
        secure: bool,
        resolve_host: bool,
    ) -> Result<OpenValue> {
        if !supported_host() {
            return Ok(OpenValue::Error(38));
        }
        self.open_endpoint(|| {
            let mut socket = 0;
            let mut state = 0;
            let mut session = std::ptr::null_mut();
            // SAFETY: file_open_mode checked the length. Neither the address
            // nor the stack output pointers are retained beyond this call.
            let error = unsafe {
                oxid_connect_open(
                    address.as_ptr(),
                    address.len() as i32,
                    i32::from(resolve_host),
                    &mut socket,
                    &mut state,
                    if secure {
                        &mut session
                    } else {
                        std::ptr::null_mut()
                    },
                )
            };
            if error != 0 {
                return Err(std::io::Error::from_raw_os_error(error));
            }
            #[cfg(target_os = "linux")]
            if secure {
                // SAFETY: Successful secure open transfers one live descriptor
                // and an SSL session borrowing that descriptor.
                let stream = unsafe { tls::Session::client(session, socket, state) };
                return Ok(Endpoint::Encrypted(std::rc::Rc::new(stream)));
            }
            Ok(Endpoint::Client(
                Client(socket),
                std::cell::Cell::new(state),
            ))
        })
    }

    pub(in crate::frontend::oir::owned) fn poll_connect(
        &self,
        file: &FileDescriptor,
    ) -> Result<std::result::Result<(), i32>> {
        let Some(node) = self.locate_file(file)? else {
            return Ok(Err(9));
        };
        // SAFETY: Only a live TCP node has a tail containing an Endpoint.
        let endpoint = unsafe {
            if node.as_ref().capacity != TCP_NODE {
                return Ok(Err(22));
            }
            &*node.as_ptr().add(1).cast::<Endpoint>()
        };
        let status = match endpoint {
            Endpoint::Client(socket, state) => {
                // SAFETY: The registry owns this socket throughout the poll.
                // The state cell is exclusively updated by this call.
                unsafe { oxid_connect_poll(socket.0, std::ptr::null_mut(), state.as_ptr()) }
            }
            #[cfg(target_os = "linux")]
            Endpoint::Encrypted(session) => session.poll_connect(),
            _ => return Ok(Err(22)),
        };
        Ok(match status {
            0 => Ok(()),
            code => Err(code),
        })
    }

    pub(in crate::frontend::oir::owned) fn listen_loopback(
        &mut self,
        port: i32,
    ) -> Result<OpenValue> {
        if !supported_host() {
            return Ok(OpenValue::Error(38));
        }
        if !(1..=65535).contains(&port) {
            return Ok(OpenValue::Error(22));
        }
        self.open_endpoint(|| Endpoint::listen(port as u16))
    }

    pub(in crate::frontend::oir::owned) fn try_accept(
        &mut self,
        file: &FileDescriptor,
    ) -> Result<OpenValue> {
        let Some(node) = self.locate_file(file)? else {
            return Ok(OpenValue::Error(9));
        };
        // SAFETY: This live, registered tail has been initialized with an Endpoint.
        // Reserving another header never reallocates any existing payload.
        let (listener, identity) = unsafe {
            if node.as_ref().capacity != TCP_NODE {
                return Ok(OpenValue::Error(22));
            }
            let Endpoint::Listener(listener, identity) = &*node.as_ptr().add(1).cast::<Endpoint>()
            else {
                return Ok(OpenValue::Error(22));
            };
            (listener, identity)
        };
        self.open_endpoint(|| Endpoint::accept(listener, identity))
    }

    pub(in crate::frontend::oir::owned) fn enable_tls(
        &self,
        file: &FileDescriptor,
        path: &[u8],
    ) -> Result<std::result::Result<(), i32>> {
        let Some(node) = self.locate_file(file)? else {
            return Ok(Err(9));
        };
        // SAFETY: a live TCP node owns an initialized endpoint. The shared
        // borrow ends before any following operation can release the node.
        let endpoint = unsafe {
            if node.as_ref().capacity != TCP_NODE {
                return Ok(Err(22));
            }
            &*node.as_ptr().add(1).cast::<Endpoint>()
        };
        let Endpoint::Listener(_, identity) = endpoint else {
            return Ok(Err(22));
        };
        #[cfg(target_os = "linux")]
        {
            if identity.get().is_some() {
                return Ok(Err(22));
            }
            Ok(tls::Context::load(path).and_then(|ctx| identity.set(ctx).map_err(|_| 22)))
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (identity, path);
            Ok(Err(38))
        }
    }

    fn open_endpoint(
        &mut self,
        open: impl FnOnce() -> std::io::Result<Endpoint>,
    ) -> Result<OpenValue> {
        let node = match self.reserve_file_node(
            TCP_NODE,
            TCP_CONTROL,
            ALLOCATION_CHARGE + u64::from(TCP_CONTROL),
        )? {
            Ok(node) => node,
            Err(value) => return Ok(value),
        };
        let endpoint = match open() {
            Ok(value) => value,
            Err(error) => {
                self.unlink(node);
                return Ok(OpenValue::Error(code(error)));
            }
        };
        // SAFETY: The node has reserved space for exactly one Endpoint.
        // Its closed marker changes only after the endpoint is initialized.
        let identity = unsafe {
            node.as_ptr().add(1).cast::<Endpoint>().write(endpoint);
            (*node.as_ptr()).initialized = 0;
            (*node.as_ptr()).identity
        };
        Ok(OpenValue::Opened(FileDescriptor {
            identity,
            reserved: 0,
        }))
    }
}

impl Handle {
    pub(super) fn wait(self, milliseconds: i32) -> std::result::Result<(), i32> {
        if milliseconds < 0 {
            return Err(22);
        }
        platform::wait(self, milliseconds)
    }

    pub(super) fn read(self, bytes: &mut [u8]) -> std::result::Result<usize, i32> {
        if bytes.is_empty() {
            return Ok(0);
        }
        platform::read(self, bytes)
    }

    pub(super) fn write(self, bytes: &[u8]) -> std::result::Result<usize, i32> {
        if bytes.is_empty() {
            return Ok(0);
        }
        platform::write(self, bytes)
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod platform {
    use super::{code, Handle};

    fn checked(count: isize) -> Result<usize, i32> {
        if count < 0 {
            Err(code(std::io::Error::last_os_error()))
        } else {
            Ok(count as usize)
        }
    }

    pub(super) fn wait(socket: Handle, ms: i32) -> Result<(), i32> {
        let mut pfd = libc::pollfd {
            fd: socket.0 as i32,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: One pollfd, valid until the call returns.
        match checked(unsafe { libc::poll(&mut pfd, 1, ms) } as isize)? {
            0 => Err(11),
            _ if pfd.revents & libc::POLLNVAL != 0 => Err(9),
            _ => Ok(()),
        }
    }

    pub(super) fn read(socket: Handle, bytes: &mut [u8]) -> Result<usize, i32> {
        // SAFETY: The output slice is exclusively borrowed for this call.
        checked(unsafe { libc::recv(socket.0 as i32, bytes.as_mut_ptr().cast(), bytes.len(), 0) })
    }

    pub(super) fn write(socket: Handle, bytes: &[u8]) -> Result<usize, i32> {
        #[cfg(target_os = "linux")]
        let flags = libc::MSG_NOSIGNAL;
        #[cfg(target_os = "macos")]
        let flags = 0;
        // SAFETY: The input slice is readable for its full extent.
        checked(unsafe { libc::send(socket.0 as i32, bytes.as_ptr().cast(), bytes.len(), flags) })
    }
}

#[cfg(windows)]
mod platform {
    use super::Handle;
    #[repr(C)]
    struct PollFd {
        socket: usize,
        events: i16,
        revents: i16,
    }
    #[link(name = "ws2_32")]
    extern "system" {
        fn WSAPoll(fds: *mut PollFd, count: u32, timeout: i32) -> i32;
        fn WSAGetLastError() -> i32;
        fn recv(socket: usize, bytes: *mut u8, length: i32, flags: i32) -> i32;
        fn send(socket: usize, bytes: *const u8, length: i32, flags: i32) -> i32;
    }
    fn checked(count: i32) -> Result<usize, i32> {
        if count >= 0 {
            return Ok(count as usize);
        }
        // SAFETY: Retrieve the calling thread's most recent Winsock error.
        Err(match unsafe { WSAGetLastError() } {
            10035 => 11,
            10004 => 4,
            other => other,
        })
    }
    pub(super) fn wait(socket: Handle, ms: i32) -> Result<(), i32> {
        let mut pfd = PollFd {
            socket: socket.0,
            events: 0x0100,
            revents: 0,
        };
        // SAFETY: Exactly one WSAPOLLFD with POLLRDNORM.
        match checked(unsafe { WSAPoll(&mut pfd, 1, ms) })? {
            0 => Err(11),
            _ if pfd.revents & 4 != 0 => Err(9),
            _ => Ok(()),
        }
    }
    pub(super) fn read(socket: Handle, bytes: &mut [u8]) -> Result<usize, i32> {
        let length = i32::try_from(bytes.len()).map_err(|_| 22)?;
        // SAFETY: Winsock initialized by std::net. Extent checked above.
        checked(unsafe { recv(socket.0, bytes.as_mut_ptr(), length, 0) })
    }
    pub(super) fn write(socket: Handle, bytes: &[u8]) -> Result<usize, i32> {
        let length = i32::try_from(bytes.len()).map_err(|_| 22)?;
        // SAFETY: The borrowed input remains live for the duration of send.
        checked(unsafe { send(socket.0, bytes.as_ptr(), length, 0) })
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod platform {
    use super::Handle;
    pub(super) fn wait(_: Handle, _: i32) -> Result<(), i32> {
        Err(38)
    }
    pub(super) fn read(_: Handle, _: &mut [u8]) -> Result<usize, i32> {
        Err(38)
    }
    pub(super) fn write(_: Handle, _: &[u8]) -> Result<usize, i32> {
        Err(38)
    }
}
