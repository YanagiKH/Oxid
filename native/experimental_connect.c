/* Nonblocking client sockets. The interpreter and standalone programs
 * share address parsing, connection progress, and socket ownership rules. */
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
int32_t oxid_tls_client(int fd, const uint8_t *ip, void **out);
int32_t oxid_tls_handshake(void *session);
void oxid_tls_free_session(void *session);
#endif
enum { OXID_HANDSHAKING = -3 };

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

int32_t oxid_connect_open(const uint8_t *bytes, int32_t length,
    uintptr_t *socket_out, int32_t *state, void **tls) {
    struct sockaddr_in address;
    int error = parse_ipv4(bytes, length, &address);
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
        error = oxid_tls_client(handle, (const uint8_t *)&address.sin_addr, tls);
#else
        error = 38;
#endif
        if (error) {
            release_socket(handle);
            return error;
        }
    }
    if (connect(handle, (const struct sockaddr *)&address, sizeof(address)) != 0) {
        error = connect_status(socket_error());
        if (error == 4) error = 11;
    }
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
int32_t oxid_connect_poll(uintptr_t raw, void *tls, int32_t *state) {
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
