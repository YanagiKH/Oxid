/* One owner reaps each direct child. Shared by the interpreter and native
 * executables so both agree on argument boundaries and exit status. */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include <stdint.h>
#include <stddef.h>
#include <string.h>

typedef struct { int32_t pid, code; } oxid_child;

#if defined(__linux__) && defined(__GLIBC_PREREQ)
#if __GLIBC_PREREQ(2, 34)
#define OXID_HAVE_SPAWN_CLOSEFROM 1
#endif
#endif

#ifdef OXID_HAVE_SPAWN_CLOSEFROM
#include <errno.h>
#include <signal.h>
#include <spawn.h>
#include <sys/wait.h>
#include <unistd.h>

int32_t oxid_child_spawn(const uint8_t *bytes, int32_t length, oxid_child *child) {
    if (!child || !bytes || length <= 0 || bytes[0] != '/') return EINVAL;
    if (length >= 4096) return ENAMETOOLONG;
    char storage[4096];
    char *args[66];
    memcpy(storage, bytes, (size_t)length);
    storage[length] = 0;
    size_t count = 1;
    args[0] = storage;
    for (int32_t i = 0; i < length; ++i) {
        if (storage[i] == 0) {
            if (count == 65) return E2BIG;
            args[count++] = storage + i + 1;
        }
    }
    args[count] = NULL;

    /* Auto-reaping or another reaper could release the PID while we own it. */
    struct sigaction disposition;
    if (sigaction(SIGCHLD, NULL, &disposition)) return errno;
    if (disposition.sa_handler != SIG_DFL || (disposition.sa_flags & SA_NOCLDWAIT))
        return ECHILD;
    posix_spawn_file_actions_t actions;
    int error = posix_spawn_file_actions_init(&actions);
    if (error) return error;
    error = posix_spawn_file_actions_addclosefrom_np(&actions, 3);
    posix_spawnattr_t attrs;
    if (!error) {
        error = posix_spawnattr_init(&attrs);
        if (!error) {
            sigset_t mask, defaults;
            sigemptyset(&mask);
            sigemptyset(&defaults);
            sigaddset(&defaults, SIGINT);
            sigaddset(&defaults, SIGTERM);
            sigaddset(&defaults, SIGPIPE);
            error = posix_spawnattr_setsigmask(&attrs, &mask);
            if (!error) error = posix_spawnattr_setsigdefault(&attrs, &defaults);
            if (!error) error = posix_spawnattr_setflags(&attrs,
                POSIX_SPAWN_SETSIGMASK | POSIX_SPAWN_SETSIGDEF);
            pid_t pid;
            if (!error) error = posix_spawn(&pid, args[0], &actions, &attrs, args, environ);
            if (!error) *child = (oxid_child){ pid, 0 };
            posix_spawnattr_destroy(&attrs);
        }
    }
    posix_spawn_file_actions_destroy(&actions);
    return error;
}

static int child_wait(oxid_child *child, int flags) {
    if (child->pid <= 0) return child->pid ? ECHILD : 0;
    int status;
    pid_t result;
    do result = waitpid(child->pid, &status, flags); while (result < 0 && errno == EINTR);
    if (result < 0) {
        int error = errno;
        if (error == ECHILD) child->pid = -1;
        return error;
    }
    if (!result) return EAGAIN;
    if (WIFEXITED(status)) child->code = WEXITSTATUS(status);
    else if (WIFSIGNALED(status)) child->code = 128 + WTERMSIG(status);
    else return EAGAIN;
    child->pid = 0;
    return 0;
}

int32_t oxid_child_poll(oxid_child *child, int32_t terminate, int32_t *code) {
    if (!child || !code) return EINVAL;
    int error = child_wait(child, WNOHANG);
    if (terminate && error == EAGAIN)
        return kill(child->pid, SIGTERM) == 0 ? 0 : errno;
    if (!error && !terminate) *code = child->code;
    return error;
}

int32_t oxid_child_close(oxid_child *child) {
    if (!child) return EINVAL;
    int error = child_wait(child, WNOHANG);
    if (error != EAGAIN) return error;
    if (kill(child->pid, SIGKILL) && errno != ESRCH) return errno;
    do error = child_wait(child, 0); while (error == EAGAIN);
    return error;
}
#else
int32_t oxid_child_spawn(const uint8_t *bytes, int32_t length, oxid_child *child) {
    (void)bytes; (void)length; (void)child; return 38;
}
int32_t oxid_child_poll(oxid_child *child, int32_t terminate, int32_t *code) {
    (void)child; (void)terminate; (void)code; return 38;
}
int32_t oxid_child_close(oxid_child *child) { (void)child; return 38; }
#endif
