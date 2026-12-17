// Plasma 6 integration test. The isolated, temporary installation has no session bus.
#include <Plasma/Containment>
#include <Plasma/Corona>
#include <PlasmaQuick/AppletQuickItem>
#include <QApplication>
#include <QDebug>
#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QJsonDocument>
#include <QQmlEngine>
#include <QQuickWindow>
#include <QtTest/QTest>

class TestCorona : public Plasma::Corona {
  public:
    QRect screenGeometry(uint) const override { return QRect(0, 0, 1600, 900); }
};

static QVariantMap load(const QString &path) {
    QFile file(path);
    if (!file.open(QIODevice::ReadOnly))
        qFatal("Cannot read preview data");
    auto data = QJsonDocument::fromJson(file.readAll()).toVariant().toMap();
    if (data.isEmpty())
        qFatal("Invalid preview data");
    return data;
}

// Popup delegates are reparented to the window overlay while open.
static QQuickItem *visibleItem(QQuickItem *root, const QString &name) {
    if (!root->isVisible())
        return nullptr;
    if (root->objectName() == name)
        return root;
    for (auto *item : root->childItems())
        if (auto *found = visibleItem(item, name))
            return found;
    return nullptr;
}

int main(int argc, char **argv) {
    QApplication app(argc, argv);
    if (argc != 4)
        return 1;
    auto catalog = load(argv[1]);
    auto scene = load(argv[2]);
    scene["root"] = QUrl::fromLocalFile(QFileInfo(argv[2]).absolutePath() + "/").toString();
    QDir output(argv[3]);
    if (!output.mkpath("."))
        return 2;
    TestCorona corona;
    auto container = corona.createContainment("org.kde.desktopcontainment");
    if (!container)
        return 3;
    auto widget = container->createApplet("io.github.gch.loqpal");
    if (!widget)
        return 4;
    auto item = PlasmaQuick::AppletQuickItem::itemForApplet(widget);
    if (!item)
        return 5;
    QQuickWindow window;
    window.setColor(QColor("#202036"));
    window.resize(392, 216);
    item->setParentItem(window.contentItem());
    item->setPosition({20, 20});
    item->setSize({352, 176});
    item->setVisible(true);
    window.show();
    QTest::qWait(250);
    auto *surface = item->fullRepresentationItem();
    if (!surface || !surface->findChild<QQuickItem *>("avatar"))
        return 6;
    auto engine = qmlEngine(surface);
    auto env = engine->globalObject();
    env.setProperty("testSurface", engine->newQObject(surface));
    env.setProperty("testCatalog", engine->toScriptValue(catalog));
    env.setProperty("testScene", engine->toScriptValue(scene));
    auto js = [&](const QString &code) {
        auto result = engine->evaluate(code);
        if (result.isError())
            qFatal("Preview JS: %s", qPrintable(result.toString()));
        return result;
    };
    // Drive the actual applet with deterministic state while recording control requests locally.
    js(R"JS(
        var source = testSurface.source
        source.poll.stop()
        // Invalidate the first asynchronous bus probe before feeding sample snapshots.
        source.serial++
        source.watchdog.stop()
        source.polling = false
        var submitted = [], refreshes = 0
        testCatalog.catalogVersion = "preview"
        source.send = (method,data,callback) => {
            if (method === "GetCatalog") callback(testCatalog)
            else if (method === "GetSnapshot") { refreshes++; callback(source.snapshot) }
            else if (method === "GetScene") callback(testScene)
            else if (method === "Submit") {
                submitted.push(data)
                callback({ok:true,status:"deferred"})
            }
            else throw Error("Unexpected request: " + method)
        }
        var n = 0
        function show(phase, framework, context, busy) {
            var model = framework === "strata" ? "qwen38-flash-udq4k" : "qwen4-35b-basalt"
            var selected = {framework,model,context}
            var running = phase === "ready" ? {framework,model,context,
                alias: framework === "strata" ? "qwen3.8-flash-next-unsloth-ud-q4_k_xl" : "Qwen4-35B-A3B-MXFP8"} : null
            source.receive({schema:2,epoch:"demo",seq:++n,revision:n,catalogVersion:"preview",
                phase,selected,running,busy,sceneVersion:testScene.version,
                operation:phase === "starting" ? {status:"accepted"} : null,
                metrics:{decodeTokS:busy?32.6:null,prefillTokS:busy?420:null,
                         gpus:[{utilization:busy?87:3,usedMiB:21299,totalMiB:32768}]},
                resources:{memAvailKiB:23488102,memTotalKiB:100663296}})
        }
    )JS");
    auto grab = [&](QString name, int w = 352, int h = 176) {
        window.resize(w + 40, h + 40);
        item->setSize({double(w), double(h)});
        QTest::qWait(370);
        auto avatar = surface->findChild<QQuickItem *>("avatar");
        if (js("source.connected").toBool() != (name != "offline" && name != "lost"))
            qFatal("Unexpected connection state during %s", qPrintable(name));
        if (surface->size() != QSizeF(w,h))
            qFatal("Unexpected widget size");
        if (name == "sleep") {
            auto *framework = visibleItem(surface, "frameworkChoice");
            auto *model = visibleItem(surface, "modelChoice");
            if (!framework || !model || avatar->width() != 112 ||
                framework->width() != 88 || model->width() != 78 ||
                model->mapToScene({0,0}).x() - framework->mapToScene({0,0}).x() != 118 ||
                surface->findChild<QObject *>("contextChoice"))
                qFatal("Unexpected change to the two-pill layout");
        }
        if (name == "compact" || name == "implicit" || name == "busy") {
            auto *line = visibleItem(surface, "statusLine");
            auto *gear = visibleItem(surface, "more");
            if (!line || !gear || line->property("contentWidth").toDouble() > line->width() + 1 ||
                gear->mapToItem(surface, {gear->width(), 0}).x() > surface->width())
                qFatal("Controls or status text overflow at %dx%d", w, h);
        }
        auto shot = window.grabWindow();
        if (!shot.save(output.filePath(name + ".png")))
            qFatal("save failed");
        if (name != "offline" &&
            (!avatar->property("available").toBool() || avatar->property("lastFrame").toInt() < 1))
            qFatal("No animation frame");
        qInfo().noquote() << "PASS" << name << avatar->property("activeId").toString()
                          << surface->size();
    };
    auto click = [&](QString name, Qt::MouseButton button = Qt::LeftButton) {
        auto *target = visibleItem(window.contentItem(), name);
        if (!target)
            qFatal("Button %s is not visible", qPrintable(name));
        QPoint pos = target->mapToScene(target->boundingRect().center()).toPoint();
        QTest::mouseClick(&window, button, Qt::NoModifier, pos);
        QTest::qWait(150);
    };
    auto closePopup = [&]() {
        QTest::keyClick(&window, Qt::Key_Escape);
        QTest::mouseMove(&window, QPoint(4, 4));
        QTest::qWait(190);
    };
    grab("offline");
    js("show('stopped','basalt','1M',false)");
    grab("sleep");
    click("avatar");
    grab("wake");
    js("testSurface.bubbleText=''");
    click("frameworkChoice");
    grab("framework");
    closePopup();
    click("modelChoice");
    grab("dropdown");
    closePopup();
    click("more");
    grab("options");
    click("refresh");
    if (js("refreshes").toInt() != 1)
        qFatal("Manual refresh was not forwarded");
    if (qEnvironmentVariableIsSet("LOQPAL_PREVIEW_LOG_STUB")) {
        click("more");
        click("viewLog");
        auto *hint = surface->findChild<QObject *>("logHint");
        if (!hint || !QTest::qWaitFor([&] { return hint->property("visible").toBool(); }, 3000))
            qFatal("Log command unavailable after terminal launch failed");
        grab("log");
        closePopup();
        if (hint->property("visible").toBool())
            qFatal("Log hint still open after Escape");
    }
    click("more", Qt::RightButton);
    if (!visibleItem(window.contentItem(), "nextOnly"))
        qFatal("Right click did not open advanced options");
    grab("advanced");
    closePopup();
    js("show('starting','basalt','1M',false)");
    grab("loading");
    js("show('ready','basalt','1M',false)");
    grab("ready");
    js("show('ready','strata','512K',true)");
    grab("first");
    QTest::qWait(4050);
    grab("busy");
    grab("implicit", 340, 168);
    grab("compact", 280, 140);
    click("more");
    grab("contexts", 280, 140);
    auto *selected = visibleItem(window.contentItem(), "context-512K");
    if (!selected || !selected->property("text").toString().contains("✓") ||
        visibleItem(window.contentItem(), "context-128K"))
        qFatal("Unexpected context menu");
    click("context-256K");
    if (!js("submitted.length===1 && submitted[0].command==='use' && submitted[0].kind==='context' && "
            "submitted[0].id==='256K'")
             .toBool())
        qFatal("The context selector did not submit 256K");
    js("source.message=''; testSurface.bubbleText=''; show('ready','strata','256K',false)");
    grab("strata256", 280, 140);
    click("power");
    grab("confirm", 280, 140);
    closePopup();
    if (js("submitted.length").toInt() != 1)
        qFatal("Unexpected submit after cancel");
    js("show('ready','strata','256K',true)");
    grab("large", 440, 200);
    js("source.disconnected()");
    grab("lost");
    js("show('stopped','basalt','1M',false)");
    QTest::qWait(200);
    click("modelChoice");
    click("model-option-qwen4-35b-udq8k");
    click("more", Qt::RightButton);
    click("nextOnly");
    click("frameworkChoice");
    click("framework-option-strata");
    if (!js("submitted.length===3 && submitted[1].kind==='model' && "
            "submitted[1].id==='qwen4-35b-udq8k' && submitted[1].policy==='if-running' && "
            "submitted[2].kind==='framework' && submitted[2].id==='strata' && submitted[2].policy==='next'")
             .toBool())
        qFatal("Unexpected model or framework request");
    qInfo() << "PASS model and framework selection policies";
    return 0;
}
