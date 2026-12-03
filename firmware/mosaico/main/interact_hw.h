#pragma once

#include "cJSON.h"
#include "confirm_ctrl.h"
#include <stdbool.h>
#include <stdint.h>

void rg_interact_start(void);
void rg_interact_set_active(bool active);
void rg_interact_apply_snapshot(const cJSON *snapshot, uint64_t now);
void rg_interact_set_pad_hint(const rg_pad_led_hint *hint);
void rg_interact_read_pads(bool *left, bool *right);
