pragma Singleton
pragma ComponentBehavior: Bound
import QtQuick
import Quickshell.Io
import "../shared"

StatusSource {
    id: backend
    property string binary: "loqpal"
    property int retryMs: 1000
    property Timer reconnect: Timer {
        interval: backend.retryMs
        onTriggered: {
            backend.retryMs = Math.min(30000,backend.retryMs*2)
            backend.watcher.running = true
        }
    }
    property Process watcher: Process {
        command: [backend.binary,"watch","--jsonl"]
        running: true
        stdout: SplitParser {
            onRead: data => {
                try {
                    backend.receive(JSON.parse(data))
                    backend.retryMs = 1000
                } catch(e) {backend.disconnected()}
            }
        }
        onRunningChanged: {
            if (!running) {
                backend.disconnected()
                backend.reconnect.restart()
            }
        }
    }
    function refresh() {
        const gen = generation
        send("GetSnapshot",null,reply => {
            if (gen === generation && reply) receive(reply)
        })
    }
    property Component callComponent: Component {
        Process {
            id: proc
            required property var callback
            property var reply: null
            stdout: SplitParser {
                onRead: data => {
                    try {proc.reply = JSON.parse(data)} catch(e) {proc.reply = null}
                }
            }
            onExited: {
                callback(reply)
                destroy()
            }
        }
    }
    send: function(method,data,cb) {
        let args = [binary,"--json"]
        if (method === "GetSnapshot") args.push("status")
        else if (method === "GetCatalog") args.push("list")
        else if (method === "GetScene") args.push("scene")
        else if (method === "GetOperation") args.push("op",data)
        else if (method === "Submit") {
            args.push("--no-wait","--request-id",data.requestId,"--expected-revision",String(data.expectedRevision),data.command)
            if (data.command === "use") args.push(data.kind,data.id)
            if (data.policy === "next") args.push("--next")
            if (data.interrupt) args.push("--interrupt")
        } else {cb(null);return}
        const proc = callComponent.createObject(backend,{command:args,callback:cb})
        proc.running = true
    }
}
