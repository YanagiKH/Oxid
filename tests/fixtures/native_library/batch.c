#include "oxid_library.h"
#include <assert.h>
#include <stdlib.h>

struct request {
    int32_t args[6], out[3];
    int32_t expected;
    uint64_t count;
};

static int releases;
static void finish(void *context, int32_t status, uint64_t completed) {
    struct request *r = context;
    assert(status == r->expected && completed == r->count);
    assert(r->out[0] == (completed ? 7 : 93));
    assert(r->out[1] == (completed >= 2 ? -5 : 94));
    assert(r->out[2] == (completed == 3 ? 8 : 95));
    ++releases;
    free(r);
}

int main(void) {
    for (int i = 0; i < 10; ++i) {
        struct request *r = malloc(sizeof(*r));
        assert(r);
        struct request initial = {{14, 2, 15, -3, 8, 1}, {93, 94, 95}, 0, 3};
        *r = initial;
        int32_t *args = r->args, *out = r->out;
        uint64_t rows = 3, count = 3 * OXID_LIBRARY_ARITY;
        switch (i) {
        case 0: break;
        case 1: r->args[3] = 0; r->expected = 2; r->count = 1; break;
        case 2: r->args[4] = INT32_MIN; r->args[5] = -1; r->expected = 1; r->count = 2; break;
        case 3: rows = count = 0; args = out = NULL; r->count = 0; break;
        case 4: args = NULL; r->expected = 4; r->count = 0; break;
        case 5: out = NULL; r->expected = 4; r->count = 0; break;
        case 6: rows = UINT64_MAX; r->expected = 4; r->count = 0; break;
        case 7: count--; r->expected = 4; r->count = 0; break;
        case 8: count++; r->expected = 4; r->count = 0; break;
        case 9: rows = 0; r->expected = 4; r->count = 0; break;
        }
        int32_t expected = r->expected;
        assert(oxid_library_batch_v1(args, count, rows, out, NULL, r) == 4);
        assert(releases == i);
        assert(oxid_library_batch_v1(args, count, rows, out, finish, r) == expected);
        assert(releases == i + 1);
    }
    return 0;
}
