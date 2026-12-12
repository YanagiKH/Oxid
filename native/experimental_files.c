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

static int32_t locate_file(oxid_byte_heap *heap, const oxid_file *value,
    oxid_allocation **found) {
    if (!heap || !value || !found || value->reserved) return OXID_BUFFER_DESCRIPTOR;
    if (!value->identity) { *found = NULL; return 0; }
    for (oxid_allocation *node = heap->head; node; node = node->next) {
        if (node->identity == value->identity) {
            if (node->capacity != UINT32_MAX || node->initialized > INT32_MAX)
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

static int32_t open_file(oxid_byte_heap *heap, const uint8_t *bytes, int32_t length,
    int mode, oxid_file_open_result *result) {
    result->tag = 1;
    if (length >= 4096) { result->value.error = ENAMETOOLONG; return 0; }
    if (length && memchr(bytes, 0, (size_t)length)) { result->value.error = EINVAL; return 0; }
    char path[4096];
    if (length) memcpy(path, bytes, (size_t)length);
    path[length] = 0;
    if (heap->ledger.live_bytes > heap->limit || OXID_BYTEBUF_HEADER > heap->limit - heap->ledger.live_bytes) {
        result->tag = 2; return 0;
    }
    if (heap->next_identity == UINT64_MAX) return OXID_BUFFER_IDENTITY;
    if (fail(heap, ALLOCATE)) { result->tag = 3; return 0; }
    oxid_allocation *node = malloc(sizeof(*node));
    if (!node) { result->tag = 3; return 0; }
    *node = (oxid_allocation){ heap->head, NULL, heap->next_identity, UINT32_MAX, UINT32_MAX };
    if (heap->head) heap->head->previous = node;
    heap->head = node;
    ++heap->next_identity;
    heap->ledger.live_bytes += OXID_BYTEBUF_HEADER;
    ++heap->ledger.live_allocations;
    ++heap->ledger.allocations;
    if (heap->ledger.live_bytes > heap->ledger.peak_bytes)
        heap->ledger.peak_bytes = heap->ledger.live_bytes;
    /* Every injected failure precedes open, including its O_TRUNC side effect. */
    if (fail(heap, INITIALIZE) || fail(heap, COMMIT)) {
        unlink_node(heap, node); result->tag = 3; return 0;
    }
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
    if (mode == 7) access |= O_NONBLOCK;
    if (mode == 9) access = O_RDWR | O_CREAT | O_NONBLOCK;
    if (mode == 8) access = O_WRONLY | O_CREAT | O_EXCL;
    int flags = O_CLOEXEC | O_NOCTTY | access;
    int fd = open(path, flags, 0600);
#endif
    if (fd < 0) {
        int error = errno;
        unlink_node(heap, node); result->value.error = error; return 0;
    }
    if (mode == 7 || mode == 9) {
        int error = regular_file_error(fd);
        if (!error && mode == 9) error = try_exclusive_lock(fd);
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
 * 5=close, 6=open_append, 7=open_regular_read, 8=create_new, 9=try_open_locked. */
int32_t __oxid_file_delivery(int32_t operation, oxid_file *file, uint8_t *bytes,
    int32_t length, uint64_t *fuel, void *result, uint64_t return_cost) {
    if (operation < 0 || operation > 9 || !fuel || !result) return OXID_BUFFER_DESCRIPTOR;
    if (length < 0) return OXID_BUFFER_BOUNDS;
    if (length && !bytes) return OXID_BUFFER_DESCRIPTOR;
    int opening = operation < 2 || operation >= 6;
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
        : operation < 4 ? (uint64_t)length : 0;
    if (*fuel < work || *fuel - work < return_cost) return OXID_BUFFER_FUEL;
    *fuel -= work + return_cost;
    /* No fallible admission, allocation or loan check after the OS attempt. */
    if (opening) {
        return open_file(&execution_heap, bytes, length, operation, result);
    } else {
        oxid_binary_result *status = result;
        status->tag = 0; status->value = 0;
        if (operation == 5) {
            int32_t error = 0;
            (void)close_file(&execution_heap, file, &error);
            if (error) { status->tag = 1; status->value = error; }
        } else if (!node) {
            status->tag = operation == 2 ? 2 : 1; status->value = EBADF;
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
    if (!node) error = EBADF;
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
