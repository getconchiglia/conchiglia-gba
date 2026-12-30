/* A game in C, as GCC compiles it for the GBA: it uses memory in ways that Rust does not. */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define IO16(at) (*(volatile uint16_t *)(0x04000000 + (at)))
#define IO32(at) (*(volatile uint32_t *)(0x04000000 + (at)))
#define PALETTE ((volatile uint16_t *)0x05000000)
#define VRAM ((volatile uint16_t *)0x06000000)
#define OAM ((volatile uint16_t *)0x07000000)
#define FAST __attribute__((section(".iwram"), long_call, target("arm"), noinline))

static int failures;

static void say(const char *what, int is_right) {
    char *out = (char *)0x04FFF600;
    int len = snprintf(out, 250, "@@ %s %s", is_right ? "ok" : "FAIL", what);
    (void)len;
    failures += !is_right;
    IO16(0xFFF700) = 0x103;
}

static volatile uint32_t frames, lines;
typedef void (*handler)(void);
#define HANDLER (*(volatile handler *)0x03007FFC)
#define SEEN (*(volatile uint16_t *)0x03007FF8)

/* Without a change of mode, in the small memory, and quick. */
FAST static void on_interruption(void) {
    uint16_t flags = IO16(0x200) & IO16(0x202);
    if (flags & 1) frames++;
    if (flags & 2) lines++;
    SEEN |= flags;
    IO16(0x202) = flags;
}

static void bios_wait(void) {
    __asm__ volatile("swi 5" ::: "r0", "r1", "r2", "r3", "memory");
}

struct sprite { uint16_t a, b, c, d; };
static struct sprite sprites[128] __attribute__((section(".ewram")));
static const int16_t table_a[] = {1, -2, 3, -4}, table_b[] = {100, 200, -300, 400};
static const struct { const char *name; int32_t value; const int16_t *table; } things[4] = {
    {"one", 1, table_a}, {"two", -2, table_b}, {"three", 3, table_a + 2}, {"four", -4, table_b + 1},
};

FAST static uint32_t mix(const uint32_t *from, uint32_t *to, int count) {
    uint32_t sum = 0;
    while (count--) {
        uint32_t value = *from++;
        sum = (sum << 5 | sum >> 27) ^ value;
        *to++ = sum;
    }
    return sum;
}

static int by_size(const void *a, const void *b) {
    return *(const int *)a - *(const int *)b;
}

int main(void) {
    IO16(0xFFF780) = 0xC0DE;
    HANDLER = on_interruption;
    IO16(4) = 1 << 3;
    IO16(0x200) = 1;
    IO16(0x208) = 1;

    volatile int which = 0;
    int sum = 0;
    for (int i = 0; i < 4; i++) sum += things[i + which].table[1 - which] * things[i].value;
    say("tables that point to tables", sum == -2 - 400 - 12 + 1200);
    say("text", strcmp(things[2 + which].name, "three") == 0 && strlen(things[3].name) == 4);

    /* Structures in the memory of the picture, with all kinds of access. */
    memset(sprites, 0, sizeof sprites);
    for (int i = 0; i < 128; i++) {
        sprites[i].a = i * 3;
        sprites[i].b = i * 5 | 0x4000;
        sprites[i].c = i;
    }
    memcpy((void *)OAM, sprites, sizeof sprites);
    say("sprites by memcpy", memcmp((void *)OAM, sprites, sizeof sprites) == 0);
    for (int i = 0; i < 256; i++) PALETTE[i] = i * 0x0842;
    sum = 0;
    for (int i = 0; i < 256; i++) sum += PALETTE[i];
    int wanted = 0;
    for (int i = 0; i < 256; i++) wanted += (uint16_t)(i * 0x0842);
    say("colors", sum == wanted);
    IO16(0) = 0x0403;
    for (int i = 0; i < 240 * 160; i++) VRAM[i] = i * 7;
    sum = 0;
    for (int i = 0; i < 240 * 160; i++) sum += VRAM[i] != (uint16_t)(i * 7);
    say("a whole picture", sum == 0);
    IO16(0) |= 0x1000;
    IO16(0) &= ~0x0400;
    IO16(0) ^= 0x0040;
    say("changes of a register", IO16(0) == 0x1043);

    uint32_t *memory = malloc(4096 * 4);
    uint32_t found = mix((const uint32_t *)0x08000000, memory, 4096);
    uint32_t again = 0;
    for (int i = 0; i < 4096; i++) {
        uint32_t value = ((const volatile uint32_t *)0x08000000)[i];
        again = (again << 5 | again >> 27) ^ value;
    }
    say("the cartridge, from two places", found == again && memory[4095] == found);

    int *numbers = malloc(500 * sizeof(int));
    srand(7);
    for (int i = 0; i < 500; i++) numbers[i] = rand() % 10000;
    qsort(numbers, 500, sizeof(int), by_size);
    int is_sorted = 1;
    for (int i = 1; i < 500; i++) is_sorted &= numbers[i - 1] <= numbers[i];
    say("sorted", is_sorted);

    char text[64];
    snprintf(text, sizeof text, "%d %s %.3f %08lx", -12345, "gba", 3.14159, 0xBEEFul);
    say(text, strcmp(text, "-12345 gba 3.142 0000beef") == 0);

    /* Code that is written over, as games do with routines that they load. */
    uint32_t *place = malloc(64);
    place = (uint32_t *)(((uint32_t)place + 15) & ~15);
    uint32_t results = 0;
    for (int round = 1; round <= 5; round++) {
        uint32_t code[] = {0xE3A00000 | round, 0xE12FFF1E}; /* mov r0, #round; bx lr */
        IO32(0xD4) = (uint32_t)code;
        IO32(0xD8) = (uint32_t)place;
        IO32(0xDC) = 0x84000002;
        results = results * 10 + ((uint32_t(*)(void))place)();
    }
    say("code that changes", results == 12345);

    uint32_t before = frames;
    IO16(4) = 1 << 3 | 1 << 4;
    IO16(0x200) = 3;
    lines = 0;
    while (frames < before + 4) {
    }
    say("interruptions while it works", lines > 228 * 3 - 4 && lines < 228 * 4 + 4);
    before = frames;
    for (int i = 0; i < 30; i++) bios_wait();
    say("half a second", frames - before == 30);
    IO16(0x208) = 0;
    before = frames;
    while (IO16(6) != 100) {
    }
    while (IO16(6) != 99) {
    }
    say("no interruptions", frames == before);
    say(failures ? "something" : "all", failures == 0);
    memcpy((void *)0x04FFF600, "@@ END", 7);
    IO16(0xFFF700) = 0x103;
    for (;;) {
    }
}
