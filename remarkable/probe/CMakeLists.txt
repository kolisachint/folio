cmake_minimum_required(VERSION 3.16)
project(folio_probe VERSION 0.1 LANGUAGES CXX)

# Throwaway measurement tool for the reMarkable 2. Not verified on device.
# Build per https://developer.remarkable.com/documentation/qt_epaper

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

find_package(Qt6 REQUIRED COMPONENTS Quick Gui)
qt_standard_project_setup(REQUIRES 6.5)

qt_add_executable(folio-probe
    main.cpp
    page_item.cpp
    page_item.h
    pen_reader.cpp
    pen_reader.h
)

qt_add_qml_module(folio-probe
    URI folioprobe
    VERSION 1.0
    QML_FILES Main.qml
)

target_link_libraries(folio-probe PRIVATE
    Qt6::Quick
    Qt6::Gui
    ${CMAKE_DL_LIBS}
)
