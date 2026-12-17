pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import org.kde.plasma.plasmoid
import org.kde.plasma.core as PlasmaCore
import "shared"

PlasmoidItem {
    id: root
    preferredRepresentation: fullRepresentation
    Plasmoid.backgroundHints: PlasmaCore.Types.NoBackground
    PlasmaSource { id: backend }
    fullRepresentation: PetSurface {
        id: pet
        source: backend
        Layout.minimumWidth: 352
        Layout.minimumHeight: 176
        openLog: function() {
            logLauncher.active = true
            if (logLauncher.command) logLauncher.command.start()
            else pet.showLogCommand()
        }
        // Load the optional Plasma compatibility module only on a log request.
        Loader {
            id: logLauncher
            active: false
            source: "LogLauncher.qml"
            readonly property var command: item
            onLoaded: command.failed.connect(pet.showLogCommand)
        }
    }
}
