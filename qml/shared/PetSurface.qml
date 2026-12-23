pragma ComponentBehavior: Bound
// The layout, glass controls, typography and speech bubbles follow qwen.llmpet (MIT).
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls.Basic as Basic

Item {
    id: surface
    required property var source
    property bool reducedMotion: false
    property string bubbleText: ""
    property var openLog: function() { logHint.open() }
    function showLogCommand() { logHint.open() }
    implicitWidth: 352
    implicitHeight: 176
    Layout.minimumWidth: 352
    Layout.minimumHeight: 176

    readonly property var snapshot: source.connected ? source.snapshot : null
    readonly property var selected: snapshot?.selected
    readonly property var current: snapshot?.running
    readonly property var models: source.catalog?.models || []
    readonly property string selectedFramework: selected?.framework ?? ""
    readonly property string selectedModel: selected?.model ?? ""
    readonly property var chosen: models.find(m => m.id === selectedModel)
    readonly property var contexts: (source.catalog?.contexts || []).filter(c =>
        chosen && (!chosen.contexts || chosen.contexts.includes(c.id)))
    readonly property bool running: ["ready","starting","unhealthy","asleep"].includes(source.phase)
    readonly property bool canChoose: source.ready && !source.changing
    readonly property var gpu: snapshot?.metrics?.gpus?.[0]
    readonly property string utilization: gpu?.utilization ?? "—"
    readonly property string vram: gib(gpu?.usedMiB,1024) + "/" + gib(gpu?.totalMiB,1024) + "G"
    readonly property string context: {
        const id = current ? current.context : selected?.context
        return source.catalog?.contexts?.find(c => c.id === id)?.label ?? id ?? current?.maxContext ?? "—"
    }
    readonly property string displayedModel: {
        if (current) return models.find(m => m.id === current.model)?.label ?? current.alias ?? "—"
        return chosen?.label ?? selected?.model ?? "…"
    }
    readonly property string memory: {
        const r = snapshot?.resources
        const used = Number.isFinite(r?.memAvailKiB) && Number.isFinite(r?.memTotalKiB)
            ? r.memTotalKiB - r.memAvailKiB : null
        return gib(used,1048576) + "/" + gib(r?.memTotalKiB,1048576) + "G"
    }
    readonly property var whispers: ["今天也要元气满满～", "模型暖暖的，要摸摸吗",
        "要吃 Token 吗？", "呀～别戳我啦", "折扇一摇，烦恼全消", "视野即正义"]

    function gib(n, divisor) {
        return Number.isFinite(n) ? String(Math.round(n * 10 / divisor) / 10) : "—"
    }
    function say(text) {
        bubbleText = text
        bubbleTimer.restart()
    }
    function pick(kind, value) {
        if (canChoose && value && value !== selected?.[kind])
            source.submit("use", kind, value, nextOnly.checked, false)
    }
    function statusLine(compact) {
        const phase = source.phase
        if (!snapshot) return '<font color="#ff8faf">● 后端未运行</font>'
        if (current?.mismatch) return '<font color="#ff8faf">● 模型或上下文不符</font>'
        if (phase === "ready") {
            const dot = '<font color="#7ee2a8">●</font> '
            if (snapshot.pendingApply) return dot + "已保存 · 下次启动生效"
            const metrics = snapshot.metrics
            if (snapshot.busy === true) {
                const dec = metrics?.decodeTokS
                const pre = metrics?.prefillTokS
                return dot + "解码 " + (Number.isFinite(dec) ? Math.round(dec) : "—") +
                    " · 预填 " + (Number.isFinite(pre) ? Math.round(pre) : "—") + " tok/s"
            }
            return dot + (snapshot.busy === false ? "空闲" : "运行中") + " · GPU " + utilization +
                "%" + (compact ? "" : " · 显存 " + vram)
        }
        if (phase === "starting") return '<font color="#ffd76e">●</font> 唤醒中…(模型加载中, 约30秒)'
        if (phase === "waking") return '<font color="#ffd76e">●</font> 唤醒中 · 恢复显存…'
        if (phase === "stopping") return '<font color="#ffd76e">●</font> 停止中…'
        if (phase === "sleeping") return '<font color="#ffd76e">●</font> 睡眠中…'
        if (phase === "hibernating") return '<font color="#ffd76e">●</font> 休眠中…'
        if (phase === "asleep") {
            // Distinguish the two released states: sleep moved VRAM into memory
            // (checkpoint, seconds to restore); hibernate freed VRAM and memory
            // (engine process ended, restoring needs a reload).
            return '<font color="#99ffffff">●</font> ' + (current?.sleepKind === "checkpoint"
                ? "已睡眠 · 显存已转入内存"
                : "已休眠 · 显存与内存已释放")
        }
        if (phase === "failed" || phase === "unhealthy") return '<font color="#ff8faf">●</font> 出错了(⚙看日志)'
        if (phase === "stopped") return '<font color="#99ffffff">●</font> 已休息'
        if (phase === "conflict") return '<font color="#89dceb">●</font> 外部服务占用端口'
        return '<font color="#ffd76e">●</font> ' + source.phaseLabel
    }

    Timer { id: bubbleTimer; interval: 4200; onTriggered: surface.bubbleText = "" }
    Connections {
        target: surface.source
        function onMessageChanged() {
            if (surface.source.message) surface.say(surface.source.message)
        }
    }
    PetStateMachine {
        id: pet
        connected: surface.source.connected
        snapshot: surface.snapshot
        scene: surface.source.scene
        enabled: surface.visible && !surface.reducedMotion
    }

    component PetButton: Basic.AbstractButton {
        id: pb
        // Filled glyph while the button's function is in effect; hollow
        // (dimmed) while it is not. Emoji have no outline variant, so one
        // opacity language covers monochrome glyphs and emoji alike.
        property bool filled: true
        // A bundled monochrome icon (icons/README.md) replaces the text glyph
        // when set, so every button renders at one exact size.
        property url iconSource
        implicitWidth: 22
        implicitHeight: 24
        hoverEnabled: true
        HoverHandler {cursorShape: Qt.PointingHandCursor}
        background: Rectangle {
            radius: 7
            color: pb.hovered || pb.visualFocus ? Qt.rgba(1,1,1,0.16) : "transparent"
            border.width: pb.pressed ? 1 : 0
            border.color: "#80ffffff"
            Behavior on color {ColorAnimation {duration: 140}}
        }
        contentItem: Item {
            Image {
                anchors.centerIn: parent
                visible: pb.iconSource.toString() !== ""
                source: pb.iconSource
                width: 16
                height: 16
                fillMode: Image.PreserveAspectFit
                smooth: true
                mipmap: true
                opacity: pb.filled ? 1 : 0.4
            }
            Text {
                anchors.centerIn: parent
                visible: pb.iconSource.toString() === ""
                text: pb.text
                font: pb.font
                color: "white"
                style: Text.Raised
                styleColor: Qt.rgba(0,0,0,0.5)
                opacity: pb.filled ? 1 : 0.4
            }
        }
    }
    readonly property int menuRowHeight: height < 156 ? 25 : 30
    component GearItem: Basic.MenuItem {
        id: entry
        property url iconSource
        implicitHeight: surface.menuRowHeight
        leftPadding: 3
        indicator: null
        contentItem: RowLayout {
            spacing: 6
            Image {
                visible: entry.iconSource.toString() !== ""
                Layout.alignment: Qt.AlignVCenter
                source: entry.iconSource
                Layout.preferredWidth: 12
                Layout.preferredHeight: 12
                fillMode: Image.PreserveAspectFit
                smooth: true
                mipmap: true
                opacity: entry.enabled ? 1 : 0.55
            }
            Text {
                Layout.alignment: Qt.AlignVCenter
                text: entry.text
                color: "white"
                opacity: entry.enabled ? 1 : 0.55
                font.pointSize: 9
                verticalAlignment: Text.AlignVCenter
                style: Text.Raised
                styleColor: Qt.rgba(0,0,0,0.55)
            }
        }
        background: Rectangle {
            radius: 7
            color: entry.highlighted ? Qt.rgba(1,1,1,0.18) : "transparent"
        }
    }
    component GearMenu: Basic.Menu {
        implicitWidth: 196
        function showAt(button) {
            popup(button, button.width - width, -Math.max(height, count * surface.menuRowHeight + 2) - 3)
        }
        margins: 4
        padding: 1
        background: GlassPopup {}
    }

    RowLayout {
        anchors.fill: parent
        anchors.margins: 4
        spacing: avatar.available ? 6 : 0
        FramePlayer {
            id: avatar
            objectName: "avatar"
            // Wide enough that PreserveAspectFit binds on height for every frame
            // aspect, so the character renders at a consistent size.
            Layout.preferredWidth: available ? Math.min(126, (surface.height - 8) * 3/4) : 0
            Layout.fillHeight: true
            action: pet.action
            scene: surface.source.scene
            reducedMotion: surface.reducedMotion
            MouseArea {
                anchors.fill: parent
                cursorShape: Qt.PointingHandCursor
                onClicked: {
                    pet.click()
                    surface.say(surface.whispers[Math.floor(Math.random() * surface.whispers.length)])
                }
            }
        }

        ColumnLayout {
            id: controls
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.minimumWidth: 0
            spacing: 7
            Item {Layout.fillHeight: true}
            RowLayout {
                Layout.alignment: Qt.AlignHCenter
                spacing: 8
                readonly property real shrink: Math.max(0, (218 - controls.width) / 2)
                id: choices
                PillChoice {
                    kind: "framework"
                    boxWidth: 88 - choices.shrink
                    options: surface.source.catalog?.frameworks || []
                    selectedId: surface.selectedFramework
                    enabled: surface.canChoose
                    onPicked: value => surface.pick(kind, value)
                }
                PillChoice {
                    kind: "model"
                    boxWidth: 78 - choices.shrink
                    options: surface.models.filter(m => !m.framework || m.framework === surface.selectedFramework)
                    selectedId: surface.selectedModel
                    enabled: surface.canChoose
                    onPicked: value => surface.pick(kind, value)
                }
            }

            // 中: 模型名(紧贴胶囊下方, 整组一起居中)
            ColumnLayout {
                Layout.fillWidth: true
                spacing: 2
                Text {
                    id: nameTxt
                    Layout.fillWidth: true
                    objectName: "modelName"
                    text: surface.displayedModel
                    textFormat: Text.PlainText
                    Layout.minimumWidth: 0
                    // Match the effective size and tracking of the installed Plasma 6 widget.
                    font.family: "Noto Serif CJK SC"
                    font.pointSize: 6.5
                    font.bold: true
                    font.letterSpacing: 6.5 / 10.5
                    color: "#d7b8ff"
                    horizontalAlignment: Text.AlignHCenter
                    elide: Text.ElideRight
                    style: Text.Raised
                    styleColor: Qt.rgba(0, 0, 0, 0.55)
                }
                Text {
                    objectName: "resources"
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    visible: !!surface.snapshot
                    text: surface.context + " · GPU " + surface.utilization + "% · 显存 " + surface.vram + " · 内存 " + surface.memory
                    font.pointSize: 7
                    fontSizeMode: Text.HorizontalFit
                    minimumPointSize: 5
                    elide: width < 210 ? Text.ElideRight : Text.ElideNone
                    color: Qt.rgba(1,1,1,0.62)
                    horizontalAlignment: Text.AlignHCenter
                    style: Text.Raised
                    styleColor: Qt.rgba(0,0,0,0.5)
                }
            }

            Item {
                Layout.fillWidth: true
                implicitHeight: 34
                Text {
                    objectName: "statusLine"
                    id: stateText
                    TextMetrics {
                        id: stateSize
                        font: stateText.font
                        text: stateText.text.replace(/<[^>]*>/g, "")
                    }
                    readonly property bool needsFit: stateSize.advanceWidth > width
                    textFormat: needsFit ? Text.StyledText : Text.RichText
                    fontSizeMode: needsFit ? Text.HorizontalFit : Text.FixedSize
                    minimumPointSize: 6
                    color: "white"
                    elide: Text.ElideRight
                    anchors.left: parent.left
                    anchors.right: btnPair.left
                    anchors.rightMargin: 2
                    anchors.verticalCenter: parent.verticalCenter
                    horizontalAlignment: Text.AlignLeft
                    font.pointSize: 8
                    style: Text.Raised
                    styleColor: Qt.rgba(0,0,0,0.55)
                    text: surface.statusLine(width < 150)
                }
                Row {
                    id: btnPair
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: 0
                    PetButton {
                        id: sleepButton
                        objectName: "sleep"
                        readonly property bool sleeping: surface.source.phase === "asleep"
                        readonly property string framework:
                            surface.current?.framework ?? surface.selectedFramework
                        readonly property bool canSleep: framework === "basalt" &&
                            surface.source.phase === "ready"
                        filled: enabled
                        iconSource: "icons/unload.svg"
                        font.pointSize: 11
                        Accessible.name: sleeping ? "唤醒模型" : "休眠并释放显存内存"
                        Basic.ToolTip.visible: hovered && !sleepMenu.visible
                        Basic.ToolTip.delay: 800
                        Basic.ToolTip.text: sleeping ?
                            (surface.current?.sleepKind === "checkpoint" ?
                                "唤醒 · 从内存恢复" : "唤醒 · 重新加载模型") :
                            (framework === "basalt" ?
                                "休眠 · 释放显存与内存；右键可选睡眠" :
                                "休眠 · 释放显存与内存，服务保持存活")
                        enabled: surface.source.ready && !surface.source.changing &&
                            ["ready", "asleep"].includes(surface.source.phase)
                        onClicked: surface.source.submit(sleeping ? "wake" : "unload")
                        MouseArea {
                            anchors.fill: parent
                            acceptedButtons: Qt.RightButton
                            onClicked: if (sleepButton.enabled) sleepMenu.showAt(sleepButton)
                        }
                        Keys.onMenuPressed: if (sleepButton.enabled) sleepMenu.showAt(sleepButton)
                        GearMenu {
                            id: sleepMenu
                            objectName: "sleepMenu"
                            GearItem {
                                objectName: "sleepCheckpoint"
                                iconSource: "icons/sleep.svg"
                                text: "睡眠 · 显存转入内存"
                                enabled: sleepButton.canSleep
                                onTriggered: surface.source.submit("sleep")
                            }
                        }
                    }
                    PetButton {
                        objectName: "power"
                        filled: enabled
                        iconSource: "icons/power.svg"
                        font.pointSize: 11
                        Accessible.name: surface.running ? "停止" : "启动"
                        enabled: surface.source.ready && (surface.running ||
                            (!surface.source.changing && ["stopped","failed"].includes(surface.source.phase)))
                        onClicked: {
                            if (surface.running) confirmStop.open()
                            else surface.source.submit("on")
                        }
                    }
                    PetButton {
                        id: gear
                        objectName: "more"
                        // The settings menu is catalog-driven: solid while the
                        // backend is connected, hollow while offline.
                        filled: surface.source.ready
                        iconSource: "icons/settings.svg"
                        font.pointSize: 11
                        Accessible.name: "设置与上下文"
                        Basic.ToolTip.visible: hovered && !gearMenu.visible && !advanced.visible
                        Basic.ToolTip.delay: 800
                        Basic.ToolTip.text: "设置与上下文 · 右键打开更多操作"
                        onClicked: gearMenu.showAt(gear)
                        MouseArea {
                            anchors.fill: parent
                            acceptedButtons: Qt.RightButton
                            onClicked: advanced.showAt(gear)
                        }
                        Keys.onMenuPressed: advanced.showAt(gear)
                        GearMenu {
                            id: gearMenu
                            objectName: "gearMenu"
                            GearItem { objectName: "viewLog"; text: "📜 查看日志"; onTriggered: surface.openLog() }
                            Instantiator {
                                model: surface.contexts
                                onObjectAdded: (index, item) => gearMenu.insertItem(1 + index, item)
                                onObjectRemoved: (index, item) => gearMenu.removeItem(item)
                                delegate: GearItem {
                                    required property var modelData
                                    objectName: "context-" + modelData.id
                                    text: "🧩 上下文 " + modelData.label + (surface.selected?.context === modelData.id ? "  ✓" : "")
                                    enabled: surface.canChoose
                                    onTriggered: surface.pick("context", modelData.id)
                                }
                            }
                            GearItem { objectName: "refresh"; text: "🔄 立即刷新"; onTriggered: surface.source.refresh() }
                        }
                        GearMenu {
                            id: advanced
                            objectName: "advancedMenu"
                            GearItem {
                                id: nextOnly
                                objectName: "nextOnly"
                                text: "仅保存下次选择" + (checked ? "  ✓" : "")
                                checkable: true
                            }
                            GearItem {
                                text: "应用待生效档位"
                                enabled: surface.canChoose && !!surface.snapshot?.pendingApply
                                onTriggered: surface.source.submit("apply")
                            }
                            GearItem {
                                text: "重新载入配置"
                                enabled: surface.canChoose
                                onTriggered: surface.source.submit("reload")
                            }
                            GearItem {
                                text: "减少动态效果" + (surface.reducedMotion ? "  ✓" : "")
                                onTriggered: surface.reducedMotion = !surface.reducedMotion
                            }
                        }
                    }
                }
            }
            Item {Layout.fillHeight: true}
        }
    }

    Rectangle {
        objectName: "bubble"
        visible: surface.bubbleText !== ""
        z: 30
        x: Math.max(2, Math.min(surface.width - width - 2, avatar.width/2 - width/2))
        y: 0
        width: Math.min(220, bubbleLbl.implicitWidth + 16)
        height: bubbleLbl.implicitHeight + 10
        radius: 10
        color: Qt.rgba(1,1,1,0.93)
        Text {
            id: bubbleLbl
            anchors.centerIn: parent
            width: Math.min(204,implicitWidth)
            text: surface.bubbleText
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            font.pointSize: 8
            color: "#313244"
        }
    }

    Basic.Popup {
        id: logHint
        objectName: "logHint"
        focus: true
        anchors.centerIn: parent
        background: GlassPopup {}
        padding: 12
        contentItem: ColumnLayout {
            Text {text: "在终端中查看日志"; color: "white"; font.pointSize: 9}
            TextInput {
                id: logCommand
                text: "loqpal log"
                color: "#d7b8ff"
                selectionColor: "#62517e"
                selectedTextColor: "white"
                font.family: "monospace"
                readOnly: true
                selectByMouse: true
                focus: true
            }
        }
        onOpened: logCommand.selectAll()
    }

    Basic.Dialog {
        id: confirmStop
        objectName: "confirmStop"
        implicitWidth: 218
        anchors.centerIn: parent
        title: "停止推理服务？"
        header: null
        footer: null
        background: GlassPopup {}
        contentItem: ColumnLayout {
            spacing: 8
            Text {text: confirmStop.title; color: "white"; font.pointSize: 10.5; font.bold: true}
            Text {text: "未完成的请求会中断。"; color: "white"; font.pointSize: 9}
            RowLayout {
                Layout.alignment: Qt.AlignRight
                spacing: 8
                GlassPill {
                    PetButton {text: "取消"; font.pointSize: 9; implicitWidth: 40; onClicked: confirmStop.reject()}
                }
                GlassPill {
                    PetButton {text: "停止"; font.pointSize: 9; implicitWidth: 40; onClicked: confirmStop.accept()}
                }
            }
        }
        modal: true
        onAccepted: if (surface.running && surface.source.ready) surface.source.submit("off")
    }
}
