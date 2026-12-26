/* Included by experimental_files.c when a module uses std::net. Each
 * endpoint owns one nonblocking socket, never a C runtime file descriptor. */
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

#if defined(OXID_TLS_RUNTIME) && defined(__linux__)
#include "experimental_tls.c"
#define OXID_TLS_ENDPOINT 1
#endif
typedef struct {
    oxid_socket handle;
    int listener;
#ifdef OXID_TLS_ENDPOINT
    void *tls;
#endif
} oxid_endpoint;

#ifdef OXID_TLS_RUNTIME
static int32_t enable_listener_tls(oxid_endpoint *endpoint, const uint8_t *bytes, int32_t length) {
    if (!endpoint || !endpoint->listener) return 22;
#ifdef OXID_TLS_ENDPOINT
    if (endpoint->tls) return 22;
    return oxid_tls_identity(bytes, length, &endpoint->tls);
#else
    (void)bytes; (void)length;
    return 38;
#endif
}
#endif
_Static_assert(sizeof(oxid_endpoint) <= OXID_TCP_STORAGE, "TCP control extent");
_Static_assert(_Alignof(oxid_endpoint) <= _Alignof(oxid_allocation), "TCP control alignment");
static oxid_endpoint *endpoint_for(oxid_allocation *node) {
    return (oxid_endpoint *)(node + 1);
}
static void close_endpoint(oxid_allocation *node) {
    oxid_endpoint *endpoint = endpoint_for(node);
#ifdef OXID_TLS_ENDPOINT
    if (endpoint->tls) {
        if (endpoint->listener) oxid_tls_free_identity(endpoint->tls);
        else oxid_tls_free_session(endpoint->tls);
    }
#endif
    release_socket(endpoint->handle);
}

static int start_loopback(oxid_socket handle, int32_t port) {
    struct sockaddr_in address;
    memset(&address, 0, sizeof(address));
#if defined(__APPLE__)
    address.sin_len = sizeof(address);
#endif
    address.sin_family = AF_INET;
    address.sin_port = htons((uint16_t)port);
    address.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
#if !defined(_WIN32)
    int on = 1;
    if (setsockopt(handle, SOL_SOCKET, SO_REUSEADDR, &on, sizeof(on)) < 0) return socket_error();
#endif
    if (bind(handle, (const struct sockaddr *)&address, sizeof(address)) != 0 ||
        listen(handle, 128) != 0) return socket_error();
    return 0;
}

static int32_t open_endpoint(oxid_byte_heap *heap, oxid_file *file, int32_t port,
    int accepting, oxid_file_open_result *result) {
    oxid_allocation *listener = NULL;
    if (accepting) {
        if (port || overlaps(file, sizeof(*file), result, sizeof(*result))) return OXID_BUFFER_DESCRIPTOR;
        int32_t status = locate_file(heap, file, &listener);
        if (status) return status;
        if (!listener || listener->capacity != OXID_TCP_NODE || !endpoint_for(listener)->listener) {
            result->tag = 1;
            result->value.error = listener ? EINVAL : EBADF;
            return 0;
        }
    } else {
        if (file) return OXID_BUFFER_DESCRIPTOR;
        if (port < 1 || port > 65535) { result->tag = 1; result->value.error = EINVAL; return 0; }
    }
    oxid_allocation *node = NULL;
    int32_t status = reserve_file_node(heap, OXID_TCP_NODE, result, &node);
    if (status || !node) return status;
#if defined(_WIN32)
    WSADATA data;
    int startup = WSAStartup(MAKEWORD(2, 2), &data);
    if (startup) {
        unlink_node(heap, node);
        result->tag = 1; result->value.error = startup;
        return 0;
    }
#endif
    oxid_socket handle = accepting ? accept(endpoint_for(listener)->handle, NULL, NULL)
        : socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    int error = handle == OXID_INVALID_SOCKET ? socket_error() : configure_socket(handle);
    if (!error && !accepting) error = start_loopback(handle, port);
    if (error) {
        release_socket(handle);
        unlink_node(heap, node);
        result->tag = 1; result->value.error = error;
        return 0;
    }
    oxid_endpoint *endpoint = endpoint_for(node);
    *endpoint = (oxid_endpoint){ .handle = handle, .listener = !accepting };
#ifdef OXID_TLS_ENDPOINT
    if (accepting && endpoint_for(listener)->tls) {
        endpoint->tls = oxid_tls_session(endpoint_for(listener)->tls, handle);
        if (!endpoint->tls) {
            release_socket(handle);
            unlink_node(heap, node);
            result->tag = 1; result->value.error = EIO;
            return 0;
        }
    }
#endif
    node->initialized = 0;
    result->tag = 0;
    result->value.file = (oxid_file){ node->identity, 0 };
    return 0;
}

static int wait_endpoint(oxid_socket handle, int32_t milliseconds) {
    if (milliseconds < 0) return EINVAL;
#if defined(_WIN32)
    WSAPOLLFD descriptor = { handle, POLLRDNORM, 0 };
    int count = WSAPoll(&descriptor, 1, milliseconds);
#else
    struct pollfd descriptor = { handle, POLLIN, 0 };
    int count = poll(&descriptor, 1, milliseconds);
#endif
    if (count < 0) return socket_error();
    if (!count) return 11;
    return (descriptor.revents & POLLNVAL) ? EBADF : 0;
}

static void socket_delivery(oxid_endpoint *endpoint, int operation, int reading,
    uint8_t *bytes, int32_t length, int32_t milliseconds, oxid_binary_result *result) {
    if (operation == 12) {
#ifdef OXID_TLS_ENDPOINT
        if (milliseconds >= 0 && endpoint->tls && !endpoint->listener &&
            oxid_tls_pending(endpoint->tls) > 0) return;
#endif
        result->value = wait_endpoint(endpoint->handle, milliseconds);
        if (result->value) result->tag = 1;
    } else if (operation == 4 || endpoint->listener) {
        result->tag = reading ? 2 : 1;
        result->value = operation == 4 ? EBADF : EINVAL;
#ifdef OXID_TLS_ENDPOINT
    } else if (endpoint->tls && length) {
        int32_t count = reading ? oxid_tls_read(endpoint->tls, bytes, length)
                                : oxid_tls_write(endpoint->tls, bytes, length);
        if (count < 0) { result->tag = reading ? 2 : 1; result->value = -count; }
        else if (!count && reading) result->tag = 1;
        else result->value = count;
#endif
    } else if (length) {
#if defined(_WIN32)
        int count = reading ? recv(endpoint->handle, (char *)bytes, length, 0)
            : send(endpoint->handle, (const char *)bytes, length, 0);
#else
        int flags = 0;
#if defined(__linux__)
        flags = MSG_NOSIGNAL;
#endif
        ssize_t count = reading ? recv(endpoint->handle, bytes, (size_t)length, 0)
            : send(endpoint->handle, bytes, (size_t)length, flags);
#endif
        if (count < 0) { result->tag = reading ? 2 : 1; result->value = socket_error(); }
        else if (!count && reading) result->tag = 1;
        else result->value = (int32_t)count;
    }
}
