// The ears and the mouth: the microphone through macOS's voice processing unit, which takes out of it what the same
// unit plays through the speakers (so the voice does not hear itself, and a person can talk over it: checked on a
// MacBook Air's own speakers, 2026-12-12: the played phrase 34 dB down, below the room; a person's speech stays).
// AVAudioEngine's voice processing would not start here (macOS 27: -10875 at the output node), the unit itself does.
//
// It is an app of its own (macOS asks for the microphone for it, not for the terminal) that talks to kleene (the
// daemon below; voice/ear.rs builds and starts it) over a local socket:   mic --port <n> --token <16 bytes as hex>
// The token is sent first. Then messages both ways, each [1 byte kind][4 bytes length, little-endian][bytes]:
//   to the daemon    R  ready: the microphone is allowed and the sound has started
//                    M  the microphone, float32 mono 16 kHz, every 20 ms (the unit's 48 kHz, each three averaged)
//                    D  all that was given to play has been played
//                    E  it cannot hear (text): the microphone is not allowed
//   from the daemon  P  sound to play, float32 mono 48 kHz, after what is waiting
//                    S  silence now: what is waiting is dropped
// The daemon gone (the socket closed), it quits.
import AVFoundation
import AudioToolbox
import Foundation

// (The unit takes one rate for both its sides: 16 kHz in and 44.1 out, it would not start, -10875.)
let RATE = 48000.0
var port: UInt16 = 0, token = ""
do {
  let a = CommandLine.arguments
  for i in 1..<max(1, a.count - 1) { if a[i] == "--port" { port = UInt16(a[i + 1]) ?? 0 }; if a[i] == "--token" { token = a[i + 1] } }
}
guard port > 0 else { FileHandle.standardError.write("usage: mic --port <n> --token <hex>\n".data(using: .utf8)!); exit(64) }

let fd = socket(AF_INET, SOCK_STREAM, 0)
var addr = sockaddr_in()
addr.sin_family = sa_family_t(AF_INET); addr.sin_port = port.bigEndian; addr.sin_addr.s_addr = inet_addr("127.0.0.1")
let joined = withUnsafePointer(to: &addr) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size)) } }
guard joined == 0 else { exit(69) }
var yes: Int32 = 1
setsockopt(fd, IPPROTO_TCP, TCP_NODELAY, &yes, 4)
setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &yes, 4)

let sending = NSLock()
func writeAll(_ p: UnsafeRawPointer, _ n: Int) { var at = 0; while at < n { let k = write(fd, p + at, n - at); if k <= 0 { exit(0) }; at += k } }
func send(_ kind: Character, _ bytes: UnsafeRawBufferPointer) {
  var head = [UInt8](repeating: 0, count: 5)
  head[0] = kind.asciiValue!
  let n = UInt32(bytes.count)
  head[1] = UInt8(n & 255); head[2] = UInt8((n >> 8) & 255); head[3] = UInt8((n >> 16) & 255); head[4] = UInt8(n >> 24)
  sending.lock(); writeAll(head, 5); if n > 0 { writeAll(bytes.baseAddress!, bytes.count) }; sending.unlock()
}
func send(_ kind: Character, text: String = "") { Array(text.utf8).withUnsafeBytes { send(kind, $0) } }
func readAll(_ p: UnsafeMutableRawPointer, _ n: Int) { var at = 0; while at < n { let k = read(fd, p + at, n - at); if k <= 0 { exit(0) }; at += k } }

let hex = Array(token)
var tokenBytes = [UInt8]()
for i in stride(from: 0, to: hex.count - 1, by: 2) { tokenBytes.append(UInt8(String(hex[i...i + 1]), radix: 16) ?? 0) }
tokenBytes.withUnsafeBytes { writeAll($0.baseAddress!, $0.count) }

let asked = DispatchSemaphore(value: 0)
nonisolated(unsafe) var allowed = false
AVCaptureDevice.requestAccess(for: .audio) { g in allowed = g; asked.signal() }
asked.wait()
guard allowed else { send("E", text: "the microphone is not allowed"); exit(77) }

// What waits to be played, and what was heard since it was last sent.
let lock = NSLock()
nonisolated(unsafe) var waiting = [Float](), at = 0, played = false
nonisolated(unsafe) var heard = [Float]()
nonisolated(unsafe) var unit: AudioUnit!

func ok(_ s: OSStatus, _ what: String) { if s != noErr { send("E", text: "sound: \(what) failed (\(s))"); exit(70) } }
var desc = AudioComponentDescription(componentType: kAudioUnitType_Output, componentSubType: kAudioUnitSubType_VoiceProcessingIO,
  componentManufacturer: kAudioUnitManufacturer_Apple, componentFlags: 0, componentFlagsMask: 0)
var made: AudioUnit?
ok(AudioComponentInstanceNew(AudioComponentFindNext(nil, &desc)!, &made), "the unit"); unit = made!
var one: UInt32 = 1
ok(AudioUnitSetProperty(unit, kAudioOutputUnitProperty_EnableIO, kAudioUnitScope_Input, 1, &one, 4), "the microphone")
ok(AudioUnitSetProperty(unit, kAudioOutputUnitProperty_EnableIO, kAudioUnitScope_Output, 0, &one, 4), "the speakers")
// (No automatic gain: it makes a voice across the room as loud as the one at the microphone, and the daemon tells
// its user from the room by loudness.)
var off: UInt32 = 0
AudioUnitSetProperty(unit, kAUVoiceIOProperty_VoiceProcessingEnableAGC, kAudioUnitScope_Global, 0, &off, 4)
func mono(_ rate: Double) -> AudioStreamBasicDescription {
  AudioStreamBasicDescription(mSampleRate: rate, mFormatID: kAudioFormatLinearPCM, mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
    mBytesPerPacket: 4, mFramesPerPacket: 1, mBytesPerFrame: 4, mChannelsPerFrame: 1, mBitsPerChannel: 32, mReserved: 0)
}
let size = UInt32(MemoryLayout<AudioStreamBasicDescription>.size)
var playFormat = mono(RATE), micFormat = mono(RATE)
ok(AudioUnitSetProperty(unit, kAudioUnitProperty_StreamFormat, kAudioUnitScope_Input, 0, &playFormat, size), "the speakers' format")
ok(AudioUnitSetProperty(unit, kAudioUnitProperty_StreamFormat, kAudioUnitScope_Output, 1, &micFormat, size), "the microphone's format")

var render = AURenderCallbackStruct(inputProc: { _, _, _, _, frames, data in
  let out = UnsafeMutableAudioBufferListPointer(data!)[0].mData!.assumingMemoryBound(to: Float.self)
  lock.lock()
  for i in 0..<Int(frames) { if at < waiting.count { out[i] = waiting[at]; at += 1 } else { out[i] = 0 } }
  if at >= waiting.count && !waiting.isEmpty { waiting.removeAll(keepingCapacity: true); at = 0; played = true }
  lock.unlock()
  return noErr
}, inputProcRefCon: nil)
ok(AudioUnitSetProperty(unit, kAudioUnitProperty_SetRenderCallback, kAudioUnitScope_Input, 0, &render, UInt32(MemoryLayout<AURenderCallbackStruct>.size)), "playing")
var capture = AURenderCallbackStruct(inputProc: { _, flags, time, _, frames, _ in
  var list = AudioBufferList(mNumberBuffers: 1, mBuffers: AudioBuffer(mNumberChannels: 1, mDataByteSize: frames * 4, mData: nil))
  let s = AudioUnitRender(unit, flags, time, 1, frames, &list)
  if s == noErr, let p = list.mBuffers.mData {
    lock.lock(); heard.append(contentsOf: UnsafeBufferPointer(start: p.assumingMemoryBound(to: Float.self), count: Int(frames))); lock.unlock()
  }
  return s
}, inputProcRefCon: nil)
ok(AudioUnitSetProperty(unit, kAudioOutputUnitProperty_SetInputCallback, kAudioUnitScope_Global, 1, &capture, UInt32(MemoryLayout<AURenderCallbackStruct>.size)), "hearing")
ok(AudioUnitInitialize(unit), "starting")
ok(AudioOutputUnitStart(unit), "starting")
send("R")

// What the daemon says.
Thread.detachNewThread {
  var head = [UInt8](repeating: 0, count: 5)
  while true {
    readAll(&head, 5)
    let n = Int(head[1]) | Int(head[2]) << 8 | Int(head[3]) << 16 | Int(head[4]) << 24
    var body = [UInt8](repeating: 0, count: n)
    if n > 0 { readAll(&body, n) }
    switch Character(UnicodeScalar(head[0])) {
    case "P":
      body.withUnsafeBytes { b in let f = b.bindMemory(to: Float.self); lock.lock(); waiting.append(contentsOf: f); played = false; lock.unlock() }
    case "S":
      lock.lock(); waiting.removeAll(keepingCapacity: true); at = 0; played = false; lock.unlock()
    default: break
    }
  }
}
// What it hears, every 20 ms.
while true {
  Thread.sleep(forTimeInterval: 0.02)
  lock.lock()
  let whole = heard.count / 3
  var part = [Float](repeating: 0, count: whole)
  for i in 0..<whole { part[i] = (heard[3 * i] + heard[3 * i + 1] + heard[3 * i + 2]) / 3 }
  heard.removeFirst(whole * 3)
  let done = played; played = false
  lock.unlock()
  if !part.isEmpty { part.withUnsafeBytes { send("M", $0) } }
  if done { send("D") }
}
