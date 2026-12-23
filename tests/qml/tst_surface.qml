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
        backend.receive({schema:2,epoch:"one",seq:1,revision:7,catalogVersion:"c",phase:"ready"})
        verify(button.enabled)
        compare(button.text,"☾")
        mouseClick(button)
        compare(requests.length,1)
        compare(requests[0].command,"sleep")
        backend.receive({schema:2,epoch:"one",seq:2,revision:8,catalogVersion:"c",phase:"asleep"})
        verify(button.enabled)
        compare(button.text,"☀\uFE0E")
        mouseClick(button)
        compare(requests.length,2)
        compare(requests[1].command,"wake")
        backend.receive({schema:2,epoch:"one",seq:3,revision:9,catalogVersion:"c",phase:"stopped"})
        compare(button.enabled,false)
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
        backend.receive({schema:2,epoch:"one",seq:4,revision:5,catalogVersion:"c",phase:"stopped"})
        backend.receive({schema:2,epoch:"one",seq:3,revision:2,catalogVersion:"c",phase:"failed"})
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
