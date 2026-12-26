#![cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
use super::*;
use std::{
    fs,
    os::unix::ffi::OsStrExt,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};
static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Path(PathBuf);
impl Path {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!(
            "oxid-file-resource-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )))
    }
    fn bytes(&self) -> &[u8] {
        self.0.as_os_str().as_bytes()
    }
}
impl Drop for Path {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
fn opened(heap: &mut Heap, path: &Path, create: bool) -> FileDescriptor {
    let mut fuel = usize::MAX;
    match heap.file_open(path.bytes(), create, &mut fuel).unwrap() {
        OpenValue::Opened(value) => value,
        _ => panic!("expected an opened file"),
    }
}
#[test]
fn file_registry_tracks_exact_allocations_and_releases_os_descriptors() {
    let mut fuel = usize::MAX;
    let path = Path::new();
    let mut heap = Heap::default();
    let mut output = opened(&mut heap, &path, true);
    let fd = heap.file_fd(&output).unwrap().unwrap();
    assert_eq!(heap.ledger.live_bytes, 32);
    // SAFETY: F_GETFD observes a descriptor owned by this test's private heap.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    assert!(flags >= 0 && flags & libc::FD_CLOEXEC != 0);
    let value = b"A\0\xFF";
    assert_eq!(
        heap.file_access(&output)
            .unwrap()
            .write(value, &mut fuel)
            .unwrap(),
        Ok(3)
    );
    assert_eq!(heap.file_sync(&output).unwrap(), Ok(()));
    let stale = output.encoding();
    assert_eq!(heap.file_close(&mut output).unwrap(), Ok(()));
    assert_eq!(output.encoding(), [0; 16]);
    assert_eq!(heap.file_close(&mut output).unwrap(), Ok(()));
    assert!(heap.file_descriptor(&stale).is_err());
    // SAFETY: F_GETFD checks that close released this fd before any reuse.
    assert_eq!(unsafe { libc::fcntl(fd, libc::F_GETFD) }, -1);
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::EBADF)
    );
    let input = opened(&mut heap, &path, false);
    let mut bytes = [0; 8];
    assert_eq!(
        heap.file_access(&input)
            .unwrap()
            .read(&mut bytes, &mut fuel)
            .unwrap(),
        Ok(3)
    );
    assert_eq!(&bytes[..3], value);
    assert_eq!(
        heap.file_access(&input)
            .unwrap()
            .read(&mut bytes, &mut fuel)
            .unwrap(),
        Ok(0)
    );
    heap.cleanup();
    assert_eq!(heap.ledger.live_bytes, 0);
    assert_eq!(heap.ledger.allocations, heap.ledger.releases);
    assert_eq!(heap.ledger.peak_bytes, 32);
}
#[test]
fn files_and_buffers_cannot_reinterpret_each_others_identities() {
    let mut fuel = usize::MAX;
    let path = Path::new();
    let mut heap = Heap::default();
    let file = opened(&mut heap, &path, true);
    let encoding = file.encoding();
    assert!(heap.descriptor(&encoding).is_err());
    let mut forged = encoding;
    forged[8] = 1;
    assert!(heap.file_descriptor(&forged).is_err());
    let mut buffer = Descriptor::empty();
    assert_eq!(
        heap.try_reserve(&mut buffer, 1, &mut fuel),
        Ok(GrowStatus::Ok)
    );
    let mut forged = buffer.encoding();
    forged[8..].fill(0);
    assert!(heap.file_descriptor(&forged).is_err());
    assert_eq!(heap.ledger.live_allocations, 2);
    heap.cleanup();
    assert_eq!(heap.ledger.live_allocations, 0);
    assert_eq!(heap.ledger.allocations, heap.ledger.releases);
}
#[test]
fn every_open_allocation_fault_precedes_truncation_and_returns_all_storage() {
    let mut fuel = usize::MAX;
    let path = Path::new();
    fs::write(&path.0, b"retained").unwrap();
    for boundary in [Boundary::Allocate, Boundary::Initialize, Boundary::Commit] {
        let mut heap = Heap {
            fault: Some((boundary, 0)),
            ..Default::default()
        };
        assert!(matches!(
            heap.file_open(path.bytes(), true, &mut fuel).unwrap(),
            OpenValue::AllocationFailed
        ));
        assert_eq!(fs::read(&path.0).unwrap(), b"retained");
        assert_eq!(heap.ledger.live_bytes, 0);
        assert_eq!(heap.ledger.allocations, heap.ledger.releases);
    }
    let mut heap = Heap {
        limit: 31,
        ..Default::default()
    };
    assert!(matches!(
        heap.file_open(path.bytes(), true, &mut fuel).unwrap(),
        OpenValue::MemoryLimit
    ));
    assert_eq!(fs::read(&path.0).unwrap(), b"retained");
    assert_eq!(heap.ledger.allocations, 0);
    heap.limit = 32;
    let mut file = opened(&mut heap, &path, true);
    assert_eq!(heap.ledger.live_bytes, 32);
    assert_eq!(heap.file_close(&mut file).unwrap(), Ok(()));
}
#[test]
fn open_validation_and_fuel_refuse_before_path_effects() {
    let mut fuel = usize::MAX;
    let path = Path::new();
    fs::write(&path.0, b"retained").unwrap();
    let mut heap = Heap::default();
    let cost = 2 * path.bytes().len() + 1;
    assert!(matches!(
        heap.file_open(path.bytes(), true, &mut (cost - 1)),
        Err(Failure::Fuel)
    ));
    assert_eq!(fs::read(&path.0).unwrap(), b"retained");
    let mut invalid = path.bytes().to_vec();
    invalid.extend_from_slice(b"\0suffix");
    assert!(matches!(
        heap.file_open(&invalid, true, &mut fuel).unwrap(),
        OpenValue::Error(22)
    ));
    assert_eq!(fs::read(&path.0).unwrap(), b"retained");
    assert!(matches!(
        heap.file_open(&[b'x'; 4096], true, &mut 0).unwrap(),
        OpenValue::Error(36)
    ));
    assert_eq!(heap.ledger.allocations, 0);
}

#[test]
fn asynchronous_file_accounting_and_cancellation_are_bounded() {
    let path = Path::new();
    fs::write(&path.0, b"private input").unwrap();
    let open = |heap: &mut Heap| {
        let mut fuel = usize::MAX;
        heap.file_open_mode(path.bytes(), FileOpenMode::Async, &mut fuel)
            .unwrap()
    };
    for boundary in [Boundary::Allocate, Boundary::Initialize, Boundary::Commit] {
        let mut heap = Heap {
            fault: Some((boundary, 0)),
            ..Default::default()
        };
        assert!(matches!(open(&mut heap), OpenValue::AllocationFailed));
        assert_eq!(heap.ledger.live_bytes, 0);
        assert_eq!(heap.ledger.allocations, heap.ledger.releases);
    }
    let mut heap = Heap {
        limit: ASYNC_CHARGE - 1,
        ..Default::default()
    };
    assert!(matches!(open(&mut heap), OpenValue::MemoryLimit));
    assert_eq!(heap.ledger.allocations, 0);
    heap.limit = 8 * ASYNC_CHARGE;
    let mut files = Vec::new();
    for count in 1..=8 {
        let OpenValue::Opened(file) = open(&mut heap) else {
            panic!("expected an asynchronous file");
        };
        files.push(file);
        assert_eq!(heap.ledger.live_bytes, ASYNC_CHARGE * count);
    }
    assert!(matches!(open(&mut heap), OpenValue::Error(11)));
    let mut file = files.pop().unwrap();
    let stale = file.encoding();
    assert_eq!(heap.file_sync(&file).unwrap(), Err(9));
    assert_eq!(heap.file_seek_absolute(&file, 0).unwrap(), Err(9));
    assert_eq!(heap.file_close(&mut file).unwrap(), Ok(()));
    assert!(heap.file_descriptor(&stale).is_err());
    assert_eq!(heap.ledger.live_bytes, 7 * ASYNC_CHARGE);
    assert!(matches!(open(&mut heap), OpenValue::Opened(_)));
    heap.cleanup();
    assert_eq!(heap.ledger.live_bytes, 0);
    assert_eq!(heap.ledger.allocations, heap.ledger.releases);
}

#[test]
fn asynchronous_reads_do_not_advance_on_fuel_refusal_or_empty_output() {
    let mut fuel = usize::MAX;
    let path = Path::new();
    let input: Vec<u8> = (0..3 * ahead::BYTES + 127)
        .map(|i| (i % 251) as u8)
        .collect();
    fs::write(&path.0, &input).unwrap();
    let mut heap = Heap::default();
    let OpenValue::Opened(mut file) = heap
        .file_open_mode(path.bytes(), FileOpenMode::Async, &mut fuel)
        .unwrap()
    else {
        panic!("expected an asynchronous file");
    };
    let access = |heap: &Heap| heap.file_access(&file).unwrap();
    let mut buffer = [0x55; 513];
    let mut insufficient = buffer.len() - 1;
    assert_eq!(
        access(&heap).read(&mut buffer, &mut insufficient),
        Err(Failure::Fuel)
    );
    assert_eq!(buffer, [0x55; 513]);
    assert_eq!(
        access(&heap).polling(true).read(&mut [], &mut fuel),
        Ok(Ok(0))
    );
    assert_eq!(access(&heap).write(b"x", &mut fuel), Ok(Err(9)));
    let mut output = Vec::new();
    loop {
        let n = access(&heap).read(&mut buffer, &mut fuel).unwrap().unwrap();
        if n == 0 {
            break;
        }
        output.extend_from_slice(&buffer[..n]);
        assert!(output.len() <= input.len());
    }
    assert_eq!(output, input);
    assert_eq!(
        access(&heap).polling(true).read(&mut buffer, &mut fuel),
        Ok(Ok(0))
    );
    assert_eq!(heap.file_close(&mut file), Ok(Ok(())));
    assert_eq!(heap.ledger.live_bytes, 0);
}

#[test]
fn loopback_refusals_leave_the_connection_queued_and_cleanup_drops_both_handles() {
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, TcpListener, TcpStream};
    use std::time::Duration;
    let mut heap = Heap::default();
    let mut fuel = usize::MAX;
    let charge = ALLOCATION_CHARGE + u64::from(TCP_CONTROL);
    for invalid in [-1, 0, 65536] {
        assert!(matches!(
            heap.listen_loopback(invalid),
            Ok(OpenValue::Error(22))
        ));
    }
    let reservation = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = reservation.local_addr().unwrap();
    let port = i32::from(address.port());
    assert!(matches!(
        heap.listen_loopback(port),
        Ok(OpenValue::Error(libc::EADDRINUSE))
    ));
    assert_eq!(heap.ledger.live_allocations, 0);
    drop(reservation);
    heap.limit = charge - 1;
    assert!(matches!(
        heap.listen_loopback(port),
        Ok(OpenValue::MemoryLimit)
    ));
    heap.limit = charge * 2;
    let OpenValue::Opened(mut server) = heap.listen_loopback(port).unwrap() else {
        panic!("listen failed");
    };
    assert!(matches!(
        heap.enable_tls(&server, b"a\0b"),
        Ok(Err(22 | 38))
    ));
    assert!(matches!(heap.try_accept(&server), Ok(OpenValue::Error(11))));
    assert_eq!(heap.ledger.live_bytes, charge);
    let mut client = TcpStream::connect(address).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    client.write_all(b"x").unwrap();
    heap.limit -= 1;
    assert!(matches!(
        heap.try_accept(&server),
        Ok(OpenValue::MemoryLimit)
    ));
    heap.limit += 1;
    for boundary in [Boundary::Allocate, Boundary::Initialize, Boundary::Commit] {
        heap.fault = Some((boundary, 0));
        assert!(matches!(
            heap.try_accept(&server),
            Ok(OpenValue::AllocationFailed)
        ));
        assert_eq!(heap.ledger.live_allocations, 1);
    }
    let OpenValue::Opened(stream) = heap.try_accept(&server).unwrap() else {
        panic!("connection was consumed during a refused allocation");
    };
    assert_eq!(heap.ledger.live_bytes, charge * 2);
    assert_eq!(heap.enable_tls(&stream, b"none").unwrap(), Err(22));
    assert_eq!(heap.file_sync(&stream).unwrap(), Err(9));
    assert_eq!(heap.file_seek_absolute(&stream, 0).unwrap(), Err(9));
    assert_eq!(
        heap.file_access(&server)
            .unwrap()
            .write(b"no", &mut fuel)
            .unwrap(),
        Err(22)
    );
    let mut data = [0];
    assert_eq!(
        heap.file_access(&stream).unwrap().wait_readable(2000),
        Ok(())
    );
    assert_eq!(
        heap.file_access(&stream).unwrap().read(&mut data, &mut 0),
        Err(Failure::Fuel)
    );
    assert_eq!(data, [0]);
    assert_eq!(
        heap.file_access(&stream)
            .unwrap()
            .read(&mut data, &mut fuel)
            .unwrap(),
        Ok(1)
    );
    assert_eq!(data, *b"x");
    let stale = server.encoding();
    assert_eq!(heap.file_close(&mut server).unwrap(), Ok(()));
    assert_eq!(heap.enable_tls(&server, b"none").unwrap(), Err(9));
    assert!(matches!(heap.try_accept(&server), Ok(OpenValue::Error(9))));
    assert!(heap.file_descriptor(&stale).is_err());
    heap.cleanup();
    assert_eq!(client.read(&mut data).unwrap(), 0);
    assert!(heap.file_descriptor(&stream.encoding()).is_err());
    assert_eq!(heap.ledger.live_bytes, 0);
    assert_eq!(heap.ledger.allocations, heap.ledger.releases);
}

#[test]
fn sqlite_lifetime_rollback_and_statement_errors_leave_a_reusable_connection() {
    use crate::frontend::builtin_catalog::experimental::Function::{SqliteExecute, SqliteQueryI32};
    let path = Path::new();
    let mut heap = Heap::default();
    let open = |heap: &mut Heap| {
        let mut fuel = usize::MAX;
        heap.file_open_mode(path.bytes(), FileOpenMode::Sqlite, &mut fuel)
    };
    let charge = ALLOCATION_CHARGE + u64::from(DB_CONTROL);
    heap.limit = charge - 1;
    assert!(matches!(open(&mut heap), Ok(OpenValue::MemoryLimit)));
    heap.limit = 2 * charge;
    for boundary in [Boundary::Allocate, Boundary::Initialize, Boundary::Commit] {
        heap.fault = Some((boundary, 0));
        assert!(matches!(open(&mut heap), Ok(OpenValue::AllocationFailed)));
        assert_eq!(heap.ledger.live_allocations, 0);
        assert!(!path.0.exists());
    }
    let mut db = match open(&mut heap).unwrap() {
        OpenValue::Opened(db) => db,
        OpenValue::Error(38) => {
            // Builds without SQLite headers still enforce admission before opening.
            assert!(!path.0.exists());
            assert_eq!(heap.ledger.live_bytes, 0);
            return;
        }
        _ => panic!("cannot open temporary database"),
    };
    let OpenValue::Opened(other) = open(&mut heap).unwrap() else {
        panic!("cannot open second connection");
    };
    assert_eq!(heap.ledger.live_bytes, 2 * charge);
    assert_eq!(heap.file_sync(&db).unwrap(), Err(9));
    assert_eq!(heap.file_seek_absolute(&db, 0).unwrap(), Err(9));
    assert_eq!(heap.file_access(&db).unwrap().wait_readable(0), Err(9));
    for sql in [
        "CREATE TABLE t(n INTEGER)",
        "BEGIN IMMEDIATE",
        "INSERT INTO t VALUES(42)",
    ] {
        assert_eq!(
            heap.sqlite_run(&db, sql.as_bytes(), SqliteExecute),
            Ok(Ok(None))
        );
    }
    assert_eq!(
        heap.sqlite_run(&other, b"BEGIN IMMEDIATE", SqliteExecute),
        Ok(Err(5))
    );
    assert_eq!(
        heap.sqlite_run(&other, b"SELECT n FROM t", SqliteQueryI32),
        Ok(Ok(None))
    );
    assert_eq!(
        heap.sqlite_run(&db, b"SELECT n FROM t", SqliteQueryI32),
        Ok(Ok(Some(42)))
    );
    let stale = db.encoding();
    assert_eq!(heap.file_close(&mut db), Ok(Ok(())));
    assert_eq!(
        heap.sqlite_run(&db, b"SELECT 1", SqliteQueryI32),
        Ok(Err(9))
    );
    assert!(heap.file_descriptor(&stale).is_err());
    assert_eq!(
        heap.sqlite_run(&other, b"SELECT COUNT(*) FROM t", SqliteQueryI32),
        Ok(Ok(Some(0)))
    );
    for (sql, code) in [
        ("SELECT -2147483649", 25),
        ("SELECT ?", 21),
        ("SELECT 2 UNION ALL SELECT 4", 18),
        ("SELECT NULL", 20),
        ("SELECT 1; SELECT 2", 21),
    ] {
        assert_eq!(
            heap.sqlite_run(&other, sql.as_bytes(), SqliteQueryI32),
            Ok(Err(code))
        );
    }
    assert_eq!(
        heap.sqlite_run(&other, b"SELECT -2147483648", SqliteQueryI32),
        Ok(Ok(Some(i32::MIN)))
    );
    heap.cleanup();
    assert!(heap.file_descriptor(&other.encoding()).is_err());
    assert_eq!(heap.ledger.live_bytes, 0);
    assert_eq!(heap.ledger.allocations, heap.ledger.releases);
}

#[test]
fn process_admission_precedes_spawn_and_releases_exact_storage() {
    let path = Path::new();
    let mut args = b"/usr/bin/touch\0".to_vec();
    args.extend_from_slice(path.bytes());
    let mut heap = Heap::default();
    let spawn = |heap: &mut Heap| {
        let mut fuel = usize::MAX;
        heap.file_open_mode(&args, FileOpenMode::Child, &mut fuel)
    };
    let charge = ALLOCATION_CHARGE + u64::from(CHILD_CONTROL);
    heap.limit = charge - 1;
    assert!(matches!(spawn(&mut heap), Ok(OpenValue::MemoryLimit)));
    heap.limit = charge;
    for boundary in [Boundary::Allocate, Boundary::Initialize, Boundary::Commit] {
        heap.fault = Some((boundary, 0));
        assert!(matches!(spawn(&mut heap), Ok(OpenValue::AllocationFailed)));
        assert_eq!(heap.ledger.live_allocations, 0);
        assert_eq!(heap.ledger.live_bytes, 0);
    }
    let mut fuel = args.len() * 2;
    assert!(matches!(
        heap.file_open_mode(&args, FileOpenMode::Child, &mut fuel),
        Err(Failure::Fuel)
    ));
    assert!(!path.0.exists());
    let mut child = match spawn(&mut heap).unwrap() {
        OpenValue::Opened(handle) => handle,
        OpenValue::Error(38) => {
            assert_eq!(heap.ledger.live_bytes, 0);
            return;
        }
        _ => panic!("cannot launch touch"),
    };
    assert_eq!(heap.ledger.live_bytes, charge);
    assert_eq!(heap.file_sync(&child).unwrap(), Err(9));
    assert_eq!(heap.file_seek_absolute(&child, 0).unwrap(), Err(9));
    assert_eq!(heap.file_access(&child).unwrap().wait_readable(0), Err(9));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while heap.poll_child(&child, false).unwrap() == Err(11) {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(heap.poll_child(&child, false).unwrap(), Ok(0));
    assert!(path.0.exists());
    heap.file_close(&mut child).unwrap().unwrap();
    assert_eq!(heap.poll_child(&child, true).unwrap(), Err(9));
    assert_eq!(heap.ledger.live_bytes, 0);
    assert_eq!(heap.ledger.live_allocations, 0);
}

#[test]
fn outbound_tcp_reserves_space_before_connecting_and_balances_cleanup() {
    use std::net::{Ipv4Addr, TcpListener};
    let peer = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    peer.set_nonblocking(true).unwrap();
    let address = peer.local_addr().unwrap().to_string();
    let mut heap = Heap::default();
    let mut fuel = usize::MAX;
    let mode = FileOpenMode::Connect;
    for invalid in [
        "",
        "localhost:80",
        "127.0.1:80",
        "127.0.0.1",
        "127.0.0.1:",
        "127.0.0.1:0",
        "127.0.0.1:65536",
        "256.0.0.1:1",
        "1.2.3.4:+5",
        "1.2.3.4:5 ",
        "1.2.3.4:5\0",
        "1.2.3.4:05",
        "012.0.0.1:2",
        "1.2.3.4:1:2",
        "1..2.3:45",
        "2001:db8::1",
        "1.2.3.4:９",
    ] {
        assert!(
            matches!(
                heap.file_open_mode(invalid.as_bytes(), mode, &mut fuel),
                Ok(OpenValue::Error(22))
            ),
            "{invalid:?}"
        );
        assert_eq!(heap.ledger.live_allocations, 0);
    }
    let charge = ALLOCATION_CHARGE + u64::from(TCP_CONTROL);
    let mut short = address.len() * 2;
    assert!(matches!(
        heap.file_open_mode(address.as_bytes(), mode, &mut short),
        Err(Failure::Fuel)
    ));
    heap.limit = charge - 1;
    assert!(matches!(
        heap.file_open_mode(address.as_bytes(), mode, &mut fuel),
        Ok(OpenValue::MemoryLimit)
    ));
    assert_eq!(
        peer.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    heap.limit = charge;
    for _ in 0..3 {
        let OpenValue::Opened(mut client) = heap
            .file_open_mode(address.as_bytes(), mode, &mut fuel)
            .unwrap()
        else {
            panic!("connect failed")
        };
        assert_eq!(heap.ledger.live_bytes, charge);
        assert!(matches!(heap.try_accept(&client), Ok(OpenValue::Error(22))));
        assert_eq!(heap.enable_tls(&client, b"none").unwrap(), Err(22));
        assert_eq!(heap.file_close(&mut client).unwrap(), Ok(()));
        assert_eq!(heap.poll_connect(&client).unwrap(), Err(9));
    }
    assert_eq!(heap.ledger.live_bytes, 0);
    assert_eq!(heap.ledger.allocations, heap.ledger.releases);
}
