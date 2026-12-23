import QtQuick
import QtQuick.Window
import folioprobe

// Probe screen. Left half of a tap: partial change (200x200). Right half: next full page.
// EXIT box, top right, quits.
Window {
    id: win
    width: 1404
    height: 1872
    visible: true
    title: "folio-probe"
    color: "white"

    PageItem {
        id: page
        anchors.fill: parent

        MouseArea {
            anchors.fill: parent
            onClicked: function (mouse) {
                if (mouse.x < win.width / 2)
                    page.partialTap(mouse.x, mouse.y);
                else
                    page.swapPage();
            }
        }
    }

    // CLEAN box, bottom right: full ghost-free refresh (page.cleanPage()).
    Rectangle {
        x: win.width - 200
        y: win.height - 200
        width: 200
        height: 200
        color: "white"
        border.color: "black"
        border.width: 4
        z: 10

        Text {
            anchors.centerIn: parent
            text: "CLEAN"
            font.pixelSize: 48
            font.bold: true
            color: "black"
        }

        MouseArea {
            anchors.fill: parent
            onClicked: page.cleanPage()
        }
    }

    // Drawn above the page; its own MouseArea takes the tap first.
    Rectangle {
        id: exitBox
        x: win.width - 200
        y: 0
        width: 200
        height: 200
        color: "white"
        border.color: "black"
        border.width: 4
        z: 10

        Text {
            anchors.centerIn: parent
            text: "EXIT"
            font.pixelSize: 56
            font.bold: true
            color: "black"
        }

        MouseArea {
            anchors.fill: parent
            onClicked: Qt.quit()
        }
    }
}
