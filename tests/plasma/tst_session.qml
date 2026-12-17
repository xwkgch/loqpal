import QtQuick
import QtTest
import "ui"
import "ui/shared"

TestCase {
    name: "PlasmaSession"
    when: windowShown
    visible: true
    width: 352
    height: 176

    PlasmaSource { id: backend }
    PetSurface { id: surface; anchors.fill: parent; source: backend }

    function activate(kind, value) {
        const choice = findChild(surface,kind + "Choice")
        verify(choice !== null && choice.enabled)
        const index = choice.model.findIndex(item => item.id === value)
        verify(index >= 0)
        choice.activated(index)
        tryVerify(() => backend.selected?.[kind] === value && !backend.changing, 10000)
        compare(backend.phase,"stopped")
        compare(backend.snapshot.running,null)
    }

    function test_controller() {
        tryVerify(() => backend.ready, 10000)
        compare(backend.phase,"stopped")
        compare(backend.selected.framework,"basalt")
        const avatar = findChild(surface,"avatar")
        tryVerify(() => avatar.available && avatar.lastFrame > 1, 10000)
        activate("framework","strata")
        compare(backend.selected.context,"512K")
        compare(surface.contexts.length,2)
        verify(!surface.contexts.some(item => item.id === "128K"))
        const gear = findChild(surface,"more")
        const menu = findChild(surface,"gearMenu")
        mouseClick(gear)
        tryCompare(menu,"opened",true)
        compare(menu.count,4)
        compare(menu.itemAt(1).objectName,"context-256K")
        compare(menu.itemAt(2).objectName,"context-512K")
        verify(menu.itemAt(2).text.endsWith("✓"))
        mouseClick(menu.itemAt(1))
        tryVerify(() => backend.selected?.context === "256K" && !backend.changing, 10000)
        compare(backend.phase,"stopped")
        compare(backend.snapshot.running,null)
        activate("framework","basalt")
        compare(backend.selected.context,"1M")
        compare(surface.contexts.length,1)
    }
}
