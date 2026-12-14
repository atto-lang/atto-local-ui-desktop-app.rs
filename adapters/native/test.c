#include "lifecycle.h"
#include <assert.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>
int main(int argc,char **argv){
    assert(argc==3); AttoLifecycle p;
    if(!strcmp(argv[2],"reject")){assert(atto_lifecycle_open(&p,argv[1],"app","llvm")!=0);return 0;}
    assert(atto_lifecycle_open(&p,argv[1],"native-service","llvm")==0);
    if(!strcmp(argv[2],"abrupt"))_exit(7);
    assert(atto_lifecycle_heartbeat(&p)==0);
    if(!strcmp(argv[2],"collision")){
        char path[4096];int n=snprintf(path,sizeof path,"%s/%s.seal.json",argv[1],p.instance);
        assert(n>0&&(size_t)n<sizeof path);FILE *f=fopen(path,"wx");assert(f);assert(fputs("existing\n",f)>=0);assert(fclose(f)==0);
        assert(atto_lifecycle_exit_and_seal(&p)!=0);
    }else if(!strcmp(argv[2],"seal"))assert(atto_lifecycle_exit_and_seal(&p)==0);
    else assert(atto_lifecycle_exit(&p)==0);
    assert(atto_lifecycle_heartbeat(&p)!=0);assert(atto_lifecycle_exit_and_seal(&p)!=0);
    assert(p.fd==-1&&p.dirfd==-1&&p.digest==NULL); return 0;
}
