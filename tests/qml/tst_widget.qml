import QtQuick
import QtTest
import "../../qml/shared"

TestCase {
    id: test
    name: "WidgetLayout"
    when: windowShown
    visible: true
    width: 352
    height: 176

    property var requests: []
    readonly property var catalog: ({
        catalogVersion: "c",
        frameworks: [{id:"a", label:"Basalt"}, {id:"b", label:"Strata"}],
        models: [
            {id:"a1", framework:"a", label:"Basalt One", contexts:["1M"]},
            {id:"b1", framework:"b", label:"Strata One", contexts:["256K","512K"]},
            {id:"b2", framework:"b", label:"Strata Two", contexts:["256K"]}
        ],
        contexts: ["128K","256K","512K","1M"].map(id => ({id, label:id}))
    })
    StatusSource {
        id: backend
        send: function(method, data, callback) {
            if (method === "GetCatalog") callback(test.catalog)
            else if (method === "Submit") {
                test.requests.push(data)
                callback({ok:true, status:"deferred"})
            } else test.fail("Unexpected call " + method)
        }
    }
    PetSurface {id: surface; source: backend; anchors.fill: parent}
    function update(seq, extra) {
        backend.receive(Object.assign({
            schema:2, epoch:"test", seq, revision:seq, catalogVersion:"c",
            selected:{framework:"b", model:"b1", context:"512K"},
            phase:"ready", busy:true,
            metrics:{gpus:[{utilization:87,usedMiB:21299,totalMiB:32768}],decodeTokS:32.6,prefillTokS:420},
            resources:{memTotalKiB:100663296,memAvailKiB:23488102}
        },extra))
    }
    function init() {
        requests = []
        backend.snapshot = null
        backend.disconnected()
        update(1,{})
        waitForRendering(surface)
    }
    function test_controls() {
        const framework = findChild(surface,"frameworkChoice")
        const model = findChild(surface,"modelChoice")
        compare(framework.displayText, "Strata")
        compare(model.contentItem.text, "Model")
        compare(model.count, 2)
        compare(findChild(surface,"contextChoice"), null)
        compare(findChild(surface,"modelName").text, "Strata One")
        compare(findChild(surface,"resources").text, "512K · GPU 87% · 显存 20.8/32G · 内存 73.6/96G")
        verify(findChild(surface,"statusLine").text.endsWith("解码 32.6 · 预填 420 tok/s"))
        compare(requests.length,0)
        model.activated(0)
        compare(requests.length,0)
        model.activated(1)
        compare(requests.length,1)
        compare(requests[0].id,"b2")
        compare(requests[0].policy,"if-running")
        compare(model.currentIndex,0)
        update(2,{selected:{framework:"a",model:"a1",context:"1M"}})
        compare(framework.displayText,"Basalt")
        compare(model.count,1)
        compare(surface.contexts.length,1)
        compare(requests.length,1)
    }
    function test_menu() {
        const menu = findChild(surface,"gearMenu")
        verify(menu !== null)
        mouseClick(findChild(surface,"more"))
        tryCompare(menu,"opened",true)
        compare(menu.count,4)
        compare(menu.itemAt(0).objectName,"viewLog")
        compare(menu.itemAt(1).objectName,"context-256K")
        compare(menu.itemAt(2).objectName,"context-512K")
        compare(menu.itemAt(3).objectName,"refresh")
        verify(menu.itemAt(2).text.endsWith("✓"))
        update(2,{})
        mouseClick(menu.itemAt(1))
        tryCompare(menu,"opened",false)
        compare(requests.length,1)
        compare(requests[0].expectedRevision,2)
        compare(requests[0].kind,"context")
        compare(requests[0].id,"256K")
    }
    function test_pending() {
        update(2,{running:{model:"a1",context:"1M"},pendingApply:true})
        compare(findChild(surface,"frameworkChoice").displayText,"Strata")
        compare(surface.displayedModel,"Basalt One")
        compare(surface.context,"1M")
        verify(findChild(surface,"statusLine").text.includes("下次启动"))
        update(3,{metrics:null,resources:null,busy:null})
        verify(findChild(surface,"resources").text.includes("GPU —%"))
        verify(!findChild(surface,"statusLine").text.includes("空闲"))
        backend.disconnected()
        verify(!findChild(surface,"power").enabled)
        verify(!findChild(surface,"frameworkChoice").enabled)
        compare(requests.length,0)
    }
}
