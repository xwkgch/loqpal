import org.kde.plasma.plasma5support as Support

Support.DataSource {
    id: launcher
    signal failed()
    engine: "executable"
    // Fixed local command. Never interpolate user selections or backend output.
    function start() {
        if (!valid) failed()
        else connectSource("konsole -e loqpal log")
    }
    onNewData: (name, data) => {
        launcher.disconnectSource(name)
        if (data["exit code"] !== 0) launcher.failed()
    }
}
