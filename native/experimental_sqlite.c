/* Shared by the interpreter and generated programs. One File owns a connection
 * and at most one worker. Never hand the worker an Oxid pointer. */
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#if defined(__linux__) && defined(__has_include)
#if __has_include(<sqlite3.h>)
#include <sqlite3.h>
#endif
#endif

#if defined(__linux__) && defined(SQLITE_VERSION_NUMBER) && SQLITE_VERSION_NUMBER >= 3031000
#include <dlfcn.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdlib.h>

#define OXID_SQLITE_API(X) \
    X(sqlite3_open_v2) X(sqlite3_close_v2) X(sqlite3_db_config) \
    X(sqlite3_prepare_v3) X(sqlite3_bind_parameter_count) X(sqlite3_column_count) \
    X(sqlite3_stmt_readonly) X(sqlite3_step) X(sqlite3_column_type) \
    X(sqlite3_column_int64) X(sqlite3_finalize) X(sqlite3_progress_handler) \
    X(sqlite3_libversion_number) X(sqlite3_threadsafe) X(sqlite3_interrupt)
#define OXID_SQLITE_DECLARE(symbol) __typeof__(symbol) *p_##symbol;
static struct { OXID_SQLITE_API(OXID_SQLITE_DECLARE) int ready; } oxid_sql;
#undef OXID_SQLITE_DECLARE
static pthread_once_t oxid_sql_once = PTHREAD_ONCE_INIT;

static void oxid_load_sqlite(void) {
    void *library = dlopen("libsqlite3.so.0", RTLD_NOW | RTLD_LOCAL);
    if (!library) return;
#define OXID_SQLITE_LOAD(name) do { \
        void *symbol = dlsym(library, #name); \
        if (!symbol) { dlclose(library); return; } \
        _Static_assert(sizeof(symbol) == sizeof(oxid_sql.p_##name), "ELF pointer width"); \
        memcpy(&oxid_sql.p_##name, &symbol, sizeof(symbol)); \
    } while (0);
    OXID_SQLITE_API(OXID_SQLITE_LOAD)
#undef OXID_SQLITE_LOAD
    if (oxid_sql.p_sqlite3_libversion_number() < 3031000) { dlclose(library); return; }
    oxid_sql.ready = 1;
}
#undef OXID_SQLITE_API

typedef struct oxid_sql_worker oxid_sql_worker;
typedef struct {
    sqlite3 *db;
    oxid_sql_worker *worker;
} oxid_db;

int32_t oxid_db_open(const uint8_t *bytes, int32_t length, void **out) {
    if (!out || !bytes || length <= 0 || length >= 4096 ||
        memchr(bytes, 0, (size_t)length)) return SQLITE_MISUSE;
    if (pthread_once(&oxid_sql_once, oxid_load_sqlite) || !oxid_sql.ready) return 38;
    char path[4096];
    memcpy(path, bytes, (size_t)length);
    path[length] = 0;
    sqlite3 *db = NULL;
    int rc = oxid_sql.p_sqlite3_open_v2(path, &db, SQLITE_OPEN_CREATE | SQLITE_OPEN_READWRITE |
                                        SQLITE_OPEN_FULLMUTEX | SQLITE_OPEN_NOFOLLOW, NULL);
    if (rc == SQLITE_OK) rc = oxid_sql.p_sqlite3_db_config(db, SQLITE_DBCONFIG_DEFENSIVE, 1, NULL);
    if (rc == SQLITE_OK) rc = oxid_sql.p_sqlite3_db_config(db, SQLITE_DBCONFIG_TRUSTED_SCHEMA, 0, NULL);
    if (rc != SQLITE_OK) {
        if (db) oxid_sql.p_sqlite3_close_v2(db);
        return rc;
    }
    oxid_db *handle = calloc(1, sizeof(*handle));
    if (!handle) {
        oxid_sql.p_sqlite3_close_v2(db);
        return SQLITE_NOMEM;
    }
    handle->db = db;
    *out = handle;
    return 0;
}

typedef struct {
    int remaining;
    atomic_int *cancelled;
} oxid_sql_budget;

static int oxid_sql_progress(void *data) {
    oxid_sql_budget *budget = data;
    return --budget->remaining <= 0 ||
           (budget->cancelled && atomic_load(budget->cancelled));
}

/* SQL is one complete trusted statement. No silent ignored parameters,
 * writes on a read call, or truncation of a multirow result. */
static int oxid_sql_statement(sqlite3 *db, const uint8_t *bytes, int32_t length,
                              int query, int32_t *out, atomic_int *cancelled) {
    if (length > 65536) return SQLITE_TOOBIG;
    if (length <= 0 || !bytes || memchr(bytes, 0, (size_t)length)) return SQLITE_MISUSE;
    sqlite3_stmt *stmt = NULL;
    const char *tail = NULL;
    const char *end = (const char *)bytes + length;
    oxid_sql_budget budget = {2000, cancelled};
    oxid_sql.p_sqlite3_progress_handler(db, 1000, oxid_sql_progress, &budget);
    int rc = oxid_sql.p_sqlite3_prepare_v3(db, (const char *)bytes, length, 0, &stmt, &tail);
    if (rc == SQLITE_OK) {
        while (tail < end && (*tail == ' ' || *tail == '\t' || *tail == '\n' || *tail == '\r')) ++tail;
        if (!stmt || tail != end || oxid_sql.p_sqlite3_bind_parameter_count(stmt)) rc = SQLITE_MISUSE;
        else if (oxid_sql.p_sqlite3_column_count(stmt) != query) rc = SQLITE_MISMATCH;
        else if (query && !oxid_sql.p_sqlite3_stmt_readonly(stmt)) rc = SQLITE_READONLY;
    }
    if (rc == SQLITE_OK && cancelled && atomic_load(cancelled)) rc = SQLITE_INTERRUPT;
    if (rc == SQLITE_OK) {
        rc = oxid_sql.p_sqlite3_step(stmt);
        if (rc == SQLITE_ROW && query) {
            if (oxid_sql.p_sqlite3_column_type(stmt, 0) != SQLITE_INTEGER) rc = SQLITE_MISMATCH;
            else {
                sqlite3_int64 number = oxid_sql.p_sqlite3_column_int64(stmt, 0);
                if (number < INT32_MIN || number > INT32_MAX) rc = SQLITE_RANGE;
                else {
                    rc = oxid_sql.p_sqlite3_step(stmt);
                    if (rc == SQLITE_DONE) { *out = (int32_t)number; rc = SQLITE_ROW; }
                    else if (rc == SQLITE_ROW) rc = SQLITE_TOOBIG;
                }
            }
        } else if (rc == SQLITE_DONE && !query) rc = SQLITE_OK;
    }
    if (stmt) {
        int finalize = oxid_sql.p_sqlite3_finalize(stmt);
        if (finalize != SQLITE_OK) rc = finalize;
    }
    oxid_sql.p_sqlite3_progress_handler(db, 0, NULL, NULL);
    return rc;
}
/* The owner is the only submitting thread. The mutex protects handoff and
 * collection. The worker never holds it while executing SQLite statements. */
enum oxid_sql_state { OXID_DB_IDLE, OXID_DB_SUBMITTED, OXID_DB_DONE, OXID_DB_STOP };
struct oxid_sql_worker {
    pthread_t thread;
    pthread_mutex_t mutex;
    pthread_cond_t ready;
    enum oxid_sql_state state;
    atomic_int cancelled;
    sqlite3 *db;
    int query;
    int32_t length, result, number;
    uint8_t sql[65536];
};

static atomic_int oxid_sql_workers;

static void *oxid_sql_background(void *arg) {
    oxid_sql_worker *worker = arg;
    pthread_mutex_lock(&worker->mutex);
    for (;;) {
        while (worker->state != OXID_DB_SUBMITTED && worker->state != OXID_DB_STOP)
            pthread_cond_wait(&worker->ready, &worker->mutex);
        if (worker->state == OXID_DB_STOP) break;
        pthread_mutex_unlock(&worker->mutex);
        int32_t value = 0;
        int rc = atomic_load(&worker->cancelled) ? SQLITE_INTERRUPT :
            oxid_sql_statement(worker->db, worker->sql, worker->length, worker->query,
                               &value, &worker->cancelled);
        pthread_mutex_lock(&worker->mutex);
        if (worker->state == OXID_DB_STOP) break;
        worker->number = value;
        worker->result = rc == SQLITE_OK ? SQLITE_DONE : rc;
        worker->state = OXID_DB_DONE;
    }
    pthread_mutex_unlock(&worker->mutex);
    return NULL;
}

static int oxid_sql_spawn(oxid_db *owner) {
    if (!oxid_sql.p_sqlite3_threadsafe()) return 38;
    if (atomic_fetch_add(&oxid_sql_workers, 1) >= 8) {
        atomic_fetch_sub(&oxid_sql_workers, 1);
        return -2;
    }
    oxid_sql_worker *worker = calloc(1, sizeof(*worker));
    if (!worker) goto release;
    atomic_init(&worker->cancelled, 0);
    worker->db = owner->db;
    if (pthread_mutex_init(&worker->mutex, NULL)) goto destroy;
    if (pthread_cond_init(&worker->ready, NULL)) goto destroy_mutex;
    if (pthread_create(&worker->thread, NULL, oxid_sql_background, worker)) goto destroy_cond;
    owner->worker = worker;
    return SQLITE_OK;
destroy_cond:
    pthread_cond_destroy(&worker->ready);
destroy_mutex:
    pthread_mutex_destroy(&worker->mutex);
destroy:
    free(worker);
release:
    atomic_fetch_sub(&oxid_sql_workers, 1);
    return SQLITE_NOMEM;
}

static void oxid_sql_cancel(oxid_sql_worker *worker) {
    if (worker->state == OXID_DB_SUBMITTED) {
        atomic_store(&worker->cancelled, 1);
        oxid_sql.p_sqlite3_interrupt(worker->db);
    }
}

void oxid_db_close(void *handle) {
    oxid_db *owner = handle;
    oxid_sql_worker *worker = owner->worker;
    if (worker) {
        pthread_mutex_lock(&worker->mutex);
        oxid_sql_cancel(worker);
        worker->state = OXID_DB_STOP;
        pthread_cond_signal(&worker->ready);
        pthread_mutex_unlock(&worker->mutex);
        pthread_join(worker->thread, NULL);
        pthread_cond_destroy(&worker->ready);
        pthread_mutex_destroy(&worker->mutex);
        free(worker);
        atomic_fetch_sub(&oxid_sql_workers, 1);
    }
    oxid_sql.p_sqlite3_close_v2(owner->db);
    free(owner);
}

/* 0/1 execute or query now, 2/3 submit the same work, 4 poll, 5 cancel.
 * A completed statement keeps its slot until the owner consumes the result. */
int32_t oxid_db_run(void *handle, const uint8_t *bytes, int32_t length,
                    int32_t operation, int32_t *out) {
    oxid_db *owner = handle;
    if (!owner || !out || operation < 0 || operation > 5) return SQLITE_MISUSE;
    if (operation == 2 || operation == 3) {
        if (length > 65536) return SQLITE_TOOBIG;
        if (length <= 0 || !bytes || memchr(bytes, 0, (size_t)length)) return SQLITE_MISUSE;
        if (!owner->worker) {
            int rc = oxid_sql_spawn(owner);
            if (rc != SQLITE_OK) return rc;
        }
    }
    oxid_sql_worker *worker = owner->worker;
    if (operation <= 1) {
        if (worker) {
            pthread_mutex_lock(&worker->mutex);
            int idle = worker->state == OXID_DB_IDLE;
            pthread_mutex_unlock(&worker->mutex);
            if (!idle) return SQLITE_MISUSE;
        }
        return oxid_sql_statement(owner->db, bytes, length, operation, out, NULL);
    }
    if (!worker) return SQLITE_MISUSE;
    pthread_mutex_lock(&worker->mutex);
    int rc = SQLITE_MISUSE;
    if (operation == 4 && worker->state == OXID_DB_DONE) {
        rc = worker->result;
        if (rc == SQLITE_ROW) *out = worker->number;
        worker->state = OXID_DB_IDLE;
    } else if (operation == 4 && worker->state == OXID_DB_SUBMITTED) {
        rc = -1;
    } else if (operation == 5 && worker->state != OXID_DB_IDLE) {
        oxid_sql_cancel(worker);
        rc = SQLITE_OK;
    } else if (operation < 4 && worker->state == OXID_DB_IDLE) {
        memcpy(worker->sql, bytes, (size_t)length);
        worker->length = length;
        worker->query = operation == 3;
        atomic_store(&worker->cancelled, 0);
        worker->state = OXID_DB_SUBMITTED;
        pthread_cond_signal(&worker->ready);
        rc = SQLITE_OK;
    }
    pthread_mutex_unlock(&worker->mutex);
    return rc;
}
#else
int32_t oxid_db_open(const uint8_t *bytes, int32_t length, void **out) {
    (void)bytes; (void)length; (void)out;
    return 38;
}
void oxid_db_close(void *db) { (void)db; }
int32_t oxid_db_run(void *db, const uint8_t *bytes, int32_t length, int32_t query, int32_t *out) {
    (void)db; (void)bytes; (void)length; (void)query; (void)out;
    return 38;
}
#endif
