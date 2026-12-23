import QtQuick

QtObject {
    id: source
    property var snapshot: null
    property var catalog: null
    property var scene: null
    property bool connected: false
    property bool submitting: false
    property string message: ""
    property Timer clearNote: Timer {
        interval: 6000
        onTriggered: if (!source.changing) source.message = ""
    }
    property string operationId: ""
    property var send
    property int generation: 0
    property int submitToken: 0
    property bool loadingCatalog: false
    property bool loadingScene: false
    property bool checking: false
    readonly property bool ready: connected && catalog?.catalogVersion === snapshot?.catalogVersion
    readonly property string phase: connected ? snapshot?.phase ?? "unknown" : "offline"
    readonly property var selected: snapshot?.selected
    readonly property bool changing: submitting || !!snapshot?.operation || !!operationId
    readonly property string phaseLabel: ({
        offline:"后端失联",stopped:"休息中",starting:"加载中",stopping:"停止中",ready:"运行中",
        asleep:"已睡眠",waking:"唤醒中",sleeping:"睡眠中",hibernating:"休眠中",conflict:"端口冲突",unknown:"状态未知",failed:"启动失败",unhealthy:"服务异常"
    })[phase] || phase

    function disconnected() {
        generation++
        connected = false
        if (submitting) message = "连接中断，操作结果未知"
        submitting = loadingCatalog = loadingScene = checking = false
        catalog = null
        if (operationId) message = "连接中断，正在确认操作结果"
    }
    function receive(v) {
        if (!v || v.schema !== 2 || !v.epoch) {disconnected(); return}
        if (snapshot?.epoch === v.epoch && snapshot.seq > v.seq) return
        if (snapshot?.epoch !== v.epoch) {
            generation++
            submitting = loadingScene = loadingCatalog = checking = false
            catalog = null
        }
        const gen = generation
        snapshot = v
        connected = true
        if (!loadingCatalog && catalog?.catalogVersion !== v.catalogVersion) {
            loadingCatalog = true
            send("GetCatalog",null,reply => {
                if (gen !== generation) return
                loadingCatalog = false
                if (reply?.catalogVersion === snapshot.catalogVersion) catalog = reply
            })
        }
        if (!v.sceneVersion) scene = null
        else if (!loadingScene && scene?.version !== v.sceneVersion) {
            loadingScene = true
            send("GetScene",null,reply => {
                if (gen !== generation) return
                loadingScene = false
                if (reply?.version === snapshot.sceneVersion) scene = reply
            })
        }
        if (operationId && !checking) {
            const expected = operationId
            checking = true
            send("GetOperation",expected,r => {
                if (gen !== generation) return
                checking = false
                if (!submitting && expected === operationId && r && r.status !== "accepted") result(r)
            })
        }
    }
    function result(reply) {
        clearNote.restart()
        submitting = false
        operationId = reply?.status === "accepted" ? reply.operationId : ""
        if (!reply?.ok) message = reply?.code || "操作结果未知，请刷新状态"
        else message = ({accepted:"已受理",applied:"已生效",deferred:"已保存，下次启动生效",unchanged:"没有变化"})[reply.status] || ""
    }
    function submit(command,kind,id,next,interrupt) {
        if (!ready || (changing && command !== "off")) return
        const gen = generation
        let request = {requestId:"qml-" + Date.now() + "-" + Math.floor(Math.random()*100000000),
            expectedRevision:snapshot.revision, command:command,interrupt:!!interrupt}
        if (command === "use") {
            request.kind = kind
            request.id = id
            request.policy = next ? "next" : "if-running"
        }
        const token = ++submitToken
        submitting = true
        message = "正在提交"
        send("Submit",request,r => {
            if (gen === generation && token === submitToken) result(r)
        })
    }
}
