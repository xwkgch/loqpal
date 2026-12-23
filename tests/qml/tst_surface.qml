import QtQuick
import QtTest
import "../../qml/shared"

TestCase {
    name: "Companion"
    when: windowShown
    visible: true
    width: 360
    height: 168
    property double clock: 100000
    property var requests: []
    StatusSource {
        id: backend
        send: function(method, data, cb) {
            if (method === "GetCatalog") cb({catalogVersion:"c",models:[],frameworks:[],contexts:[]})
            else {testCase.requests.push(data); cb({ok:true,status:"deferred"})}
        }
    }
    StatusSource {
        id: delayed
        property var replies: []
        send: function(method, data, cb) {
            if (method === "GetCatalog") cb({catalogVersion:"c",models:[],frameworks:[],contexts:[]})
            else replies.push(cb)
        }
    }
    id: testCase
    PetSurface { id: surface; anchors.fill: parent; source: backend }
    PetStateMachine {
        id: pet
        connected: true
        enabled: false
        now: function(){return testCase.clock}
        scene: ({roles:{idle:["i"],sleep:["s"],busy:["b"],first:["f"],longBusy:["l"],error:["e"],start:["a"],slow:["z"],wake:["w"]},
            actions:{i:{},s:{},b:{},f:{},l:{},e:{},a:{},z:{},w:{}}})
    }
    function test_phases() {
        pet.snapshot = {phase:"starting"}
        compare(pet.action,"a")
        clock += 46000
        pet.evaluate()
        compare(pet.action,"z")
        pet.snapshot = {phase:"ready",busy:true}
        compare(pet.action,"f")
        clock += 5000
        pet.evaluate()
        compare(pet.action,"b")
        clock += 120000
        pet.evaluate()
        compare(pet.action,"l")
        pet.snapshot = {phase:"failed"}
        compare(pet.action,"e")
    }
    function test_sleep_button() {
        const button = findChild(surface, "sleep")
        verify(button !== null)
        const item = findChild(surface, "sleepCheckpoint")
        verify(item !== null)
        const menu = findChild(surface, "sleepMenu")
        verify(menu !== null)
        // Basalt ready: left click unloads the engine; the checkpoint item is offered.
        backend.receive({schema:2,epoch:"one",seq:1,revision:7,catalogVersion:"c",phase:"ready",
            running:{framework:"basalt",alias:"m",model:"m",maxContext:262144,context:"1M"}})
        verify(button.enabled)
        verify(button.iconSource.toString().endsWith("unload.svg"))
        verify(item.iconSource.toString().endsWith("sleep.svg"))
        compare(button.filled,true)
        compare(item.enabled,true)
        compare(findChild(surface,"more").filled,true)
        mouseClick(button)
        compare(requests.length,1)
        compare(requests[0].command,"unload")
        // Right click opens the menu; closing it leaves the button clickable.
        mouseClick(button,button.width/2,button.height/2,Qt.RightButton)
        verify(menu.visible)
        menu.close()
        // Strata has no checkpoint sleep: the menu item stays greyed out.
        backend.receive({schema:2,epoch:"one",seq:2,revision:8,catalogVersion:"c",phase:"ready",
            running:{framework:"strata",alias:"m",model:"m",maxContext:262144,context:"512K"}})
        compare(item.enabled,false)
        // Sleeping: left click wakes; the release item is greyed out.
        backend.receive({schema:2,epoch:"one",seq:3,revision:9,catalogVersion:"c",phase:"asleep",
            running:{framework:"basalt",alias:"m",model:"m",maxContext:262144,context:"1M",sleepKind:"checkpoint"}})
        verify(button.enabled)
        compare(item.enabled,false)
        verify(surface.statusLine(true).includes("已睡眠"))
        mouseClick(button)
        compare(requests.length,2)
        compare(requests[1].command,"wake")
        // While the engine restores, the status text tracks the waking phase.
        backend.receive({schema:2,epoch:"one",seq:4,revision:10,catalogVersion:"c",phase:"waking",
            running:{framework:"basalt",alias:"m",model:"m",maxContext:262144,context:"1M"}})
        verify(surface.statusLine(true).includes("唤醒中"))
        pet.snapshot = {phase:"waking"}
        compare(pet.action,"a")
        // A process-level release reads hibernate, not sleep.
        backend.receive({schema:2,epoch:"one",seq:5,revision:11,catalogVersion:"c",phase:"asleep",
            running:{framework:"strata",alias:"m",model:"m",maxContext:262144,context:"512K",sleepKind:"process"}})
        verify(surface.statusLine(true).includes("已休眠"))
        backend.receive({schema:2,epoch:"one",seq:6,revision:12,catalogVersion:"c",phase:"stopped"})
        compare(button.enabled,false)
        compare(button.filled,false)
        requests = []
    }
    function test_sleep_phase() {
        pet.snapshot = {phase:"asleep"}
        compare(pet.action,"s")
        pet.click()
        compare(pet.action,"w")
        pet.snapshot = {phase:"ready"}
        compare(pet.action,"w")
    }
    function test_status() {
        // Seqs stay above test_sleep_button's so the guard semantics under test
        // (a lower seq is ignored) still hold on the shared backend.
        backend.receive({schema:2,epoch:"one",seq:10,revision:5,catalogVersion:"c",phase:"stopped"})
        backend.receive({schema:2,epoch:"one",seq:9,revision:2,catalogVersion:"c",phase:"failed"})
        compare(backend.phase,"stopped")
        compare(requests.length,0)
        backend.submit("use","context","256K",true,false)
        compare(requests.length,1)
        compare(requests[0].expectedRevision,5)
        compare(requests[0].policy,"next")
        backend.disconnected()
        backend.submit("on")
        compare(requests.length,1)
    }
    function test_stop_supersedes_late_callbacks() {
        delayed.receive({schema:2,epoch:"one",seq:1,revision:3,catalogVersion:"c",phase:"ready"})
        delayed.submit("use","model","model-b")
        delayed.submit("off")
        compare(delayed.replies.length,2)
        delayed.replies[1]({ok:true,status:"accepted",operationId:"stop"})
        delayed.replies[0]({ok:true,status:"accepted",operationId:"switch"})
        compare(delayed.operationId,"stop")
        delayed.receive({schema:2,epoch:"one",seq:2,revision:5,catalogVersion:"c",phase:"stopping"})
        delayed.replies[2](null)
        compare(delayed.operationId,"stop")
        delayed.receive({schema:2,epoch:"two",seq:1,revision:6,catalogVersion:"c",phase:"stopped"})
        delayed.replies[3]({ok:true,status:"applied"})
        compare(delayed.operationId,"")
        compare(delayed.message,"已生效")
    }
}
