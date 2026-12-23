import QtQuick
import QtQuick.Window
import folioshell

// The shell's only screen: the page, full size, portrait. Touch and pen are
// handled by the PageView item itself (C++); QML adds nothing else yet.
Window {
    id: win
    width: 1404
    height: 1872
    visible: true
    title: "folio-shell"
    color: "white"

    PageView {
        objectName: "page"
        anchors.fill: parent
    }
}
