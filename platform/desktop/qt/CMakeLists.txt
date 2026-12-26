cmake_minimum_required(VERSION 3.21)
project(indiemesh-gui VERSION 0.1.0 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)
set(CMAKE_AUTORCC ON)

find_package(Qt6 6.4 REQUIRED COMPONENTS Widgets Network)

# One catalogue for every platform: the files of i18n/ are compiled in.
set(CATALOGUE_DIR ${CMAKE_CURRENT_SOURCE_DIR}/../../../i18n)
foreach(lang en de es fr it tr ru pt pl nl zh ja)
  configure_file(${CATALOGUE_DIR}/${lang}.json ${CMAKE_CURRENT_BINARY_DIR}/${lang}.json COPYONLY)
endforeach()
configure_file(resources.qrc ${CMAKE_CURRENT_BINARY_DIR}/resources.qrc COPYONLY)

add_executable(indiemesh-gui
  main.cpp
  background.cpp
  background.h
  mainwindow.cpp
  switchbutton.h
  chatwindow.cpp
  mainwindow.h
  controlclient.cpp
  controlclient.h
  strings.cpp
  strings.h
  ${CMAKE_CURRENT_BINARY_DIR}/resources.qrc)
target_link_libraries(indiemesh-gui PRIVATE Qt6::Widgets Qt6::Network)
target_compile_definitions(indiemesh-gui PRIVATE INDIEMESH_VERSION="${PROJECT_VERSION}")
if(WIN32)
  target_sources(indiemesh-gui PRIVATE app.rc)
  set_target_properties(indiemesh-gui PROPERTIES WIN32_EXECUTABLE ON)
endif()

enable_testing()
add_test(NAME screens COMMAND indiemesh-gui --selftest)
