# SPDX-License-Identifier: Apache-2.0
set(OMLX_GOLDEN_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../../../tests/conformance/goldens/unit/engine"
    CACHE PATH "Directory that holds the engine goldens")

add_executable(abi_c11 abi_c11.c)
target_link_libraries(abi_c11 PRIVATE omlx_engine)
target_compile_options(abi_c11 PRIVATE -Wall -Wextra -Wpedantic -Werror)
add_test(NAME abi_c11 COMMAND abi_c11)

foreach(name test_json test_kv_cache test_llama test_batch test_engine_parity test_engine_contract)
  add_executable(${name} ${name}.cpp)
  target_link_libraries(${name} PRIVATE omlx_engine)
  target_include_directories(${name} PRIVATE ../src)
  target_compile_definitions(${name} PRIVATE OMLX_GOLDEN_DIR="${OMLX_GOLDEN_DIR}")
  target_compile_options(${name} PRIVATE -Wall -Wextra -Wpedantic -Werror)
  add_test(NAME ${name} COMMAND ${name})
endforeach()
