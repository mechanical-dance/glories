// people: gives the glories planner the names in the Mac's contacts, for its @ list.
// Only names, never numbers or addresses, and only to glories itself. `status` prints no names.
import Contacts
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

// Run as our own process for macOS permissions, so the contacts grant belongs to this
// helper alone and not to the terminal or anything else running inside it. As in agenda.
func becomeResponsibleProcess() {
    let marker = "PEOPLE_DISCLAIMED"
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
    switch CNContactStore.authorizationStatus(for: .contacts) {
    case .authorized: return "full"
    case .denied: return "denied"
    case .restricted: return "restricted"
    case .notDetermined: return "not-determined"
    default: return "limited"
    }
}

/// Small letters and digits only, without accents: what you'd type after an @.
func plain(_ s: String) -> String {
    String(s.folding(options: [.diacriticInsensitive, .caseInsensitive, .widthInsensitive], locale: nil).lowercased().filter { $0.isLetter || $0.isNumber })
}
func oneLine(_ s: String) -> String { s.components(separatedBy: .whitespacesAndNewlines).filter { !$0.isEmpty }.joined(separator: " ") }

func list() {
    let root = URL(fileURLWithPath: path(getpid())).deletingLastPathComponent().deletingLastPathComponent().path
    if startedBy() != root + "/target/release/glories" { die("people: only the glories planner can read names.", 3) }
    let store = CNContactStore()
    if CNContactStore.authorizationStatus(for: .contacts) == .notDetermined {
        let answered = DispatchSemaphore(value: 0)
        store.requestAccess(for: .contacts) { _, _ in answered.signal() }
        _ = answered.wait(timeout: .now() + 120)
    }
    if ["denied", "restricted", "not-determined"].contains(statusName()) { die("people: no access to contacts (\(statusName()))", 4) }
    let keys = [CNContactGivenNameKey, CNContactFamilyNameKey, CNContactNicknameKey, CNContactTypeKey] as [CNKeyDescriptor]
    var out = ""
    do {
        try store.enumerateContacts(with: CNContactFetchRequest(keysToFetch: keys)) { c, _ in
            guard c.contactType == .person else { return }
            let (given, family, nick) = (oneLine(c.givenName), oneLine(c.familyName), oneLine(c.nickname))
            let name = [given, family].filter { !$0.isEmpty }.joined(separator: " ")
            if name.isEmpty && nick.isEmpty { return }
            let shown = name.isEmpty ? nick : nick.isEmpty ? name : "\(name) (\(nick))"
            out += "\(plain(given.isEmpty ? (nick.isEmpty ? family : nick) : given))\t\(plain(family))\t\(shown)\n"
        }
    } catch { die("people: \(error.localizedDescription)") }
    print(out, terminator: "")
}

becomeResponsibleProcess()
switch CommandLine.arguments.dropFirst().first {
case "status": print(statusName())
case "list": list()
default: die("usage: people status | list    (list only works for glories)", 2)
}
