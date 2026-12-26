/* Compact evaluator for one rectangular zone in Lab metres, positive north.
 * Wire format is fixed little-endian. Authentication and graph queries stay on the gateway. */
#include <stdint.h>

enum { BYTES=40, QUEUE=8, DIRECT=0, DETOUR=1, REVIEW=2, OUTSIDE=3, EXPIRED=4 };
struct report {
    uint32_t id, time, version;
    uint16_t zone;
    uint8_t decision, reserved;
};
struct device {
    uint8_t slots[2][BYTES], active, count;
    struct report pending[QUEUE];
};
static uint16_t word(const uint8_t *p) {
    return (uint16_t)(p[0] | ((uint16_t)p[1]<<8));
}
static uint32_t number(const uint8_t *p) {
    return word(p) | ((uint32_t)word(p+2)<<16);
}
static int bound(const uint8_t *p) {
    const int n=word(p);
    return n>=32768 ? n-65536 : n;
}
static int ordered(const uint8_t *p) {
    return bound(p)<bound(p+4) && bound(p+2)<bound(p+6);
}

/* A trusted gateway supplies only verified 40-byte records. A real device must
 * authenticate that channel and commit its own flash pointer safely. */
int activate(struct device *d, const uint8_t r[BYTES], uint32_t now, int interrupt) {
    const uint8_t *current=d->slots[d->active];
    if (number(r)!=0x31465253 || word(r+4)!=1 || word(r+6)!=10 ||
        number(r+8)<=number(current+8) || now<number(r+12) || now>=number(r+16) ||
        word(r+20)!=1 || word(r+22)!=1 || !ordered(r+24) || !ordered(r+32)) return 0;
    for (int i=0;i<4;i+=2)
        if (bound(r+32+i)<bound(r+24+i) || bound(r+36+i)>bound(r+28+i)) return 0;
    const unsigned next=1-d->active;
    for (int i=0;i<BYTES;i++) d->slots[next][i]=r[i];
    if (interrupt) return 0;
    d->active=(uint8_t)next;
    return 1;
}

int evaluate(const struct device *d, int16_t x, int16_t y, uint16_t accuracy, uint32_t now) {
    const uint8_t *r=d->slots[d->active];
    if (!number(r+8) || now<number(r+12) || now>=number(r+16)) return EXPIRED;
    const int gap=(int)accuracy+2; /* fix and boundary quantization, rounded out */
    if (x-gap<bound(r+24) || y-gap<bound(r+26) || x+gap>bound(r+28) || y+gap>bound(r+30))
        return OUTSIDE;
    if (x+gap<bound(r+32) || y+gap<bound(r+34) || x-gap>bound(r+36) || y-gap>bound(r+38))
        return DIRECT;
    if (x-gap>bound(r+32) && y-gap>bound(r+34) && x+gap<bound(r+36) && y+gap<bound(r+38))
        return DETOUR;
    return REVIEW;
}

/* Backpressure, never overwrite an unacknowledged event. */
int observe(struct device *d, uint32_t id, uint32_t now, int16_t x, int16_t y, uint16_t accuracy) {
    if (d->count==QUEUE) return 0;
    const uint8_t *r=d->slots[d->active];
    d->pending[d->count++]=(struct report){id,now,number(r+8),word(r+20),
        (uint8_t)evaluate(d,x,y,accuracy,now),0};
    return 1;
}
