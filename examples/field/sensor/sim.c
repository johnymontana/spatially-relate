/* Host test harness. The firmware-size control compiles only rule.c. */
#include <assert.h>
#include <stdio.h>
#include <time.h>
#include "rule.c"

static struct device board;

int main(void) {
    uint8_t a[BYTES], b[BYTES];
    assert(fread(a,1,BYTES,stdin)==BYTES);
    assert(fread(b,1,BYTES,stdin)==BYTES);
    const uint32_t now=1800000010;
    assert(activate(&board,a,now,0));
    assert(!activate(&board,b,now,1));
    assert(number(board.slots[board.active]+8)==1);
    assert(observe(&board,1,now,5000,0,1));
    assert(activate(&board,b,now,0));
    assert(!activate(&board,a,now,0));
    assert(!activate(&board,b,now,0));
    assert(evaluate(&board,5000,350,1,number(b+16))==EXPIRED);
    assert(evaluate(&board,20000,0,1,now)==OUTSIDE);
    for (int i=1;i<QUEUE;i++) assert(observe(&board,i+1,now+i,5000,0,1));
    assert(!observe(&board,9,now,0,0,0));
    for (unsigned i=0;i<board.count;i++) {
        const struct report e=board.pending[i];
        printf("event %u %u %u %u %u\n",e.id,e.time,e.version,e.zone,e.decision);
    }
    int x,y,accuracy;
    while (scanf("%d %d %d",&x,&y,&accuracy)==3)
        printf("decision %d\n",evaluate(&board,x,y,accuracy,now));
    volatile uint32_t checksum=0;
    const clock_t start=clock();
    for (int i=0;i<1000000;i++) checksum+=evaluate(&board,(int16_t)(4000+i%2000),350,1,now);
    printf("ram %zu\nlatency_ns %.3f\nchecksum %u\n",sizeof(board),
           1000.0*(clock()-start)/CLOCKS_PER_SEC,checksum);
}
