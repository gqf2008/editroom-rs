import CoreAudio
import Foundation

func propAddr(_ sel: AudioObjectPropertySelector, _ scope: AudioObjectPropertyScope = kAudioObjectPropertyScopeGlobal) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress(mSelector: sel, mScope: scope, mElement: kAudioObjectPropertyElementMain)
}
func deviceName(_ id: AudioDeviceID) -> String {
    var addr = propAddr(kAudioObjectPropertyName)
    var cfName: CFString = "" as CFString
    var size = UInt32(MemoryLayout<CFString>.size)
    let status = withUnsafeMutablePointer(to: &cfName) { ptr in
        AudioObjectGetPropertyData(id, &addr, 0, nil, &size, ptr)
    }
    if status != noErr { return "<err \(status)>" }
    return cfName as String
}
func outputChannels(_ id: AudioDeviceID) -> Int {
    var addr = propAddr(kAudioDevicePropertyStreamConfiguration, kAudioObjectPropertyScopeOutput)
    var size: UInt32 = 0
    guard AudioObjectGetPropertyDataSize(id, &addr, 0, nil, &size) == noErr, size > 0 else { return 0 }
    let buf = UnsafeMutableRawPointer.allocate(byteCount: Int(size), alignment: MemoryLayout<AudioBufferList>.alignment)
    defer { buf.deallocate() }
    guard AudioObjectGetPropertyData(id, &addr, 0, nil, &size, buf) == noErr else { return 0 }
    let abl = UnsafeMutableAudioBufferListPointer(buf.assumingMemoryBound(to: AudioBufferList.self))
    return abl.reduce(0) { $0 + Int($1.mNumberChannels) }
}
func allDevices() -> [AudioDeviceID] {
    var addr = propAddr(kAudioHardwarePropertyDevices)
    var size: UInt32 = 0
    guard AudioObjectGetPropertyDataSize(AudioObjectID(kAudioObjectSystemObject), &addr, 0, nil, &size) == noErr else { return [] }
    let n = Int(size) / MemoryLayout<AudioDeviceID>.size
    var ids = [AudioDeviceID](repeating: 0, count: n)
    guard AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &addr, 0, nil, &size, &ids) == noErr else { return [] }
    return ids
}
func defaultOutput() -> AudioDeviceID {
    var addr = propAddr(kAudioHardwarePropertyDefaultOutputDevice)
    var id: AudioDeviceID = 0
    var size = UInt32(MemoryLayout<AudioDeviceID>.size)
    _ = AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &addr, 0, nil, &size, &id)
    return id
}
func systemOutput() -> AudioDeviceID {
    var addr = propAddr(kAudioHardwarePropertyDefaultSystemOutputDevice)
    var id: AudioDeviceID = 0
    var size = UInt32(MemoryLayout<AudioDeviceID>.size)
    _ = AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &addr, 0, nil, &size, &id)
    return id
}
func setDefaultOutput(_ id: AudioDeviceID) -> OSStatus {
    var addr = propAddr(kAudioHardwarePropertyDefaultOutputDevice)
    var d = id
    return AudioObjectSetPropertyData(AudioObjectID(kAudioObjectSystemObject), &addr, 0, nil, UInt32(MemoryLayout<AudioDeviceID>.size), &d)
}
func setSystemOutput(_ id: AudioDeviceID) -> OSStatus {
    var addr = propAddr(kAudioHardwarePropertyDefaultSystemOutputDevice)
    var d = id
    return AudioObjectSetPropertyData(AudioObjectID(kAudioObjectSystemObject), &addr, 0, nil, UInt32(MemoryLayout<AudioDeviceID>.size), &d)
}

let args = CommandLine.arguments
if args.count >= 3 && args[1] == "set" {
    let want = args[2]
    guard let target = allDevices().first(where: { deviceName($0) == want }) else {
        FileHandle.standardError.write("no such device: \(want)\n".data(using: .utf8)!)
        exit(2)
    }
    let st = setDefaultOutput(target)
    let st2 = setSystemOutput(target)
    print("set default output -> \(want) id=\(target) status=\(st)/\(st2)")
    exit(st == noErr ? 0 : 1)
}
let def = defaultOutput()
let sysdef = systemOutput()
print("defaultOutput=\(def) \(deviceName(def))")
print("systemOutput=\(sysdef) \(deviceName(sysdef))")
for id in allDevices() {
    let ch = outputChannels(id)
    let mark = id == def ? " [default-output]" : (id == sysdef ? " [system-output]" : "")
    print("id=\(id) outCh=\(ch) \(deviceName(id))\(mark)")
}
