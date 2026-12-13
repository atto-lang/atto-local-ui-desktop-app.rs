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
            Label { text: "Prototype · daemon not connected"; Layout.rightMargin: 16 }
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
            Label { text: "No live data. Connect the Rust daemon model before enabling actions."; wrapMode: Text.WordWrap; Layout.fillWidth: true }
            RowLayout {
                visible: selectedPage === 6 || selectedPage === 7
                Button { text: "Analyze with AI"; enabled: false }
                Button { text: "Prepare GitHub issue"; enabled: false }
                Button { text: "Prepare draft PR"; enabled: false }
            }
            Item { Layout.fillHeight: true }
        }
    }
}
