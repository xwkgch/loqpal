import QtQuick
import qs.Modules.Plugins
import "shared"
import "bridge"

DesktopPluginComponent {
    id: host
    minWidth: 280
    minHeight: 140
    PetSurface { anchors.fill: parent; source: Backend; enabled: !host.editMode }
}
