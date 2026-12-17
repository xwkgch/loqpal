pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic as Basic

// qwen.llmpet's glass selector. Keep the ID in the model even when labels repeat.
GlassPill {
    id: pill
    required property string kind
    required property var options
    required property string selectedId
    required property real boxWidth
    signal picked(string value)
    scale: box.down ? 0.96 : 1.0

    Basic.ComboBox {
        id: box
        objectName: pill.kind + "Choice"
        implicitWidth: pill.boxWidth
        implicitHeight: 27
        leftPadding: 5
        rightPadding: 14
        textRole: "label"
        valueRole: "id"
        model: pill.options
        currentIndex: pill.options.findIndex(entry => entry.id === pill.selectedId)
        Accessible.name: (pill.kind === "model" ? "模型 " : "框架 ") + displayText
        background: Rectangle {
            radius: 12
            color: "transparent"
            border.width: box.visualFocus ? 1 : 0
            border.color: "#80ffffff"
        }
        contentItem: Text {
            text: pill.kind === "model" ? "Model" : box.displayText
            color: "white"
            font.pointSize: 8.5
            verticalAlignment: Text.AlignVCenter
            elide: Text.ElideRight
            textFormat: Text.PlainText
            style: Text.Raised
            styleColor: Qt.rgba(0, 0, 0, 0.55)
        }
        indicator: Text {
            x: box.width - width - 2
            y: box.topPadding + (box.availableHeight - height) / 2
            text: "▾"
            color: Qt.rgba(1, 1, 1, 0.85)
            font.pointSize: 9
            style: Text.Raised
            styleColor: Qt.rgba(0, 0, 0, 0.5)
        }
        popup: Basic.Popup {
            width: pill.kind === "model" ? Math.max(box.width, 250) : box.width
            margins: 6
            padding: 4
            background: GlassPopup {}
            contentItem: ListView {
                clip: true
                implicitHeight: Math.min(contentHeight + 8, 220)
                model: box.delegateModel
                currentIndex: box.highlightedIndex
                highlightMoveDuration: 0
            }
        }
        delegate: Basic.ItemDelegate {
            id: option
            required property int index
            objectName: pill.kind + "-option-" + (pill.options[index]?.id ?? "")
            width: ListView.view.width
            height: 28
            leftPadding: 10
            rightPadding: 5
            highlighted: box.highlightedIndex === index
            HoverHandler { cursorShape: Qt.PointingHandCursor }
            background: Rectangle {
                radius: 7
                color: option.highlighted ? Qt.rgba(1, 1, 1, 0.18) : "transparent"
            }
            contentItem: Text {
                text: box.textAt(option.index)
                color: "white"
                font.pointSize: 9
                textFormat: Text.PlainText
                elide: Text.ElideRight
                verticalAlignment: Text.AlignVCenter
                style: Text.Raised
                styleColor: Qt.rgba(0, 0, 0, 0.5)
            }
        }
        onActivated: index => {
            const entry = pill.options[index]
            if (entry && entry.id !== pill.selectedId) pill.picked(entry.id)
            currentIndex = Qt.binding(() => pill.options.findIndex(item => item.id === pill.selectedId))
        }
    }
}
