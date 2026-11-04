/* Dump an xkb layout (base + Shift level) in layoutfix's TSV format, no display needed.
 * Build (no -dev package required; prototypes declared below, ABI-stable since libxkbcommon 0.5):
 *   gcc -O2 -o xkb_dump xkb_dump.c /usr/lib/x86_64-linux-gnu/libxkbcommon.so.0
 * Run:  ./xkb_dump ir ""        (default variant)   ./xkb_dump ir winkeys
 */
#include <stdint.h>
#include <stdio.h>
#include <string.h>

struct xkb_context;
struct xkb_keymap;
struct xkb_state;
struct xkb_rule_names { const char *rules, *model, *layout, *variant, *options; };
typedef uint32_t xkb_keycode_t;

struct xkb_context *xkb_context_new(int flags);
struct xkb_keymap *xkb_keymap_new_from_names(struct xkb_context *, const struct xkb_rule_names *, int flags);
struct xkb_state *xkb_state_new(struct xkb_keymap *);
xkb_keycode_t xkb_keymap_key_by_name(struct xkb_keymap *, const char *name);
uint32_t xkb_keymap_mod_get_index(struct xkb_keymap *, const char *name);
int xkb_state_update_mask(struct xkb_state *, uint32_t dep, uint32_t lat, uint32_t lock,
                          uint32_t dep_layout, uint32_t lat_layout, uint32_t lock_layout);
int xkb_state_key_get_utf8(struct xkb_state *, xkb_keycode_t, char *buf, size_t size);

static const char *KEYS[] = {
    "SPCE", "TLDE", "AE01", "AE02", "AE03", "AE04", "AE05", "AE06", "AE07", "AE08", "AE09", "AE10",
    "AE11", "AE12", "AD01", "AD02", "AD03", "AD04", "AD05", "AD06", "AD07", "AD08", "AD09", "AD10",
    "AD11", "AD12", "BKSL", "AC01", "AC02", "AC03", "AC04", "AC05", "AC06", "AC07", "AC08", "AC09",
    "AC10", "AC11", "AB01", "AB02", "AB03", "AB04", "AB05", "AB06", "AB07", "AB08", "AB09", "AB10",
    "LSGT"};

/* UTF-8 → "U+XXXX+U+YYYY", or "-" if empty. */
static void codepoints(const char *s, char *out) {
    const unsigned char *p = (const unsigned char *)s;
    out[0] = 0;
    if (!*p) { strcpy(out, "-"); return; }
    while (*p) {
        uint32_t c; int n;
        if (*p < 0x80) { c = *p; n = 1; }
        else if ((*p & 0xE0) == 0xC0) { c = *p & 0x1F; n = 2; }
        else if ((*p & 0xF0) == 0xE0) { c = *p & 0x0F; n = 3; }
        else { c = *p & 0x07; n = 4; }
        for (int i = 1; i < n; i++) c = (c << 6) | (p[i] & 0x3F);
        p += n;
        char buf[16];
        snprintf(buf, sizeof buf, "%sU+%04X", out[0] ? "+" : "", c);
        strcat(out, buf);
    }
}

int main(int argc, char **argv) {
    if (argc < 2) { fprintf(stderr, "usage: xkb_dump LAYOUT [VARIANT]\n"); return 2; }
    struct xkb_context *ctx = xkb_context_new(0);
    struct xkb_rule_names names = {"evdev", "pc105", argv[1], argc > 2 ? argv[2] : "", ""};
    struct xkb_keymap *km = ctx ? xkb_keymap_new_from_names(ctx, &names, 0) : NULL;
    if (!km) { fprintf(stderr, "cannot compile keymap %s(%s)\n", argv[1], names.variant); return 1; }
    struct xkb_state *st = xkb_state_new(km);
    uint32_t shift = 1u << xkb_keymap_mod_get_index(km, "Shift");
    printf("# xkb %s(%s), rules evdev, model pc105 — dumped with libxkbcommon (base, Shift)\n", argv[1], names.variant);
    for (size_t i = 0; i < sizeof KEYS / sizeof *KEYS; i++) {
        xkb_keycode_t kc = xkb_keymap_key_by_name(km, KEYS[i]);
        char u[64], cp[2][256];
        for (int lvl = 0; lvl < 2; lvl++) {
            xkb_state_update_mask(st, lvl ? shift : 0, 0, 0, 0, 0, 0);
            u[0] = 0;
            if (kc) xkb_state_key_get_utf8(st, kc, u, sizeof u);
            codepoints(u, cp[lvl]);
        }
        printf("%s\t%s\t%s\n", KEYS[i], cp[0], cp[1]);
    }
    return 0;
}
