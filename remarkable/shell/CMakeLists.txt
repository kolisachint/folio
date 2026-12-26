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
    sleep_policy.h
    sleeper.h
    sleeper.cpp
    pen/pen_reader.h
    pen/pen_reader.cpp
    pen/pen_thin.h
    pen/ink.h
    pen/mode_plan.h
    pen/contact.h
    pen/pen_config.h
    pen/palm.h
    pen/screen_modes.h
    pen/screen_modes.cpp
    pen/pen_surface.h
    pen/pen_surface.cpp
)

# The pen module (pen/) and the shell (here) include each other's headers by
# their plain names; protocol.h stays with the shell.
target_include_directories(folio-shell PRIVATE ${CMAKE_CURRENT_SOURCE_DIR} ${CMAKE_CURRENT_SOURCE_DIR}/pen)

qt_add_qml_module(folio-shell
    URI folioshell
    VERSION 1.0
    QML_FILES Main.qml
)

target_link_libraries(folio-shell PRIVATE
    Qt6::Quick
    Qt6::Gui
)

# Only for tests/shell-smoke.py on a computer: no device check, and touch, pen
# and screenshots come from standard input. Never set for the tablet.
option(FOLIO_HOST_TEST "Build the shell for its host test" OFF)
if(FOLIO_HOST_TEST)
    find_package(Qt6 REQUIRED COMPONENTS Test)
    target_sources(folio-shell PRIVATE tests/host_driver.h tests/host_driver.cpp)
    target_compile_definitions(folio-shell PRIVATE FOLIO_HOST_TEST)
    target_link_libraries(folio-shell PRIVATE Qt6::Test)
endif()
target_link_libraries(folio-shell PRIVATE ${CMAKE_DL_LIBS})
