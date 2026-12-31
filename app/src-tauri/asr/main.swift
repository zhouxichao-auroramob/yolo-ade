// yade-asr：ADE 输入框的语音输入。录麦克风，用本机的语音识别转成字（能离线就离线），一行一个 JSON 写到标准输出：
//   {"ready":true} 开始录了  {"level":0.4} 现在的音量  {"partial":"…"} 说到现在的  {"final":"…"} 最后的结果  {"error":"…"} 出错了
//   partial / final / also 都带着 runs：[["字", 从第几秒, 到第几秒], …]，还有 {"pcm":"…"} 同一条时间线上的声音（16k 单声道 16 位，base64）：
//   主程序认出哪几秒不是你在说，把那几秒的字去掉
//   {"also":"…"} 另一个引擎听到的全文：它收得到提示词，人名、产品名、术语更准，别的字不如主的。给改错字的模型对照用
//   一直听的还有：{"saying":true} 在念  {"paused":"call"|"lock"|""} 别的 App 在用麦克风 / 锁屏了 / 接着听
// 标准输入读到 "stop" 或者关掉：停止录音，等最后结果出来再退出；读到 "cancel"：直接退出
// 一直听的还认："say 一句话" 用系统嗓音念；"pcmbegin" 有别处生成的声音要来，"pcm …" 送来一段（24k 单声道 16 位，base64），"pcmend" 没有了；"hush" 别念了
import AVFoundation
import CoreAudio
import Foundation
import Speech

setvbuf(stdout, nil, _IOLBF, 0)
func emit(_ k: String, _ v: Any) {
    if let d = try? JSONSerialization.data(withJSONObject: [k: v]), let s = String(data: d, encoding: .utf8) { print(s) }
}
func fail(_ msg: String) -> Never { emit("error", msg); exit(1) }

/// 识别器停顿一下就重新开始一段（结果从头来、前面的字没了）：前面几段攒着，接在一起
struct Stitcher {
    var said = "", cur = ""
    var all: String { said + cur }
    // 新结果是不是另起了一段：比上一次短一截、开头也对不上（同一段里改字是开头相同、长度差不多）
    static func restarted(_ old: String, _ new: String) -> Bool {
        guard old.count >= 3, !new.isEmpty, new.count < old.count - 1 else { return false }
        return !old.hasPrefix(String(new.prefix(min(2, new.count))))
    }
    mutating func add(_ t: String) {
        // 收尾时偶尔给一个空结果：不能把已经听到的抹掉
        if t.isEmpty { return }
        if Stitcher.restarted(cur, t) {
            said += cur
            if let c = said.last, !"。？！，,.!?".contains(c) { said += "，" }
        }
        cur = t
    }
}

/// 在不在说话（听的是只剩人声的那份，见 Isolate）。真录音里说话在 -30 以上，宠物跑轮子最响 -62。底噪跟着环境走（安静马上降、变吵慢慢升），比底噪高出一截才算人声。写死一条线的话，屋里吵就永远「在说」，声音小就永远「没说」
struct VoiceGate {
    var floor: Float = -50, on = false
    var loud: Double = 0, quiet: Double = 0
    /// 返回 true / false 表示刚变成在说 / 停了，nil 是没变
    mutating func feed(db: Float, dt: Double) -> Bool? {
        let above = db - floor
        if above < 0 { floor += above * Float(min(1, dt / 0.08)) } else { floor += Float(dt) * (on ? 1.5 : 4) }
        floor = max(-75, min(-22, floor))
        if above > (on ? 6 : 10) && db > -52 { loud += dt; quiet = 0 } else { quiet += dt; if quiet > 0.05 { loud = 0 } }
        if !on && loud >= 0.14 { on = true; return true }
        if on && quiet >= 0.3 { on = false; return false }
        return nil
    }
}
func decibels(_ buf: AVAudioPCMBuffer) -> Float {
    guard let ch = buf.floatChannelData?[0], buf.frameLength > 0 else { return -120 }
    var sum: Float = 0
    for i in 0..<Int(buf.frameLength) { sum += ch[i] * ch[i] }
    return 20 * log10(max(sqrt(sum / Float(buf.frameLength)), 1e-6))
}

var args = Array(CommandLine.arguments.dropFirst())
// --long：一直听着（语音模式用）。标准输入来一行 next 就另起一段从头认，麦克风不停，不丢字
var long = false
if args.first == "--long" { long = true; args = Array(args.dropFirst()) }
// --replay <音频>：按真实速度把一段录音当麦克风放进来，测整条流程用
var replayFile: String? = nil
// --keep <文件.m4a>：边认边把声音存一份，认错字时能回头听
var keepPath: String? = nil
if args.first == "--keep", args.count > 1 { keepPath = args[1]; args = Array(args.dropFirst(2)) }
var keepFile: AVAudioFile? = nil
let keepQ = DispatchQueue(label: "keep")
func keep(_ b: AVAudioPCMBuffer) {
    guard let p = keepPath, let c = AVAudioPCMBuffer(pcmFormat: b.format, frameCapacity: b.frameLength), let from = b.floatChannelData, let to = c.floatChannelData else { return }
    c.frameLength = b.frameLength
    for i in 0..<Int(b.format.channelCount) { to[i].update(from: from[i], count: Int(b.frameLength)) }
    keepQ.async {
        if keepFile == nil {
            keepFile = try? AVAudioFile(forWriting: URL(fileURLWithPath: p), settings: [AVFormatIDKey: kAudioFormatMPEG4AAC, AVSampleRateKey: c.format.sampleRate, AVNumberOfChannelsKey: c.format.channelCount], commonFormat: c.format.commonFormat, interleaved: c.format.isInterleaved)
            if keepFile == nil { keepPath = nil; return }
        }
        try? keepFile?.write(from: c)
    }
}
/// 存好再退：文件不关上，最后那段放不出来
func quit() -> Never { keepQ.sync { keepFile = nil }; exit(0) }
if args.first == "--replay", args.count > 1 { replayFile = args[1]; args = Array(args.dropFirst(2)) }
// --file <音频>：不录麦克风，把一段录好的音频（手机传来的）转成字，只出一行 final 或 error
var audioFile: String? = nil
if args.first == "--file", args.count > 1 { audioFile = args[1]; args = Array(args.dropFirst(2)) }
let locale = args.first ?? "zh-CN"
// 后面的参数是这个任务里常出现的词（文件名、函数名、产品名），交给识别器当提示，专有名词认得更准
let hints = Array(args.dropFirst().prefix(100))
let sem = DispatchSemaphore(value: 0)
var speechOK = false
let mayAsk = SFSpeechRecognizer.authorizationStatus() == .notDetermined
SFSpeechRecognizer.requestAuthorization { st in speechOK = st == .authorized; sem.signal() }
// 手机传来的：电脑前多半没人，授权框没人点，不能一直等着
if audioFile != nil && mayAsk {
    if sem.wait(timeout: .now() + 2) == .timedOut { fail("这台电脑还没允许 YOLO ADE 用语音识别：到电脑上点一下允许（系统设置 → 隐私与安全性 → 语音识别）") }
} else { sem.wait() }
if !speechOK { fail("没有语音识别权限：系统设置 → 隐私与安全性 → 语音识别 里打开 YOLO ADE") }

// ---------- 新的识别引擎（macOS 26 起，系统里装好了这门语言才用）：比老的准，也快几倍 ----------
/// 主的用 SpeechTranscriber（整句准，但不收提示词）；对照的用 DictationTranscriber（收提示词）
@available(macOS 26, *)
func newLocale(also: Bool = false) -> Locale? {
    var found: Locale?
    let s = DispatchSemaphore(value: 0), want = Locale(identifier: locale)
    Task.detached {
        let l = also ? await DictationTranscriber.supportedLocale(equivalentTo: want) : await SpeechTranscriber.supportedLocale(equivalentTo: want)
        let have = also ? await DictationTranscriber.installedLocales : await SpeechTranscriber.installedLocales
        let ready = l.map { l in have.contains { $0.identifier == l.identifier } } ?? false
        if ready { found = l }
        s.signal()
        // 系统支持但还没装这门语言：后台装上，下次就用新的
        if !ready, let l { try? await AssetInventory.assetInstallationRequest(supporting: [recognizer(l, also: also, live: false).module])?.downloadAndInstall() }
    }
    return s.wait(timeout: .now() + 3) == .success ? found : nil
}
/// 一条条结果：字、定下来没有、从第几秒开始
@available(macOS 26, *)
typealias Listen = (@escaping ([Run], Bool, Double) -> Void) async throws -> Void
/// 主的（also 是 false）或对照的识别器，和读它结果的办法。
/// live：边说边出字，听错的多一些；不开的准，要等停顿或说了一长段才出（真录音比过）
@available(macOS 26, *)
func recognizer(_ l: Locale, also: Bool, live: Bool) -> (module: any SpeechModule, listen: Listen) {
    if also {
        let t = DictationTranscriber(locale: l, contentHints: [], transcriptionOptions: [.punctuation], reportingOptions: live ? [.volatileResults, .frequentFinalization] : [], attributeOptions: [.audioTimeRange])
        return (t, { got in for try await r in t.results { got(timed(r.text, r.range.start.seconds), r.isFinal, r.range.start.seconds) } })
    }
    let t = SpeechTranscriber(locale: l, transcriptionOptions: [], reportingOptions: live ? [.volatileResults, .fastResults] : [], attributeOptions: [.audioTimeRange])
    return (t, { got in for try await r in t.results { got(timed(r.text, r.range.start.seconds), r.isFinal, r.range.start.seconds) } })
}
/// 提示词交给识别器（只有 DictationTranscriber 理它）
@available(macOS 26, *)
func giveHints(_ a: SpeechAnalyzer) async throws {
    let c = AnalysisContext(); c.contextualStrings[.general] = hints
    try await a.setContext(c)
}
/// 一条结果拆成带时间的小段；没带时间的跟着前一段
@available(macOS 26, *)
func timed(_ t: AttributedString, _ from: Double) -> [Run] {
    var at = from
    return t.runs.map { r in
        let range = r.audioTimeRange, a = range?.start.seconds ?? at, b = range?.end.seconds ?? a
        at = b
        return Run(text: String(t[r.range].characters), from: a, to: b)
    }
}
struct Run { let text: String, from: Double, to: Double }
func emit(_ k: String, _ runs: [Run]) {
    let line: [String: Any] = [k: tidy(runs.map(\.text).joined()), "runs": runs.map { [$0.text, $0.from, $0.to] as [Any] }]
    if let d = try? JSONSerialization.data(withJSONObject: line), let s = String(data: d, encoding: .utf8) { print(s) }
}
/// 它在标点前后多留了空格，两份接起来时标点会重：去掉
func tidy(_ t: String) -> String {
    t.replacingOccurrences(of: " *([，。？！、；：])[，。？！、；： ]*", with: "$1", options: .regularExpression)
}
@available(macOS 26, *)
final class NewEngine {
    let analyzer: SpeechAnalyzer
    private let listen: Listen
    /// 同时听的另一个：慢、准。你一停顿它就把这一段写出来，换掉这边先出的字。
    /// 要各开各的 SpeechAnalyzer：放进同一个里会互相带着，要么都快、要么都慢
    var better: NewEngine?
    /// 结果全收完了没有
    private let ended = DispatchGroup()
    private let hinted: Bool
    private let input: AsyncStream<AnalyzerInput>, more: AsyncStream<AnalyzerInput>.Continuation
    private let format: AVAudioFormat
    private var conv: AVAudioConverter?, from: AVAudioFormat?
    private var frames: Int64 = 0
    /// 转好格式的声音，跟结果里的时间是同一条线
    var heardPcm: ((AVAudioPCMBuffer) -> Void)?
    private var cut = 0.0
    private var said: [Run] = [], cur: [Run] = []
    var all: [Run] {
        guard let good = better?.said, let to = good.last?.to else { return said + cur }
        return good + (said + cur).filter { ($0.from + $0.to) / 2 > to }
    }
    init?(_ l: Locale, also: Bool = false, live: Bool = true) {
        let module: any SpeechModule
        (module, listen) = recognizer(l, also: also, live: live)
        hinted = also && !hints.isEmpty
        analyzer = SpeechAnalyzer(modules: [module])
        (input, more) = AsyncStream.makeStream()
        var f: AVAudioFormat?
        let s = DispatchSemaphore(value: 0)
        Task.detached { f = await SpeechAnalyzer.bestAvailableAudioFormat(compatibleWith: [module]); s.signal() }
        guard s.wait(timeout: .now() + 3) == .success, let f else { return nil }
        format = f
    }
    func start(_ heard: @escaping () -> Void, _ broke: @escaping (String) -> Void) {
        better?.start(heard) { _ in }   // 它坏了不影响说话
        ended.enter()
        Task.detached { [self] in
            do {
                if hinted { try? await giveHints(analyzer) }
                try await analyzer.start(inputSequence: input)
                try await listen { [self] t, fin, a in
                    DispatchQueue.main.async { [self] in
                        if a < cut - 0.05 { return }          // 换段之前的话，不算这一段
                        if fin { said += t; cur = [] } else { cur = t }
                        heard()
                    }
                }
            } catch { DispatchQueue.main.async { broke(error.localizedDescription) } }
            ended.leave()
        }
    }
    /// 录音线程调
    func feed(_ b: AVAudioPCMBuffer) {
        better?.feed(b)
        if from != b.format { conv = AVAudioConverter(from: b.format, to: format); conv?.primeMethod = .none; from = b.format }
        guard let conv, let o = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(Double(b.frameLength) * format.sampleRate / b.format.sampleRate) + 32) else { return }
        var given = false
        conv.convert(to: o, error: nil) { _, st in
            if given { st.pointee = .noDataNow; return nil }
            given = true; st.pointee = .haveData; return b
        }
        guard o.frameLength > 0 else { return }
        reqLock.lock(); frames += Int64(o.frameLength); reqLock.unlock()
        heardPcm?(o)
        more.yield(AnalyzerInput(buffer: o))
    }
    /// 听到第几秒了
    var now: Double { reqLock.lock(); defer { reqLock.unlock() }; return Double(frames) / format.sampleRate }
    /// 另起一段：从 at 秒起算新的
    func next(_ at: Double) {
        better?.next(at)
        cut = max(cut, at); said = []; cur = []
        let to = CMTime(seconds: cut, preferredTimescale: 16000), a = analyzer
        Task.detached { try? await a.finalize(through: to) }
    }
    /// 停下来了：让它把听到的马上写全，不等后面的声音
    func flush() {
        better?.flush()
        let at = CMTime(value: frames, timescale: CMTimeScale(format.sampleRate)), a = analyzer
        Task.detached { try? await a.finalize(through: at) }
    }
    /// 录完了：两边都写全了再叫 done
    func finish(_ done: @escaping () -> Void) {
        let a = analyzer, mine = ended
        more.finish()
        Task.detached { try? await a.finalizeAndFinishThroughEndOfInput() }
        if let better { better.finish { mine.notify(queue: .main, execute: done) } } else { mine.notify(queue: .main, execute: done) }
    }
}
let reqLock = NSLock()

// ---------- 只留人声：键盘、风扇、宠物跑轮子都不算「在说」。系统自带的人声隔离，多 60 毫秒 ----------
// 只用来判断在不在说；认字还是用原来的声音（量过：隔离后认得更差）
final class Isolate {
    private let engine = AVAudioEngine(), out: AVAudioPCMBuffer
    private var next: AVAudioPCMBuffer?
    init?(_ fmt: AVAudioFormat) {
        let kind = AudioComponentDescription(componentType: kAudioUnitType_Effect, componentSubType: kAudioUnitSubType_AUSoundIsolation, componentManufacturer: kAudioUnitManufacturer_Apple, componentFlags: 0, componentFlagsMask: 0)
        guard AudioComponentFindNext(nil, [kind]) != nil, let mono = AVAudioFormat(standardFormatWithSampleRate: fmt.sampleRate, channels: 1), let b = AVAudioPCMBuffer(pcmFormat: mono, frameCapacity: 8192) else { return nil }
        out = b
        let unit = AVAudioUnitEffect(audioComponentDescription: kind)
        engine.attach(unit)
        do {
            try engine.enableManualRenderingMode(.offline, format: mono, maximumFrameCount: 8192)
            guard engine.inputNode.setManualRenderingInputPCMFormat(mono, inputBlock: { [unowned self] _ in UnsafePointer(self.next?.mutableAudioBufferList) }) else { return nil }
            engine.connect(engine.inputNode, to: unit, format: mono); engine.connect(unit, to: engine.mainMixerNode, format: mono)
            AudioUnitSetParameter(unit.audioUnit, kAUSoundIsolationParam_WetDryMixPercent, kAudioUnitScope_Global, 0, 100, 0)
            try engine.start()
        } catch { return nil }
    }
    /// 这一小段里人声有多响；算不了就按原来的声音
    func voice(_ b: AVAudioPCMBuffer) -> Float {
        guard b.frameLength <= 8192, let from = b.floatChannelData, let one = AVAudioPCMBuffer(pcmFormat: out.format, frameCapacity: b.frameLength) else { return decibels(b) }
        one.frameLength = b.frameLength; one.floatChannelData![0].update(from: from[0], count: Int(b.frameLength)); next = one
        guard (try? engine.renderOffline(b.frameLength, to: out)) == .success else { return decibels(b) }
        return decibels(out)
    }
}
var isolate: (AVAudioFormat, Isolate?)?
func voiceLevel(_ b: AVAudioPCMBuffer) -> Float {
    if isolate?.0 != b.format { isolate = (b.format, Isolate(b.format)) }     // 换了麦克风，格式会变
    return isolate?.1?.voice(b) ?? decibels(b)
}
/// 一整个音频文件从头认到尾
@available(macOS 26, *)
func whole(_ path: String, _ l: Locale, also: Bool) async throws -> [Run] {
    let (m, listen) = recognizer(l, also: also, live: false)
    let an = SpeechAnalyzer(modules: [m]), file = try AVAudioFile(forReading: URL(fileURLWithPath: path))
    if also, !hints.isEmpty { try? await giveHints(an) }
    let all = Task { () -> [Run] in var o: [Run] = []; try await listen { t, _, _ in o += t }; return o }
    if let end = try await an.analyzeSequence(from: file) { try await an.finalizeAndFinish(through: end) } else { await an.cancelAndFinishNow() }
    return try await all.value
}
/// 文件里的声音，也交给主程序认是不是你在说
func pcmOf(_ path: String) {
    guard let file = try? AVAudioFile(forReading: URL(fileURLWithPath: path)), let to = AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: 16000, channels: 1, interleaved: true),
          let all = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: AVAudioFrameCount(file.length)), (try? file.read(into: all)) != nil,
          let conv = AVAudioConverter(from: file.processingFormat, to: to), let o = AVAudioPCMBuffer(pcmFormat: to, frameCapacity: AVAudioFrameCount(Double(all.frameLength) * 16000 / file.processingFormat.sampleRate) + 64) else { return }
    var given = false
    conv.convert(to: o, error: nil) { _, st in
        if given { st.pointee = .endOfStream; return nil }
        given = true; st.pointee = .haveData; return all
    }
    sendPcm(o)
}
/// 16k 单声道 16 位才送；攒够 0.2 秒送一次
var pcmHeld = Data()
func sendPcm(_ b: AVAudioPCMBuffer, _ least: Int = 0) {
    guard b.format.sampleRate == 16000, b.format.channelCount == 1, b.format.commonFormat == .pcmFormatInt16, let p = b.int16ChannelData?[0] else { return }
    pcmHeld.append(Data(bytes: p, count: Int(b.frameLength) * 2))
    if pcmHeld.count > least { emit("pcm", pcmHeld.base64EncodedString()); pcmHeld.removeAll(keepingCapacity: true) }
}
if let f = audioFile {
    if #available(macOS 26, *), let l = newLocale() {
        // 对照的那个同时听；主的好了先交出去，不等它，它好了再补一行 also
        let other = Task.detached { () -> [Run] in
            guard let l = newLocale(also: true) else { return [] }
            return (try? await whole(f, l, also: true)) ?? []
        }
        Task.detached {
            do {
                pcmOf(f)
                emit("final", try await whole(f, l, also: false))
                Task.detached { emit("also", await other.value); exit(0) }
                try? await Task.sleep(nanoseconds: 3_000_000_000)
                exit(0)
            } catch { fail("没认出来：\(error.localizedDescription)") }
        }
        DispatchQueue.global().asyncAfter(deadline: .now() + 90) { fail("识别太久了，分几次说") }
        RunLoop.main.run()
    }
    guard let fr = SFSpeechRecognizer(locale: Locale(identifier: locale)), fr.isAvailable else { fail("这台电脑的语音识别现在用不了") }
    let freq = SFSpeechURLRecognitionRequest(url: URL(fileURLWithPath: f))
    freq.shouldReportPartialResults = true   // 停顿会另起一段，最后结果只有最后一段，得边听边接
    if fr.supportsOnDeviceRecognition { freq.requiresOnDeviceRecognition = true }
    if #available(macOS 13, *) { freq.addsPunctuation = true }
    if !hints.isEmpty { freq.contextualStrings = hints }
    var heard = Stitcher()
    let ftask = fr.recognitionTask(with: freq) { result, error in
        if let r = result {
            heard.add(r.bestTranscription.formattedString)
            if r.isFinal { emit("final", heard.all); exit(0) }
        }
        // 没说话也会报错：有字就当结果，没字就是空
        if error != nil { emit("final", heard.all); exit(0) }
    }
    DispatchQueue.global().asyncAfter(deadline: .now() + 90) { ftask.cancel(); emit("final", heard.all); exit(0) }
    RunLoop.main.run()
}
var micOK = replayFile != nil
if !micOK {
    AVCaptureDevice.requestAccess(for: .audio) { ok in micOK = ok; sem.signal() }
    sem.wait()
}
if !micOK { fail("没有麦克风权限：系统设置 → 隐私与安全性 → 麦克风 里打开 YOLO ADE") }

guard let rec = SFSpeechRecognizer(locale: Locale(identifier: locale)), rec.isAvailable else { fail("这台电脑的语音识别现在用不了") }
func newRequest() -> SFSpeechAudioBufferRecognitionRequest {
    let r = SFSpeechAudioBufferRecognitionRequest()
    r.shouldReportPartialResults = true
    if rec.supportsOnDeviceRecognition { r.requiresOnDeviceRecognition = true }
    if #available(macOS 13, *) { r.addsPunctuation = true }
    if !hints.isEmpty { r.contextualStrings = hints }
    return r
}
// 录音线程往里放，换段时主线程换掉：要锁
var req = newRequest()
// 刚过去的 0.4 秒：换段时先补给新的一段，刚开口的头一个字不会丢
var recent: [(AVAudioPCMBuffer, Double)] = []
func copyOf(_ b: AVAudioPCMBuffer) -> AVAudioPCMBuffer? {
    guard let c = AVAudioPCMBuffer(pcmFormat: b.format, frameCapacity: b.frameLength), let from = b.floatChannelData, let to = c.floatChannelData else { return nil }
    c.frameLength = b.frameLength
    for i in 0..<Int(b.format.channelCount) { to[i].update(from: from[i], count: Int(b.frameLength)) }
    return c
}

// 你这一次是从第几秒开口的（在说的时候才有）
var spokeAt: Double?
// 音量（给页面画波形，每 60 毫秒一次 0~1）和「开始说 / 停了」（马上报）
var lastLevel = Date.distantPast
var gate = VoiceGate()
var settled = true
// 新引擎的那个；老系统是空的。YADE_ASR_OLD=1 强制用老的（测试对比用）
var newer: AnyObject?
// 对照的那个引擎；一直听的语音模式不用
var second: AnyObject?
if #available(macOS 26, *), ProcessInfo.processInfo.environment["YADE_ASR_OLD"] == nil, let l = newLocale() {
    newer = NewEngine(l)
    (newer as? NewEngine)?.better = NewEngine(l, live: false)
    if !long, let l2 = newLocale(also: true) { second = NewEngine(l2, also: true) }
    (newer as? NewEngine)?.heardPcm = { sendPcm($0, 6400) }
}
func feed(_ buf: AVAudioPCMBuffer, _ rate: Double) {
    if #available(macOS 26, *), let n = newer as? NewEngine { n.feed(buf); (second as? NewEngine)?.feed(buf) } else {
        reqLock.lock()
        req.append(buf)
        if long, let c = copyOf(buf) {
            recent.append((c, Double(buf.frameLength) / rate))
            while recent.reduce(0, { $0 + $1.1 }) > 0.4 { recent.removeFirst() }
        }
        reqLock.unlock()
    }
    keep(buf)
    if let v = gate.feed(db: voiceLevel(buf), dt: Double(buf.frameLength) / rate) {
        emit("voice", v)
        if #available(macOS 26, *), let n = newer as? NewEngine { let at = v ? n.now - 0.4 : nil; DispatchQueue.main.async { spokeAt = at } }
        settled = false
    }
    // 停稳了才让识别器定稿：换口气就定稿的话，句子会被切碎、认错
    if !settled, !gate.on, gate.quiet >= 0.5 {
        settled = true
        if #available(macOS 26, *), let n = newer as? NewEngine { n.flush(); (second as? NewEngine)?.flush() }
    }
    guard Date().timeIntervalSince(lastLevel) > 0.06 else { return }
    lastLevel = Date()
    emit("level", Double(max(0, min(1, (decibels(buf) + 55) / 45))))
}
let engine = AVAudioEngine()
var stopInput: () -> Void = {}
var tapped = false
func openMic() -> String? {
    let input = engine.inputNode, fmt = input.outputFormat(forBus: 0)
    if fmt.sampleRate == 0 { return "找不到麦克风" }
    if !tapped { input.installTap(onBus: 0, bufferSize: 1024, format: fmt) { buf, _ in feed(buf, buf.format.sampleRate) }; tapped = true }
    engine.prepare()
    do { try engine.start() } catch { return "麦克风打不开：\(error.localizedDescription)" }
    return nil
}
func closeMic() { engine.stop(); if tapped { engine.inputNode.removeTap(onBus: 0); tapped = false } }
/// 设备刚换的那一下常常打不开：隔一秒再试，试十次
func reopen(_ left: Int = 10) {
    guard paused.isEmpty, let e = openMic() else { return }
    closeMic()
    if left == 0 { fail(e) }
    DispatchQueue.main.asyncAfter(deadline: .now() + 1) { reopen(left - 1) }
}

// ---------- 一直听的：锁屏就停；别的 App 在用麦克风（开会、通话）就让开，用完自己接上 ----------
var paused = ""
var locked = false, inCall = false
func settle() {
    let now = locked ? "lock" : inCall ? "call" : ""
    if now == paused { return }
    let was = paused; paused = now
    if now.isEmpty { reopen() } else if was.isEmpty { voice.hush(); closeMic() }
    emit("paused", now)
}
/// 系统自己常驻的（嘿 Siri）不算，FaceTime 算
@available(macOS 14.4, *)
func othersUseMic() -> Bool {
    func get<T>(_ o: AudioObjectID, _ sel: AudioObjectPropertySelector, _ v: T) -> T? {
        var a = AudioObjectPropertyAddress(mSelector: sel, mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain)
        var v = v, n = UInt32(MemoryLayout<T>.size)
        return AudioObjectGetPropertyData(o, &a, 0, nil, &n, &v) == noErr ? v : nil
    }
    let sys = AudioObjectID(kAudioObjectSystemObject)
    var a = AudioObjectPropertyAddress(mSelector: kAudioHardwarePropertyProcessObjectList, mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain), n: UInt32 = 0
    guard AudioObjectGetPropertyDataSize(sys, &a, 0, nil, &n) == noErr, n > 0 else { return false }
    var l = [AudioObjectID](repeating: 0, count: Int(n) / MemoryLayout<AudioObjectID>.size)
    guard AudioObjectGetPropertyData(sys, &a, 0, nil, &n, &l) == noErr else { return false }
    return l.contains { o in
        guard get(o, kAudioProcessPropertyIsRunningInput, UInt32(0)) == 1, let pid = get(o, kAudioProcessPropertyPID, pid_t(0)), pid != getpid() else { return false }
        let id = (get(o, kAudioProcessPropertyBundleID, "" as CFString) as String?) ?? ""
        return !id.hasPrefix("com.apple.") || id.contains("FaceTime") || id.contains("avconference")
    }
}

// ---------- 念出来 ----------
/// 系统嗓音和别处送来的声音轮着出，不叠在一起
final class Voice: NSObject, AVSpeechSynthesizerDelegate {
    let synth = AVSpeechSynthesizer()
    // 装了更自然的嗓音就用好的
    lazy var best: AVSpeechSynthesisVoice? = AVSpeechSynthesisVoice.speechVoices().filter { $0.language == locale && !$0.voiceTraits.contains(.isNoveltyVoice) }.max { $0.quality.rawValue < $1.quality.rawValue } ?? AVSpeechSynthesisVoice(language: locale)
    /// 系统嗓音还没轮到的、正在念的
    var waiting: [AVSpeechUtterance] = [], speaking: [AVSpeechUtterance] = []
    let out = AVAudioEngine(), player = AVAudioPlayerNode(), form = AVAudioFormat(standardFormatWithSampleRate: 24000, channels: 1)!
    /// 送来的：left 还有几段没放完，more 后面还有没有，turn 停一次加一：停掉的那些段的回调不算
    var left = 0, more = false, turn = 0
    var busy: Bool { more || left > 0 || !waiting.isEmpty || !speaking.isEmpty }
    override init() {
        super.init(); synth.delegate = self
        // 换了耳机，引擎会自己停，排着的那几段不会再放：不等了，后面送来的接着放。引擎发通知时不能当场停它，会卡死
        NotificationCenter.default.addObserver(forName: .AVAudioEngineConfigurationChange, object: out, queue: .main) { _ in
            DispatchQueue.main.async { if self.more || self.left > 0 { self.drop() } }
        }
    }
    func say(_ t: String) {
        let u = AVSpeechUtterance(string: t)
        u.voice = best; u.rate = min(AVSpeechUtteranceMaximumSpeechRate, AVSpeechUtteranceDefaultSpeechRate * 1.08)
        if !busy { emit("saying", true) }
        waiting.append(u); advance()
    }
    func begin() {
        if !busy { emit("saying", true) }
        more = true
    }
    func play(_ d: Data) {
        let n = d.count / 2
        guard more, n > 0, let b = AVAudioPCMBuffer(pcmFormat: form, frameCapacity: AVAudioFrameCount(n)) else { return }
        b.frameLength = AVAudioFrameCount(n)
        d.withUnsafeBytes { p in for i in 0..<n { b.floatChannelData![0][i] = Float(p.loadUnaligned(fromByteOffset: i * 2, as: Int16.self)) / 32768 } }
        if player.engine == nil { out.attach(player); out.connect(player, to: out.mainMixerNode, format: form) }
        if !out.isRunning { do { try out.start() } catch { return } }
        left += 1
        let mine = turn
        player.scheduleBuffer(b, completionCallbackType: .dataPlayedBack) { _ in DispatchQueue.main.async { if mine == self.turn { self.left -= 1; self.advance() } } }
        advance()
    }
    func end() { if more { more = false; advance() } }
    func hush() {
        if !busy { return }
        synth.stopSpeaking(at: .immediate)
        waiting = []; speaking = []; more = false
        drop()
    }
    /// 送来还没放完的都不要了
    private func drop() {
        turn += 1; left = 0
        if player.engine != nil { player.stop() }
        advance()
    }
    /// 该谁出声就让谁出声，都念完了就报
    private func advance() {
        if !speaking.isEmpty { return }
        if left > 0 { if !player.isPlaying { player.play() }; return }
        if more { return }
        if player.engine != nil { player.stop(); out.stop() }
        if waiting.isEmpty { emit("saying", false); return }
        speaking = waiting; waiting = []
        speaking.forEach(synth.speak)
    }
    /// 喊停的那几句已经不在 speaking 里，迟到的回调不算
    private func spoken(_ u: AVSpeechUtterance) {
        DispatchQueue.main.async {
            guard let i = self.speaking.firstIndex(of: u) else { return }
            self.speaking.remove(at: i); self.advance()
        }
    }
    func speechSynthesizer(_ s: AVSpeechSynthesizer, didFinish u: AVSpeechUtterance) { spoken(u) }
    func speechSynthesizer(_ s: AVSpeechSynthesizer, didCancel u: AVSpeechUtterance) { spoken(u) }
}
let voice = Voice()
func ready() { emit("ready", true) }
if let f = replayFile {
    guard let file = try? AVAudioFile(forReading: URL(fileURLWithPath: f)) else { fail("录音打不开") }
    let rate = file.processingFormat.sampleRate, n = AVAudioFrameCount(rate * 0.021)
    var stopped = false
    stopInput = { stopped = true }
    ready()
    DispatchQueue.global().async {
        while !stopped, let b = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: n), (try? file.read(into: b, frameCount: n)) != nil, b.frameLength > 0 {
            feed(b, rate); usleep(21000)
        }
        // 录音放完接着给静音：真的麦克风不会突然没声
        while !stopped, let b = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: n) { b.frameLength = n; feed(b, rate); usleep(21000) }
    }
} else {
    if let e = openMic() { fail(e) }
    stopInput = closeMic
    ready()
    // 换了耳机、拔了麦克风：引擎会自己停，重新接上现在的那个
    NotificationCenter.default.addObserver(forName: .AVAudioEngineConfigurationChange, object: engine, queue: .main) { _ in
        guard paused.isEmpty else { return }
        closeMic(); reopen()
    }
}

var heard = Stitcher()
func emitLast(_ k: String) { if #available(macOS 26, *), let n = newer as? NewEngine { emit(k, n.all) } else { emit(k, heard.all) } }
var done = false
// 第几段：换段后，上一段迟到的结果不算
var part = 0
var task: SFSpeechRecognitionTask?
var quickFails = 0, startedAt = Date()
func listen() {
    part += 1; startedAt = Date()
    let mine = part
    task = rec.recognitionTask(with: req) { result, error in
        guard mine == part, !done else { return }
        if let r = result {
            heard.add(r.bestTranscription.formattedString)
            if r.isFinal && !long { emitLast("final"); done = true; quit() }
            emitLast("partial")
        }
        guard error != nil || (long && result?.isFinal == true) else { return }
        // 没说话就停了也会报错：有字就当结果，没字就算空
        if !long { emitLast("final"); quit() }
        // 一直听的：这一段到头了就接着起一段，前面的字留着。连着起不来才算坏了
        quickFails = Date().timeIntervalSince(startedAt) < 1 ? quickFails + 1 : 0
        if quickFails > 8 { fail("语音识别一直断，关掉再开一次") }
        heard.said = heard.all; heard.cur = ""
        swap(); listen()
    }
}
func swap() {
    let r = newRequest()
    reqLock.lock()
    recent.forEach { r.append($0.0) }
    req.endAudio(); req = r
    reqLock.unlock()
}
if #available(macOS 26, *), let n = newer as? NewEngine {
    n.start({ if !done { emit("partial", n.all) } }, { fail("语音识别断了：\($0)") })
    // 对照的坏了不影响说话
    if let o = second as? NewEngine { o.start({ if !done { emit("also", o.all) } }, { _ in }) }
} else { listen() }
if long && replayFile == nil {
    let c = DistributedNotificationCenter.default()
    c.addObserver(forName: .init("com.apple.screenIsLocked"), object: nil, queue: .main) { _ in locked = true; settle() }
    c.addObserver(forName: .init("com.apple.screenIsUnlocked"), object: nil, queue: .main) { _ in locked = false; settle() }
    if #available(macOS 14.4, *) { Timer.scheduledTimer(withTimeInterval: 2, repeats: true) { _ in let was = inCall; inCall = othersUseMic(); if was == inCall { settle() } } }
}

// 读标准输入：stop → 停录、等结果（最多 1.5 秒）；cancel → 直接走
DispatchQueue.global().async {
    while let line = readLine() {
        let t = line.trimmingCharacters(in: .whitespaces)
        if t == "cancel" { task?.cancel(); quit() }
        if t.hasPrefix("next") {
            let keep = t.hasSuffix("keep")
            DispatchQueue.main.async {
                // 刚过去的 0.4 秒算新的，开口的头一个字不丢；已经又在说了的，从开口那里算
                if #available(macOS 26, *), let n = newer as? NewEngine { let a = n.now - 0.4; n.next(keep ? min(a, spokeAt ?? a) : a); emit("fresh", true); return }
                let old = task
                part += 1; heard = Stitcher(); swap(); old?.cancel()
                emit("fresh", true); listen()
            }
        }
        if t.hasPrefix("say ") { DispatchQueue.main.async { if paused.isEmpty { voice.say(String(t.dropFirst(4))) } } }
        if t == "pcmbegin" { DispatchQueue.main.async { if paused.isEmpty { voice.begin() } } }
        if t.hasPrefix("pcm "), let d = Data(base64Encoded: String(t.dropFirst(4))) { DispatchQueue.main.async { voice.play(d) } }
        if t == "pcmend" { DispatchQueue.main.async { voice.end() } }
        if t == "hush" { DispatchQueue.main.async { voice.hush() } }
        if t == "stop" { break }
    }
    stopInput(); req.endAudio()
    if #available(macOS 26, *), let n = newer as? NewEngine { n.finish { if !done { done = true; emitLast("final"); quit() } } }
    DispatchQueue.global().asyncAfter(deadline: .now() + 1.5) { emitLast("final"); quit() }
}
// 一次最多录 3 分钟
if !long { DispatchQueue.main.asyncAfter(deadline: .now() + 180) { stopInput(); req.endAudio(); if #available(macOS 26, *), let n = newer as? NewEngine { n.finish { if !done { done = true; emitLast("final"); quit() } } } } }
RunLoop.main.run()
