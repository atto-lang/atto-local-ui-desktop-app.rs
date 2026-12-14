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

#define MAX_SEAL_BYTES (UINT64_C(64) * 1024 * 1024)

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
static void disable_seal(AttoLifecycle *p) {
    EVP_MD_CTX_free(p->digest); p->digest=NULL;
}
void atto_lifecycle_close(AttoLifecycle *p) {
    if(p->fd>=0){int fd=p->fd;p->fd=-1;(void)close(fd);}
    if(p->dirfd>=0){int fd=p->dirfd;p->dirfd=-1;(void)close(fd);}
    disable_seal(p);
}
static int write_all(int fd, const char *buf, size_t n) {
    size_t off=0; while(off<n){ssize_t w=write(fd,buf+off,n-off);if(w<0&&errno==EINTR)continue;if(w<=0)return -1;off+=(size_t)w;}
    return 0;
}
static int emit(AttoLifecycle *p,const char *phase) {
    if(p->fd<0||p->seq==UINT64_MAX||p->pid!=(long)getpid()) return -1;
    struct timespec ts; if(clock_gettime(CLOCK_REALTIME,&ts)||ts.tv_sec<0) return -1;
    char app_json[513], backend_json[129];
    if (atto_label_escape(p->app, app_json, sizeof app_json) || atto_label_escape(p->backend, backend_json, sizeof backend_json)) return -1;
    char buf[2048]; uint64_t next=p->seq+1;
    int n=snprintf(buf,sizeof buf,"{\"v\":1,\"instance\":\"%s\",\"pid\":%ld,\"seq\":%" PRIu64 ",\"timestamp_ms\":%" PRIu64 ",\"kind\":\"lifecycle\",\"data\":{\"phase\":\"%s\",\"identity\":{\"boot_id\":\"%s\",\"pid_namespace\":\"%s\",\"start_ticks\":%" PRIu64 "},\"app\":\"%s\",\"backend\":\"%s\"}}\n",p->instance,p->pid,next,(uint64_t)ts.tv_sec*1000+(uint64_t)ts.tv_nsec/1000000,phase,p->boot,p->ns,p->ticks,app_json,backend_json);
    if(n<=0||(size_t)n>=sizeof buf) return -1;
    if(write_all(p->fd,buf,(size_t)n)||fsync(p->fd)){atto_lifecycle_close(p);return -1;}
    p->seq=next;
    if(p->digest){
        if((uint64_t)n>MAX_SEAL_BYTES-p->synced_bytes||EVP_DigestUpdate(p->digest,buf,(size_t)n)!=1)disable_seal(p);
        else p->synced_bytes+=(uint64_t)n;
    }
    return 0;
}
int atto_lifecycle_open(AttoLifecycle *p,const char *dir,const char *app,const char *backend) {
    memset(p,0,sizeof *p); p->fd=-1; p->dirfd=-1;
    if(!dir||dir[0]!='/'||!atto_label_valid(app,256)||!atto_label_valid(backend,64))return -1;
    p->pid=(long)getpid(); if(identity(p)||uuid("/proc/sys/kernel/random/uuid",p->instance))return -1;
    strcpy(p->app,app);strcpy(p->backend,backend);
    int d=open(dir,O_RDONLY|O_DIRECTORY|O_NOFOLLOW|O_CLOEXEC);if(d<0)return -1;
    struct stat st;if(fstat(d,&st)||st.st_uid!=geteuid()||(st.st_mode&077)){close(d);return -1;}
    p->dirfd=d;
    char filename[44];snprintf(filename,sizeof filename,"%s.jsonl",p->instance);
    p->fd=openat(d,filename,O_WRONLY|O_APPEND|O_CREAT|O_EXCL|O_NOFOLLOW|O_CLOEXEC,0600);
    if(p->fd<0){atto_lifecycle_close(p);return -1;}
    p->digest=EVP_MD_CTX_new();
    if(p->digest&&EVP_DigestInit_ex(p->digest,EVP_sha256(),NULL)!=1)disable_seal(p);
    if(emit(p,"start")||fsync(d)){atto_lifecycle_close(p);return -1;}
    return 0;
}
int atto_lifecycle_heartbeat(AttoLifecycle *p){return emit(p,"heartbeat");}
int atto_lifecycle_exit(AttoLifecycle *p){int rc=emit(p,"exit");atto_lifecycle_close(p);return rc;}
int atto_lifecycle_exit_and_seal(AttoLifecycle *p) {
    int rc=-1, tmpfd=-1, created=0;
    char segment[44], final[48], tmp[85], nonce[37], hex[65], receipt[256];
    unsigned char digest[32]; unsigned int len=0;
    struct stat file, named, dir;
    if(emit(p,"exit")||!p->digest)goto out;
    snprintf(segment,sizeof segment,"%s.jsonl",p->instance);
    snprintf(final,sizeof final,"%s.seal.json",p->instance);
    if(uuid("/proc/sys/kernel/random/uuid",nonce))goto out;
    snprintf(tmp,sizeof tmp,".%s.%s.seal.tmp",p->instance,nonce);
    if(fstat(p->dirfd,&dir)||dir.st_uid!=geteuid()||(dir.st_mode&077)||
       fstat(p->fd,&file)||fstatat(p->dirfd,segment,&named,AT_SYMLINK_NOFOLLOW)||
       !S_ISREG(file.st_mode)||file.st_uid!=geteuid()||(file.st_mode&077)||file.st_nlink!=1||
       file.st_dev!=named.st_dev||file.st_ino!=named.st_ino||file.st_size<0||
       (uint64_t)file.st_size!=p->synced_bytes)goto out;
    if(EVP_DigestFinal_ex(p->digest,digest,&len)!=1||len!=sizeof digest)goto out;
    for(size_t i=0;i<sizeof digest;i++)snprintf(hex+2*i,3,"%02x",(unsigned)digest[i]);
    int writer=p->fd;p->fd=-1;
    if(close(writer)||fsync(p->dirfd))goto out;
    int n=snprintf(receipt,sizeof receipt,"{\"v\":1,\"instance\":\"%s\",\"segment\":\"%s\",\"bytes\":\"%" PRIu64 "\",\"sha256\":\"%s\"}\n",p->instance,segment,p->synced_bytes,hex);
    if(n<=0||(size_t)n>=sizeof receipt)goto out;
    tmpfd=openat(p->dirfd,tmp,O_WRONLY|O_CREAT|O_EXCL|O_NOFOLLOW|O_CLOEXEC,0600);
    if(tmpfd<0)goto out;
    created=1;
    if(write_all(tmpfd,receipt,(size_t)n)||fsync(tmpfd))goto out;
    int seal=tmpfd;tmpfd=-1;
    if(close(seal)||linkat(p->dirfd,tmp,p->dirfd,final,0))goto out;
    if(unlinkat(p->dirfd,tmp,0))goto out;
    created=0;
    if(fsync(p->dirfd))goto out;
    rc=0;
out:
    if(tmpfd>=0)(void)close(tmpfd);
    if(created)(void)unlinkat(p->dirfd,tmp,0);
    atto_lifecycle_close(p);
    return rc;
}
