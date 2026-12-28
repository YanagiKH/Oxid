/* Nonblocking client sockets. The interpreter and standalone programs
 * share address parsing, connection progress, and socket ownership rules. */
#ifndef _POSIX_C_SOURCE
#define _POSIX_C_SOURCE 200809L
#endif
/* Apple's headers hide SO_NOSIGPIPE from strict POSIX translation units. */
#if defined(__APPLE__) && !defined(_DARWIN_C_SOURCE)
#define _DARWIN_C_SOURCE 1
#endif
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include <errno.h>
#if !defined(_WIN32)
#include <fcntl.h>
#include <unistd.h>
#endif
#if defined(_WIN32)
#include <winsock2.h>
#include <ws2tcpip.h>
#pragma comment(lib, "ws2_32.lib")
typedef SOCKET oxid_socket;
#define OXID_INVALID_SOCKET INVALID_SOCKET
static int socket_error(void) {
    int error = WSAGetLastError();
    return error == WSAEWOULDBLOCK ? 11 : error == WSAEINTR ? 4 : error;
}
static void release_socket(oxid_socket handle) {
    if (handle != INVALID_SOCKET) (void)closesocket(handle);
    (void)WSACleanup();
}
static int configure_socket(oxid_socket handle) {
    u_long enabled = 1;
    if (ioctlsocket(handle, FIONBIO, &enabled) != 0) return socket_error();
    if (!SetHandleInformation((HANDLE)handle, HANDLE_FLAG_INHERIT, 0)) return (int)GetLastError();
    return 0;
}
#else
#include <netinet/in.h>
#include <sys/socket.h>
#include <poll.h>
typedef int oxid_socket;
#define OXID_INVALID_SOCKET (-1)
static int socket_error(void) {
    return errno == EAGAIN || errno == EWOULDBLOCK ? 11 : errno;
}
static void release_socket(oxid_socket handle) {
    if (handle != OXID_INVALID_SOCKET) (void)close(handle);
}
static int configure_socket(oxid_socket handle) {
    int flags = fcntl(handle, F_GETFL, 0);
    if (flags < 0 || fcntl(handle, F_SETFD, FD_CLOEXEC) < 0 ||
        fcntl(handle, F_SETFL, flags | O_NONBLOCK) < 0) return socket_error();
#if defined(__APPLE__)
    int on = 1;
    if (setsockopt(handle, SOL_SOCKET, SO_NOSIGPIPE, &on, sizeof(on)) < 0) return socket_error();
#endif
    return 0;
}
#endif

/* Standalone plain TCP programs do not link the OpenSSL adapter.
 * The interpreter builds both adapters as distinct translation units. */
#if defined(__linux__) && (defined(OXID_TLS_RUNTIME) || !defined(OXID_TCP_RUNTIME))
#define OXID_CLIENT_TLS 1
int32_t oxid_tls_client(int fd, const uint8_t *ip, const char *host, void **out);
int32_t oxid_tls_handshake(void *session);
void oxid_tls_free_session(void *session);
#endif
enum { OXID_HANDSHAKING = -3, OXID_RESOLVING = -4 };

/* Accept exactly four canonical decimal octets and a nonzero decimal port.
 * Never pass untrusted input to a resolver. */
static int parse_ipv4(const uint8_t *bytes, int32_t length, struct sockaddr_in *out) {
    if (!bytes || length < 9 || length > 21) return 22;
    uint32_t ip = 0;
    int32_t at = 0;
    for (int part = 0; part < 5; ++part) {
        uint32_t value = 0;
        int32_t start = at;
        while (at < length && bytes[at] >= '0' && bytes[at] <= '9') {
            if (at != start && bytes[start] == '0') return 22;
            value = value * 10 + (uint32_t)(bytes[at++] - '0');
            if (value > (part == 4 ? 65535u : 255u)) return 22;
        }
        if (at == start) return 22;
        if (part < 4) {
            if (at == length || bytes[at++] != (part == 3 ? ':' : '.')) return 22;
            ip = (ip << 8) | value;
        } else {
            if (at != length || !value) return 22;
            memset(out, 0, sizeof(*out));
#if defined(__APPLE__)
            out->sin_len = sizeof(*out);
#endif
            out->sin_family = AF_INET;
            out->sin_addr.s_addr = htonl(ip);
            out->sin_port = htons((uint16_t)value);
        }
    }
    return 0;
}

static int connect_status(int error) {
#if defined(_WIN32)
    if (error == WSAEINPROGRESS || error == WSAEALREADY ||
        error == WSAEWOULDBLOCK || error == WSAEINTR) return 11;
#else
    if (error == EINPROGRESS || error == EALREADY ||
        error == EWOULDBLOCK || error == EINTR) return 11;
#endif
    return error;
}

#ifdef OXID_CLIENT_TLS
#include <netdb.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdlib.h>

/* Validate the name and port before starting any lookup. AI_NUMERICHOST
 * only parses numeric spellings and never consults a name server. */
static int parse_tls_host(const uint8_t *bytes, int32_t length, char *host,
    uint16_t *service) {
    if (!bytes || length < 3 || length > 259) return EINVAL;
    int32_t end = 0;
    int label = 0;
    int final_has_letter = 0;
    while (end < length && bytes[end] != ':') {
        if (end >= 253) return EINVAL;
        uint8_t byte = bytes[end];
        if (byte >= 'A' && byte <= 'Z') byte += 'a' - 'A';
        if (byte == '.') {
            if (label == 0 || host[end - 1] == '-') return EINVAL;
            label = 0;
            final_has_letter = 0;
        } else {
            if (byte >= 'a' && byte <= 'z') final_has_letter = 1;
            else if (byte == '-') {
                if (label == 0) return EINVAL;
            } else if (byte < '0' || byte > '9') return EINVAL;
            if (++label > 63) return EINVAL;
        }
        host[end++] = (char)byte;
    }
    if (label == 0 || !final_has_letter || host[end - 1] == '-' ||
        end + 1 >= length || bytes[end + 1] == '0') return EINVAL;
    host[end] = 0;
    uint32_t port = 0;
    for (int32_t i = end + 1; i < length; ++i) {
        if (bytes[i] < '0' || bytes[i] > '9') return EINVAL;
        port = port * 10 + (uint32_t)(bytes[i] - '0');
        if (port > 65535) return EINVAL;
    }
    /* Also reject historical numeric spellings such as 0x7f000001. */
    struct addrinfo hints = {0};
    hints.ai_family = AF_INET;
    hints.ai_socktype = SOCK_STREAM;
    hints.ai_protocol = IPPROTO_TCP;
    hints.ai_flags = AI_NUMERICHOST;
    struct addrinfo *addresses = NULL;
    int error = getaddrinfo(host, NULL, &hints, &addresses);
    if (!error) {
        freeaddrinfo(addresses);
        return EINVAL;
    }
    if (error != EAI_NONAME) return error == EAI_MEMORY ? ENOMEM : EIO;
    *service = (uint16_t)port;
    return 0;
}

static int resolve_tls_host(const char *host, uint16_t port, struct sockaddr_in *out) {
    struct addrinfo hints = {0};
    hints.ai_family = AF_INET;
    hints.ai_socktype = SOCK_STREAM;
    hints.ai_protocol = IPPROTO_TCP;
    struct addrinfo *addresses = NULL;
    int error = getaddrinfo(host, NULL, &hints, &addresses);
    if (error) {
        if (error == EAI_AGAIN) return EAGAIN;
        if (error == EAI_NONAME) return ENOENT;
        if (error == EAI_MEMORY) return ENOMEM;
        return EIO;
    }
    int result = ENOENT;
    for (const struct addrinfo *p = addresses; p; p = p->ai_next) {
        if (p->ai_family == AF_INET && p->ai_addr && p->ai_addrlen == sizeof(*out)) {
            memcpy(out, p->ai_addr, sizeof(*out));
            out->sin_port = htons((uint16_t)port);
            result = 0;
            break;
        }
    }
    freeaddrinfo(addresses);
    return result;
}

/* The endpoint and the detached worker have one reference each. Only the
 * endpoint touches TLS or starts TCP. Closing during a lookup cannot connect
 * a reused descriptor, even when the system resolver returns much later. */
enum { OXID_MAX_LOOKUPS = 8 };
static _Atomic unsigned live_lookups;
typedef struct {
    _Atomic unsigned references;
    _Atomic int done;
    char host[254];
    uint16_t port;
    struct sockaddr_in address;
    int error;
    void *session;
} oxid_lookup;

static void release_lookup(oxid_lookup *lookup) {
    if (atomic_fetch_sub(&lookup->references, 1) == 1) {
        free(lookup);
        atomic_fetch_sub(&live_lookups, 1);
    }
}

static void *lookup_worker(void *context) {
    oxid_lookup *lookup = context;
    int error = resolve_tls_host(lookup->host, lookup->port, &lookup->address);
    /* Error 11 is reserved for an unfinished poll. */
    lookup->error = error == EAGAIN ? EHOSTUNREACH : error;
    atomic_store_explicit(&lookup->done, 1, memory_order_release);
    release_lookup(lookup);
    return NULL;
}

static int begin_lookup(const char *host, uint16_t port, void **slot) {
    if (atomic_fetch_add(&live_lookups, 1) >= OXID_MAX_LOOKUPS) {
        atomic_fetch_sub(&live_lookups, 1);
        return EAGAIN;
    }
    oxid_lookup *lookup = calloc(1, sizeof(*lookup));
    if (!lookup) {
        atomic_fetch_sub(&live_lookups, 1);
        return ENOMEM;
    }
    atomic_init(&lookup->references, 2);
    atomic_init(&lookup->done, 0);
    memcpy(lookup->host, host, strlen(host) + 1);
    lookup->port = port;
    lookup->session = *slot;
    pthread_attr_t attr;
    int error = pthread_attr_init(&attr);
    if (!error) {
        pthread_t thread;
        error = pthread_attr_setdetachstate(&attr, PTHREAD_CREATE_DETACHED);
        if (!error) error = pthread_attr_setstacksize(&attr, 1024 * 1024);
        if (!error) error = pthread_create(&thread, &attr, lookup_worker, lookup);
        pthread_attr_destroy(&attr);
    }
    if (error) {
        free(lookup);
        atomic_fetch_sub(&live_lookups, 1);
        return error;
    }
    *slot = lookup;
    return 0;
}

/* Only OXID_RESOLVING stores a lookup in the endpoint's TLS slot. */
void oxid_connect_free_session(void *slot, int32_t state) {
    if (state == OXID_RESOLVING) {
        oxid_lookup *lookup = slot;
        slot = lookup->session;
        release_lookup(lookup);
    }
    oxid_tls_free_session(slot);
}
#endif

static int begin_tcp(oxid_socket handle, const struct sockaddr_in *address) {
    if (connect(handle, (const struct sockaddr *)address, sizeof(*address)) == 0) return 0;
    int error = connect_status(socket_error());
    return error == 4 ? 11 : error;
}

int32_t oxid_connect_open(const uint8_t *bytes, int32_t length, int32_t resolve_host,
    uintptr_t *socket_out, int32_t *state, void **tls) {
    struct sockaddr_in address;
    int error;
#ifdef OXID_CLIENT_TLS
    char host[254];
    uint16_t port = 0;
#endif
    if (resolve_host) {
#ifdef OXID_CLIENT_TLS
        if (!tls || (resolve_host != 1 && resolve_host != 2)) return EINVAL;
        error = parse_tls_host(bytes, length, host, &port);
        if (!error && resolve_host == 1) error = resolve_tls_host(host, port, &address);
#else
        return 38;
#endif
    } else {
        error = parse_ipv4(bytes, length, &address);
    }
    if (error) return error;
#if defined(_WIN32)
    WSADATA data;
    error = WSAStartup(MAKEWORD(2, 2), &data);
    if (error) return error;
#endif
    oxid_socket handle = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    error = handle == OXID_INVALID_SOCKET ? socket_error() : configure_socket(handle);
    if (error) {
        release_socket(handle);
        return error;
    }
    if (tls) {
#ifdef OXID_CLIENT_TLS
        error = oxid_tls_client(handle, resolve_host ? NULL : (const uint8_t *)&address.sin_addr,
                                resolve_host ? host : NULL, tls);
#else
        error = 38;
#endif
        if (error) {
            release_socket(handle);
            return error;
        }
    }
#ifdef OXID_CLIENT_TLS
    if (resolve_host == 2) {
        error = begin_lookup(host, port, tls);
        if (error) {
            oxid_tls_free_session(*tls);
            release_socket(handle);
            return error;
        }
        *socket_out = (uintptr_t)handle;
        *state = OXID_RESOLVING;
        return 0;
    }
#endif
    error = begin_tcp(handle, &address);
    if (error && error != 11) {
#ifdef OXID_CLIENT_TLS
        if (tls) oxid_tls_free_session(*tls);
#endif
        release_socket(handle);
        return error;
    }
    *socket_out = (uintptr_t)handle;
    *state = !error && tls ? OXID_HANDSHAKING : error;
    return 0;
}

/* Writable includes refused connections. SO_ERROR is consumed by the
 * query, so the owner must retain the first definitive result. */
static int32_t poll_tcp(uintptr_t raw) {
    oxid_socket handle = (oxid_socket)raw;
    int error = 0;
#if defined(_WIN32)
    WSAPOLLFD descriptor = { handle, POLLWRNORM, 0 };
    int size = sizeof(error);
    int count = WSAPoll(&descriptor, 1, 0);
#else
    struct pollfd descriptor = { handle, POLLOUT, 0 };
    socklen_t size = sizeof(error);
    int count = poll(&descriptor, 1, 0);
#endif
    if (!count) return 11;
    if (count < 0) {
        error = socket_error();
        return error == 4 ? 11 : error;
    }
    if (descriptor.revents & POLLNVAL) return 9;
    if (getsockopt(handle, SOL_SOCKET, SO_ERROR, (char *)&error, &size) != 0) {
        error = socket_error();
        return error == 4 ? 11 : error;
    }
    return connect_status(error);
}

/* Only TCP completion reads SO_ERROR. Later polls drive the TLS handshake
 * or return the stored result, never restarting either stage. */
int32_t oxid_connect_poll(uintptr_t raw, void **slot, int32_t *state) {
#ifdef OXID_CLIENT_TLS
    if (*state == OXID_RESOLVING) {
        oxid_lookup *lookup = *slot;
        if (!atomic_load_explicit(&lookup->done, memory_order_acquire)) return 11;
        *slot = lookup->session;
        int error = lookup->error;
        if (!error) error = begin_tcp((oxid_socket)raw, &lookup->address);
        release_lookup(lookup);
        *state = error ? error : OXID_HANDSHAKING;
    }
#endif
    void *tls = slot ? *slot : NULL;
    if (*state == 11) {
        *state = poll_tcp(raw);
        if (!*state && tls) *state = OXID_HANDSHAKING;
    }
    if (*state == OXID_HANDSHAKING) {
#ifdef OXID_CLIENT_TLS
        int32_t result = oxid_tls_handshake(tls);
        if (result == 11) return 11;
        *state = result;
#else
        *state = 38;
#endif
    }
    return *state;
}

void oxid_connect_close(uintptr_t raw) {
    release_socket((oxid_socket)raw);
}
