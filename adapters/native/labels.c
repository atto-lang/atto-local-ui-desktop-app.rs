#include "labels.h"
#include <stdint.h>
#include <string.h>

int atto_label_valid(const char *s, size_t limit) {
    if (!s || !*s) return 0;
    size_t n = strlen(s);
    if (n > limit) return 0;
    const unsigned char *p = (const unsigned char *)s;
    for (size_t i = 0; i < n;) {
        uint32_t cp = p[i++];
        unsigned more = 0;
        uint32_t min = 0;
        if (cp < 0x80) { /* ASCII */ }
        else if (cp >= 0xc2 && cp <= 0xdf) { cp &= 0x1f; more = 1; min = 0x80; }
        else if (cp >= 0xe0 && cp <= 0xef) { cp &= 0x0f; more = 2; min = 0x800; }
        else if (cp >= 0xf0 && cp <= 0xf4) { cp &= 7; more = 3; min = 0x10000; }
        else return 0;
        if (more > n-i) return 0;
        while (more--) {
            unsigned char b = p[i++];
            if ((b & 0xc0) != 0x80) return 0;
            cp = (cp << 6) | (b & 0x3f);
        }
        if (cp < min || cp > 0x10ffff || (cp >= 0xd800 && cp <= 0xdfff) ||
            cp < 32 || (cp >= 127 && cp <= 159)) return 0;
    }
    return 1;
}

int atto_label_escape(const char *s, char *out, size_t cap) {
    if (!s || !out || !cap) return -1;
    size_t used = 0;
    for (; *s; ++s) {
        size_t need = (*s == '"' || *s == '\\') ? 2 : 1;
        if (need >= cap - used) return -1;
        if (need == 2) out[used++] = '\\';
        out[used++] = *s;
    }
    out[used] = 0;
    return 0;
}
