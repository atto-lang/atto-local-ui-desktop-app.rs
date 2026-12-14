#include "lifecycle.h"
#include <assert.h>
#include <string.h>
#include <unistd.h>
int main(int argc,char **argv){
    assert(argc==3); AttoLifecycle p;
    if(!strcmp(argv[2],"reject")){assert(atto_lifecycle_open(&p,argv[1],"app","llvm")!=0);return 0;}
    assert(atto_lifecycle_open(&p,argv[1],"native-service","llvm")==0);
    if(!strcmp(argv[2],"abrupt"))_exit(7);
    assert(atto_lifecycle_heartbeat(&p)==0);assert(atto_lifecycle_exit(&p)==0);
    assert(atto_lifecycle_heartbeat(&p)!=0); return 0;
}
