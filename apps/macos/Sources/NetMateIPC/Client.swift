/*
 Rust 后台分帧 JSON IPC 的最小 Swift 客户端。

 每个帧由 4 字节大端长度前缀和紧随其后的 UTF-8 JSON 组成，长度上限为 2 MiB；
 先校验长度再分配缓冲区，避免异常对端诱导超大内存分配。普通命令每次新建
 一条短连接，完成请求/响应后立即关闭；`subscribe` 则保留一条 Unix socket，
 持续接收后台快照。

 如果 `agent.sock` 不存在，`request` 会启动与当前可执行文件同目录的
  `netmate-agent --background`，并在最多 5 秒内反复重连。这样从 Finder 直接
 打开 App 时，界面可以自行拉起后台，而不要求用户预先运行命令行。
*/
import Foundation
import Darwin
public enum IPCError: Error { case unavailable, invalidFrame, backend(String) }
public final class Client: @unchecked Sendable {
    private let socketDirectory:URL
    public init(directory:URL?=nil) { socketDirectory=directory ?? Self.directory }
    public static var directory: URL { if let value=ProcessInfo.processInfo.environment["NETMATE_DATA_DIR"] { return URL(fileURLWithPath:value) };return FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library/Application Support/NetMateNative") }
    private func connect() throws -> Int32 {
        let fd=socket(AF_UNIX,SOCK_STREAM,0);guard fd>=0 else {throw IPCError.unavailable};var noSigPipe:Int32=1;setsockopt(fd,SOL_SOCKET,SO_NOSIGPIPE,&noSigPipe,socklen_t(MemoryLayout<Int32>.size))
        var address=sockaddr_un();address.sun_len=UInt8(MemoryLayout<sockaddr_un>.size);address.sun_family=sa_family_t(AF_UNIX)
        let path=Array(socketDirectory.appendingPathComponent("agent.sock").path.utf8CString)
        guard path.count<=MemoryLayout.size(ofValue:address.sun_path) else {close(fd);throw IPCError.unavailable}
        withUnsafeMutableBytes(of:&address.sun_path){ destination in path.withUnsafeBytes{destination.copyBytes(from:$0)} }
        let result=withUnsafePointer(to:&address){ $0.withMemoryRebound(to:sockaddr.self,capacity:1){Darwin.connect(fd,$0,socklen_t(MemoryLayout<sockaddr_un>.size))} }
        guard result==0 else {close(fd);throw IPCError.unavailable};return fd
    }
    private func send(_ fd:Int32,_ bytes:Data) throws {try bytes.withUnsafeBytes{ buffer in var sent=0;while sent<bytes.count {let n=Darwin.send(fd,buffer.baseAddress!.advanced(by:sent),bytes.count-sent,0);guard n>0 else{throw IPCError.unavailable};sent+=n}}}
    private func read(_ fd:Int32,_ count:Int) throws -> Data {var data=Data(count:count);try data.withUnsafeMutableBytes{ buffer in var received=0;while received<count {let n=recv(fd,buffer.baseAddress!.advanced(by:received),count-received,0);guard n>0 else{throw IPCError.unavailable};received+=n}};return data}
    private func writeFrame(_ fd:Int32,_ command:[String:Any]) throws {let data=try JSONSerialization.data(withJSONObject:["version":1,"id":1,"command":command]);guard data.count<=2*1024*1024 else{throw IPCError.invalidFrame};var length=UInt32(data.count).bigEndian;try send(fd,Data(bytes:&length,count:4));try send(fd,data)}
    private func readFrame(_ fd:Int32) throws -> Any {let header=try read(fd,4);let size=header.reduce(UInt32(0)){($0<<8)|UInt32($1)};guard size>0 && size<=2*1024*1024 else{throw IPCError.invalidFrame};let data=try read(fd,Int(size));guard let response=try JSONSerialization.jsonObject(with:data) as? [String:Any],response["version"] as? Int==1 else{throw IPCError.invalidFrame};if let error=response["error"] as? String{throw IPCError.backend(error)};return response["result"] ?? NSNull()}
    public func request(_ op:String,_ args:Any?=nil) throws -> Any {
        var socketFD:Int32? = try? connect()
        if socketFD == nil {
            let executable=Bundle.main.executableURL!.deletingLastPathComponent().appendingPathComponent("netmate-agent")
            let process=Process();process.executableURL=executable;process.arguments=["--background"]
            var spawnError:String?
            do { try process.run() } catch { spawnError="\(error)" }
            for _ in 0..<50 {Thread.sleep(forTimeInterval:0.1);socketFD=try? connect();if socketFD != nil{break}}
            if socketFD == nil {
                // CI 会收集应用 stderr：把 socket 路径、子进程状态和同目录可执行文件
                // 一并输出，便于区分“后台未启动”“退出过早”和“打包漏文件”。
                let exists=FileManager.default.fileExists(atPath:executable.path)
                let siblings=(try? FileManager.default.contentsOfDirectory(atPath:executable.deletingLastPathComponent().path).joined(separator:",")) ?? "?"
                let fate=process.isRunning ? "running" : "exited \(process.terminationStatus) \(process.terminationReason.rawValue)"
                FileHandle.standardError.write(Data("netmate-agent socket missing at \(socketDirectory.path) after 5s; spawn=\(spawnError ?? "ok"); child=\(fate); executable exists=\(exists); MacOS dir=[\(siblings)]\n".utf8))
            }
        }
        guard let fd=socketFD else {throw IPCError.unavailable};defer{close(fd)};var timeout=timeval(tv_sec:30,tv_usec:0);setsockopt(fd,SOL_SOCKET,SO_RCVTIMEO,&timeout,socklen_t(MemoryLayout<timeval>.size));var command:[String:Any]=["op":op];if let args{command["args"]=args};try writeFrame(fd,command);return try readFrame(fd)}
    public func subscribe(_ receive:@escaping([String:Any])->Void) throws {let fd=try connect();defer{close(fd)};try writeFrame(fd,["op":"subscribe"]);while true{if let value=try readFrame(fd) as? [String:Any]{receive(value)}}}
}
