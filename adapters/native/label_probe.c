#include "labels.h"
#include <stdio.h>
#include <string.h>
#include <stdlib.h>
static int hex(char c) {
    if (c >= '0' && c <= '9') return c-'0';
    if (c >= 'a' && c <= 'f') return c-'a'+10;
    return -1;
}
int main(void) {
    char line[4096];
    while (fgets(line,sizeof line,stdin)) {
        char *end; unsigned long limit=strtoul(line,&end,10);
        if (*end++!=' ') return 2;
        size_t n=strcspn(end,"\n");
        if (n%2 || n>=2048) return 2;
        char value[1024], out[2048];
        int nul=0;
        for (size_t i=0;i<n;i+=2) {
            int a=hex(end[i]), b=hex(end[i+1]); if(a<0||b<0)return 2;
            value[i/2]=(char)(16*a+b); if(!value[i/2])nul=1;
        }
        value[n/2]=0;
        if(nul || !atto_label_valid(value,limit)) { puts("reject"); continue; }
        if(atto_label_escape(value,out,sizeof out))return 3;
        printf("\"%s\"\n",out);
    }
    return ferror(stdin)?2:0;
}
