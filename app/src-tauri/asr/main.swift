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

var args = Array(CommandLine.arguments.dropFirst())
// --file <音频>：不录麦克风，把一段录好的音频（手机传来的）转成字，只出一行 final 或 error
var audioFile: String? = nil
if args.first == "--file", args.count > 1 { audioFile = args[1]; args = Array(args.dropFirst(2)) }
let locale = args.first ?? "zh-CN"
// 后面的参数是这个任务里常出现的词（文件名、函数名、产品名），交给识别器当提示，专有名词认得更准
let hints = Array(args.dropFirst().prefix(100))
let sem = DispatchSemaphore(value: 0)
var speechOK = false
SFSpeechRecognizer.requestAuthorization { st in speechOK = st == .authorized; sem.signal() }
sem.wait()
if !speechOK { fail("没有语音识别权限：系统设置 → 隐私与安全性 → 语音识别 里打开 YOLO ADE") }
if let f = audioFile {
    guard let fr = SFSpeechRecognizer(locale: Locale(identifier: locale)), fr.isAvailable else { fail("这台电脑的语音识别现在用不了") }
    let freq = SFSpeechURLRecognitionRequest(url: URL(fileURLWithPath: f))
    freq.shouldReportPartialResults = false
    if fr.supportsOnDeviceRecognition { freq.requiresOnDeviceRecognition = true }
    if #available(macOS 13, *) { freq.addsPunctuation = true }
    if !hints.isEmpty { freq.contextualStrings = hints }
    var heard = ""
    let ftask = fr.recognitionTask(with: freq) { result, error in
        if let r = result {
            heard = r.bestTranscription.formattedString
            if r.isFinal { emit("final", heard); exit(0) }
        }
        // 没说话也会报错：有字就当结果，没字就是空
        if error != nil { emit("final", heard); exit(0) }
    }
    DispatchQueue.global().asyncAfter(deadline: .now() + 90) { ftask.cancel(); emit("final", heard); exit(0) }
    RunLoop.main.run()
}
var micOK = false
AVCaptureDevice.requestAccess(for: .audio) { ok in micOK = ok; sem.signal() }
sem.wait()
if !micOK { fail("没有麦克风权限：系统设置 → 隐私与安全性 → 麦克风 里打开 YOLO ADE") }

guard let rec = SFSpeechRecognizer(locale: Locale(identifier: locale)), rec.isAvailable else { fail("这台电脑的语音识别现在用不了") }
let req = SFSpeechAudioBufferRecognitionRequest()
req.shouldReportPartialResults = true
if rec.supportsOnDeviceRecognition { req.requiresOnDeviceRecognition = true }
if #available(macOS 13, *) { req.addsPunctuation = true }
if !hints.isEmpty { req.contextualStrings = hints }

let engine = AVAudioEngine()
let input = engine.inputNode
let fmt = input.outputFormat(forBus: 0)
if fmt.sampleRate == 0 { fail("找不到麦克风") }
// 音量（给页面画波形）：每 60 毫秒报一次 0~1
var lastLevel = Date.distantPast
input.installTap(onBus: 0, bufferSize: 1024, format: fmt) { buf, _ in
    req.append(buf)
    guard Date().timeIntervalSince(lastLevel) > 0.06, let ch = buf.floatChannelData?[0] else { return }
    lastLevel = Date()
    let n = Int(buf.frameLength)
    var sum: Float = 0
    for i in 0..<n { sum += ch[i] * ch[i] }
    let rms = n > 0 ? sqrt(sum / Float(n)) : 0
    let db = 20 * log10(max(rms, 1e-6))          // 大约 -60（安静）到 0（很响）
    emit("level", Double(max(0, min(1, (db + 55) / 45))))
}
engine.prepare()
do { try engine.start() } catch { fail("麦克风打不开：\(error.localizedDescription)") }
emit("ready", true)

// 识别器停顿一下就重新开始一段（结果从头来、前面的字没了）：前面几段攒在 said 里，接在一起往外报
var said = ""
var cur = ""
var last = ""
var done = false
func joined() -> String { said + cur }
// 新结果是不是另起了一段：比上一次短一截、开头也对不上（同一段里改字是开头相同、长度差不多）
func restarted(_ old: String, _ new: String) -> Bool {
    guard old.count >= 3, !new.isEmpty else { return false }
    if new.count >= old.count - 1 { return false }
    let head = min(2, new.count)
    return !old.hasPrefix(String(new.prefix(head)))
}
let task = rec.recognitionTask(with: req) { result, error in
    if let r = result {
        let t = r.bestTranscription.formattedString
        if restarted(cur, t) {
            said += cur
            if let c = said.last, !"。？！，,.!?".contains(c) { said += "，" }
        }
        cur = t
        last = joined()
        if r.isFinal { emit("final", last); done = true; exit(0) }
        emit("partial", last)
    }
    if error != nil, !done {
        // 没说话就停了也会报错：有字就当结果，没字就算空
        emit("final", last); exit(0)
    }
}

// 读标准输入：stop → 停录、等结果（最多 1.5 秒）；cancel → 直接走
DispatchQueue.global().async {
    while let line = readLine() {
        let t = line.trimmingCharacters(in: .whitespaces)
        if t == "cancel" { task.cancel(); exit(0) }
        if t == "stop" { break }
    }
    engine.stop(); input.removeTap(onBus: 0); req.endAudio()
    DispatchQueue.global().asyncAfter(deadline: .now() + 1.5) { emit("final", last); exit(0) }
}
// 一次最多录 3 分钟
DispatchQueue.global().asyncAfter(deadline: .now() + 180) { engine.stop(); req.endAudio() }
RunLoop.main.run()
