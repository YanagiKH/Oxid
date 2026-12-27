#include "oxid_library.h"
#include <assert.h>
#include <stddef.h>

struct Prices {
    int calls;
    int reject;
};

static int32_t price(void *state, int32_t index, int32_t *result) {
    struct Prices *p = state;
    assert(index == p->calls++);
    *result = index * 3 + 7;
    return index == p->reject ? -11 : 0;
}

static int32_t maximum(void *state, int32_t index, int32_t *result) {
    assert(state == NULL && index < 2);
    *result = INT32_MAX;
    return 0;
}

int main(void) {
    int32_t total = -99;
    struct Prices p = {0, -1};
    assert(oxid_library_abi_version() == 1);
    assert(oxid_library_host_v1(4, 1, NULL, &p, &total) == OXID_LIBRARY_INVALID_OUTPUT);
    assert(oxid_library_host_v1(4, 1, price, &p, NULL) == OXID_LIBRARY_INVALID_OUTPUT);
    assert(p.calls == 0 && total == -99);
    assert(oxid_library_host_v1(4, 1, price, &p, &total) == 0);
    assert(p.calls == 4 && total == 46);
    p.calls = 0;
    p.reject = 1;
    assert(oxid_library_host_v1(4, 1, price, &p, &total) == OXID_LIBRARY_HOST_FAILED);
    assert(p.calls == 2 && total == 46);
    p.calls = 0;
    p.reject = -1;
    assert(oxid_library_host_v1(1, 0, price, &p, &total) == OXID_LIBRARY_DIVISION_BY_ZERO);
    assert(p.calls == 1 && total == 46);
    assert(oxid_library_host_v1(2, 1, maximum, NULL, &total) == OXID_LIBRARY_OVERFLOW);
    assert(total == 46);
    assert(oxid_library_host_v1(0, 1, price, &p, &total) == 0);
    assert(p.calls == 1 && total == 0);
    return 0;
}
