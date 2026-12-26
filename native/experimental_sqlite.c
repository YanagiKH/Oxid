/* The VM and generated programs use this same, synchronous SQLite adapter.
 * A connection owns all its transactions. No borrowed SQL or statement
 * survives the call, including on an unexpected row or a busy database. */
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

#define OXID_SQLITE_API(X) \
    X(sqlite3_open_v2) X(sqlite3_close_v2) X(sqlite3_db_config) \
    X(sqlite3_prepare_v3) X(sqlite3_bind_parameter_count) X(sqlite3_column_count) \
    X(sqlite3_stmt_readonly) X(sqlite3_step) X(sqlite3_column_type) \
    X(sqlite3_column_int64) X(sqlite3_finalize) X(sqlite3_progress_handler) \
    X(sqlite3_libversion_number)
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
    *out = db;
    return 0;
}

void oxid_db_close(void *db) { (void)oxid_sql.p_sqlite3_close_v2(db); }

static int oxid_sql_progress(void *budget) {
    return --*(int *)budget <= 0;
}

/* SQL is one complete trusted statement. No silent ignored parameters,
 * writes on a read call, or truncation of a multirow result. */
int32_t oxid_db_run(void *db, const uint8_t *bytes, int32_t length, int32_t query, int32_t *out) {
    if (length > 65536) return SQLITE_TOOBIG;
    if (length <= 0 || !bytes || memchr(bytes, 0, (size_t)length)) return SQLITE_MISUSE;
    sqlite3_stmt *stmt = NULL;
    const char *tail = NULL;
    const char *end = (const char *)bytes + length;
    int budget = 2000;
    oxid_sql.p_sqlite3_progress_handler(db, 1000, oxid_sql_progress, &budget);
    int rc = oxid_sql.p_sqlite3_prepare_v3(db, (const char *)bytes, length, 0, &stmt, &tail);
    if (rc == SQLITE_OK) {
        while (tail < end && (*tail == ' ' || *tail == '\t' || *tail == '\n' || *tail == '\r')) ++tail;
        if (!stmt || tail != end || oxid_sql.p_sqlite3_bind_parameter_count(stmt)) rc = SQLITE_MISUSE;
        else if (oxid_sql.p_sqlite3_column_count(stmt) != query) rc = SQLITE_MISMATCH;
        else if (query && !oxid_sql.p_sqlite3_stmt_readonly(stmt)) rc = SQLITE_READONLY;
    }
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
