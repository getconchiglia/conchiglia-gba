/* A game with three copies of the functions from far.py: one where the hypervisor always has them
   in memory, and two farther away. All of them have to give the same results. */
#include <stdint.h>

#define IO16(at) (*(volatile uint16_t *)(0x04000000 + (at)))
typedef uint32_t (*function)(uint32_t, uint32_t);
extern const function near[COUNT], middle[COUNT], far[COUNT];
static volatile uint32_t frames;

__attribute__((section(".iwram"), target("arm"))) static void on_interruption(void) {
    frames++;
    *(volatile uint16_t *)0x03007FF8 |= 1;
    IO16(0x202) = 1;
}

static void say(const char *text) {
    volatile char *out = (volatile char *)0x04FFF600;
    do {
        *out++ = *text;
    } while (*text++);
    IO16(0xFFF700) = 0x103;
}

static void start(void) {
    *(void (**)(void))0x03007FFC = on_interruption;
    IO16(4) = 8;
    IO16(0x200) = 1;
    IO16(0x208) = 1;
}

static void finish(const char *what, int wrong) {
    char text[64] = "@@ FAIL far code ";
    if (!wrong) {
        text[3] = 'o', text[4] = 'k', text[5] = ' ', text[6] = ' ';
    }
    char *to = text + 17;
    while ((*to++ = *what++)) {
    }
    to[-1] = ' ';
    for (int digit = 12; digit >= 0; digit -= 4) {
        *to++ = "0123456789ABCDEF"[wrong >> digit & 15];
    }
    *to = 0;
    say(text);
}

static void end(void) {
    say(frames > 1 ? "@@ ok the interruptions went on" : "@@ FAIL no interruptions");
    say("@@ END");
    for (;;) {
    }
}

static int compare(const function *copy) {
    int wrong = 0;
    uint32_t a = 1, b = 2;
    for (int i = 0; i < COUNT * 4; i++) {
        /* From one end to the other, and then all over the place. */
        int which = i < COUNT ? i : (a ^ b) % COUNT;
        uint32_t right = near[which](a, b);
        wrong += copy[which](a, b) != right;
        b = a;
        a = right * 0x9E3779B1u + i;
    }
    return wrong;
}

int main(void) {
    start();
    finish("in the middle", compare(middle));
    finish("at the end", compare(far));
    end();
}
