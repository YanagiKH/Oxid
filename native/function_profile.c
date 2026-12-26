/* Linked only for --instrument-functions. A source activation owns its frame.
 * The file and SQLite workers do not run user functions. */
#include <errno.h>
#include <fcntl.h>
#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

typedef struct oxid_profile_row {
    struct oxid_profile_row *next;
    const char *name, *file;
    uint64_t line, calls, completed, total, self;
} oxid_profile_row;

typedef struct oxid_profile_frame {
    struct oxid_profile_frame *parent;
    oxid_profile_row *row;
    uint64_t entered, nested;
} oxid_profile_frame;

_Static_assert(sizeof(oxid_profile_row) == 64 && _Alignof(oxid_profile_row) == 8,
               "profile storage must agree with the LLVM emitter");
_Static_assert(sizeof(oxid_profile_frame) == 32 && _Alignof(oxid_profile_frame) == 8,
               "profile stack must agree with the LLVM emitter");

static oxid_profile_row *oxid_profile_rows;
static oxid_profile_frame *oxid_profile_head;
static FILE *oxid_profile_out;
static int oxid_profile_initialized, oxid_profile_invalid;

static uint64_t oxid_profile_now(void) {
    struct timespec t;
    if (clock_gettime(CLOCK_MONOTONIC, &t) != 0 || t.tv_sec < 0) {
        oxid_profile_invalid = 1;
        return 0;
    }
    return (uint64_t)t.tv_sec * UINT64_C(1000000000) + (uint64_t)t.tv_nsec;
}

static void oxid_profile_quote(FILE *out, const char *s) {
    fputc('"', out);
    for (; *s; ++s) {
        unsigned char byte = (unsigned char)*s;
        if (byte < 32 || byte == '"' || byte == '\\') fprintf(out, "\\u%04x", (unsigned)byte);
        else fputc(byte, out);
    }
    fputc('"', out);
}

static void oxid_profile_flush(void) {
    FILE *out = oxid_profile_out;
    if (!oxid_profile_invalid) {
        for (oxid_profile_row *r = oxid_profile_rows; r; r = r->next) {
            fputs("{\"name\":", out);
            oxid_profile_quote(out, r->name);
            fputs(",\"file\":", out);
            oxid_profile_quote(out, r->file);
            fprintf(out, ",\"line\":%" PRIu64 ",\"calls\":%" PRIu64 ",\"completed\":%" PRIu64
                    ",\"total_ns\":%" PRIu64 ",\"self_ns\":%" PRIu64 "}\n",
                    r->line, r->calls, r->completed, r->total, r->self);
        }
        fputs("end\n", out);
    }
    fclose(out);
    oxid_profile_out = NULL;
}

static void oxid_profile_setup(void) {
    oxid_profile_initialized = 1;
    const char *text = getenv("OXID_FUNCTION_PROFILE_FD_V1");
    if (!text || !*text) return;
    char *end;
    long number = strtol(text, &end, 10);
    if (*end || number < 3 || number > INT32_MAX) return;
    int fd = (int)number;
    struct stat info;
    if (fstat(fd, &info) || !S_ISREG(info.st_mode) || info.st_nlink != 0 ||
        info.st_size != 0 || fcntl(fd, F_SETFD, FD_CLOEXEC) != 0) return;
    FILE *out = fdopen(fd, "w");
    if (!out) return;
    if (atexit(oxid_profile_flush)) {
        fclose(out);
        return;
    }
    oxid_profile_out = out;
}

void __oxid_profile_enter(void *storage, void *data, const char *name, const char *file,
                          uint64_t line) {
    int saved = errno;
    if (!oxid_profile_initialized) oxid_profile_setup();
    if (oxid_profile_out) {
        oxid_profile_frame *frame = storage;
        oxid_profile_row *row = data;
        if (!row->name) {
            row->name = name;
            row->file = file;
            row->line = line;
            row->next = oxid_profile_rows;
            oxid_profile_rows = row;
        }
        if (++row->calls == 0) oxid_profile_invalid = 1;
        frame->parent = oxid_profile_head;
        frame->row = row;
        frame->nested = 0;
        oxid_profile_head = frame;
        frame->entered = oxid_profile_now();
    }
    errno = saved;
}

static void oxid_profile_add(uint64_t *counter, uint64_t value) {
    if (UINT64_MAX - *counter < value) oxid_profile_invalid = 1;
    else *counter += value;
}

void __oxid_profile_leave(void *storage) {
    if (!oxid_profile_out) return;
    int saved = errno;
    uint64_t now = oxid_profile_now();
    oxid_profile_frame *frame = storage;
    if (frame != oxid_profile_head || now < frame->entered || now - frame->entered < frame->nested) {
        oxid_profile_invalid = 1;
    } else {
        uint64_t elapsed = now - frame->entered;
        oxid_profile_row *row = frame->row;
        ++row->completed;
        oxid_profile_add(&row->total, elapsed);
        oxid_profile_add(&row->self, elapsed - frame->nested);
        oxid_profile_head = frame->parent;
        if (frame->parent) oxid_profile_add(&frame->parent->nested, elapsed);
    }
    errno = saved;
}
