#include "titles.h"

#include <math.h>
#include <stdlib.h>
#include <string.h>

#include <ft2build.h>
#include FT_FREETYPE_H

#include "ass.h"

#define LARGEST ((size_t)256 << 20)
#define MOST_HELD ((size_t)768 << 20)
#define MOST_TAKEN ((size_t)1024 << 20)
#define FRONT 16
#define MOST_FACES 1000
#define MOST_AT_ONCE 10000
#define TEXT_AT_ONCE ((size_t)2 << 20)

struct yt_titles {
    ASS_Library *library;
    ASS_Renderer *renderer;
    ASS_Track *track;
    const ASS_Image *next;
    size_t held;
    size_t taken;
    int faces;
    int apart;
    int *lifts;
    int lift_count;
};

static _Thread_local yt_titles *busy;

static void *take(size_t size, int clear) {
    if (!busy || size > LARGEST || size > MOST_HELD - busy->held || size > MOST_TAKEN - busy->taken) return NULL;
    char *block = clear ? calloc(1, size + FRONT) : malloc(size + FRONT);
    if (!block) return NULL;
    memcpy(block, &size, sizeof(size));
    busy->held += size;
    busy->taken += size;
    return block + FRONT;
}

void *yt_limited_malloc(size_t size) {
    return take(size, 0);
}

void *yt_limited_calloc(size_t count, size_t size) {
    return size && count > LARGEST / size ? NULL : take(count * size, 1);
}

void yt_limited_free(void *block) {
    if (!block) return;
    size_t size;
    char *front = (char *)block - FRONT;
    memcpy(&size, front, sizeof(size));
    if (busy) busy->held -= size;
    free(front);
}

static int full(void) {
    return busy && busy->faces >= MOST_FACES;
}

static FT_Error opened(FT_Error failed) {
    if (busy && !failed) busy->faces++;
    return failed;
}

FT_Error yt_new_face(FT_Library library, const char *path, FT_Long index, FT_Face *face) {
    return full() ? FT_Err_Out_Of_Memory : opened(FT_New_Face(library, path, index, face));
}

FT_Error yt_new_memory_face(FT_Library library, const FT_Byte *data, FT_Long size, FT_Long index, FT_Face *face) {
    return full() ? FT_Err_Out_Of_Memory : opened(FT_New_Memory_Face(library, data, size, index, face));
}

FT_Error yt_open_face(FT_Library library, const FT_Open_Args *args, FT_Long index, FT_Face *face) {
    if (!full()) return opened(FT_Open_Face(library, args, index, face));
    if (args->stream && args->stream->close) args->stream->close(args->stream);
    return FT_Err_Out_Of_Memory;
}

FT_Error yt_done_face(FT_Face face) {
    if (busy && face) busy->faces--;
    return FT_Done_Face(face);
}

char *yt_strndup(const char *from, size_t most) {
    size_t size = strnlen(from, most);
    char *copy = malloc(size + 1);
    if (!copy) return NULL;
    memcpy(copy, from, size);
    copy[size] = 0;
    return copy;
}

static void quiet(int level, const char *format, va_list args, void *data) {
    (void)level;
    (void)format;
    (void)args;
    (void)data;
}

yt_titles *yt_new(int outlines, int megabytes) {
    yt_titles *titles = calloc(1, sizeof(*titles));
    if (!titles) return NULL;
    busy = titles;
    titles->apart = 1;
    titles->library = ass_library_init();
    if (titles->library) {
        ass_set_message_cb(titles->library, quiet, NULL);
        titles->renderer = ass_renderer_init(titles->library);
    }
    if (!titles->renderer) {
        yt_free(titles);
        return NULL;
    }
    ass_set_cache_limits(titles->renderer, outlines, megabytes);
    return titles;
}

void yt_free(yt_titles *titles) {
    if (!titles) return;
    busy = titles;
    if (titles->track) ass_free_track(titles->track);
    if (titles->renderer) ass_renderer_done(titles->renderer);
    if (titles->library) ass_library_done(titles->library);
    busy = NULL;
    free(titles->lifts);
    free(titles);
}

void yt_add_font(yt_titles *titles, const char *name, const uint8_t *data, int32_t size) {
    busy = titles;
    if (size > 0) ass_add_font(titles->library, name, (const char *)data, size);
}

void yt_load_fonts(yt_titles *titles, const char *family) {
    busy = titles;
    titles->next = NULL;
    ass_set_fonts(titles->renderer, NULL, family, ASS_FONTPROVIDER_AUTODETECT, NULL, 1);
}

static void read_as_plain(ASS_Track *track) {
    ass_track_set_feature(track, ASS_FEATURE_BIDI_BRACKETS, 1);
    ass_track_set_feature(track, ASS_FEATURE_WHOLE_TEXT_LAYOUT, 1);
    for (int at = 0; at < track->n_styles; at++) track->styles[at].Encoding = -1;
}

int yt_start(yt_titles *titles, const uint8_t *header, int32_t size, int fonts, int plain) {
    busy = titles;
    if (size < 0) return 0;
    ASS_Track *track = ass_new_track(titles->library);
    if (!track) return 0;
    ass_set_extract_fonts(titles->library, fonts);
    ass_process_codec_private(track, (const char *)header, size);
    ass_flush_events(track);
    if (plain) read_as_plain(track);
    if (titles->track) ass_free_track(titles->track);
    titles->track = track;
    titles->next = NULL;
    titles->apart = 1;
    free(titles->lifts);
    titles->lifts = calloc(track->n_styles > 0 ? track->n_styles : 1, sizeof(int));
    titles->lift_count = titles->lifts ? track->n_styles : 0;
    return 1;
}

static void lift(yt_titles *titles, int style, int by) {
    if (style >= titles->lift_count || !by) return;
    titles->lifts[style] += by;
    for (int at = 0; at < titles->track->n_events; at++) {
        ASS_Event *event = titles->track->events + at;
        if (event->Style == style && event->MarginV > 0) event->MarginV += by;
    }
}

int32_t yt_lines(const yt_titles *titles) {
    return titles->track ? titles->track->n_events : 0;
}

int32_t yt_colors(const yt_titles *titles) {
    return titles->track ? (int32_t)titles->track->YCbCrMatrix : (int32_t)YCBCR_NONE;
}

void yt_line(yt_titles *titles, const uint8_t *text, int32_t size, int64_t start, int64_t lasts) {
    busy = titles;
    if (!titles->track || size <= 0) return;
    int before = titles->track->n_events;
    ass_process_chunk(titles->track, (const char *)text, size, start, lasts);
    for (int at = before; at < titles->track->n_events; at++) {
        ASS_Event *event = titles->track->events + at;
        int known = event->Style >= 0 && event->Style < titles->lift_count;
        if (known && event->MarginV > 0) event->MarginV += titles->lifts[event->Style];
    }
}

void yt_room(yt_titles *titles, int32_t width, int32_t height, int32_t from_width, int32_t from_height) {
    busy = titles;
    titles->next = NULL;
    ass_set_frame_size(titles->renderer, width, height);
    ass_set_storage_size(titles->renderer, from_width, from_height);
}

int32_t yt_styles(const yt_titles *titles) {
    return titles->track ? titles->track->n_styles : 0;
}

static int32_t to_numpad(int alignment) {
    int across = alignment & 3;
    int up = alignment & 12;
    if (!across) across = HALIGN_CENTER;
    return across + (up == VALIGN_TOP ? 6 : up == VALIGN_CENTER ? 3 : 0);
}

static int from_numpad(int32_t alignment) {
    static const int rows[3] = {VALIGN_SUB, VALIGN_CENTER, VALIGN_TOP};
    return rows[(alignment - 1) / 3] | ((alignment - 1) % 3 + 1);
}

int yt_style_at(const yt_titles *titles, int32_t index, yt_style *out) {
    if (index < 0 || index >= yt_styles(titles)) return 0;
    const ASS_Style *style = titles->track->styles + index;
    out->name = style->Name;
    out->size = style->FontSize;
    out->outline = style->Outline;
    out->shadow = style->Shadow;
    out->color = style->PrimaryColour;
    out->outline_color = style->OutlineColour;
    out->back_color = style->BackColour;
    out->border = style->BorderStyle;
    out->margin_v = style->MarginV;
    out->alignment = to_numpad(style->Alignment);
    return 1;
}

static void put(double *to, double value) {
    if (isfinite(value) && value >= 0) *to = value;
}

void yt_restyle(yt_titles *titles, int32_t index, const yt_style *look) {
    if (index < 0 || index >= yt_styles(titles)) return;
    ASS_Style *style = titles->track->styles + index;
    put(&style->FontSize, look->size);
    put(&style->Outline, look->outline);
    put(&style->Shadow, look->shadow);
    style->PrimaryColour = look->color;
    style->OutlineColour = look->outline_color;
    style->BackColour = look->back_color;
    style->BorderStyle = look->border;
    lift(titles, index, look->margin_v - style->MarginV);
    style->MarginV = look->margin_v;
    int fits = look->alignment >= 1 && look->alignment <= 9;
    if (fits && look->alignment != to_numpad(style->Alignment)) style->Alignment = from_numpad(look->alignment);
}

void yt_settle(yt_titles *titles) {
    busy = titles;
    titles->next = NULL;
    ass_set_font_scale(titles->renderer, 2);
    ass_set_font_scale(titles->renderer, 1);
}

static int fitting(const ASS_Track *track, int64_t at) {
    size_t lines = 0;
    size_t size = 0;
    for (int index = 0; index < track->n_events; index++) {
        const ASS_Event *event = track->events + index;
        if (at < event->Start || at >= event->Start + event->Duration) continue;
        size += strlen(event->Text);
        if (++lines > MOST_AT_ONCE || size > TEXT_AT_ONCE) return index;
    }
    return track->n_events;
}

int yt_draw(yt_titles *titles, int64_t at) {
    titles->next = NULL;
    if (!yt_lines(titles)) {
        titles->apart = 1;
        return 1;
    }
    int changed = 0;
    busy = titles;
    titles->taken = 0;
    int all = titles->track->n_events;
    titles->track->n_events = fitting(titles->track, at);
    titles->next = ass_render_frame(titles->renderer, titles->track, at, &changed);
    titles->track->n_events = all;
    changed |= titles->apart;
    titles->apart = !titles->next;
    return changed;
}

int yt_next(yt_titles *titles, yt_shape *out) {
    const ASS_Image *image = titles->next;
    if (!image) return 0;
    titles->next = image->next;
    out->cover = image->bitmap;
    out->stride = image->stride;
    out->x = image->dst_x;
    out->y = image->dst_y;
    out->width = image->w;
    out->height = image->h;
    out->color = image->color;
    return 1;
}
