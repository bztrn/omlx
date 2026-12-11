/* SPDX-License-Identifier: Apache-2.0 */
#include "omlx_engine.h"

_Static_assert(sizeof(omlx_status) == 4, "omlx_status is 32 bits");
_Static_assert(offsetof(omlx_token_event, struct_size) == 0, "struct_size comes first");

int main(void) { return omlx_abi_version() == OMLX_ENGINE_ABI_VERSION ? 0 : 1; }
