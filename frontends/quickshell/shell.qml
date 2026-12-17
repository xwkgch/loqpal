import QtQuick
import Quickshell
import "shared"
import "bridge"

ShellRoot {
    FloatingWindow {
        title: "loqpal"
        implicitWidth: 340
        implicitHeight: 168
        minimumSize: Qt.size(280,140)
        color: "transparent"
        visible: true
        PetSurface {anchors.fill: parent; source: Backend}
    }
}
