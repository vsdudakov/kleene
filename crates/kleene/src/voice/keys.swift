// kleene's keys for the voice, global: whichever program is in front, the first key given (`ctrl+alt+space`) prints
// "K" (begin a request, or send it) and the second prints "C" (drop it). Carbon's hot keys need no permission. It ends
// when its input closes: when the kleene that started it ends. A key it cannot hold prints "E <why>".
import AppKit
import Carbon

setvbuf(stdout, nil, _IOLBF, 0)

let named: [String: Int] = [
    "space": kVK_Space, "escape": kVK_Escape, "enter": kVK_Return, "tab": kVK_Tab,
    "a": kVK_ANSI_A, "b": kVK_ANSI_B, "c": kVK_ANSI_C, "d": kVK_ANSI_D, "e": kVK_ANSI_E, "f": kVK_ANSI_F,
    "g": kVK_ANSI_G, "h": kVK_ANSI_H, "i": kVK_ANSI_I, "j": kVK_ANSI_J, "k": kVK_ANSI_K, "l": kVK_ANSI_L,
    "m": kVK_ANSI_M, "n": kVK_ANSI_N, "o": kVK_ANSI_O, "p": kVK_ANSI_P, "q": kVK_ANSI_Q, "r": kVK_ANSI_R,
    "s": kVK_ANSI_S, "t": kVK_ANSI_T, "u": kVK_ANSI_U, "v": kVK_ANSI_V, "w": kVK_ANSI_W, "x": kVK_ANSI_X,
    "y": kVK_ANSI_Y, "z": kVK_ANSI_Z,
    "0": kVK_ANSI_0, "1": kVK_ANSI_1, "2": kVK_ANSI_2, "3": kVK_ANSI_3, "4": kVK_ANSI_4,
    "5": kVK_ANSI_5, "6": kVK_ANSI_6, "7": kVK_ANSI_7, "8": kVK_ANSI_8, "9": kVK_ANSI_9,
    "f1": kVK_F1, "f2": kVK_F2, "f3": kVK_F3, "f4": kVK_F4, "f5": kVK_F5, "f6": kVK_F6,
    "f7": kVK_F7, "f8": kVK_F8, "f9": kVK_F9, "f10": kVK_F10, "f11": kVK_F11, "f12": kVK_F12,
]
let held: [String: Int] = ["ctrl": controlKey, "alt": optionKey, "shift": shiftKey, "meta": cmdKey]

/// `ctrl+alt+space`: its key's code and what is held with it, as Carbon has them.
func key(_ given: String) -> (code: Int, modifiers: UInt32)? {
    var (code, modifiers): (Int?, UInt32) = (nil, 0)
    for name in given.split(separator: "+").map(String.init) {
        if let modifier = held[name] {
            modifiers |= UInt32(modifier)
        } else {
            code = named[name]
        }
    }
    return code.map { ($0, modifiers) }
}

let keys: [(given: String, said: String)] = zip(CommandLine.arguments.dropFirst(), ["K", "C"]).map { ($0, $1) }

var handler: EventHandlerRef?
var spec = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
InstallEventHandler(GetApplicationEventTarget(), { _, event, _ in
    var id = EventHotKeyID()
    GetEventParameter(event, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID), nil,
                      MemoryLayout<EventHotKeyID>.size, nil, &id)
    if Int(id.id) < keys.count {
        print(keys[Int(id.id)].said)
    }
    return noErr
}, 1, &spec, nil, &handler)

var holding: [EventHotKeyRef?] = []
for (i, given) in keys.enumerated() {
    guard let (code, modifiers) = key(given.given) else {
        print("E no key \(given.given)")
        continue
    }
    var ref: EventHotKeyRef?
    let id = EventHotKeyID(signature: OSType(0x6B6C6E65), id: UInt32(i))
    let status = RegisterEventHotKey(UInt32(code), modifiers, id, GetApplicationEventTarget(), 0, &ref)
    if status != noErr {
        print("E \(given.given) is held by another program (\(status))")
    }
    holding.append(ref)
}
print("R")

Thread.detachNewThread {
    while readLine() != nil {}
    exit(0)
}
// (An app of no window and no Dock icon: its event loop is what delivers the keys.)
NSApplication.shared.setActivationPolicy(.prohibited)
NSApplication.shared.run()
