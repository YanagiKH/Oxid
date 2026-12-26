#include "oxid_library.h"
#include <assert.h>
#include <stdlib.h>

struct counters {
    oxid_results_v1 *owner;
    int allocated, freed, refuse, unaligned;
    void *storage;
    uint64_t size;
};

static void *reserve(void *context, uint64_t rows) {
    struct counters *c = context;
    assert(!c->storage && rows > 0);
    if (c->refuse) return NULL;
    c->storage = malloc(rows * sizeof(int32_t) + 1);
    assert(c->storage);
    c->size = rows;
    ++c->allocated;
    return (char *)c->storage + c->unaligned;
}

static void discard(void *context, void *data, uint64_t rows) {
    struct counters *c = context;
    assert(c->storage && (char *)c->storage + c->unaligned == data && rows == c->size);
    /* The library must forget the owner before invoking host code. */
    assert(!c->owner->data && !c->owner->rows && !c->owner->context && !c->owner->deallocate);
    assert(oxid_library_release_v1(c->owner) == 0);
    free(c->storage);
    c->storage = NULL;
    ++c->freed;
}

int main(void) {
    oxid_results_v1 out = {0};
    struct counters c = {0};
    c.owner = &out;
    int32_t values[] = {14, 2, -15, 3};
    assert(oxid_library_abi_version() == 1 && OXID_LIBRARY_ARITY == 2);
    assert(oxid_library_release_v1(NULL) == 4);
    assert(oxid_library_release_v1(&out) == 0);
    assert(oxid_library_owned_batch_v1(NULL, 0, 0, &out, reserve, discard, &c) == 0);
    assert(oxid_library_owned_batch_v1(values, 4, 2, NULL, reserve, discard, &c) == 4);
    assert(oxid_library_owned_batch_v1(NULL, 4, 2, &out, reserve, discard, &c) == 4);
    assert(oxid_library_owned_batch_v1(values, 4, 2, &out, NULL, discard, &c) == 4);
    assert(oxid_library_owned_batch_v1(values, 4, 2, &out, reserve, NULL, &c) == 4);
    assert(oxid_library_owned_batch_v1(values, 3, 2, &out, reserve, discard, &c) == 4);
    assert(oxid_library_owned_batch_v1(values, UINT64_MAX-1, UINT64_MAX, &out, reserve, discard, &c) == 4);
    assert(oxid_library_owned_batch_v1(values, 2000002, 1000001, &out, reserve, discard, &c) == 4);
    assert(!c.allocated && !c.freed && !out.data);
    c.refuse = 1;
    assert(oxid_library_owned_batch_v1(values, 4, 2, &out, reserve, discard, &c) == OXID_LIBRARY_ALLOCATION_FAILED);
    c.refuse = 0;
    c.unaligned = 1;
    assert(oxid_library_owned_batch_v1(values, 4, 2, &out, reserve, discard, &c) == 4);
    c.unaligned = 0;
    assert(!out.data && c.allocated == 1 && c.freed == 1);
    for (int i = 0; i < 500; ++i) {
        values[3] = 3;
        assert(oxid_library_owned_batch_v1(values, 4, 2, &out, reserve, discard, &c) == 0);
        assert(out.context == &c && out.data == c.storage && out.deallocate == discard);
        assert(oxid_library_owned_batch_v1(values, 4, 2, &out, reserve, discard, &c) == 4);
        values[3] = 0;
        assert(out.rows == 2 && out.data[0] == 7 && out.data[1] == -5);
        assert(oxid_library_release_v1(&out) == 0);
        assert(oxid_library_release_v1(&out) == 0);
        assert(oxid_library_owned_batch_v1(values, 4, 2, &out, reserve, discard, &c) == 2);
        assert(!out.data && !out.rows && c.allocated == c.freed);
    }
    assert(c.freed == 1001);
    return 0;
}
