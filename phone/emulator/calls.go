//go:build android && amd64

package main

/*
#cgo LDFLAGS: -llog
#include <android/log.h>
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <sys/syscall.h>
#include <ucontext.h>
#include <unistd.h>

static long instead(int call, long one, long two, long three) {
    switch (call) {
    case SYS_open: return syscall(SYS_openat, AT_FDCWD, one, two, three);
    case SYS_stat: return syscall(SYS_newfstatat, AT_FDCWD, one, two, 0);
    case SYS_lstat: return syscall(SYS_newfstatat, AT_FDCWD, one, two, AT_SYMLINK_NOFOLLOW);
    case SYS_access: return syscall(SYS_faccessat, AT_FDCWD, one, two, 0);
    case SYS_readlink: return syscall(SYS_readlinkat, AT_FDCWD, one, two, three);
    case SYS_mkdir: return syscall(SYS_mkdirat, AT_FDCWD, one, two);
    case SYS_rmdir: return syscall(SYS_unlinkat, AT_FDCWD, one, AT_REMOVEDIR);
    case SYS_unlink: return syscall(SYS_unlinkat, AT_FDCWD, one, 0);
    case SYS_rename: return syscall(SYS_renameat, AT_FDCWD, one, AT_FDCWD, two);
    case SYS_chmod: return syscall(SYS_fchmodat, AT_FDCWD, one, two);
    }
    __android_log_print(ANDROID_LOG_ERROR, "Yoru", "the server used call %d, which this emulator forbids", call);
    errno = ENOSYS;
    return -1;
}

static void forbidden(int number, siginfo_t *about, void *place) {
    (void)number;
    greg_t *registers = ((ucontext_t *)place)->uc_mcontext.gregs;
    int before = errno;
    long result = instead(about->si_syscall, registers[REG_RDI], registers[REG_RSI], registers[REG_RDX]);
    registers[REG_RAX] = result < 0 ? -errno : result;
    errno = before;
}

static int allow_old_calls(void) {
    struct sigaction action = {.sa_sigaction = forbidden, .sa_flags = SA_SIGINFO | SA_ONSTACK | SA_RESTART};
    sigfillset(&action.sa_mask);
    return sigaction(SIGSYS, &action, 0);
}
*/
import "C"

func init() {
	if C.allow_old_calls() != 0 {
		panic("this emulator does not let the server handle its calls")
	}
}
