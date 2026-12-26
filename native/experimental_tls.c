/* OpenSSL 3 transport shared by the interpreter and native executables.
 * Load the library only for an explicit TLS request. No plaintext fallback.
 * Each listener owns one SSL_CTX, each accepted stream owns one SSL. */
#ifndef _POSIX_C_SOURCE
#define _POSIX_C_SOURCE 200809L
#endif
#include <stdint.h>
#include <stddef.h>
#include <errno.h>
#include <string.h>
#if defined(__linux__) && defined(__has_include)
#if __has_include(<openssl/ssl.h>)
#include <openssl/ssl.h>
#include <openssl/err.h>
#include <openssl/x509v3.h>
#endif
#endif

#if defined(__linux__) && defined(OPENSSL_VERSION_MAJOR) && OPENSSL_VERSION_MAJOR == 3
#include <dlfcn.h>
#include <pthread.h>
#include <signal.h>
#include <time.h>

#define OXID_TLS_SYMBOLS(X) \
    X(TLS_server_method) X(SSL_CTX_new) X(SSL_CTX_free) X(SSL_CTX_ctrl) \
    X(SSL_CTX_set_default_passwd_cb) X(SSL_CTX_use_certificate_chain_file) \
    X(SSL_CTX_use_PrivateKey_file) X(SSL_CTX_check_private_key) \
    X(SSL_new) X(SSL_free) X(SSL_set_fd) X(SSL_set_accept_state) X(SSL_ctrl) \
    X(SSL_pending) X(SSL_read) X(SSL_write) X(SSL_get_error) X(SSL_shutdown) \
    X(TLS_client_method) X(SSL_CTX_set_verify) X(SSL_CTX_set_default_verify_paths) \
    X(SSL_get0_param) X(X509_VERIFY_PARAM_set1_ip) X(SSL_set_connect_state) \
    X(X509_VERIFY_PARAM_set1_host) X(X509_VERIFY_PARAM_set_hostflags) \
    X(SSL_do_handshake) X(SSL_get_verify_result) X(ERR_clear_error)

#define OXID_TLS_DECL(name) __typeof__(name) *p_##name;
static struct { OXID_TLS_SYMBOLS(OXID_TLS_DECL) int ready; } oxid_ssl;
#undef OXID_TLS_DECL
static pthread_once_t oxid_ssl_once = PTHREAD_ONCE_INIT;

static void oxid_load_ssl(void) {
    void *library = dlopen("libssl.so.3", RTLD_NOW | RTLD_LOCAL);
    if (!library) return;
    /* POSIX dlsym supplies the function pointer with the header's ABI. */
#define OXID_TLS_LOAD(name) do { \
        void *symbol = dlsym(library, #name); \
        if (!symbol) { dlclose(library); return; } \
        _Static_assert(sizeof(symbol) == sizeof(oxid_ssl.p_##name), "ELF pointer width"); \
        memcpy(&oxid_ssl.p_##name, &symbol, sizeof(symbol)); \
    } while (0);
    OXID_TLS_SYMBOLS(OXID_TLS_LOAD)
#undef OXID_TLS_LOAD
    oxid_ssl.ready = 1;
}
#undef OXID_TLS_SYMBOLS

static int oxid_no_passphrase(char *buffer, int size, int writing, void *userdata) {
    (void)buffer; (void)size; (void)writing; (void)userdata;
    return 0;
}

int32_t oxid_tls_identity(const uint8_t *bytes, int32_t length, void **out) {
    if (length >= 4096) return ENAMETOOLONG;
    if (!out || length <= 0 || !bytes || memchr(bytes, 0, (size_t)length)) return EINVAL;
    if (pthread_once(&oxid_ssl_once, oxid_load_ssl) || !oxid_ssl.ready) return ENOSYS;
    char path[4096];
    memcpy(path, bytes, (size_t)length);
    path[length] = 0;
    oxid_ssl.p_ERR_clear_error();
    SSL_CTX *ctx = oxid_ssl.p_SSL_CTX_new(oxid_ssl.p_TLS_server_method());
    if (!ctx) return EIO;
    oxid_ssl.p_SSL_CTX_set_default_passwd_cb(ctx, oxid_no_passphrase);
    if (oxid_ssl.p_SSL_CTX_ctrl(ctx, SSL_CTRL_SET_MIN_PROTO_VERSION, TLS1_2_VERSION, NULL) != 1 ||
        oxid_ssl.p_SSL_CTX_use_certificate_chain_file(ctx, path) != 1 ||
        oxid_ssl.p_SSL_CTX_use_PrivateKey_file(ctx, path, SSL_FILETYPE_PEM) != 1 ||
        oxid_ssl.p_SSL_CTX_check_private_key(ctx) != 1) {
        oxid_ssl.p_SSL_CTX_free(ctx);
        oxid_ssl.p_ERR_clear_error();
        return EINVAL;
    }
    *out = ctx;
    return 0;
}

void oxid_tls_free_identity(void *ctx) { oxid_ssl.p_SSL_CTX_free(ctx); }

void *oxid_tls_session(void *ctx, int fd) {
    oxid_ssl.p_ERR_clear_error();
    SSL *session = oxid_ssl.p_SSL_new(ctx);
    if (!session) return NULL;
    if (oxid_ssl.p_SSL_set_fd(session, fd) != 1) {
        oxid_ssl.p_SSL_free(session);
        return NULL;
    }
    oxid_ssl.p_SSL_ctrl(session, SSL_CTRL_MODE, SSL_MODE_ACCEPT_MOVING_WRITE_BUFFER, NULL);
    oxid_ssl.p_SSL_set_accept_state(session);
    return session;
}

/* Verify a DNS SAN for named connections, or the exact destination IP
 * for numeric connections. OpenSSL retains its own copy of the identity. */
int32_t oxid_tls_client(int fd, const uint8_t *ip, const char *host, void **out) {
    if (pthread_once(&oxid_ssl_once, oxid_load_ssl) || !oxid_ssl.ready) return ENOSYS;
    oxid_ssl.p_ERR_clear_error();
    SSL_CTX *ctx = oxid_ssl.p_SSL_CTX_new(oxid_ssl.p_TLS_client_method());
    if (!ctx) return EIO;
    oxid_ssl.p_SSL_CTX_set_verify(ctx, SSL_VERIFY_PEER, NULL);
    if (oxid_ssl.p_SSL_CTX_ctrl(ctx, SSL_CTRL_SET_MIN_PROTO_VERSION, TLS1_2_VERSION, NULL) != 1 ||
        oxid_ssl.p_SSL_CTX_set_default_verify_paths(ctx) != 1) {
        oxid_ssl.p_SSL_CTX_free(ctx);
        return EIO;
    }
    SSL *client = oxid_ssl.p_SSL_new(ctx);
    oxid_ssl.p_SSL_CTX_free(ctx);
    if (!client) return EIO;
    X509_VERIFY_PARAM *param = oxid_ssl.p_SSL_get0_param(client);
    int configured = 0;
    if (param && host) {
        oxid_ssl.p_X509_VERIFY_PARAM_set_hostflags(param,
            X509_CHECK_FLAG_NEVER_CHECK_SUBJECT | X509_CHECK_FLAG_NO_PARTIAL_WILDCARDS);
        configured = oxid_ssl.p_X509_VERIFY_PARAM_set1_host(param, host, 0) == 1 &&
            oxid_ssl.p_SSL_ctrl(client, SSL_CTRL_SET_TLSEXT_HOSTNAME,
                                TLSEXT_NAMETYPE_host_name, (void *)host) == 1;
    } else if (param) {
        configured = oxid_ssl.p_X509_VERIFY_PARAM_set1_ip(param, ip, 4) == 1;
    }
    if (!configured || oxid_ssl.p_SSL_set_fd(client, fd) != 1) {
        oxid_ssl.p_SSL_free(client);
        return EIO;
    }
    oxid_ssl.p_SSL_ctrl(client, SSL_CTRL_MODE, SSL_MODE_ACCEPT_MOVING_WRITE_BUFFER, NULL);
    oxid_ssl.p_SSL_set_connect_state(client);
    *out = client;
    return 0;
}

int32_t oxid_tls_pending(void *session) {
    return oxid_ssl.p_SSL_pending(session);
}

/* OpenSSL may write during reads, handshakes and shutdown. Suppress only
 * SIGPIPE from this call, leaving signals and handlers of other threads alone. */
static int32_t oxid_tls_call(void *session, int operation, void *bytes, int32_t length) {
    sigset_t mask, old, pending;
    sigemptyset(&mask);
    sigaddset(&mask, SIGPIPE);
    if (pthread_sigmask(SIG_BLOCK, &mask, &old) != 0) return -EIO;
    if (sigpending(&pending) != 0) {
        (void)pthread_sigmask(SIG_SETMASK, &old, NULL);
        return -EIO;
    }
    oxid_ssl.p_ERR_clear_error();
    errno = 0;
    int n = operation == 0 ? oxid_ssl.p_SSL_read(session, bytes, length)
        : operation == 1 ? oxid_ssl.p_SSL_write(session, bytes, length)
        : operation == 3 ? oxid_ssl.p_SSL_do_handshake(session)
        : oxid_ssl.p_SSL_shutdown(session);
    if (n <= 0 && operation != 2) {
        int system_error = errno;
        int error = oxid_ssl.p_SSL_get_error(session, n);
        if (error == SSL_ERROR_WANT_READ || error == SSL_ERROR_WANT_WRITE) n = -11;
        else if (error == SSL_ERROR_ZERO_RETURN && operation == 0) n = 0;
        else if (error == SSL_ERROR_SYSCALL && system_error == EINTR) n = -EINTR;
        else n = -EPROTO;
    }
    if (!sigismember(&pending, SIGPIPE)) {
        struct timespec zero = { 0, 0 };
        while (sigtimedwait(&mask, NULL, &zero) < 0 && errno == EINTR) {}
    }
    (void)pthread_sigmask(SIG_SETMASK, &old, NULL);
    return n;
}

int32_t oxid_tls_handshake(void *session) {
    int32_t result = oxid_tls_call(session, 3, NULL, 0);
    if (result == -11 || result == -EINTR) return 11;
    if (result != 1 || oxid_ssl.p_SSL_get_verify_result(session) != X509_V_OK) return EPROTO;
    return 0;
}

int32_t oxid_tls_read(void *session, uint8_t *bytes, int32_t length) {
    return length > 0 ? oxid_tls_call(session, 0, bytes, length) : 0;
}
int32_t oxid_tls_write(void *session, const uint8_t *bytes, int32_t length) {
    return length > 0 ? oxid_tls_call(session, 1, (void *)bytes, length) : 0;
}
void oxid_tls_free_session(void *session) {
    (void)oxid_tls_call(session, 2, NULL, 0);
    oxid_ssl.p_SSL_free(session);
}
#else
int32_t oxid_tls_identity(const uint8_t *bytes, int32_t length, void **out) {
    (void)bytes; (void)length; (void)out;
    return 38;
}
int32_t oxid_tls_client(int fd, const uint8_t *ip, const char *host, void **out) {
    (void)fd; (void)ip; (void)host; (void)out; return 38;
}
int32_t oxid_tls_handshake(void *session) { (void)session; return 38; }
void oxid_tls_free_identity(void *ctx) { (void)ctx; }
void *oxid_tls_session(void *ctx, int fd) { (void)ctx; (void)fd; return NULL; }
int32_t oxid_tls_pending(void *session) { (void)session; return 0; }
int32_t oxid_tls_read(void *session, uint8_t *bytes, int32_t length) {
    (void)session; (void)bytes; (void)length; return -38;
}
int32_t oxid_tls_write(void *session, const uint8_t *bytes, int32_t length) {
    (void)session; (void)bytes; (void)length; return -38;
}
void oxid_tls_free_session(void *session) { (void)session; }
#endif
