// chaptercast-ane: transcribe 16 kHz mono float samples on the Apple Neural Engine.
//
//   chaptercast-ane transcribe SAMPLES.f32 [--model v2|v3]
//
// SAMPLES.f32 is raw little-endian Float32 at 16 kHz, mono (Chaptercast decodes the audio with
// ffmpeg first). Writes one JSON object per line to stdout:
//   {"event":"stage","text":"…"}            what it's doing
//   {"event":"download","value":0.42}       model download progress (first run only)
//   {"event":"progress","value":0.42}       transcription progress
//   {"event":"result","tokens":[{"t":"▁Hello","s":0.0,"e":0.24},…],"seconds":12.3}
//   {"event":"error","message":"…"}         then exits with status 1

import FluidAudio
import Foundation

func emit(_ object: [String: Any]) {
    guard let data = try? JSONSerialization.data(withJSONObject: object),
        let line = String(data: data, encoding: .utf8)
    else { return }
    FileHandle.standardOutput.write(Data((line + "\n").utf8))
}

func fail(_ message: String) -> Never {
    emit(["event": "error", "message": message])
    exit(1)
}

func readSamples(_ path: String) throws -> [Float] {
    let data = try Data(contentsOf: URL(fileURLWithPath: path), options: .mappedIfSafe)
    let count = data.count / MemoryLayout<Float>.size
    var samples = [Float](repeating: 0, count: count)
    _ = samples.withUnsafeMutableBytes { data.copyBytes(to: $0) }
    return samples
}

@main
struct Helper {
    static func main() async {
        var args = Array(CommandLine.arguments.dropFirst())
        guard args.first == "transcribe", args.count >= 2 else {
            fail("usage: chaptercast-ane transcribe SAMPLES.f32 [--model v2|v3]")
        }
        args.removeFirst()
        let path = args.removeFirst()
        var version: AsrModelVersion = .v2
        if let i = args.firstIndex(of: "--model"), i + 1 < args.count {
            version = args[i + 1] == "v3" ? .v3 : .v2
        }

        do {
            let samples = try readSamples(path)
            emit(["event": "stage", "text": "Loading the Parakeet model (Neural Engine)"])
            let models = try await AsrModels.downloadAndLoad(
                version: version,
                progressHandler: { p in emit(["event": "download", "value": p.fractionCompleted]) }
            )
            let manager = AsrManager(config: .default)
            try await manager.loadModels(models)

            emit(["event": "stage", "text": "Transcribing (Neural Engine)"])
            let progress = await manager.transcriptionProgressStream
            let watcher = Task {
                do {
                    for try await p in progress { emit(["event": "progress", "value": p]) }
                } catch {}
            }
            let started = Date()
            var state = TdtDecoderState.make(decoderLayers: await manager.decoderLayerCount)
            let result = try await manager.transcribe(samples, decoderState: &state)
            watcher.cancel()

            let tokens: [[String: Any]] = (result.tokenTimings ?? []).map {
                ["t": $0.token, "s": $0.startTime, "e": $0.endTime]
            }
            emit([
                "event": "result",
                "tokens": tokens,
                "text": result.text,
                "seconds": Date().timeIntervalSince(started),
            ])
        } catch {
            fail("\(error)")
        }
    }
}
