# SPDX-License-Identifier: Apache-2.0
set(OMLX_GOLDEN_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../../../tests/conformance/goldens/unit/engine"
    CACHE PATH "Directory that holds the engine goldens")

foreach(name test_json test_kv_cache test_llama)
  add_executable(${name} ${name}.cpp)
  target_link_libraries(${name} PRIVATE omlx_engine)
  target_include_directories(${name} PRIVATE ../src)
  target_compile_definitions(${name} PRIVATE OMLX_GOLDEN_DIR="${OMLX_GOLDEN_DIR}")
  target_compile_options(${name} PRIVATE -Wall -Wextra -Wpedantic -Werror)
  add_test(NAME ${name} COMMAND ${name})
endforeach()
