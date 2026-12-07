// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Ditka contributors
#include <stddef.h>
#include <stdint.h>
static const size_t DITKA_QUICKLOOK_MAX_BYTES = 2 * 1024 * 1024;
char *ditka_quicklook_render(const uint8_t *bytes, size_t len, const char *title);
void ditka_quicklook_free(char *html);
