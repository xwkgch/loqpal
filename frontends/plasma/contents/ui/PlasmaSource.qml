import QtQuick
import org.kde.plasma.workspace.dbus 1.0 as DBus
import "shared"

StatusSource {
    id: backend
    property bool polling: false
    property int serial: 0

    function decode(reply) {
        let value = reply
        for (let i = 0; i < 4 && typeof value !== "string"; ++i)
            value = value?.value ?? value?.[0]
        if (typeof value !== "string") return null
        try {
            return JSON.parse(value)
        } catch (e) {
            return null
        }
    }

    send: function(member, data, callback) {
        const args = data === null ? [] : [typeof data === "string" ? data : JSON.stringify(data)]
        const request = {service:"io.github.gch.loqpal", path:"/io/github/gch/loqpal",
            iface:"io.github.gch.loqpal.Control2", member:member, arguments:args}
        DBus.SessionBus.asyncCall(request, reply => callback(backend.decode(reply)), err => callback(null))
    }

    property Timer poll: Timer {
        interval: backend.changing ? 500 : 2500
        repeat: true
        running: true
        triggeredOnStart: true
        onTriggered: backend.refresh()
    }
    function refresh() {
        if (backend.polling) return
        backend.polling = true
        const token = ++backend.serial
        backend.watchdog.restart()
        backend.send("GetSnapshot", null, v => {
            if (token !== backend.serial) return
            backend.watchdog.stop()
            backend.polling = false
            backend.receive(v)
        })
    }
    property Timer watchdog: Timer {
        interval: 6500
        onTriggered: {
            backend.serial++
            backend.polling = false
            backend.disconnected()
        }
    }
}
