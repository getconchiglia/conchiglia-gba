#!/usr/bin/env python3
"""Writes hundreds of functions in C that call each other, for games/far.c. ALL is the name of the
table with all of them.
Usage: games/far.py >functions.c"""
import random

COUNT = 1200
random.seed(1)

# Those with 32 bits only call each other.
ARM = {i for i in range(COUNT) if i % 7 == 3}


def body(number):
    """Makes the lines of a function. All that it calls comes before."""
    lines = []
    is_arm = number in ARM
    near = [i for i in range(max(0, number - 400), number) if (i in ARM) == is_arm]
    calls = 0
    for _ in range(random.randint(3, 9)):
        kind = random.randrange(7)
        big = random.getrandbits(32)
        shift = random.randint(1, 31)
        if kind == 0:
            lines.append(f"a = (a ^ 0x{big:08x}u) + b;")
        elif kind == 1:
            lines.append(f"b += a << {shift} | a >> {32 - shift};")
        elif kind == 2:
            lines.append(
                f"for (int i = 0; i < {random.randint(2, 6)}; i++) "
                f"{{ a = a * 0x{big | 1:08x}u + i; b ^= a >> {shift}; }}"
            )
        elif kind == 3:
            lines.append(f"if (a & {1 << shift}u) b -= 0x{big:08x}u; else a += b * 5;")
        elif kind == 4 and near and calls < 2:
            # Few levels, or it would never end.
            to = random.choice([i for i in near if LEVEL[i] < 5] or [near[0]])
            LEVEL[number] = max(LEVEL[number], LEVEL[to] + 1)
            lines.append(f"a ^= f{to}(b, a + {shift});")
            calls += 1
        elif kind == 5:
            cases = " ".join(
                f"case {i}: a {random.choice('+-^')}= 0x{random.getrandbits(32):08x}u; "
                f"{random.choice(['break;', 'b += a; break;', ''])}"
                for i in range(6)
            )
            lines.append(f"switch (b >> {shift} & 7) {{ {cases} default: b = ~b; }}")
        else:
            lines.append(f"b = b + (a & 0xFFFF{random.getrandbits(16):04x}u);")
    return lines


def cases(number):
    """A function that is longer than what an instruction reaches: one of many cases, in any order,
    a few times. How far they are decides how the compiler finds them."""
    count = random.choice([40, 90, 200])
    lines = [f"for (int i = 0; i < 5; i++) switch ((a ^ b) % {count + 3}u) {{"]
    for i in random.sample(range(count), count):
        big = random.getrandbits(32)
        end = random.choice(["break;", "break;", "continue;", ""])
        lines.append(f"case {i}: a = (a ^ 0x{big:08x}u) * {i + 3}u; b += a >> {i % 31 + 1}; {end}")
    lines.append("default: b = ~b * 3; }")
    return lines


LEVEL = [0] * COUNT
functions = [cases(i) if i % 40 == 9 else body(i) for i in range(COUNT)]

print("""#include <stdint.h>
typedef uint32_t (*function)(uint32_t, uint32_t);
#define HERE static __attribute__((noipa, used))
#define ARM __attribute__((target("arm")))
""")
for number, lines in enumerate(functions):
    arm = "ARM " if number in ARM else ""
    print(f"HERE {arm}uint32_t f{number}(uint32_t a, uint32_t b) {{")
    print("\n".join("    " + line for line in lines))
    print("    return a ^ b;\n}")
print("const function ALL[] = {")
print(", ".join(f"f{i}" for i in range(COUNT)))
print("};")
