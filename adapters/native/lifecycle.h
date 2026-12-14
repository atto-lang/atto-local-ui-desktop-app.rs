#ifndef ATTO_LIFECYCLE_H
#define ATTO_LIFECYCLE_H
#include <stdint.h>
typedef struct {
    int fd;
    uint64_t seq, ticks;
    long pid;
    char instance[37], boot[37], ns[128], app[257], backend[65];
} AttoLifecycle;
/* Caller owns one publisher and serializes calls on a host maintenance path. */
int atto_lifecycle_open(AttoLifecycle *p, const char *dir, const char *app, const char *backend);
int atto_lifecycle_heartbeat(AttoLifecycle *p);
int atto_lifecycle_exit(AttoLifecycle *p);
void atto_lifecycle_close(AttoLifecycle *p);
#endif
