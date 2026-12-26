/* Darwin hides flock and LOCK_* in the strict POSIX feature set. */
#if defined(__APPLE__) && !defined(_DARWIN_C_SOURCE)
#define _DARWIN_C_SOURCE 1
#endif
#define _POSIX_C_SOURCE 200809L
#define OXID_BYTEBUF_TESTING
#define OXID_TCP_RUNTIME
#define OXID_TLS_RUNTIME
#define OXID_SQLITE_RUNTIME
#include <assert.h>
#include <pthread.h>
static pthread_mutex_t test_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t test_event = PTHREAD_COND_INITIALIZER;
static int pause_worker, worker_entered, worker_failure;
#include <errno.h>
#include <fcntl.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>
#include <unistd.h>

static int script_fd = -1, interrupt_read, interrupt_write, interrupt_close;
static int read_attempts, write_attempts, close_attempts, sync_error;
static ssize_t attempt_read(int fd, void *bytes, size_t length);
static ssize_t attempt_write(int fd, const void *bytes, size_t length);
static int attempt_close(int fd);
static int attempt_sync(int fd);
#define read attempt_read
#define write attempt_write
#define close attempt_close
#define fsync attempt_sync
#include "../native/typed_bytebuf.c"
#undef read
#undef write
#undef close
#undef fsync
static ssize_t attempt_read(int fd, void *bytes, size_t length) {
    assert(pthread_mutex_lock(&test_lock) == 0);
    if (pause_worker) {
        worker_entered = 1;
        assert(pthread_cond_signal(&test_event) == 0);
        while (pause_worker) assert(pthread_cond_wait(&test_event, &test_lock) == 0);
    }
    assert(pthread_mutex_unlock(&test_lock) == 0);
    if (worker_failure) { errno = EINTR; return -1; }
    if (fd == script_fd) { ++read_attempts; if (interrupt_read) { interrupt_read = 0; errno = EINTR; return -1; } }
    return read(fd, bytes, length);
}
static ssize_t attempt_write(int fd, const void *bytes, size_t length) {
    if (fd == script_fd) { ++write_attempts; if (interrupt_write) { interrupt_write = 0; errno = EINTR; return -1; } if (length > 2) length = 2; }
    return write(fd, bytes, length);
}
static int attempt_close(int fd) {
    if (fd == script_fd) {
        ++close_attempts;
        if (interrupt_close) { interrupt_close = 0; assert(close(fd) == 0); errno = EINTR; return -1; }
    }
    return close(fd);
}
static int attempt_sync(int fd) {
    if (fd == script_fd && sync_error) { errno = sync_error; return -1; }
    return fsync(fd);
}
static int32_t operation(int op, oxid_file *file, void *bytes, int32_t length, void *out) {
    uint64_t fuel = UINT64_MAX;
    return __oxid_file_delivery(op, file, bytes, length, &fuel, out, 7);
}
static void retained(void) {
    char bytes[8];
    int fd = open("keep.bin", O_RDONLY);
    assert(fd >= 0 && read(fd, bytes, sizeof(bytes)) == 8 && !memcmp(bytes, "retained", 8));
    assert(close(fd) == 0);
}
static void locked_file_lifetime(void) {
    char path[] = "locked.bin";
    oxid_file_open_result owner, other;
    oxid_binary_result result;
    char input[] = "data";
    for (int i = 0; i < 32; ++i) {
        assert(operation(9, NULL, path, 10, &owner) == 0 && owner.tag == 0);
        assert(operation(3, &owner.value.file, input, 4, &result) == 0);
        assert(result.tag == 0 && result.value == 4);
        for (int j = 0; j < 64; ++j) {
            assert(operation(9, NULL, path, 10, &other) == 0);
            assert(other.tag == 1 && other.value.error == 11);
            assert(execution_heap.ledger.live_allocations == 1 && execution_heap.ledger.live_bytes == 32);
        }
        if (i % 2) __oxid_file_drop(&owner.value.file);
        else assert(operation(5, &owner.value.file, NULL, 0, &result) == 0 && result.tag == 0);
        assert(operation(9, NULL, path, 10, &other) == 0 && other.tag == 0);
        char copy[4] = {0};
        assert(operation(2, &other.value.file, copy, 4, &result) == 0);
        assert(result.tag == 0 && result.value == 4 && !memcmp(copy, input, 4));
        oxid_heap_cleanup(&execution_heap);
        assert(execution_heap.ledger.live_allocations == 0 && execution_heap.ledger.live_bytes == 0);
        assert(execution_heap.ledger.allocations == execution_heap.ledger.releases);
    }
    assert(unlink(path) == 0);
}
static void collect_statement(oxid_file *db, int tag, int value) {
    for (int i = 0; i < 5000; ++i) {
        oxid_binary_result result;
        assert(operation(21, db, NULL, 0, &result) == 0);
        if (result.tag != 2 || result.value != -1) {
            assert(result.tag == tag && result.value == value);
            return;
        }
        struct timespec delay = {0, 1000000};
        nanosleep(&delay, NULL);
    }
    assert(0 && "timed out waiting for SQLite");
}

static void database_connections(void) {
    uint8_t name[] = "test.sqlite3";
    const int size = (int)sizeof(name) - 1;
    oxid_file_open_result opened, second;
    oxid_binary_result result;
    uint64_t charge = OXID_BYTEBUF_HEADER + OXID_DB_STORAGE;
    execution_heap.limit = charge - 1;
    assert(operation(16, NULL, name, size, &opened) == 0 && opened.tag == 2);
    execution_heap.limit = 2 * charge;
    for (int failure = ALLOCATE; failure <= COMMIT; ++failure) {
        execution_heap.fault_boundary = failure;
        assert(operation(16, NULL, name, size, &opened) == 0 && opened.tag == 3);
        assert(access((char *)name, F_OK) == -1 && errno == ENOENT);
    }
    execution_heap.fault_boundary = 0;
    assert(operation(16, NULL, name, size, &opened) == 0);
    if (opened.tag == 1 && opened.value.error == 38) return;
    assert(opened.tag == 0);
    oxid_file db = opened.value.file;
    assert(operation(16, NULL, name, size, &second) == 0 && second.tag == 0);
    oxid_file other = second.value.file;
    assert(execution_heap.ledger.live_bytes == 2 * charge);
    assert(operation(3, &db, name, size, &result) == 0 && result.tag == 1 && result.value == 9);
    assert(operation(11, &db, name, size, &result) == 0 && result.tag == 2 && result.value == 9);
    uint8_t create[] = "CREATE TABLE t(n INTEGER)";
    uint64_t cost = sizeof(create) - 1 + 7;
    uint64_t fuel = cost - 1;
    assert(__oxid_file_delivery(17, &db, create, sizeof(create) - 1, &fuel, &result, 7)
           == OXID_BUFFER_FUEL && fuel == cost - 1);
    fuel = cost;
    assert(__oxid_file_delivery(17, &db, create, sizeof(create) - 1, &fuel, &result, 7) == 0 &&
           result.tag == 0 && fuel == 0);
#define DB_CALL(op, file, sql, tagno, value_) do { \
        assert(operation(op, &(file), (void *)(sql), (int)sizeof(sql) - 1, &result) == 0); \
        assert(result.tag == (tagno) && result.value == (value_)); \
    } while (0)
    DB_CALL(17, db, "BEGIN IMMEDIATE", 0, 0);
    DB_CALL(17, other, "BEGIN IMMEDIATE", 1, 5);
    DB_CALL(17, db, "INSERT INTO t VALUES(7)", 0, 0);
    DB_CALL(18, db, "SELECT n FROM t", 0, 7);
    DB_CALL(18, other, "SELECT n FROM t", 1, 0);
    __oxid_file_drop(&db);
    DB_CALL(18, db, "SELECT 1", 2, 9);
    DB_CALL(18, other, "SELECT COUNT(*) FROM t", 0, 0);
    DB_CALL(17, other, "INSERT INTO t VALUES(2); DELETE FROM t", 1, 21);
    DB_CALL(18, other, "INSERT INTO t VALUES(3) RETURNING n", 2, 8);
    DB_CALL(18, other, "SELECT COUNT(*) FROM t", 0, 0);
    DB_CALL(18, other, "SELECT NULL", 2, 20);
    DB_CALL(18, other, "SELECT 42.5", 2, 20);
    DB_CALL(18, other, "SELECT 1,2", 2, 20);
    DB_CALL(18, other, "SELECT 1 UNION ALL SELECT 2", 2, 18);
    DB_CALL(18, other, "SELECT 1\0", 2, 21);
    DB_CALL(18, other, "SELECT ?1", 2, 21);
    DB_CALL(18, other, "SELECT 2147483648", 2, 25);
    DB_CALL(18, other, "SELECT -2147483648", 0, INT32_MIN);
    DB_CALL(18, other, "SELECT 2147483647", 0, INT32_MAX);
    DB_CALL(18, other, "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n) SELECT sum(x) FROM n", 2, 9);
    DB_CALL(18, other, "SELECT 42", 0, 42);
    DB_CALL(17, other, "BEGIN IMMEDIATE", 0, 0);
    DB_CALL(17, other, "INSERT INTO t VALUES(17)", 0, 0);
    DB_CALL(17, other, "COMMIT", 0, 0);
    oxid_heap_cleanup(&execution_heap);
    assert(execution_heap.ledger.live_bytes == 0);
    assert(operation(16, NULL, name, size, &opened) == 0 && opened.tag == 0);
    db = opened.value.file;
    DB_CALL(18, db, "SELECT n FROM t", 0, 17);
    uint8_t query[] = "SELECT 42";
    assert(operation(21, &db, NULL, 0, &result) == 0 && result.tag == 2 && result.value == 21);
    fuel = sizeof(query) - 1;
    assert(__oxid_file_delivery(20, &db, query, sizeof(query)-1, &fuel, &result, 1)
           == OXID_BUFFER_FUEL && fuel == sizeof(query)-1);
    DB_CALL(20, db, query, 0, 0);
    memset(query, 0, sizeof(query));
    DB_CALL(20, db, "SELECT 0", 1, 21);
    DB_CALL(17, db, "DELETE FROM t", 1, 21);
    DB_CALL(18, db, "SELECT 13", 2, 21);
    collect_statement(&db, 0, 42);
    DB_CALL(20, db, "SELECT 1 WHERE 0", 0, 0);
    collect_statement(&db, 1, 0);
    DB_CALL(20, db, "SELECT 2147483648", 0, 0);
    collect_statement(&db, 2, 25);
    DB_CALL(20, db, "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n) SELECT sum(x) FROM n", 0, 0);
    assert(operation(22, &db, NULL, 0, &result) == 0 && result.tag == 0);
    collect_statement(&db, 2, 9);
    assert(operation(22, &db, NULL, 0, &result) == 0 && result.tag == 1 && result.value == 21);
    DB_CALL(19, db, "BEGIN IMMEDIATE", 0, 0);
    collect_statement(&db, 1, 0);
    DB_CALL(19, db, "UPDATE t SET n=77", 0, 0);
    collect_statement(&db, 1, 0);
    DB_CALL(18, db, "SELECT n FROM t", 0, 77);
    DB_CALL(20, db, "SELECT 42", 0, 0);
    __oxid_file_drop(&db);
    assert(operation(21, &db, NULL, 0, &result) == 0 && result.tag == 2 && result.value == 9);
    execution_heap.limit = 9 * charge;
    oxid_file pool[9];
    for (int i = 0; i < 9; ++i) {
        assert(operation(16, NULL, name, size, &opened) == 0 && opened.tag == 0);
        pool[i] = opened.value.file;
        if (i < 8) DB_CALL(20, pool[i], "SELECT n FROM t", 0, 0);
    }
    DB_CALL(20, pool[8], "SELECT 1", 1, -2);
    for (int i = 0; i < 8; ++i) collect_statement(&pool[i], 0, 17);
    DB_CALL(20, pool[8], "SELECT 1", 1, -2);
    __oxid_file_drop(&pool[0]);
    DB_CALL(20, pool[8], "SELECT -1", 0, 0);
    collect_statement(&pool[8], 0, -1);
    for (int i = 1; i < 9; ++i)
        DB_CALL(20, pool[i], "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n) SELECT sum(x) FROM n", 0, 0);
    oxid_heap_cleanup(&execution_heap);
    assert(execution_heap.ledger.live_bytes == 0);
    assert(execution_heap.ledger.allocations == execution_heap.ledger.releases);
    assert(unlink((char *)name) == 0);
#undef DB_CALL
}

static void loopback_connections(void) {
    struct sockaddr_in address;
    memset(&address, 0, sizeof(address));
    address.sin_family = AF_INET;
    address.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    socklen_t length = sizeof(address);
    int probe = socket(AF_INET, SOCK_STREAM, 0);
    assert(probe >= 0 && bind(probe, (struct sockaddr *)&address, length) == 0);
    assert(getsockname(probe, (struct sockaddr *)&address, &length) == 0);
    int port = ntohs(address.sin_port);
    assert(port > 0 && close(probe) == 0);

    oxid_file_open_result bound, accepted;
    oxid_binary_result result;
    uint64_t charge = OXID_BYTEBUF_HEADER + OXID_TCP_STORAGE;
    assert(operation(13, NULL, NULL, 0, &bound) == 0 && bound.tag == 1 && bound.value.error == EINVAL);
    assert(operation(13, NULL, NULL, 65536, &bound) == 0 && bound.tag == 1 && bound.value.error == EINVAL);
    execution_heap.limit = charge - 1;
    assert(operation(13, NULL, NULL, port, &bound) == 0 && bound.tag == 2);
    execution_heap.limit = charge * 2;
    assert(operation(13, NULL, NULL, port, &bound) == 0 && bound.tag == 0);
    oxid_file server = bound.value.file;
    uint8_t invalid_path[] = {'a', 0, 'b'};
    uint64_t tls_fuel = 9;
    assert(__oxid_file_delivery(15, &server, invalid_path, 3, &tls_fuel, &result, 7)
           == OXID_BUFFER_FUEL && tls_fuel == 9);
    ++tls_fuel;
    assert(__oxid_file_delivery(15, &server, invalid_path, 3, &tls_fuel, &result, 7) == 0 &&
           tls_fuel == 0 && result.tag == 1 && (result.value == 22 || result.value == 38));
    assert(operation(15, &server, (uint8_t *)&server, 1, &result) == OXID_BUFFER_DESCRIPTOR);
    oxid_socket local = endpoint_for(execution_heap.head)->handle;
    assert((fcntl(local, F_GETFD) & FD_CLOEXEC) != 0 && (fcntl(local, F_GETFL) & O_NONBLOCK) != 0);
    struct sockaddr_in actual;
    assert(getsockname(local, (struct sockaddr *)&actual, &length) == 0);
    assert(actual.sin_port == address.sin_port && actual.sin_addr.s_addr == address.sin_addr.s_addr);
    assert(operation(14, &server, NULL, 0, &accepted) == 0 && accepted.tag == 1 && accepted.value.error == 11);
    assert(operation(12, &server, NULL, 0, &result) == 0 && result.tag == 1 && result.value == 11);
    assert(operation(12, &server, NULL, -1, &result) == 0 && result.tag == 1 && result.value == EINVAL);
    int client = socket(AF_INET, SOCK_STREAM, 0);
    assert(client >= 0 && connect(client, (struct sockaddr *)&address, length) == 0);
    assert(operation(12, &server, NULL, 3000, &result) == 0 && result.tag == 0);

    /* Rejected admissions leave this same client in the accept queue. */
    uint64_t fuel = 6;
    assert(__oxid_file_delivery(14, &server, NULL, 0, &fuel, &accepted, 7) == OXID_BUFFER_FUEL);
    execution_heap.limit -= 1;
    assert(operation(14, &server, NULL, 0, &accepted) == 0 && accepted.tag == 2);
    execution_heap.limit += 1;
    for (int failure = ALLOCATE; failure <= COMMIT; failure++) {
        execution_heap.fault_boundary = failure;
        assert(operation(14, &server, NULL, 0, &accepted) == 0 && accepted.tag == 3);
        assert(execution_heap.ledger.live_bytes == charge);
    }
    assert(operation(14, &server, NULL, 0, &accepted) == 0 && accepted.tag == 0);
    oxid_file stream = accepted.value.file;
    assert(execution_heap.ledger.live_bytes == charge * 2);
    oxid_socket peer = endpoint_for(execution_heap.head)->handle;
    assert((fcntl(peer, F_GETFD) & FD_CLOEXEC) != 0 && (fcntl(peer, F_GETFL) & O_NONBLOCK) != 0);
    assert(operation(14, &stream, NULL, 0, &accepted) == 0 && accepted.tag == 1 && accepted.value.error == EINVAL);
    assert(operation(15, &stream, invalid_path, 3, &result) == 0 && result.tag == 1 && result.value == EINVAL);
    uint8_t byte = 0;
    assert(operation(11, &stream, &byte, 1, &result) == 0 && result.tag == 2 && result.value == 11);
    assert(operation(4, &stream, NULL, 0, &result) == 0 && result.tag == 1 && result.value == EBADF);
    assert(send(client, "x", 1, 0) == 1);
    assert(operation(12, &stream, NULL, 3000, &result) == 0 && result.tag == 0);
    assert(operation(2, &stream, &byte, 1, &result) == 0 && result.tag == 0 && result.value == 1 && byte == 'x');
    assert(operation(3, &stream, &byte, 1, &result) == 0 && result.tag == 0 && result.value == 1);
    assert(recv(client, &byte, 1, 0) == 1 && byte == 'x');
    __oxid_file_drop(&server);
    assert(operation(14, &server, NULL, 0, &accepted) == 0 && accepted.tag == 1 && accepted.value.error == EBADF);
    assert(operation(15, &server, invalid_path, 3, &result) == 0 && result.tag == 1 && result.value == EBADF);
    oxid_heap_cleanup(&execution_heap);
    assert(__oxid_file_valid(&stream) == OXID_BUFFER_DESCRIPTOR);
    assert(fcntl(peer, F_GETFD) < 0 && errno == EBADF);
    assert(fcntl(local, F_GETFD) < 0 && errno == EBADF);
    assert(close(client) == 0);
    assert(execution_heap.ledger.live_bytes == 0);
    assert(execution_heap.ledger.allocations == execution_heap.ledger.releases);
}

static void asynchronous_files(void) {
    char path[] = "async.bin";
    uint8_t data[OXID_READ_AHEAD_BYTES * 2 + 127];
    for (size_t i = 0; i < sizeof data; ++i) data[i] = (uint8_t)(i % 251);
    int fd = open(path, O_CREAT | O_TRUNC | O_WRONLY, 0600);
    assert(fd >= 0 && write(fd, data, sizeof data) == (ssize_t)sizeof data);
    assert(close(fd) == 0);
    oxid_file_open_result opened;
    oxid_binary_result result;
    uint8_t bytes[513];
    uint64_t charge = OXID_BYTEBUF_HEADER + OXID_READER_SIZE;
    execution_heap.limit = charge - 1;
    assert(operation(10, NULL, path, 9, &opened) == 0 && opened.tag == 2);
    assert(execution_heap.ledger.live_bytes == 0);
    execution_heap.limit = charge;
    for (int failure = ALLOCATE; failure <= COMMIT; failure++) {
        execution_heap.fault_boundary = failure;
        assert(operation(10, NULL, path, 9, &opened) == 0 && opened.tag == 3);
        assert(execution_heap.ledger.live_bytes == 0);
    }
    /* The producer cannot leave the mock system call until the owner
     * explicitly releases it. Polling must not wait or touch the output. */
    pause_worker = 1;
    assert(operation(10, NULL, path, 9, &opened) == 0 && opened.tag == 0);
    assert(execution_heap.ledger.live_bytes == charge);
    oxid_file file = opened.value.file;
    assert(pthread_mutex_lock(&test_lock) == 0);
    while (!worker_entered) assert(pthread_cond_wait(&test_event, &test_lock) == 0);
    assert(pthread_mutex_unlock(&test_lock) == 0);
    assert(operation(12, &file, NULL, -1, &result) == 0 && result.tag == 1 && result.value == EINVAL);
    assert(operation(12, &file, NULL, 0, &result) == 0 && result.tag == 1 && result.value == 11);
    struct timespec begin, end;
    assert(clock_gettime(CLOCK_MONOTONIC, &begin) == 0);
    assert(operation(12, &file, NULL, 15, &result) == 0 && result.tag == 1 && result.value == 11);
    assert(clock_gettime(CLOCK_MONOTONIC, &end) == 0);
    assert((end.tv_sec - begin.tv_sec) * 1000000000LL + end.tv_nsec - begin.tv_nsec >= 15000000);
    memset(bytes, 0xaa, sizeof bytes);
    assert(operation(11, &file, bytes, sizeof bytes, &result) == 0);
    assert(result.tag == 2 && result.value == 11);
    for (size_t i = 0; i < sizeof bytes; ++i) assert(bytes[i] == 0xaa);
    assert(operation(11, &file, NULL, 0, &result) == 0 && result.tag == 0 && !result.value);
    assert(operation(3, &file, bytes, 1, &result) == 0 && result.tag == 1 && result.value == EBADF);
    assert(operation(4, &file, NULL, 0, &result) == 0 && result.tag == 1 && result.value == EBADF);
    uint64_t fuel = 7;
    assert(__oxid_file_delivery(11, &file, bytes, 1, &fuel, &result, 7) == OXID_BUFFER_FUEL);
    assert(fuel == 7 && bytes[0] == 0xaa);
    assert(pthread_mutex_lock(&test_lock) == 0);
    pause_worker = 0;
    assert(pthread_cond_signal(&test_event) == 0);
    assert(pthread_mutex_unlock(&test_lock) == 0);
    assert(operation(12, &file, NULL, INT32_MAX, &result) == 0 && result.tag == 0);
    assert(operation(12, &file, NULL, 0, &result) == 0 && result.tag == 0);
    size_t total = 0;
    for (;;) {
        assert(operation(2, &file, bytes, sizeof bytes, &result) == 0);
        if (result.tag == 1) break;
        assert(result.tag == 0 && result.value > 0 && result.value <= (int)sizeof bytes);
        assert(total + (size_t)result.value <= sizeof data);
        assert(!memcmp(bytes, data + total, (size_t)result.value));
        total += (size_t)result.value;
    }
    assert(total == sizeof data);
    assert(operation(12, &file, NULL, 0, &result) == 0 && result.tag == 0);
    assert(operation(11, &file, bytes, 1, &result) == 0 && result.tag == 1);
    assert(operation(5, &file, NULL, 0, &result) == 0 && result.tag == 0);
    assert(execution_heap.ledger.live_bytes == 0);
    /* A terminal read failure must remain observable without resubmitting. */
    worker_failure = 1;
    assert(operation(10, NULL, path, 9, &opened) == 0 && opened.tag == 0);
    file = opened.value.file;
    assert(operation(12, &file, NULL, 10000, &result) == 0 && result.tag == 0);
    assert(operation(2, &file, bytes, 1, &result) == 0 && result.tag == 2 && result.value == EINTR);
    assert(operation(11, &file, bytes, 1, &result) == 0 && result.tag == 2 && result.value == EINTR);
    __oxid_file_drop(&file);
    worker_failure = 0;
    execution_heap.limit = OXID_BYTEBUF_LIMIT;
    int handles[OXID_MAX_READERS];
    for (int i = 0; i < OXID_MAX_READERS; ++i) {
        assert(operation(10, NULL, path, 9, &opened) == 0 && opened.tag == 0);
        handles[i] = (int)execution_heap.head->initialized;
    }
    assert(operation(10, NULL, path, 9, &opened) == 0 && opened.tag == 1 && opened.value.error == 11);
    __oxid_bytebuf_cleanup();
    for (int i = 0; i < OXID_MAX_READERS; ++i)
        assert(fcntl(handles[i], F_GETFD) == -1 && errno == EBADF);
    for (int i = 0; i < 128; ++i) {
        assert(operation(10, NULL, path, 9, &opened) == 0 && opened.tag == 0);
        __oxid_file_drop(&opened.value.file);
    }
    assert(execution_heap.ledger.live_bytes == 0);
    assert(execution_heap.ledger.allocations == execution_heap.ledger.releases);
    assert(unlink(path) == 0);
}

int main(void) {
    __oxid_bytebuf_start();
    int seed = open("keep.bin", O_WRONLY | O_CREAT | O_TRUNC, 0600);
    assert(seed >= 0 && write(seed, "retained", 8) == 8 && close(seed) == 0);
    const char path[] = "keep.bin";
    oxid_file_open_result opened;
    for (int boundary = 1; boundary <= 3; ++boundary) {
        execution_heap.fault_boundary = boundary;
        execution_heap.fault_skip = 0;
        assert(operation(1, NULL, (void *)path, 8, &opened) == 0 && opened.tag == 3);
        assert(execution_heap.ledger.live_allocations == 0 && execution_heap.ledger.live_bytes == 0);
        assert(execution_heap.ledger.allocations == execution_heap.ledger.releases);
        retained();
    }
    execution_heap.limit = 31;
    assert(operation(1, NULL, (void *)path, 8, &opened) == 0 && opened.tag == 2);
    retained();
    execution_heap.limit = OXID_BYTEBUF_LIMIT;
    uint64_t fuel = 31; /* 3*8+1 path work + 7 prepared return = 32 */
    assert(__oxid_file_delivery(1, NULL, (void *)path, 8, &fuel, &opened, 7) == OXID_BUFFER_FUEL);
    retained();
    const uint8_t invalid[] = "keep.bin\0suffix";
    assert(operation(1, NULL, (void *)invalid, sizeof(invalid) - 1, &opened) == 0);
    assert(opened.tag == 1 && opened.value.error == EINVAL);
    retained();
    assert(operation(0, NULL, "missing", 7, &opened) == 0 && opened.tag == 1 && opened.value.error == ENOENT);
    assert(execution_heap.ledger.live_allocations == 0 && execution_heap.ledger.peak_bytes == 32);
    execution_heap.next_identity = UINT64_MAX;
    assert(operation(1, NULL, (void *)path, 8, &opened) == OXID_BUFFER_IDENTITY);
    retained();
    execution_heap.next_identity = 1;
    fuel = 32;
    assert(__oxid_file_delivery(1, NULL, (void *)path, 8, &fuel, &opened, 7) == 0 && fuel == 0 && opened.tag == 0);
    oxid_file file = opened.value.file;
    assert(__oxid_file_valid(&file) == 0 && execution_heap.ledger.live_bytes == 32);
    script_fd = (int)execution_heap.head->initialized;
    assert(fcntl(script_fd, F_GETFD) & FD_CLOEXEC);
    oxid_binary_result result;
    interrupt_write = 1;
    assert(operation(3, &file, "abcd", 4, &result) == 0 && result.tag == 1 && result.value == EINTR && write_attempts == 1);
    assert(operation(3, &file, "abcd", 4, &result) == 0 && result.tag == 0 && result.value == 2 && write_attempts == 2);
    sync_error = ENOSPC;
    assert(operation(4, &file, NULL, 0, &result) == 0 && result.tag == 1 && result.value == ENOSPC);
    sync_error = 0;
    assert(operation(4, &file, NULL, 0, &result) == 0 && result.tag == 0);
    interrupt_close = 1;
    assert(operation(5, &file, NULL, 0, &result) == 0 && result.tag == 1 && result.value == EINTR);
    assert(file.identity == 0 && file.reserved == 0 && close_attempts == 1 && execution_heap.ledger.live_bytes == 0);
    assert(fcntl(script_fd, F_GETFD) == -1 && errno == EBADF);
    assert(operation(5, &file, NULL, 0, &result) == 0 && result.tag == 0 && close_attempts == 1);
    assert(operation(3, &file, NULL, 0, &result) == 0 && result.tag == 1 && result.value == EBADF);
    script_fd = -1;
    assert(operation(0, NULL, (void *)path, 8, &opened) == 0 && opened.tag == 0);
    file = opened.value.file;
    script_fd = (int)execution_heap.head->initialized;
    uint8_t bytes[4] = {0};
    interrupt_read = 1;
    assert(operation(2, &file, bytes, 4, &result) == 0 && result.tag == 2 && result.value == EINTR && read_attempts == 1);
    assert(operation(2, &file, bytes, 4, &result) == 0 && result.tag == 0 && result.value == 2 && !memcmp(bytes, "ab", 2));
    assert(operation(2, &file, bytes, 4, &result) == 0 && result.tag == 1);
    assert(operation(2, &file, NULL, 0, &result) == 0 && result.tag == 0 && result.value == 0);
    oxid_file forged = {file.identity, 1};
    assert(__oxid_file_valid(&forged) == OXID_BUFFER_DESCRIPTOR);
    oxid_bytebuf wrong = {file.identity, 1, 1};
    assert(__oxid_bytebuf_valid(&wrong) == OXID_BUFFER_DESCRIPTOR);
    assert(operation(2, &file, bytes, -1, &result) == OXID_BUFFER_BOUNDS);
    assert(operation(2, &file, bytes, 1, &file) == OXID_BUFFER_DESCRIPTOR);
    assert(operation(2, &file, &result, sizeof(result), &result) == OXID_BUFFER_DESCRIPTOR);
    int live_fd = script_fd;
    script_fd = -1;
    __oxid_bytebuf_cleanup();
    assert(fcntl(live_fd, F_GETFD) == -1 && errno == EBADF);
    assert(execution_heap.ledger.live_bytes == 0 && execution_heap.ledger.allocations == execution_heap.ledger.releases);
    __oxid_bytebuf_start();
    oxid_bytebuf buffer = {0, 0, 0};
    fuel = UINT64_MAX;
    assert(oxid_bytebuf_reserve(&execution_heap, &buffer, 1, &fuel) == 0);
    forged = (oxid_file){buffer.identity, 0};
    assert(__oxid_file_valid(&forged) == OXID_BUFFER_DESCRIPTOR);
    __oxid_bytebuf_cleanup();
    assert(unlink("keep.bin") == 0);
    __oxid_bytebuf_start();
    locked_file_lifetime();
    __oxid_bytebuf_cleanup();
    __oxid_bytebuf_start();
    database_connections();
    __oxid_bytebuf_cleanup();
    __oxid_bytebuf_start();
    loopback_connections();
    __oxid_bytebuf_cleanup();
    __oxid_bytebuf_start();
    asynchronous_files();
    __oxid_bytebuf_cleanup();
    return 0;
}
