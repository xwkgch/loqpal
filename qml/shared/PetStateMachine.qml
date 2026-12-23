import QtQuick

QtObject {
    id: machine
    property var snapshot: null
    property var scene: null
    property bool connected: false
    property bool enabled: true
    property string action: ""
    property string previous: ""
    property real entered: 0
    property real busySince: -1
    property bool low: false
    property real clickUntil: 0
    property string clickAction: ""
    property real idleUntil: 0
    property bool celebrate: false
    property bool bow: false
    property bool yawn: false
    property var random: Math.random
    property var now: function() {return Date.now()}
    property Timer tick: Timer {
        interval: 250
        running: machine.enabled && !!machine.scene
        repeat: true
        onTriggered: machine.evaluate()
    }

    function valid(list) {
        return (list || []).filter(id => !!scene?.actions?.[id])
    }
    function choose(list) {
        let ids = valid(list)
        if (ids.length > 1) ids = ids.filter(id => id !== action)
        return ids[Math.floor(random() * ids.length)] || ""
    }
    function role(key, index) {
        const ids = valid(scene?.roles?.[key])
        return ids[(index || 0) % ids.length] || scene?.roles?.idle?.[0] || ""
    }
    function idle(at) {
        const day = new Date(at)
        const key = day.getFullYear() + "-" + String(day.getMonth()+1).padStart(2,"0") + "-" + String(day.getDate()).padStart(2,"0")
        for (let s of scene?.seasons || []) {
            if (s.start <= key && key <= s.end && valid(s.ids).length) return choose(s.ids)
        }
        const minute = day.getHours() * 60 + day.getMinutes()
        for (let slot of scene?.slots || []) {
            if (slot.start <= minute && minute < slot.end && valid(slot.ids).length) return choose(slot.ids)
        }
        const pools = (scene?.pools || []).filter(p => valid(p.ids).length)
        let pick = random() * pools.reduce((acc,p) => acc + p.weight,0)
        for (let p of pools) {
            pick -= p.weight
            if (pick < 0) return choose(p.ids)
        }
        return role("idle")
    }
    function click() {
        if (!connected || !["stopped","ready","asleep"].includes(previous)) return
        clickUntil = now() + 3400
        clickAction = previous === "ready" ? choose(scene?.roles?.click) : role("wake")
        evaluate()
    }
    function evaluate() {
        const t = now()
        const phase = connected ? snapshot?.phase || "unknown" : "offline"
        if (t < entered || phase !== previous) {
            celebrate = (previous === "starting" || previous === "asleep") && phase === "ready"
            bow = celebrate && random() < 0.05 && valid(scene?.roles?.bow).length > 0
            yawn = previous !== "" && previous !== "offline" && phase === "stopped"
            previous = phase
            entered = t
            busySince = -1
            idleUntil = clickUntil = 0
            low = false
        }
        const elapsed = t - entered
        if (phase === "stopping") {action = role("yawn"); return}
        if (phase === "stopped") {
            action = t < clickUntil ? clickAction : role(yawn && elapsed < 8000 ? "yawn":"sleep")
            return
        }
        if (phase === "starting") {
            action = elapsed < 45000 ? role("start") : role("slow", Math.floor((elapsed - 45000)/8000))
            return
        }
        if (phase === "waking" || phase === "sleeping" || phase === "hibernating") {
            action = elapsed < 45000 ? role("start") : role("slow", Math.floor((elapsed - 45000)/8000))
            return
        }
        if (phase === "asleep") {
            action = t < clickUntil ? clickAction : role("sleep")
            return
        }
        if (phase !== "ready") {action = role("error"); return}
        const avail = snapshot?.resources?.memAvailKiB
        low = typeof avail === "number" && avail < (low ? 2 : 1.5) * 1048576
        if (snapshot.busy === true) {
            if (busySince < 0) busySince = t
        } else busySince = -1
        if (low || busySince >= 0) {
            celebrate = false
            idleUntil = clickUntil = 0
            if (low) action = role("low")
            else if (t - busySince < 4000) action = role("first")
            else action = role(t - busySince > 120000 ? "longBusy" : "busy")
        } else if (celebrate && elapsed < 6000) {
            action = role(elapsed < 2500 ? "wake":"celebrate")
        } else if (bow && celebrate && elapsed < 8500) {
            action = role("bow")
        } else if (clickUntil > t) {
            action = clickAction
            idleUntil = 0
        } else if (t >= idleUntil) {
            action = idle(t)
            idleUntil = t + 10000
        }
    }
    onSnapshotChanged: evaluate()
    onConnectedChanged: evaluate()
    onSceneChanged: {idleUntil = 0; evaluate()}
    Component.onCompleted: evaluate()
}
