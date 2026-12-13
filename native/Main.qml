import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

// Presentation prototype only. Rust QObject models and IPC bridge are pending.
ApplicationWindow {
    width: 1200
    height: 800
    visible: true
    title: "Atto Developer Workstation"
    property int selectedPage: 0
    readonly property var pages: ["Overview", "Processes", "Profiler", "Debugger", "Semantic index", "Coverage", "Errors", "Remediation"]
    header: ToolBar {
        RowLayout {
            anchors.fill: parent
            Label { text: "Atto  /  Developer Workstation"; font.bold: true; Layout.leftMargin: 16 }
            Item { Layout.fillWidth: true }
            Label { text: eventBridge.status; Layout.rightMargin: 16 }
            Button { text: "Connect"; onClicked: eventBridge.start() }
            Button { text: "Disconnect"; onClicked: eventBridge.stop(); Layout.rightMargin: 16 }
        }
    }
    RowLayout {
        anchors.fill: parent
        spacing: 16
        ListView {
            Layout.preferredWidth: 220
            Layout.fillHeight: true
            model: pages
            delegate: ItemDelegate {
                required property string modelData
                required property int index
                width: ListView.view.width
                text: modelData
                highlighted: selectedPage === index
                onClicked: selectedPage = index
            }
        }
        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.margins: 24
            Label { text: pages[selectedPage]; font.pixelSize: 30 }
            Label { text: selectedPage === 1 ? eventBridge.processNotice : "Live daemon stream (last 200 records). Tool-specific interpretation is pending."; wrapMode: Text.WordWrap; Layout.fillWidth: true }
            TextField { visible: selectedPage === 1; Layout.fillWidth: true; placeholderText: "Filter by app, backend, PID or instance"; onTextChanged: eventBridge.filterProcesses(text) }
            ListView {
                Layout.fillWidth: true
                Layout.fillHeight: true
                clip: true
                model: selectedPage === 1 ? eventBridge.processes : eventBridge.events
                delegate: Label {
                    required property string display
                    width: ListView.view.width
                    text: display
                    textFormat: Text.PlainText
                    wrapMode: Text.WrapAnywhere
                    padding: 6
                }
            }
            RowLayout {
                visible: selectedPage === 6 || selectedPage === 7
                Button { text: "Analyze with AI"; enabled: false }
                Button { text: "Prepare GitHub issue"; enabled: false }
                Button { text: "Prepare draft PR"; enabled: false }
            }
        }
    }
}
