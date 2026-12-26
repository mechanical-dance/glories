// week: gives the glories planner seven days of the Mac's calendar: date, time and title, nothing else.
// It only reads, and only for glories itself. `status` prints no events.
import EventKit
import Foundation

func die(_ message: String, _ code: Int32 = 1) -> Never {
    FileHandle.standardError.write((message + "\n").data(using: .utf8)!)
    exit(code)
}

func path(_ pid: pid_t) -> String {
    var buffer = [CChar](repeating: 0, count: 4096)
    return proc_pidpath(pid, &buffer, UInt32(buffer.count)) > 0 ? String(cString: buffer) : ""
}

// The program that started us, looking past our own first process (see becomeResponsibleProcess).
func startedBy() -> String {
    var pid = getppid()
    if path(pid) == path(getpid()) {
        var info = proc_bsdinfo()
        let size = Int32(MemoryLayout<proc_bsdinfo>.size)
        guard proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &info, size) == size else { return "" }
        pid = pid_t(info.pbi_ppid)
    }
    return path(pid)
}

// Run as our own process for macOS permissions, so the calendar grant belongs to this
// helper alone and not to the terminal or anything else running inside it.
func becomeResponsibleProcess() {
    let marker = "WEEK_DISCLAIMED"
    if getenv(marker) != nil { return }
    typealias Disclaim = @convention(c) (UnsafeMutablePointer<posix_spawnattr_t?>, Int32) -> Int32
    guard let sym = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "responsibility_spawnattrs_setdisclaim") else { return }
    let disclaim = unsafeBitCast(sym, to: Disclaim.self)
    var attr: posix_spawnattr_t?
    posix_spawnattr_init(&attr)
    defer { posix_spawnattr_destroy(&attr) }
    guard disclaim(&attr, 1) == 0 else { return }
    setenv(marker, "1", 1)
    var argv: [UnsafeMutablePointer<CChar>?] = CommandLine.arguments.map { strdup($0) } + [nil]
    var pid: pid_t = 0
    guard posix_spawn(&pid, path(getpid()), nil, &attr, &argv, environ) == 0 else {
        unsetenv(marker)
        return
    }
    var status: Int32 = 0
    while waitpid(pid, &status, 0) == -1 && errno == EINTR {}
    exit((status & 0x7f) == 0 ? (status >> 8) & 0xff : 1)
}

func statusName() -> String {
    switch EKEventStore.authorizationStatus(for: .event) {
    case .fullAccess: return "full"
    case .writeOnly: return "write-only"
    case .denied: return "denied"
    case .restricted: return "restricted"
    case .notDetermined: return "not-determined"
    @unknown default: return "unknown"
    }
}

func oneLine(_ s: String) -> String { s.components(separatedBy: .whitespacesAndNewlines).filter { !$0.isEmpty }.joined(separator: " ") }

func list(_ from: String) {
    let root = URL(fileURLWithPath: path(getpid())).deletingLastPathComponent().deletingLastPathComponent().path
    if startedBy() != root + "/target/release/glories" { die("week: only the glories planner can read the calendar.", 3) }
    let days = DateFormatter()
    days.locale = Locale(identifier: "en_US_POSIX")
    days.dateFormat = "yyyy-MM-dd"
    let hours = DateFormatter()
    hours.locale = days.locale
    hours.dateFormat = "HH:mm"
    let calendar = Calendar.current
    guard let first = days.date(from: from), let end = calendar.date(byAdding: .day, value: 7, to: first) else { die("week: \(from) isn't a date like 2026-12-25", 2) }
    let store = EKEventStore()
    if EKEventStore.authorizationStatus(for: .event) == .notDetermined {
        let answered = DispatchSemaphore(value: 0)
        store.requestFullAccessToEvents { _, _ in answered.signal() }
        _ = answered.wait(timeout: .now() + 120)
    }
    if statusName() != "full" { die("no access to the calendar (\(statusName()))", 4) }
    let events = store.events(matching: store.predicateForEvents(withStart: first, end: end, calendars: nil))
    var out = ""
    for n in 0..<7 {
        guard let day = calendar.date(byAdding: .day, value: n, to: first), let next = calendar.date(byAdding: .day, value: 1, to: day) else { continue }
        // Something all day long is there on each of its days; the rest is there when it starts.
        let whole = events.filter { $0.isAllDay && $0.startDate < next && $0.endDate > day }
        let timed = events.filter { !$0.isAllDay && $0.startDate >= day && $0.startDate < next }.sorted { $0.startDate < $1.startDate }
        for e in whole + timed where e.status != .canceled {
            out += "\(days.string(from: day))\t\(e.isAllDay ? "" : hours.string(from: e.startDate))\t\(oneLine(e.title ?? "Busy"))\n"
        }
    }
    print(out, terminator: "")
}

becomeResponsibleProcess()
let args = Array(CommandLine.arguments.dropFirst())
switch (args.first, args.count) {
case ("status", 1): print(statusName())
case ("week", 2): list(args[1])
default: die("usage: week status | week week YYYY-MM-DD    (the second only works for glories)", 2)
}
