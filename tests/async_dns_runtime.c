/* A resolver held behind a barrier permits deterministic pending, cancellation
 * and saturation tests without a name server or a wall-clock timing budget. */
#define _POSIX_C_SOURCE 200809L
#include <assert.h>
#include <netdb.h>
#include <netinet/in.h>
#include <pthread.h>
#include <stdatomic.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

static _Atomic int blocked = 1, entered, connects, sessions;
static pthread_t caller;

static int lookup(const char *host, const char *service, const struct addrinfo *hints,
                  struct addrinfo **out) {
    if (hints->ai_flags == AI_NUMERICHOST) return getaddrinfo(host, service, hints, out);
    assert(!pthread_equal(caller, pthread_self()));
    atomic_fetch_add(&entered, 1);
    while (atomic_load(&blocked)) nanosleep(&(struct timespec){ .tv_nsec = 1000000 }, NULL);
    if (!strcmp(host, "missing.invalid")) return EAI_NONAME;
    if (!strcmp(host, "temporary.invalid")) return EAI_AGAIN;
    assert(!strcmp(host, "localhost"));
    return getaddrinfo("127.0.0.1", NULL, hints, out);
}

static int connect_for_test(int fd, const struct sockaddr *address, socklen_t size) {
    assert(pthread_equal(caller, pthread_self()));
    assert(fd >= 0 && size == sizeof(struct sockaddr_in));
    struct sockaddr_in peer;
    memcpy(&peer, address, size);
    assert(ntohs(peer.sin_port) == 443 && ntohl(peer.sin_addr.s_addr) == INADDR_LOOPBACK);
    atomic_fetch_add(&connects, 1);
    return 0;
}

#define getaddrinfo lookup
#define connect connect_for_test
#include "../native/experimental_connect.c"
#undef connect
#undef getaddrinfo

int32_t oxid_tls_client(int fd, const uint8_t *ip, const char *host, void **out) {
    assert(fd >= 0 && ip == NULL && host != NULL);
    *out = malloc(1);
    assert(*out);
    atomic_fetch_add(&sessions, 1);
    return 0;
}

int32_t oxid_tls_handshake(void *session) {
    assert(session);
    return 0;
}

void oxid_tls_free_session(void *session) {
    assert(session);
    free(session);
    atomic_fetch_sub(&sessions, 1);
}

typedef struct { uintptr_t fd; void *slot; int32_t state; } Client;

static int start(Client *client, const char *address) {
    return oxid_connect_open((const uint8_t *)address, (int32_t)strlen(address),
                             2, &client->fd, &client->state, &client->slot);
}

static void finish(Client *client) {
    oxid_connect_free_session(client->slot, client->state);
    oxid_connect_close(client->fd);
}

static void wait_until(_Atomic unsigned *value, unsigned expected) {
    while (atomic_load(value) != expected) nanosleep(&(struct timespec){ .tv_nsec = 1000000 }, NULL);
}

static void complete(const char *address, int expected) {
    Client client;
    assert(start(&client, address) == 0);
    int result;
    do {
        result = oxid_connect_poll(client.fd, &client.slot, &client.state);
        if (result == 11) nanosleep(&(struct timespec){ .tv_nsec = 1000000 }, NULL);
    } while (result == 11);
    assert(result == expected);
    assert(oxid_connect_poll(client.fd, &client.slot, &client.state) == expected);
    finish(&client);
}

int main(void) {
    alarm(15);
    caller = pthread_self();
    Client pending[OXID_MAX_LOOKUPS], other;
    for (int i = 0; i < OXID_MAX_LOOKUPS; ++i) {
        char address[] = "LocalHost:443";
        assert(start(&pending[i], address) == 0);
        memset(address, 'X', sizeof(address));
        assert(oxid_connect_poll(pending[i].fd, &pending[i].slot, &pending[i].state) == 11);
    }
    while (atomic_load(&entered) < OXID_MAX_LOOKUPS)
        nanosleep(&(struct timespec){ .tv_nsec = 1000000 }, NULL);
    assert(start(&other, "localhost:443") == 11);
    for (int i = 0; i < OXID_MAX_LOOKUPS; ++i) finish(&pending[i]);
    assert(!atomic_load(&sessions));
    assert(start(&other, "localhost:443") == 11);
    atomic_store(&blocked, 0);
    wait_until(&live_lookups, 0);
    assert(!atomic_load(&connects));
    complete("missing.invalid:443", ENOENT);
    complete("temporary.invalid:443", EHOSTUNREACH);
    complete("localhost:443", 0);
    wait_until(&live_lookups, 0);
    assert(atomic_load(&connects) == 1 && !atomic_load(&sessions));
    return 0;
}
