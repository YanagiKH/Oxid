/* Included by experimental_files.c when a module uses std::net. Each
 * endpoint owns one nonblocking socket, never a C runtime file descriptor. */
#include "experimental_connect.c"

#if defined(OXID_TLS_RUNTIME) && defined(__linux__)
#include "experimental_tls.c"
#define OXID_TLS_ENDPOINT 1
#endif
/* Client state holds TCP progress, TLS handshake progress or a final result. */
enum { OXID_LISTENING = -2, OXID_ACCEPTED = -1 };
typedef struct {
    oxid_socket handle;
    int state;
#ifdef OXID_TLS_ENDPOINT
    void *tls;
#endif
} oxid_endpoint;

#ifdef OXID_TLS_RUNTIME
static int32_t enable_listener_tls(oxid_endpoint *endpoint, const uint8_t *bytes, int32_t length) {
    if (!endpoint || endpoint->state != OXID_LISTENING) return 22;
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
        if (endpoint->state == OXID_LISTENING) oxid_tls_free_identity(endpoint->tls);
        else oxid_connect_free_session(endpoint->tls, endpoint->state);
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
        if (!listener || listener->capacity != OXID_TCP_NODE || endpoint_for(listener)->state != OXID_LISTENING) {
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
    *endpoint = (oxid_endpoint){ .handle = handle, .state = accepting ? OXID_ACCEPTED : OXID_LISTENING };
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

static int32_t connect_endpoint(oxid_byte_heap *heap, const uint8_t *bytes,
    int32_t length, int operation, oxid_file_open_result *result) {
    if (length >= 4096) { result->tag = 1; result->value.error = ENAMETOOLONG; return 0; }
    oxid_allocation *node = NULL;
    int32_t status = reserve_file_node(heap, OXID_TCP_NODE, result, &node);
    if (status || !node) return status;
    uintptr_t raw;
    int32_t state;
    void *session = NULL;
    int32_t error = oxid_connect_open(bytes, length, operation >= 29 ? operation - 28 : 0, &raw, &state,
                                      operation == 26 ? NULL : &session);
    if (error) {
        unlink_node(heap, node);
        result->tag = 1; result->value.error = error;
        return 0;
    }
    *endpoint_for(node) = (oxid_endpoint){ .handle = (oxid_socket)raw, .state = state };
#ifdef OXID_TLS_ENDPOINT
    endpoint_for(node)->tls = session;
#endif
    node->initialized = 0;
    result->tag = 0;
    result->value.file = (oxid_file){ node->identity, 0 };
    return 0;
}

static int32_t poll_connection(oxid_endpoint *endpoint) {
    if (!endpoint || endpoint->state == OXID_LISTENING || endpoint->state == OXID_ACCEPTED)
        return 22;
    void **tls = NULL;
#ifdef OXID_TLS_ENDPOINT
    tls = &endpoint->tls;
#endif
    return oxid_connect_poll((uintptr_t)endpoint->handle, tls, &endpoint->state);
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
    int pending = endpoint->state == OXID_HANDSHAKING || endpoint->state == OXID_RESOLVING;
    if (operation != 4 && (endpoint->state > 0 || pending)) {
        result->tag = reading ? 2 : 1;
        result->value = pending ? 11 : endpoint->state;
    } else if (operation == 12) {
#ifdef OXID_TLS_ENDPOINT
        if (milliseconds >= 0 && endpoint->tls && endpoint->state != OXID_LISTENING &&
            oxid_tls_pending(endpoint->tls) > 0) return;
#endif
        result->value = wait_endpoint(endpoint->handle, milliseconds);
        if (result->value) result->tag = 1;
    } else if (operation == 4 || endpoint->state == OXID_LISTENING) {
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
