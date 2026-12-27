// yade-asr：ADE 输入框的语音输入。录麦克风，用本机的语音识别转成字（能离线就离线），一行一个 JSON 写到标准输出：
//   {"ready":true} 开始录了  {"level":0.4} 现在的音量  {"partial":"…"} 说到现在的  {"final":"…"} 最后的结果  {"error":"…"} 出错了
//   一直听的还有：{"saying":true} 在念  {"paused":"call"|"lock"|""} 别的 App 在用麦克风 / 锁屏了 / 接着听
// 标准输入读到 "stop" 或者关掉：停止录音，等最后结果出来再退出；读到 "cancel"：直接退出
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

/// 在不在说话：底噪跟着环境走（安静马上降、变吵慢慢升），比底噪高出一截才算人声。写死一条线的话，屋里吵就永远「在说」，声音小就永远「没说」
struct VoiceGate {
    var floor: Float = -50, on = false
    var loud: Double = 0, quiet: Double = 0
    /// 返回 true / false 表示刚变成在说 / 停了，nil 是没变
    mutating func feed(db: Float, dt: Double) -> Bool? {
        let above = db - floor
        if above < 0 { floor += above * Float(min(1, dt / 0.08)) } else { floor += Float(dt) * (on ? 1.5 : 4) }
        floor = max(-75, min(-22, floor))
        if above > (on ? 6 : 10) && db > -58 { loud += dt; quiet = 0 } else { quiet += dt; if quiet > 0.05 { loud = 0 } }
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
@available(macOS 26, *)
func newLocale() -> Locale? {
    var found: Locale?
    let s = DispatchSemaphore(value: 0)
    Task.detached {
        if let l = await SpeechTranscriber.supportedLocale(equivalentTo: Locale(identifier: locale)), await SpeechTranscriber.installedLocales.contains(where: { $0.identifier == l.identifier }) { found = l }
        s.signal()
        // 系统支持但还没装这门语言：后台装上，下次就用新的
        if found == nil, let l = await SpeechTranscriber.supportedLocale(equivalentTo: Locale(identifier: locale)) {
            try? await AssetInventory.assetInstallationRequest(supporting: [SpeechTranscriber(locale: l, preset: .transcription)])?.downloadAndInstall()
        }
    }
    return s.wait(timeout: .now() + 3) == .success ? found : nil
}
/// 它在标点前后、中英文之间多留了空格：标点旁边的去掉
func tidy(_ t: String) -> String {
    t.replacingOccurrences(of: " *([，。？！、；：]) *", with: "$1", options: .regularExpression)
}
@available(macOS 26, *)
final class NewEngine {
    let tr: SpeechTranscriber, analyzer: SpeechAnalyzer
    private let input: AsyncStream<AnalyzerInput>, more: AsyncStream<AnalyzerInput>.Continuation
    private let format: AVAudioFormat
    private var conv: AVAudioConverter?, from: AVAudioFormat?
    private var frames: Int64 = 0
    private var cut = 0.0
    var said = "", cur = ""
    var all: String { tidy(said + cur) }
    init?(_ l: Locale) {
        tr = SpeechTranscriber(locale: l, transcriptionOptions: [], reportingOptions: [.volatileResults, .fastResults], attributeOptions: [])
        analyzer = SpeechAnalyzer(modules: [tr])
        (input, more) = AsyncStream.makeStream()
        var f: AVAudioFormat?
        let t = tr, s = DispatchSemaphore(value: 0)
        Task.detached { f = await SpeechAnalyzer.bestAvailableAudioFormat(compatibleWith: [t]); s.signal() }
        guard s.wait(timeout: .now() + 3) == .success, let f else { return nil }
        format = f
    }
    func start(_ heard: @escaping () -> Void, _ broke: @escaping (String) -> Void) {
        Task.detached { [self] in
            do {
                try await analyzer.start(inputSequence: input)
                for try await r in tr.results {
                    let t = String(r.text.characters), fin = r.isFinal, a = r.range.start.seconds
                    DispatchQueue.main.async { [self] in
                        if a < cut - 0.05 { return }          // 换段之前的话，不算这一段
                        if fin { said += t; cur = "" } else { cur = t }
                        heard()
                    }
                }
            } catch { DispatchQueue.main.async { broke(error.localizedDescription) } }
        }
    }
    /// 录音线程调
    func feed(_ b: AVAudioPCMBuffer) {
        if from != b.format { conv = AVAudioConverter(from: b.format, to: format); conv?.primeMethod = .none; from = b.format }
        guard let conv, let o = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(Double(b.frameLength) * format.sampleRate / b.format.sampleRate) + 32) else { return }
        var given = false
        conv.convert(to: o, error: nil) { _, st in
            if given { st.pointee = .noDataNow; return nil }
            given = true; st.pointee = .haveData; return b
        }
        guard o.frameLength > 0 else { return }
        reqLock.lock(); frames += Int64(o.frameLength); reqLock.unlock()
        more.yield(AnalyzerInput(buffer: o))
    }
    /// 另起一段：刚过去的 0.4 秒算新的，开口的头一个字不丢
    func next() {
        reqLock.lock(); let now = Double(frames) / format.sampleRate; reqLock.unlock()
        cut = max(cut, now - 0.4); said = ""; cur = ""
        let at = CMTime(seconds: cut, preferredTimescale: 16000), a = analyzer
        Task.detached { try? await a.finalize(through: at) }
    }
    /// 停下来了：让它把听到的马上写全，不等后面的声音
    func flush() {
        let at = CMTime(value: frames, timescale: CMTimeScale(format.sampleRate)), a = analyzer
        Task.detached { try? await a.finalize(through: at) }
    }
    func finish(_ done: @escaping () -> Void) {
        more.finish()
        let a = analyzer
        Task.detached { try? await a.finalizeAndFinishThroughEndOfInput(); try? await Task.sleep(nanoseconds: 50_000_000); DispatchQueue.main.async(execute: done) }
    }
}
let reqLock = NSLock()
if let f = audioFile {
    if #available(macOS 26, *), let l = newLocale() {
        Task.detached {
            do {
                let tr = SpeechTranscriber(locale: l, preset: .transcription), an = SpeechAnalyzer(modules: [tr])
                let file = try AVAudioFile(forReading: URL(fileURLWithPath: f))
                let text = Task { () -> String in var o = ""; for try await r in tr.results { o += String(r.text.characters) }; return o }
                if let end = try await an.analyzeSequence(from: file) { try await an.finalizeAndFinish(through: end) } else { await an.cancelAndFinishNow() }
                emit("final", tidy(try await text.value)); exit(0)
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

// 音量（给页面画波形，每 60 毫秒一次 0~1）和「开始说 / 停了」（马上报）
var lastLevel = Date.distantPast
var gate = VoiceGate()
// 新引擎的那个；老系统是空的。YADE_ASR_OLD=1 强制用老的（测试对比用）
var newer: AnyObject?
if #available(macOS 26, *), ProcessInfo.processInfo.environment["YADE_ASR_OLD"] == nil, let l = newLocale() { newer = NewEngine(l) }
func feed(_ buf: AVAudioPCMBuffer, _ rate: Double) {
    if #available(macOS 26, *), let n = newer as? NewEngine { n.feed(buf) } else {
        reqLock.lock()
        req.append(buf)
        if long, let c = copyOf(buf) {
            recent.append((c, Double(buf.frameLength) / rate))
            while recent.reduce(0, { $0 + $1.1 }) > 0.4 { recent.removeFirst() }
        }
        reqLock.unlock()
    }
    keep(buf)
    let db = decibels(buf)
    if let v = gate.feed(db: db, dt: Double(buf.frameLength) / rate) {
        emit("voice", v)
        if !v, #available(macOS 26, *), let n = newer as? NewEngine { n.flush() }
    }
    guard Date().timeIntervalSince(lastLevel) > 0.06 else { return }
    lastLevel = Date()
    emit("level", Double(max(0, min(1, (db + 55) / 45))))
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
final class Voice: NSObject, AVSpeechSynthesizerDelegate {
    let synth = AVSpeechSynthesizer()
    override init() { super.init(); synth.delegate = self }
    // 装了更自然的嗓音就用好的
    lazy var best: AVSpeechSynthesisVoice? = AVSpeechSynthesisVoice.speechVoices().filter { $0.language == locale && !$0.voiceTraits.contains(.isNoveltyVoice) }.max { $0.quality.rawValue < $1.quality.rawValue } ?? AVSpeechSynthesisVoice(language: locale)
    func say(_ t: String) {
        let u = AVSpeechUtterance(string: t)
        u.voice = best; u.rate = min(AVSpeechUtteranceMaximumSpeechRate, AVSpeechUtteranceDefaultSpeechRate * 1.08)
        emit("saying", true); synth.speak(u)
    }
    func hush() { if synth.isSpeaking { synth.stopSpeaking(at: .immediate) } }
    private func over() { DispatchQueue.main.async { if !self.synth.isSpeaking { emit("saying", false) } } }
    func speechSynthesizer(_ s: AVSpeechSynthesizer, didFinish u: AVSpeechUtterance) { over() }
    func speechSynthesizer(_ s: AVSpeechSynthesizer, didCancel u: AVSpeechUtterance) { over() }
}
let voice = Voice()
if let f = replayFile {
    guard let file = try? AVAudioFile(forReading: URL(fileURLWithPath: f)) else { fail("录音打不开") }
    let rate = file.processingFormat.sampleRate, n = AVAudioFrameCount(rate * 0.021)
    var stopped = false
    stopInput = { stopped = true }
    emit("ready", true)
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
    emit("ready", true)
    // 换了耳机、拔了麦克风：引擎会自己停，重新接上现在的那个
    NotificationCenter.default.addObserver(forName: .AVAudioEngineConfigurationChange, object: engine, queue: .main) { _ in
        guard paused.isEmpty else { return }
        closeMic(); reopen()
    }
}

var heard = Stitcher()
var last: String { if #available(macOS 26, *), let n = newer as? NewEngine { return n.all }; return heard.all }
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
            if r.isFinal && !long { emit("final", last); done = true; quit() }
            emit("partial", last)
        }
        guard error != nil || (long && result?.isFinal == true) else { return }
        // 没说话就停了也会报错：有字就当结果，没字就算空
        if !long { emit("final", last); quit() }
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
        if t == "next" {
            DispatchQueue.main.async {
                if #available(macOS 26, *), let n = newer as? NewEngine { n.next(); emit("fresh", true); return }
                let old = task
                part += 1; heard = Stitcher(); swap(); old?.cancel()
                emit("fresh", true); listen()
            }
        }
        if t.hasPrefix("say ") { DispatchQueue.main.async { if paused.isEmpty { voice.say(String(t.dropFirst(4))) } } }
        if t == "hush" { DispatchQueue.main.async { voice.hush() } }
        if t == "stop" { break }
    }
    stopInput(); req.endAudio()
    if #available(macOS 26, *), let n = newer as? NewEngine { n.finish { if !done { done = true; emit("final", last); quit() } } }
    DispatchQueue.global().asyncAfter(deadline: .now() + 1.5) { emit("final", last); quit() }
}
// 一次最多录 3 分钟
if !long { DispatchQueue.main.asyncAfter(deadline: .now() + 180) { stopInput(); req.endAudio(); if #available(macOS 26, *), let n = newer as? NewEngine { n.finish { if !done { done = true; emit("final", last); quit() } } } } }
RunLoop.main.run()
