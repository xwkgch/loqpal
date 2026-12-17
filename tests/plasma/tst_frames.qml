import QtQuick
import QtTest
import "ui"
import "ui/shared"
import "scene.js" as Cache

TestCase {
    name: "InstalledFrames"
    when: windowShown
    visible: true
    width: 360
    height: 168

    PlasmaSource {
        id: backend
        poll.running: false
        send: function(method, data, cb) {
            if (method === "GetCatalog") cb({catalogVersion:"c", models:[], frameworks:[], contexts:[]})
            else if (method === "GetScene") cb(Cache.manifest)
        }
    }
    PetSurface { id: surface; anchors.fill: parent; source: backend }

    function test_replies() {
        compare(backend.decode('{"seq":1}').seq, 1)
        compare(backend.decode([{value:'{"seq":2}'}]).seq, 2)
        compare(backend.decode({value:['{"seq":3}']}).seq, 3)
        compare(backend.decode("invalid"), null)
    }

    function test_animation() {
        Cache.manifest.root = Qt.resolvedUrl("frames/").toString()
        const scene = Cache.manifest
        const state = {schema:2, epoch:"desktop", catalogVersion:"c", sceneVersion:scene.version}
        const avatar = findChild(surface, "avatar")
        verify(avatar !== null)
        backend.receive(Object.assign({}, state, { seq:1, phase:"stopped"}))
        tryCompare(avatar,"available",true)
        tryCompare(avatar,"activeId",scene.roles.sleep[0])
        tryVerify(() => avatar.width > 0 && avatar.lastFrame > 1)
        mouseClick(avatar, avatar.width / 2, avatar.height / 2)
        tryCompare(avatar,"activeId",scene.roles.wake[0])
        backend.receive(Object.assign({}, state, { seq:2, phase:"starting"}))
        tryCompare(avatar,"activeId",scene.roles.start[0])
        backend.receive(Object.assign({}, state, { seq:3, phase:"ready", busy:true}))
        tryCompare(avatar,"activeId",scene.roles.first[0])
        surface.reducedMotion = true
        tryCompare(avatar,"lastFrame",1)
        wait(250)
        compare(avatar.lastFrame,1)
        backend.disconnected()
        tryCompare(avatar,"activeId",scene.roles.error[0])
        tryCompare(avatar,"lastFrame",1)
    }
}
