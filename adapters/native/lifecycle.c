#define _GNU_SOURCE
#include "lifecycle.h"
#include "labels.h"
#include <errno.h>
#include <fcntl.h>
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

static int read_text(const char *path, char *buf, size_t cap) {
    FILE *f=fopen(path,"r"); if (!f) return -1;
    size_t n=fread(buf,1,cap-1,f); int bad=ferror(f)||!feof(f); fclose(f);
    if (bad||!n) return -1;
    while(n && buf[n-1]=='\n') --n;
    buf[n]=0; return 0;
}
static int uuid(const char *path, char out[37]) {
    char buf[64]; if(read_text(path,buf,sizeof buf)||strlen(buf)!=36) return -1;
    for(size_t i=0;i<36;i++) if ((i==8||i==13||i==18||i==23)?buf[i]!='-':!strchr("0123456789abcdef",buf[i])) return -1;
    memcpy(out,buf,37); return 0;
}
static int identity(AttoLifecycle *p) {
    char stat[4096]; if(read_text("/proc/self/stat",stat,sizeof stat)) return -1;
    char *end=strrchr(stat,')'); if(!end||end[1]!=' ') return -1;
    char *save=NULL,*field=strtok_r(end+2," ",&save);
    for(int i=0;i<19 && field;i++) field=strtok_r(NULL," ",&save);
    if(!field||!*field||strspn(field,"0123456789")!=strlen(field)) return -1;
    errno=0; p->ticks=strtoull(field,NULL,10); if(errno||!p->ticks) return -1;
    ssize_t n=readlink("/proc/self/ns/pid",p->ns,sizeof p->ns-1);
    if(n<=6||n>=(ssize_t)sizeof p->ns-1) return -1;
    p->ns[n]=0;
    if(strncmp(p->ns,"pid:[",5)||p->ns[n-1]!=']'||strspn(p->ns+5,"0123456789")!=(size_t)n-6) return -1;
    return uuid("/proc/sys/kernel/random/boot_id",p->boot);
}
void atto_lifecycle_close(AttoLifecycle *p) { if(p->fd>=0){int fd=p->fd;p->fd=-1;(void)close(fd);} }
static int emit(AttoLifecycle *p,const char *phase) {
    if(p->fd<0||p->seq==UINT64_MAX||p->pid!=(long)getpid()) return -1;
    struct timespec ts; if(clock_gettime(CLOCK_REALTIME,&ts)||ts.tv_sec<0) return -1;
    char app_json[513], backend_json[129];
    if (atto_label_escape(p->app, app_json, sizeof app_json) || atto_label_escape(p->backend, backend_json, sizeof backend_json)) return -1;
    char buf[2048]; uint64_t next=p->seq+1;
    int n=snprintf(buf,sizeof buf,"{\"v\":1,\"instance\":\"%s\",\"pid\":%ld,\"seq\":%" PRIu64 ",\"timestamp_ms\":%" PRIu64 ",\"kind\":\"lifecycle\",\"data\":{\"phase\":\"%s\",\"identity\":{\"boot_id\":\"%s\",\"pid_namespace\":\"%s\",\"start_ticks\":%" PRIu64 "},\"app\":\"%s\",\"backend\":\"%s\"}}\n",p->instance,p->pid,next,(uint64_t)ts.tv_sec*1000+(uint64_t)ts.tv_nsec/1000000,phase,p->boot,p->ns,p->ticks,app_json,backend_json);
    if(n<=0||(size_t)n>=sizeof buf) return -1;
    size_t off=0; while(off<(size_t)n){ssize_t w=write(p->fd,buf+off,(size_t)n-off);if(w<0&&errno==EINTR)continue;if(w<=0)goto fail;off+=(size_t)w;}
    if(fsync(p->fd))goto fail;
    p->seq=next; return 0;
fail: atto_lifecycle_close(p); return -1;
}
int atto_lifecycle_open(AttoLifecycle *p,const char *dir,const char *app,const char *backend) {
    memset(p,0,sizeof *p); p->fd=-1;
    if(!dir||dir[0]!='/'||!atto_label_valid(app,256)||!atto_label_valid(backend,64))return -1;
    p->pid=(long)getpid(); if(identity(p)||uuid("/proc/sys/kernel/random/uuid",p->instance))return -1;
    strcpy(p->app,app);strcpy(p->backend,backend);
    int d=open(dir,O_RDONLY|O_DIRECTORY|O_NOFOLLOW|O_CLOEXEC);if(d<0)return -1;
    struct stat st;if(fstat(d,&st)||st.st_uid!=geteuid()||(st.st_mode&077)){close(d);return -1;}
    char filename[44];snprintf(filename,sizeof filename,"%s.jsonl",p->instance);
    p->fd=openat(d,filename,O_WRONLY|O_CREAT|O_EXCL|O_NOFOLLOW|O_CLOEXEC,0600);
    if(p->fd<0){close(d);return -1;}
    if(emit(p,"start")||fsync(d)){atto_lifecycle_close(p);close(d);return -1;}
    close(d);return 0;
}
int atto_lifecycle_heartbeat(AttoLifecycle *p){return emit(p,"heartbeat");}
int atto_lifecycle_exit(AttoLifecycle *p){int rc=emit(p,"exit");atto_lifecycle_close(p);return rc;}
