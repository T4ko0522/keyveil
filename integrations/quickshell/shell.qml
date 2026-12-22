import Quickshell
import Quickshell.Io
import QtQuick

PanelWindow {
    anchors { top: true; left: true; right: true }
    implicitHeight: 28
    color: "black"

    Text {
        id: label
        anchors.centerIn: parent
        color: "white"
        textFormat: Text.PlainText
    }

    Process {
        id: status
        command: ["keyveil", "status", "--watch"]
        running: true
        stdout: SplitParser {
            onRead: data => label.text = data
        }
        onExited: {
            label.text = ""
            reconnect.restart()
        }
    }

    Timer {
        id: reconnect
        interval: 1000
        onTriggered: status.running = true
    }
}
