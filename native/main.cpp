// Thin Qt presentation adapter. Rust owns IPC, ingestion, and storage.
#include <QGuiApplication>
#include <QQmlApplicationEngine>
#include <QQmlContext>
#include <QProcess>
#include <QProcessEnvironment>
#include <QStringListModel>
#include <QJsonDocument>
#include <QJsonObject>
#include <QJsonArray>
#include <QTimer>
#include <QDir>
#include <QFileInfo>

class EventBridge final : public QObject {
    Q_OBJECT
    Q_PROPERTY(QString status READ status NOTIFY statusChanged)
    Q_PROPERTY(QStringListModel* events READ events CONSTANT)
    Q_PROPERTY(QStringListModel* processes READ processes CONSTANT)
    Q_PROPERTY(QString processNotice READ processNotice NOTIFY processNoticeChanged)
public:
    explicit EventBridge(QObject *parent = nullptr) : QObject(parent) {
        snapshotExpiry.setSingleShot(true);
        snapshotExpiry.setInterval(12000);
        connect(&snapshotExpiry,&QTimer::timeout,this,[this] { clearProcesses(); });
        connect(&process, &QProcess::readyReadStandardOutput, this, &EventBridge::drain);
        connect(&process, &QProcess::readyReadStandardError, this, [this] { process.readAllStandardError(); });
        connect(&process, &QProcess::errorOccurred, this, [this](QProcess::ProcessError) { setStatus("Listener unavailable"); });
        connect(&process, qOverload<int,QProcess::ExitStatus>(&QProcess::finished), this, [this](int, QProcess::ExitStatus) { setStatus("Disconnected"); pending.clear(); clearProcesses(); });
    }
    ~EventBridge() override {
        if (process.state() != QProcess::NotRunning) {
            process.kill();
            process.waitForFinished(1000);
        }
    }
    QString status() const { return state; }
    QStringListModel *events() { return &model; }
    QStringListModel *processes() { return &processModel; }
    QString processNotice() const { return notice; }
    Q_INVOKABLE void filterProcesses(const QString &text) { filter = text.left(256); refreshProcesses(); }

    Q_INVOKABLE void start() {
        if (process.state() != QProcess::NotRunning) return;
        // Operator-selected trusted binary or installed sibling, never a command from a log.
        QString executable = qEnvironmentVariable("ATTO_LOCAL_LISTEN");
        if (executable.isEmpty()) {
            executable = QDir(QCoreApplication::applicationDirPath()).filePath(
#ifdef Q_OS_WIN
                "atto-local-listen.exe"
#else
                "atto-local-listen"
#endif
            );
        }
        if (!QFileInfo(executable).isAbsolute() || !QFileInfo(executable).isFile()) {
            setStatus("Install the Rust listener or set its absolute path");
            return;
        }
        auto env = QProcessEnvironment::systemEnvironment();
        // A new connection starts a clean replay; persistent incarnation/cursor not yet qualified.
        env.insert("ATTO_LOCALD_AFTER", "0");
        env.remove("ATTO_LOCALD_RECONNECT_ATTEMPTS");
        env.remove("ATTO_LOCALD_CHECKPOINT_DB"); // GUI requires its stdout stream.
        env.remove("ATTO_LOCALD_INCARNATION"); // GUI uses the legacy fresh stream until v1 refinement.
        process.setProcessEnvironment(env);
        model.setStringList({});
        clearProcesses();
        pending.clear();
        last = 0;
        setStatus("Connecting");
        process.start(executable, {});
    }

    Q_INVOKABLE void stop() {
        if (process.state() != QProcess::NotRunning) process.kill();
    }
signals:
    void statusChanged();
    void processNoticeChanged();
private:
    QProcess process;
    QStringListModel model;
    QStringListModel processModel;
    QStringList processRows;
    QTimer snapshotExpiry;
    QString filter;
    QString notice = "No current registry snapshot";
    void clearProcesses() {
        snapshotExpiry.stop(); processRows.clear(); processModel.setStringList({});
        notice = "No current registry snapshot"; emit processNoticeChanged();
    }
    void refreshProcesses() {
        QStringList visible;
        for (const auto &row : processRows) if (row.contains(filter,Qt::CaseInsensitive)) visible.append(row);
        processModel.setStringList(visible);
    }
    bool applySnapshot(const QJsonObject &obj) {
        if (!obj.value("rows").isArray() || !obj.value("truncated").isBool()) return false;
        const auto rows = obj.value("rows").toArray();
        if (rows.size() > 48) return false;
        QStringList next;
        for (const auto &value : rows) {
            if (!value.isObject()) return false;
            const auto row=value.toObject();
            if (!row.value("app").isString() || !row.value("backend").isString() || !row.value("status").isString() || !row.value("instance").isString() || !row.value("observation_fresh").isBool()) return false;
            const auto pid=row.value("pid").toInteger(-1);
            if (pid<=0 || pid>4294967295LL) return false;
            const auto state=row.value("observation_fresh").toBool() ? row.value("status").toString() : QString("unknown (stale)");
            next.append(QString("%1 | %2 | PID %3 | %4 | %5").arg(row.value("app").toString(),row.value("backend").toString()).arg(pid).arg(state,row.value("instance").toString()));
        }
        processRows=next; refreshProcesses(); snapshotExpiry.start();
        notice = obj.value("truncated").toBool() ? "Partial inventory: first 48 rows; filter applies to displayed rows only" : "Current registry snapshot; observations are advisory";
        emit processNoticeChanged(); return true;
    }
    QByteArray pending;
    QString state = "Disconnected";
    qint64 last = 0;
    void setStatus(const QString &value) {
        if (state != value) { state = value; emit statusChanged(); }
    }
    void drain() {
        // Bounded retained state. A trusted local Rust listener emits complete JSONL records.
        while (process.bytesAvailable() > 0) {
            pending += process.read(8192);
            qsizetype newline;
            while ((newline = pending.indexOf('\n')) >= 0) {
                const QByteArray line = pending.left(newline);
                pending.remove(0, newline + 1);
                if (line.size() > 65536) { process.kill(); setStatus("Invalid frame"); return; }
                QJsonParseError error;
                auto doc = QJsonDocument::fromJson(line, &error);
                if (error.error != QJsonParseError::NoError || !doc.isObject()) {
                    process.kill(); setStatus("Invalid frame"); return;
                }
                auto obj = doc.object();
                if (obj.value("type").toString() == "process_snapshot") {
                    if (!applySnapshot(obj)) { clearProcesses(); process.kill(); setStatus("Invalid snapshot"); return; }
                    setStatus("Connected"); continue;
                }
                if (obj.value("type").toString() == "heartbeat") { setStatus("Connected"); continue; }
                auto id = obj.value("id").toInteger(-1);
                if (id <= last || !obj.value("record").isObject()) {
                    process.kill(); setStatus("Invalid event order"); return;
                }
                last = id;
                setStatus("Connected");
                if (model.rowCount() >= 200) model.removeRow(0);
                const auto row = model.rowCount();
                model.insertRow(row);
                model.setData(model.index(row), QString::fromUtf8(line), Qt::EditRole);
            }
            if (pending.size() > 65536) { process.kill(); setStatus("Frame budget exceeded"); return; }
        }
    }
};

int main(int argc, char *argv[]) {
    QGuiApplication app(argc, argv);
    EventBridge bridge;
    QQmlApplicationEngine engine;
    engine.rootContext()->setContextProperty("eventBridge", &bridge);
    engine.loadFromModule("Atto.Workstation", "Main");
    if (engine.rootObjects().isEmpty()) return 1;
    return app.exec();
}

#include "main.moc"
