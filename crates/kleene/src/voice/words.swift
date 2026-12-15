// What macOS itself hears in a piece of speech (macOS 26 and later): its dictation, on this computer alone.
// voice/hear.rs builds it once and keeps one at work:   words <locale> [a word to expect]...
// On its input, for each piece: how many samples (4 bytes, little-endian), then they, float32 mono 16 kHz.
// On its output a line each: `R` once it can hear, then for each piece `T <its words>` or `E <why not>`.
import AVFoundation
import Foundation
import Speech

setvbuf(stdout, nil, _IOLBF, 0)
func line(_ kind: String, _ text: String = "") {
  print(kind + " " + text.split(whereSeparator: { $0.isNewline || $0 == " " }).joined(separator: " "))
}
func read(_ n: Int) -> Data? {
  var all = Data()
  while all.count < n {
    guard let part = try? FileHandle.standardInput.read(upToCount: n - all.count), !part.isEmpty else { return nil }
    all.append(part)
  }
  return all
}
guard #available(macOS 26, *) else { line("E", "macOS hears speech itself from macOS 26 on"); exit(69) }
let locale = Locale(identifier: CommandLine.arguments.dropFirst().first ?? "en-US")
let expected = Array(CommandLine.arguments.dropFirst(2))

@available(macOS 26, *)
func ears() -> DictationTranscriber { DictationTranscriber(locale: locale, preset: .longDictation) }

@available(macOS 26, *)
func words(_ samples: Data) async throws -> String {
  let ears = ears()
  let analyzer = SpeechAnalyzer(modules: [ears])
  let context = AnalysisContext()
  context.contextualStrings[.general] = expected
  try await analyzer.setContext(context)
  let given = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 16000, channels: 1, interleaved: false)!
  let count = AVAudioFrameCount(samples.count / 4)
  let sound = AVAudioPCMBuffer(pcmFormat: given, frameCapacity: count)!
  sound.frameLength = count
  samples.withUnsafeBytes { _ = memcpy(sound.floatChannelData![0], $0.baseAddress!, samples.count) }
  var heard = sound
  if let wanted = await SpeechAnalyzer.bestAvailableAudioFormat(compatibleWith: [ears]), wanted != given,
    let converter = AVAudioConverter(from: given, to: wanted) {
    let room = AVAudioFrameCount(Double(count) * wanted.sampleRate / 16000) + 1024
    heard = AVAudioPCMBuffer(pcmFormat: wanted, frameCapacity: room)!
    nonisolated(unsafe) var taken = false
    var failed: NSError?
    converter.convert(to: heard, error: &failed) { _, status in
      status.pointee = taken ? .endOfStream : .haveData
      defer { taken = true }
      return taken ? nil : sound
    }
    if let failed { throw failed }
  }
  let (pieces, piece) = AsyncStream.makeStream(of: AnalyzerInput.self)
  piece.yield(AnalyzerInput(buffer: heard))
  piece.finish()
  async let text = { var all = ""; for try await part in ears.results { all += String(part.text.characters) }; return all }()
  if let last = try await analyzer.analyzeSequence(pieces) {
    try await analyzer.finalizeAndFinish(through: last)
  } else {
    await analyzer.cancelAndFinishNow()
  }
  return try await text
}

do {
  // (The language's own files are the system's: it fetches them once, where they are not there yet.)
  if let fetch = try await AssetInventory.assetInstallationRequest(supporting: [ears()]) { try await fetch.downloadAndInstall() }
} catch { line("E", error.localizedDescription); exit(69) }
line("R")
while let head = read(4) {
  let n = head.enumerated().reduce(0) { $0 | Int($1.element) << (8 * $1.offset) }
  guard let samples = n == 0 ? Data() : read(n * 4) else { break }
  do { line("T", samples.isEmpty ? "" : try await words(samples)) } catch { line("E", error.localizedDescription) }
}
