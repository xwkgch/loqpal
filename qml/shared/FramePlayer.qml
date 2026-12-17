import QtQuick

Item {
    id: player
    property var scene: null
    property string action: ""
    property bool reducedMotion: false
    property int generation: 0
    property real started: 0
    property real clockMs: 0
    property var bad: ({})
    property string activeId: ""
    property var front: null
    property var pending: null
    property int lastFrame: 0
    readonly property bool available: !!front
    readonly property var frames: scene?.actions?.[activeId] ?? null

    function resetVersion() {
        bad = {}
        restart()
    }
    function restart() {
        generation++
        if (pending) {
            const previous = pending
            pending = null
            previous.source = ""
        }
        const fallback = scene?.roles?.idle?.[0] ?? ""
        activeId = scene?.actions?.[action] && !bad[action] ? action : fallback
        if (!scene?.actions?.[activeId] || bad[activeId]) {
            activeId = ""
            front = null
            return
        }
        lastFrame = 0
        started = clockMs
        Qt.callLater(step)
    }
    function step() {
        if (!visible || pending || !frames || !scene?.root || frames.count < 1 || frames.frameMs < 1) return
        const idx = reducedMotion ? 1 : 1 + Math.floor((clockMs - started) / frames.frameMs) % frames.count
        if (lastFrame === idx) return
        const back = front === first ? second : first
        back.generation = generation
        back.index = idx
        pending = back
        back.source = scene.root + encodeURIComponent(activeId) + "/" + String(idx).padStart(3,"0") + ".png"
        settle(back)
    }
    function settle(image) {
        if (image !== pending || image.generation !== generation) return
        if (image.status === Image.Ready) {
            pending = null
            front = image
            lastFrame = image.index
        } else if (image.status === Image.Error) {
            pending = null
            bad[activeId] = true
            restart()
        }
    }
    component Layer: Image {
        required property var playerRef
        property int generation: -1
        property int index: 0
        anchors.fill: parent
        fillMode: Image.PreserveAspectFit
        cache: false
        asynchronous: true
        visible: playerRef.front === this
        onStatusChanged: playerRef.settle(this)
    }
    Layer {id: first; playerRef: player}
    Layer {id: second; playerRef: player}
    FrameAnimation {
        running: player.visible && !player.reducedMotion && player.frames !== null
        onTriggered: {
            player.clockMs += Math.min(500,frameTime * 1000)
            player.step()
        }
    }
    onActionChanged: restart()
    onSceneChanged: resetVersion()
    onReducedMotionChanged: restart()
    onVisibleChanged: if (visible) restart()
    Component.onCompleted: restart()
}
