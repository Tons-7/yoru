#include "config.h"
#include "ass_compat.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "ass_filesystem.h"
#include "ass_font.h"
#include "ass_fontconfig.h"
#include "ass_fontselect.h"
#include "ass_string.h"
#include "ass_utils.h"

#include "fonts.h"

#define COUNT(list) (sizeof(list) / sizeof(*(list)))
#define PATH_ROOM 1024
#define MOST_LOADED 64
#define MOST_MISSING 64

#define SANS "Roboto"
#define SERIF "Noto Serif"
#define MONO "Droid Sans Mono"
#define JAPANESE "Noto Sans CJK JP"
#define JAPANESE_SERIF "Noto Serif CJK JP"

typedef struct loaded {
    char *file;
    FT_Face face;
} Loaded;

typedef struct finder {
    ASS_Library *library;
    ASS_FontProvider *provider;
    FT_Library faces;
    Loaded *loaded[MOST_LOADED];
    int count;
    uint32_t missing[MOST_MISSING];
    unsigned misses;
} Finder;

static const char *const USUAL[] = {
    "Roboto-Regular.ttf",
    "RobotoStatic-Regular.ttf",
    "NotoSans-Regular.ttf",
    "DroidSans.ttf",
    "NotoSansCJK-Regular.ttc",
    "NotoSansJP-Regular.otf",
    "NotoSansCJKjp-Regular.otf",
    "DroidSansFallback.ttf",
    "NotoSerif-Regular.ttf",
    "NotoSerif-Bold.ttf",
    "NotoSerif-Italic.ttf",
    "NotoSerif-BoldItalic.ttf",
    "DroidSansMono.ttf",
    "NotoSerifCJK-Regular.ttc",
    "NotoSansSymbols-Regular-Subsetted.ttf",
    "NotoSansSymbols-Regular-Subsetted2.ttf",
};

static const ASS_FontMapping OTHER_NAMES[] = {
    {"Arial", SANS},
    {"Arial Unicode MS", SANS},
    {"Calibri", SANS},
    {"Helvetica", SANS},
    {"Open Sans", SANS},
    {"sans-serif", SANS},
    {"Segoe UI", SANS},
    {"Tahoma", SANS},
    {"Trebuchet MS", SANS},
    {"Verdana", SANS},
    {"Cambria", SERIF},
    {"Garamond", SERIF},
    {"Georgia", SERIF},
    {"serif", SERIF},
    {"Times", SERIF},
    {"Times New Roman", SERIF},
    {"Consolas", MONO},
    {"Courier New", MONO},
    {"monospace", MONO},
    {"Meiryo", JAPANESE},
    {"MS Gothic", JAPANESE},
    {"MS PGothic", JAPANESE},
    {"MS UI Gothic", JAPANESE},
    {"Yu Gothic", JAPANESE},
    {"Yu Gothic UI", JAPANESE},
    {"MS Mincho", JAPANESE_SERIF},
    {"MS PMincho", JAPANESE_SERIF},
    {"Yu Mincho", JAPANESE_SERIF},
};

static char folder[PATH_ROOM] = "/system/fonts";

void yp_font_folder(const char *path) {
    if (path && *path && strlen(path) < sizeof(folder)) strcpy(folder, path);
}

static bool has_glyph(void *font, uint32_t code) {
    return !code || FT_Get_Char_Index(((Loaded *)font)->face, code);
}

static void let_go(void *font) {
    Loaded *loaded = font;
    FT_Done_Face(loaded->face);
    free(loaded->file);
    free(loaded);
}

static void let_all_go(void *finder) {
    free(finder);
}

static bool known(const Finder *finder, const char *file) {
    for (int at = 0; at < finder->count; at++)
        if (!strcmp(finder->loaded[at]->file, file)) return true;
    return false;
}

static bool add(Finder *finder, const char *file, uint32_t needed) {
    char path[PATH_ROOM + 256];
    if (finder->count == MOST_LOADED || known(finder, file)) return false;
    if (snprintf(path, sizeof(path), "%s/%s", folder, file) >= (int)sizeof(path)) return false;
    FT_Face face;
    if (FT_New_Face(finder->faces, path, 0, &face)) return false;
    ass_charmap_magic(finder->library, face);
    Loaded *loaded = NULL;
    if (FT_IS_SCALABLE(face) && (!needed || FT_Get_Char_Index(face, needed))) loaded = calloc(1, sizeof(*loaded));
    char *name = loaded ? strdup(file) : NULL;
    if (!name) {
        free(loaded);
        FT_Done_Face(face);
        return false;
    }
    loaded->face = face;
    loaded->file = name;
    ASS_FontProviderMetaData about = {.extended_family = name};
    if (!ass_font_provider_add_font(finder->provider, &about, path, 0, loaded)) return false;
    finder->loaded[finder->count++] = loaded;
    return true;
}

static bool is_font(const char *file) {
    static const char *const ends[] = {".ttf", ".otf", ".ttc", ".otc"};
    size_t size = strlen(file);
    for (size_t at = 0; at < COUNT(ends); at++)
        if (size > 4 && !ass_strcasecmp(file + size - 4, ends[at])) return true;
    return false;
}

static bool is_plain(const char *file) {
    return strstr(file, "Regular") || !strchr(file, '-');
}

static bool look_through(Finder *finder, uint32_t code, bool plain) {
    ASS_Dir all;
    bool found = false;
    const char *file;
    if (!ass_open_dir(&all, folder)) return false;
    while (!found && (file = ass_read_dir(&all)))
        if (is_font(file) && is_plain(file) == plain) found = add(finder, file, code ? code : 'a');
    ass_close_dir(&all);
    return found;
}

static bool missed(const Finder *finder, uint32_t code) {
    for (unsigned at = 0; at < FFMIN(finder->misses, MOST_MISSING); at++)
        if (finder->missing[at] == code) return true;
    return false;
}

static char *instead(void *priv, ASS_Library *library, const char *family, uint32_t code) {
    (void)library;
    (void)family;
    Finder *finder = priv;
    for (int at = 0; at < finder->count; at++)
        if (has_glyph(finder->loaded[at], code)) return strdup(finder->loaded[at]->file);
    if (missed(finder, code)) return NULL;
    if (look_through(finder, code, true) || look_through(finder, code, false))
        return strdup(finder->loaded[finder->count - 1]->file);
    finder->missing[finder->misses++ % MOST_MISSING] = code;
    return NULL;
}

static void other_names(void *priv, const char *name, ASS_FontProviderMetaData *about) {
    (void)priv;
    for (size_t at = 0; at < COUNT(OTHER_NAMES); at++) {
        if (ass_strcasecmp(OTHER_NAMES[at].from, name)) continue;
        about->fullnames = calloc(2, sizeof(char *));
        if (!about->fullnames) return;
        const char *names[2] = {name, OTHER_NAMES[at].to};
        while (about->n_fullname < 2 && (about->fullnames[about->n_fullname] = strdup(names[about->n_fullname])))
            about->n_fullname++;
        return;
    }
}

static ASS_FontProviderFuncs FINDING = {
    .check_glyph = has_glyph,
    .destroy_font = let_go,
    .destroy_provider = let_all_go,
    .get_substitutions = other_names,
    .get_fallback = instead,
};

ASS_FontProvider *ass_fontconfig_add_provider(ASS_Library *library, ASS_FontSelector *selector, const char *config,
                                              FT_Library faces) {
    (void)config;
    Finder *finder = calloc(1, sizeof(*finder));
    if (!finder) return NULL;
    finder->library = library;
    finder->faces = faces;
    finder->provider = ass_font_provider_new(selector, &FINDING, finder);
    if (!finder->provider) {
        free(finder);
        return NULL;
    }
    for (size_t at = 0; at < COUNT(USUAL); at++) add(finder, USUAL[at], 0);
    return finder->provider;
}
