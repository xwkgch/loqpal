import QtQuick
import QtTest
import "../../qml/shared"

TestCase {
    id: suite
    name: "Player"
    when: windowShown
    width: 200; height: 300
    visible: true

    FramePlayer {
        id: player
        anchors.fill: parent
        reducedMotion: true
        action: "ok"
        scene: ({root:Qt.resolvedUrl("frames/").toString(),actions:{ok:{count:2,frameMs:100}},roles:{idle:["ok"]}})
    }
    function test_switch() {
        tryCompare(player,"available",true)
        compare(player.lastFrame,1)
        verify(player.front.source.toString().endsWith("001.png"))
        player.action = "unavailable"
        tryCompare(player,"lastFrame",1)
        compare(player.activeId,"ok")
        player.reducedMotion = false
        tryCompare(player,"lastFrame",2)
        player.scene = null
        tryCompare(player,"available",false)
    }
}
