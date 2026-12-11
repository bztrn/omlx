# SPDX-License-Identifier: Apache-2.0
cmake_minimum_required(VERSION 3.24)
project(omlx_engine LANGUAGES C CXX)

option(OMLX_ENGINE_BUILD_TESTS "Build the engine tests" ON)
option(OMLX_ENGINE_SANITIZE "Build with AddressSanitizer and UndefinedBehaviorSanitizer" OFF)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)
set(CMAKE_C_STANDARD 11)
set(CMAKE_C_STANDARD_REQUIRED ON)
set(CMAKE_C_EXTENSIONS OFF)
set(CMAKE_POSITION_INDEPENDENT_CODE ON)

find_package(MLX CONFIG REQUIRED)

if(OMLX_ENGINE_SANITIZE)
  add_compile_options(-fsanitize=address,undefined -fno-sanitize-recover=undefined
                      -fno-omit-frame-pointer)
  add_link_options(-fsanitize=address,undefined)
endif()

add_library(omlx_engine STATIC
  src/batch.cpp
  src/engine.cpp
  src/error.cpp
  src/json.cpp
  src/kv_cache.cpp
  src/llama.cpp
  src/nn.cpp)
target_include_directories(omlx_engine PUBLIC include PRIVATE src)
target_link_libraries(omlx_engine PUBLIC mlx)
target_compile_options(omlx_engine PRIVATE -Wall -Wextra -Wpedantic -Werror)

get_target_property(OMLX_MLX_LIBRARY mlx LOCATION)
get_filename_component(OMLX_MLX_LIBRARY_DIR "${OMLX_MLX_LIBRARY}" DIRECTORY)
file(WRITE "${CMAKE_CURRENT_BINARY_DIR}/mlx_library_dir.txt" "${OMLX_MLX_LIBRARY_DIR}")

install(TARGETS omlx_engine ARCHIVE DESTINATION lib)
install(FILES "${CMAKE_CURRENT_BINARY_DIR}/mlx_library_dir.txt" DESTINATION lib)

if(OMLX_ENGINE_BUILD_TESTS)
  enable_testing()
  add_subdirectory(tests)
endif()
