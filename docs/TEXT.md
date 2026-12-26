# How message text is shortened

This is not encryption. The method is here, the table and the program are public, there is no key, and every copy of OpenQTC can
read every message.

1. The text is taken as bytes (UTF-8). A line break is sent as byte 11, and byte 10 ends the text.
   A text that would not get shorter, or that has a byte 11 of its own, is sent as it is.
2. Each byte is sent bit by bit, the highest first. For every bit, eight contexts are looked up in a fixed table
   (`core/src/text.model`): the last 1, 2, 3, 4, 5 and 6 characters, the word so far, and that with the word before it. Capitals and small letters
   count as the same; which of the two it is, is one question of its own.
3. Each answer is a chance and how well it is known. Fixed weights, also in the table, make one chance of them.
4. An arithmetic coder writes the bit, with few bits for what was expected. Zero bytes at the end are left out.

Everything is in whole numbers, so all machines agree. How the table was made: `tools/text/README.md`. The program that defines
all of it: `core/src/text.rs`.

## Enough to write a decoder

**Contexts.** `mix(h, x)`: h = (h xor x) * 0x9E3779B1; then h xor (h >> 15). All on 32 bits, overflow dropped. The past starts as six line
breaks (byte 10), word 0, word before 0, case 0. After each character: its small form goes in front of the last six; a letter, digit,
apostrophe or byte from 128 up makes word = mix(word + 1, small form); anything else ends the word, if there is one: it becomes the word
before, and word = 0. Case = the last three characters, 2 bits each, newest lowest: 1 capital, 2 small, 0 neither.

- Contexts 0 to 5: h starts at 0; for i = 0 to 5, h = mix(h + i + 1, i-th last character) is context i.
- Context 6: mix(word xor 0x5555, last character). Context 7: mix(mix(word xor 0xAAAA, word before), last character).

**Questions.** `done` = 1 followed by the bits of this character so far, n of them. The node is `done`, except: with n = 2 and
done = binary 101 it is 0x100 + case; with n of 3 or more and done starting 101, it is binary 1010 followed by the last n - 3 bits, so
capitals and small letters share.

**The table.** 4608 weights, signed 16 bits, low byte first (9216 bytes): number ((set * 8 + context) * 8 + confidence). Then 524288
entries of 16 bits, low byte first, in groups of four. For context c with hash h: a = mix(mix(h, node), 0x1000 + c); the group is
the top 17 bits of a, the check the top 6 bits of a * 0xD6E8FEB9. In that group, the first entry that isn't empty and has this check
counts: 6 bits check (highest), 3 bits confidence, 7 bits chance; 0 in the last is empty. Its value is (chance - 64) * 32.

**The chance of a 1.** set = 8 * (1 + the highest context found, 0 if none) + n. Add up weight * value over the contexts found, shift right by 12
with the sign kept, and limit to -2047..2047; that is 256 * ln(p / (1 - p)). To get p * 65536: y = that + 2048,
i = y >> 7, f = y & 127, p = (P[i] * (128 - f) + P[i + 1] * f + 64) >> 7, with the 33 points P =
22, 36, 60, 98, 162, 267, 439, 720, 1179, 1921, 3108, 4971, 7812, 11955, 17625, 24743, 32768, 40793, 47911, 53581, 57724, 60565, 62428, 63615, 64357, 64816, 65097, 65269, 65374, 65438, 65476, 65500, 65514.

**The bits.** lo = 0, hi = 0xFFFFFFFF, x = the first four bytes, highest first, with zeros after the end. For each bit:
mid = lo + ((hi - lo) * p >> 16) on 64 bits. x <= mid: the bit is 1 and hi = mid; else it is 0 and lo = mid + 1. While lo and hi have the same
top byte, shift all three left by 8, with 0 into lo, 255 into hi and the next byte into x. Byte 10 is the end.

**To check a decoder**, in hex: `c2799109` is "Hello!"; `c625cd6f223cf06d97f8532d6c57982e` is "Good morning, QSL and 73 de N0CALL";
`48d7e84b4a87f9b76705aa6c2bd475` is "Two lines", a line break, "Grüße".

## What it saves

Measured on about 590 typed messages of 51 characters on average that were not used for the table: 29936 bytes became 9971, that is
2.66 bits a character instead of 8.
