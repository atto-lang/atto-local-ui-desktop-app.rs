#ifndef ATTO_LIFECYCLE_LABELS_H
#define ATTO_LIFECYCLE_LABELS_H
#include <stddef.h>
/* Strict scalar UTF-8 validation, no controls. Embedded NUL cannot be expressed
 * by the existing C string API; callers must reject it before conversion. */
int atto_label_valid(const char *s, size_t limit);
/* Escape a previously validated label for a JSON string body (no quotes). */
int atto_label_escape(const char *s, char *out, size_t cap);
#endif
