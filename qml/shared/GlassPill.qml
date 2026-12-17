pragma ComponentBehavior: Bound
// Adapted from the installed qwen.llmpet GlassPill (MIT).
import QtQuick
import QtQuick.Layouts

// 液态玻璃·真alpha版: 桌面部件窗口本身是ARGB合成 → 直接半透明填充,
// 背景原样透出(锐利, 非毛玻璃仿品)。玻璃感全部由边缘层提供:
// L1 均匀alpha填充 → L2 菲涅尔边缘带 → L3 顶部镜面弧 → L4 发丝亮边。
// 不再采样壁纸: 无对齐偏移、无日夜过期、GPU开销≈0。
Item {
    id: pill
    default property alias content: slot.data

    implicitWidth: slot.implicitWidth + 22
    implicitHeight: 30

    // 按压回弹(液态触感)
    Behavior on scale {
        SpringAnimation { spring: 3.4; damping: 0.72; mass: 0.55 }
    }

    // ── L1: 均匀半透明填充(直接alpha, 无体内渐变) ──
    Rectangle {
        anchors.fill: parent
        radius: height / 2
        antialiasing: true
        color: Qt.rgba(1, 1, 1, 0.08)
    }

    // ── L2: 菲涅尔边缘带(光积在玻璃边缘, 由外向内衰减) ──
    Repeater {
        model: [
            { w: 3.4, a: 0.05 },
            { w: 2.2, a: 0.09 },
            { w: 1.2, a: 0.17 }
        ]
        Rectangle {
            required property var modelData
            x: 0.8; y: 0.8
            width: pill.width - 1.6
            height: pill.height - 1.6
            radius: height / 2
            antialiasing: true
            color: "transparent"
            border.width: modelData.w
            border.color: Qt.rgba(1, 1, 1, modelData.a)
        }
    }

    // ── L3: 顶部镜面高光弧(光源在上, 两端隐没) ──
    Rectangle {
        width: pill.width * 0.52
        height: 1.6
        anchors.horizontalCenter: parent.horizontalCenter
        y: 1.1
        radius: height / 2
        antialiasing: true
        gradient: Gradient {
            orientation: Gradient.Horizontal
            GradientStop { position: 0.0;  color: Qt.rgba(1, 1, 1, 0.0) }
            GradientStop { position: 0.5;  color: Qt.rgba(1, 1, 1, 0.72) }
            GradientStop { position: 1.0;  color: Qt.rgba(1, 1, 1, 0.0) }
        }
    }

    // ── L4: 发丝亮边(0.63px, 上轮0.9的70%) ──
    Rectangle {
        id: rim
        x: 0.32; y: 0.32
        width: pill.width - 0.64
        height: pill.height - 0.64
        radius: height / 2
        antialiasing: true
        color: "transparent"
        border.width: 0.63
        border.color: "#D9ffffff"
    }

    RowLayout {
        id: slot
        anchors.centerIn: parent
        spacing: 4
    }
}
