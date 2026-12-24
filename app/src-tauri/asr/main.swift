// yade-asr：ADE 输入框的语音输入。录麦克风，用本机的语音识别转成字（能离线就离线），一行一个 JSON 写到标准输出：
//   {"ready":true} 开始录了  {"level":0.4} 现在的音量  {"partial":"…"} 说到现在的  {"final":"…"} 最后的结果  {"error":"…"} 出错了
// 标准输入读到 "stop" 或者关掉：停止录音，等最后结果出来再退出；读到 "cancel"：直接退出
import AVFoundation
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
if let f = audioFile {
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
let reqLock = NSLock()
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
func feed(_ buf: AVAudioPCMBuffer, _ rate: Double) {
    reqLock.lock()
    req.append(buf)
    if long, let c = copyOf(buf) {
        recent.append((c, Double(buf.frameLength) / rate))
        while recent.reduce(0, { $0 + $1.1 }) > 0.4 { recent.removeFirst() }
    }
    reqLock.unlock()
    keep(buf)
    let db = decibels(buf)
    if let v = gate.feed(db: db, dt: Double(buf.frameLength) / rate) { emit("voice", v) }
    guard Date().timeIntervalSince(lastLevel) > 0.06 else { return }
    lastLevel = Date()
    emit("level", Double(max(0, min(1, (db + 55) / 45))))
}
let engine = AVAudioEngine()
var stopInput: () -> Void = {}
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
    }
} else {
    let input = engine.inputNode
    let fmt = input.outputFormat(forBus: 0)
    if fmt.sampleRate == 0 { fail("找不到麦克风") }
    input.installTap(onBus: 0, bufferSize: 1024, format: fmt) { buf, _ in feed(buf, fmt.sampleRate) }
    stopInput = { engine.stop(); input.removeTap(onBus: 0) }
    engine.prepare()
    do { try engine.start() } catch { fail("麦克风打不开：\(error.localizedDescription)") }
    emit("ready", true)
}

var heard = Stitcher()
var last: String { heard.all }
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
listen()

// 读标准输入：stop → 停录、等结果（最多 1.5 秒）；cancel → 直接走
DispatchQueue.global().async {
    while let line = readLine() {
        let t = line.trimmingCharacters(in: .whitespaces)
        if t == "cancel" { task?.cancel(); quit() }
        if t == "next" {
            DispatchQueue.main.async {
                let old = task
                part += 1; heard = Stitcher(); swap(); old?.cancel()
                emit("fresh", true); listen()
            }
        }
        if t == "stop" { break }
    }
    stopInput(); req.endAudio()
    DispatchQueue.global().asyncAfter(deadline: .now() + 1.5) { emit("final", last); quit() }
}
// 一次最多录 3 分钟
if !long { DispatchQueue.global().asyncAfter(deadline: .now() + 180) { stopInput(); req.endAudio() } }
RunLoop.main.run()
