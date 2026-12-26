//! File identities in the execution's existing intrusive resource registry.
//! A file is a distinct language resource; byte-buffer descriptors cannot name it.
use super::*;

#[path = "file_read_ahead.rs"]
mod ahead;
#[path = "child.rs"]
mod child;
#[path = "sqlite.rs"]
mod sqlite;
#[path = "tcp.rs"]
mod tcp;
use ahead::Worker;
use std::sync::Arc;

#[cfg(all(
    target_os = "windows",
    target_env = "msvc",
    target_arch = "x86_64",
    target_pointer_width = "64",
    target_endian = "little"
))]
#[path = "file_resources_windows.rs"]
mod windows;

pub(super) const fn supported_host() -> bool {
    cfg!(all(
        any(target_os = "linux", target_os = "macos"),
        target_pointer_width = "64",
        target_endian = "little",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )) || cfg!(all(
        target_os = "windows",
        target_env = "msvc",
        target_arch = "x86_64",
        target_pointer_width = "64",
        target_endian = "little"
    ))
}

pub(super) const FILE_NODE: u32 = u32::MAX;
pub(super) const CHILD_NODE: u32 = u32::MAX - 6;
pub(super) const CHILD_CONTROL: u32 = 8;
pub(super) const DB_NODE: u32 = u32::MAX - 5;
pub(super) const DB_CONTROL: u32 = 8;
pub(super) const TCP_NODE: u32 = u32::MAX - 4;
pub(super) const TCP_CONTROL: u32 = 16;
pub(super) const ASYNC_NODE: u32 = u32::MAX - 3;
pub(super) const ASYNC_CONTROL: u32 = ahead::CONTROL;
pub(super) const ASYNC_CHARGE: u64 = ALLOCATION_CHARGE + ASYNC_CONTROL as u64 + ahead::BYTES as u64;
pub(in crate::frontend::oir::owned) const PATH_BYTES: usize = 4096;

#[derive(Debug, PartialEq, Eq)]
#[repr(C)]
pub(in crate::frontend::oir::owned) struct FileDescriptor {
    identity: u64,
    reserved: u64,
}
impl FileDescriptor {
    pub(in crate::frontend::oir::owned) fn encoding(&self) -> [u8; 16] {
        let mut bytes = [0; 16];
        bytes[..8].copy_from_slice(&self.identity.to_le_bytes());
        bytes
    }
}
#[derive(Clone, Copy)]
pub(in crate::frontend::oir::owned) enum FileOpenMode {
    Read,
    ReadRegular,
    Async,
    Locked,
    Create,
    CreateNew,
    Append,
    Sqlite,
    Child,
    Connect,
    ConnectTls,
    ConnectTlsHost,
    ConnectTlsHostAsync,
}

pub(in crate::frontend::oir::owned) enum OpenValue {
    Opened(FileDescriptor),
    Error(i32),
    MemoryLimit,
    AllocationFailed,
}

impl OpenValue {
    pub(in crate::frontend::oir::owned) fn too_long() -> Self {
        #[cfg(target_os = "macos")]
        let code = libc::ENAMETOOLONG;
        #[cfg(target_os = "windows")]
        let code = 38;
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let code = 36;
        Self::Error(code)
    }
}

/// Synchronous helper family below FileDelivery. Path backing arrays are paid
/// by that caller; registry nodes remain charged to the shared heap ledger.
#[allow(dead_code)]
struct HelperCarriers {
    heap_argument: *mut Heap,
    descriptor_arguments: [&'static FileDescriptor; 3],
    byte_argument: &'static [u8],
    open_mode: FileOpenMode,
    fuel_argument: &'static mut usize,
    decoded_descriptor: FileDescriptor,
    descriptor_return: Result<FileDescriptor>,
    locate_return: Result<Option<NonNull<Header>>>,
    selected_node: Option<NonNull<Header>>,
    active_node: NonNull<Header>,
    cursor: *mut Header,
    selected_header: &'static Header,
    file_fd_return: Result<Option<i32>>,
    selected_fd: Option<i32>,
    access: FileAccess,
    access_return: Result<FileAccess>,
    raw_open_return: Result<OpenValue>,
    raw_attempt_return: Result<std::result::Result<usize, i32>>,
    raw_status_return: Result<std::result::Result<(), i32>>,
    close_node_return: std::result::Result<(), i32>,
    os_error: std::io::Error,
    os_error_code: Option<i32>,
    syscall_count: isize,
    syscall_fd: i32,
    syscall_flags: i32,
    allocation_layout: Layout,
    allocation: Option<NonNull<Header>>,
    allocation_identity: u64,
    work_products: [Option<usize>; 2],
    work_return: Result<usize>,
    ledger_sum: Option<u64>,
    encoded_descriptor: [u8; 16],
    descriptor_slice_return: Result<&'static [u8]>,
    descriptor_slice_option: Option<&'static [u8]>,
    descriptor_slice: &'static [u8],
    descriptor_words_return: [std::result::Result<[u8; 8], std::array::TryFromSliceError>; 2],
    descriptor_words: [[u8; 8]; 2],
}
pub(super) const fn helper_control_bytes() -> usize {
    size_of::<HelperCarriers>() + {
        #[cfg(all(
            target_os = "windows",
            target_env = "msvc",
            target_arch = "x86_64",
            target_pointer_width = "64",
            target_endian = "little"
        ))]
        {
            windows::control_bytes()
        }
        #[cfg(not(all(
            target_os = "windows",
            target_env = "msvc",
            target_arch = "x86_64",
            target_pointer_width = "64",
            target_endian = "little"
        )))]
        {
            0
        }
    }
}

/// Additional scalar roles of seek, admitted only for a seek-bearing witness.
#[allow(dead_code)]
struct SeekHelperCarriers {
    offset_argument: i64,
    syscall_offset: libc::off_t,
    syscall_return: libc::off_t,
}
pub(super) const fn seek_helper_control_bytes() -> usize {
    size_of::<SeekHelperCarriers>() + {
        #[cfg(all(
            target_os = "windows",
            target_env = "msvc",
            target_arch = "x86_64",
            target_pointer_width = "64",
            target_endian = "little"
        ))]
        {
            windows::seek_control_bytes()
        }
        #[cfg(not(all(
            target_os = "windows",
            target_env = "msvc",
            target_arch = "x86_64",
            target_pointer_width = "64",
            target_endian = "little"
        )))]
        {
            0
        }
    }
}

/// Additional roles used only by regular-file validation.
#[allow(dead_code)]
struct RegularFileCarriers {
    descriptor: i32,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    metadata: std::mem::MaybeUninit<libc::stat>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    file_mode: libc::mode_t,
    lock_mode: FileOpenMode,
    lock_result: std::result::Result<(), i32>,
    lock_arguments: (i32, i32),
    #[cfg(target_os = "windows")]
    lock_windows: (isize, u32, u32, u32, u32, u32),
    #[cfg(target_os = "windows")]
    os_handle: isize,
    #[cfg(target_os = "windows")]
    file_type: u32,
    #[cfg(all(
        target_os = "windows",
        target_env = "msvc",
        target_arch = "x86_64",
        target_pointer_width = "64",
        target_endian = "little"
    ))]
    file_info: std::mem::MaybeUninit<windows::FileStandardInfo>,
    syscall_result: i32,
    validation: std::result::Result<(), i32>,
    errno_value: i32,
}

pub(in crate::frontend::oir::owned) const fn regular_file_control_bytes() -> usize {
    size_of::<RegularFileCarriers>()
}

impl Heap {
    fn locate_file(&self, value: &FileDescriptor) -> Result<Option<NonNull<Header>>> {
        if value.reserved != 0 {
            return Err(Failure::Descriptor);
        }
        if value.identity == 0 {
            return Ok(None);
        }
        let mut cursor = self.head;
        while let Some(node) = NonNull::new(cursor) {
            // SAFETY: Only this execution links and releases these live nodes.
            let header = unsafe { node.as_ref() };
            if header.identity == value.identity {
                return if matches!(
                    header.capacity,
                    FILE_NODE | ASYNC_NODE | TCP_NODE | DB_NODE | CHILD_NODE
                ) && header.initialized <= i32::MAX as u32
                {
                    Ok(Some(node))
                } else {
                    Err(Failure::Descriptor)
                };
            }
            cursor = header.next;
        }
        Err(Failure::Descriptor)
    }
    pub(in crate::frontend::oir::owned) fn file_descriptor(
        &self,
        bytes: &[u8],
    ) -> Result<FileDescriptor> {
        let bytes = bytes.get(..16).ok_or(Failure::Descriptor)?;
        let value = FileDescriptor {
            identity: u64::from_le_bytes(bytes[..8].try_into().unwrap()),
            reserved: u64::from_le_bytes(bytes[8..16].try_into().unwrap()),
        };
        self.locate_file(&value)?;
        Ok(value)
    }
    #[cfg(test)]
    pub(in crate::frontend::oir::owned) fn file_open(
        &mut self,
        path: &[u8],
        create: bool,
        fuel: &mut usize,
    ) -> Result<OpenValue> {
        let mode = if create {
            FileOpenMode::Create
        } else {
            FileOpenMode::Read
        };
        self.file_open_mode(path, mode, fuel)
    }

    fn reserve_file_node(
        &mut self,
        class: u32,
        control: u32,
        charge: u64,
    ) -> Result<std::result::Result<NonNull<Header>, OpenValue>> {
        if self
            .ledger
            .live_bytes
            .checked_add(charge)
            .is_none_or(|n| n > self.limit)
        {
            return Ok(Err(OpenValue::MemoryLimit));
        }
        if self.next_identity == u64::MAX {
            return Err(Failure::IdentityExhausted);
        }
        if self.fail(Boundary::Allocate) {
            return Ok(Err(OpenValue::AllocationFailed));
        }
        // SAFETY: The header and optional resource slot have a checked layout.
        let Some(node) =
            NonNull::new(unsafe { alloc(allocation_layout(control)).cast::<Header>() })
        else {
            return Ok(Err(OpenValue::AllocationFailed));
        };
        let identity = self.next_identity;
        // Register the pending allocation before any subsequent failure;
        // its closed marker makes fatal cleanup safe before open succeeds.
        // SAFETY: The fresh header and the exclusively held list are writable.
        unsafe {
            ptr::write(
                node.as_ptr(),
                Header {
                    next: self.head,
                    previous: ptr::null_mut(),
                    identity,
                    capacity: class,
                    initialized: u32::MAX,
                },
            );
            if !self.head.is_null() {
                (*self.head).previous = node.as_ptr();
            }
        }
        self.head = node.as_ptr();
        self.next_identity += 1;
        self.ledger.live_bytes += charge;
        self.ledger.live_allocations += 1;
        self.ledger.allocations += 1;
        self.ledger.peak_bytes = self.ledger.peak_bytes.max(self.ledger.live_bytes);
        // Test refusals must happen before open(O_TRUNC) can alter a file.
        if self.fail(Boundary::Initialize) || self.fail(Boundary::Commit) {
            self.unlink(node);
            return Ok(Err(OpenValue::AllocationFailed));
        }
        Ok(Ok(node))
    }
    fn readers_full(&self) -> bool {
        let mut count = 0;
        let mut cursor = self.head;
        while let Some(node) = NonNull::new(cursor) {
            // SAFETY: The interpreter alone owns and traverses registry links.
            let header = unsafe { node.as_ref() };
            count += usize::from(header.capacity == ASYNC_NODE);
            if count >= ahead::MAX_READERS {
                return true;
            }
            cursor = header.next;
        }
        false
    }

    pub(in crate::frontend::oir::owned) fn file_open_mode(
        &mut self,
        path: &[u8],
        mode: FileOpenMode,
        fuel: &mut usize,
    ) -> Result<OpenValue> {
        if path.len() >= PATH_BYTES {
            return Ok(OpenValue::too_long());
        }
        let work = path
            .len()
            .checked_mul(2)
            .and_then(|n| n.checked_add(1))
            .ok_or(Failure::Fuel)?;
        *fuel = fuel.checked_sub(work).ok_or(Failure::Fuel)?;
        if matches!(
            mode,
            FileOpenMode::Connect
                | FileOpenMode::ConnectTls
                | FileOpenMode::ConnectTlsHost
                | FileOpenMode::ConnectTlsHostAsync
        ) {
            return self.connect_ipv4(
                path,
                !matches!(mode, FileOpenMode::Connect),
                match mode {
                    FileOpenMode::ConnectTlsHost => 1,
                    FileOpenMode::ConnectTlsHostAsync => 2,
                    _ => 0,
                },
            );
        }
        if matches!(mode, FileOpenMode::Child) {
            return self.spawn_child(path);
        }
        if path.contains(&0) {
            return Ok(OpenValue::Error(22));
        }
        if matches!(mode, FileOpenMode::Sqlite) {
            return self.sqlite_open(path);
        }
        #[cfg(not(any(
            all(
                target_os = "windows",
                target_env = "msvc",
                target_arch = "x86_64",
                target_pointer_width = "64",
                target_endian = "little"
            ),
            all(
                any(target_os = "linux", target_os = "macos"),
                target_pointer_width = "64",
                target_endian = "little",
                any(target_arch = "x86_64", target_arch = "aarch64")
            )
        )))]
        {
            let _ = mode;
            return Ok(OpenValue::Error(38));
        }
        #[cfg(any(
            all(
                target_os = "windows",
                target_env = "msvc",
                target_arch = "x86_64",
                target_pointer_width = "64",
                target_endian = "little"
            ),
            all(
                any(target_os = "linux", target_os = "macos"),
                target_pointer_width = "64",
                target_endian = "little",
                any(target_arch = "x86_64", target_arch = "aarch64")
            )
        ))]
        {
            #[cfg(not(all(
                target_os = "windows",
                target_env = "msvc",
                target_arch = "x86_64",
                target_pointer_width = "64",
                target_endian = "little"
            )))]
            let mut terminated = [0u8; PATH_BYTES];
            #[cfg(not(all(
                target_os = "windows",
                target_env = "msvc",
                target_arch = "x86_64",
                target_pointer_width = "64",
                target_endian = "little"
            )))]
            terminated[..path.len()].copy_from_slice(path);
            let (class, control, charge) = if matches!(mode, FileOpenMode::Async) {
                if self.readers_full() {
                    return Ok(OpenValue::Error(11));
                }
                (ASYNC_NODE, ASYNC_CONTROL, ASYNC_CHARGE)
            } else {
                (FILE_NODE, 0, ALLOCATION_CHARGE)
            };
            let node = match self.reserve_file_node(class, control, charge)? {
                Ok(node) => node,
                Err(value) => return Ok(value),
            };
            // SAFETY: reserve_file_node registered this allocation.
            let identity = unsafe { node.as_ref().identity };
            #[cfg(not(all(
                target_os = "windows",
                target_env = "msvc",
                target_arch = "x86_64",
                target_pointer_width = "64",
                target_endian = "little"
            )))]
            let flags = libc::O_CLOEXEC
                | libc::O_NOCTTY
                | match mode {
                    FileOpenMode::Connect
                    | FileOpenMode::ConnectTls
                    | FileOpenMode::ConnectTlsHost
                    | FileOpenMode::ConnectTlsHostAsync => {
                        unreachable!("socket opened separately")
                    }
                    FileOpenMode::Child => unreachable!("child spawned separately"),
                    FileOpenMode::Sqlite => unreachable!("database opened separately"),
                    FileOpenMode::Read => libc::O_RDONLY,
                    FileOpenMode::Locked => libc::O_RDWR | libc::O_NONBLOCK | libc::O_CREAT,
                    FileOpenMode::ReadRegular | FileOpenMode::Async => {
                        libc::O_RDONLY | libc::O_NONBLOCK
                    }
                    FileOpenMode::Create => libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC,
                    FileOpenMode::CreateNew => libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
                    FileOpenMode::Append => libc::O_WRONLY | libc::O_CREAT | libc::O_APPEND,
                };
            #[cfg(not(all(
                target_os = "windows",
                target_env = "msvc",
                target_arch = "x86_64",
                target_pointer_width = "64",
                target_endian = "little"
            )))]
            // SAFETY: The path is NUL terminated; C varargs promote Darwin's u16 mode_t to int.
            let fd = unsafe { libc::open(terminated.as_ptr().cast(), flags, 0o600 as libc::c_int) };
            #[cfg(not(all(
                target_os = "windows",
                target_env = "msvc",
                target_arch = "x86_64",
                target_pointer_width = "64",
                target_endian = "little"
            )))]
            if fd < 0 {
                let error = errno();
                self.unlink(node);
                return Ok(OpenValue::Error(error));
            }
            #[cfg(all(
                target_os = "windows",
                target_env = "msvc",
                target_arch = "x86_64",
                target_pointer_width = "64",
                target_endian = "little"
            ))]
            let fd = match windows::open(path, mode) {
                Ok(fd) => fd,
                Err(error) => {
                    self.unlink(node);
                    return Ok(OpenValue::Error(error));
                }
            };
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            if matches!(
                mode,
                FileOpenMode::ReadRegular | FileOpenMode::Async | FileOpenMode::Locked
            ) {
                if let Err(error) = require_regular(fd).and_then(|()| lock_if_requested(fd, mode)) {
                    // SAFETY: This descriptor has not entered the registry.
                    let _ = unsafe { libc::close(fd) };
                    self.unlink(node);
                    return Ok(OpenValue::Error(error));
                }
            }
            if class == ASYNC_NODE {
                let worker = match Worker::start(fd) {
                    Ok(worker) => worker,
                    Err(code) => {
                        let _ = close_fd(fd);
                        self.unlink(node);
                        return Ok(if code == 12 {
                            OpenValue::AllocationFailed
                        } else {
                            OpenValue::Error(code)
                        });
                    }
                };
                // SAFETY: Only this class reserves the aligned worker slot.
                // initialized stays closed until the slot is fully written.
                unsafe { node.as_ptr().add(1).cast::<Worker>().write(worker) };
            }
            // No fallible operation remains before ownership commit.
            // SAFETY: This execution owns the live pending registry header.
            unsafe {
                (*node.as_ptr()).initialized = fd as u32;
            }
            Ok(OpenValue::Opened(FileDescriptor {
                identity,
                reserved: 0,
            }))
        }
    }
    fn file_fd(&self, value: &FileDescriptor) -> Result<Option<i32>> {
        // The worker has exclusive access to asynchronous OS cursors.
        Ok(self.locate_file(value)?.and_then(|node| {
            // SAFETY: locate_file establishes live file membership.
            let header = unsafe { node.as_ref() };
            (header.capacity == FILE_NODE).then_some(header.initialized as i32)
        }))
    }
    pub(in crate::frontend::oir::owned) fn file_access(
        &self,
        value: &FileDescriptor,
    ) -> Result<FileAccess> {
        let Some(node) = self.locate_file(value)? else {
            return Ok(FileAccess::ordinary(None));
        };
        // SAFETY: A live asynchronous node has a fully initialized Worker.
        let header = unsafe { node.as_ref() };
        let kind = match header.capacity {
            ASYNC_NODE => {
                // SAFETY: A registered asynchronous file owns one initialized worker.
                let worker = unsafe { &*node.as_ptr().add(1).cast::<Worker>() };
                FileKind::Buffered(Arc::clone(&worker.reader))
            }
            DB_NODE | CHILD_NODE => FileKind::Ordinary(None),
            TCP_NODE => {
                // SAFETY: A registered socket owns one initialized endpoint.
                let endpoint = unsafe { &*node.as_ptr().add(1).cast::<tcp::Endpoint>() };
                endpoint.access()
            }
            _ => FileKind::Ordinary(Some(header.initialized as i32)),
        };
        Ok(FileAccess { kind, poll: false })
    }
    pub(in crate::frontend::oir::owned) fn file_sync(
        &self,
        value: &FileDescriptor,
    ) -> Result<std::result::Result<(), i32>> {
        let Some(fd) = self.file_fd(value)? else {
            return Ok(Err(9));
        };
        #[cfg(all(
            any(target_os = "linux", target_os = "macos"),
            target_pointer_width = "64",
            target_endian = "little",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ))]
        {
            // SAFETY: The live registry exclusively owns this OS descriptor.
            Ok(if unsafe { libc::fsync(fd) } < 0 {
                Err(errno())
            } else {
                Ok(())
            })
        }
        #[cfg(all(
            target_os = "windows",
            target_env = "msvc",
            target_arch = "x86_64",
            target_pointer_width = "64",
            target_endian = "little"
        ))]
        {
            Ok(windows::sync(fd))
        }
        #[cfg(not(any(
            all(
                target_os = "windows",
                target_env = "msvc",
                target_arch = "x86_64",
                target_pointer_width = "64",
                target_endian = "little"
            ),
            all(
                any(target_os = "linux", target_os = "macos"),
                target_pointer_width = "64",
                target_endian = "little",
                any(target_arch = "x86_64", target_arch = "aarch64")
            )
        )))]
        {
            let _ = fd;
            Ok(Err(38))
        }
    }
    pub(in crate::frontend::oir::owned) fn file_seek_absolute(
        &self,
        value: &FileDescriptor,
        offset: i64,
    ) -> Result<std::result::Result<(), i32>> {
        // Descriptor authority precedes both ordinary offset errors and I/O.
        let Some(fd) = self.file_fd(value)? else {
            return Ok(Err(9));
        };
        if offset < 0 {
            return Ok(Err(22));
        }
        #[cfg(all(
            any(target_os = "linux", target_os = "macos"),
            target_pointer_width = "64",
            target_endian = "little",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ))]
        {
            const {
                assert!(size_of::<libc::off_t>() == size_of::<i64>());
                assert!((-1i64 as libc::off_t) < 0);
            }
            // SAFETY: the checked registry owns fd; these admitted ABIs have
            // signed 64-bit off_t. SEEK_SET never accesses a source buffer.
            let position = unsafe { libc::lseek(fd, offset as libc::off_t, libc::SEEK_SET) };
            Ok(if position < 0 { Err(errno()) } else { Ok(()) })
        }
        #[cfg(all(
            target_os = "windows",
            target_env = "msvc",
            target_arch = "x86_64",
            target_pointer_width = "64",
            target_endian = "little"
        ))]
        {
            Ok(windows::seek(fd, offset))
        }
        #[cfg(not(any(
            all(
                target_os = "windows",
                target_env = "msvc",
                target_arch = "x86_64",
                target_pointer_width = "64",
                target_endian = "little"
            ),
            all(
                any(target_os = "linux", target_os = "macos"),
                target_pointer_width = "64",
                target_endian = "little",
                any(target_arch = "x86_64", target_arch = "aarch64")
            )
        )))]
        {
            let _ = fd;
            Ok(Err(38))
        }
    }
    pub(in crate::frontend::oir::owned) fn file_close(
        &mut self,
        value: &mut FileDescriptor,
    ) -> Result<std::result::Result<(), i32>> {
        let Some(mut node) = self.locate_file(value)? else {
            return Ok(Ok(()));
        };
        // SAFETY: Only this registry can close the live descriptor. Linux and Darwin
        // release the descriptor before reporting final close errors; never retry.
        let result = unsafe { close_node(node) };
        // Mark it closed before unlink, so cleanup cannot close a reused fd.
        unsafe {
            node.as_mut().initialized = u32::MAX;
        }
        self.unlink(node);
        value.identity = 0;
        Ok(result)
    }
}
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[inline(never)]
fn require_regular(fd: i32) -> std::result::Result<(), i32> {
    let mut metadata = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: fd is live and the kernel initializes metadata on success.
    if unsafe { libc::fstat(fd, metadata.as_mut_ptr()) } < 0 {
        return Err(errno());
    }
    let mode = unsafe { metadata.assume_init_ref() }.st_mode & libc::S_IFMT;
    match mode {
        libc::S_IFREG => Ok(()),
        libc::S_IFDIR => Err(libc::EISDIR),
        _ => Err(libc::EINVAL),
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn lock_if_requested(fd: i32, mode: FileOpenMode) -> std::result::Result<(), i32> {
    if matches!(mode, FileOpenMode::Locked) {
        // SAFETY: fd is a live regular file. Its owner releases the lock on close.
        if unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            let error = errno();
            return Err(if error == libc::EWOULDBLOCK {
                11
            } else {
                error
            });
        }
    }
    Ok(())
}

fn errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(5)
}

/// The caller owns a live registry header and will unlink it exactly once.
pub(super) unsafe fn close_node(node: NonNull<Header>) -> std::result::Result<(), i32> {
    let header = unsafe { node.as_ref() };
    if header.initialized == u32::MAX {
        return Ok(());
    }
    if header.capacity == CHILD_NODE {
        // SAFETY: a live child node owns its initialized process handle.
        return unsafe { child::close(node) };
    }
    if header.capacity == DB_NODE {
        // SAFETY: a live database node owns one initialized connection.
        unsafe { ptr::drop_in_place(node.as_ptr().add(1).cast::<sqlite::Connection>()) };
        return Ok(());
    }
    if header.capacity == TCP_NODE {
        // SAFETY: The live node owns one initialized endpoint. It is dropped
        // once here and the caller prevents another close before unlinking.
        unsafe { ptr::drop_in_place(node.as_ptr().add(1).cast::<tcp::Endpoint>()) };
        return Ok(());
    }
    if header.capacity == ASYNC_NODE {
        // SAFETY: A live asynchronous node owns one initialized worker.
        // Move it out exactly once before closing or reusing the descriptor.
        unsafe { node.as_ptr().add(1).cast::<Worker>().read() }.stop();
    }
    close_fd(header.initialized as i32)
}

fn close_fd(fd: i32) -> std::result::Result<(), i32> {
    #[cfg(all(
        any(target_os = "linux", target_os = "macos"),
        target_pointer_width = "64",
        target_endian = "little",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    {
        // SAFETY: The registry owns this descriptor; no retry is performed.
        if unsafe { libc::close(fd) } < 0 {
            Err(errno())
        } else {
            Ok(())
        }
    }
    #[cfg(all(
        target_os = "windows",
        target_env = "msvc",
        target_arch = "x86_64",
        target_pointer_width = "64",
        target_endian = "little"
    ))]
    {
        windows::close(fd)
    }
    #[cfg(not(any(
        all(
            target_os = "windows",
            target_env = "msvc",
            target_arch = "x86_64",
            target_pointer_width = "64",
            target_endian = "little"
        ),
        all(
            any(target_os = "linux", target_os = "macos"),
            target_pointer_width = "64",
            target_endian = "little",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )
    )))]
    {
        Err(38)
    }
}

enum FileKind {
    SocketError(i32),
    Ordinary(Option<i32>),
    Buffered(Arc<ahead::Reader>),
    Listening(tcp::Handle),
    Stream(tcp::Handle),
    #[cfg(target_os = "linux")]
    Encrypted(std::rc::Rc<tcp::tls::Session>),
}

/// A short-lived capability validated before the byte loan becomes active.
pub(in crate::frontend::oir::owned) struct FileAccess {
    kind: FileKind,
    poll: bool,
}
impl FileAccess {
    fn ordinary(fd: Option<i32>) -> Self {
        Self {
            kind: FileKind::Ordinary(fd),
            poll: false,
        }
    }

    pub(in crate::frontend::oir::owned) fn wait_readable(
        self,
        milliseconds: i32,
    ) -> std::result::Result<(), i32> {
        match self.kind {
            FileKind::SocketError(code) => Err(code),
            FileKind::Buffered(reader) => reader.wait(milliseconds),
            FileKind::Listening(socket) | FileKind::Stream(socket) => socket.wait(milliseconds),
            #[cfg(target_os = "linux")]
            FileKind::Encrypted(socket) => socket.wait(milliseconds),
            FileKind::Ordinary(fd) => Err(if fd.is_some() { 22 } else { 9 }),
        }
    }

    pub(in crate::frontend::oir::owned) fn polling(mut self, enabled: bool) -> Self {
        self.poll = enabled;
        self
    }

    pub(in crate::frontend::oir::owned) fn read(
        self,
        bytes: &mut [u8],
        fuel: &mut usize,
    ) -> Result<std::result::Result<usize, i32>> {
        *fuel = fuel.checked_sub(bytes.len()).ok_or(Failure::Fuel)?;
        let fd = match self.kind {
            FileKind::Buffered(reader) => return Ok(reader.read(bytes, self.poll)),
            FileKind::SocketError(code) => return Ok(Err(code)),
            FileKind::Listening(_) => return Ok(Err(22)),
            FileKind::Stream(socket) => return Ok(socket.read(bytes)),
            #[cfg(target_os = "linux")]
            FileKind::Encrypted(socket) => return Ok(socket.read(bytes)),
            FileKind::Ordinary(fd) => fd,
        };
        if self.poll && fd.is_some() {
            return Ok(Err(22));
        }
        let Some(fd) = fd else {
            return Ok(Err(9));
        };
        if bytes.is_empty() {
            return Ok(Ok(0));
        }
        #[cfg(all(
            any(target_os = "linux", target_os = "macos"),
            target_pointer_width = "64",
            target_endian = "little",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ))]
        {
            // SAFETY: The entire uniquely borrowed output extent is writable.
            let count = unsafe { libc::read(fd, bytes.as_mut_ptr().cast(), bytes.len()) };
            Ok(if count < 0 {
                Err(errno())
            } else {
                Ok(count as usize)
            })
        }
        #[cfg(all(
            target_os = "windows",
            target_env = "msvc",
            target_arch = "x86_64",
            target_pointer_width = "64",
            target_endian = "little"
        ))]
        {
            Ok(windows::read(fd, bytes))
        }
        #[cfg(not(any(
            all(
                target_os = "windows",
                target_env = "msvc",
                target_arch = "x86_64",
                target_pointer_width = "64",
                target_endian = "little"
            ),
            all(
                any(target_os = "linux", target_os = "macos"),
                target_pointer_width = "64",
                target_endian = "little",
                any(target_arch = "x86_64", target_arch = "aarch64")
            )
        )))]
        {
            let _ = fd;
            Ok(Err(38))
        }
    }
    pub(in crate::frontend::oir::owned) fn write(
        self,
        bytes: &[u8],
        fuel: &mut usize,
    ) -> Result<std::result::Result<usize, i32>> {
        *fuel = fuel.checked_sub(bytes.len()).ok_or(Failure::Fuel)?;
        let fd = match self.kind {
            FileKind::Buffered(_) => return Ok(Err(9)),
            FileKind::SocketError(code) => return Ok(Err(code)),
            FileKind::Listening(_) => return Ok(Err(22)),
            FileKind::Stream(socket) => return Ok(socket.write(bytes)),
            #[cfg(target_os = "linux")]
            FileKind::Encrypted(socket) => return Ok(socket.write(bytes)),
            FileKind::Ordinary(fd) => fd,
        };
        let Some(fd) = fd else {
            return Ok(Err(9));
        };
        if bytes.is_empty() {
            return Ok(Ok(0));
        }
        #[cfg(all(
            any(target_os = "linux", target_os = "macos"),
            target_pointer_width = "64",
            target_endian = "little",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ))]
        {
            // SAFETY: The borrowed input extent is initialized and readable.
            let count = unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len()) };
            Ok(if count < 0 {
                Err(errno())
            } else {
                Ok(count as usize)
            })
        }
        #[cfg(all(
            target_os = "windows",
            target_env = "msvc",
            target_arch = "x86_64",
            target_pointer_width = "64",
            target_endian = "little"
        ))]
        {
            Ok(windows::write(fd, bytes))
        }
        #[cfg(not(any(
            all(
                target_os = "windows",
                target_env = "msvc",
                target_arch = "x86_64",
                target_pointer_width = "64",
                target_endian = "little"
            ),
            all(
                any(target_os = "linux", target_os = "macos"),
                target_pointer_width = "64",
                target_endian = "little",
                any(target_arch = "x86_64", target_arch = "aarch64")
            )
        )))]
        {
            let _ = fd;
            Ok(Err(38))
        }
    }
}

#[cfg(test)]
#[path = "file_resource_tests.rs"]
mod tests;

#[cfg(all(
    test,
    target_os = "windows",
    target_env = "msvc",
    target_arch = "x86_64",
    target_pointer_width = "64",
    target_endian = "little"
))]
#[path = "file_resources_windows_tests.rs"]
mod windows_tests;
