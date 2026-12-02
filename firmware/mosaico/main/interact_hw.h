#pragma once

#include "cJSON.h"
#include <stdbool.h>
#include <stdint.h>

void rg_interact_start(void);
void rg_interact_set_active(bool active);
void rg_interact_apply_snapshot(const cJSON *snapshot, uint64_t now);
