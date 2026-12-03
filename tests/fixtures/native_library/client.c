#include "oxid_library.h"
#include <stdatomic.h>
#include <stdbool.h>
#include <string.h>

#ifdef _WIN32
#include <windows.h>
typedef HANDLE thread_handle;
#else
#include <pthread.h>
#include <sched.h>
typedef pthread_t thread_handle;
#endif

enum { worker_count = 4, rounds = 128 };

typedef struct {
    int32_t unit;
    bool fuel_only;
    bool passed;
} worker_input;

static atomic_uint ready;
static atomic_bool start;

static void yield_thread(void) {
#ifdef _WIN32
    SwitchToThread();
#else
    sched_yield();
#endif
}

static bool calls(int32_t unit, bool fuel_only) {
    int32_t result = -100;
    if (oxid_library_abi_version() != 1) return false;
    if (oxid_library_call_v1(unit, 3, 2, &result) != (fuel_only ? 3 : 0)) return false;
    int32_t expected = fuel_only ? -100 : unit * 3 / 2;
    if (result != expected) return false;
    if (oxid_library_call_v1(1, 1, 0, &result) != (fuel_only ? 3 : 2)) return false;
    if (result != expected) return false;
    return oxid_library_call_v1(1, 1, 1, NULL) == 4;
}

static void run_worker(worker_input *input) {
    atomic_fetch_add_explicit(&ready, 1, memory_order_relaxed);
    while (!atomic_load_explicit(&start, memory_order_acquire)) yield_thread();
    for (unsigned round = 0; round < rounds; ++round) {
        if (!calls(input->unit, input->fuel_only)) return;
    }
    input->passed = true;
}

#ifdef _WIN32
static DWORD WINAPI worker_entry(void *opaque) {
    run_worker(opaque);
    return 0;
}
#else
static void *worker_entry(void *opaque) {
    run_worker(opaque);
    return NULL;
}
#endif

int main(int argc, char **argv) {
    if (argc != 2 || (strcmp(argv[1], "pricing") && strcmp(argv[1], "fuel"))) return 1;
    bool fuel_only = !strcmp(argv[1], "fuel");
    if (!calls(1250, fuel_only)) return 2;

    thread_handle threads[worker_count];
    worker_input inputs[worker_count];
    unsigned started = 0;
    for (; started < worker_count; ++started) {
        inputs[started] = (worker_input){1250 + (int32_t)started * 2, fuel_only, false};
#ifdef _WIN32
        threads[started] = CreateThread(NULL, 0, worker_entry, &inputs[started], 0, NULL);
        if (threads[started] == NULL) break;
#else
        if (pthread_create(&threads[started], NULL, worker_entry, &inputs[started])) break;
#endif
    }
    while (atomic_load_explicit(&ready, memory_order_relaxed) != started) yield_thread();
    atomic_store_explicit(&start, true, memory_order_release);

    bool passed = started == worker_count;
    for (unsigned worker = 0; worker < started; ++worker) {
#ifdef _WIN32
        if (WaitForSingleObject(threads[worker], INFINITE) != WAIT_OBJECT_0) return 3;
        if (!CloseHandle(threads[worker])) passed = false;
#else
        if (pthread_join(threads[worker], NULL)) return 3;
#endif
        if (!inputs[worker].passed) passed = false;
    }
    return passed && calls(1250, fuel_only) ? 0 : 4;
}
