import Darwin
import Foundation
import SyncdenKit

/// A child spawned in its own session with no inherited descriptors, stdio on
/// `/dev/null` and default signal handling, so it outlives the GUI and its
/// terminal's signals never reach it. `Process` cannot detach. The child is still ours to reap.
final class DetachedProcess {
    /// How the child ended: its exit status, or the signal that killed it.
    struct Termination {
        let status: Int32
        let signalled: Bool
    }

    let pid: pid_t
    private var ended: Termination?

    /// Spawns `executable` with `arguments` (argv[0] is the executable path).
    /// Throws the `strerror` text when the launch fails.
    static func spawn(executable: URL, arguments: [String]) throws -> DetachedProcess {
        var attributes: posix_spawnattr_t?
        posix_spawnattr_init(&attributes)
        defer { posix_spawnattr_destroy(&attributes) }
        var noSignals = sigset_t()
        sigemptyset(&noSignals)
        posix_spawnattr_setsigmask(&attributes, &noSignals)
        var allSignals = sigset_t()
        sigfillset(&allSignals)
        posix_spawnattr_setsigdefault(&attributes, &allSignals)
        let flags = POSIX_SPAWN_SETSID | POSIX_SPAWN_CLOEXEC_DEFAULT | POSIX_SPAWN_SETSIGDEF | POSIX_SPAWN_SETSIGMASK
        posix_spawnattr_setflags(&attributes, Int16(flags))

        var actions: posix_spawn_file_actions_t?
        posix_spawn_file_actions_init(&actions)
        defer { posix_spawn_file_actions_destroy(&actions) }
        posix_spawn_file_actions_addopen(&actions, STDIN_FILENO, "/dev/null", O_RDONLY, 0)
        posix_spawn_file_actions_addopen(&actions, STDOUT_FILENO, "/dev/null", O_WRONLY, 0)
        posix_spawn_file_actions_addopen(&actions, STDERR_FILENO, "/dev/null", O_WRONLY, 0)

        let argv: [UnsafeMutablePointer<CChar>?] = ([executable.path] + arguments).map { strdup($0) } + [nil]
        defer { for arg in argv { free(arg) } }

        var pid: pid_t = 0
        let rc = posix_spawn(&pid, executable.path, &actions, &attributes, argv, environ)
        guard rc == 0 else { throw SpawnError(reason: String(cString: strerror(rc))) }
        return DetachedProcess(pid: pid)
    }

    struct SpawnError: Error, CustomStringConvertible {
        let reason: String
        var description: String { reason }
    }

    private init(pid: pid_t) {
        self.pid = pid
    }

    /// The child's end, once it has ended (polled without blocking).
    var termination: Termination? {
        if ended == nil {
            var status: Int32 = 0
            if waitpid(pid, &status, WNOHANG) == pid { ended = Self.decode(status) }
        }
        return ended
    }

    /// Kills and reaps the child.
    func kill() {
        guard ended == nil else { return }
        Darwin.kill(pid, SIGKILL)
        var status: Int32 = 0
        if waitpid(pid, &status, 0) == pid { ended = Self.decode(status) }
    }

    /// The `wait` status layout Swift does not import as macros: the low seven
    /// bits carry the signal (zero for a normal exit), the next byte the exit
    /// status.
    private static func decode(_ status: Int32) -> Termination {
        let signal = status & 0x7f
        return signal == 0
            ? Termination(status: (status >> 8) & 0xff, signalled: false)
            : Termination(status: signal, signalled: true)
    }
}
