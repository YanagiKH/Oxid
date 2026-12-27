#include "oxid_library.h"
#include <errno.h>
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif

enum { ROWS = 128, LINE_BYTES = 128 };
_Static_assert(OXID_LIBRARY_ARITY == 3, "expected grams, zone and express");

struct completion {
    int calls;
    int32_t status;
    uint64_t completed;
};

static void finish(void *context, int32_t status, uint64_t completed) {
    struct completion *result = context;
    result->calls++;
    result->status = status;
    result->completed = completed;
}

static int flush_rows(const int32_t *input, size_t rows) {
    int32_t output[ROWS];
    struct completion result = {0};
    int32_t status = oxid_library_batch_v1(input, rows * 3, rows, output, finish, &result);
    if (status != OXID_LIBRARY_OK || result.calls != 1 ||
        result.status != status || result.completed != rows) {
        fprintf(stderr, "Batch failed with status %" PRId32 " after %" PRIu64 " rows\n",
                status, result.completed);
        return 1;
    }
    for (size_t i = 0; i < rows; i++) {
        if (printf("%" PRId32 "\n", output[i]) < 0) return 1;
    }
    return 0;
}

static int space(char c) {
    return c == ' ' || c == '\t' || c == '\r';
}

static int parse(char *line, int32_t *values) {
    char *p = line;
    for (int i = 0; i < 3; i++) {
        while (space(*p)) p++;
        if ((*p < '0' || *p > '9') && *p != '-' && *p != '+') return 0;
        errno = 0;
        char *end;
        intmax_t n = strtoimax(p, &end, 10);
        if (errno || p == end || n < INT32_MIN || n > INT32_MAX) return 0;
        if (*end && !space(*end)) return 0;
        values[i] = (int32_t)n;
        p = end;
    }
    while (space(*p)) p++;
    return !*p;
}

int main(void) {
#ifdef _WIN32
    if (_setmode(_fileno(stdin), _O_BINARY) == -1) return 1;
#endif
    if (oxid_library_abi_version() != 1) return 1;
    int32_t input[ROWS * 3];
    size_t rows = 0;
    for (uint64_t number = 1;; number++) {
        char line[LINE_BYTES + 1];
        size_t length = 0;
        int c;
        while ((c = getchar()) != EOF && c != '\n') {
            if (length == LINE_BYTES || c == 0) goto invalid;
            line[length++] = (char)c;
        }
        if (ferror(stdin)) return 1;
        if (c == EOF && length == 0) break;
        line[length] = '\0';
        if (!parse(line, input + rows * 3)) {
invalid:
            fprintf(stderr, "Invalid input on line %" PRIu64 "\n", number);
            return 2;
        }
        if (++rows == ROWS) {
            if (flush_rows(input, rows)) return 1;
            rows = 0;
        }
    }
    if (rows && flush_rows(input, rows)) return 1;
    return fflush(stdout) == EOF;
}
