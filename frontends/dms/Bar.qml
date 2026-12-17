import QtQuick
import qs.Common
import qs.Modules.Plugins
import "shared"
import "bridge"

PluginComponent {
    layerNamespacePlugin: "loqpal"
    horizontalBarPill: Component {
        Text {
            text: "loqpal · " + Backend.phaseLabel
            color: Theme.surfaceText
            font.pixelSize: 13
        }
    }
    verticalBarPill: Component {
        Text {
            text: "LP"
            color: Backend.phase === "ready" ? "#74e6bd" : Theme.surfaceText
        }
    }
    popoutContent: Component {
        PopoutComponent {
            PetSurface { width: 340; height: 168; source: Backend }
        }
    }
    popoutWidth: 400
    popoutHeight: 270
}
