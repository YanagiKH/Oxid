/* Included after experimental_bytebuf.c: files use the same checked registry,
 * allocation charge and execution lifetime, with a distinct resource class. */
#include <fcntl.h>
#include <sys/stat.h>
#if defined(_WIN32)
#include <io.h>
#include <stdio.h>
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
_Static_assert(sizeof(int) == 4 && sizeof(wchar_t) == 2 && sizeof(void *) == 8,
    "File runtime requires the MSVC x64 CRT ABI");
_Static_assert(_O_BINARY == 0x8000 && _O_NOINHERIT == 0x0080 && _O_WRONLY == 1
    && _O_RDWR == 2 && _O_CREAT == 0x0100 && _O_TRUNC == 0x0200 && _O_EXCL == 0x0400 && _O_APPEND == 0x0008
    && (_S_IREAD | _S_IWRITE) == 0x0180,
    "CRT flags must match the independent Rust adapter");
_Static_assert(EINVAL == 22 && ENOENT == 2 && EBADF == 9 && EEXIST == 17 && ENAMETOOLONG == 38,
    "CRT errors must match the independent Rust adapter");
#else
#include <sys/file.h>
/* Strict C11 on Linux can hide this POSIX flag. Darwin declares its own value. */
#ifndef O_CLOEXEC
#if defined(__linux__)
#define O_CLOEXEC 02000000
#else
#error "O_CLOEXEC is required for native file handles"
#endif
#endif
#endif

typedef struct { uint64_t identity, reserved; } oxid_file;
typedef struct {
    int32_t tag, padding;
    union { oxid_file file; int32_t error; } value;
} oxid_file_open_result;
_Static_assert(sizeof(oxid_file) == 16, "file identity carrier");
_Static_assert(sizeof(oxid_file_open_result) == 24, "file result carrier");
_Static_assert(offsetof(oxid_file_open_result, value) == 8, "file result payload");

/* One producer and one program owner. The producer only reads fd and
 * writes its private block. The owner never lends it a program pointer. */
#if defined(_WIN32)
#include <process.h>
#else
#include <pthread.h>
#include <time.h>
#endif
typedef struct {
#if defined(_WIN32)
    SRWLOCK lock;
    CONDITION_VARIABLE changed;
    HANDLE thread;
#else
    pthread_mutex_t lock;
    pthread_cond_t changed;
    pthread_t thread;
#endif
    int fd, stopping, ready, error;
    size_t start, end;
    uint8_t bytes[OXID_READ_AHEAD_BYTES];
} oxid_reader;
_Static_assert(sizeof(oxid_reader) <= OXID_READER_SIZE, "reader must fit its charged storage");
_Static_assert(_Alignof(oxid_reader) <= _Alignof(oxid_allocation), "reader alignment");
static oxid_reader *reader_for(oxid_allocation *node) { return (oxid_reader *)(node + 1); }

#if defined(_WIN32)
static void reader_lock(oxid_reader *r) { AcquireSRWLockExclusive(&r->lock); }
static int reader_try(oxid_reader *r) { return TryAcquireSRWLockExclusive(&r->lock); }
static void reader_unlock(oxid_reader *r) { ReleaseSRWLockExclusive(&r->lock); }
static void reader_wake(oxid_reader *r) { WakeConditionVariable(&r->changed); }
static void reader_wait(oxid_reader *r) {
    if (!SleepConditionVariableSRW(&r->changed, &r->lock, INFINITE, 0)) abort();
}
static unsigned __stdcall prefetch(void *argument) {
#else
static void reader_lock(oxid_reader *r) { if (pthread_mutex_lock(&r->lock)) abort(); }
static int reader_try(oxid_reader *r) { return pthread_mutex_trylock(&r->lock) == 0; }
static void reader_unlock(oxid_reader *r) { if (pthread_mutex_unlock(&r->lock)) abort(); }
static void reader_wake(oxid_reader *r) { if (pthread_cond_signal(&r->changed)) abort(); }
static void reader_wait(oxid_reader *r) {
    if (pthread_cond_wait(&r->changed, &r->lock)) abort();
}
static void *prefetch(void *argument) {
#endif
    oxid_reader *r = argument;
    reader_lock(r);
    while (!r->stopping) {
        reader_unlock(r);
#if defined(_WIN32)
        int count = _read(r->fd, r->bytes, (unsigned int)sizeof r->bytes);
#else
        ssize_t count = read(r->fd, r->bytes, sizeof r->bytes);
#endif
        int error = count < 0 ? errno : 0;
        reader_lock(r);
        if (r->stopping) break;
        r->start = 0;
        r->end = count > 0 ? (size_t)count : 0;
        /* A published terminal error must be distinguishable from pending. */
        r->error = error == 11 ? EIO : error;
        r->ready = 1;
        reader_wake(r);
        if (count <= 0) break;
        while (r->ready && !r->stopping) reader_wait(r);
    }
    reader_unlock(r);
    return 0;
}

#if !defined(_WIN32)
static int init_reader_condition(oxid_reader *r) {
#if defined(__linux__) && defined(CLOCK_MONOTONIC)
    pthread_condattr_t attr;
    int result = pthread_condattr_init(&attr);
    if (result) return result;
    result = pthread_condattr_setclock(&attr, CLOCK_MONOTONIC);
    if (!result) result = pthread_cond_init(&r->changed, &attr);
    pthread_condattr_destroy(&attr);
    return result;
#else
    return pthread_cond_init(&r->changed, NULL);
#endif
}
#endif

/* Hold the lock while inspecting the predicate, release it during each wait.
 * Keep one monotonic deadline across spurious wakeups. */
static int wait_for_block(oxid_reader *r, int32_t milliseconds) {
    if (r->ready) return 0;
    if (!milliseconds) return 11;
#if defined(_WIN32)
    ULONGLONG deadline = GetTickCount64() + (DWORD)milliseconds;
    while (!r->ready) {
        ULONGLONG now = GetTickCount64();
        if (now >= deadline) return 11;
        if (!SleepConditionVariableSRW(&r->changed, &r->lock, (DWORD)(deadline - now), 0)) {
            if (GetLastError() != ERROR_TIMEOUT) return EIO;
            return r->ready ? 0 : 11;
        }
    }
#elif (defined(__linux__) && defined(CLOCK_MONOTONIC)) || defined(__APPLE__)
    struct timespec deadline;
    if (clock_gettime(CLOCK_MONOTONIC, &deadline)) return EIO;
    deadline.tv_sec += milliseconds / 1000;
    deadline.tv_nsec += (long)(milliseconds % 1000) * 1000000L;
    if (deadline.tv_nsec >= 1000000000L) {
        ++deadline.tv_sec;
        deadline.tv_nsec -= 1000000000L;
    }
    while (!r->ready) {
#if defined(__APPLE__)
        struct timespec now;
        if (clock_gettime(CLOCK_MONOTONIC, &now)) return EIO;
        struct timespec remaining = {deadline.tv_sec - now.tv_sec, deadline.tv_nsec - now.tv_nsec};
        if (remaining.tv_nsec < 0) {
            --remaining.tv_sec;
            remaining.tv_nsec += 1000000000L;
        }
        if (remaining.tv_sec < 0) return 11;
        int error = pthread_cond_timedwait_relative_np(&r->changed, &r->lock, &remaining);
#else
        int error = pthread_cond_timedwait(&r->changed, &r->lock, &deadline);
#endif
        if (error == ETIMEDOUT) return r->ready ? 0 : 11;
        if (error) return EIO;
    }
#else
    /* Standalone C clients can omit the POSIX clock feature set. */
    return 38;
#endif
    return 0;
}
static int wait_readable(oxid_allocation *node, int32_t milliseconds) {
    if (node->capacity != OXID_ASYNC_FILE_NODE || milliseconds < 0) return EINVAL;
    oxid_reader *r = reader_for(node);
    reader_lock(r);
    int error = wait_for_block(r, milliseconds);
    reader_unlock(r);
    return error;
}

static int start_reader(oxid_allocation *node, int fd) {
    oxid_reader *r = reader_for(node);
    memset(r, 0, sizeof *r);
    r->fd = fd;
#if defined(_WIN32)
    InitializeSRWLock(&r->lock);
    InitializeConditionVariable(&r->changed);
    r->thread = (HANDLE)_beginthreadex(NULL, 256 * 1024, prefetch, r, 0, NULL);
    if (!r->thread) return 11;
#else
    if (pthread_mutex_init(&r->lock, NULL)) return 11;
    if (init_reader_condition(r)) {
        pthread_mutex_destroy(&r->lock);
        return 11;
    }
    pthread_attr_t attr;
    int status = pthread_attr_init(&attr);
    if (!status) {
        status = pthread_attr_setstacksize(&attr, 256 * 1024);
        if (!status) status = pthread_create(&r->thread, &attr, prefetch, r);
        pthread_attr_destroy(&attr);
    }
    if (status) {
        pthread_cond_destroy(&r->changed);
        pthread_mutex_destroy(&r->lock);
        return 11;
    }
#endif
    return 0;
}

/* Called for an initialized worker exactly once, before the OS descriptor
 * can be closed, reused or released during fatal cleanup. */
static void stop_reader(oxid_allocation *node) {
    oxid_reader *r = reader_for(node);
    reader_lock(r);
    r->stopping = 1;
    reader_wake(r);
    reader_unlock(r);
#if defined(_WIN32)
    if (WaitForSingleObject(r->thread, INFINITE) != WAIT_OBJECT_0) abort();
    CloseHandle(r->thread);
#else
    if (pthread_join(r->thread, NULL)) abort();
    pthread_cond_destroy(&r->changed);
    pthread_mutex_destroy(&r->lock);
#endif
}

static void read_buffered(oxid_reader *r, uint8_t *output, size_t length,
    int poll_only, oxid_binary_result *status) {
    if (!length) return;
    if (poll_only) {
        if (!reader_try(r)) { status->tag = 2; status->value = 11; return; }
    } else {
        reader_lock(r);
        while (!r->ready) reader_wait(r);
    }
    if (!r->ready) { status->tag = 2; status->value = 11; }
    else if (r->error) { status->tag = 2; status->value = r->error; }
    else if (!r->end) status->tag = 1;
    else {
        size_t count = r->end - r->start;
        if (count > length) count = length;
        memcpy(output, r->bytes + r->start, count);
        status->value = (int32_t)count;
        r->start += count;
        if (r->start == r->end) {
            r->ready = 0;
            reader_wake(r);
        }
    }
    reader_unlock(r);
}

static int32_t locate_file(oxid_byte_heap *heap, const oxid_file *value,
    oxid_allocation **found) {
    if (!heap || !value || !found || value->reserved) return OXID_BUFFER_DESCRIPTOR;
    if (!value->identity) { *found = NULL; return 0; }
    for (oxid_allocation *node = heap->head; node; node = node->next) {
        if (node->identity == value->identity) {
            if (!OXID_FILE_CLASS(node->capacity) || node->initialized > INT32_MAX)
                return OXID_BUFFER_DESCRIPTOR;
            *found = node;
            return 0;
        }
    }
    return OXID_BUFFER_DESCRIPTOR;
}
int32_t __oxid_file_valid(const oxid_file *value) {
    oxid_allocation *node;
    return locate_file(&execution_heap, value, &node);
}
static int32_t close_file(oxid_byte_heap *heap, oxid_file *value, int32_t *error) {
    oxid_allocation *node;
    int32_t status = locate_file(heap, value, &node);
    if (status) return status;
    *error = 0;
    if (node) {
        /* One close attempt only; never retry a descriptor number that may
         * already have been released and reused, including on a final error. */
        if (node->capacity == OXID_ASYNC_FILE_NODE) stop_reader(node);
#ifdef OXID_CHILD_RUNTIME
        if (node->capacity == OXID_CHILD_NODE) *error = close_child(node);
        else
#endif
#ifdef OXID_SQLITE_RUNTIME
        if (node->capacity == OXID_DB_NODE) close_database(node);
        else
#endif
#ifdef OXID_TCP_RUNTIME
        if (node->capacity == OXID_TCP_NODE) close_endpoint(node);
        else
#endif
        if (oxid_close_descriptor((int)node->initialized) < 0) *error = errno;
        node->initialized = UINT32_MAX;
        unlink_node(heap, node);
    }
    *value = (oxid_file){0, 0};
    return 0;
}
void __oxid_file_drop(oxid_file *value) {
    int32_t error;
    (void)close_file(&execution_heap, value, &error);
}
static int overlaps(const void *left, size_t left_size, const void *right, size_t right_size) {
    if (!left_size || !right_size) return 0;
    uintptr_t a = (uintptr_t)left, b = (uintptr_t)right;
    return a <= b ? b - a < left_size : a - b < right_size;
}
/* Validate the opened descriptor so a concurrent path replacement cannot
 * turn a successful regular-file open into a stream or device. */
__attribute__((noinline))
static int32_t regular_file_error(int fd) {
#if defined(_WIN32)
    HANDLE handle = (HANDLE)_get_osfhandle(fd);
    FILE_STANDARD_INFO info;
    if (GetFileType(handle) != FILE_TYPE_DISK ||
        !GetFileInformationByHandleEx(handle, FileStandardInfo, &info, sizeof(info))) return EINVAL;
    return info.Directory ? EISDIR : 0;
#else
    struct stat metadata;
    if (fstat(fd, &metadata) != 0) return errno;
    if (S_ISREG(metadata.st_mode)) return 0;
    return S_ISDIR(metadata.st_mode) ? EISDIR : EINVAL;
#endif
}

/* The lock follows the open descriptor through moves and is released by close. */
static int32_t try_exclusive_lock(int fd) {
#if defined(_WIN32)
    HANDLE handle = (HANDLE)_get_osfhandle(fd);
    if (LockFile(handle, 0, 0, UINT32_MAX, UINT32_MAX)) return 0;
    DWORD error = GetLastError();
    if (error == ERROR_LOCK_VIOLATION) return 11;
    return error == ERROR_ACCESS_DENIED ? 13 : 5;
#else
    if (flock(fd, LOCK_EX | LOCK_NB) == 0) return 0;
    int error = errno;
    return error == EWOULDBLOCK ? 11 : error;
#endif
}

static int32_t reserve_file_node(oxid_byte_heap *heap, uint32_t kind,
    oxid_file_open_result *result, oxid_allocation **reserved) {
    uint64_t charge = OXID_BYTEBUF_HEADER + oxid_payload_size(kind);
    if (heap->ledger.live_bytes > heap->limit || charge > heap->limit - heap->ledger.live_bytes) {
        result->tag = 2; return 0;
    }
    if (heap->next_identity == UINT64_MAX) return OXID_BUFFER_IDENTITY;
    if (fail(heap, ALLOCATE)) { result->tag = 3; return 0; }
    oxid_allocation *node = malloc((size_t)charge);
    if (!node) { result->tag = 3; return 0; }
    *node = (oxid_allocation){ heap->head, NULL, heap->next_identity, kind, UINT32_MAX };
    if (heap->head) heap->head->previous = node;
    heap->head = node;
    ++heap->next_identity;
    heap->ledger.live_bytes += charge;
    ++heap->ledger.live_allocations;
    ++heap->ledger.allocations;
    if (heap->ledger.live_bytes > heap->ledger.peak_bytes)
        heap->ledger.peak_bytes = heap->ledger.live_bytes;
    /* Every injected failure precedes open, including its O_TRUNC side effect. */
    if (fail(heap, INITIALIZE) || fail(heap, COMMIT)) {
        unlink_node(heap, node); result->tag = 3; return 0;
    }
    *reserved = node;
    return 0;
}

#ifdef OXID_TCP_RUNTIME
#include "experimental_tcp.c"
#endif

#ifdef OXID_CHILD_RUNTIME
#include "experimental_child.c"
_Static_assert(sizeof(oxid_child) == OXID_CHILD_STORAGE, "child control extent");
_Static_assert(_Alignof(oxid_child) <= _Alignof(oxid_allocation), "child control alignment");
static oxid_child *child_for(oxid_allocation *node) { return (oxid_child *)(node + 1); }
static int32_t close_child(oxid_allocation *node) { return oxid_child_close(child_for(node)); }
static int32_t spawn_child(oxid_byte_heap *heap, const uint8_t *bytes, int32_t length,
                           oxid_file_open_result *result) {
    result->tag = 1;
    if (length >= 4096) {
#if defined(_WIN32)
        result->value.error = 38;
#else
        result->value.error = ENAMETOOLONG;
#endif
        return 0;
    }
    oxid_allocation *node = NULL;
    int32_t status = reserve_file_node(heap, OXID_CHILD_NODE, result, &node);
    if (status || !node) return status;
    int32_t error = oxid_child_spawn(bytes, length, child_for(node));
    if (error) {
        unlink_node(heap, node);
        result->value.error = error;
        return 0;
    }
    node->initialized = 0;
    result->tag = 0;
    result->value.file = (oxid_file){ node->identity, 0 };
    return 0;
}
#endif

#ifdef OXID_SQLITE_RUNTIME
#include "experimental_sqlite.c"
_Static_assert(sizeof(void *) <= OXID_DB_STORAGE, "SQLite control extent");
_Static_assert(_Alignof(void *) <= _Alignof(oxid_allocation), "SQLite control alignment");
static void **database_handle(oxid_allocation *node) { return (void **)(node + 1); }
static void close_database(oxid_allocation *node) { oxid_db_close(*database_handle(node)); }
static int32_t open_database(oxid_byte_heap *heap, const uint8_t *bytes, int32_t length,
                             oxid_file_open_result *result) {
    result->tag = 1;
    if (length >= 4096) {
#if defined(_WIN32)
        result->value.error = 38;
#else
        result->value.error = ENAMETOOLONG;
#endif
        return 0;
    }
    if (length && memchr(bytes, 0, (size_t)length)) { result->value.error = 22; return 0; }
    oxid_allocation *node = NULL;
    int32_t status = reserve_file_node(heap, OXID_DB_NODE, result, &node);
    if (status || !node) return status;
    int32_t error = oxid_db_open(bytes, length, database_handle(node));
    if (error) {
        unlink_node(heap, node);
        result->value.error = error;
        return 0;
    }
    node->initialized = 0;
    result->tag = 0;
    result->value.file = (oxid_file){ node->identity, 0 };
    return 0;
}
#endif

static int32_t open_file(oxid_byte_heap *heap, const uint8_t *bytes, int32_t length,
    int mode, oxid_file_open_result *result) {
    result->tag = 1;
    if (length >= 4096) { result->value.error = ENAMETOOLONG; return 0; }
    if (length && memchr(bytes, 0, (size_t)length)) { result->value.error = EINVAL; return 0; }
    char path[4096];
    if (length) memcpy(path, bytes, (size_t)length);
    path[length] = 0;
    uint32_t kind = mode == 10 ? OXID_ASYNC_FILE_NODE : UINT32_MAX;
    if (mode == 10) {
        unsigned int readers = 0;
        for (oxid_allocation *item = heap->head; item; item = item->next) {
            if (item->capacity == OXID_ASYNC_FILE_NODE && ++readers >= OXID_MAX_READERS) {
                result->value.error = 11;
                return 0;
            }
        }
    }
    oxid_allocation *node = NULL;
    int32_t reserved = reserve_file_node(heap, kind, result, &node);
    if (reserved || !node) return reserved;
#if defined(_WIN32)
    wchar_t wide[4096];
    int fd;
    int converted = length ? MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, path, length, wide, 4095) : 0;
    if (!length) { errno = ENOENT; fd = -1; }
    else if (!converted) { errno = EINVAL; fd = -1; }
    else {
        wide[converted] = 0;
#if defined(__clang__)
/* The reviewed fd32 registry deliberately uses the CRT's variadic _wopen.
 * Keep strict warnings elsewhere, including every caller and conversion. */
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
#endif
        int access = _O_RDONLY;
        if (mode == 1) access = _O_WRONLY | _O_CREAT | _O_TRUNC;
        if (mode == 6) access = _O_WRONLY | _O_CREAT | _O_APPEND;
        if (mode == 9) access = _O_RDWR | _O_CREAT;
        if (mode == 8) access = _O_WRONLY | _O_CREAT | _O_EXCL;
        fd = _wopen(wide, _O_BINARY | _O_NOINHERIT | access, _S_IREAD | _S_IWRITE);
#if defined(__clang__)
#pragma clang diagnostic pop
#endif
    }
#else
    int access = O_RDONLY;
    if (mode == 1) access = O_WRONLY | O_CREAT | O_TRUNC;
    if (mode == 6) access = O_WRONLY | O_CREAT | O_APPEND;
    if (mode == 7 || mode == 10) access |= O_NONBLOCK;
    if (mode == 9) access = O_RDWR | O_CREAT | O_NONBLOCK;
    if (mode == 8) access = O_WRONLY | O_CREAT | O_EXCL;
    int flags = O_CLOEXEC | O_NOCTTY | access;
    int fd = open(path, flags, 0600);
#endif
    if (fd < 0) {
        int error = errno;
        unlink_node(heap, node); result->value.error = error; return 0;
    }
    if (mode == 7 || mode == 9 || mode == 10) {
        int error = regular_file_error(fd);
        if (!error && mode == 9) error = try_exclusive_lock(fd);
        if (!error && mode == 10) error = start_reader(node, fd);
        if (error) {
            (void)oxid_close_descriptor(fd);
            unlink_node(heap, node); result->value.error = error; return 0;
        }
    }
    /* The pending allocation and complete return were admitted before open. */
    node->initialized = (uint32_t)fd;
    result->tag = 0;
    result->value.file = (oxid_file){node->identity, 0};
    return 0;
}

/* Operation 0=open_read, 1=create, 2=read_some, 3=write_some, 4=sync_all,
 * 5=close, 6=open_append, 7=open_regular_read, 8=create_new, 9=try_open_locked,
 * 10=open_async, 11=try_read_some, 12=wait_readable (scalar milliseconds),
 * 13=listen_loopback, 14=try_accept, 15=enable_tls,
 * 16=sqlite open, 17=execute, 18=query_i32, 19/20=submit, 21=poll, 22=cancel,
 * 23=spawn, 24=try_wait, 25=terminate, 26=connect_ipv4, 27=poll_connect, 28=connect_tls_ipv4,
 * 29=connect_tls_host, 30=connect_tls_host_async. */
int32_t __oxid_file_delivery(int32_t operation, oxid_file *file, uint8_t *bytes,
    int32_t length, uint64_t *fuel, void *result, uint64_t return_cost) {
    if (!fuel || !result) return OXID_BUFFER_DESCRIPTOR;
#ifdef OXID_TCP_RUNTIME
    if (operation == 13 || operation == 14) {
        if (bytes) return OXID_BUFFER_DESCRIPTOR;
        if (*fuel < return_cost) return OXID_BUFFER_FUEL;
        *fuel -= return_cost;
        return open_endpoint(&execution_heap, file, length, operation == 14, result);
    }
#endif
    if (operation < 0 || (operation > 12
#ifdef OXID_TCP_RUNTIME
        && operation != 26 && operation != 27
#endif
#ifdef OXID_TLS_RUNTIME
        && operation != 15 && operation != 28 && operation != 29 && operation != 30
#endif
#ifdef OXID_SQLITE_RUNTIME
        && (operation < 16 || operation > 22)
#endif
#ifdef OXID_CHILD_RUNTIME
        && (operation < 23 || operation > 25)
#endif
    )) return OXID_BUFFER_DESCRIPTOR;
    if (operation >= 21 && operation != 23 && operation != 26 && operation != 28 && operation != 29 && operation != 30 && (bytes || length)) return OXID_BUFFER_DESCRIPTOR;
    int32_t milliseconds = 0;
    if (operation == 12) {
        if (bytes) return OXID_BUFFER_DESCRIPTOR;
        milliseconds = length;
        length = 0;
    }
    if (length < 0) return OXID_BUFFER_BOUNDS;
    if (length && !bytes) return OXID_BUFFER_DESCRIPTOR;
    int opening = operation < 2 || (operation >= 6 && operation <= 10) || operation == 16 || operation == 23
        || operation == 26 || operation == 28 || operation == 29 || operation == 30;
    int reading = operation == 2 || operation == 11;
    size_t result_size = opening ? sizeof(oxid_file_open_result) : sizeof(oxid_binary_result);
    if (overlaps(bytes, (size_t)length, result, result_size) ||
        (!opening && (overlaps(file, sizeof(*file), result, result_size) ||
            overlaps(file, sizeof(*file), bytes, (size_t)length)))) return OXID_BUFFER_DESCRIPTOR;
    oxid_allocation *node = NULL;
    if (!opening) {
        int32_t status = locate_file(&execution_heap, file, &node);
        if (status) return status;
    }
    uint64_t work = opening ? (length >= 4096 ? 0 : (uint64_t)length * 3 + 1)
        : (reading || operation == 3 || operation >= 15) ? (uint64_t)length : 0;
    if (*fuel < work || *fuel - work < return_cost) return OXID_BUFFER_FUEL;
    *fuel -= work + return_cost;
    /* No fallible admission, allocation or loan check after the OS attempt. */
    if (opening) {
#ifdef OXID_TCP_RUNTIME
        if (operation == 26 || operation == 28 || operation == 29 || operation == 30) {
            if (file) return OXID_BUFFER_DESCRIPTOR;
            return connect_endpoint(&execution_heap, bytes, length, operation, result);
        }
#endif
#ifdef OXID_CHILD_RUNTIME
        if (operation == 23) return spawn_child(&execution_heap, bytes, length, result);
#endif
#ifdef OXID_SQLITE_RUNTIME
        if (operation == 16) return open_database(&execution_heap, bytes, length, result);
#endif
        return open_file(&execution_heap, bytes, length, operation, result);
    } else {
        oxid_binary_result *status = result;
        status->tag = 0; status->value = 0;
        if (operation == 5) {
            int32_t error = 0;
            (void)close_file(&execution_heap, file, &error);
            if (error) { status->tag = 1; status->value = error; }
        } else if (!node) {
            status->tag = (reading || operation == 18 || operation == 21 || operation == 24) ? 2 : 1; status->value = 9;
#ifdef OXID_CHILD_RUNTIME
        } else if (operation == 24 || operation == 25) {
            int32_t rc = node->capacity == OXID_CHILD_NODE
                ? oxid_child_poll(child_for(node), operation == 25, &status->value) : 22;
            if (rc) {
                status->tag = operation == 24 ? 2 : 1;
                status->value = rc;
            }
#endif
#ifdef OXID_SQLITE_RUNTIME
        } else if (operation >= 17 && operation <= 22) {
            int32_t query = operation == 18 || operation == 21;
            int32_t rc = node->capacity == OXID_DB_NODE
                ? oxid_db_run(*database_handle(node), bytes, length, operation - 17, &status->value) : 22;
            if (query && rc == 101) status->tag = 1;
            else if (rc != (query ? 100 : 0)) {
                status->tag = query ? 2 : 1;
                status->value = rc;
            }
#endif
#ifdef OXID_TLS_RUNTIME
        } else if (operation == 15) {
            oxid_endpoint *endpoint = node->capacity == OXID_TCP_NODE ? endpoint_for(node) : NULL;
            status->value = enable_listener_tls(endpoint, bytes, length);
            if (status->value) status->tag = 1;
#endif
#ifdef OXID_TCP_RUNTIME
        } else if (operation == 27) {
            status->value = poll_connection(node->capacity == OXID_TCP_NODE ? endpoint_for(node) : NULL);
            if (status->value) status->tag = 1;
        } else if (node->capacity == OXID_TCP_NODE) {
            socket_delivery(endpoint_for(node), operation, reading, bytes, length, milliseconds, status);
#endif
        } else if (node->capacity == OXID_DB_NODE || node->capacity == OXID_CHILD_NODE) {
            status->tag = reading ? 2 : 1; status->value = 9;
        } else if (operation == 12) {
            status->value = wait_readable(node, milliseconds);
            if (status->value) status->tag = 1;
        } else if (node->capacity == OXID_ASYNC_FILE_NODE) {
            if (reading) read_buffered(reader_for(node), bytes, (size_t)length, operation == 11, status);
            else { status->tag = 1; status->value = EBADF; }
        } else if (operation == 11) {
            status->tag = 2; status->value = EINVAL;
        } else if (operation == 4) {
#if defined(_WIN32)
            if (_commit((int)node->initialized) < 0) { status->tag = 1; status->value = errno; }
#else
            if (fsync((int)node->initialized) < 0) { status->tag = 1; status->value = errno; }
#endif
        } else if (length) {
#if defined(_WIN32)
            int count = operation == 2 ? _read((int)node->initialized, bytes, (unsigned int)length)
                : _write((int)node->initialized, bytes, (unsigned int)length);
#else
            ssize_t count = operation == 2 ? read((int)node->initialized, bytes, (size_t)length)
                : write((int)node->initialized, bytes, (size_t)length);
#endif
            if (count < 0) { status->tag = operation == 2 ? 2 : 1; status->value = errno; }
            else if (!count && operation == 2) status->tag = 1;
            else status->value = (int32_t)count;
        }
    }
    return 0;
}
int32_t __oxid_file_delivery_hosted(int32_t operation, oxid_file *file, uint8_t *bytes,
    int32_t length, uint64_t *fuel, void *result, uint64_t return_cost) {
    if (!fuel) return OXID_BUFFER_DESCRIPTOR;
    uint64_t operation_budget = UINT64_MAX;
    return __oxid_file_delivery(operation, file, bytes, length, &operation_budget, result, return_cost);
}

/* Separate entrypoint preserves every existing file operation and its ABI.
 * The caller has prepared both results and the exclusive loan release. */
#if !defined(_WIN32)
_Static_assert(sizeof(off_t) == sizeof(int64_t), "file seeking requires 64-bit off_t");
_Static_assert((off_t)-1 < (off_t)0, "file seeking requires signed off_t");
#endif
int32_t __oxid_file_seek_absolute(const oxid_file *file, int64_t offset,
    uint64_t *fuel, oxid_binary_result *result, uint64_t return_cost) {
    if (!file || !fuel || !result ||
        overlaps(file, sizeof(*file), result, sizeof(*result))) return OXID_BUFFER_DESCRIPTOR;
    oxid_allocation *node = NULL;
    int32_t status = locate_file(&execution_heap, file, &node);
    if (status) return status;
    if (*fuel < return_cost) return OXID_BUFFER_FUEL;
    *fuel -= return_cost;
    int error = 0;
    if (!node || node->capacity != UINT32_MAX) error = EBADF;
    else if (offset < 0) error = EINVAL;
    else {
#if defined(_WIN32)
        int64_t position = _lseeki64((int)node->initialized, offset, SEEK_SET);
#else
        off_t position = lseek((int)node->initialized, (off_t)offset, SEEK_SET);
#endif
        if (position < 0) error = errno;
    }
    /* No allocation, admission or source work can fail after lseek. */
    result->tag = error ? 1 : 0;
    result->value = error;
    return 0;
}
int32_t __oxid_file_seek_absolute_hosted(const oxid_file *file, int64_t offset,
    uint64_t *fuel, oxid_binary_result *result, uint64_t return_cost) {
    if (!fuel) return OXID_BUFFER_DESCRIPTOR;
    uint64_t operation_budget = UINT64_MAX;
    return __oxid_file_seek_absolute(file, offset, &operation_budget, result, return_cost);
}
