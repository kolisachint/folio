cmake_minimum_required(VERSION 3.16)
project(folio_shell VERSION 0.1 LANGUAGES CXX)

# folio-shell: the screen, touch and pen half of Folio on the reMarkable 2.
# Qt 6 Quick and Gui only. Not verified on device yet: CI builds it.
# Build per https://developer.remarkable.com/documentation/qt_epaper

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

find_package(Qt6 REQUIRED COMPONENTS Quick Gui)
qt_standard_project_setup(REQUIRES 6.5)

qt_add_executable(folio-shell
    main.cpp
    protocol.h
    systemd_notify.h
    core_link.h
    core_link.cpp
    page_view.h
    page_view.cpp
    pen_reader.h
    pen_reader.cpp
)

qt_add_qml_module(folio-shell
    URI folioshell
    VERSION 1.0
    QML_FILES Main.qml
)

target_link_libraries(folio-shell PRIVATE
    Qt6::Quick
    Qt6::Gui
)
